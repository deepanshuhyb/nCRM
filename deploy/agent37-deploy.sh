#!/usr/bin/env sh
# Provision or update ncrm on an Agent37 Ubuntu VM (`ap-south` by default).
# Reads configuration from `deploy/.env.agent37` (copy `deploy/agent37.env.example`).
# Usage:
#   ./deploy/agent37-deploy.sh [--dry-run] [--region ap-south]
set -eu

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
exec python3 "${SCRIPT_DIR}/agent37_deploy.py" "$@"
