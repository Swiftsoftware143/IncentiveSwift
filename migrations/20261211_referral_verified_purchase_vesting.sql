-- 20261211_referral_verified_purchase_vesting.sql
--
-- David, 2026-12-07: a referral signup alone earns ZERO. Credit vests only when the PAYMENT PATH
-- recorded a verified purchase for the referred person. ADDITIVE ONLY, re-run safe (every statement
-- is CREATE ... IF NOT EXISTS); no existing table or column is dropped or rewritten.
--
-- TWO LEDGERS, two questions:
--   * verified_purchases - "did money actually arrive, and from whom?" One row per signed provider
--     event or per operator-recorded manual sale. A refund is its own row (kind='refund'), never an
--     edit of the purchase.
--   * referral_credits - "who was paid, for which referral, on what trigger, was it reversed?" A
--     VESTED row is money paid; a PENDING row is a referral waiting for a purchase and is worth 0;
--     a DEBIT row is the reversal (negative points), so a balance is the SUM and history is never
--     rewritten.
--
-- The unique indexes ARE the idempotency guarantee: a replayed webhook, a second payment for the
-- same friend and a second refund of the same purchase are refused by the database itself.

CREATE TABLE IF NOT EXISTS verified_purchases (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id      uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    source          text NOT NULL,
    kind            text NOT NULL DEFAULT 'purchase',
    purchase_id     text NOT NULL,
    buyer_email     text NOT NULL DEFAULT '',
    amount_cents    bigint,
    currency        text NOT NULL DEFAULT '',
    detail          text NOT NULL DEFAULT '',
    recorded_at     timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS verified_purchases_event_key
    ON verified_purchases (account_id, source, kind, purchase_id);
CREATE INDEX IF NOT EXISTS verified_purchases_email_idx
    ON verified_purchases (account_id, lower(buyer_email));

CREATE TABLE IF NOT EXISTS referral_credits (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id          uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    campaign_id         uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    referral_id         uuid NOT NULL,
    referrer_contact_id uuid NOT NULL,
    referred_contact_id uuid,
    referred_email      text NOT NULL DEFAULT '',
    trigger             text NOT NULL,
    kind                text NOT NULL DEFAULT 'credit',
    side                text NOT NULL DEFAULT 'referrer',
    status              text NOT NULL DEFAULT 'pending',
    purchase_id         text,
    purchase_source     text NOT NULL DEFAULT '',
    amount_cents        bigint,
    currency            text NOT NULL DEFAULT '',
    points              integer NOT NULL DEFAULT 0,
    referee_points      integer NOT NULL DEFAULT 0,
    detail              text NOT NULL DEFAULT '',
    reversal_of         uuid REFERENCES referral_credits(id),
    created_at          timestamptz NOT NULL DEFAULT now(),
    vested_at           timestamptz,
    reversed_at         timestamptz
);

-- One PENDING row per (campaign, referral code, friend): a friend who submits twice waits once.
CREATE UNIQUE INDEX IF NOT EXISTS referral_credits_one_pending
    ON referral_credits (campaign_id, referral_id, lower(referred_email))
    WHERE kind = 'credit' AND status = 'pending';

-- ONE vested credit per referred customer: a second payment does not double-pay.
CREATE UNIQUE INDEX IF NOT EXISTS referral_credits_one_vested_per_friend
    ON referral_credits (referrer_contact_id, lower(referred_email))
    WHERE kind = 'credit' AND status = 'vested';

-- The same payment can never mint a second credit, even after the first was reversed.
CREATE UNIQUE INDEX IF NOT EXISTS referral_credits_one_per_purchase
    ON referral_credits (referrer_contact_id, purchase_id)
    WHERE kind = 'credit' AND purchase_id IS NOT NULL;

-- A credit is reversed once per side.
CREATE UNIQUE INDEX IF NOT EXISTS referral_credits_one_reversal
    ON referral_credits (reversal_of, side)
    WHERE kind = 'debit';

CREATE INDEX IF NOT EXISTS referral_credits_campaign_idx
    ON referral_credits (campaign_id, created_at DESC);
CREATE INDEX IF NOT EXISTS referral_credits_purchase_idx
    ON referral_credits (account_id, purchase_id)
    WHERE purchase_id IS NOT NULL;
