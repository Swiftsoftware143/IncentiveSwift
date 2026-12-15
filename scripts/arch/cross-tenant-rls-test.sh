#!/usr/bin/env bash
# cross-tenant-rls-test.sh — the acceptance for tenant separation AT THE DATABASE
# (kanban t_5a0bd4fa step 6).
#
# Proves, against the LIVE database, connecting as the APP role the running container uses:
#
#   1. tenant A reading tenant B's probe row  -> 0 rows
#   2. tenant A INSERTing a row for tenant B  -> REFUSED (row level security WITH CHECK)
#   3. NO tenant set at all                   -> 0 rows (fail closed, not "everything")
#   4. tenant A reading/writing its own row   -> works (the change is not a blanket denial)
#   5. the same on a REAL customer table (`campaigns`): B's campaign is invisible to A
#   6. the role cannot be a superuser, cannot BYPASSRLS, and owns no tenant table
#
# Exit code: 0 = every line PASSED, 1 = at least one FAILED (printed with the measured value).
#
# Credentials: APP_DATABASE_URL (the app role's URL) and OWNER_DATABASE_URL (the owning role, used
# only to seed/clean the two probe rows). Both default to the values in the container's env file.
# Nothing is written to a customer table: the instrument is `rls_probes`.
set -uo pipefail

ENV_FILE="${ENV_FILE:-/etc/swift/env/incentiveswift.env}"
if [ -r "$ENV_FILE" ]; then
  set -a; . "$ENV_FILE"; set +a
fi
APP_URL="${APP_DATABASE_URL:-${DATABASE_URL:-}}"
OWNER_URL="${OWNER_DATABASE_URL:-${MIGRATION_DATABASE_URL:-}}"
if [ -z "$APP_URL" ] || [ -z "$OWNER_URL" ]; then
  echo "FAILED  both APP_DATABASE_URL (app role) and OWNER_DATABASE_URL (owner) are required" >&2
  exit 1
fi

PASS=0; FAIL=0
ok()   { PASS=$((PASS+1)); printf 'PASSED  %s\n' "$1"; }
bad()  { FAIL=$((FAIL+1)); printf 'FAILED  %s — measured: %s\n' "$1" "$2"; }

# ── two tenants that each own a campaign (real rows, no fixture) ────────────────────────────────
TA=$(psql "$OWNER_URL" -tA -c "select account_id from campaigns order by account_id limit 1")
TB=$(psql "$OWNER_URL" -tA -c "select account_id from campaigns where account_id <> '$TA' order by account_id limit 1")
if [ -z "${TA:-}" ] || [ -z "${TB:-}" ]; then
  echo "FAILED  need two distinct campaign-owning accounts to run the acceptance" >&2
  exit 1
fi
B_CAMPAIGN=$(psql "$OWNER_URL" -tA -c "select id from campaigns where account_id = '$TB' order by id limit 1")

# ── seed one probe row per tenant (owner connection; superuser bypasses the policy) ─────────────
psql "$OWNER_URL" -q -v ON_ERROR_STOP=1 <<SQL
DELETE FROM rls_probes WHERE note IN ('acceptance-a', 'acceptance-b');
INSERT INTO rls_probes (tenant_id, note) VALUES ('$TA', 'acceptance-a'), ('$TB', 'acceptance-b');
SQL
cleanup() { psql "$OWNER_URL" -q -c "DELETE FROM rls_probes WHERE note IN ('acceptance-a','acceptance-b')" >/dev/null 2>&1 || true; }
trap cleanup EXIT

# ── 1. tenant A reads B's probe row ────────────────────────────────────────────────────────────
n=$(psql "$APP_URL" -tA -c "SET app.tenant_id = '$TA'; SELECT count(*) FROM rls_probes WHERE tenant_id = '$TB'" 2>&1 | tail -1)
[ "$n" = "0" ] && ok "tenant A reading tenant B's probe row -> 0 rows" || bad "tenant A reading tenant B's probe row" "$n"

