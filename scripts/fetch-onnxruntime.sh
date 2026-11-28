#!/usr/bin/env bash
# Fetches ONNX Runtime for the built-in recognition: the official builds of
# Microsoft and Intel, taken from their PyPI packages (manylinux_2_28: glibc
# 2.28, Debian 10 and later), checked against fixed SHA-256, then reduced to
# the libraries RustNVR loads.
#
#   scripts/fetch-onnxruntime.sh x86_64|aarch64 OUTPUT_FOLDER [cpu|openvino]
#   scripts/fetch-onnxruntime.sh --version cpu|openvino
#
#   cpu       (default) libonnxruntime.so, LICENSE-onnxruntime (MIT),
#             ThirdPartyNotices-onnxruntime.txt: the processor.
#   openvino  x86_64: the build of Intel with its OpenVINO provider and
#             runtime (CPU, Intel GPU and NPU plugins, ≈ 190 MB): computes on
#             an Intel graphics chip (needs its compute driver on the
#             machine: intel-opencl-icd), LICENSE-openvino (Apache-2.0).
#
# Each folder gets a file onnxruntime-build (« openvino 1.24.1 »): --version
# prints what it would hold, so that an update only downloads a new build.
# RustNVR loads the library at start (crates/rustnvr-ai/src/ort_engine.rs);
# without it, object recognition runs on tract. Needs curl, sha256sum and
# python3 or unzip.
set -euo pipefail

PYPI=https://files.pythonhosted.org/packages

# The build of each variant: version, then for each architecture the wheel
# and its SHA-256.
build_of() {
    case "$1" in
        cpu) echo "cpu 1.32.0" ;;
        openvino) echo "openvino 1.24.1" ;;
        *) echo "variante inconnue : $1 (cpu ou openvino)" >&2; return 1 ;;
    esac
}

if [ "${1:-}" = --version ]; then
    build_of "${2:-cpu}"
    exit 0
fi

ARCH=${1:?architecture attendue : x86_64 ou aarch64}
OUT=${2:?dossier de sortie attendu}
VARIANT=${3:-cpu}
BUILD=$(build_of "$VARIANT")
VERSION=${BUILD#* }

# The wheel: "url sha256".
case "$VARIANT/$ARCH" in
    cpu/x86_64)
        WHEELS="$PYPI/a3/81/55845186c20cba59f614991f4065dea148e48eeb9749893768c85ce64327/onnxruntime-1.32.0-cp312-cp312-manylinux_2_28_x86_64.whl 99e1074c4b2197accd5073052a465361be17b89c093b8ffb6e6bd8f986c52df8" ;;
    cpu/aarch64)
        WHEELS="$PYPI/4a/8f/1e43fb994513c7c7a9c6965272ef89d963c1bd4080993a6267bf913701d1/onnxruntime-1.32.0-cp312-cp312-manylinux_2_28_aarch64.whl e36c187006e7a7c8b8d6d57f1a209dd63f52430dca6c282b177718ad6b841054" ;;
    openvino/x86_64)
        WHEELS="$PYPI/50/cf/17ba72de2df0fcba349937d2788f154397bbc2d1a2d67772a97e26f6bc5f/onnxruntime_openvino-1.24.1-cp312-cp312-manylinux_2_28_x86_64.whl d617fac2f59a6ab5ea59a788c3e1592240a129642519aaeaa774761dfe35150e" ;;
    *) echo "ONNX Runtime $VARIANT : pas de version pour $ARCH" >&2; exit 1 ;;
esac

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
STAGE=$WORK/stage
mkdir -p "$STAGE"

# Extracts the members of a wheel whose path matches a regular expression,
# flattened into a folder.
extract() { # wheel folder regex
    if command -v python3 > /dev/null; then
        python3 - "$@" <<'PY'
import os, re, sys, zipfile
wheel, folder, pattern = sys.argv[1:]
z = zipfile.ZipFile(wheel)
for name in z.namelist():
    if re.search(pattern, name) and not name.endswith("/"):
        with open(os.path.join(folder, os.path.basename(name)), "wb") as f:
            f.write(z.read(name))
PY
    elif command -v unzip > /dev/null; then
        local list
        list=$(unzip -Z1 "$1" | grep -E "$3" || true)
        [ -z "$list" ] || unzip -q -o -j "$1" $list -d "$2"
    else
        echo "python3 ou unzip est nécessaire" >&2
        return 1
    fi
}

n=0
while read -r url sha; do
    [ -n "$url" ] || continue
    n=$((n + 1))
    wheel=$WORK/$n.whl
    echo "  $(basename "$url")" >&2
    curl -fsSL --retry 3 -o "$wheel" "$url"
    echo "$sha  $wheel" | sha256sum -c --quiet \
        || { echo "empreinte incorrecte : $(basename "$url")" >&2; exit 1; }
    # ONNX Runtime: its libraries (not the Python module), licenses.
    extract "$wheel" "$STAGE" '^onnxruntime/capi/lib[^/]*\.so[.0-9]*$'
    extract "$wheel" "$STAGE" '^onnxruntime/(LICENSE|ThirdPartyNotices\.txt)$'
done <<< "$WHEELS"

mkdir -p "$OUT"
# The library under the name RustNVR looks for.
main=$(find "$STAGE" -maxdepth 1 -name "libonnxruntime.so.$VERSION" | head -n 1)
[ -n "$main" ] || { echo "pas de libonnxruntime.so.$VERSION dans le paquet" >&2; exit 1; }
install -m 0644 "$main" "$OUT/libonnxruntime.so"
case "$VARIANT" in
    openvino)
        # The provider and the OpenVINO runtime with its plugins (found next
        # to libopenvino), under the names they are loaded by; not the copies
        # of the wheel for linking (libopenvino.so, *.so.2025.x), its C API
        # nor the Python module.
        for f in "$STAGE"/lib*.so*; do
            case "$(basename "$f")" in
                libonnxruntime.so* | libopenvino_c.so* | *pybind* | libopenvino.so | libtbb.so | *.so.20[0-9][0-9].*) ;;
                *) install -m 0644 "$f" "$OUT/" ;;
            esac
        done
        ;;
esac
install -m 0644 "$STAGE/LICENSE" "$OUT/LICENSE-onnxruntime"
install -m 0644 "$STAGE/ThirdPartyNotices.txt" "$OUT/ThirdPartyNotices-onnxruntime.txt"
echo "$BUILD" > "$OUT/onnxruntime-build"
echo "$OUT/libonnxruntime.so (ONNX Runtime $VERSION, $VARIANT, $ARCH)"
