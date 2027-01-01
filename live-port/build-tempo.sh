#!/bin/bash
# Build the standalone time-mapping CLI for one native target.
set -euo pipefail
out="$1/StemBatch/.tools/tempo-preview"
mkdir -p "$out"
out=$(cd "$out" && pwd)
cp live-port/{tempo-NOTICE.txt,libsndfile-COPYING.txt} "$out/"
work=$(mktemp -d "$RUNNER_TEMP/tempo.XXXXXXXX")
cd "$work"
curl --fail --location --silent --show-error --retry 3 https://breakfastquay.com/files/releases/rubberband-4.0.0.tar.bz2 -o rb.tar.bz2
curl --fail --location --silent --show-error --retry 3 https://github.com/libsndfile/libsndfile/releases/download/1.2.2/libsndfile-1.2.2.tar.xz -o snd.tar.xz
echo "af050313ee63bc18b35b2e064e5dce05b276aaf6d1aa2b8a82ced1fe2f8028e9  rb.tar.bz2" | shasum -c -a 256
echo "3799ca9924d3125038880367bf1468e53a1b7e3686a934f098b7e1d286cdb80e  snd.tar.xz" | shasum -c -a 256
tar xjf rb.tar.bz2
tar xJf snd.tar.xz
cmake -S libsndfile-1.2.2 -B snd -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
  -DBUILD_SHARED_LIBS=ON -DBUILD_TESTING=OFF -DBUILD_PROGRAMS=OFF -DBUILD_EXAMPLES=OFF \
  -DENABLE_EXTERNAL_LIBS=OFF -DENABLE_MPEG=OFF -DENABLE_CPACK=OFF -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$work/local" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_MACOSX_RPATH=ON
cmake --build snd --parallel 3
cmake --install snd
cd rubberband-4.0.0
cp COPYING "$out/"
if [[ "$RUNNER_OS" == macOS ]]; then
  link=(-framework Accelerate '-Wl,-rpath,@loader_path')
  lib=libsndfile.1.dylib
else
  link=('-Wl,-rpath,$ORIGIN')
  lib=libsndfile.so.1
fi
cp -L "$work/local/lib/$lib" "$out/$lib"
c++ -O3 -std=c++17 -DNO_TIMING -DNO_THREADING -DNO_THREAD_CHECKS -pthread \
  -I"$work/local/include" main/main.cpp single/RubberBandSingle.cpp \
  -L"$work/local/lib" -lsndfile "${link[@]}" -o "$out/rubberband"
if [[ "$RUNNER_OS" == macOS ]]; then
  install_name_tool -id "@rpath/$lib" "$out/$lib"
  dep=$(otool -L "$out/rubberband" | awk '/libsndfile/{print $1;exit}')
  if [[ "$dep" != "@rpath/$lib" ]]; then install_name_tool -change "$dep" "@rpath/$lib" "$out/rubberband"; fi
  for f in "$out/$lib" "$out/rubberband"; do
    lipo "$f" -verify_arch "$(uname -m)"
    codesign --force --sign - --timestamp=none "$f"
    codesign --verify --strict "$f"
  done
fi
cd "$out"
./rubberband --version 2>&1 | grep -Fx 4.0.0
