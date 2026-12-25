-- is84 — SMS credit wallet: one credit = one text message; a monthly grant per plan; unused
-- credits roll over but never past two months' grant; and a per-workspace choice to text with the
-- workspace's OWN Telnyx account instead (kanban t_3695b751, David 2026-12-25).
--
-- DATA, NOT CODE. The monthly grant is the plan's existing `credits_monthly` entitlement
-- (features / tier_features — set per plan in the Admin console: Plans -> Plan tiers). The app's
-- existing sentinel applies: -1 = unlimited, 0 = nothing included, N = N credits a month. Nothing
-- in the grant amount is hard-coded.
--
-- WHY NO NEW TABLE. The wallet IS `accounts.credits_balance` and its ledger IS
-- `credit_transactions` — both already tenant-protected (FORCE RLS). The only new state is the
-- workspace's texting mode. Exactly-once monthly grant is a PARTIAL UNIQUE INDEX on the ledger
-- (one grant row per account per month), so a retry, a double press or two readers racing can never
-- grant twice.
--
-- Idempotent: IF NOT EXISTS / guarded DROP-ADD / UPDATEs that change nothing when already true.

ALTER TABLE public.accounts
    ADD COLUMN IF NOT EXISTS sms_mode text NOT NULL DEFAULT 'credits';

COMMENT ON COLUMN public.accounts.sms_mode IS
    'How this workspace pays for text messages: credits = IncentiveSwift credits (1 credit = 1 SMS, charged on the send) | own_key = the workspace''s own Telnyx account (their bill, credits untouched). Chosen on the Texting screen.';

ALTER TABLE public.accounts DROP CONSTRAINT IF EXISTS accounts_sms_mode_check;
ALTER TABLE public.accounts ADD CONSTRAINT accounts_sms_mode_check
    CHECK (sms_mode IN ('credits', 'own_key'));

CREATE UNIQUE INDEX IF NOT EXISTS credit_transactions_sms_grant_uidx
    ON public.credit_transactions (account_id, reference_id)
    WHERE action = 'sms_credit_grant';

COMMENT ON INDEX public.credit_transactions_sms_grant_uidx IS
    'At most one monthly SMS credit grant per account per month (action=sms_credit_grant, reference_id=YYYY-MM). This index IS the idempotency of the grant.';

-- The plan lever is read on the Admin console''s Plan tiers screen, which prints features.label.
-- Name the row for what it now buys, so the operator can set a per-plan SMS grant without guessing.
UPDATE public.features SET label = 'Monthly Credits (1 credit = 1 text message)'
 WHERE key = 'credits_monthly' AND label = 'Monthly Credits';
UPDATE public.features SET description = 'Monthly credits for this plan. 1 credit = 1 text message when texting with IncentiveSwift credits; unused credits roll over, capped at 2 months'' grant. -1 = unlimited.'
 WHERE key = 'credits_monthly';
