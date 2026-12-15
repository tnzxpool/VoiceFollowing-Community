#!/bin/bash
# Build the pinned CPU engine without fetching speech weights.
set -euo pipefail
dest="$1"
bins="$2"
arch="$3"
WH="$RUNNER_TEMP/whisper-vf"
rev=96ec4d9823e9d0211944172da35f9f29134af990
if [[ ! -d "$WH/.git" ]]; then
  git clone --quiet --depth=1 --branch v1.9.6 https://github.com/ggml-org/whisper.cpp.git "$WH"
fi
test "$(git -C "$WH" rev-parse HEAD)" = "$rev"
git -C "$WH" diff --exit-code HEAD --
build="$RUNNER_TEMP/whisper-$arch"
args=()
if [[ "$(uname -s)" == Darwin ]];then
  cpu="$arch"
  if [[ "$arch" == aarch64 ]];then cpu=arm64;fi
  args+=("-DCMAKE_OSX_ARCHITECTURES=$cpu")
fi
cmake -S "$WH" -B "$build" ${args[@]+"${args[@]}"} -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
  -DGGML_NATIVE=OFF -DGGML_METAL=OFF -DGGML_OPENMP=OFF \
  -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_EXAMPLES=ON -DWHISPER_BUILD_SERVER=OFF \
  -DGGML_AVX=OFF -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_F16C=OFF -DGGML_BMI2=OFF -DGGML_BLAS=OFF -DGGML_ACCELERATE=OFF
cmake --build "$build" --config Release --target whisper-cli -j 3

tools="$dest/Programma/StemBatch/.tools"
install -m 755 "$bins/vf-lyrics-base" "$tools/vf-lyrics-base"
install -m 755 "$build/bin/whisper-cli" "$tools/whisper-cli"
cp "$WH/LICENSE" "$tools/whisper-LICENSE.txt"
if [[ "$(uname -s)" == Darwin ]];then
  for f in "$tools/vf-lyrics-base" "$tools/whisper-cli";do
    lipo "$f" -verify_arch "$cpu"
    codesign --force --sign - "$f"
    codesign --verify --strict "$f"
  done
fi
