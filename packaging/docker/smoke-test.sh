#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 1 ]; then
    echo "Usage: $0 <docker_image_tag>" >&2
    exit 1
fi

IMAGE="$1"
TMP_DATA="$(mktemp -d -t kadr-docker-smoke-data-XXXXXX)"
TMP_MEDIA="$(mktemp -d -t kadr-docker-smoke-media-XXXXXX)"
CONTAINER_NAME="kadr-smoke-$$"

cleanup() {
    docker rm -f "${CONTAINER_NAME}" >/dev/null 2>&1 || true
    rm -rf "${TMP_DATA}" "${TMP_MEDIA}" 2>/dev/null || true
}
trap cleanup EXIT

echo "Starting smoke container '${CONTAINER_NAME}' from image '${IMAGE}'..."
docker run -d \
    --name "${CONTAINER_NAME}" \
    -p 127.0.0.1::8492 \
    -e PUID=1001 \
    -e PGID=1001 \
    -e KADR_ADMIN_USER=dockeradmin \
    -e KADR_ADMIN_PIN=4829 \
    -v "${TMP_DATA}:/data" \
    -v "${TMP_MEDIA}:/media:ro" \
    "${IMAGE}" >/dev/null

echo "Waiting for container HEALTHCHECK to report 'healthy'..."
DEADLINE=$((SECONDS + 45))
STATUS="starting"
while [ "${SECONDS}" -lt "${DEADLINE}" ]; do
    STATUS="$(docker inspect --format='{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "${CONTAINER_NAME}" 2>/dev/null || echo "missing")"
    if [ "${STATUS}" = "healthy" ]; then
        break
    fi
    RUNNING="$(docker inspect --format='{{.State.Running}}' "${CONTAINER_NAME}" 2>/dev/null || echo "false")"
    if [ "${RUNNING}" != "true" ]; then
        echo "Container exited unexpectedly before becoming healthy. Logs:" >&2
        docker logs "${CONTAINER_NAME}" >&2 || true
        exit 1
    fi
    sleep 1
done

if [ "${STATUS}" != "healthy" ]; then
    echo "Timed out waiting for container to become healthy (last status: ${STATUS}). Logs:" >&2
    docker logs "${CONTAINER_NAME}" >&2 || true
    exit 1
fi

HOST_PORT="$(docker port "${CONTAINER_NAME}" 8492/tcp | head -n1 | awk -F: '{print $NF}')"
if [ -z "${HOST_PORT}" ]; then
    echo "Failed to resolve mapped host port for 8492/tcp" >&2
    exit 1
fi

echo "Probing /api/v1/discovery on 127.0.0.1:${HOST_PORT}..."
DISCOVERY_JSON="$(curl -fsS "http://127.0.0.1:${HOST_PORT}/api/v1/discovery")"
echo "${DISCOVERY_JSON}" | grep -q '"app":"kadr"'
echo "${DISCOVERY_JSON}" | grep -q '"status":"online"'
echo "${DISCOVERY_JSON}" | grep -q '"setup_completed":true'

echo "Probing Web SPA index at /..."
INDEX_HTML="$(curl -fsS "http://127.0.0.1:${HOST_PORT}/")"
echo "${INDEX_HTML}" | grep -qi 'id="root"'

echo "Verifying bundled ffmpeg/ffprobe and non-root UID/GID (1001:1001)..."
docker exec "${CONTAINER_NAME}" ffmpeg -version >/dev/null
docker exec "${CONTAINER_NAME}" ffprobe -version >/dev/null

KADR_UID="$(docker exec "${CONTAINER_NAME}" id -u kadr)"
KADR_GID="$(docker exec "${CONTAINER_NAME}" id -g kadr)"
if [ "${KADR_UID}" != "1001" ] || [ "${KADR_GID}" != "1001" ]; then
    echo "Expected kadr user 1001:1001 inside container, got ${KADR_UID}:${KADR_GID}" >&2
    exit 1
fi

DB_UG="$(docker exec "${CONTAINER_NAME}" stat -c '%u:%g' /data/kadr.db)"
SECRET_UG="$(docker exec "${CONTAINER_NAME}" stat -c '%u:%g' /data/jwt.secret)"
SECRET_MODE="$(docker exec "${CONTAINER_NAME}" stat -c '%a' /data/jwt.secret)"
if [ "${DB_UG}" != "1001:1001" ] || [ "${SECRET_UG}" != "1001:1001" ]; then
    echo "Expected /data/kadr.db and /data/jwt.secret owned by 1001:1001, got db=${DB_UG}, secret=${SECRET_UG}" >&2
    exit 1
fi
if [ "${SECRET_MODE}" != "600" ]; then
    echo "Expected /data/jwt.secret mode 600, got ${SECRET_MODE}" >&2
    exit 1
fi

echo "Docker container smoke test passed for '${IMAGE}'!"
