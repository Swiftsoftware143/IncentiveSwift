#!/usr/bin/env python3
"""Generate the tenant-isolation migration (RLS) for IncentiveSwift.

WHY a generator: the schema has ~150 tables and the tenant key differs per table (an
`account_id`, a `campaign_id`, a `member_id`, ...). A hand-written list drifts; this file is the
ONE classification, and it both (a) proves the backfill covers every row and (b) emits the SQL
that migrations/zzzz_tenant_isolation.sql is committed from.

Run:  python3 scripts/arch/gen-tenant-isolation-sql.py --dry-run     # coverage, rolled back
      python3 scripts/arch/gen-tenant-isolation-sql.py > migrations/zzzz_tenant_isolation.sql

The connection is the OWNING role (DDL): OWNER_DATABASE_URL or DATABASE_URL.
"""
import argparse
import os
import subprocess
import sys

# ── classification ────────────────────────────────────────────────────────────────────────────
# LEVEL 0 — the row names its account directly. tenant_id := that column, derived by the
# `isw_set_tenant_from_own_account()` trigger emitted for this class below, never by the caller
# (kanban t_7e78af3b: the NOT NULL landed with no writer-side binds, so `auth/register` 500'd).
DIRECT = {
    "account_industries": "account_id",
    "api_credentials": "account_id",
    "campaigns": "account_id",
    "chat_sessions": "account_id",
    "checkout_sessions": "account_id",
    "consent_check_log": "account_id",  # is97: shadow consent-check decision log (kanban t_ab6d547f)
    "contact_tenants": "account_id",
    "credit_transactions": "account_id",
    "earn_channels": "account_id",
    "email_changes": "account_id",
    "inbound_messages": "account_id",  # legacy rows: 0 account_id -> tenant_id stays NULL (fail closed)
    "integration_targets": "account_id",
    "iqs_assets": "account_id",
    "iqs_funnels": "account_id",
    "loyalty_programs": "account_id",
    "password_resets": "account_id",
    "payment_processor_settings": "account_id",
    "payment_providers": "account_id",
    "payment_webhook_events": "account_id",
    "pending_emails": "account_id",
    "portfolio_companies": "account_id",
    "provider_keys": "account_id",
    "referral_credits": "account_id",
    "referral_fraud_flags": "account_id",
    "stripe_checkout_sessions": "account_id",
    "tag_groups": "account_id",
    "tags": "account_id",
    "verified_purchases": "account_id",
    "surfaces": "account_id",  # has both; account_id is the populated one
    "account_erasures": "account_id",
    "coreswift_push_queue": "account_id",
    "loyalty_badges": "account_id",
    "member_badges": "account_id",
    # Added 2026-12-13 (kanban t_5a0bd4fa re-run): tables created AFTER the first isolation pass
    # (kiosk, marketing boost, affiliate provisioning) were measured with NO row level security at
    # all. Every table added since must be classified here — the boot gate now refuses to serve if
    # a public table is in neither ledger (see tenant_protected_tables below).
    "kiosk_devices": "account_id",
    "marketing_boost_config": "account_id",
    "provision_events": "account_id",
    # Added 2026-12-15 (kanban t_5a0bd4fa resume): rewards became ACCOUNT-scoped (is61 dropped
    # its workspace_id) and affiliate_attributions (is64) keys on account_id directly.
    "rewards": "account_id",
    "affiliate_attributions": "account_id",
    # Added 2026-12-15 (is69): the per-account legal library resolver keys on account_id directly.
    "legal_defaults": "account_id",
    # Added 2026-12-15 (kanban t_86868d36): account-level LIBRARY BANKS (is70) — questions, media,
    # messages, destinations. Every one keys on account_id; the trigger below derives tenant_id
    # from it. Legal is NOT a separate table: it uses the is69 legal_defaults resolver above.
    "library_questions": "account_id",
    "library_media": "account_id",
    "library_messages": "account_id",
    "library_destinations": "account_id",
    "sms_numbers": "account_id",
}

# Tables whose tenant_id MUST stay NULLABLE even when every current row is attributed: the writer
# inserts the row BEFORE it knows the account, and the account column is filled by a later UPDATE
# (whose trigger then derives tenant_id). A NOT NULL here would 500 that first write.
#   * inbound_messages  — legacy rows with a NULL account_id stay unattributed
#   * provision_events  — the event is written when the affiliate email arrives; account_id is
#                         resolved later
#   * kiosk_devices     — an anonymous tablet mints a pending row (no account) and the business
#                         claims it with a pairing code, which sets account_id
ALWAYS_NULLABLE = {"inbound_messages", "provision_events", "kiosk_devices", "affiliate_attributions"}

