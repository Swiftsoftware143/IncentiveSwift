-- Tenant separation AT THE DATABASE (kanban t_5a0bd4fa) — GENERATED FILE, do not hand-edit.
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

INSERT INTO public.tenant_exempt_tables (table_name, reason) VALUES
    ('_migrations', 'migration bookkeeping'),
    ('accounts', 'THE tenant root — policied on id = app.tenant_id, never on a tenant_id column'),
    ('admin_settings', 'platform configuration'),
    ('available_providers', 'provider catalogue'),
    ('business_point_ledger', 'business-domain ledger (business_id, not an account)'),
    ('campaign_email_defaults', 'platform default templates'),
    ('category_redeem_caps', 'platform loyalty policy'),
    ('contacts', 'SHARED identity pool by design; visibility is the contact_tenants link table'),
    ('email_send_log', 'delivery log with no owner column'),
    ('email_templates', 'holds BOTH the platform default templates (aid NULL, 41 rows) and per-account ones; RLS would hide the defaults from every tenant'),
    ('features', 'feature catalogue'),
    ('fleet_data_backfills', 'fleet bookkeeping'),
    ('industries', 'marketplace taxonomy'),
    ('integration_catalogue', 'the Integration Center''s provider catalogue — the five connectable providers, platform-wide'),
    ('integration_provider_presets', 'provider catalogue'),
    ('knowledge_base', 'global help content (14 rows, tenant_id NULL)'),
    ('login_attempts', 'credential throttle keyed on the attempted identifier'),
    ('login_lockouts', 'credential throttle keyed on the attempted identifier'),
    ('loyalty_plans', 'platform loyalty price list'),
    ('plan_tiers', 'plan catalogue'),
    ('plans', 'public price list'),
    ('point_expiry_audit', 'platform job audit'),
    ('point_treasury', 'platform loyalty float'),
    ('referrals', 'business-domain referral record (referrer_id names no account)'),
    ('reward_fee_defaults', 'platform fee schedule for the eight standard rewards, read by seed_standard only; no owner column, no customer rows'),
    ('reward_terms', 'shared per-reward-type terms + FAQ copy (one document per reward type, platform-wide sample; per-account overrides live in legal_defaults)'),
    ('rls_probes', 'cross-tenant test instrument (two columns, no customer data)'),
    ('supplier_milestones', 'business-domain (business_id)'),
    ('tenant_exempt_tables', 'the deliberate-exemption list read by the boot gate'),
    ('tenant_protected_tables', 'the protected-table ledger this migration emits; read by the boot gate'),
    ('tenant_scope_map', 'the parent map this migration installs'),
    ('tenants', 'the tenant registry itself (accounts.tenant_id -> tenants.id)'),
    ('tier_features', 'plan catalogue join'),
    ('travel_destinations', 'Marketing Boost vacation destination catalogue, refreshed at runtime (is93); platform data, no tenant column'),
    ('treasury_funding', 'business-domain (business_id)'),
    ('users', 'legacy tenant-hierarchy login table keyed on tenants.id, not on accounts')
ON CONFLICT (table_name) DO UPDATE SET reason = EXCLUDED.reason;
-- The ledger is generated, so drop rows for tables that no longer exist (a rename must not
-- leave a stale exemption the boot gate would honour).
DELETE FROM public.tenant_exempt_tables WHERE table_name NOT IN ('_migrations', 'accounts', 'admin_settings', 'available_providers', 'business_point_ledger', 'campaign_email_defaults', 'category_redeem_caps', 'contacts', 'email_send_log', 'email_templates', 'features', 'fleet_data_backfills', 'industries', 'integration_catalogue', 'integration_provider_presets', 'knowledge_base', 'login_attempts', 'login_lockouts', 'loyalty_plans', 'plan_tiers', 'plans', 'point_expiry_audit', 'point_treasury', 'referrals', 'reward_fee_defaults', 'reward_terms', 'rls_probes', 'supplier_milestones', 'tenant_exempt_tables', 'tenant_protected_tables', 'tenant_scope_map', 'tenants', 'tier_features', 'travel_destinations', 'treasury_funding', 'users');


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

