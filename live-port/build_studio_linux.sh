#!/bin/bash
set -euo pipefail
export CARGO_TARGET_DIR="$RUNNER_TEMP/studio" CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_OPT_LEVEL=2 CARGO_PROFILE_DEV_DEBUG_ASSERTIONS=false
src="$RUNNER_TEMP/separator"
git init -q "$src"
git -C "$src" fetch -q --depth 1 https://github.com/tnzxpool/rust-stem-separator.git 1ae4119315e73ac7e51ff16961ac3634a53b7364
git -C "$src" checkout -q --detach FETCH_HEAD
test "$(git -C "$src" rev-parse HEAD)" = 1ae4119315e73ac7e51ff16961ac3634a53b7364
git -C "$src" apply "$PWD/tools/studio-progress.patch"
ort="$RUNNER_TEMP/onnxruntime-linux-x64-1.23.2"
curl -fsSL --retry 2 -o "$ort.tgz" https://github.com/microsoft/onnxruntime/releases/download/v1.23.2/onnxruntime-linux-x64-1.23.2.tgz
echo "1fa4dcaef22f6f7d5cd81b28c2800414350c10116f5fdd46a2160082551c5f9b  $ort.tgz" | sha256sum -c -
tar xzf "$ort.tgz" -C "$RUNNER_TEMP"
export ORT_LIB_PATH="$ort/lib" ORT_PREFER_DYNAMIC_LINK=1
sed -i 's/"download-binaries",/"download-binaries", "api-23",/' "$src/vendor/demucs-onnx/Cargo.toml"
cargo build --locked --manifest-path rust-port/Cargo.toml --bin stembatch-rs
cargo build --locked --manifest-path experiments/vf-rust-server/Cargo.toml --features portable-separation,pcm-experimental --bin vf-server-rs --bin vf-lyrics-base
cargo build --locked --manifest-path "$src/Cargo.toml" --features legacy-demucs,specialist-bs --bin stems-rs --bin stem-specialist
bins="$CARGO_TARGET_DIR/debug"
dest=VoiceFollowing-Studio-Linux-x86_64
bash live-port/stage_studio.sh "$dest" "$bins" "$bins"
tools="$dest/Programma/StemBatch/.tools"
bash live-port/stage_whisper.sh "$dest" "$bins" x86_64
cp "$src/THIRD_PARTY.md" "$dest/Licenze/Separator.md"
cp "$src/LICENSE" "$dest/Licenze/Separator-LICENSE"
cp -L "$ORT_LIB_PATH/libonnxruntime.so" "$tools/libonnxruntime.so.1"
cp "$ort/LICENSE" "$dest/Licenze/ORT-LICENSE"
if [[ -f "$ort/ThirdPartyNotices.txt" ]];then cp "$ort/ThirdPartyNotices.txt" "$dest/Licenze/ORT-NOTICES.txt";fi
for bin in "$tools/stems-rs" "$tools/stem-specialist";do
 patchelf --set-rpath '$ORIGIN' "$bin"
 if ldd "$bin" | grep 'not found'; then exit 1;fi
done
"$tools/stembatch-rs" model-catalog >/dev/null
if [[ -n "${VF_CREMA_DIR:-}" ]]; then
 # Model and notices must be staged together. See experiments/vf-rust-server/src/CREMA.md.
 model=crema_chords.onnx
 hash=3222e641f23f668caabb48498d8d4db258216753af8d1da2753da002eb786c1e
 echo "$hash  $VF_CREMA_DIR/$model" | sha256sum -c -
 mkdir -p "$tools/crema"
 cp "${VF_CREMA_DIR:-}"/{"$model",LICENSE,NOTICE.md} experiments/vf-rust-server/src/CREMA.md "$tools/crema/"
 g++ -std=c++17 -O2 -I"$ort/include" experiments/vf-rust-server/src/vf-crema.cpp \
     "$tools/libonnxruntime.so.1" -Wl,-rpath,'$ORIGIN/..' -o "$tools/crema/vf-crema"
 if ldd "$tools/crema/vf-crema" | grep 'not found'; then exit 1;fi
fi
tar czf "$dest.tar.gz" "$dest"