# LEVEL 1 — parent already carries tenant_id (or is `accounts`).
LEVEL1 = {
    "campaign_crm_mapping": ("campaign_id", "campaigns"),
    "campaign_custom_fields": ("campaign_id", "campaigns"),
    "campaign_daily_limits": ("campaign_id", "campaigns"),
    "campaign_daily_stats": ("campaign_id", "campaigns"),
    "campaign_email_fires": ("campaign_id", "campaigns"),
    "campaign_email_templates": ("campaign_id", "campaigns"),
    "campaign_gallery_settings": ("campaign_id", "campaigns"),
    "campaign_gallery_votes": ("campaign_id", "campaigns"),
    "campaign_integrations": ("campaign_id", "campaigns"),
    "campaign_milestones": ("campaign_id", "campaigns"),
    "campaign_milestones_achieved": ("campaign_id", "campaigns"),
    "campaign_points_balance": ("campaign_id", "campaigns"),
    "campaign_prize_inventory": ("campaign_id", "campaigns"),
    "campaign_redirect_pages": ("campaign_id", "campaigns"),
    "campaign_referrals": ("campaign_id", "campaigns"),
    "campaign_rules": ("campaign_id", "campaigns"),
    "campaign_secret_codes": ("campaign_id", "campaigns"),
    "campaign_secret_code_redemptions": ("campaign_id", "campaigns"),
    "campaign_streaks": ("campaign_id", "campaigns"),
    "campaign_wins": ("campaign_id", "campaigns"),
    "entries": ("campaign_id", "campaigns"),
    "questions": ("campaign_id", "campaigns"),
    "widget_snippets": ("campaign_id", "campaigns"),
    "business_pledges": ("campaign_id", "campaigns"),
    "treasury_holds": ("campaign_id", "campaigns"),
    "referral_credit_log": ("campaign_id", "campaigns"),
    "referral_reward_log": ("campaign_id", "campaigns"),
    "earn_click_log": ("campaign_id", "campaigns"),
    "iqs_questions": ("funnel_id", "iqs_funnels"),
    "iqs_submissions": ("funnel_id", "iqs_funnels"),
    "loyalty_members": ("program_id", "loyalty_programs"),
    "loyalty_events": ("program_id", "loyalty_programs"),
    "loyalty_enrollments": ("program_id", "loyalty_programs"),
    "loyalty_reward_tiers": ("program_id", "loyalty_programs"),
    "loyalty_secret_codes": ("program_id", "loyalty_programs"),
    "loyalty_scans": ("program_id", "loyalty_programs"),
    "business_loyalty_deals": ("program_id", "loyalty_programs"),
    "point_issuance_log": ("program_id", "loyalty_programs"),
    "point_redemption_log": ("program_id", "loyalty_programs"),
    "supplier_tier_config": ("program_id", "loyalty_programs"),
    "loyalty_milestones": ("loyalty_program_id", "loyalty_programs"),
    "loyalty_tiers": ("loyalty_program_id", "loyalty_programs"),
    "support_ticket_messages": ("ticket_id", "support_tickets"),
    "api_key_events": ("key_id", "api_keys"),
    "private_email_message_labels": ("message_id", "private_email_messages"),
    "account_erasure_billing_docs": ("erasure_id", "account_erasures"),
    "user_avatars": ("user_id", "accounts"),
    "contact_tags": ("tag_id", "tags"),
    # Added 2026-12-13 (kanban t_5a0bd4fa re-run): the campaign action/reward and kiosk tables the
    # 5-gap and kiosk cards created after the first isolation pass.
    "campaign_abuse_events": ("campaign_id", "campaigns"),
    "campaign_action_completions": ("campaign_id", "campaigns"),
    "campaign_actions": ("campaign_id", "campaigns"),
    "campaign_points_ledger": ("campaign_id", "campaigns"),
    "campaign_redirects": ("campaign_id", "campaigns"),
    "campaign_reward_tiers": ("campaign_id", "campaigns"),
    "kiosk_submissions": ("campaign_id", "campaigns"),
    "reward_claims": ("campaign_id", "campaigns"),
    "reward_coupon_pool": ("campaign_id", "campaigns"),
    "reward_deliveries": ("campaign_id", "campaigns"),
    "point_redemptions": ("workspace_id", "workspaces"),
    "reserved_label_grants": ("workspace_id", "workspaces"),
    # is99: old workspace usernames (rename history) — tenant via the workspace it names.
    "workspace_username_history": ("workspace_id", "workspaces"),
}

