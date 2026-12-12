-- Affiliate provisioning receiver (kanban t_6637b55f, 2026-12-11).
--
-- The receiving half of the affiliate blueprint: a signed POST from the flagship creates a free
-- account ATTRIBUTED to the affiliate who sent it. Attribution lives on the ACCOUNT row and is
-- WRITE-ONCE — never on a user row (one email = one account, and an account has several users).
--
-- Separate from referral CREDIT (`referral_credits` / `referral_credit_log`), which vests on a
-- VERIFIED PURCHASE. This migration records only WHO REFERRED THE ACCOUNT; it credits nothing.

-- ── 1. attribution on the account, write-once ────────────────────────────────────────────────
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS referred_by_affiliate_id uuid;
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS referred_at timestamptz;

CREATE INDEX IF NOT EXISTS idx_accounts_referred_by_affiliate
    ON accounts (referred_by_affiliate_id)
    WHERE referred_by_affiliate_id IS NOT NULL;

-- First touch wins, enforced by the DATABASE and not only by the handler: every future writer
-- that sets the column inherits the rule.
CREATE OR REPLACE FUNCTION accounts_affiliation_write_once() RETURNS trigger AS $$
BEGIN
    IF OLD.referred_by_affiliate_id IS NOT NULL
       AND NEW.referred_by_affiliate_id IS DISTINCT FROM OLD.referred_by_affiliate_id THEN
        RAISE EXCEPTION
            'accounts.referred_by_affiliate_id is write-once (account %, already %)',
            OLD.id, OLD.referred_by_affiliate_id
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS accounts_affiliation_write_once ON accounts;
CREATE TRIGGER accounts_affiliation_write_once
    BEFORE UPDATE OF referred_by_affiliate_id ON accounts
    FOR EACH ROW
    EXECUTE FUNCTION accounts_affiliation_write_once();

-- ── 2. idempotency: one row per flagship event id ─────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS processed_provisioning_events (
    event_id     text PRIMARY KEY,
    event        text NOT NULL,
    target_app   text,
    affiliate_id uuid,
    account_id   uuid,
    outcome      text NOT NULL DEFAULT 'received',
    received_at  timestamptz NOT NULL DEFAULT now(),
    finished_at  timestamptz
);

ALTER TABLE processed_provisioning_events ENABLE ROW LEVEL SECURITY;
-- FORCE as well as ENABLE: this app's boot gate refuses to serve a database where an RLS table
-- could be bypassed by its OWNER, and that is the fleet's tenancy standard (see
-- `zzzz_tenant_isolation.sql`). Without FORCE the boot refuses with
-- "tables with RLS but WITHOUT FORCE (the owner bypasses them)".
ALTER TABLE processed_provisioning_events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS provisioning_events_service_only ON processed_provisioning_events;
CREATE POLICY provisioning_events_service_only ON processed_provisioning_events
    USING (current_setting('app.service', true) = 'on')
    WITH CHECK (current_setting('app.service', true) = 'on');

-- ── 3. the claim token reuses `password_resets` (this app's ONE token table) ─────────────────
-- It already had `used boolean`; it lacked a timestamp, so an operator reading the table could
-- not tell WHEN a link was consumed (or that a claim link was never opened). Additive only.
ALTER TABLE password_resets ADD COLUMN IF NOT EXISTS used_at timestamptz;

-- ── 4. the claim mail copy lives in the database, editable from the console ──────────────────
INSERT INTO email_templates (template_type, name, subject, body, html_body, is_default, aid)
SELECT
    'affiliate_account_claim',
    'Affiliate Account Claim (default)',
    'Set your {{app_name}} password',
    E'Hi {{name}},\n\nAn {{app_name}} account has been created for you.\n\nSet your password to finish setting it up:\n\n{{claim_url}}\n\nThis link works once and expires in 7 days. If you were not expecting this email, you can ignore it.\n\n— {{app_name}}',
    '<h2 style="margin:0 0 12px;font-size:18px;">Set your password</h2>'
    '<p style="margin:0 0 12px;">Hi {{name}}, an {{app_name}} account has been created for you.</p>'
    '<p style="margin:0 0 20px;">Set your password to finish setting it up. This link works once and expires in 7 days.</p>'
    '<p style="margin:0 0 20px;"><a href="{{claim_url}}" style="display:inline-block;background:#4f46e5;color:#ffffff;padding:12px 20px;border-radius:8px;text-decoration:none;font-weight:600;">Set my password</a></p>'
    '<p style="margin:0;color:#64748b;font-size:13px;">If you were not expecting this email, you can ignore it.</p>',
    true,
    NULL
WHERE NOT EXISTS (
    SELECT 1 FROM email_templates
     WHERE template_type = 'affiliate_account_claim' AND aid IS NULL
);
