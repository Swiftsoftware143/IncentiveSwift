-- is92 — portfolio comp text-message credits (kanban t_90368bb5; David approved 2026-12-26).
--
-- David's decision: the 5 portfolio companies (portfolio_companies.account_id) get an automatic
-- admin-funded comp credit grant each month ON TOP of their plan grant. Nobody is invoiced for it
-- (it is funded from the admin side). The amount and the on/off switch are DATA, not code:
-- admin_settings.sms_portfolio_comp = {"enabled": true|false, "credits_per_month": N}, edited by
-- an operator on the Texting screen. The comp counts toward the rollover cap, so the one rule
-- ("unused credits roll over, up to two months of credits") stays true: cap = 2 x (plan + comp).
--
-- Two things this migration adds:
--   1. the once-per-month guard for the ledger row: ONE `sms_credit_comp` row per account per
--      month — the same partial-unique idiom as credit_transactions_sms_grant_uidx;
--   2. the operator setting, shipped ENABLED at 2,000 credits a month (the amount David picked).
--
-- Idempotent: IF NOT EXISTS / ON CONFLICT DO NOTHING.

CREATE UNIQUE INDEX IF NOT EXISTS credit_transactions_sms_comp_uidx
    ON public.credit_transactions (account_id, reference_id)
    WHERE action = 'sms_credit_comp';

INSERT INTO public.admin_settings (key, value, description, updated_at)
VALUES (
    'sms_portfolio_comp',
    '{"enabled": true, "credits_per_month": 2000}'::jsonb,
    'Automatic monthly comp text-message credits for the portfolio companies (portfolio_companies.account_id), granted on top of each plan''s monthly grant and counted in the rollover cap. {enabled, credits_per_month} — set by an operator on the Texting screen.',
    NOW()
)
ON CONFLICT (key) DO NOTHING;
