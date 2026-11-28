#!/usr/bin/env bash
# Fetches the compute driver of the Intel graphics chips (OpenCL, Level
# Zero), which OpenVINO needs to compute on them: Debian 13 does not have it
# (no intel-opencl-icd). The packages of Intel's own releases, the ones
# Frigate installs, checked against the same fixed SHA-256:
#   - the current runtime (Gen12 and later: 11th gen Core and later, N100,
#     Arc) and its graphics compiler;
#   - the legacy runtime (Gen8 to Gen11: 6th to 10th gen Core) and its
#     compiler, see https://github.com/intel/compute-runtime/blob/master/LEGACY_PLATFORMS.md
#
#   scripts/fetch-intel-compute.sh OUTPUT_FOLDER
#
# x86-64 only. Then, as root: apt-get install ocl-icd-libopencl1 OUTPUT_FOLDER/*.deb
set -euo pipefail

OUT=${1:?dossier de sortie attendu}
RUNTIME=https://github.com/intel/compute-runtime/releases/download
IGC=https://github.com/intel/intel-graphics-compiler/releases/download
# "URL SHA-256" per package.
PACKAGES="$RUNTIME/26.14.37833.4/libigdgmm12_22.9.0_amd64.deb 9d712f71c18baee076de9961dda71e8089291e1bd0deb5d649ab5ba5de114f97
$RUNTIME/26.14.37833.4/intel-opencl-icd_26.14.37833.4-0_amd64.deb 2e15eeb4fe9c1bba467a655967373eec6a20dd04cc7159de53c359f17ab53e41
$RUNTIME/26.14.37833.4/libze-intel-gpu1_26.14.37833.4-0_amd64.deb 34ce5791160d87ce6d54edb558a4030858ee1dad2afb067b9c5c58d4cde774c6
$IGC/v2.32.7/intel-igc-opencl-2_2.32.7+21184_amd64.deb 3c9bddbfe558279402bbeaabcf9c63b8de46b956b0ad9625415fd35dda53ad52
$IGC/v2.32.7/intel-igc-core-2_2.32.7+21184_amd64.deb 64e5230788e3a31e611e8d815a141b1facb91e5f0ef239233ef3f0614bfe3fd6
$RUNTIME/24.35.30872.36/intel-opencl-icd-legacy1_24.35.30872.36_amd64.deb bbe71e4f414259e06a10cde72c29a2bd78d41b2bb2f6f8463b1806797fe66e85
$RUNTIME/24.35.30872.36/intel-level-zero-gpu-legacy1_1.5.30872.36_amd64.deb 40dfbd15ab62de036a00824b304a2aa1fa2d81ad60ef83da09cfe3c5a80c429f
$IGC/igc-1.0.17537.24/intel-igc-opencl_1.0.17537.24_amd64.deb dd016400f87fa2b6a9fa9fbcca7eb4a2629174a29de679709f9bec5cede88b0e
$IGC/igc-1.0.17537.24/intel-igc-core_1.0.17537.24_amd64.deb c1e1ecdfe2064c047c552651cfdcdafc504f2033afafba65654338b880048b67"

mkdir -p "$OUT"
while read -r url sha; do
    [ -n "$url" ] || continue
    file=$OUT/$(basename "$url")
    if ! echo "$sha  $file" | sha256sum -c --quiet 2>/dev/null; then
        curl -fsSL --retry 3 -o "$file" "$url"
        echo "$sha  $file" | sha256sum -c --quiet \
            || { echo "empreinte incorrecte : $(basename "$url")" >&2; exit 1; }
    fi
done <<< "$PACKAGES"
echo "$OUT : pilote de calcul Intel (compute-runtime 26.14 et 24.35 legacy)"
