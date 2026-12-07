#!/usr/bin/env bash
# Full phase-exit verification gate for ncrm.
#
# Runs every workspace check in full (no filtered test runs, no skipped steps):
#   1. Rust formatting (`cargo fmt --all --check`)
#   2. Rust lint (`cargo clippy --workspace --all-targets -- -D warnings`)
#   3. Rust full test suite against real Postgres (`cargo test --workspace`)
#   4. Web lint, typecheck, unit tests, and production build
#   5. Optional (`--audit`): `cargo audit` and `pnpm audit --prod`
#
# Usage:
#   ./.agents/skills/test-based-phases/scripts/verify-phase.sh [--audit]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../../.." && pwd)"
cd "$ROOT"

run_audit=0
for arg in "$@"; do
  case "$arg" in
    --audit) run_audit=1 ;;
    -h|--help)
      sed -n '2,13p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $arg" >&2
      exit 2
      ;;
  esac
done

have() { command -v "$1" >/dev/null 2>&1; }

# Pick up local toolchains when invoked from a non-login shell.
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
if have brew; then
  pg_prefix="$(brew --prefix postgresql@16 2>/dev/null || true)"
  [ -n "$pg_prefix" ] && [ -d "$pg_prefix/bin" ] && PATH="$pg_prefix/bin:$PATH"
fi

# Load only DATABASE_URL from .env if not already exported, avoiding leaking
# unrelated runtime variables into tests or builds.
if [ -z "${DATABASE_URL:-}" ] && [ -f .env ]; then
  db_line="$(grep -m1 '^DATABASE_URL=' .env || true)"
  if [ -n "$db_line" ]; then
    DATABASE_URL="${db_line#DATABASE_URL=}"
    DATABASE_URL="${DATABASE_URL%\"}"
    DATABASE_URL="${DATABASE_URL#\"}"
    DATABASE_URL="${DATABASE_URL%\'}"
    DATABASE_URL="${DATABASE_URL#\'}"
    export DATABASE_URL
  fi
fi

if [ -z "${DATABASE_URL:-}" ]; then
  echo "FAIL: DATABASE_URL is not set (export it or configure .env). Refusing to skip DB tests." >&2
  exit 1
fi

if have psql && ! psql "$DATABASE_URL" -tAc "SELECT 1" >/dev/null 2>&1; then
  echo "FAIL: Cannot connect to Postgres at DATABASE_URL. Start Postgres before running phase verification." >&2
  exit 1
fi

step() {
  echo ""
  echo "==> $1"
}

step "1/4 Rust formatting (cargo fmt --all --check)"
cargo fmt --all --check

step "2/4 Rust clippy (cargo clippy --workspace --all-targets -- -D warnings)"
cargo clippy --workspace --all-targets -- -D warnings

step "3/4 Rust full test suite (cargo test --workspace)"
cargo test --workspace

step "4/4 Web lint, typecheck, unit tests, and production build"
(
  cd web
  pnpm lint
  pnpm typecheck
  pnpm test
  API_ORIGIN="${API_ORIGIN:-http://127.0.0.1:8080}" NEXT_TELEMETRY_DISABLED=1 pnpm build
)

if [ "$run_audit" = 1 ]; then
  step "Bonus: dependency vulnerability audits"
  if ! have cargo-audit; then
    echo "FAIL: cargo-audit is not installed (cargo install cargo-audit)." >&2
    exit 1
  fi
  cargo audit
  (cd web && pnpm audit --prod)
fi

echo ""
echo "PASS: Full automated phase suite succeeded."

# Surface conditional manual/environment gates based on changed or unpushed files.
if have git && git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  wt_changed="$(git status --porcelain | awk '{print $NF}')"
  unpushed="$(git diff --name-only '@{u}..HEAD' 2>/dev/null || true)"
  changed="$(printf '%s\n%s\n' "$wt_changed" "$unpushed")"
  if printf '%s\n' "$changed" | grep -qE '^web/'; then
    echo ""
    echo "NOTE: web/ files changed. Run browser audit & flows before finishing a UI phase:"
    echo "  ./scripts/dev.sh --fast <owner-phone> \"<Name>\" 2>&1 | tee /tmp/ncrm-dev.log"
    echo "  python3 scripts/ui-audit/audit.py <owner-phone> shots"
    echo "  python3 scripts/ui-audit/flows.py"
  fi
  if printf '%s\n' "$changed" | grep -qE '^deploy/'; then
    echo ""
    echo "NOTE: deploy/ files changed. Verify Docker build & compose startup on a Docker host."
  fi
fi
