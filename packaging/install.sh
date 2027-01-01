#!/usr/bin/env bash
# Installs or updates RustNVR on Linux x86-64 or ARM 64-bit (Raspberry Pi) with systemd (Debian, Ubuntu,
# a Proxmox LXC…) from the archive of a release: nothing to compile.
#
#   install.sh                     latest release, installed or updated
#   install.sh --version v2026.11.03
#   install.sh --archive rustnvr-2026.11.03-linux-x86_64.tar.gz
#
# Copied to /usr/local/bin/rustnvr-update: later updates are just
# `rustnvr-update`. The layout is the one of the guide
# (https://github.com/Guiyomee/RustNVR/wiki/EN-Debian):
#   /usr/local/bin/rustnvr, /usr/local/share/rustnvr/web, /etc/rustnvr
#   (config.toml, rustnvr.env), /var/lib/rustnvr (recordings, data).
# An update replaces the program and the interface only: the configuration,
# the settings made in the interface and the recordings are kept.
set -euo pipefail

# Where the releases are (GitHub, or a Gitea / Forgejo server) and the
# repository: given, else as at the installation (/var/lib/rustnvr-update/
# update.conf), else GitHub.
REPO=${RUSTNVR_REPO:-}
SOURCE=${RUSTNVR_SOURCE:-}
VERSION=""
ARCHIVE=""
START=1
ROOT=/
PORT=8080
FROM_REQUEST=0
RUN_REQUEST=""
INSTALL_RCLONE=0

usage() {
    sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'
    cat <<'EOF'

Options:
  --version vX.Y.Z   a given release (default: the latest)
  --archive FILE     a downloaded archive (its .sha256 next to it is checked)
  --repo OWNER/NAME  repository of the releases (default Guiyomee/RustNVR)
  --source URL       server of the repository: https://github.com (default), or
                     a Gitea / Forgejo server (https://gitea.example.org)
  --port N           port of the interface at the first installation (8080)
  --no-start         do not start (or restart) the service
  --root DIR         install under DIR instead of / (tests; no account, no service)
  --from-request     install the version asked from the interface (run as root
                     by rustnvr-update.service; see below)
  --install-rclone   install rclone, asked from the interface (run as root by
                     rustnvr-rclone.service; see below)
EOF
}

say() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31mErreur :\033[0m %s\n' "$*" >&2; exit 1; }
warn() { printf '\033[1;33mAttention :\033[0m %s\n' "$*"; }

while [ $# -gt 0 ]; do
    case "$1" in
        --version) VERSION=${2:?}; shift 2 ;;
        --archive) ARCHIVE=${2:?}; shift 2 ;;
        --repo) REPO=${2:?}; shift 2 ;;
        --source) SOURCE=${2:?}; shift 2 ;;
        --port) PORT=${2:?}; shift 2 ;;
        --no-start) START=0; shift ;;
        --root) ROOT=${2:?}; START=0; shift 2 ;;
        --from-request) FROM_REQUEST=1; shift ;;
        --run-request) RUN_REQUEST=${2:?}; shift 2 ;;
        --install-rclone) INSTALL_RCLONE=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) die "option inconnue : $1 (--help)" ;;
    esac
done

