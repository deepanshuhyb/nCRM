#!/usr/bin/env sh
# Daily PostgreSQL custom-format backup for the ncrm Compose stack.
# Usage: ./deploy/backup.sh [output-dir]
set -eu

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
COMPOSE_FILE="${SCRIPT_DIR}/docker-compose.yml"
ENV_FILE="${SCRIPT_DIR}/.env"
BACKUP_DIR="${1:-${BACKUP_DIR:-/var/backups/ncrm}}"
RETENTION_DAYS="${BACKUP_RETENTION_DAYS:-14}"

if [ ! -f "$ENV_FILE" ]; then
  echo "FAIL: Missing ${ENV_FILE}. Copy deploy/.env.example first." >&2
  exit 1
fi

mkdir -p "$BACKUP_DIR"
STAMP="$(date -u +%Y-%m-%dT%H%M%SZ)"
TARGET="${BACKUP_DIR}/ncrm-${STAMP}.dump"
TMP="${TARGET}.tmp"

rm -f "$TMP"
docker compose -f "$COMPOSE_FILE" --env-file "$ENV_FILE" exec -T postgres \
  pg_dump -U ncrm -Fc ncrm > "$TMP"

if [ ! -s "$TMP" ]; then
  rm -f "$TMP"
  echo "FAIL: Postgres dump was empty." >&2
  exit 1
fi

mv "$TMP" "$TARGET"
chmod 600 "$TARGET"
find "$BACKUP_DIR" -name 'ncrm-*.dump' -type f -mtime "+${RETENTION_DAYS}" -delete
echo "OK: Backup written to ${TARGET}"
