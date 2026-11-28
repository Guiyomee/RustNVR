#!/usr/bin/env bash
# Fetches the Edge TPU runtime (Google Coral) for the release archives and
# the Docker image: libedgetpu 16.0, built against TensorFlow 2.17.1 by
# feranick/libedgetpu (Google's own packages are no longer updated), the
# package Frigate uses, checked against the same fixed SHA-256, then reduced
# to:
#   libedgetpu.so.1, LICENSE-libedgetpu (Apache-2.0, from the package)
#
#   scripts/fetch-libedgetpu.sh x86_64|aarch64 OUTPUT_FOLDER
#
# The « max » build runs the Edge TPU at its full clock (the fastest, and
# the warmest: a USB Coral gets hot). It needs libusb-1.0 on the system
# (package libusb-1.0-0), installed by packaging/install.sh.
# RUSTNVR_EDGETPU_DEB: a local copy of the package instead of downloading it
# (still checked).
set -euo pipefail

ARCH=${1:?architecture attendue : x86_64 ou aarch64}
OUT=${2:?dossier de sortie attendu}
RELEASE=16.0TF2.17.1-1
case "$ARCH" in
    x86_64)
        DEB=libedgetpu1-max_16.0tf2.17.1-1.bookworm_amd64.deb
        SHA=63fd00989d29160fa9894e115156a9abe456e88751fc9be89d26e4696200441b ;;
    aarch64)
        DEB=libedgetpu1-max_16.0tf2.17.1-1.bookworm_arm64.deb
        SHA=eab8aa4576b4dbf738135d8094f32270b24117f77147d25cbe0f49d0144d85f2 ;;
    *) echo "architecture inconnue : $ARCH" >&2; exit 1 ;;
esac
URL=https://github.com/feranick/libedgetpu/releases/download/$RELEASE/$DEB

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
if [ -n "${RUSTNVR_EDGETPU_DEB:-}" ]; then
    cp "$RUSTNVR_EDGETPU_DEB" "$WORK/edgetpu.deb"
else
    curl -fsSL --retry 3 -o "$WORK/edgetpu.deb" "$URL"
fi
echo "$SHA  $WORK/edgetpu.deb" | sha256sum -c --quiet \
    || { echo "empreinte incorrecte pour $DEB" >&2; exit 1; }

# A .deb is an ar archive holding data.tar.*; dpkg-deb when there is one.
mkdir -p "$WORK/root"
if command -v dpkg-deb > /dev/null; then
    dpkg-deb -x "$WORK/edgetpu.deb" "$WORK/root"
else
    (cd "$WORK" && ar x edgetpu.deb)
    tar -xf "$WORK"/data.tar.* -C "$WORK/root"
fi
LIB=$(find "$WORK/root" -name 'libedgetpu.so.1*' -type f | head -n 1)
[ -n "$LIB" ] || { echo "$DEB : pas de libedgetpu.so.1" >&2; exit 1; }
COPYRIGHT=$(find "$WORK/root" -path '*/doc/*' -name copyright -type f | head -n 1)

mkdir -p "$OUT"
install -m 0644 "$LIB" "$OUT/libedgetpu.so.1"
if [ -n "$COPYRIGHT" ]; then
    install -m 0644 "$COPYRIGHT" "$OUT/LICENSE-libedgetpu"
else
    printf 'libedgetpu %s (%s)\nApache License 2.0: https://github.com/feranick/libedgetpu/blob/master/LICENSE\n' "$RELEASE" "$URL" > "$OUT/LICENSE-libedgetpu"
fi
echo "$OUT/libedgetpu.so.1 (libedgetpu $RELEASE, $ARCH)"