# LEVEL 2 — the parent is itself level-1: its tenant_id is already filled.
LEVEL2 = {
    "answers": ("entry_id", "entries"),
    "delivery_log": ("entry_id", "entries"),
    "loyalty_checkins": ("entry_id", "entries"),
    "loyalty_activity": ("member_id", "loyalty_members"),
    "loyalty_online_actions": ("member_id", "loyalty_members"),
    "loyalty_rewards_earned": ("member_id", "loyalty_members"),
    "loyalty_milestones_completed": ("member_id", "loyalty_members"),
    "loyalty_secret_code_redemptions": ("member_id", "loyalty_members"),
    # Added 2026-12-13 (kanban t_5a0bd4fa re-run): a friend row hangs off a referral row, which is
    # itself level-1 over `campaigns`.
    "campaign_referral_friends": ("referral_id", "campaign_referrals"),
    # Added 2026-12-15 (is68): a reward's image hangs off the reward row, which carries tenant_id.
    "reward_images": ("reward_id", "rewards"),
    # Added 2026-12-28 (is93): a travel reward's curated destination set hangs off the reward row.
    "reward_travel_destinations": ("reward_id", "rewards"),
}

# Tables that ALREADY carry tenant_id and therefore only need RLS + a policy.
EXISTING_TENANT = [
    "api_keys", "calendar_events", "call_logs", "categories", "custom_domains",
    "email_consent", "email_message_log", "email_suppressions", "feedback",
    "journal_entries", "leads", "offers", "private_email_api_keys",
    "private_email_attachments", "private_email_boxes", "private_email_domains",
    "private_email_folders", "private_email_labels", "private_email_messages",
    "private_email_storage_notices",    "api_key_reveals", "quiz_delivery_jobs", "quiz_integrations",
    "quiz_sessions", "quiz_versions", "quizzes", "reviews", "support_tickets",
    "tenant_email_limits", "tenant_email_signatures", "tenant_logos", "tenant_settings",
    # Added 2026-12-23 (kanban t_2953aded): the SMS do-not-text list carries tenant_id itself
    # (attribution = the account whose campaign received the STOP, else the platform tenant).
    "sms_suppressions",
    # is101: team seats — tenant_id is the OWNER account (the workspace), written by the invite.
    "team_members",
    # is102: send throttle events (one row per accepted campaign send).
    "email_throttle_events",
    "workspaces",
]

# Deliberately GLOBAL (no tenant filter), with the reason. RLS on any of these would either hide
# platform configuration from every tenant or break a shared-by-design pool.
GLOBAL = {
    "_migrations": "migration bookkeeping",
    "tenants": "the tenant registry itself (accounts.tenant_id -> tenants.id)",
    "users": "legacy tenant-hierarchy login table keyed on tenants.id, not on accounts",
    "accounts": "THE tenant root — policied on id = app.tenant_id, never on a tenant_id column",
    "contacts": "SHARED identity pool by design; visibility is the contact_tenants link table",
    "knowledge_base": "global help content (14 rows, tenant_id NULL)",
    "admin_settings": "platform configuration",
    "available_providers": "provider catalogue",
    "integration_provider_presets": "provider catalogue",
    "integration_catalogue": "the Integration Center's provider catalogue — the five connectable providers, platform-wide",
    "reward_terms": "shared per-reward-type terms + FAQ copy (one document per reward type, platform-wide sample; per-account overrides live in legal_defaults)",
    "reward_fee_defaults": "platform fee schedule for the eight standard rewards, read by seed_standard only; no owner column, no customer rows",
    "travel_destinations": "Marketing Boost vacation destination catalogue, refreshed at runtime (is93); platform data, no tenant column",
    "features": "feature catalogue",
    "tier_features": "plan catalogue join",
    "plans": "public price list",
    "plan_tiers": "plan catalogue",
    "industries": "marketplace taxonomy",
    "category_redeem_caps": "platform loyalty policy",
    "point_treasury": "platform loyalty float",
    "business_point_ledger": "business-domain ledger (business_id, not an account)",
    "supplier_milestones": "business-domain (business_id)",
    "treasury_funding": "business-domain (business_id)",
    "referrals": "business-domain referral record (referrer_id names no account)",
    "loyalty_plans": "platform loyalty price list",
    "point_expiry_audit": "platform job audit",
    "email_send_log": "delivery log with no owner column",
    "campaign_email_defaults": "platform default templates",
    "login_attempts": "credential throttle keyed on the attempted identifier",
    "login_lockouts": "credential throttle keyed on the attempted identifier",
    "fleet_data_backfills": "fleet bookkeeping",
    "email_templates": "holds BOTH the platform default templates (aid NULL, 41 rows) and per-account ones; RLS would hide the defaults from every tenant",
    "tenant_scope_map": "the parent map this migration installs",
    "tenant_exempt_tables": "the deliberate-exemption list read by the boot gate",
    "tenant_protected_tables": "the protected-table ledger this migration emits; read by the boot gate",
    "rls_probes": "cross-tenant test instrument (two columns, no customer data)",
}

