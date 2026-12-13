#!/bin/sh
set -eu

DATA_DIR="${KADR_DATA_DIR:-/data}"
TRANSCODE_TMP="${KADR_TRANSCODE_TEMP_DIR:-/tmp/kadr/transcodes}"

# Case 1: Rootless mode (operator explicitly passed --user uid:gid)
if [ "$(id -u)" -ne 0 ]; then
    mkdir -p "$TRANSCODE_TMP" 2>/dev/null || true
    if [ ! -d "$DATA_DIR" ] || [ ! -w "$DATA_DIR" ]; then
        echo "kadr-entrypoint: error: KADR_DATA_DIR ('$DATA_DIR') does not exist or is not writable by UID $(id -u):GID $(id -g)." >&2
        echo "kadr-entrypoint: ensure your bind-mounted host directory is writable by $(id -u):$(id -g) or start without --user and set PUID/PGID." >&2
        exit 1
    fi
    if [ "$#" -eq 0 ]; then
        exec /usr/local/bin/kadr
    elif [ "${1#-}" != "$1" ]; then
        exec /usr/local/bin/kadr "$@"
    else
        exec "$@"
    fi
fi

# Case 2: Standard container startup as root -> reconcile PUID/PGID & drop privileges via gosu
PUID="${PUID:-1000}"
PGID="${PGID:-1000}"

case "$PUID" in
    ''|*[!0-9]*)
        echo "kadr-entrypoint: error: PUID must be a numeric UID, got '$PUID'" >&2
        exit 1
        ;;
esac
case "$PGID" in
    ''|*[!0-9]*)
        echo "kadr-entrypoint: error: PGID must be a numeric GID, got '$PGID'" >&2
        exit 1
        ;;
esac

if [ "$(id -g kadr)" != "$PGID" ]; then
    groupmod -o -g "$PGID" kadr
fi
if [ "$(id -u kadr)" != "$PUID" ]; then
    usermod -o -u "$PUID" -g "$PGID" kadr
fi

mkdir -p "$DATA_DIR" "$TRANSCODE_TMP"
chown -R "${PUID}:${PGID}" "$TRANSCODE_TMP"

# Reconcile $DATA_DIR ownership only when top-level dir or kadr.db differs from PUID:PGID.
# NEVER touch /media or any library mount.
EXPECTED_UG="${PUID}:${PGID}"
NEEDS_CHOWN=0
if [ "$(stat -c '%u:%g' "$DATA_DIR")" != "$EXPECTED_UG" ]; then
    NEEDS_CHOWN=1
elif [ -e "$DATA_DIR/kadr.db" ] && [ "$(stat -c '%u:%g' "$DATA_DIR/kadr.db")" != "$EXPECTED_UG" ]; then
    NEEDS_CHOWN=1
elif [ -e "$DATA_DIR/jwt.secret" ] && [ "$(stat -c '%u:%g' "$DATA_DIR/jwt.secret")" != "$EXPECTED_UG" ]; then
    NEEDS_CHOWN=1
fi

if [ "$NEEDS_CHOWN" -eq 1 ]; then
    chown -R "${PUID}:${PGID}" "$DATA_DIR"
fi

# Auto-join /dev/dri render/video device groups for out-of-the-box VA-API hardware transcoding
if [ -d /dev/dri ]; then
    for dev in /dev/dri/renderD* /dev/dri/card*; do
        [ -e "$dev" ] || continue
        DEV_GID="$(stat -c '%g' "$dev" 2>/dev/null || true)"
        if [ -n "$DEV_GID" ] && [ "$DEV_GID" != "0" ]; then
            GRP_NAME="$(getent group "$DEV_GID" | cut -d: -f1 || true)"
            if [ -z "$GRP_NAME" ]; then
                GRP_NAME="kadr-dri-${DEV_GID}"
                groupadd -g "$DEV_GID" "$GRP_NAME" 2>/dev/null || true
            fi
            if [ -n "$GRP_NAME" ]; then
                usermod -a -G "$GRP_NAME" kadr 2>/dev/null || true
            fi
        fi
    done
fi

if [ "$#" -eq 0 ]; then
    exec gosu kadr /usr/local/bin/kadr
elif [ "${1#-}" != "$1" ]; then
    exec gosu kadr /usr/local/bin/kadr "$@"
else
    exec gosu kadr "$@"
fi
