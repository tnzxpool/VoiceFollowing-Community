#!/bin/bash
set -euo pipefail
export MACOSX_DEPLOYMENT_TARGET=13.4 CARGO_TARGET_DIR="$RUNNER_TEMP/target"
args=(--manifest-path experiments/vf-rust-server/Cargo.toml --release --locked --features portable-separation,pcm-experimental)
cargo build "${args[@]}" --bin vf-server-rs --bin vf-lyrics-base
cargo test "${args[@]}" --bin vf-lyrics-base
mkdir output staging
prefix=VoiceFollowing-1.1.0-RC3
tag=r9-test1
if [ "$RUNNER_OS" = Linux ];then tag=r8;fi
curl -fLsS --retry 3 "https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc3-$tag/$prefix-$FILE" -o base
echo "$SHA  base"|shasum -a 256 -c -
if [ "$tag" = r8 ]; then
 tar xzf base -C staging
 root=$(dirname "$(find staging -type d -name Programma -print -quit)")
 mv "$root" "$prefix-$PLATFORM-r9"
 root="$prefix-$PLATFORM-r9"
 platform=linux
else
 ditto -x -k base staging
 app=staging/VoiceFollowing.app
 root="$app/Contents/Resources/Studio"
 platform=mac
 clang -Wall -fobjc-arc -framework Cocoa -mmacosx-version-min=13.4 live-port/Studio.m -o "$app/Contents/MacOS/VoiceFollowing"
 plutil -replace CFBundleVersion -string 110.3.909 "$app/Contents/Info.plist"
fi
p="$root/Programma"
test -x "$p/vf-server-rs"
test -x "$p/StemBatch/.tools/vf-lyrics-base"
install -m 755 "$CARGO_TARGET_DIR/release/vf-server-rs" "$p/"
install -m 755 "$CARGO_TARGET_DIR/release/vf-lyrics-base" "$p/StemBatch/.tools/"
cp prototypes/vf-portable/{index.html,model-download.css,songs.css,beat-detector.js} "$p/ui/"
{ printf "globalThis.vfPackagePlatform='%s';\n" "$platform"; cat prototypes/vf-portable/app.js; } > "$p/ui/app.js"
manual="$root"
if [ "$platform" = mac ];then manual="$app/Contents/Resources";fi
cp prototypes/vf-portable/Manuale.html live-port/RC3-r9.txt "$manual/"
mkdir verify
if [ "$platform" = mac ];then
 for binary in "$p/vf-server-rs" "$p/StemBatch/.tools/vf-lyrics-base";do
  lipo "$binary" -verify_arch "$(uname -m)"
  codesign --force --sign - --timestamp=none "$binary"
  codesign --verify --strict "$binary"
 done
 codesign --force --sign - --timestamp=none "$app"
 out="output/$prefix-$PLATFORM-r9-test2.zip"
 ditto -c -k --keepParent "$app" "$out"
 ditto -x -k "$out" verify
 codesign --verify --strict --verbose verify/VoiceFollowing.app
 python3 live-port/check-r9.py verify/VoiceFollowing.app
else
 out="output/$root.tar.gz"
 tar czf "$out" "$root"
 if ! command -v ffmpeg; then sudo apt-get update -qq && sudo apt-get install -y -qq ffmpeg; fi
 tar xzf "$out" -C verify
 python3 live-port/check-r9.py "verify/$root"
fi
shasum -a 256 "$out"