# --- Update asked from the interface --------------------------------------------
# RustNVR runs without root rights: it only writes the wanted version in
# REQUEST, and rustnvr-update.path starts this script as root with
# --from-request. Only a version tag is taken from the request: the server of
# the releases stays the one of /var/lib/rustnvr-update/update.conf (root's).
# The state and the output go to STATE_DIR, a folder of root that RustNVR
# reads but cannot write.
REQUEST=/var/lib/rustnvr/update-request
STATE_DIR=/var/lib/rustnvr-update
# Whether version $1 is older than $2, by their three numbers (`v` and the
# suffix of a pre-release left out). True too when one of them is not a
# version: what cannot be compared is refused.
older_version() {
    local a=${1#v} b=${2#v} i
    a=${a%%[-+]*} b=${b%%[-+]*}
    [[ $a =~ ^[0-9]{1,6}(\.[0-9]{1,6}){2}$ && $b =~ ^[0-9]{1,6}(\.[0-9]{1,6}){2}$ ]] || return 0
    local -a x y
    IFS=. read -r -a x <<<"$a"
    IFS=. read -r -a y <<<"$b"
    for i in 0 1 2; do
        ((10#${x[i]} == 10#${y[i]})) || { ((10#${x[i]} < 10#${y[i]})); return; }
    done
    return 1
}
write_state() {
    install -d -m 0755 "$STATE_DIR"
    printf 'state=%s\nversion=%s\nat=%s\n' "$1" "${2:-}" "$(date +%s)" > "$STATE_DIR/status.new"
    mv -f "$STATE_DIR/status.new" "$STATE_DIR/status"
}
if [ "$FROM_REQUEST" = 1 ]; then
    [ -e "$REQUEST" ] || [ -L "$REQUEST" ] || exit 0
    # A regular file only, not a link to a file of root. Anything else is
    # removed too: rustnvr-update.path would start this again and again.
    if [ -L "$REQUEST" ] || [ ! -f "$REQUEST" ]; then
        rm -rf "$REQUEST"
        write_state failed
        echo "demande refusée : ce n'est pas un fichier ordinaire" > "$STATE_DIR/log"
        exit 1
    fi
    WANTED=$(head -c 64 "$REQUEST" | tr -d '[:space:]')
    rm -f "$REQUEST"
    case "$WANTED" in
        v[0-9]*.[0-9]*.[0-9]*) ;;
        *) WANTED="" ;;
    esac
    if [ -z "$WANTED" ] || [ -n "$(printf '%s' "${WANTED#v}" | tr -d '0-9.')" ]; then
        write_state failed
        echo "demande refusée : ce n'est pas un numéro de version" > "$STATE_DIR/log"
        exit 1
    fi
    # Never back to an older version: its install.sh would run as root with
    # the holes fixed since. The rustnvr account writes the request, but not
    # the program asked here. Going back is for root, in a terminal
    # (rustnvr-update --version).
    INSTALLED=$(/usr/local/bin/rustnvr --version 2>/dev/null | awk '{print $2}' || true)
    if older_version "$WANTED" "$INSTALLED"; then
        write_state failed "$WANTED"
        echo "demande refusée : $WANTED est plus ancienne que la version installée (${INSTALLED:-inconnue}). Pour revenir en arrière : rustnvr-update --version $WANTED, en root dans un terminal" > "$STATE_DIR/log"
        exit 1
    fi
    # This file is replaced during the update: run from a copy.
    install -d -m 0755 "$STATE_DIR"
    install -m 0755 "$0" "$STATE_DIR/runner.sh"
    exec bash "$STATE_DIR/runner.sh" --run-request "$WANTED"
fi
# --- rclone asked from the interface ------------------------------------------
# The backups to online services need rclone, which RustNVR cannot install
# itself: it writes RCLONE_REQUEST (its content is not read) and
# rustnvr-rclone.path starts this script as root with --install-rclone, which
# installs the rclone package of the system and nothing else. The state and
# the output go to STATE_DIR (rclone-status, rclone-log); RustNVR finds
# rclone again by itself, without a restart.
RCLONE_REQUEST=/var/lib/rustnvr/rclone-request
if [ "$INSTALL_RCLONE" = 1 ]; then
    [ -e "$RCLONE_REQUEST" ] || [ -L "$RCLONE_REQUEST" ] || exit 0
    install -d -m 0755 "$STATE_DIR"
    install -m 0640 /dev/null "$STATE_DIR/rclone-log"
    getent group rustnvr >/dev/null && chgrp rustnvr "$STATE_DIR/rclone-log"
    RCLONE_OUTCOME=failed
    rclone_state() {
        printf 'state=%s\nat=%s\n' "$1" "$(date +%s)" > "$STATE_DIR/rclone-status.new"
        mv -f "$STATE_DIR/rclone-status.new" "$STATE_DIR/rclone-status"
    }
    # Written before the request goes: the interface always sees one of them.
    rclone_state running
    # Removed whatever it is: rustnvr-rclone.path would start this again
    # and again.
    rm -rf "$RCLONE_REQUEST"
    # Stopped (TimeoutStartSec, a restart) or failed: never left `running`.
    trap 'rclone_state "$RCLONE_OUTCOME"' EXIT
    trap 'exit 1' TERM INT HUP
    exec >>"$STATE_DIR/rclone-log" 2>&1
    # Whether the rclone installed is 1.56 or later (RustNVR needs its
    # configuration by steps); a version that cannot be read is accepted.
    rclone_recent() {
        local v
        v=$(rclone version 2>/dev/null | head -n 1 | sed -n 's/^rclone v\([0-9]*\)\.\([0-9]*\).*/\1 \2/p') || true
        [ -z "$v" ] && return 0
        set -- $v
        [ "$1" -gt 1 ] || { [ "$1" -eq 1 ] && [ "$2" -ge 56 ]; }
    }
    too_old() {
        echo "rclone $(rclone version 2>/dev/null | head -n 1 | awk '{print $2}') est trop ancien pour RustNVR (1.56 au moins) : installez-le depuis https://rclone.org/install/, en root"
        exit 1
    }
    if command -v rclone >/dev/null; then
        echo "rclone est déjà installé : $(command -v rclone)"
        rclone_recent || too_old
        RCLONE_OUTCOME=done
        exit 0
    fi
    if ! command -v apt-get >/dev/null; then
        echo "apt-get absent : installez rclone vous-même (https://rclone.org/install/)"
        exit 1
    fi
    echo "Installation du paquet rclone"
    # The automatic updates of the system may hold the lock a while.
    apt-get -o DPkg::Lock::Timeout=300 update -q || echo "apt-get update a échoué : on essaie quand même"
    if DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=300 install -y -q --no-install-recommends rclone \
        && command -v rclone >/dev/null; then
        rclone version 2>/dev/null | head -n 1 || true
        rclone_recent || too_old
        RCLONE_OUTCOME=done
        exit 0
    fi
    echo "rclone n'a pas pu être installé (apt install rclone, en root, pour voir le détail)"
    exit 1
fi
if [ -n "$RUN_REQUEST" ]; then
    VERSION=$RUN_REQUEST
    # Read by root and by RustNVR only (its group), not by everyone.
    install -m 0640 /dev/null "$STATE_DIR/log"
    getent group rustnvr >/dev/null && chgrp rustnvr "$STATE_DIR/log"
    exec >"$STATE_DIR/log" 2>&1
    write_state running "$VERSION"
fi

ARCH=$(uname -m)
case "$ARCH" in
    x86_64 | aarch64) ;;
    *) die "publié pour Linux x86-64 et ARM 64 bits seulement (ici : $ARCH ; sur un Raspberry Pi, il faut le système 64 bits)" ;;
esac
if [ "$ROOT" = / ] && [ "$(id -u)" -ne 0 ]; then
    die "à lancer en root (sudo $0)"
fi
for cmd in tar sha256sum install; do
    command -v "$cmd" >/dev/null || die "commande manquante : $cmd"
done
case "$PORT" in ''|*[!0-9]*) die "--port : un nombre attendu" ;; esac

