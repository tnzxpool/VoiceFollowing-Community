#!/bin/bash
set -euo pipefail
out="$PWD/preview"
cd ../..
export MACOSX_DEPLOYMENT_TARGET=13.4 CARGO_PROFILE_DEV_DEBUG=0
# Optimize DSP in tester packages while keeping CI-only unit tests fast.
if [[ "${GITHUB_REF_NAME:-}" == vf-preview-studio-* || "${GITHUB_REF_NAME:-}" == vf-native-beta-* ]]; then
 export CARGO_PROFILE_DEV_OPT_LEVEL=2 CARGO_PROFILE_DEV_DEBUG_ASSERTIONS=false
fi
export CARGO_TARGET_DIR="$RUNNER_TEMP/studio"
src="$RUNNER_TEMP/separator"
git init -q "$src"
git -C "$src" fetch -q --depth 1 https://github.com/tnzxpool/rust-stem-separator.git 1ae4119315e73ac7e51ff16961ac3634a53b7364
git -C "$src" checkout -q --detach FETCH_HEAD
test "$(git -C "$src" rev-parse HEAD)" = 1ae4119315e73ac7e51ff16961ac3634a53b7364
git -C "$src" apply "$PWD/tools/studio-progress.patch"
ort="$RUNNER_TEMP/onnxruntime-osx-universal2-1.23.2"
curl -fLsS --retry 2 -o "$ort.tgz" https://github.com/microsoft/onnxruntime/releases/download/v1.23.2/onnxruntime-osx-universal2-1.23.2.tgz
echo "49ae8e3a66ccb18d98ad3fe7f5906b6d7887df8a5edd40f49eb2b14e20885809  $ort.tgz" | shasum -a 256 -c -
mkdir "$ort"
tar xzf "$ort.tgz" -C "$RUNNER_TEMP"
export ORT_LIB_PATH="$ort/lib" ORT_PREFER_DYNAMIC_LINK=1
ls -l "$ORT_LIB_PATH"
lipo "$ORT_LIB_PATH/libonnxruntime.1.23.2.dylib" -verify_arch x86_64 arm64
sed -i '' 's/"download-binaries",/"download-binaries", "api-23",/' "$src/vendor/demucs-onnx/Cargo.toml"
case "$(uname -m)" in
 arm64) arch=aarch64 ;;
 x86_64) arch=x86_64 ;;
 *) exit 2 ;;
esac
native="$arch"
case "${GITHUB_REF_NAME:-}" in
 vf-preview-studio-intel-*) arch=x86_64 ;;
 vf-preview-studio-silicon-*) arch=aarch64 ;;
esac
for arch in "$arch"; do
 target="$arch-apple-darwin"
 rustup target add "$target"
 cargo build --locked --target "$target" --manifest-path rust-port/Cargo.toml --bin stembatch-rs
 cargo build --locked --target "$target" --manifest-path experiments/vf-rust-server/Cargo.toml --features portable-separation,pcm-experimental --bin vf-server-rs --bin vf-lyrics-base
 cargo build --locked --target "$target" --manifest-path "$src/Cargo.toml" --features legacy-demucs,specialist-bs --bin stems-rs --bin stem-specialist
 binaries="$CARGO_TARGET_DIR/$target/debug"
 dir="$RUNNER_TEMP/VoiceFollowing-Studio-$arch"
 bash live-port/stage_studio.sh "$dir" "$binaries" "$binaries"
 cp "$src/THIRD_PARTY.md" "$dir/Licenze/Separator.md"
 cp "$src/LICENSE" "$dir/Licenze/Separator-LICENSE"
 tools="$dir/Programma/StemBatch/.tools"
 bash live-port/stage_whisper.sh "$dir" "$binaries" "$arch"
 cargo build --locked --target "$target" --manifest-path experiments/vf-crema/Cargo.toml
 if [[ -z "${VF_CREMA_DIR:-}" ]];then
   # Only model and attribution files, pinned to the tested RC3 archive.
   archive=VoiceFollowing-1.1.0-RC3-Linux-x86_64-r3
   curl -fsSL --retry 2 -o "$RUNNER_TEMP/crema.tar.gz" "https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc3-r3/$archive.tar.gz"
   echo "7a177279f468ce8c6f494834f8721c934d6e1687e1efe4c171d564174e8384dd  $RUNNER_TEMP/crema.tar.gz" | shasum -a 256 -c -
   tar -xzf "$RUNNER_TEMP/crema.tar.gz" -C "$RUNNER_TEMP" "$archive/Programma/StemBatch/.tools/crema/"{crema_chords.onnx,LICENSE,NOTICE.md}
   VF_CREMA_DIR="$RUNNER_TEMP/$archive/Programma/StemBatch/.tools/crema"
 fi
 echo "3222e641f23f668caabb48498d8d4db258216753af8d1da2753da002eb786c1e  $VF_CREMA_DIR/crema_chords.onnx" | shasum -a 256 -c -
 mkdir -p "$tools/crema"
 cp "$VF_CREMA_DIR"/{crema_chords.onnx,LICENSE,NOTICE.md} experiments/vf-rust-server/src/CREMA.md "$tools/crema/"
 cp "$binaries/vf-crema" "$tools/crema/"
 codesign --force --sign - "$tools/crema/vf-crema"
 codesign --verify --strict "$tools/crema/vf-crema"
 cp -L "$ORT_LIB_PATH/libonnxruntime.dylib" "$tools/libonnxruntime.dylib"
 cp "$ort/LICENSE" "$dir/Licenze/ORT-LICENSE"
 if [[ -f "$ort/ThirdPartyNotices.txt" ]];then cp "$ort/ThirdPartyNotices.txt" "$dir/Licenze/ORT-NOTICES.txt";fi
 lib=$(otool -L "$tools/stems-rs" | awk '/libonnxruntime/{print $1;exit}')
 test -n "$lib"
 install_name_tool -change "$lib" '@executable_path/libonnxruntime.dylib' "$tools/stems-rs"
 codesign --force --sign - "$tools/libonnxruntime.dylib"
 for f in "$dir/Programma/vf-server-rs" "$dir/Programma/StemBatch/.tools/"*-rs "$tools/stem-specialist";do
   strip -S "$f"
   codesign --force --sign - "$f"
   codesign --verify --strict "$f"
   file "$f"
 done
 test -x "$tools/stem-specialist"
 if [[ "$arch" == "$native" ]];then
   usage=$("$tools/stem-specialist" 2>&1 || true)
   grep -q 'usage: stem-specialist' <<< "$usage"
   if [[ "${GITHUB_REF_NAME:-}" != vf-native-beta-* ]];then python3 live-port/studio_smoke.py "$binaries" "$tools";fi
   "$tools/stembatch-rs" model-catalog > /dev/null
   "$tools/stems-rs" 2>&1 | head || test "${PIPESTATUS[0]}" -lt 126
 fi
 ditto -c -k --keepParent "$dir" "$out/VoiceFollowing-Studio-$arch.zip"
done