INSERT INTO public.tenant_protected_tables (table_name, class, note) VALUES
    ('account_erasure_billing_docs', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('account_erasures', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('account_industries', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('accounts', 'ROOT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('affiliate_attributions', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('answers', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('api_credentials', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('api_key_events', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('api_key_reveals', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('api_keys', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('business_loyalty_deals', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('business_pledges', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('calendar_events', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('call_logs', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_abuse_events', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_action_completions', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_actions', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_crm_mapping', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_custom_fields', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_daily_limits', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_daily_stats', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_email_fires', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_email_templates', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_gallery_settings', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_gallery_votes', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_integrations', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_milestones', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_milestones_achieved', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_points_balance', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_points_ledger', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_prize_inventory', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_redirect_pages', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_redirects', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_referral_friends', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_referrals', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_reward_tiers', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_rules', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_secret_code_redemptions', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_secret_codes', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_streaks', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaign_wins', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('campaigns', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('categories', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('chat_sessions', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('checkout_sessions', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('consent_check_log', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('contact_tags', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('contact_tenants', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('coreswift_push_queue', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('credit_transactions', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('custom_domains', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('delivery_log', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('earn_channels', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('earn_click_log', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('email_changes', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('email_consent', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('email_message_log', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('email_suppressions', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('email_throttle_events', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('entries', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('feedback', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('inbound_messages', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('integration_targets', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('iqs_assets', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('iqs_funnels', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('iqs_questions', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('iqs_submissions', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('journal_entries', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('kiosk_devices', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('kiosk_submissions', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('leads', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('legal_defaults', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('library_destinations', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('library_media', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('library_messages', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('library_questions', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_activity', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_badges', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_checkins', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_enrollments', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_events', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_members', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_milestones', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_milestones_completed', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_online_actions', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_programs', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_reward_tiers', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_rewards_earned', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_scans', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_secret_code_redemptions', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_secret_codes', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('loyalty_tiers', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('marketing_boost_config', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('member_badges', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('offers', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('password_resets', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('payment_processor_settings', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('payment_providers', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('payment_webhook_events', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('pending_emails', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('point_issuance_log', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('point_redemption_log', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('point_redemptions', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('portfolio_companies', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('private_email_api_keys', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('private_email_attachments', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('private_email_boxes', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('private_email_domains', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('private_email_folders', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('private_email_labels', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('private_email_message_labels', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('private_email_messages', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('private_email_storage_notices', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('provider_keys', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('provision_events', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('questions', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('quiz_delivery_jobs', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('quiz_integrations', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('quiz_sessions', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('quiz_versions', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('quizzes', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('referral_credit_log', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('referral_credits', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('referral_fraud_flags', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('referral_reward_log', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('reserved_label_grants', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('reviews', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('reward_claims', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('reward_coupon_pool', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('reward_deliveries', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('reward_images', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('reward_travel_destinations', 'LEVEL2', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('rewards', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('rls_probes', 'PROBE', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('sms_numbers', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('sms_suppressions', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('stripe_checkout_sessions', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('supplier_tier_config', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('support_ticket_messages', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('support_tickets', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('surfaces', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('tag_groups', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('tags', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('team_members', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('tenant_email_limits', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('tenant_email_signatures', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('tenant_logos', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('tenant_settings', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('treasury_holds', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('user_avatars', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('verified_purchases', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('widget_snippets', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('workspace_username_history', 'LEVEL1', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('workspaces', 'EXISTING', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id')
ON CONFLICT (table_name) DO UPDATE SET class = EXCLUDED.class, note = EXCLUDED.note;
DELETE FROM public.tenant_protected_tables WHERE table_name NOT IN ('account_erasure_billing_docs', 'account_erasures', 'account_industries', 'accounts', 'affiliate_attributions', 'answers', 'api_credentials', 'api_key_events', 'api_key_reveals', 'api_keys', 'business_loyalty_deals', 'business_pledges', 'calendar_events', 'call_logs', 'campaign_abuse_events', 'campaign_action_completions', 'campaign_actions', 'campaign_crm_mapping', 'campaign_custom_fields', 'campaign_daily_limits', 'campaign_daily_stats', 'campaign_email_fires', 'campaign_email_templates', 'campaign_gallery_settings', 'campaign_gallery_votes', 'campaign_integrations', 'campaign_milestones', 'campaign_milestones_achieved', 'campaign_points_balance', 'campaign_points_ledger', 'campaign_prize_inventory', 'campaign_redirect_pages', 'campaign_redirects', 'campaign_referral_friends', 'campaign_referrals', 'campaign_reward_tiers', 'campaign_rules', 'campaign_secret_code_redemptions', 'campaign_secret_codes', 'campaign_streaks', 'campaign_wins', 'campaigns', 'categories', 'chat_sessions', 'checkout_sessions', 'consent_check_log', 'contact_tags', 'contact_tenants', 'coreswift_push_queue', 'credit_transactions', 'custom_domains', 'delivery_log', 'earn_channels', 'earn_click_log', 'email_changes', 'email_consent', 'email_message_log', 'email_suppressions', 'email_throttle_events', 'entries', 'feedback', 'inbound_messages', 'integration_targets', 'iqs_assets', 'iqs_funnels', 'iqs_questions', 'iqs_submissions', 'journal_entries', 'kiosk_devices', 'kiosk_submissions', 'leads', 'legal_defaults', 'library_destinations', 'library_media', 'library_messages', 'library_questions', 'loyalty_activity', 'loyalty_badges', 'loyalty_checkins', 'loyalty_enrollments', 'loyalty_events', 'loyalty_members', 'loyalty_milestones', 'loyalty_milestones_completed', 'loyalty_online_actions', 'loyalty_programs', 'loyalty_reward_tiers', 'loyalty_rewards_earned', 'loyalty_scans', 'loyalty_secret_code_redemptions', 'loyalty_secret_codes', 'loyalty_tiers', 'marketing_boost_config', 'member_badges', 'offers', 'password_resets', 'payment_processor_settings', 'payment_providers', 'payment_webhook_events', 'pending_emails', 'point_issuance_log', 'point_redemption_log', 'point_redemptions', 'portfolio_companies', 'private_email_api_keys', 'private_email_attachments', 'private_email_boxes', 'private_email_domains', 'private_email_folders', 'private_email_labels', 'private_email_message_labels', 'private_email_messages', 'private_email_storage_notices', 'provider_keys', 'provision_events', 'questions', 'quiz_delivery_jobs', 'quiz_integrations', 'quiz_sessions', 'quiz_versions', 'quizzes', 'referral_credit_log', 'referral_credits', 'referral_fraud_flags', 'referral_reward_log', 'reserved_label_grants', 'reviews', 'reward_claims', 'reward_coupon_pool', 'reward_deliveries', 'reward_images', 'reward_travel_destinations', 'rewards', 'rls_probes', 'sms_numbers', 'sms_suppressions', 'stripe_checkout_sessions', 'supplier_tier_config', 'support_ticket_messages', 'support_tickets', 'surfaces', 'tag_groups', 'tags', 'team_members', 'tenant_email_limits', 'tenant_email_signatures', 'tenant_logos', 'tenant_settings', 'treasury_holds', 'user_avatars', 'verified_purchases', 'widget_snippets', 'workspace_username_history', 'workspaces');

ALTER TABLE public.account_erasures ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.account_erasures.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.account_industries ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.account_industries.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.affiliate_attributions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.affiliate_attributions.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.api_credentials ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.api_credentials.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.campaigns ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaigns.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.chat_sessions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.chat_sessions.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.checkout_sessions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.checkout_sessions.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.consent_check_log ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.consent_check_log.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.contact_tenants ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.contact_tenants.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.coreswift_push_queue ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.coreswift_push_queue.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.credit_transactions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.credit_transactions.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.earn_channels ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.earn_channels.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.email_changes ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.email_changes.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.inbound_messages ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.inbound_messages.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.integration_targets ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.integration_targets.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.iqs_assets ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.iqs_assets.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.iqs_funnels ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.iqs_funnels.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.kiosk_devices ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.kiosk_devices.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.legal_defaults ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.legal_defaults.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.library_destinations ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.library_destinations.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.library_media ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.library_media.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.library_messages ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.library_messages.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.library_questions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.library_questions.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_badges ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_badges.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_programs ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_programs.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.marketing_boost_config ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.marketing_boost_config.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.member_badges ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.member_badges.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.password_resets ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.password_resets.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.payment_processor_settings ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.payment_processor_settings.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.payment_providers ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.payment_providers.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.payment_webhook_events ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.payment_webhook_events.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.pending_emails ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.pending_emails.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.portfolio_companies ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.portfolio_companies.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.provider_keys ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.provider_keys.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.provision_events ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.provision_events.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.referral_credits ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.referral_credits.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.referral_fraud_flags ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.referral_fraud_flags.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.rewards ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.rewards.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.sms_numbers ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.sms_numbers.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.stripe_checkout_sessions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.stripe_checkout_sessions.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.surfaces ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.surfaces.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.tag_groups ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.tag_groups.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.tags ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.tags.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.verified_purchases ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.verified_purchases.tenant_id IS 'Tenant (accounts.id). Filled from account_id; enforced by the tenant_isolation policy.';
ALTER TABLE public.account_erasure_billing_docs ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.account_erasure_billing_docs.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.api_key_events ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.api_key_events.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.business_loyalty_deals ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.business_loyalty_deals.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.business_pledges ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.business_pledges.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_abuse_events ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_abuse_events.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_action_completions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_action_completions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_actions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_actions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_crm_mapping ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_crm_mapping.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_custom_fields ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_custom_fields.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_daily_limits ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_daily_limits.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_daily_stats ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_daily_stats.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_email_fires ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_email_fires.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_email_templates ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_email_templates.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_gallery_settings ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_gallery_settings.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_gallery_votes ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_gallery_votes.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_integrations ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_integrations.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_milestones ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_milestones.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_milestones_achieved ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_milestones_achieved.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_points_balance ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_points_balance.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_points_ledger ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_points_ledger.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_prize_inventory ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_prize_inventory.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_redirect_pages ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_redirect_pages.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_redirects ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_redirects.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_referrals ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_referrals.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_reward_tiers ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_reward_tiers.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_rules ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_rules.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_secret_code_redemptions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_secret_code_redemptions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_secret_codes ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_secret_codes.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_streaks ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_streaks.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_wins ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_wins.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.contact_tags ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.contact_tags.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.earn_click_log ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.earn_click_log.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.entries.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.iqs_questions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.iqs_questions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.iqs_submissions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.iqs_submissions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.kiosk_submissions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.kiosk_submissions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_enrollments ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_enrollments.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_events ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_events.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_members ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_members.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_milestones ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_milestones.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_reward_tiers ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_reward_tiers.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_scans ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_scans.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_secret_codes ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_secret_codes.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_tiers ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_tiers.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.point_issuance_log ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.point_issuance_log.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.point_redemption_log ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.point_redemption_log.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.point_redemptions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.point_redemptions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.private_email_message_labels ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.private_email_message_labels.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.questions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.questions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.referral_credit_log ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.referral_credit_log.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.referral_reward_log ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.referral_reward_log.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.reserved_label_grants ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.reserved_label_grants.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.reward_claims ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.reward_claims.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.reward_coupon_pool ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.reward_coupon_pool.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.reward_deliveries ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.reward_deliveries.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.supplier_tier_config ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.supplier_tier_config.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.support_ticket_messages ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.support_ticket_messages.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.treasury_holds ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.treasury_holds.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.user_avatars ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.user_avatars.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.widget_snippets ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.widget_snippets.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.workspace_username_history ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.workspace_username_history.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.answers ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.answers.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.campaign_referral_friends ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.campaign_referral_friends.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.delivery_log ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.delivery_log.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_activity ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_activity.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_checkins ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_checkins.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_milestones_completed ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_milestones_completed.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_online_actions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_online_actions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_rewards_earned ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_rewards_earned.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.loyalty_secret_code_redemptions ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.loyalty_secret_code_redemptions.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.reward_images ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.reward_images.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';
ALTER TABLE public.reward_travel_destinations ADD COLUMN IF NOT EXISTS tenant_id uuid;
COMMENT ON COLUMN public.reward_travel_destinations.tenant_id IS 'Tenant (accounts.id). Filled from its parent by isw_set_tenant_id(); enforced by the tenant_isolation policy.';

-- ── backfill, parents before children ────────────────────────────────────────────────────
UPDATE public.account_erasures SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.account_industries SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.affiliate_attributions SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.api_credentials SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.campaigns SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.chat_sessions SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.checkout_sessions SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.consent_check_log SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.contact_tenants SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.coreswift_push_queue SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.credit_transactions SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.earn_channels SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.email_changes SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.inbound_messages SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.integration_targets SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.iqs_assets SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.iqs_funnels SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.kiosk_devices SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.legal_defaults SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.library_destinations SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.library_media SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.library_messages SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.library_questions SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.loyalty_badges SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.loyalty_programs SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.marketing_boost_config SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.member_badges SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.password_resets SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.payment_processor_settings SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.payment_providers SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.payment_webhook_events SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.pending_emails SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.portfolio_companies SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.provider_keys SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.provision_events SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.referral_credits SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.referral_fraud_flags SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.rewards SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.sms_numbers SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.stripe_checkout_sessions SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.surfaces SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.tag_groups SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.tags SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.verified_purchases SET tenant_id = account_id WHERE tenant_id IS NULL AND account_id IS NOT NULL;
UPDATE public.account_erasure_billing_docs c SET tenant_id = p.tenant_id FROM public.account_erasures p WHERE c.erasure_id = p.id AND c.tenant_id IS NULL;
UPDATE public.api_key_events c SET tenant_id = p.tenant_id FROM public.api_keys p WHERE c.key_id = p.id AND c.tenant_id IS NULL;
UPDATE public.business_loyalty_deals c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.business_pledges c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_abuse_events c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_action_completions c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_actions c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_crm_mapping c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_custom_fields c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_daily_limits c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_daily_stats c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_email_fires c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_email_templates c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_gallery_settings c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_gallery_votes c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_integrations c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_milestones c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_milestones_achieved c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_points_balance c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_points_ledger c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_prize_inventory c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_redirect_pages c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_redirects c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_referrals c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_reward_tiers c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_rules c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_secret_code_redemptions c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_secret_codes c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_streaks c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_wins c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.contact_tags c SET tenant_id = p.tenant_id FROM public.tags p WHERE c.tag_id = p.id AND c.tenant_id IS NULL;
UPDATE public.earn_click_log c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.entries c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.iqs_questions c SET tenant_id = p.tenant_id FROM public.iqs_funnels p WHERE c.funnel_id = p.id AND c.tenant_id IS NULL;
UPDATE public.iqs_submissions c SET tenant_id = p.tenant_id FROM public.iqs_funnels p WHERE c.funnel_id = p.id AND c.tenant_id IS NULL;
UPDATE public.kiosk_submissions c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_enrollments c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_events c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_members c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_milestones c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.loyalty_program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_reward_tiers c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_scans c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_secret_codes c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_tiers c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.loyalty_program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.point_issuance_log c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.point_redemption_log c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.point_redemptions c SET tenant_id = p.tenant_id FROM public.workspaces p WHERE c.workspace_id = p.id AND c.tenant_id IS NULL;
UPDATE public.private_email_message_labels c SET tenant_id = p.tenant_id FROM public.private_email_messages p WHERE c.message_id = p.id AND c.tenant_id IS NULL;
UPDATE public.questions c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.referral_credit_log c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.referral_reward_log c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.reserved_label_grants c SET tenant_id = p.tenant_id FROM public.workspaces p WHERE c.workspace_id = p.id AND c.tenant_id IS NULL;
UPDATE public.reward_claims c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.reward_coupon_pool c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.reward_deliveries c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.supplier_tier_config c SET tenant_id = p.tenant_id FROM public.loyalty_programs p WHERE c.program_id = p.id AND c.tenant_id IS NULL;
UPDATE public.support_ticket_messages c SET tenant_id = p.tenant_id FROM public.support_tickets p WHERE c.ticket_id = p.id AND c.tenant_id IS NULL;
UPDATE public.treasury_holds c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.user_avatars c SET tenant_id = p.tenant_id FROM public.accounts p WHERE c.user_id = p.id AND c.tenant_id IS NULL;
UPDATE public.widget_snippets c SET tenant_id = p.tenant_id FROM public.campaigns p WHERE c.campaign_id = p.id AND c.tenant_id IS NULL;
UPDATE public.workspace_username_history c SET tenant_id = p.tenant_id FROM public.workspaces p WHERE c.workspace_id = p.id AND c.tenant_id IS NULL;
UPDATE public.answers c SET tenant_id = p.tenant_id FROM public.entries p WHERE c.entry_id = p.id AND c.tenant_id IS NULL;
UPDATE public.campaign_referral_friends c SET tenant_id = p.tenant_id FROM public.campaign_referrals p WHERE c.referral_id = p.id AND c.tenant_id IS NULL;
UPDATE public.delivery_log c SET tenant_id = p.tenant_id FROM public.entries p WHERE c.entry_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_activity c SET tenant_id = p.tenant_id FROM public.loyalty_members p WHERE c.member_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_checkins c SET tenant_id = p.tenant_id FROM public.entries p WHERE c.entry_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_milestones_completed c SET tenant_id = p.tenant_id FROM public.loyalty_members p WHERE c.member_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_online_actions c SET tenant_id = p.tenant_id FROM public.loyalty_members p WHERE c.member_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_rewards_earned c SET tenant_id = p.tenant_id FROM public.loyalty_members p WHERE c.member_id = p.id AND c.tenant_id IS NULL;
UPDATE public.loyalty_secret_code_redemptions c SET tenant_id = p.tenant_id FROM public.loyalty_members p WHERE c.member_id = p.id AND c.tenant_id IS NULL;
UPDATE public.reward_images c SET tenant_id = p.tenant_id FROM public.rewards p WHERE c.reward_id = p.id AND c.tenant_id IS NULL;
UPDATE public.reward_travel_destinations c SET tenant_id = p.tenant_id FROM public.rewards p WHERE c.reward_id = p.id AND c.tenant_id IS NULL;
UPDATE public.api_key_events SET tenant_id = owner_id WHERE tenant_id IS NULL AND owner_id IS NOT NULL;

-- ── NOT NULL where every row is attributed ──────────────────────────────────────────────
ALTER TABLE public.account_erasure_billing_docs ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.account_erasures ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.account_industries ALTER COLUMN tenant_id SET NOT NULL;
-- affiliate_attributions: tenant_id stays NULLABLE BY DESIGN (the writer inserts before the account is
--           known and a later UPDATE fills it; ALWAYS_NULLABLE in the generator).
--           Fail-closed still holds: an unattributed row is invisible to every tenant.

ALTER TABLE public.answers ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.api_credentials ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.api_key_events ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.business_loyalty_deals ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.business_pledges ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_abuse_events ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_action_completions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_actions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_crm_mapping ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_custom_fields ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_daily_limits ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_daily_stats ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_email_fires ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_email_templates ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_gallery_settings ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_gallery_votes ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_integrations ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_milestones ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_milestones_achieved ALTER COLUMN tenant_id SET NOT NULL;
-- campaign_points_balance: legacy rows with no owning account stay NULL and INVISIBLE to every tenant
--           (the policy matches nothing); visible only in the service scope.

ALTER TABLE public.campaign_points_ledger ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_prize_inventory ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_redirect_pages ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_redirects ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_referral_friends ALTER COLUMN tenant_id SET NOT NULL;
-- campaign_referrals: legacy rows with no owning account stay NULL and INVISIBLE to every tenant
--           (the policy matches nothing); visible only in the service scope.

ALTER TABLE public.campaign_reward_tiers ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_rules ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_secret_code_redemptions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_secret_codes ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_streaks ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaign_wins ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.campaigns ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.chat_sessions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.checkout_sessions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.consent_check_log ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.contact_tags ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.contact_tenants ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.coreswift_push_queue ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.credit_transactions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.delivery_log ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.earn_channels ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.earn_click_log ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.email_changes ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.entries ALTER COLUMN tenant_id SET NOT NULL;
-- inbound_messages: tenant_id stays NULLABLE BY DESIGN (the writer inserts before the account is
--           known and a later UPDATE fills it; ALWAYS_NULLABLE in the generator).
--           Fail-closed still holds: an unattributed row is invisible to every tenant.

ALTER TABLE public.integration_targets ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.iqs_assets ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.iqs_funnels ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.iqs_questions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.iqs_submissions ALTER COLUMN tenant_id SET NOT NULL;
-- kiosk_devices: tenant_id stays NULLABLE BY DESIGN (the writer inserts before the account is
--           known and a later UPDATE fills it; ALWAYS_NULLABLE in the generator).
--           Fail-closed still holds: an unattributed row is invisible to every tenant.

ALTER TABLE public.kiosk_submissions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.legal_defaults ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.library_destinations ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.library_media ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.library_messages ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.library_questions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_activity ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_badges ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_checkins ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_enrollments ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_events ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_members ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_milestones ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_milestones_completed ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_online_actions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_programs ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_reward_tiers ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_rewards_earned ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_scans ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_secret_code_redemptions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_secret_codes ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.loyalty_tiers ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.marketing_boost_config ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.member_badges ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.password_resets ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.payment_processor_settings ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.payment_providers ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.payment_webhook_events ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.pending_emails ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.point_issuance_log ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.point_redemption_log ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.point_redemptions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.portfolio_companies ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.private_email_message_labels ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.provider_keys ALTER COLUMN tenant_id SET NOT NULL;
-- provision_events: tenant_id stays NULLABLE BY DESIGN (the writer inserts before the account is
--           known and a later UPDATE fills it; ALWAYS_NULLABLE in the generator).
--           Fail-closed still holds: an unattributed row is invisible to every tenant.

ALTER TABLE public.questions ALTER COLUMN tenant_id SET NOT NULL;
-- referral_credit_log: legacy rows with no owning account stay NULL and INVISIBLE to every tenant
--           (the policy matches nothing); visible only in the service scope.

ALTER TABLE public.referral_credits ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.referral_fraud_flags ALTER COLUMN tenant_id SET NOT NULL;
-- referral_reward_log: legacy rows with no owning account stay NULL and INVISIBLE to every tenant
--           (the policy matches nothing); visible only in the service scope.

ALTER TABLE public.reserved_label_grants ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.reward_claims ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.reward_coupon_pool ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.reward_deliveries ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.reward_images ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.reward_travel_destinations ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.rewards ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.sms_numbers ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.stripe_checkout_sessions ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.supplier_tier_config ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.support_ticket_messages ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.surfaces ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.tag_groups ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.tags ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.treasury_holds ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.user_avatars ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.verified_purchases ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.widget_snippets ALTER COLUMN tenant_id SET NOT NULL;
ALTER TABLE public.workspace_username_history ALTER COLUMN tenant_id SET NOT NULL;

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

INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('account_erasure_billing_docs', 'erasure_id', 'account_erasures') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('answers', 'entry_id', 'entries') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('api_key_events', 'key_id', 'api_keys') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('business_loyalty_deals', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('business_pledges', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_abuse_events', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_action_completions', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_actions', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_crm_mapping', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_custom_fields', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_daily_limits', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_daily_stats', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_email_fires', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_email_templates', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_gallery_settings', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_gallery_votes', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_integrations', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_milestones', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_milestones_achieved', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_points_balance', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_points_ledger', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_prize_inventory', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_redirect_pages', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_redirects', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_referral_friends', 'referral_id', 'campaign_referrals') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_referrals', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_reward_tiers', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_rules', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_secret_code_redemptions', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_secret_codes', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_streaks', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('campaign_wins', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('contact_tags', 'tag_id', 'tags') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('delivery_log', 'entry_id', 'entries') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('earn_click_log', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('entries', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('iqs_questions', 'funnel_id', 'iqs_funnels') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('iqs_submissions', 'funnel_id', 'iqs_funnels') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('kiosk_submissions', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_activity', 'member_id', 'loyalty_members') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_checkins', 'entry_id', 'entries') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_enrollments', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_events', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_members', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_milestones', 'loyalty_program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_milestones_completed', 'member_id', 'loyalty_members') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_online_actions', 'member_id', 'loyalty_members') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_reward_tiers', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_rewards_earned', 'member_id', 'loyalty_members') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_scans', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_secret_code_redemptions', 'member_id', 'loyalty_members') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_secret_codes', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('loyalty_tiers', 'loyalty_program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('point_issuance_log', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('point_redemption_log', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('point_redemptions', 'workspace_id', 'workspaces') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('private_email_message_labels', 'message_id', 'private_email_messages') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('questions', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('referral_credit_log', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('referral_reward_log', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('reserved_label_grants', 'workspace_id', 'workspaces') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('reward_claims', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('reward_coupon_pool', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('reward_deliveries', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('reward_images', 'reward_id', 'rewards') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('reward_travel_destinations', 'reward_id', 'rewards') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('supplier_tier_config', 'program_id', 'loyalty_programs') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('support_ticket_messages', 'ticket_id', 'support_tickets') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('treasury_holds', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('user_avatars', 'user_id', 'accounts') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('widget_snippets', 'campaign_id', 'campaigns') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES ('workspace_username_history', 'workspace_id', 'workspaces') ON CONFLICT (child_table) DO UPDATE SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;

DROP TRIGGER IF EXISTS set_tenant_id ON public.account_erasure_billing_docs;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF erasure_id ON public.account_erasure_billing_docs FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.answers;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF entry_id ON public.answers FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.api_key_events;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF key_id ON public.api_key_events FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.business_loyalty_deals;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.business_loyalty_deals FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.business_pledges;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.business_pledges FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_abuse_events;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_abuse_events FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_action_completions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_action_completions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_actions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_actions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_crm_mapping;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_crm_mapping FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_custom_fields;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_custom_fields FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_daily_limits;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_daily_limits FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_daily_stats;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_daily_stats FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_email_fires;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_email_fires FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_email_templates;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_email_templates FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_gallery_settings;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_gallery_settings FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_gallery_votes;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_gallery_votes FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_integrations;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_integrations FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_milestones;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_milestones FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_milestones_achieved;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_milestones_achieved FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_points_balance;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_points_balance FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_points_ledger;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_points_ledger FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_prize_inventory;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_prize_inventory FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_redirect_pages;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_redirect_pages FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_redirects;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_redirects FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_referral_friends;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF referral_id ON public.campaign_referral_friends FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_referrals;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_referrals FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_reward_tiers;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_reward_tiers FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_rules;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_rules FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_secret_code_redemptions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_secret_code_redemptions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_secret_codes;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_secret_codes FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_streaks;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_streaks FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.campaign_wins;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.campaign_wins FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.contact_tags;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF tag_id ON public.contact_tags FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.delivery_log;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF entry_id ON public.delivery_log FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.earn_click_log;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.earn_click_log FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.entries;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.entries FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.iqs_questions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF funnel_id ON public.iqs_questions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.iqs_submissions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF funnel_id ON public.iqs_submissions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.kiosk_submissions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.kiosk_submissions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_activity;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF member_id ON public.loyalty_activity FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_checkins;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF entry_id ON public.loyalty_checkins FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_enrollments;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.loyalty_enrollments FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_events;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.loyalty_events FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_members;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.loyalty_members FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_milestones;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF loyalty_program_id ON public.loyalty_milestones FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_milestones_completed;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF member_id ON public.loyalty_milestones_completed FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_online_actions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF member_id ON public.loyalty_online_actions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_reward_tiers;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.loyalty_reward_tiers FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_rewards_earned;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF member_id ON public.loyalty_rewards_earned FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_scans;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.loyalty_scans FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_secret_code_redemptions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF member_id ON public.loyalty_secret_code_redemptions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_secret_codes;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.loyalty_secret_codes FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.loyalty_tiers;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF loyalty_program_id ON public.loyalty_tiers FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.point_issuance_log;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.point_issuance_log FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.point_redemption_log;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.point_redemption_log FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.point_redemptions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF workspace_id ON public.point_redemptions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.private_email_message_labels;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF message_id ON public.private_email_message_labels FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.questions;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.questions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.referral_credit_log;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.referral_credit_log FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.referral_reward_log;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.referral_reward_log FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.reserved_label_grants;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF workspace_id ON public.reserved_label_grants FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.reward_claims;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.reward_claims FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.reward_coupon_pool;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.reward_coupon_pool FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.reward_deliveries;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.reward_deliveries FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.reward_images;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF reward_id ON public.reward_images FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.reward_travel_destinations;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF reward_id ON public.reward_travel_destinations FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.supplier_tier_config;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF program_id ON public.supplier_tier_config FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.support_ticket_messages;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF ticket_id ON public.support_ticket_messages FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.treasury_holds;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.treasury_holds FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.user_avatars;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF user_id ON public.user_avatars FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.widget_snippets;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF campaign_id ON public.widget_snippets FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS set_tenant_id ON public.workspace_username_history;
CREATE TRIGGER set_tenant_id BEFORE INSERT OR UPDATE OF workspace_id ON public.workspace_username_history FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();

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

DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.account_erasures;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.account_erasures FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.account_industries;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.account_industries FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.affiliate_attributions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.affiliate_attributions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.api_credentials;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.api_credentials FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.campaigns;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.campaigns FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.chat_sessions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.chat_sessions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.checkout_sessions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.checkout_sessions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.consent_check_log;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.consent_check_log FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.contact_tenants;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.contact_tenants FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.coreswift_push_queue;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.coreswift_push_queue FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.credit_transactions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.credit_transactions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.earn_channels;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.earn_channels FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.email_changes;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.email_changes FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.integration_targets;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.integration_targets FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.iqs_assets;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.iqs_assets FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.iqs_funnels;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.iqs_funnels FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.kiosk_devices;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.kiosk_devices FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.legal_defaults;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.legal_defaults FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.library_destinations;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.library_destinations FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.library_media;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.library_media FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.library_messages;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.library_messages FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.library_questions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.library_questions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.loyalty_badges;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.loyalty_badges FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.loyalty_programs;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.loyalty_programs FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.marketing_boost_config;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.marketing_boost_config FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.member_badges;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.member_badges FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.password_resets;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.password_resets FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.payment_processor_settings;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.payment_processor_settings FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.payment_providers;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.payment_providers FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.payment_webhook_events;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.payment_webhook_events FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.pending_emails;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.pending_emails FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.portfolio_companies;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.portfolio_companies FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.provider_keys;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.provider_keys FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.provision_events;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.provision_events FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.referral_credits;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.referral_credits FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.referral_fraud_flags;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.referral_fraud_flags FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.rewards;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.rewards FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.sms_numbers;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.sms_numbers FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.stripe_checkout_sessions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.stripe_checkout_sessions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.surfaces;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.surfaces FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.tag_groups;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.tag_groups FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.tags;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.tags FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.verified_purchases;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.verified_purchases FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();

-- ── deliberate globals: NO row level security (an earlier experiment left RLS enabled
--    without a policy on `contacts`, which hides the whole shared pool from a non-owner role) ──
ALTER TABLE public._migrations DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.accounts DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.admin_settings DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.available_providers DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.business_point_ledger DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_email_defaults DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.category_redeem_caps DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.contacts DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.email_send_log DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.email_templates DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.features DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.fleet_data_backfills DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.industries DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.integration_catalogue DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.integration_provider_presets DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.knowledge_base DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.login_attempts DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.login_lockouts DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_plans DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.plan_tiers DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.plans DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.point_expiry_audit DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.point_treasury DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.referrals DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.reward_fee_defaults DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.reward_terms DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.supplier_milestones DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.tenant_exempt_tables DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.tenant_protected_tables DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.tenant_scope_map DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.tenants DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.tier_features DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.travel_destinations DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.treasury_funding DISABLE ROW LEVEL SECURITY;
ALTER TABLE public.users DISABLE ROW LEVEL SECURITY;

-- ── ENABLE + FORCE ROW LEVEL SECURITY, one policy per table ──────────────────────────────
ALTER TABLE public.account_erasure_billing_docs ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.account_erasure_billing_docs FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.account_erasure_billing_docs;
CREATE POLICY tenant_isolation ON public.account_erasure_billing_docs FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.account_erasures ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.account_erasures FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.account_erasures;
CREATE POLICY tenant_isolation ON public.account_erasures FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.account_industries ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.account_industries FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.account_industries;
CREATE POLICY tenant_isolation ON public.account_industries FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.affiliate_attributions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.affiliate_attributions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.affiliate_attributions;
CREATE POLICY tenant_isolation ON public.affiliate_attributions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.answers ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.answers FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.answers;
CREATE POLICY tenant_isolation ON public.answers FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.api_credentials ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.api_credentials FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.api_credentials;
CREATE POLICY tenant_isolation ON public.api_credentials FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.api_key_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.api_key_events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.api_key_events;
CREATE POLICY tenant_isolation ON public.api_key_events FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.api_key_reveals ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.api_key_reveals FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.api_key_reveals;
CREATE POLICY tenant_isolation ON public.api_key_reveals FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.api_keys ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.api_keys FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.api_keys;
CREATE POLICY tenant_isolation ON public.api_keys FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.business_loyalty_deals ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.business_loyalty_deals FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.business_loyalty_deals;
CREATE POLICY tenant_isolation ON public.business_loyalty_deals FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.business_pledges ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.business_pledges FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.business_pledges;
CREATE POLICY tenant_isolation ON public.business_pledges FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.calendar_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.calendar_events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.calendar_events;
CREATE POLICY tenant_isolation ON public.calendar_events FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.call_logs ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.call_logs FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.call_logs;
CREATE POLICY tenant_isolation ON public.call_logs FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_abuse_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_abuse_events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_abuse_events;
CREATE POLICY tenant_isolation ON public.campaign_abuse_events FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_action_completions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_action_completions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_action_completions;
CREATE POLICY tenant_isolation ON public.campaign_action_completions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_actions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_actions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_actions;
CREATE POLICY tenant_isolation ON public.campaign_actions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_crm_mapping ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_crm_mapping FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_crm_mapping;
CREATE POLICY tenant_isolation ON public.campaign_crm_mapping FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_custom_fields ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_custom_fields FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_custom_fields;
CREATE POLICY tenant_isolation ON public.campaign_custom_fields FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_daily_limits ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_daily_limits FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_daily_limits;
CREATE POLICY tenant_isolation ON public.campaign_daily_limits FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_daily_stats ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_daily_stats FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_daily_stats;
CREATE POLICY tenant_isolation ON public.campaign_daily_stats FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_email_fires ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_email_fires FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_email_fires;
CREATE POLICY tenant_isolation ON public.campaign_email_fires FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_email_templates ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_email_templates FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_email_templates;
CREATE POLICY tenant_isolation ON public.campaign_email_templates FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_gallery_settings ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_gallery_settings FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_gallery_settings;
CREATE POLICY tenant_isolation ON public.campaign_gallery_settings FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_gallery_votes ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_gallery_votes FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_gallery_votes;
CREATE POLICY tenant_isolation ON public.campaign_gallery_votes FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_integrations ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_integrations FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_integrations;
CREATE POLICY tenant_isolation ON public.campaign_integrations FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_milestones ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_milestones FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_milestones;
CREATE POLICY tenant_isolation ON public.campaign_milestones FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_milestones_achieved ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_milestones_achieved FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_milestones_achieved;
CREATE POLICY tenant_isolation ON public.campaign_milestones_achieved FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_points_balance ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_points_balance FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_points_balance;
CREATE POLICY tenant_isolation ON public.campaign_points_balance FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_points_ledger ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_points_ledger FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_points_ledger;
CREATE POLICY tenant_isolation ON public.campaign_points_ledger FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_prize_inventory ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_prize_inventory FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_prize_inventory;
CREATE POLICY tenant_isolation ON public.campaign_prize_inventory FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_redirect_pages ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_redirect_pages FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_redirect_pages;
CREATE POLICY tenant_isolation ON public.campaign_redirect_pages FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_redirects ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_redirects FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_redirects;
CREATE POLICY tenant_isolation ON public.campaign_redirects FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_referral_friends ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_referral_friends FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_referral_friends;
CREATE POLICY tenant_isolation ON public.campaign_referral_friends FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_referrals ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_referrals FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_referrals;
CREATE POLICY tenant_isolation ON public.campaign_referrals FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_reward_tiers ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_reward_tiers FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_reward_tiers;
CREATE POLICY tenant_isolation ON public.campaign_reward_tiers FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_rules ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_rules FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_rules;
CREATE POLICY tenant_isolation ON public.campaign_rules FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_secret_code_redemptions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_secret_code_redemptions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_secret_code_redemptions;
CREATE POLICY tenant_isolation ON public.campaign_secret_code_redemptions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_secret_codes ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_secret_codes FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_secret_codes;
CREATE POLICY tenant_isolation ON public.campaign_secret_codes FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_streaks ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_streaks FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_streaks;
CREATE POLICY tenant_isolation ON public.campaign_streaks FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaign_wins ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_wins FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_wins;
CREATE POLICY tenant_isolation ON public.campaign_wins FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.campaigns ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaigns FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaigns;
CREATE POLICY tenant_isolation ON public.campaigns FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.categories ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.categories FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.categories;
CREATE POLICY tenant_isolation ON public.categories FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.chat_sessions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.chat_sessions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.chat_sessions;
CREATE POLICY tenant_isolation ON public.chat_sessions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.checkout_sessions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.checkout_sessions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.checkout_sessions;
CREATE POLICY tenant_isolation ON public.checkout_sessions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.consent_check_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.consent_check_log FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.consent_check_log;
CREATE POLICY tenant_isolation ON public.consent_check_log FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.contact_tags ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.contact_tags FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.contact_tags;
CREATE POLICY tenant_isolation ON public.contact_tags FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.contact_tenants ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.contact_tenants FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.contact_tenants;
CREATE POLICY tenant_isolation ON public.contact_tenants FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.coreswift_push_queue ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.coreswift_push_queue FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.coreswift_push_queue;
CREATE POLICY tenant_isolation ON public.coreswift_push_queue FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.credit_transactions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.credit_transactions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.credit_transactions;
CREATE POLICY tenant_isolation ON public.credit_transactions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.custom_domains ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.custom_domains FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.custom_domains;
CREATE POLICY tenant_isolation ON public.custom_domains FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.delivery_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.delivery_log FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.delivery_log;
CREATE POLICY tenant_isolation ON public.delivery_log FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.earn_channels ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.earn_channels FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.earn_channels;
CREATE POLICY tenant_isolation ON public.earn_channels FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.earn_click_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.earn_click_log FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.earn_click_log;
CREATE POLICY tenant_isolation ON public.earn_click_log FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.email_changes ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.email_changes FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.email_changes;
CREATE POLICY tenant_isolation ON public.email_changes FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.email_consent ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.email_consent FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.email_consent;
CREATE POLICY tenant_isolation ON public.email_consent FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.email_message_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.email_message_log FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.email_message_log;
CREATE POLICY tenant_isolation ON public.email_message_log FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.email_suppressions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.email_suppressions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.email_suppressions;
CREATE POLICY tenant_isolation ON public.email_suppressions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.email_throttle_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.email_throttle_events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.email_throttle_events;
CREATE POLICY tenant_isolation ON public.email_throttle_events FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.entries ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.entries FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.entries;
CREATE POLICY tenant_isolation ON public.entries FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.feedback ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.feedback FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.feedback;
CREATE POLICY tenant_isolation ON public.feedback FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.inbound_messages ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.inbound_messages FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.inbound_messages;
CREATE POLICY tenant_isolation ON public.inbound_messages FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.integration_targets ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.integration_targets FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.integration_targets;
CREATE POLICY tenant_isolation ON public.integration_targets FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.iqs_assets ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.iqs_assets FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.iqs_assets;
CREATE POLICY tenant_isolation ON public.iqs_assets FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.iqs_funnels ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.iqs_funnels FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.iqs_funnels;
CREATE POLICY tenant_isolation ON public.iqs_funnels FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.iqs_questions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.iqs_questions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.iqs_questions;
CREATE POLICY tenant_isolation ON public.iqs_questions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.iqs_submissions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.iqs_submissions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.iqs_submissions;
CREATE POLICY tenant_isolation ON public.iqs_submissions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.journal_entries ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.journal_entries FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.journal_entries;
CREATE POLICY tenant_isolation ON public.journal_entries FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.kiosk_devices ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.kiosk_devices FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.kiosk_devices;
CREATE POLICY tenant_isolation ON public.kiosk_devices FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.kiosk_submissions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.kiosk_submissions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.kiosk_submissions;
CREATE POLICY tenant_isolation ON public.kiosk_submissions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.leads ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.leads FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.leads;
CREATE POLICY tenant_isolation ON public.leads FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.legal_defaults ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.legal_defaults FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.legal_defaults;
CREATE POLICY tenant_isolation ON public.legal_defaults FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.library_destinations ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.library_destinations FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.library_destinations;
CREATE POLICY tenant_isolation ON public.library_destinations FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.library_media ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.library_media FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.library_media;
CREATE POLICY tenant_isolation ON public.library_media FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.library_messages ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.library_messages FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.library_messages;
CREATE POLICY tenant_isolation ON public.library_messages FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.library_questions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.library_questions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.library_questions;
CREATE POLICY tenant_isolation ON public.library_questions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_activity ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_activity FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_activity;
CREATE POLICY tenant_isolation ON public.loyalty_activity FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_badges ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_badges FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_badges;
CREATE POLICY tenant_isolation ON public.loyalty_badges FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_checkins ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_checkins FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_checkins;
CREATE POLICY tenant_isolation ON public.loyalty_checkins FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_enrollments ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_enrollments FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_enrollments;
CREATE POLICY tenant_isolation ON public.loyalty_enrollments FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_events;
CREATE POLICY tenant_isolation ON public.loyalty_events FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_members FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_members;
CREATE POLICY tenant_isolation ON public.loyalty_members FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_milestones ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_milestones FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_milestones;
CREATE POLICY tenant_isolation ON public.loyalty_milestones FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_milestones_completed ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_milestones_completed FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_milestones_completed;
CREATE POLICY tenant_isolation ON public.loyalty_milestones_completed FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_online_actions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_online_actions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_online_actions;
CREATE POLICY tenant_isolation ON public.loyalty_online_actions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_programs ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_programs FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_programs;
CREATE POLICY tenant_isolation ON public.loyalty_programs FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_reward_tiers ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_reward_tiers FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_reward_tiers;
CREATE POLICY tenant_isolation ON public.loyalty_reward_tiers FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_rewards_earned ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_rewards_earned FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_rewards_earned;
CREATE POLICY tenant_isolation ON public.loyalty_rewards_earned FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_scans ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_scans FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_scans;
CREATE POLICY tenant_isolation ON public.loyalty_scans FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_secret_code_redemptions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_secret_code_redemptions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_secret_code_redemptions;
CREATE POLICY tenant_isolation ON public.loyalty_secret_code_redemptions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_secret_codes ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_secret_codes FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_secret_codes;
CREATE POLICY tenant_isolation ON public.loyalty_secret_codes FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.loyalty_tiers ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.loyalty_tiers FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.loyalty_tiers;
CREATE POLICY tenant_isolation ON public.loyalty_tiers FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.marketing_boost_config ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.marketing_boost_config FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.marketing_boost_config;
CREATE POLICY tenant_isolation ON public.marketing_boost_config FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.member_badges ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.member_badges FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.member_badges;
CREATE POLICY tenant_isolation ON public.member_badges FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.offers ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.offers FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.offers;
CREATE POLICY tenant_isolation ON public.offers FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.password_resets ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.password_resets FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.password_resets;
CREATE POLICY tenant_isolation ON public.password_resets FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.payment_processor_settings ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.payment_processor_settings FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.payment_processor_settings;
CREATE POLICY tenant_isolation ON public.payment_processor_settings FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.payment_providers ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.payment_providers FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.payment_providers;
CREATE POLICY tenant_isolation ON public.payment_providers FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.payment_webhook_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.payment_webhook_events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.payment_webhook_events;
CREATE POLICY tenant_isolation ON public.payment_webhook_events FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.pending_emails ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.pending_emails FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.pending_emails;
CREATE POLICY tenant_isolation ON public.pending_emails FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.point_issuance_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.point_issuance_log FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.point_issuance_log;
CREATE POLICY tenant_isolation ON public.point_issuance_log FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.point_redemption_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.point_redemption_log FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.point_redemption_log;
CREATE POLICY tenant_isolation ON public.point_redemption_log FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.point_redemptions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.point_redemptions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.point_redemptions;
CREATE POLICY tenant_isolation ON public.point_redemptions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.portfolio_companies ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.portfolio_companies FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.portfolio_companies;
CREATE POLICY tenant_isolation ON public.portfolio_companies FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.private_email_api_keys ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.private_email_api_keys FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.private_email_api_keys;
CREATE POLICY tenant_isolation ON public.private_email_api_keys FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.private_email_attachments ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.private_email_attachments FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.private_email_attachments;
CREATE POLICY tenant_isolation ON public.private_email_attachments FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.private_email_boxes ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.private_email_boxes FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.private_email_boxes;
CREATE POLICY tenant_isolation ON public.private_email_boxes FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.private_email_domains ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.private_email_domains FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.private_email_domains;
CREATE POLICY tenant_isolation ON public.private_email_domains FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.private_email_folders ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.private_email_folders FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.private_email_folders;
CREATE POLICY tenant_isolation ON public.private_email_folders FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.private_email_labels ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.private_email_labels FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.private_email_labels;
CREATE POLICY tenant_isolation ON public.private_email_labels FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.private_email_message_labels ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.private_email_message_labels FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.private_email_message_labels;
CREATE POLICY tenant_isolation ON public.private_email_message_labels FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.private_email_messages ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.private_email_messages FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.private_email_messages;
CREATE POLICY tenant_isolation ON public.private_email_messages FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.private_email_storage_notices ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.private_email_storage_notices FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.private_email_storage_notices;
CREATE POLICY tenant_isolation ON public.private_email_storage_notices FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.provider_keys ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.provider_keys FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.provider_keys;
CREATE POLICY tenant_isolation ON public.provider_keys FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.provision_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.provision_events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.provision_events;
CREATE POLICY tenant_isolation ON public.provision_events FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.questions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.questions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.questions;
CREATE POLICY tenant_isolation ON public.questions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.quiz_delivery_jobs ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.quiz_delivery_jobs FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.quiz_delivery_jobs;
CREATE POLICY tenant_isolation ON public.quiz_delivery_jobs FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.quiz_integrations ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.quiz_integrations FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.quiz_integrations;
CREATE POLICY tenant_isolation ON public.quiz_integrations FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.quiz_sessions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.quiz_sessions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.quiz_sessions;
CREATE POLICY tenant_isolation ON public.quiz_sessions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.quiz_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.quiz_versions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.quiz_versions;
CREATE POLICY tenant_isolation ON public.quiz_versions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.quizzes ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.quizzes FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.quizzes;
CREATE POLICY tenant_isolation ON public.quizzes FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.referral_credit_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.referral_credit_log FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.referral_credit_log;
CREATE POLICY tenant_isolation ON public.referral_credit_log FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.referral_credits ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.referral_credits FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.referral_credits;
CREATE POLICY tenant_isolation ON public.referral_credits FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.referral_fraud_flags ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.referral_fraud_flags FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.referral_fraud_flags;
CREATE POLICY tenant_isolation ON public.referral_fraud_flags FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.referral_reward_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.referral_reward_log FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.referral_reward_log;
CREATE POLICY tenant_isolation ON public.referral_reward_log FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.reserved_label_grants ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.reserved_label_grants FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.reserved_label_grants;
CREATE POLICY tenant_isolation ON public.reserved_label_grants FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.reviews ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.reviews FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.reviews;
CREATE POLICY tenant_isolation ON public.reviews FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.reward_claims ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.reward_claims FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.reward_claims;
CREATE POLICY tenant_isolation ON public.reward_claims FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.reward_coupon_pool ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.reward_coupon_pool FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.reward_coupon_pool;
CREATE POLICY tenant_isolation ON public.reward_coupon_pool FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.reward_deliveries ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.reward_deliveries FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.reward_deliveries;
CREATE POLICY tenant_isolation ON public.reward_deliveries FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.reward_images ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.reward_images FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.reward_images;
CREATE POLICY tenant_isolation ON public.reward_images FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.reward_travel_destinations ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.reward_travel_destinations FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.reward_travel_destinations;
CREATE POLICY tenant_isolation ON public.reward_travel_destinations FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.rewards ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.rewards FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.rewards;
CREATE POLICY tenant_isolation ON public.rewards FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.sms_numbers ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.sms_numbers FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.sms_numbers;
CREATE POLICY tenant_isolation ON public.sms_numbers FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.sms_suppressions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.sms_suppressions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.sms_suppressions;
CREATE POLICY tenant_isolation ON public.sms_suppressions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.stripe_checkout_sessions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.stripe_checkout_sessions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.stripe_checkout_sessions;
CREATE POLICY tenant_isolation ON public.stripe_checkout_sessions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.supplier_tier_config ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.supplier_tier_config FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.supplier_tier_config;
CREATE POLICY tenant_isolation ON public.supplier_tier_config FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.support_ticket_messages ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.support_ticket_messages FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.support_ticket_messages;
CREATE POLICY tenant_isolation ON public.support_ticket_messages FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.support_tickets ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.support_tickets FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.support_tickets;
CREATE POLICY tenant_isolation ON public.support_tickets FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.surfaces ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.surfaces FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.surfaces;
CREATE POLICY tenant_isolation ON public.surfaces FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.tag_groups ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.tag_groups FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.tag_groups;
CREATE POLICY tenant_isolation ON public.tag_groups FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.tags ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.tags FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.tags;
CREATE POLICY tenant_isolation ON public.tags FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.team_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.team_members FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.team_members;
CREATE POLICY tenant_isolation ON public.team_members FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.tenant_email_limits ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.tenant_email_limits FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.tenant_email_limits;
CREATE POLICY tenant_isolation ON public.tenant_email_limits FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.tenant_email_signatures ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.tenant_email_signatures FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.tenant_email_signatures;
CREATE POLICY tenant_isolation ON public.tenant_email_signatures FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.tenant_logos ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.tenant_logos FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.tenant_logos;
CREATE POLICY tenant_isolation ON public.tenant_logos FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.tenant_settings ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.tenant_settings FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.tenant_settings;
CREATE POLICY tenant_isolation ON public.tenant_settings FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.treasury_holds ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.treasury_holds FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.treasury_holds;
CREATE POLICY tenant_isolation ON public.treasury_holds FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.user_avatars ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.user_avatars FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.user_avatars;
CREATE POLICY tenant_isolation ON public.user_avatars FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.verified_purchases ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.verified_purchases FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.verified_purchases;
CREATE POLICY tenant_isolation ON public.verified_purchases FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.widget_snippets ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.widget_snippets FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.widget_snippets;
CREATE POLICY tenant_isolation ON public.widget_snippets FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.workspace_username_history ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.workspace_username_history FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.workspace_username_history;
CREATE POLICY tenant_isolation ON public.workspace_username_history FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');
ALTER TABLE public.workspaces ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.workspaces FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.workspaces;
CREATE POLICY tenant_isolation ON public.workspaces FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');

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

-- ── hot-path indexes: every tenant read starts with tenant_id ───────────────────────────
CREATE INDEX IF NOT EXISTS idx_account_erasure_billing_docs_tenant ON public.account_erasure_billing_docs (tenant_id);
CREATE INDEX IF NOT EXISTS idx_account_erasures_tenant ON public.account_erasures (tenant_id);
CREATE INDEX IF NOT EXISTS idx_account_industries_tenant ON public.account_industries (tenant_id);
CREATE INDEX IF NOT EXISTS idx_affiliate_attributions_tenant ON public.affiliate_attributions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_answers_tenant ON public.answers (tenant_id);
CREATE INDEX IF NOT EXISTS idx_api_credentials_tenant ON public.api_credentials (tenant_id);
CREATE INDEX IF NOT EXISTS idx_api_key_events_tenant ON public.api_key_events (tenant_id);
CREATE INDEX IF NOT EXISTS idx_api_key_reveals_tenant ON public.api_key_reveals (tenant_id);
CREATE INDEX IF NOT EXISTS idx_api_keys_tenant ON public.api_keys (tenant_id);
CREATE INDEX IF NOT EXISTS idx_business_loyalty_deals_tenant ON public.business_loyalty_deals (tenant_id);
CREATE INDEX IF NOT EXISTS idx_business_pledges_tenant ON public.business_pledges (tenant_id);
CREATE INDEX IF NOT EXISTS idx_calendar_events_tenant ON public.calendar_events (tenant_id);
CREATE INDEX IF NOT EXISTS idx_call_logs_tenant ON public.call_logs (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_abuse_events_tenant ON public.campaign_abuse_events (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_action_completions_tenant ON public.campaign_action_completions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_actions_tenant ON public.campaign_actions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_crm_mapping_tenant ON public.campaign_crm_mapping (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_custom_fields_tenant ON public.campaign_custom_fields (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_daily_limits_tenant ON public.campaign_daily_limits (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_daily_stats_tenant ON public.campaign_daily_stats (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_email_fires_tenant ON public.campaign_email_fires (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_email_templates_tenant ON public.campaign_email_templates (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_gallery_settings_tenant ON public.campaign_gallery_settings (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_gallery_votes_tenant ON public.campaign_gallery_votes (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_integrations_tenant ON public.campaign_integrations (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_milestones_tenant ON public.campaign_milestones (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_milestones_achieved_tenant ON public.campaign_milestones_achieved (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_points_balance_tenant ON public.campaign_points_balance (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_points_ledger_tenant ON public.campaign_points_ledger (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_prize_inventory_tenant ON public.campaign_prize_inventory (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_redirect_pages_tenant ON public.campaign_redirect_pages (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_redirects_tenant ON public.campaign_redirects (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_referral_friends_tenant ON public.campaign_referral_friends (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_referrals_tenant ON public.campaign_referrals (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_reward_tiers_tenant ON public.campaign_reward_tiers (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_rules_tenant ON public.campaign_rules (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_secret_code_redemptions_tenant ON public.campaign_secret_code_redemptions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_secret_codes_tenant ON public.campaign_secret_codes (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_streaks_tenant ON public.campaign_streaks (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaign_wins_tenant ON public.campaign_wins (tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaigns_tenant ON public.campaigns (tenant_id);
CREATE INDEX IF NOT EXISTS idx_categories_tenant ON public.categories (tenant_id);
CREATE INDEX IF NOT EXISTS idx_chat_sessions_tenant ON public.chat_sessions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_checkout_sessions_tenant ON public.checkout_sessions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_consent_check_log_tenant ON public.consent_check_log (tenant_id);
CREATE INDEX IF NOT EXISTS idx_contact_tags_tenant ON public.contact_tags (tenant_id);
CREATE INDEX IF NOT EXISTS idx_contact_tenants_tenant ON public.contact_tenants (tenant_id);
CREATE INDEX IF NOT EXISTS idx_coreswift_push_queue_tenant ON public.coreswift_push_queue (tenant_id);
CREATE INDEX IF NOT EXISTS idx_credit_transactions_tenant ON public.credit_transactions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_custom_domains_tenant ON public.custom_domains (tenant_id);
CREATE INDEX IF NOT EXISTS idx_delivery_log_tenant ON public.delivery_log (tenant_id);
CREATE INDEX IF NOT EXISTS idx_earn_channels_tenant ON public.earn_channels (tenant_id);
CREATE INDEX IF NOT EXISTS idx_earn_click_log_tenant ON public.earn_click_log (tenant_id);
CREATE INDEX IF NOT EXISTS idx_email_changes_tenant ON public.email_changes (tenant_id);
CREATE INDEX IF NOT EXISTS idx_email_consent_tenant ON public.email_consent (tenant_id);
CREATE INDEX IF NOT EXISTS idx_email_message_log_tenant ON public.email_message_log (tenant_id);
CREATE INDEX IF NOT EXISTS idx_email_suppressions_tenant ON public.email_suppressions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_email_throttle_events_tenant ON public.email_throttle_events (tenant_id);
CREATE INDEX IF NOT EXISTS idx_entries_tenant ON public.entries (tenant_id);
CREATE INDEX IF NOT EXISTS idx_feedback_tenant ON public.feedback (tenant_id);
CREATE INDEX IF NOT EXISTS idx_inbound_messages_tenant ON public.inbound_messages (tenant_id);
CREATE INDEX IF NOT EXISTS idx_integration_targets_tenant ON public.integration_targets (tenant_id);
CREATE INDEX IF NOT EXISTS idx_iqs_assets_tenant ON public.iqs_assets (tenant_id);
CREATE INDEX IF NOT EXISTS idx_iqs_funnels_tenant ON public.iqs_funnels (tenant_id);
CREATE INDEX IF NOT EXISTS idx_iqs_questions_tenant ON public.iqs_questions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_iqs_submissions_tenant ON public.iqs_submissions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_journal_entries_tenant ON public.journal_entries (tenant_id);
CREATE INDEX IF NOT EXISTS idx_kiosk_devices_tenant ON public.kiosk_devices (tenant_id);
CREATE INDEX IF NOT EXISTS idx_kiosk_submissions_tenant ON public.kiosk_submissions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_leads_tenant ON public.leads (tenant_id);
CREATE INDEX IF NOT EXISTS idx_legal_defaults_tenant ON public.legal_defaults (tenant_id);
CREATE INDEX IF NOT EXISTS idx_library_destinations_tenant ON public.library_destinations (tenant_id);
CREATE INDEX IF NOT EXISTS idx_library_media_tenant ON public.library_media (tenant_id);
CREATE INDEX IF NOT EXISTS idx_library_messages_tenant ON public.library_messages (tenant_id);
CREATE INDEX IF NOT EXISTS idx_library_questions_tenant ON public.library_questions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_activity_tenant ON public.loyalty_activity (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_badges_tenant ON public.loyalty_badges (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_checkins_tenant ON public.loyalty_checkins (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_enrollments_tenant ON public.loyalty_enrollments (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_events_tenant ON public.loyalty_events (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_members_tenant ON public.loyalty_members (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_milestones_tenant ON public.loyalty_milestones (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_milestones_completed_tenant ON public.loyalty_milestones_completed (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_online_actions_tenant ON public.loyalty_online_actions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_programs_tenant ON public.loyalty_programs (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_reward_tiers_tenant ON public.loyalty_reward_tiers (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_rewards_earned_tenant ON public.loyalty_rewards_earned (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_scans_tenant ON public.loyalty_scans (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_secret_code_redemptions_tenant ON public.loyalty_secret_code_redemptions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_secret_codes_tenant ON public.loyalty_secret_codes (tenant_id);
CREATE INDEX IF NOT EXISTS idx_loyalty_tiers_tenant ON public.loyalty_tiers (tenant_id);
CREATE INDEX IF NOT EXISTS idx_marketing_boost_config_tenant ON public.marketing_boost_config (tenant_id);
CREATE INDEX IF NOT EXISTS idx_member_badges_tenant ON public.member_badges (tenant_id);
CREATE INDEX IF NOT EXISTS idx_offers_tenant ON public.offers (tenant_id);
CREATE INDEX IF NOT EXISTS idx_password_resets_tenant ON public.password_resets (tenant_id);
CREATE INDEX IF NOT EXISTS idx_payment_processor_settings_tenant ON public.payment_processor_settings (tenant_id);
CREATE INDEX IF NOT EXISTS idx_payment_providers_tenant ON public.payment_providers (tenant_id);
CREATE INDEX IF NOT EXISTS idx_payment_webhook_events_tenant ON public.payment_webhook_events (tenant_id);
CREATE INDEX IF NOT EXISTS idx_pending_emails_tenant ON public.pending_emails (tenant_id);
CREATE INDEX IF NOT EXISTS idx_point_issuance_log_tenant ON public.point_issuance_log (tenant_id);
CREATE INDEX IF NOT EXISTS idx_point_redemption_log_tenant ON public.point_redemption_log (tenant_id);
CREATE INDEX IF NOT EXISTS idx_point_redemptions_tenant ON public.point_redemptions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_portfolio_companies_tenant ON public.portfolio_companies (tenant_id);
CREATE INDEX IF NOT EXISTS idx_private_email_api_keys_tenant ON public.private_email_api_keys (tenant_id);
CREATE INDEX IF NOT EXISTS idx_private_email_attachments_tenant ON public.private_email_attachments (tenant_id);
CREATE INDEX IF NOT EXISTS idx_private_email_boxes_tenant ON public.private_email_boxes (tenant_id);
CREATE INDEX IF NOT EXISTS idx_private_email_domains_tenant ON public.private_email_domains (tenant_id);
CREATE INDEX IF NOT EXISTS idx_private_email_folders_tenant ON public.private_email_folders (tenant_id);
CREATE INDEX IF NOT EXISTS idx_private_email_labels_tenant ON public.private_email_labels (tenant_id);
CREATE INDEX IF NOT EXISTS idx_private_email_message_labels_tenant ON public.private_email_message_labels (tenant_id);
CREATE INDEX IF NOT EXISTS idx_private_email_messages_tenant ON public.private_email_messages (tenant_id);
CREATE INDEX IF NOT EXISTS idx_private_email_storage_notices_tenant ON public.private_email_storage_notices (tenant_id);
CREATE INDEX IF NOT EXISTS idx_provider_keys_tenant ON public.provider_keys (tenant_id);
CREATE INDEX IF NOT EXISTS idx_provision_events_tenant ON public.provision_events (tenant_id);
CREATE INDEX IF NOT EXISTS idx_questions_tenant ON public.questions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_quiz_delivery_jobs_tenant ON public.quiz_delivery_jobs (tenant_id);
CREATE INDEX IF NOT EXISTS idx_quiz_integrations_tenant ON public.quiz_integrations (tenant_id);
CREATE INDEX IF NOT EXISTS idx_quiz_sessions_tenant ON public.quiz_sessions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_quiz_versions_tenant ON public.quiz_versions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_quizzes_tenant ON public.quizzes (tenant_id);
CREATE INDEX IF NOT EXISTS idx_referral_credit_log_tenant ON public.referral_credit_log (tenant_id);
CREATE INDEX IF NOT EXISTS idx_referral_credits_tenant ON public.referral_credits (tenant_id);
CREATE INDEX IF NOT EXISTS idx_referral_fraud_flags_tenant ON public.referral_fraud_flags (tenant_id);
CREATE INDEX IF NOT EXISTS idx_referral_reward_log_tenant ON public.referral_reward_log (tenant_id);
CREATE INDEX IF NOT EXISTS idx_reserved_label_grants_tenant ON public.reserved_label_grants (tenant_id);
CREATE INDEX IF NOT EXISTS idx_reviews_tenant ON public.reviews (tenant_id);
CREATE INDEX IF NOT EXISTS idx_reward_claims_tenant ON public.reward_claims (tenant_id);
CREATE INDEX IF NOT EXISTS idx_reward_coupon_pool_tenant ON public.reward_coupon_pool (tenant_id);
CREATE INDEX IF NOT EXISTS idx_reward_deliveries_tenant ON public.reward_deliveries (tenant_id);
CREATE INDEX IF NOT EXISTS idx_reward_images_tenant ON public.reward_images (tenant_id);
CREATE INDEX IF NOT EXISTS idx_reward_travel_destinations_tenant ON public.reward_travel_destinations (tenant_id);
CREATE INDEX IF NOT EXISTS idx_rewards_tenant ON public.rewards (tenant_id);
CREATE INDEX IF NOT EXISTS idx_sms_numbers_tenant ON public.sms_numbers (tenant_id);
CREATE INDEX IF NOT EXISTS idx_sms_suppressions_tenant ON public.sms_suppressions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_stripe_checkout_sessions_tenant ON public.stripe_checkout_sessions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_supplier_tier_config_tenant ON public.supplier_tier_config (tenant_id);
CREATE INDEX IF NOT EXISTS idx_support_ticket_messages_tenant ON public.support_ticket_messages (tenant_id);
CREATE INDEX IF NOT EXISTS idx_support_tickets_tenant ON public.support_tickets (tenant_id);
CREATE INDEX IF NOT EXISTS idx_surfaces_tenant ON public.surfaces (tenant_id);
CREATE INDEX IF NOT EXISTS idx_tag_groups_tenant ON public.tag_groups (tenant_id);
CREATE INDEX IF NOT EXISTS idx_tags_tenant ON public.tags (tenant_id);
CREATE INDEX IF NOT EXISTS idx_team_members_tenant ON public.team_members (tenant_id);
CREATE INDEX IF NOT EXISTS idx_tenant_email_limits_tenant ON public.tenant_email_limits (tenant_id);
CREATE INDEX IF NOT EXISTS idx_tenant_email_signatures_tenant ON public.tenant_email_signatures (tenant_id);
CREATE INDEX IF NOT EXISTS idx_tenant_logos_tenant ON public.tenant_logos (tenant_id);
CREATE INDEX IF NOT EXISTS idx_tenant_settings_tenant ON public.tenant_settings (tenant_id);
CREATE INDEX IF NOT EXISTS idx_treasury_holds_tenant ON public.treasury_holds (tenant_id);
CREATE INDEX IF NOT EXISTS idx_user_avatars_tenant ON public.user_avatars (tenant_id);
CREATE INDEX IF NOT EXISTS idx_verified_purchases_tenant ON public.verified_purchases (tenant_id);
CREATE INDEX IF NOT EXISTS idx_widget_snippets_tenant ON public.widget_snippets (tenant_id);
CREATE INDEX IF NOT EXISTS idx_workspace_username_history_tenant ON public.workspace_username_history (tenant_id);
CREATE INDEX IF NOT EXISTS idx_workspaces_tenant ON public.workspaces (tenant_id);
CREATE INDEX IF NOT EXISTS idx_accounts_tenant ON public.accounts (tenant_id);
CREATE INDEX IF NOT EXISTS idx_accounts_id_tenant ON public.accounts (id);
CREATE INDEX IF NOT EXISTS idx_entries_campaign_tenant ON public.entries (campaign_id, tenant_id);
CREATE INDEX IF NOT EXISTS idx_campaigns_account_tenant ON public.campaigns (account_id, tenant_id);
CREATE INDEX IF NOT EXISTS idx_contacts_tenant_link ON public.contact_tenants (account_id, contact_id);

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