BIN=$ROOT/usr/local/bin
SHARE=$ROOT/usr/local/share/rustnvr
ETC=$ROOT/etc/rustnvr
VAR=$ROOT/var/lib/rustnvr
UNIT=$ROOT/etc/systemd/system/rustnvr.service
# Where the releases come from, for the next updates: in a folder of root.
# /etc/rustnvr and /var/lib/rustnvr belong to the rustnvr account (the
# interface saves its settings there), which may replace any file in them:
# root takes nothing from them that it would trust (a server, a script).
UPDATE_CONF=$ROOT/var/lib/rustnvr-update/update.conf
OLD_UPDATE_CONF=$ETC/update.conf
# A file of root only: not a link, not a file the rustnvr account put there.
root_file() {
    [ -f "$1" ] && [ ! -L "$1" ] && [ "$(stat -c %u "$1")" = 0 ]
}
CONF=""
if [ -f "$UPDATE_CONF" ]; then
    CONF=$UPDATE_CONF
elif root_file "$OLD_UPDATE_CONF"; then
    # Installations before 2026.12: the file written by install.sh, if it
    # is still the one of root.
    CONF=$OLD_UPDATE_CONF
fi
if { [ -z "$SOURCE" ] || [ -z "$REPO" ]; } && [ -n "$CONF" ]; then
    SOURCE=${SOURCE:-$(sed -n 's/^RUSTNVR_SOURCE=//p' "$CONF")}
    REPO=${REPO:-$(sed -n 's/^RUSTNVR_REPO=//p' "$CONF")}
