#!/usr/bin/env sh
# Verifies an ncrm .dump file by restoring it into a temporary database and
# counting studios, then dropping the temporary database.
# Usage: ./deploy/restore-drill.sh /var/backups/ncrm/ncrm-YYYY-MM-DD.dump
set -eu

DUMP_FILE="${1:?usage: ./deploy/restore-drill.sh <dump-file>}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
COMPOSE_FILE="${SCRIPT_DIR}/docker-compose.yml"
ENV_FILE="${SCRIPT_DIR}/.env"
SCRATCH_DB="ncrm_restore_check"

if [ ! -s "$DUMP_FILE" ]; then
  echo "FAIL: Dump file missing or empty: ${DUMP_FILE}" >&2
  exit 1
fi
if [ ! -f "$ENV_FILE" ]; then
  echo "FAIL: Missing ${ENV_FILE}." >&2
  exit 1
fi

cleanup() {
  docker compose -f "$COMPOSE_FILE" --env-file "$ENV_FILE" exec -T postgres \
    psql -U ncrm -d postgres -v ON_ERROR_STOP=1 -c "DROP DATABASE IF EXISTS ${SCRATCH_DB};" >/dev/null 2>&1 || true
}
trap cleanup EXIT

cleanup
docker compose -f "$COMPOSE_FILE" --env-file "$ENV_FILE" exec -T postgres \
  psql -U ncrm -d postgres -v ON_ERROR_STOP=1 -c "CREATE DATABASE ${SCRATCH_DB};" >/dev/null

docker compose -f "$COMPOSE_FILE" --env-file "$ENV_FILE" exec -T postgres \
  pg_restore -U ncrm -d "${SCRATCH_DB}" --no-owner --no-privileges < "$DUMP_FILE"

ORGS="$(docker compose -f "$COMPOSE_FILE" --env-file "$ENV_FILE" exec -T postgres \
  psql -U ncrm -d "${SCRATCH_DB}" -Atc "SELECT count(*) FROM organizations;")"
echo "OK: Restored ${DUMP_FILE} into ${SCRATCH_DB} (${ORGS} studios)."