# ── 2. tenant A inserts a row for tenant B ─────────────────────────────────────────────────────
out=$(psql "$APP_URL" -v ON_ERROR_STOP=1 -tA -c "SET app.tenant_id = '$TA'; INSERT INTO rls_probes (tenant_id, note) VALUES ('$TB', 'cross-tenant-write')" 2>&1)
if printf '%s' "$out" | grep -qi "row-level security\|new row violates\|permission denied"; then
  why=$(printf '%s' "$out" | grep -i "row-level security\|new row violates\|permission denied" | head -1 | cut -c1-90)
  ok "tenant A INSERTing for tenant B -> refused ($why)"
else
  bad "tenant A INSERTing for tenant B" "INSERT was not refused: ${out:0:120}"
  psql "$OWNER_URL" -q -c "DELETE FROM rls_probes WHERE note = 'cross-tenant-write'" >/dev/null 2>&1
fi

# ── 3. no tenant set at all ────────────────────────────────────────────────────────────────────
n=$(psql "$APP_URL" -tA -c "SELECT count(*) FROM rls_probes" 2>&1 | tail -1)
[ "$n" = "0" ] && ok "no tenant set -> 0 rows (fail closed)" || bad "no tenant set" "$n"
n=$(psql "$APP_URL" -tA -c "SET app.tenant_id = ''; SELECT count(*) FROM rls_probes" 2>&1 | tail -1)
[ "$n" = "0" ] && ok "empty tenant setting -> 0 rows" || bad "empty tenant setting" "$n"

# ── 4. tenant A sees and writes its own row ────────────────────────────────────────────────────
n=$(psql "$APP_URL" -tA -c "SET app.tenant_id = '$TA'; SELECT count(*) FROM rls_probes WHERE note = 'acceptance-a'" 2>&1 | tail -1)
[ "$n" = "1" ] && ok "tenant A reading its own probe row -> 1 row" || bad "tenant A reading its own probe row" "$n"
out=$(psql "$APP_URL" -v ON_ERROR_STOP=1 -tA -c "SET app.tenant_id = '$TA'; INSERT INTO rls_probes (tenant_id, note) VALUES ('$TA', 'acceptance-own'); SELECT 'inserted'" 2>&1 | tail -1)
[ "$out" = "inserted" ] && ok "tenant A writing its own row -> allowed" || bad "tenant A writing its own row" "$out"
psql "$OWNER_URL" -q -c "DELETE FROM rls_probes WHERE note = 'acceptance-own'" >/dev/null 2>&1

# ── 5. a REAL customer table ───────────────────────────────────────────────────────────────────
n=$(psql "$APP_URL" -tA -c "SET app.tenant_id = '$TA'; SELECT count(*) FROM campaigns WHERE id = '$B_CAMPAIGN'" 2>&1 | tail -1)
[ "$n" = "0" ] && ok "tenant A reading tenant B's campaign -> 0 rows" || bad "tenant A reading tenant B's campaign" "$n"
n=$(psql "$APP_URL" -tA -c "SET app.tenant_id = '$TA'; SELECT count(*) FROM campaigns" 2>&1 | tail -1)
own=$(psql "$OWNER_URL" -tA -c "select count(*) from campaigns where account_id = '$TA'")
[ "$n" = "$own" ] && ok "tenant A sees exactly its own campaigns ($n)" || bad "tenant A campaign count" "saw $n, owns $own"
n=$(psql "$APP_URL" -tA -c "SET app.service = 'on'; SELECT count(*) FROM campaigns" 2>&1 | tail -1)
all=$(psql "$OWNER_URL" -tA -c "select count(*) from campaigns")
[ "$n" = "$all" ] && ok "service scope sees every campaign ($n)" || bad "service scope campaign count" "saw $n, table has $all"

