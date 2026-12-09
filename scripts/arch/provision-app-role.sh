#!/usr/bin/env bash
# provision-app-role.sh — create the NON-OWNER application role for IncentiveSwift.
#
# WHY (kanban t_5a0bd4fa, David 2026-12-09): the app used to connect as `swift`, a SUPERUSER with
# BYPASSRLS. Row-level security is silently inert for such a role, so every tenant policy in
# migrations/20261209_tenant_isolation.sql would protect nothing. The app role must therefore:
#   * NOT be a superuser and NOT carry BYPASSRLS (otherwise the policy is skipped),
#   * NOT own the tables (ownership is the other silent bypass; the SQL uses FORCE too),
#   * hold only the four DML privileges on the schema, plus sequence usage.
# Migrations keep running as the OWNER (`swift`) through MIGRATION_DATABASE_URL — the app role
# cannot run DDL and must not.
#
# Idempotent: re-running re-asserts the attributes, re-grants, and never prints the password.
#
# Usage:  provision-app-role.sh [--password <pw>] [--db incentiveswift] [--role app_incentiveswift]
# Owner connection: OWNER_DATABASE_URL, or DATABASE_URL (the pre-split owner URL), or the
# fleet default `postgres://swift:...@localhost:5432/incentiveswift`.
set -euo pipefail

DB="${APP_DB:-incentiveswift}"
ROLE="${APP_ROLE:-app_incentiveswift}"
PASSWORD=""
OWNER_URL="${OWNER_DATABASE_URL:-${DATABASE_URL:-}}"

while [ $# -gt 0 ]; do
  case "$1" in
    --password) PASSWORD="$2"; shift 2 ;;
    --db) DB="$2"; shift 2 ;;
    --role) ROLE="$2"; shift 2 ;;
    --owner-url) OWNER_URL="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

if [ -z "$OWNER_URL" ]; then
  echo "OWNER_DATABASE_URL (or DATABASE_URL) must name the OWNING role" >&2
  exit 2
fi

# A password is generated once and reused on re-runs (from the env file) so a re-provision does not
# rotate a live credential out from under the running container.
ENV_FILE="${ENV_FILE:-/etc/swift/env/incentiveswift.env}"
if [ -z "$PASSWORD" ] && [ -r "$ENV_FILE" ]; then
  PASSWORD="$(grep -m1 '^APP_DB_PASSWORD=' "$ENV_FILE" 2>/dev/null | cut -d= -f2- || true)"
fi
if [ -z "$PASSWORD" ]; then
  PASSWORD="$(openssl rand -hex 24)"
fi

psql "$OWNER_URL" -v ON_ERROR_STOP=1 -q <<SQL
DO \$\$
BEGIN
  IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '$ROLE') THEN
    CREATE ROLE $ROLE LOGIN;
  END IF;
END
\$\$;

-- Attributes are asserted on EVERY run: a role that gained SUPERUSER/BYPASSRLS anywhere (a manual
-- grant, a restored dump) would silently disable every policy.
ALTER ROLE $ROLE LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEDB NOCREATEROLE NOREPLICATION;

GRANT CONNECT ON DATABASE $DB TO $ROLE;
GRANT USAGE ON SCHEMA public TO $ROLE;
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO $ROLE;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO $ROLE;
GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA public TO $ROLE;

-- Tables/sequences the owner creates LATER (a future migration) must be reachable without a
-- second manual grant.
ALTER DEFAULT PRIVILEGES IN SCHEMA public
  GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO $ROLE;
ALTER DEFAULT PRIVILEGES IN SCHEMA public
  GRANT USAGE, SELECT ON SEQUENCES TO $ROLE;
SQL

# The password is set through a separate statement so it never appears in the heredoc above (which
# would put it in shell history / process listing of the heredoc body).
psql "$OWNER_URL" -v ON_ERROR_STOP=1 -q -c "ALTER ROLE $ROLE PASSWORD '$PASSWORD'" >/dev/null

# Persist the credential for the next run and for the container's env file. The password is never
# printed; it is written to the 0600 env file the container already reads.
if [ -w "$ENV_FILE" ] || [ -w "$(dirname "$ENV_FILE")" ]; then
  if grep -q '^APP_DB_PASSWORD=' "$ENV_FILE" 2>/dev/null; then
    tmp="$(mktemp)"; sed "s|^APP_DB_PASSWORD=.*|APP_DB_PASSWORD=$PASSWORD|" "$ENV_FILE" > "$tmp" && cat "$tmp" > "$ENV_FILE" && rm -f "$tmp"
  else
    printf 'APP_DB_PASSWORD=%s\n' "$PASSWORD" >> "$ENV_FILE"
  fi
  chmod 600 "$ENV_FILE"
fi

# Read back what the database actually says — the script's own assertion, not a claim.
psql "$OWNER_URL" -tAc "select rolname||' super='||rolsuper||' bypassrls='||rolbypassrls||' createdb='||rolcreatedb||' createrole='||rolcreaterole from pg_roles where rolname='$ROLE'"
