#!/usr/bin/env bash
# Builds the C library of TensorFlow Lite for the Coral (Edge TPU)
# recognition: the version libedgetpu 16.0TF2.17.1 is built against, from the
# sources of TensorFlow, with its CMake build (no Bazel), then reduces the
# result to:
#   libtensorflowlite_c.so, LICENSE-tensorflow (Apache-2.0),
#   ThirdPartyNotices-tensorflow-lite.txt (licenses of what is built in)
#
#   scripts/build-tflite.sh x86_64|aarch64 OUTPUT_FOLDER
#
# aarch64 on an x86_64 machine: cross-compiled with the compilers of Debian
# (gcc-aarch64-linux-gnu g++-aarch64-linux-gnu). Needs git, cmake, ninja (or
# make) and a C++17 compiler; ≈ 10 min on 4 cores. Sources are fetched with
# git at fixed commits, checked below. XNNPACK is left out: on a Coral, the
# model runs on the Edge TPU (and its sources are only offered as archives).
#
# RustNVR loads the library at start (crates/rustnvr-tflite); without it,
# the Coral cannot be used, the rest works.
set -euo pipefail

ARCH=${1:?architecture attendue : x86_64 ou aarch64}
OUT=${2:?dossier de sortie attendu}
VERSION=2.17.1
TF_COMMIT=3c92ac03cab816044f7b18a86eb86aa01a294d95
# Those of tensorflow/lite/CMakeLists.txt and of pthreadpool at this version.
PTHREADPOOL_COMMIT=4fe0e1e183925bf8cfa6aae24237e724a96479b8
FXDIV_COMMIT=63058eff77e11aa15bf531df5dd34395ec3017c8

case "$ARCH" in
    x86_64 | aarch64) ;;
    *) echo "architecture inconnue : $ARCH" >&2; exit 1 ;;
esac

WORK=${RUSTNVR_TFLITE_WORK:-$(mktemp -d)}
[ -n "${RUSTNVR_TFLITE_WORK:-}" ] || trap 'rm -rf "$WORK"' EXIT
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)

# A repository at a fixed commit, fetched alone.
fetch() {
    local dir=$1 url=$2 commit=$3
    if [ "$(git -C "$WORK/$dir" rev-parse HEAD 2>/dev/null)" != "$commit" ]; then
        rm -rf "${WORK:?}/$dir"
        git init -q "$WORK/$dir"
        git -C "$WORK/$dir" fetch -q --depth 1 "$url" "$commit"
        git -C "$WORK/$dir" checkout -q FETCH_HEAD
    fi
    [ "$(git -C "$WORK/$dir" rev-parse HEAD)" = "$commit" ] \
        || { echo "$dir : commit inattendu" >&2; exit 1; }
}
fetch tensorflow https://github.com/tensorflow/tensorflow "$TF_COMMIT"
fetch pthreadpool https://github.com/Maratyszcza/pthreadpool "$PTHREADPOOL_COMMIT"
fetch FXdiv https://github.com/Maratyszcza/FXdiv "$FXDIV_COMMIT"

CROSS=()
if [ "$ARCH" = aarch64 ] && [ "$(uname -m)" != aarch64 ]; then
    CROSS=(
        -DCMAKE_SYSTEM_NAME=Linux
        -DCMAKE_SYSTEM_PROCESSOR=aarch64
        -DCMAKE_C_COMPILER=aarch64-linux-gnu-gcc
        -DCMAKE_CXX_COMPILER=aarch64-linux-gnu-g++
    )
fi
GENERATOR=()
command -v ninja > /dev/null && GENERATOR=(-G Ninja)

BUILD=$WORK/build-$ARCH
cmake -S "$WORK/tensorflow/tensorflow/lite/c" -B "$BUILD" "${GENERATOR[@]}" "${CROSS[@]}" \
    -DCMAKE_BUILD_TYPE=Release \
    -DTFLITE_ENABLE_XNNPACK=OFF \
    -DTFLITE_ENABLE_GPU=OFF \
    -DPTHREADPOOL_SOURCE_DIR="$WORK/pthreadpool" \
    -DFXDIV_SOURCE_DIR="$WORK/FXdiv"
cmake --build "$BUILD" --target tensorflowlite_c -j "$(nproc)"

install -m 0644 "$BUILD/libtensorflowlite_c.so" "$OUT/libtensorflowlite_c.so"
STRIP=strip
[ ${#CROSS[@]} -eq 0 ] || STRIP=aarch64-linux-gnu-strip
"$STRIP" --strip-unneeded "$OUT/libtensorflowlite_c.so"
install -m 0644 "$WORK/tensorflow/LICENSE" "$OUT/LICENSE-tensorflow"
{
    echo "TensorFlow Lite $VERSION (libtensorflowlite_c.so) includes code from"
    echo "the projects below, under their licenses."
    for dir in "$BUILD"/abseil-cpp "$BUILD"/cpuinfo "$BUILD"/eigen "$BUILD"/farmhash \
        "$BUILD"/fft2d "$BUILD"/flatbuffers "$BUILD"/gemmlowp "$BUILD"/ml_dtypes \
        "$BUILD"/neon2sse "$BUILD"/ruy "$WORK"/pthreadpool "$WORK"/FXdiv; do
        [ -d "$dir" ] || continue
        for file in "$dir"/LICENSE "$dir"/COPYING "$dir"/COPYING.* "$dir"/readme2d.txt; do
            [ -f "$file" ] || continue
            printf '\n==== %s (%s) ====\n\n' "$(basename "$dir")" "$(basename "$file")"
            cat "$file"
        done
    done
} > "$OUT/ThirdPartyNotices-tensorflow-lite.txt"
echo "$OUT/libtensorflowlite_c.so (TensorFlow Lite $VERSION, $ARCH)"