# ── 6. a table created AFTER the first isolation pass (2026-12-13 re-run) ──────────────────────
# The gap this leg exists for: the first pass covered the tables that existed on 2026-12-09 and the
# census only inspected tables that already carried tenant_id, so 17 tables born later served with
# no RLS at all. This leg fails if that class comes back on one of them.
NEW_TABLE="${NEW_TABLE:-kiosk_submissions}"
n=$(psql "$APP_URL" -tA -c "SET app.tenant_id = '$TA'; SELECT count(*) FROM $NEW_TABLE WHERE tenant_id = '$TB'" 2>&1 | tail -1)
[ "$n" = "0" ] && ok "tenant A reading tenant B's $NEW_TABLE -> 0 rows" || bad "tenant A reading tenant B's $NEW_TABLE" "$n"
rls=$(psql "$OWNER_URL" -tA -c "select relrowsecurity::text||'/'||relforcerowsecurity::text from pg_class c join pg_namespace n on n.oid=c.relnamespace where n.nspname='public' and c.relname='$NEW_TABLE'")
[ "$rls" = "true/true" ] && ok "$NEW_TABLE has ENABLE+FORCE RLS (post-2026-12-09 table)" || bad "$NEW_TABLE RLS flags" "$rls"

# ── 7. the closed vocabulary: every public table is protected or a documented global ───────────
orphans=$(psql "$APP_URL" -tA -c "select count(*) from pg_class c join pg_namespace n on n.oid=c.relnamespace where n.nspname='public' and c.relkind='r' and not exists (select 1 from tenant_protected_tables p where p.table_name=c.relname) and not exists (select 1 from tenant_exempt_tables e where e.table_name=c.relname)" 2>&1)
[ "$orphans" = "0" ] && ok "every public table is in a ledger (protected or documented global)" || bad "unclassified public tables" "$orphans"
expected=$(psql "$OWNER_URL" -tA -c "select count(*) from pg_class c join pg_namespace n on n.oid=c.relnamespace where n.nspname='public' and c.relkind='r' and c.relrowsecurity and c.relforcerowsecurity")
listed=$(psql "$OWNER_URL" -tA -c "select count(*) from tenant_protected_tables p join pg_class c on c.relname=p.table_name join pg_namespace n on n.oid=c.relnamespace and n.nspname='public' where c.relrowsecurity and c.relforcerowsecurity")
[ "$listed" = "$expected" ] && ok "the protected ledger matches the RLS-forced tables ($listed)" || bad "protected ledger vs live RLS" "ledger $listed, live $expected"

# The gate must be able to FAIL: plant an unclassified table, prove the gate's own query sees it,
# then drop it. A gate that cannot fire is not a gate.
psql "$OWNER_URL" -q -c "CREATE TABLE IF NOT EXISTS public.zz_unclassified_probe (id int)" >/dev/null 2>&1
ngate=$(psql "$APP_URL" -tA -c "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relkind='r' AND NOT EXISTS (SELECT 1 FROM public.tenant_protected_tables p WHERE p.table_name=c.relname) AND NOT EXISTS (SELECT 1 FROM public.tenant_exempt_tables e WHERE e.table_name=c.relname)" 2>&1)
psql "$OWNER_URL" -q -c "DROP TABLE IF EXISTS public.zz_unclassified_probe" >/dev/null 2>&1
[ "$ngate" = "1" ] && ok "boot gate CAN fail: a table in neither ledger is counted (planted then dropped)" || bad "boot gate closed-vocabulary check" "expected 1 unclassified, saw: $ngate"

# ── 8. the role itself ────────────────────────────────────────────────────────────────────────
row=$(psql "$APP_URL" -tA -F'|' -c "select current_user, rolsuper, rolbypassrls from pg_roles where rolname = current_user")
[ "$(printf '%s' "$row" | cut -d'|' -f2-)" = "f|f" ] && ok "app role $row is NOT superuser and NOT bypassrls" || bad "app role attributes" "$row"
owned=$(psql "$APP_URL" -tA -c "select count(*) from pg_class c join pg_roles r on r.oid = c.relowner where r.rolname = current_user and c.relkind='r'")
[ "$owned" = "0" ] && ok "app role owns no table" || bad "app role table ownership" "$owned tables owned"
forced=$(psql "$OWNER_URL" -tA -c "select count(*) from pg_class c join pg_namespace n on n.oid=c.relnamespace where n.nspname='public' and c.relkind='r' and c.relrowsecurity and not c.relforcerowsecurity")
[ "$forced" = "0" ] && ok "every RLS table is FORCEd" || bad "tables without FORCE" "$forced"

printf '\n%d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
