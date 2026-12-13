-- PER-CAMPAIGN REFERRAL TRACKING: the three numbers a referrer cares about.
--
-- `campaign_referrals` is already ONE row per (campaign, referrer_contact_id) — the unique index
-- `campaign_referrals_campaign_referrer_key` guarantees a participant in two campaigns holds two
-- codes — and it already carries the click counter (`click_count`). What it cannot express is the
-- other two numbers: how many DISTINCT friends joined through a code, and how many of them
-- completed the campaign's qualifying action. A referrer brings more than one friend, and a single
-- `referee_contact_id` / `converted` boolean can only remember one.
--
-- This child table is the exactly-once ledger for those two numbers:
--   * one row per (referral, friend) — the unique index is the guard, so a double submit can never
--     record a friend, or a qualification, twice;
--   * `joined_at` is set on INSERT (the friend joined / "signed up");
--   * `qualified_at` is set later, exactly once, only when the friend completes the qualifying
--     action (entry submitted / quiz completed) — a CLICK never sets it and a sign-up alone never
--     sets it, because only a completed qualifying action is a confirmed referral;
--   * self-referral is never recorded: the writer compares the friend to the referral's own
--     referrer before inserting (see viral::record_referral_friend).
--
-- The three numbers are read from `click_count` (clicks), `COUNT(friends)` (joined) and
-- `COUNT(friends) FILTER (WHERE qualified_at IS NOT NULL)` (confirmed) — derived, never a stored
-- aggregate, so they cannot drift from their rows.
--
-- Rows are 0 today, so nothing is backfilled.
CREATE TABLE IF NOT EXISTS campaign_referral_friends (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    referral_id uuid NOT NULL REFERENCES campaign_referrals(id) ON DELETE CASCADE,
    friend_contact_id uuid NOT NULL,
    joined_at timestamptz NOT NULL DEFAULT now(),
    qualified_at timestamptz,
    tenant_id uuid,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS campaign_referral_friends_referral_friend_key
    ON campaign_referral_friends (referral_id, friend_contact_id);
CREATE INDEX IF NOT EXISTS idx_campaign_referral_friends_tenant
    ON campaign_referral_friends (tenant_id);

-- Tenant isolation, the fleet's own shape: the child inherits its parent referral's tenant through
-- the scope map + trigger that the sibling tables already use (isw_set_tenant_id looks the parent
-- up by `parent_column` on INSERT/UPDATE, so the tenant column can never be set by hand to a
-- foreign tenant).
INSERT INTO tenant_scope_map (child_table, parent_column, parent_table)
VALUES ('campaign_referral_friends', 'referral_id', 'campaign_referrals')
ON CONFLICT (child_table) DO NOTHING;

DROP TRIGGER IF EXISTS set_tenant_id ON campaign_referral_friends;
CREATE TRIGGER set_tenant_id
    BEFORE INSERT OR UPDATE OF referral_id ON campaign_referral_friends
    FOR EACH ROW EXECUTE FUNCTION isw_set_tenant_id();

ALTER TABLE campaign_referral_friends ENABLE ROW LEVEL SECURITY;
ALTER TABLE campaign_referral_friends FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON campaign_referral_friends;
CREATE POLICY tenant_isolation ON campaign_referral_friends FOR ALL
    USING ((tenant_id = (NULLIF(current_setting('app.tenant_id'::text, true), ''::text))::uuid)
        OR (current_setting('app.service'::text, true) = 'on'::text))
    WITH CHECK ((tenant_id = (NULLIF(current_setting('app.tenant_id'::text, true), ''::text))::uuid)
        OR (current_setting('app.service'::text, true) = 'on'::text));
