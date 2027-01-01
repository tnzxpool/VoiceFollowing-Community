#!/bin/bash
set -euo pipefail
export MACOSX_DEPLOYMENT_TARGET=13.4 CARGO_TARGET_DIR="$RUNNER_TEMP/target"
args=(--manifest-path experiments/vf-rust-server/Cargo.toml --release --locked --features portable-separation,pcm-experimental)
cargo build "${args[@]}" --bin vf-server-rs --bin vf-lyrics-base
cargo test "${args[@]}" --bin vf-lyrics-base
cargo build --manifest-path rust-port/Cargo.toml --release --locked --bin stembatch-rs
cargo test --manifest-path rust-port/Cargo.toml --release --locked --lib studio_assets_match_catalog_and_recipe
mkdir output staging
prefix=VoiceFollowing-1.1.0-RC4
curl -fLsS --retry 3 "https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc3-r9/VoiceFollowing-1.1.0-RC3-$FILE" -o base
echo "$SHA  base"|shasum -a 256 -c -
if [ "$RUNNER_OS" = Linux ]; then
 tar xzf base -C staging
 root=$(dirname "$(find staging -type d -name Programma -print -quit)")
 mv "$root" "$prefix-$PLATFORM"
 root="$prefix-$PLATFORM"
 platform=linux
else
 ditto -x -k base staging
 app=staging/VoiceFollowing.app
 root="$app/Contents/Resources/Studio"
 platform=mac
 clang -Wall -fobjc-arc -framework Cocoa -mmacosx-version-min=13.4 live-port/Studio.m -o "$app/Contents/MacOS/VoiceFollowing"
 plutil -replace CFBundleShortVersionString -string 1.1.0 "$app/Contents/Info.plist"
 plutil -replace CFBundleVersion -string 110.4.1 "$app/Contents/Info.plist"
fi
p="$root/Programma"
test -x "$p/vf-server-rs"
test -x "$p/StemBatch/.tools/vf-lyrics-base"
install -m 755 "$CARGO_TARGET_DIR/release/vf-server-rs" "$p/"
install -m 755 "$CARGO_TARGET_DIR/release/vf-lyrics-base" "$p/StemBatch/.tools/"
install -m 755 "$CARGO_TARGET_DIR/release/stembatch-rs" "$p/StemBatch/.tools/"
cp experiments/vf-rust-server/vf-complete-scan.py "$p/StemBatch/.tools/"
bash live-port/build-tempo.sh "$p"
cp prototypes/vf-portable/portable.json "$p/"
cp prototypes/vf-portable/{index.html,vf-live-stretch.mjs,vf-wav-range.mjs,model-download.css,model-download.js,i18n.js,songs.css,studio-ux.css,setlist-ux.css,tracks-ux.css,live-ux.css,studio-ux.js,beat-detector.js} "$p/ui/"
{ printf "globalThis.vfPackagePlatform='%s';\n" "$platform"; cat prototypes/vf-portable/app.js; } > "$p/ui/app.js"
manual="$root"
if [ "$platform" = mac ];then manual="$app/Contents/Resources";fi
if [ -f "$manual/RC3-r9.txt" ]; then mv "$manual/RC3-r9.txt" staging/previous-notes.txt; fi
cp prototypes/vf-portable/Manuale.html live-port/RC4.txt NOTICE.txt "$manual/"
mkdir verify
if [ "$platform" = mac ];then
 for binary in "$p/vf-server-rs" "$p/StemBatch/.tools/vf-lyrics-base" "$p/StemBatch/.tools/stembatch-rs";do
  lipo "$binary" -verify_arch "$(uname -m)"
  codesign --force --sign - --timestamp=none "$binary"
  codesign --verify --strict "$binary"
 done
 codesign --force --sign - --timestamp=none "$app"
 out="output/$prefix-$PLATFORM-test1.zip"
 ditto -c -k --keepParent "$app" "$out"
 ditto -x -k "$out" verify
 codesign --verify --strict --verbose verify/VoiceFollowing.app
 python3 live-port/check-rc4.py verify/VoiceFollowing.app
else
 out="output/$root.tar.gz"
 tar czf "$out" "$root"
 if ! command -v ffmpeg; then sudo apt-get update -qq && sudo apt-get install -y -qq ffmpeg; fi
 tar xzf "$out" -C verify
 python3 live-port/check-rc4.py "verify/$root"
fi
shasum -a 256 "$out"