fi
SOURCE=${SOURCE:-https://github.com}
SOURCE=${SOURCE%/}
REPO=${REPO:-Guiyomee/RustNVR}
WORK=$(mktemp -d)
# Files written for /etc/rustnvr are prepared in a folder of root on the same
# file system, then renamed into place: a rename never follows a link the
# rustnvr account may have put in their place (`mv -T`: not even a link to a
# folder, which plain `mv` would move the file into).
install -d -m 0755 "$ROOT/etc"
STAGE=$(mktemp -d "$ROOT/etc/.rustnvr-install.XXXXXX")
finish() {
    local code=$?
    rm -rf "$WORK" "$STAGE"
    if [ -n "$RUN_REQUEST" ]; then
        if [ "$code" = 0 ]; then write_state done "$VERSION"; else write_state failed "$VERSION"; fi
    fi
}
trap finish EXIT

# Address of the latest release, in the API of the server.
latest_url() {
    if [ "$SOURCE" = https://github.com ]; then
        echo "https://api.github.com/repos/$REPO/releases/latest"
    else
        echo "$SOURCE/api/v1/repos/$REPO/releases/latest"
    fi
}

# --- The archive ------------------------------------------------------------
if [ -z "$ARCHIVE" ]; then
    command -v curl >/dev/null || die "curl est nécessaire (apt install curl)"
    if [ -z "$VERSION" ]; then
        say "Recherche de la dernière version sur $SOURCE/$REPO"
        VERSION=$(curl -fsSL "$(latest_url)" \
            | sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)
        [ -n "$VERSION" ] || die "aucune version publiée trouvée sur $SOURCE/$REPO"
    fi
    NAME="rustnvr-${VERSION#v}-linux-$ARCH.tar.gz"
    URL="$SOURCE/$REPO/releases/download/$VERSION/$NAME"
    say "Téléchargement de $NAME"
    curl -fsSL -o "$WORK/$NAME" "$URL" || die "téléchargement impossible : $URL"
    curl -fsSL -o "$WORK/$NAME.sha256" "$URL.sha256" || die "empreinte introuvable : $URL.sha256"
    ARCHIVE=$WORK/$NAME
fi
[ -f "$ARCHIVE" ] || die "archive introuvable : $ARCHIVE"
[ -f "$ARCHIVE.sha256" ] || die "empreinte introuvable : $ARCHIVE.sha256"
say "Vérification de l'empreinte SHA-256"
(cd "$(dirname "$ARCHIVE")" && sha256sum -c --quiet "$(basename "$ARCHIVE").sha256") \
    || die "empreinte incorrecte : archive abîmée ou modifiée"
tar -xzf "$ARCHIVE" -C "$WORK"
SRC=$(find "$WORK" -mindepth 1 -maxdepth 1 -type d -name 'rustnvr-*' | head -n 1)
[ -n "$SRC" ] && [ -x "$SRC/bin/rustnvr" ] || die "archive inattendue (pas de bin/rustnvr)"
NEW_VERSION=$("$SRC/bin/rustnvr" --version 2>/dev/null | awk '{print $2}') \
    || die "le programme de l'archive ne démarre pas sur ce système"

# The install.sh of the archive does the installation when it differs from
# this one (the rustnvr-update of the previous version): a fix of the
# installation (rights of the service, devices…) applies with the update that
# brings it, not one update later. It runs as a child: this script keeps its
# folder to remove and the state of an update asked from the interface. The
# whole block is read before it runs: the child replaces this file.
if [ -z "${RUSTNVR_HANDED_OVER:-}" ] && [ -f "$SRC/install.sh" ] && ! cmp -s "$SRC/install.sh" "$0"; then
    HANDOVER=(--archive "$ARCHIVE" --port "$PORT")
    if [ "$ROOT" != / ]; then
        HANDOVER+=(--root "$ROOT")
    elif [ "$START" = 0 ]; then
        HANDOVER+=(--no-start)
    fi
    code=0
    RUSTNVR_HANDED_OVER=1 RUSTNVR_SOURCE=$SOURCE RUSTNVR_REPO=$REPO \
        bash "$SRC/install.sh" "${HANDOVER[@]}" || code=$?
    exit "$code"
fi

FIRST=1
[ -x "$BIN/rustnvr" ] && FIRST=0
OLD_VERSION=""
[ "$FIRST" = 0 ] && OLD_VERSION=$("$BIN/rustnvr" --version 2>/dev/null | awk '{print $2}' || true)

systemd_running() {
    [ "$ROOT" = / ] && command -v systemctl >/dev/null && [ -d /run/systemd/system ]
}

# --- Account and folders (first installation) --------------------------------
if [ "$ROOT" = / ] && ! id rustnvr >/dev/null 2>&1; then
    say "Création du compte système rustnvr"
    useradd --system --home-dir /var/lib/rustnvr --shell /usr/sbin/nologin rustnvr
fi
install -d -m 0755 "$BIN" "$SHARE"
# The folders of the rustnvr account, made if missing. Never through a
# symbolic link: `install -d` or `chown` would change the folder it points
# to (anywhere on the system) instead. A link is left as it is (recordings
# on another disk, say): `chown -h` below changes the link only.
install -d -m 0755 "$(dirname "$ETC")" "$(dirname "$VAR")"
for dir in "$ETC" "$VAR" "$VAR/recordings" "$VAR/data"; do
    [ -L "$dir" ] || [ -d "$dir" ] || mkdir -m 0750 "$dir"
done
if [ "$ROOT" = / ]; then
    chown -h rustnvr:rustnvr "$ETC" "$VAR" "$VAR/recordings" "$VAR/data"
    # The graphics card (H.264 conversions on VAAPI), when the machine has
    # one; a Google Coral (plugdev: USB, by the udev rule below; apex: PCIe).
    for group in render video plugdev apex; do
        getent group "$group" >/dev/null && usermod -a -G "$group" rustnvr
    done
fi

# --- Program and interface ----------------------------------------------------
if [ "$FIRST" = 0 ] && systemd_running && systemctl is-active --quiet rustnvr; then
    say "Arrêt du service (les segments en cours sont terminés)"
    systemctl stop rustnvr
fi
say "Installation de RustNVR $NEW_VERSION"
install -m 0755 "$SRC/bin/rustnvr" "$BIN/rustnvr.new"
mv -f "$BIN/rustnvr.new" "$BIN/rustnvr"
rm -rf "$SHARE/web.new"
cp -r "$SRC/share/web" "$SHARE/web.new"
rm -rf "$SHARE/web.old"
[ -d "$SHARE/web" ] && mv "$SHARE/web" "$SHARE/web.old"
mv "$SHARE/web.new" "$SHARE/web"
rm -rf "$SHARE/web.old"
install -m 0644 "$SRC/config.example.toml" "$SHARE/config.example.toml"
# ONNX Runtime (object recognition 2 to 4 times faster than tract), when the
# archive has it; RustNVR finds it in /usr/local/lib/rustnvr.
if [ -f "$SRC/lib/libonnxruntime.so" ]; then
    install -d -m 0755 "$ROOT/usr/local/lib/rustnvr"
    install -m 0644 "$SRC/lib/libonnxruntime.so" "$ROOT/usr/local/lib/rustnvr/libonnxruntime.so.new"
    mv -f "$ROOT/usr/local/lib/rustnvr/libonnxruntime.so.new" "$ROOT/usr/local/lib/rustnvr/libonnxruntime.so"
    for f in LICENSE-onnxruntime ThirdPartyNotices-onnxruntime.txt; do
        [ -f "$SRC/$f" ] && install -m 0644 "$SRC/$f" "$SHARE/$f"
    done
fi
# Google Coral (object recognition on an Edge TPU), when the archive has it:
# TensorFlow Lite and libedgetpu next to ONNX Runtime; libedgetpu needs
# libusb-1.0.
for lib in libtensorflowlite_c.so libedgetpu.so.1; do
    [ -f "$SRC/lib/$lib" ] || continue
    install -d -m 0755 "$ROOT/usr/local/lib/rustnvr"
    install -m 0644 "$SRC/lib/$lib" "$ROOT/usr/local/lib/rustnvr/$lib.new"
    mv -f "$ROOT/usr/local/lib/rustnvr/$lib.new" "$ROOT/usr/local/lib/rustnvr/$lib"
done
for f in LICENSE-tensorflow ThirdPartyNotices-tensorflow-lite.txt LICENSE-libedgetpu; do
    [ -f "$SRC/$f" ] && install -m 0644 "$SRC/$f" "$SHARE/$f"
done
if [ "$ROOT" = / ] && [ -f "$SRC/lib/libedgetpu.so.1" ] && ! ldconfig -p 2>/dev/null | grep -q 'libusb-1\.0\.so\.0'; then
    if command -v apt-get >/dev/null; then
        say "Installation de libusb (Google Coral USB)"
        DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends libusb-1.0-0 >/dev/null \
            || warn "libusb-1.0-0 non installé : le Coral USB ne pourra pas servir (apt install libusb-1.0-0)"
    else
        warn "libusb-1.0 absent : nécessaire au Coral USB"
    fi
fi
# The udev rule of the Coral USB (group plugdev), on a machine with udev; in
# a container (LXC, Docker), the rule goes on the host instead.
if [ "$ROOT" = / ] && [ -f "$SRC/60-rustnvr-coral.rules" ] && [ -d /etc/udev/rules.d ] \
    && ! { command -v systemd-detect-virt >/dev/null && systemd-detect-virt --container --quiet; }; then
    getent group plugdev >/dev/null || groupadd --system plugdev
    id rustnvr >/dev/null 2>&1 && usermod -a -G plugdev rustnvr
    install -m 0644 "$SRC/60-rustnvr-coral.rules" /etc/udev/rules.d/60-rustnvr-coral.rules
    if command -v udevadm >/dev/null; then
        udevadm control --reload-rules 2>/dev/null || true
        udevadm trigger --subsystem-match=usb 2>/dev/null || true
    fi
fi
# This script, for the next updates.
install -m 0755 "$SRC/install.sh" "$BIN/rustnvr-update"
# Also reachable from /usr/bin: `pct enter` / `pct exec` (Proxmox) and some
# sudo or cron setups give a PATH without /usr/local/bin. A real file there
# (another package) is left alone.
if [ "$ROOT" = / ]; then
    for cmd in rustnvr rustnvr-update; do
        if [ -L "/usr/bin/$cmd" ] || [ ! -e "/usr/bin/$cmd" ]; then
            ln -sfn "/usr/local/bin/$cmd" "/usr/bin/$cmd"
        fi
    done
fi
# Where it came from, for the next `rustnvr-update` (see UPDATE_CONF).
install -d -m 0755 "$(dirname "$UPDATE_CONF")"
printf 'RUSTNVR_SOURCE=%s\nRUSTNVR_REPO=%s\n' "$SOURCE" "$REPO" > "$UPDATE_CONF.new"
mv -f "$UPDATE_CONF.new" "$UPDATE_CONF"
rm -f "$OLD_UPDATE_CONF"
install -d -m 0755 "$(dirname "$UNIT")"
install -m 0644 "$SRC/rustnvr.service" "$UNIT"
# Updates asked from the interface (archives from 2026.11.10 on carry them),
# rclone asked from the interface.
for unit in rustnvr-update.path rustnvr-update.service rustnvr-rclone.path rustnvr-rclone.service; do
    [ -f "$SRC/$unit" ] && install -m 0644 "$SRC/$unit" "$(dirname "$UNIT")/$unit"
done
# A graphics card (H.264 conversions), a webcam (USB cameras) or a Google
# Coral (object recognition): the service must see /dev (PrivateDevices=yes
# hides it); the rest of the hardening stays. Checked again at each update:
# a device added later is picked up.
# A Coral: USB before (1a6e:089a) or after (18d1:9302) its first use, PCIe
# (/dev/apex_N), or a container given the USB bus (rustnvr-lxc.sh --coral,
# the Coral maybe not plugged in yet): an LXC has no /dev/bus/usb otherwise.
has_coral() {
    local d
    compgen -G "$ROOT/dev/apex_*" >/dev/null && return 0
    for d in "$ROOT"/sys/bus/usb/devices/*; do
        case "$(cat "$d/idVendor" 2>/dev/null):$(cat "$d/idProduct" 2>/dev/null)" in
            1a6e:089a | 18d1:9302) return 0 ;;
        esac
    done
    [ -d "$ROOT/dev/bus/usb" ] && [ "$ROOT" = / ] && systemd-detect-virt -cq 2>/dev/null
}
DROPIN=$UNIT.d/devices.conf
if compgen -G "$ROOT/dev/dri/renderD*" >/dev/null || compgen -G "$ROOT/dev/nvidia[0-9]*" >/dev/null \
    || compgen -G "$ROOT/dev/video*" >/dev/null || has_coral; then
    install -d -m 0755 "$UNIT.d"
    printf '%s\n' "# Written by install.sh: a graphics card, a webcam or a Google Coral is present." \
        "[Service]" "PrivateDevices=no" > "$DROPIN"
    say "Carte graphique, webcam ou Google Coral présent : accès à /dev donné au service"
else
    rm -f "$DROPIN"
fi

# --- Configuration (first installation only) ----------------------------------
PASSWORD=""
if [ ! -f "$ETC/config.toml" ]; then
    say "Configuration de départ dans /etc/rustnvr"
    cat > "$STAGE/config.toml" <<EOF
# RustNVR configuration (all options: /usr/local/share/rustnvr/config.example.toml).
# Cameras, storage destinations, MQTT and AI are set in the web interface:
# they are saved next to this file (*.ui.toml).

[storage]
recordings_dir = "/var/lib/rustnvr/recordings"
# Database, thumbnails, H.264 copies, exports.
data_dir = "/var/lib/rustnvr/data"

[web]
listen = "0.0.0.0:$PORT"
static_dir = "/usr/local/share/rustnvr/web"
# First administrator account; its password is in rustnvr.env.
username = "admin"
password_env = "RUSTNVR_WEB_PASSWORD"
# HTTPS with a certificate made for this machine (the browser warns once).
tls_self_signed = true
EOF
    chmod 0640 "$STAGE/config.toml"
    mv -fT "$STAGE/config.toml" "$ETC/config.toml"
fi
if [ ! -f "$ETC/rustnvr.env" ]; then
    PASSWORD=${RUSTNVR_WEB_PASSWORD:-$(tr -dc 'A-Za-z0-9' </dev/urandom 2>/dev/null | head -c 20 || true)}
    install -m 0600 /dev/null "$STAGE/rustnvr.env"
    printf 'RUSTNVR_WEB_PASSWORD=%s\n' "$PASSWORD" > "$STAGE/rustnvr.env"
    mv -fT "$STAGE/rustnvr.env" "$ETC/rustnvr.env"
fi
# The variables of rustnvr.env (NAME=value lines, quotes as systemd reads an
# EnvironmentFile), NUL-separated, without running anything: the file is in
# a folder the rustnvr account may write, and this script runs as root.
env_file() {
    local line key value
    [ -f "$1" ] || return 0
    while IFS= read -r line || [ -n "$line" ]; do
        line=${line#"${line%%[![:space:]]*}"}
        case "$line" in '' | '#'* | ';'*) continue ;; esac
        line=${line#export }
        key=${line%%=*}
        [ "$key" != "$line" ] || continue
        case "$key" in '' | [0-9]* | *[!A-Za-z0-9_]*) continue ;; esac
        value=${line#*=}
        case "$value" in
            \"*\") value=${value#\"}; value=${value%\"} ;;
            \'*\') value=${value#\'}; value=${value%\'} ;;
        esac
        printf '%s=%s\0' "$key" "$value"
    done < "$1"
}
if [ "$ROOT" = / ]; then
    chown -h rustnvr:rustnvr "$ETC/config.toml"
    say "Vérification de la configuration"
    mapfile -d '' -t ENV_VARS < <(env_file "$ETC/rustnvr.env")
    # As the rustnvr account, which runs the service: config.toml and the
    # files next to it are its own, so root reads nothing through them.
    (cd / && runuser -u rustnvr -- env "${ENV_VARS[@]}" "$BIN/rustnvr" check-config -c "$ETC/config.toml") >/dev/null \
        || die "configuration refusée : /usr/local/bin/rustnvr check-config -c /etc/rustnvr/config.toml"
fi

# --- Service -------------------------------------------------------------------
# Address of the interface: config.toml, unless RUSTNVR_WEB_LISTEN replaces it.
LISTEN=$(sed -n 's/^listen *= *"\(.*\)"/\1/p' "$ETC/config.toml" | head -n 1)
ENV_LISTEN=$(sed -n 's/^RUSTNVR_WEB_LISTEN=//p' "$ETC/rustnvr.env" 2>/dev/null | tr -d '"' | head -n 1)
[ -n "$ENV_LISTEN" ] && LISTEN=$ENV_LISTEN
PORT_NOW=${LISTEN##*:}
LISTEN_HOST=${LISTEN%:*}
LISTEN_HOST=${LISTEN_HOST#[}
LISTEN_HOST=${LISTEN_HOST%]}
case "$LISTEN_HOST" in ''|0.0.0.0|::) LISTEN_HOST=127.0.0.1 ;; esac
# Whether the interface accepts connections, for up to 20 s.
listening() {
    for _ in $(seq 1 20); do
        (exec 3<>"/dev/tcp/$LISTEN_HOST/$PORT_NOW") 2>/dev/null && return 0
        sleep 1
    done
    return 1
}
LISTENING=unknown
if [ "$START" = 1 ] && systemd_running; then
    systemctl daemon-reload
    systemctl enable --quiet rustnvr
    for unit in rustnvr-update.path rustnvr-rclone.path; do
        if [ -f "/etc/systemd/system/$unit" ]; then
            systemctl enable --quiet --now "$unit"
        fi
    done
    systemctl restart rustnvr
    say "Service démarré (journaux : journalctl -u rustnvr -f)"
    if listening; then
        LISTENING=yes
    else
        LISTENING=no
        warn "l'interface ne répond pas sur le port ${PORT_NOW:-?} : dernières lignes du journal"
        journalctl -u rustnvr -n 15 --no-pager -o cat 2>/dev/null | sed 's/^/    /' || true
    fi
elif [ "$START" = 1 ]; then
    say "systemd ne tourne pas ici : démarrez RustNVR vous-même"
fi
command -v ffmpeg >/dev/null || [ "$ROOT" != / ] \
    || say "FFmpeg absent : détection de mouvement et captures indisponibles (apt install ffmpeg)"

# --- Summary -------------------------------------------------------------------
IP=$(hostname -I 2>/dev/null | awk '{print $1}')
echo
if [ "$FIRST" = 1 ]; then
    echo "RustNVR $NEW_VERSION est installé."
else
    echo "RustNVR mis à jour : ${OLD_VERSION:-?} → $NEW_VERSION (configuration et enregistrements gardés)."
fi
if [ "$LISTENING" = no ]; then
    echo "  Interface : PAS JOIGNABLE pour l'instant (voir le journal ci-dessus,"
    echo "              journalctl -u rustnvr -n 50), prévue sur https://${IP:-<adresse>}:${PORT_NOW:-$PORT}/"
else
    echo "  Interface : https://${IP:-<adresse>}:${PORT_NOW:-$PORT}/"
fi
if [ -n "$PASSWORD" ]; then
    echo "  Compte    : admin"
    echo "  Mot de passe : $PASSWORD"
    echo "  (gardé dans /etc/rustnvr/rustnvr.env ; changez-le ensuite dans l'interface)"
fi
echo "  Mise à jour : rustnvr-update"
