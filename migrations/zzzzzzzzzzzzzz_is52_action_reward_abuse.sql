-- ADOPTED FROM THE PERKZILLA-REPLACEMENT SPEC (kanban t_570d3193) — five gaps, nothing else.
--
-- 1. GENERIC ACTION -> REWARD MODEL. `campaign_actions` is one row per action a participant can
--    complete: a type enum (the five adopted kinds), points, cooldown, a completion ceiling and a
--    JSONB config for the type's own evidence. `campaign_action_completions` is the idempotency
--    ledger: UNIQUE(action_id, idempotency_key) is what rejects a retry at the DATABASE, not a
--    check-then-write in a handler (the old earn door counted rows after paying — two concurrent
--    presses could both pass and pay twice).
--
-- 2. REWARD TIERS WITH ATOMIC COUPON POOLS. `campaign_reward_tiers.threshold_points` unlocks a
--    reward; `reward_coupon_pool` holds finite codes; `reward_claims` is UNIQUE(tier_id,
--    contact_id) so one participant claims a tier once. The pop is a single UPDATE over a
--    FOR UPDATE SKIP LOCKED sub-select, so two concurrent winners can never take one code and a
--    pool can never be oversold.
--
-- 3. ABUSE CHECKS BEFORE THE LEDGER. `campaign_abuse_events` records a HASHED ip (never the raw
--    address) and the email domain, so per-IP and per-domain velocity is a count over an index.
--    Retention is short and documented: rows older than 90 days are pruned opportunistically by
--    the abuse check (GDPR: a hashed IP is pseudonymised personal data, in scope).
--
-- 4. CAPTCHA is a per-campaign switch in `campaigns.config.captcha` (no schema) verified by
--    `src/captcha.rs`; the secret lives in the environment, never the database.
--
-- 5. EMBED PATH is a signed, expiring token (HMAC over campaign + expiry) verified by
--    `src/embed_page.rs`; stateless, so no table is needed and a token cannot be forged by a
--    tenant. `campaigns.embed_allow_origins` optionally narrows which sites may frame it.
--
-- LEDGER RULE (non-negotiable): `campaign_points_ledger` is append-only and UNIQUE(campaign_id,
-- idempotency_key). A balance is SET from SUM(delta) in the same transaction that appends the
-- row — `campaign_points_balance` is a cache of that sum, never an independent increment. Existing
-- balances are preserved by one `opening` row each, so switching the balance to derived loses no
-- points.
--
-- Additive only: no column is dropped, no row is rewritten except the opening balance carry.

-- ── 1. the action row ────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS campaign_actions (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    campaign_id      uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    tenant_id        uuid,
    action_type      text NOT NULL,
    label            text NOT NULL,
    description      text NOT NULL DEFAULT '',
    points           integer NOT NULL DEFAULT 0,
    cooldown_seconds integer NOT NULL DEFAULT 0,
    max_completions  integer NOT NULL DEFAULT 1,
    config           jsonb NOT NULL DEFAULT '{}'::jsonb,
    is_active        boolean NOT NULL DEFAULT true,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT campaign_actions_type_check CHECK (action_type IN (
        'verified_purchase', 'quiz_completion', 'page_visit', 'webhook_event', 'daily_streak'
    )),
    CONSTRAINT campaign_actions_points_check CHECK (points >= 0),
    CONSTRAINT campaign_actions_cooldown_check CHECK (cooldown_seconds >= 0),
    CONSTRAINT campaign_actions_max_check CHECK (max_completions >= 1),
    CONSTRAINT campaign_actions_label_check CHECK (btrim(label) <> '')
);

CREATE UNIQUE INDEX IF NOT EXISTS campaign_actions_label_uidx
    ON campaign_actions (campaign_id, lower(btrim(label)));
CREATE INDEX IF NOT EXISTS campaign_actions_campaign_idx
    ON campaign_actions (campaign_id, action_type);

-- The completion ledger. `idempotency_key` is chosen by the caller for a replayable action (a
-- kiosk queue, a webhook retry) and derived as `once:<action>:<contact>` for a once-per-participant
-- action — either way the UNIQUE index is the refusal, not a read-then-write.
CREATE TABLE IF NOT EXISTS campaign_action_completions (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    action_id       uuid NOT NULL REFERENCES campaign_actions(id) ON DELETE CASCADE,
    campaign_id     uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    tenant_id       uuid,
    contact_id      uuid NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
    idempotency_key text NOT NULL,
    status          text NOT NULL DEFAULT 'awarded',
    points          integer NOT NULL DEFAULT 0,
    evidence        jsonb NOT NULL DEFAULT '{}'::jsonb,
    ip_hash         text,
    email_domain    text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT campaign_action_completions_status_check CHECK (status IN (
        'awarded', 'pending_review', 'rejected'
    ))
);

