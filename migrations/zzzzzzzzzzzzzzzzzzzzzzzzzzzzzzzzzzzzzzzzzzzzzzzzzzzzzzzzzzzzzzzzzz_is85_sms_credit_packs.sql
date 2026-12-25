-- is85 — SMS credit pack top-ups (kanban t_3695b751 add-on, David 2026-12-25).
--
-- A workspace that runs out of text credits can buy more. The packs are DATA, set by the operator,
-- never hard-coded: a JSON list of {id, label, credits, price_cents} under
-- admin_settings.sms_credit_packs (seed below; edit the row afterwards — the seed never clobbers).
-- A purchase is a one-off Stripe checkout that completes through the app's ONE Stripe address; on
-- success the credits land on accounts.credits_balance and a `sms_credit_purchase` ledger row is
-- written. Purchased credits are NOT subject to the 2-month rollover cap (that cap is for the
-- monthly grant only).
--
-- WHY NO NEW TABLE. The purchase reuses `stripe_checkout_sessions` (already tenant-protected) and
-- the existing ledger. The only new state is the `kind` column, which tells the webhook dispatcher
-- which arm owns a completed checkout (loyalty_plan vs credit_pack).
--
-- Idempotent: IF NOT EXISTS / ON CONFLICT DO NOTHING.

ALTER TABLE public.stripe_checkout_sessions
    ADD COLUMN IF NOT EXISTS kind text NOT NULL DEFAULT 'loyalty_plan';

COMMENT ON COLUMN public.stripe_checkout_sessions.kind IS
    'What this checkout buys: loyalty_plan (a loyalty subscription, completes via complete_loyalty_session) | credit_pack (a one-off SMS credit pack, completes via sms_wallet::complete_credit_pack_session).';

INSERT INTO public.admin_settings (key, value, description)
VALUES ('sms_credit_packs',
        '{"packs":[
          {"id":"pack-100","label":"100 text credits","credits":100,"price_cents":1000},
          {"id":"pack-500","label":"500 text credits","credits":500,"price_cents":4000},
          {"id":"pack-1000","label":"1,000 text credits","credits":1000,"price_cents":7000}
        ]}'::jsonb,
        'One-off SMS credit packs offered on the Texting screen. Edit this JSON to change packs; purchased credits are not subject to the monthly-grant rollover cap.')
ON CONFLICT (key) DO NOTHING;