POLICY = """tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on'"""


def esc(s: str) -> str:
    return s.replace("'", "''")


def psql(url: str, sql: str) -> str:
    out = subprocess.run(
        ["psql", url, "-v", "ON_ERROR_STOP=1", "-tA", "-q", "-c", sql],
        capture_output=True, text=True,
    )
    if out.returncode != 0:
        sys.exit(f"psql failed: {out.stderr.strip()[:800]}")
    return out.stdout.strip()


HEADER = """-- Tenant separation AT THE DATABASE (kanban t_5a0bd4fa) — GENERATED FILE, do not hand-edit.
-- Emitted by scripts/arch/gen-tenant-isolation-sql.py. The first pass shipped as
-- migrations/zzzz_tenant_isolation.sql; a later table anywhere in the schema forces a RE-EMIT into
-- a NEW file sorting last (the migration ledger keys on filename, so an applied file can never pick
-- up a table added afterwards — that is exactly how 17 tables shipped without RLS on 2026-12-13).
-- (The first pass was renamed from 20261209_tenant_isolation.sql: it must sort LAST — it ALTERs
--  tables that the zz_*/zzz_* migrations create AFTER a 20261209 name, so an early position could
--  not build the schema from zero. Sorting last also guarantees the boot gate's census sees the
--  final set.)
--
-- WHY THE DATABASE AND NOT ONLY THE HANDLERS
--   `WHERE account_id = $1` in every query is one forgotten WHERE away from a breach. The backstop
--   is the database itself: the app connects as `app_incentiveswift`, a role that does NOT own these
--   tables and does NOT carry BYPASSRLS (scripts/arch/provision-app-role.sh). An OWNER connection or
--   a BYPASSRLS role makes ROW LEVEL SECURITY silently inert — which is exactly the state this app
--   was measured in on 2026-12-09: DATABASE_URL named `swift`, rolsuper=t rolbypassrls=t.
--
-- HOW A QUERY IS SCOPED
--   src/db/scope.rs sets, on EVERY connection checkout, one of two session variables:
--     app.tenant_id = '<uuid>'  — an authenticated tenant request: only that account's rows exist
--     app.service   = 'on'      — system work (boot, workers, the public/anonymous doors, the MCP
--                                 door, the platform-admin console) which are cross-tenant by nature
--   NEITHER set (any query outside a declared scope) matches NOTHING: the policy fails CLOSED.
--   `nullif(current_setting('app.tenant_id', true), '')::uuid` is NULL when the GUC is unset or
--   empty, and `tenant_id = NULL` is NULL — not true — so the row is invisible. There is no
--   "unset means everything" arm on purpose.
--
-- FORCE, not just ENABLE
--   Without FORCE the table OWNER bypasses the policy; FORCE binds the owner too. Only the
--   migration role (`swift`) is exempt, and it runs no customer query.
--
-- WHAT THE TENANT IS IN THIS APP
--   The ACCOUNT is the tenant (access/claims.rs: "in this app the account IS the tenant"). Tables
--   that carried `account_id` get a `tenant_id` backfilled from it; child tables get theirs from
--   their parent through `tenant_scope_map` + the `isw_set_tenant_id()` trigger, so a writer never
--   has to know the tenant and can never store a row under the wrong one.
--
-- IDEMPOTENT: re-running drops and recreates the same policies/triggers and re-asserts the flags.
-- It touches NO customer row beyond filling the new tenant_id column from data already present.
"""


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--url", default=os.environ.get("OWNER_DATABASE_URL")
                    or os.environ.get("DATABASE_URL", ""))
    args = ap.parse_args()
    if not args.url:
        sys.exit("set OWNER_DATABASE_URL (the owning role)")

    all_tables = set(psql(args.url, "select relname from pg_class where relkind='r' "
                                    "and relnamespace='public'::regnamespace").split())
    classified = set(DIRECT) | set(LEVEL1) | set(LEVEL2) | set(EXISTING_TENANT) | set(GLOBAL)
    missing = sorted(all_tables - classified)
    overlap = (set(DIRECT) & set(LEVEL1)) | (set(DIRECT) & set(EXISTING_TENANT)) | (set(LEVEL1) & set(EXISTING_TENANT))
    if missing:
        sys.exit("UNCLASSIFIED tables (every table must be scoped or justified global): " + ", ".join(missing))
    if overlap:
        sys.exit("table classified twice: " + ", ".join(sorted(overlap)))

    # ── coverage probe, ONE transaction, rolled back ────────────────────────────────────────────
    probe = ["BEGIN;"]
    for tbl, col in DIRECT.items():
        probe.append(f"ALTER TABLE public.{tbl} ADD COLUMN IF NOT EXISTS tenant_id uuid;")
        probe.append(f"UPDATE public.{tbl} SET tenant_id = {col} WHERE tenant_id IS NULL AND {col} IS NOT NULL;")
    for level in (LEVEL1, LEVEL2):
        for tbl, (col, parent) in level.items():
            probe.append(f"ALTER TABLE public.{tbl} ADD COLUMN IF NOT EXISTS tenant_id uuid;")
            probe.append(
                f"UPDATE public.{tbl} c SET tenant_id = p.tenant_id FROM public.{parent} p "
                f"WHERE c.{col} = p.id AND c.tenant_id IS NULL;")
    probe.append("UPDATE public.api_key_events SET tenant_id = owner_id WHERE tenant_id IS NULL AND owner_id IS NOT NULL;")
    checks = " UNION ALL ".join(
        f"SELECT '{t}' AS tbl, count(*) AS n FROM public.{t} WHERE tenant_id IS NULL" for t in sorted(set(DIRECT) | set(LEVEL1) | set(LEVEL2)))
    probe.append(f"SELECT tbl, n FROM ({checks}) s WHERE n > 0 ORDER BY tbl;")
    probe.append("ROLLBACK;")
    r = subprocess.run(["psql", args.url, "-v", "ON_ERROR_STOP=1", "-tA", "-F", ":", "-q"],
                       input="\n".join(probe), capture_output=True, text=True)
    if r.returncode != 0:
        sys.exit("coverage probe failed: " + r.stderr.strip()[:1200])
    unattributed = [ln for ln in r.stdout.splitlines() if ln.strip()]
    print("coverage: " + ("every row attributed" if not unattributed else "UNATTRIBUTED -> " + " ".join(unattributed)),
          file=sys.stderr)

    if args.dry_run:
        for tbl, col in DIRECT.items():
            print(f"  DEPLOY HERE: {tbl} <- {col}", file=sys.stderr)
        return

    # ── emit the migration ──────────────────────────────────────────────────────────────────────
    out = [HEADER]

    out.append("""
-- The write arm's instrument: two columns that matter (tenant_id + note) and nothing else.
-- The cross-tenant acceptance (scripts/arch/cross-tenant-rls-test.sh) proves the READ and the WRITE
-- arm here without writing into a customer table.
CREATE TABLE IF NOT EXISTS public.rls_probes (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    note text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now()
);
COMMENT ON TABLE public.rls_probes IS
    'Probe table for the cross-tenant RLS acceptance (scripts/arch/cross-tenant-rls-test.sh). Carries NO customer data.';

-- Which parent a child table derives its tenant from. Read by isw_set_tenant_id().
CREATE TABLE IF NOT EXISTS public.tenant_scope_map (
    child_table text PRIMARY KEY,
    parent_column text NOT NULL,
    parent_table text NOT NULL,
    note text
);
COMMENT ON TABLE public.tenant_scope_map IS
    'child table -> (parent_column, parent_table). The trigger fills child.tenant_id from the parent''s tenant_id so no writer has to know the tenant.';

-- ── deliberate exemptions (carry a tenant_id column but are PLATFORM rows) ────────────────
-- Created HERE, before the per-table RLS loop below, because that loop issues
-- `ALTER TABLE public.tenant_exempt_tables DISABLE ROW LEVEL SECURITY` and a CREATE placed after
-- its first reader made the file unbuildable from zero (relation does not exist).
-- The boot gate (src/db/scope.rs::boot_gate) refuses to serve if a table with a tenant_id column
-- is NOT protected, unless it is listed here WITH a reason.
CREATE TABLE IF NOT EXISTS public.tenant_exempt_tables (
    table_name text PRIMARY KEY,
    reason text NOT NULL
);
COMMENT ON TABLE public.tenant_exempt_tables IS
    'Tables that carry tenant_id but are deliberately GLOBAL. Read by the boot gate; every row needs a reason.';
""")

    exempt_rows = ",\n".join(
        f"    ('{esc(t)}', '{esc(reason)}')" for t, reason in sorted(GLOBAL.items())
    )
    exempt_names = ", ".join(f"'{esc(t)}'" for t in sorted(GLOBAL))
    out.append(
        "INSERT INTO public.tenant_exempt_tables (table_name, reason) VALUES\n"
        f"{exempt_rows}\n"
        "ON CONFLICT (table_name) DO UPDATE SET reason = EXCLUDED.reason;\n"
        f"-- The ledger is generated, so drop rows for tables that no longer exist (a rename must not\n"
        f"-- leave a stale exemption the boot gate would honour).\n"
        f"DELETE FROM public.tenant_exempt_tables WHERE table_name NOT IN ({exempt_names});\n"
    )

    out.append("""
-- ── the protected ledger: the closed vocabulary the boot gate enforces ─────────────────────
-- WHY A LEDGER AND NOT ONLY THE PER-TABLE FLAGS
--   The first isolation pass (2026-12-09) covered every table that existed that day. Seventeen
--   tables were created AFTERWARDS by later features (campaign actions/rewards, kiosk, marketing
--   boost, affiliate provisioning) and shipped with NO row level security — the census looked
--   green because the gate only inspected tables that already carried `tenant_id`. A table that
--   is BORN without the column is invisible to that check. This ledger closes the class: every
--   public table must be EITHER protected (this table) OR a documented global (tenant_exempt_tables),
--   and src/db/scope.rs::boot_gate refuses to serve if any table is in neither.
CREATE TABLE IF NOT EXISTS public.tenant_protected_tables (
    table_name text PRIMARY KEY,
    class text NOT NULL,
    note text
);
COMMENT ON TABLE public.tenant_protected_tables IS
    'Every tenant-scoped table + its class (DIRECT/LEVEL1/LEVEL2/EXISTING/ROOT/PROBE). Generated; read by the boot gate.';
""")

    ledger = [("accounts", "ROOT"), ("rls_probes", "PROBE")]
    ledger += [(t, "DIRECT") for t in DIRECT]
    ledger += [(t, "LEVEL1") for t in LEVEL1]
    ledger += [(t, "LEVEL2") for t in LEVEL2]
    ledger += [(t, "EXISTING") for t in EXISTING_TENANT]
    ledger_rows = ",\n".join(
        f"    ('{esc(t)}', '{cls}', "
        f"'{esc('tenant_id = current_setting(app.tenant_id); accounts keyed on id')}')"
        for t, cls in sorted(ledger))
    ledger_names = ", ".join(f"'{esc(t)}'" for t, _ in sorted(ledger))
    out.append(
        "INSERT INTO public.tenant_protected_tables (table_name, class, note) VALUES\n"
        f"{ledger_rows}\n"
        "ON CONFLICT (table_name) DO UPDATE SET class = EXCLUDED.class, note = EXCLUDED.note;\n"
        f"DELETE FROM public.tenant_protected_tables WHERE table_name NOT IN ({ledger_names});\n"
    )

    for tbl, col in sorted(DIRECT.items()):
        out.append(f"ALTER TABLE public.{tbl} ADD COLUMN IF NOT EXISTS tenant_id uuid;")
        out.append(f"COMMENT ON COLUMN public.{tbl}.tenant_id IS 'Tenant (accounts.id). Filled from {col}; enforced by the tenant_isolation policy.';")
    for level in (LEVEL1, LEVEL2):
        for tbl in sorted(level):
            out.append(f"ALTER TABLE public.{tbl} ADD COLUMN IF NOT EXISTS tenant_id uuid;")
            out.append(f"COMMENT ON COLUMN public.{tbl}.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';")

    out.append("\n-- ── backfill, parents before children ────────────────────────────────────────────────────")
    for tbl, col in sorted(DIRECT.items()):
        out.append(f"UPDATE public.{tbl} SET tenant_id = {col} WHERE tenant_id IS NULL AND {col} IS NOT NULL;")
    for level in (LEVEL1, LEVEL2):
        for tbl in sorted(level):
            col, parent = level[tbl]
            out.append(f"UPDATE public.{tbl} c SET tenant_id = p.tenant_id FROM public.{parent} p "
                       f"WHERE c.{col} = p.id AND c.tenant_id IS NULL;")

    # A few tables name their account in a second column as well; use it when the parent is gone
    # (an audit row whose api key was deleted still belongs to the account that issued it).
    out.append("UPDATE public.api_key_events SET tenant_id = owner_id WHERE tenant_id IS NULL AND owner_id IS NOT NULL;")
    out.append("\n-- ── NOT NULL where every row is attributed ──────────────────────────────────────────────")
    nullable = set()
    for ln in unattributed:
        nullable.add(ln.split(":")[0])
    for tbl in sorted(set(DIRECT) | set(LEVEL1) | set(LEVEL2)):
        if tbl in ALWAYS_NULLABLE:
            out.append(f"-- {tbl}: tenant_id stays NULLABLE BY DESIGN (the writer inserts before the account is\n"
                       f"--           known and a later UPDATE fills it; ALWAYS_NULLABLE in the generator).\n"
                       f"--           Fail-closed still holds: an unattributed row is invisible to every tenant.\n")
            continue
        if tbl in nullable:
            out.append(f"-- {tbl}: legacy rows with no owning account stay NULL and INVISIBLE to every tenant\n"
                       f"--           (the policy matches nothing); visible only in the service scope.\n")
            continue
        out.append(f"ALTER TABLE public.{tbl} ALTER COLUMN tenant_id SET NOT NULL;")

    out.append("""
-- ── the trigger: a child row's tenant comes from its parent, never from the caller ──────────
CREATE OR REPLACE FUNCTION public.isw_set_tenant_id() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    m record;
    pid uuid;
    t uuid;
BEGIN
    SELECT * INTO m FROM public.tenant_scope_map WHERE child_table = TG_TABLE_NAME;
    IF NOT FOUND THEN
        RETURN NEW;
    END IF;
    pid := (to_jsonb(NEW) ->> m.parent_column)::uuid;
    IF pid IS NULL THEN
        RETURN NEW;
    END IF;
    -- Runs as the INVOKER, so the parent row is visible only when the caller may see it: a tenant
    -- writing a child row under ANOTHER tenant's parent reads nothing here and the WITH CHECK
    -- refusal follows. The service scope reads every parent.
    EXECUTE format('SELECT tenant_id FROM public.%I WHERE id = $1', m.parent_table) INTO t USING pid;
    IF t IS NOT NULL THEN
        NEW.tenant_id := t;
    END IF;
    RETURN NEW;
END $$;
COMMENT ON FUNCTION public.isw_set_tenant_id() IS
    'BEFORE INSERT/UPDATE trigger: derive the row tenant from its parent (tenant_scope_map). Never lets a writer choose a tenant.';
""")

    for tbl in sorted(set(LEVEL1) | set(LEVEL2)):
        col, parent = (LEVEL1 | LEVEL2)[tbl]
        out.append(f"INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) "
                   f"VALUES ('{tbl}', '{col}', '{parent}') "
                   f"ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, "
                   f"parent_table = EXCLUDED.parent_table;")
    out.append("")
    for tbl in sorted(set(LEVEL1) | set(LEVEL2)):
        col, _ = (LEVEL1 | LEVEL2)[tbl]
        out.append(f"DROP TRIGGER IF EXISTS set_tenant_id ON public.{tbl};")
        out.append(f"CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF {col} ON public.{tbl} "
                   f"FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();")

    # ── LEVEL 0: the row's tenant IS its own account column (kanban t_7e78af3b) ─────────────
    # The backfill above writes `tenant_id = account_id` for existing rows; this trigger keeps that
    # rule true for NEW rows. Without it the NOT NULL refuses every writer that does not bind the
    # column itself — measured: all ~60 `INSERT INTO <DIRECT table>` statements in src/ omit it,
    # and `POST /api/v1/auth/register` answered HTTP 500 on `account_industries`.
    # `inbound_messages` is excluded on purpose: its tenant_id is nullable (legacy rows with a NULL
    # account_id stay unattributed), so it is not of the NOT NULL class.
    out.append("""
-- ── the DIRECT-class trigger: tenant_id := the row's own account column, never the caller's ──
CREATE OR REPLACE FUNCTION public.isw_set_tenant_from_own_account() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.account_id IS NOT NULL THEN
        NEW.tenant_id := NEW.account_id;
    END IF;
    RETURN NEW;
END $$;
COMMENT ON FUNCTION public.isw_set_tenant_from_own_account() IS
    'BEFORE INSERT/UPDATE trigger for DIRECT tables: tenant_id := the row''s own account_id (the backfill rule). Never lets a writer choose a tenant.';
""")
    for tbl, col in sorted(DIRECT.items()):
        if tbl == "inbound_messages":
            continue
        out.append(f"DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.{tbl};")
        out.append(f"CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF {col} "
                   f"ON public.{tbl} FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();")

    out.append("\n-- ── deliberate globals: NO row level security (an earlier experiment left RLS enabled\n--    without a policy on `contacts`, which hides the whole shared pool from a non-owner role) ──")
    for tbl in sorted(GLOBAL):
        if tbl == "rls_probes":
            continue
        out.append(f"ALTER TABLE public.{tbl} DISABLE ROW LEVEL SECURITY;")
    out.append("\n-- ── ENABLE + FORCE ROW LEVEL SECURITY, one policy per table ──────────────────────────────")
    scoped = sorted(set(DIRECT) | set(LEVEL1) | set(LEVEL2) | set(EXISTING_TENANT))
    for tbl in scoped:
        out.append(f"""ALTER TABLE public.{tbl} ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.{tbl} FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.{tbl};
CREATE POLICY tenant_isolation ON public.{tbl} FOR ALL
    USING ({POLICY})
    WITH CHECK ({POLICY});""")

    out.append("""
-- The tenant ROOT: a customer request may see exactly its own account row. `tenant_id` on this
-- table points at the legacy `tenants` hierarchy, so the policy keys on the row's id.
ALTER TABLE public.accounts ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.accounts FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.accounts;
CREATE POLICY tenant_isolation ON public.accounts FOR ALL
    USING (id = nullif(current_setting('app.tenant_id', true), '')::uuid
           OR current_setting('app.service', true) = 'on')
    WITH CHECK (id = nullif(current_setting('app.tenant_id', true), '')::uuid
           OR current_setting('app.service', true) = 'on');

-- The probe table: same policy, so the acceptance test exercises the real rule.
ALTER TABLE public.rls_probes ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.rls_probes FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.rls_probes;
CREATE POLICY tenant_isolation ON public.rls_probes FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
           OR current_setting('app.service', true) = 'on');
""")

    out.append("""
-- ── retire the public-role policies that defeated the tenant policy ─────────────────────────
-- PostgreSQL ORs PERMISSIVE policies, so a leftover `USING (status = 'active')` policy on
-- `campaigns` made EVERY active campaign visible to every tenant — measured live 2026-12-09:
-- tenant A saw all three campaigns through `public_read_active_campaigns`. Those policies existed
-- because the public/participant pages used to run unscoped; since `db::scope::request_scope` those
-- doors run in the SERVICE scope, so the policies are redundant AND dangerous. They are dropped;
-- role-scoped policies for OTHER roles (e.g. `mcp_reader`) are left alone — they widen nothing for
-- the app role.
DO $$
DECLARE p record;
BEGIN
    FOR p IN
        SELECT schemaname, tablename, policyname
          FROM pg_policies
         WHERE schemaname = 'public'
           AND policyname <> 'tenant_isolation'
           AND roles::text = '{public}'
    LOOP
        EXECUTE format('DROP POLICY %I ON %I.%I', p.policyname, p.schemaname, p.tablename);
        RAISE NOTICE 'dropped public-role policy %.% (widened every tenant request)', p.tablename, p.policyname;
    END LOOP;
END $$;
""")
    out.append("-- ── hot-path indexes: every tenant read starts with tenant_id ───────────────────────────")
    for tbl in scoped + ["accounts"]:
        out.append(f"CREATE INDEX IF NOT EXISTS idx_{tbl}_tenant ON public.{tbl} (tenant_id);")
    out.append("CREATE INDEX IF NOT EXISTS idx_accounts_id_tenant ON public.accounts (id);")
    out.append("CREATE INDEX IF NOT EXISTS idx_entries_campaign_tenant ON public.entries (campaign_id, tenant_id);")
    out.append("CREATE INDEX IF NOT EXISTS idx_campaigns_account_tenant ON public.campaigns (account_id, tenant_id);")
    out.append("CREATE INDEX IF NOT EXISTS idx_contacts_tenant_link ON public.contact_tenants (account_id, contact_id);")

    out.append("""
-- ── the boot gate's input: what SHOULD be protected, asserted by the app at startup ─────────
-- src/db/scope.rs::boot_gate() reads these two flags for every table that carries tenant_id and
-- REFUSES to serve if one is missing, so a future migration cannot quietly add an unprotected
-- tenant table.
DO $$
DECLARE n int;
BEGIN
    SELECT count(*) INTO n
      FROM pg_class c JOIN pg_namespace ns ON ns.oid = c.relnamespace
     WHERE ns.nspname = 'public' AND c.relkind = 'r'
       AND c.relrowsecurity IS DISTINCT FROM true;
    RAISE NOTICE 'rls: % public relation(s) without ENABLE ROW LEVEL SECURITY (global tables by design)', n;
END $$;
""")

    print("\n".join(out))


if __name__ == "__main__":
    main()