CREATE UNIQUE INDEX IF NOT EXISTS campaign_action_completions_key_uidx
    ON campaign_action_completions (action_id, idempotency_key);
CREATE INDEX IF NOT EXISTS campaign_action_completions_contact_idx
    ON campaign_action_completions (campaign_id, contact_id, created_at DESC);
-- Velocity is a COUNT over these two indexes, run before the ledger row is written.
CREATE INDEX IF NOT EXISTS campaign_action_completions_ip_idx
    ON campaign_action_completions (campaign_id, ip_hash, created_at DESC);
CREATE INDEX IF NOT EXISTS campaign_action_completions_domain_idx
    ON campaign_action_completions (campaign_id, email_domain, created_at DESC);

-- ── the append-only points ledger ───────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS campaign_points_ledger (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    campaign_id     uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    tenant_id       uuid,
    contact_id      uuid NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
    action_id       uuid REFERENCES campaign_actions(id) ON DELETE SET NULL,
    delta           integer NOT NULL,
    source          text NOT NULL,
    idempotency_key text NOT NULL,
    detail          text NOT NULL DEFAULT '',
    created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS campaign_points_ledger_key_uidx
    ON campaign_points_ledger (campaign_id, idempotency_key);
CREATE INDEX IF NOT EXISTS campaign_points_ledger_contact_idx
    ON campaign_points_ledger (campaign_id, contact_id, created_at DESC);

-- Carry every existing balance into the ledger as ONE opening row, so the derived sum equals what
-- the customer already had. Idempotent: the key is deterministic per balance row.
INSERT INTO campaign_points_ledger (campaign_id, tenant_id, contact_id, delta, source, idempotency_key, detail)
SELECT b.campaign_id, b.tenant_id, b.contact_id, b.points_balance, 'opening',
       'opening:' || b.id::text, 'balance carried over when the ledger was introduced'
  FROM campaign_points_balance b
  -- An orphaned balance row (its campaign was deleted before this table had an FK) cannot be
  -- carried: the ledger's own FK would refuse it. It is already invisible on every screen.
  JOIN campaigns c ON c.id = b.campaign_id
 WHERE COALESCE(b.points_balance, 0) <> 0
ON CONFLICT (campaign_id, idempotency_key) DO NOTHING;

-- ── 2. reward tiers + atomic coupon pools ───────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS campaign_reward_tiers (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    campaign_id      uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    tenant_id        uuid,
    name             text NOT NULL,
    reward_label     text NOT NULL DEFAULT '',
    threshold_points integer NOT NULL,
    delivery         text NOT NULL DEFAULT 'coupon_pool',
    fallback_code    text,
    is_active        boolean NOT NULL DEFAULT true,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT campaign_reward_tiers_threshold_check CHECK (threshold_points > 0),
    CONSTRAINT campaign_reward_tiers_delivery_check CHECK (delivery IN (
        'coupon_pool', 'manual', 'static_code'
    )),
    CONSTRAINT campaign_reward_tiers_name_check CHECK (btrim(name) <> '')
);

CREATE UNIQUE INDEX IF NOT EXISTS campaign_reward_tiers_name_uidx
    ON campaign_reward_tiers (campaign_id, lower(btrim(name)));

CREATE TABLE IF NOT EXISTS reward_coupon_pool (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tier_id     uuid NOT NULL REFERENCES campaign_reward_tiers(id) ON DELETE CASCADE,
    campaign_id uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    tenant_id   uuid,
    code        text NOT NULL,
    claimed_by  uuid REFERENCES contacts(id) ON DELETE SET NULL,
    claimed_at  timestamptz,
    claim_id    uuid,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT reward_coupon_pool_code_check CHECK (btrim(code) <> '')
);

-- One code may appear once per tier: pasting the same batch twice cannot double the stock.
CREATE UNIQUE INDEX IF NOT EXISTS reward_coupon_pool_code_uidx
    ON reward_coupon_pool (tier_id, code);
CREATE INDEX IF NOT EXISTS reward_coupon_pool_free_idx
    ON reward_coupon_pool (tier_id) WHERE claimed_by IS NULL;

CREATE TABLE IF NOT EXISTS reward_claims (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tier_id     uuid NOT NULL REFERENCES campaign_reward_tiers(id) ON DELETE CASCADE,
    campaign_id uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    tenant_id   uuid,
    contact_id  uuid NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
    coupon_id   uuid REFERENCES reward_coupon_pool(id) ON DELETE SET NULL,
    status      text NOT NULL DEFAULT 'delivered',
    code        text,
    note        text NOT NULL DEFAULT '',
    created_at  timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT reward_claims_status_check CHECK (status IN (
        'delivered', 'pending_manual', 'failed'
    ))
);

-- One participant claims a given tier ONCE, whatever the concurrency.
CREATE UNIQUE INDEX IF NOT EXISTS reward_claims_once_uidx
    ON reward_claims (tier_id, contact_id);

-- ── 3. abuse checks before the ledger ───────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS campaign_abuse_events (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    campaign_id   uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    tenant_id     uuid,
    contact_id    uuid REFERENCES contacts(id) ON DELETE SET NULL,
    kind          text NOT NULL,
    ip_hash       text,
    email_domain  text,
    detail        jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at    timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT campaign_abuse_events_kind_check CHECK (kind IN (
        'ip_velocity', 'domain_velocity', 'duplicate_contact', 'self_referral', 'captcha_refused',
        'completion'
    ))
);

CREATE INDEX IF NOT EXISTS campaign_abuse_events_ip_idx
    ON campaign_abuse_events (campaign_id, ip_hash, created_at DESC);
CREATE INDEX IF NOT EXISTS campaign_abuse_events_domain_idx
    ON campaign_abuse_events (campaign_id, email_domain, created_at DESC);
CREATE INDEX IF NOT EXISTS campaign_abuse_events_created_idx
    ON campaign_abuse_events (created_at);

-- ── 5. embed allow-list (NULL/empty = any site may frame, which is what a tenant's own page needs)
ALTER TABLE campaigns ADD COLUMN IF NOT EXISTS embed_allow_origins text;

-- ── tenancy: same FORCE RLS contract as every other tenant table ────────────────────────────
-- (zzzz_tenant_isolation.sql sorts before this file, so the census must be repeated here or the
--  boot gate would refuse to serve a table that carries tenant_id with RLS off.)
INSERT INTO public.tenant_scope_map (child_table, parent_column, parent_table) VALUES
    ('campaign_actions', 'campaign_id', 'campaigns'),
    ('campaign_action_completions', 'campaign_id', 'campaigns'),
    ('campaign_points_ledger', 'campaign_id', 'campaigns'),
    ('campaign_reward_tiers', 'campaign_id', 'campaigns'),
    ('reward_coupon_pool', 'campaign_id', 'campaigns'),
    ('reward_claims', 'campaign_id', 'campaigns'),
    ('campaign_abuse_events', 'campaign_id', 'campaigns')
ON CONFLICT (child_table) DO UPDATE
    SET parent_column = EXCLUDED.parent_column, parent_table = EXCLUDED.parent_table;

DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.campaign_actions;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.campaign_actions
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.campaign_action_completions;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.campaign_action_completions
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.campaign_points_ledger;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.campaign_points_ledger
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.campaign_reward_tiers;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.campaign_reward_tiers
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.reward_coupon_pool;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.reward_coupon_pool
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.reward_claims;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.reward_claims
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.campaign_abuse_events;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.campaign_abuse_events
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();

ALTER TABLE public.campaign_actions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_actions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_actions;
CREATE POLICY tenant_isolation ON public.campaign_actions FOR ALL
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

ALTER TABLE public.campaign_points_ledger ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_points_ledger FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_points_ledger;
CREATE POLICY tenant_isolation ON public.campaign_points_ledger FOR ALL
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

ALTER TABLE public.reward_coupon_pool ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.reward_coupon_pool FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.reward_coupon_pool;
CREATE POLICY tenant_isolation ON public.reward_coupon_pool FOR ALL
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

ALTER TABLE public.campaign_abuse_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_abuse_events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_abuse_events;
CREATE POLICY tenant_isolation ON public.campaign_abuse_events FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');

COMMENT ON TABLE public.campaign_points_ledger IS
    'Append-only points ledger. UNIQUE(campaign_id, idempotency_key) is the idempotency guard; campaign_points_balance is a cache of SUM(delta).';
COMMENT ON TABLE public.campaign_abuse_events IS
    'Abuse evidence for the public doors. ip_hash is a salted SHA-256 (never the raw address); rows are pruned after 90 days by the abuse check (GDPR retention).';
COMMENT ON COLUMN public.campaigns.embed_allow_origins IS
    'Optional comma-separated origin list allowed to frame the signed embed page. NULL/empty = any site.';
