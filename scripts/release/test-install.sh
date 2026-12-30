#!/usr/bin/env bash
# Inside a Debian container (scripts/release.sh): installs the archive of
# /dist as a first installation, starts it as the service would, checks the
# API and the interface, then updates it in place (configuration kept).
set -euo pipefail
# The archive of this machine (x86_64, or aarch64 emulated by QEMU).
ARCHIVE=$(ls /dist/*-linux-"$(uname -m)".tar.gz)
apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends curl ca-certificates ffmpeg >/dev/null
tar -xzf "$ARCHIVE" -C /tmp
RUSTNVR_WEB_PASSWORD=essai-local-1234 bash /tmp/rustnvr-*/install.sh --archive "$ARCHIVE" --no-start | tail -n 3
set -a; . /etc/rustnvr/rustnvr.env; set +a
runuser -u rustnvr -- /usr/local/bin/rustnvr run -c /etc/rustnvr/config.toml >/tmp/run.log 2>&1 &
for _ in $(seq 1 30); do curl -fsk https://127.0.0.1:8080/api/v1/health >/dev/null 2>&1 && break; sleep 1; done
curl -fsk https://127.0.0.1:8080/api/v1/health | grep -q '"ok"' || { cat /tmp/run.log; echo "ÉCHEC : API muette"; exit 1; }
curl -fsk https://127.0.0.1:8080/ | grep -q "<title>" || { echo "ÉCHEC : interface absente"; exit 1; }
if grep -q "cannot open the database" /tmp/run.log; then echo "ÉCHEC : base refusée"; exit 1; fi
echo "# kept" >> /etc/rustnvr/config.toml
bash /usr/local/bin/rustnvr-update --archive "$ARCHIVE" --no-start | tail -n 1
tail -n 1 /etc/rustnvr/config.toml | grep -q "# kept" || { echo "ÉCHEC : configuration perdue à la mise à jour"; exit 1; }
# The rustnvr account (code run by RustNVR or FFmpeg) cannot become root
# through the update, which runs as root (GitHub PR #40).
as_rustnvr() { runuser -u rustnvr -- sh -c "$1"; }
[ -f /var/lib/rustnvr-update/update.conf ] && [ ! -e /etc/rustnvr/update.conf ] \
    || { echo "ÉCHEC : update.conf pas dans /var/lib/rustnvr-update"; exit 1; }
cp /var/lib/rustnvr-update/update.conf /tmp/update.conf.before
# A rustnvr.env holding commands, a server of its own, the recordings moved
# to a folder of root (as on another disk) through a link.
as_rustnvr 'rm -f /etc/rustnvr/rustnvr.env; printf "%s\n" "RUSTNVR_WEB_PASSWORD=essai-local-1234" \
    "RUSTNVR_A=\$(touch /tmp/pwned-a)" "RUSTNVR_B=\"\`touch /tmp/pwned-b\`\"" "touch /tmp/pwned-c" \
    "export RUSTNVR_C=\"x\"; touch /tmp/pwned-d" > /etc/rustnvr/rustnvr.env
    printf "RUSTNVR_SOURCE=http://autre.invalid\nRUSTNVR_REPO=x/y\n" > /etc/rustnvr/update.conf'
mkdir -m 0700 /opt/disk /opt/conf.d
as_rustnvr 'mv /var/lib/rustnvr/recordings /var/lib/rustnvr/recordings.old && ln -s /opt/disk /var/lib/rustnvr/recordings'
bash /usr/local/bin/rustnvr-update --archive "$ARCHIVE" --no-start >/tmp/up.log 2>&1 \
    || { tail -n 5 /tmp/up.log; echo "ÉCHEC : mise à jour refusée (rustnvr.env piégé ou enregistrements par un lien)"; exit 1; }
ls /tmp/pwned-* 2>/dev/null && { echo "ÉCHEC : rustnvr.env exécuté en root"; exit 1; }
cmp -s /tmp/update.conf.before /var/lib/rustnvr-update/update.conf \
    || { echo "ÉCHEC : serveur des mises à jour pris dans /etc/rustnvr"; exit 1; }
[ "$(stat -c %U:%a /opt/disk)" = root:700 ] || { echo "ÉCHEC : chown à travers un lien"; exit 1; }
# config.toml replaced by a link to a folder of root, then to /etc/shadow.
as_rustnvr 'mv /etc/rustnvr/config.toml /etc/rustnvr/config.keep && ln -s /opt/conf.d /etc/rustnvr/config.toml'
bash /usr/local/bin/rustnvr-update --archive "$ARCHIVE" --no-start >/tmp/up.log 2>&1 || true
[ ! -e /opt/conf.d/config.toml ] || { echo "ÉCHEC : fichier écrit dans le dossier visé par un lien"; exit 1; }
SHADOW=$(stat -c %U:%G:%a /etc/shadow)
as_rustnvr 'rm -f /etc/rustnvr/config.toml && ln -s /etc/shadow /etc/rustnvr/config.toml'
bash /usr/local/bin/rustnvr-update --archive "$ARCHIVE" --no-start >/tmp/up.log 2>&1 || true
[ "$(stat -c %U:%G:%a /etc/shadow)" = "$SHADOW" ] || { echo "ÉCHEC : /etc/shadow donné au compte rustnvr"; exit 1; }
as_rustnvr 'rm -f /etc/rustnvr/config.toml && mv /etc/rustnvr/config.keep /etc/rustnvr/config.toml'
# Updates asked from the interface: the root units are installed, and a
# request that is not a version (or a link) is refused without installing.
for unit in rustnvr-update.path rustnvr-update.service; do
    [ -f "/etc/systemd/system/$unit" ] || { echo "ÉCHEC : $unit pas installée"; exit 1; }
done
echo "v1; rm -rf /" > /var/lib/rustnvr/update-request
if bash /usr/local/bin/rustnvr-update --from-request; then echo "ÉCHEC : demande invalide acceptée"; exit 1; fi
[ ! -e /var/lib/rustnvr/update-request ] || { echo "ÉCHEC : demande invalide gardée"; exit 1; }
grep -q '^state=failed' /var/lib/rustnvr-update/status || { echo "ÉCHEC : état de la demande invalide"; exit 1; }
# Nor an older version, still published: its install.sh would run as root.
as_rustnvr 'echo v2026.12.01 > /var/lib/rustnvr/update-request'
if bash /usr/local/bin/rustnvr-update --from-request; then echo "ÉCHEC : version plus ancienne acceptée"; exit 1; fi
grep -q 'plus ancienne' /var/lib/rustnvr-update/log || { echo "ÉCHEC : raison du refus absente"; exit 1; }
[ ! -e /var/lib/rustnvr/update-request ] || { echo "ÉCHEC : demande plus ancienne gardée"; exit 1; }
ln -s /etc/shadow /var/lib/rustnvr/update-request
if bash /usr/local/bin/rustnvr-update --from-request; then echo "ÉCHEC : lien symbolique accepté"; exit 1; fi
[ ! -e /var/lib/rustnvr/update-request ] && [ ! -L /var/lib/rustnvr/update-request ] || { echo "ÉCHEC : lien symbolique gardé"; exit 1; }
[ -f /etc/shadow ] || { echo "ÉCHEC : la cible du lien a été touchée"; exit 1; }
# ONNX Runtime, when the archive has it: installed, and every library it
# needs is on this Debian.
if tar -tzf "$ARCHIVE" | grep -q '/lib/libonnxruntime.so$'; then
    ORT=/usr/local/lib/rustnvr/libonnxruntime.so
    [ -f "$ORT" ] || { echo "ÉCHEC : ONNX Runtime pas installé"; exit 1; }
    if ldd "$ORT" | grep -q "not found"; then ldd "$ORT"; echo "ÉCHEC : ONNX Runtime incomplet"; exit 1; fi
fi
# Found without /usr/local/bin in the PATH (as under `pct enter`).
env PATH=/sbin:/bin:/usr/sbin:/usr/bin rustnvr --version >/dev/null || { echo "ÉCHEC : rustnvr hors de /usr/bin"; exit 1; }
echo "OK : $(/usr/local/bin/rustnvr --version), $(. /etc/os-release; echo "$PRETTY_NAME")"
