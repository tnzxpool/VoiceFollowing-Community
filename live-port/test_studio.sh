#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "${GITHUB_REF_NAME:-}" == vf-live-check-studio-native-* ]];then
  export CARGO_PROFILE_DEV_DEBUG=0 CARGO_TARGET_DIR="$RUNNER_TEMP/studio"
  if [[ "$(uname)" == Darwin ]];then
    export MACOSX_DEPLOYMENT_TARGET=13.0
    cd live-port/apple
    mkdir -p preview
    bash ../build_studio_mac.sh
    cd ../..
    export CARGO_BUILD_TARGET="$(rustc -vV | sed -n 's/^host: //p')"
  fi
  cargo test --locked --manifest-path experiments/vf-rust-server/Cargo.toml --features portable-separation --bin vf-server-rs recalculation
  cargo test --locked --manifest-path rust-port/Cargo.toml --lib studio
  exit
fi
if [[ "$(uname)" == Darwin && "${GITHUB_REF_NAME:-}" == vf-live-check-studio-dist-* ]]; then
  export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 OMP_NUM_THREADS=2
  if [[ "$(uname -m)" == x86_64 ]] && ! command -v ffmpeg >/dev/null;then
    # Avoid compiling the full Homebrew toolchain on the Intel runner.
    # These pinned decoders are used only for the synthetic test in the temporary runner.
    ffdir="$(mktemp -d)"
    python3 - "$ffdir" <<'PY'
import base64, hashlib, io, pathlib, sys, tarfile, urllib.request
for tool, version, integrity in [
    ('ffmpeg','4.1.0','Z4EyG3cIFjdhlY8wI9aLUXuH8nVt7E9SlMVZtWvSPnm2sm37/yC2CwjUzyCQbJbySnef1tQwGG2Sx+uWhd9IAw=='),
    ('ffprobe','5.1.0','J+YGscZMpQclFg31O4cfVRGmDpkVsQ2fZujoUdMAAYcP0NtqpC49Hs3SWJpBdsGB4VeqOt5TTm1vSZQzs1NkhA==')
]:
    url=f'https://registry.npmjs.org/@{tool}-installer/darwin-x64/-/darwin-x64-{version}.tgz'
    with urllib.request.urlopen(url,timeout=40) as r:payload=r.read(100*1024*1024)
    if hashlib.sha512(payload).digest()!=base64.b64decode(integrity): raise ValueError(tool)
    with tarfile.open(fileobj=io.BytesIO(payload),mode='r:gz') as package:
        target=pathlib.Path(sys.argv[1])/tool
        target.write_bytes(package.extractfile('package/'+tool).read())
        target.chmod(0o755)
PY
    export PATH="$ffdir:$PATH"
  fi
  if ! command -v ffmpeg >/dev/null;then brew install ffmpeg;fi
  exec python3 -u live-port/studio_distribution.py
fi
export CARGO_TARGET_DIR="${RUNNER_TEMP:-$PWD/build}/studio"
export CARGO_PROFILE_DEV_DEBUG=0
if [[ "$(uname)" == Darwin ]]; then
  export MACOSX_DEPLOYMENT_TARGET=13.0
  mac="$CARGO_TARGET_DIR/mac-live.zip"
  mkdir -p "$CARGO_TARGET_DIR"
  curl -fsSL --max-time 60 https://github.com/tnzxpool/VoiceFollowing-Testers/releases/download/live-v0.3.0/VoiceFollowing-LIVE-0.3.0-macOS-universal.zip -o "$mac"
  echo "3434e7abe01055408c9921c9d1e8338bdadc40888fb258795190706d6e6708e0  $mac" | shasum -a 256 -c -
  ditto -x -k "$mac" "$CARGO_TARGET_DIR/leggio"
  app="$CARGO_TARGET_DIR/leggio/VoiceFollowingMac.app"
  codesign --verify --strict "$app"
  "$app/Contents/MacOS/VoiceFollowingMac" &
  pid=$!
  sleep 6
  kill -0 "$pid"
  kill "$pid"
  echo "PASS native launch $(uname -m)"
fi
cargo build --locked --manifest-path rust-port/Cargo.toml --bin stembatch-rs
cargo build --locked --manifest-path experiments/vf-rust-server/Cargo.toml --features portable-separation --bin vf-server-rs
python3 live-port/studio_smoke.py "$CARGO_TARGET_DIR/debug"
