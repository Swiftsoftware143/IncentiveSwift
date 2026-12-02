-- zzz_is40_referral_loyalty_engine.sql
--
-- David's 2026-12-02 list, items 1 and 3 (kanban t_9fb638ee). ADDITIVE ONLY, and re-run safe:
-- every statement is CREATE ... IF NOT EXISTS or ADD COLUMN IF NOT EXISTS. This app's runner
-- records applied files in `_migrations` and skips them, but a manual replay must also be safe.
--
-- WHY each piece exists:
--   * `loyalty_programs` already carried `referral_points` / `referral_bonus`, and NOTHING read
--     either one. The referral credit path (handlers::viral_handler::handle_referral_credit) paid a
--     hard-coded campaign config point value to the REFERRER ONLY. The columns below carry the rest
--     of an actual ladder: what the friend gets, the milestone after N joins, and the two abuse
--     rules (velocity ceiling, same-IP refusal).
--   * `campaign_referrals` gets the IP and the friend's address at conversion time — without them
--     same-IP / self-referral cannot be judged after the fact, only guessed.
--   * `referral_fraud_flags` is the record of a REFUSED reward, so a flag is evidence an operator
--     can read and clear, never a silent `tracing::debug`.
--   * `referral_reward_log` is the ladder's own ledger: who was paid, for which side, how many
--     points and why. campaign_referrals.points_earned can only ever hold one running total.
--   * `loyalty_badges` / `member_badges` make a badge a RULE (kind + threshold) awarded by code.
--     There was no badge table at all; the only "badge" in the product was a tier's `perks` string.
--
-- No money moves here and nothing drops a column.

-- ── 1. The referral ladder, per loyalty programme ────────────────────────────────────────────────
ALTER TABLE loyalty_programs
    ADD COLUMN IF NOT EXISTS referral_referee_points integer NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS referral_milestone_count integer NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS referral_milestone_bonus integer NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS referral_velocity_per_hour integer NOT NULL DEFAULT 30,
    ADD COLUMN IF NOT EXISTS referral_block_same_ip boolean NOT NULL DEFAULT true;

-- ── 2. What was true at conversion time ─────────────────────────────────────────────────────────
ALTER TABLE campaign_referrals
    ADD COLUMN IF NOT EXISTS signup_ip text,
    ADD COLUMN IF NOT EXISTS referee_email text,
    ADD COLUMN IF NOT EXISTS fraud_status text NOT NULL DEFAULT 'clear',
    ADD COLUMN IF NOT EXISTS points_to_referee integer NOT NULL DEFAULT 0;

-- `fraud_status` is a free text column on purpose (the app's `campaigns.status` precedent): the
-- vocabulary is 'clear' | 'flagged' and code owns it. A CHECK would make a future 'cleared' state
-- a migration instead of a value.

CREATE TABLE IF NOT EXISTS referral_fraud_flags (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    campaign_id uuid NOT NULL,
    referral_id uuid,
    account_id uuid,
    referee_contact_id uuid,
    referee_email text,
    ip text,
    reason text NOT NULL,
    detail text NOT NULL DEFAULT '',
    status text NOT NULL DEFAULT 'open',
    cleared_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS referral_fraud_flags_campaign_idx
    ON referral_fraud_flags (campaign_id, created_at DESC);
CREATE INDEX IF NOT EXISTS referral_fraud_flags_open_idx
    ON referral_fraud_flags (campaign_id) WHERE status = 'open';

CREATE TABLE IF NOT EXISTS referral_reward_log (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    referral_id uuid NOT NULL,
    campaign_id uuid NOT NULL,
    contact_id uuid,
    side text NOT NULL,
    points integer NOT NULL,
    detail text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS referral_reward_log_campaign_idx
    ON referral_reward_log (campaign_id, created_at DESC);

-- ── 3. Badges: a rule, not a tag ────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS loyalty_badges (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id uuid NOT NULL,
    campaign_id uuid,
    key text NOT NULL,
    name text NOT NULL,
    description text NOT NULL DEFAULT '',
    rule_kind text NOT NULL,
    threshold integer NOT NULL DEFAULT 0,
    color text NOT NULL DEFAULT '#4f46e5',
    is_active boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
-- One definition per (account, campaign, key). `campaign_id` NULL means "every campaign in this
-- workspace", so the COALESCE keeps that row unique too (a plain UNIQUE treats NULLs as distinct).
CREATE UNIQUE INDEX IF NOT EXISTS loyalty_badges_scope_key
    ON loyalty_badges (account_id, COALESCE(campaign_id, '00000000-0000-0000-0000-000000000000'::uuid), key);
CREATE INDEX IF NOT EXISTS loyalty_badges_account_idx ON loyalty_badges (account_id, created_at DESC);

CREATE TABLE IF NOT EXISTS member_badges (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id uuid NOT NULL,
    campaign_id uuid,
    contact_id uuid NOT NULL,
    badge_id uuid NOT NULL,
    rule_snapshot jsonb NOT NULL DEFAULT '{}'::jsonb,
    reason text NOT NULL DEFAULT '',
    awarded_at timestamptz NOT NULL DEFAULT now()
);
-- A badge is awarded ONCE per member per definition: re-evaluating a rule is a no-op, never a
-- duplicate row.
CREATE UNIQUE INDEX IF NOT EXISTS member_badges_once
    ON member_badges (contact_id, badge_id);
CREATE INDEX IF NOT EXISTS member_badges_campaign_idx
    ON member_badges (campaign_id, awarded_at DESC);
