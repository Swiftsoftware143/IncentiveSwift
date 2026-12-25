-- is88 — low-balance / credit alerts for the SMS wallet (kanban t_3695b751 follow-on, David 2026-12-25).
--
-- A workspace on IncentiveSwift credits gets a low-balance alert when its balance falls to (or
-- below) a per-account threshold. The threshold is DATA, editable by the owner on the Texting
-- screen; when it is not set, the default is 20% of the plan's monthly grant, or 10 credits when
-- the plan grants none (a pack-only / Free workspace). The alert is:
--
--   1. a banner on the Texting screen (the exact sentence is built in code from the balance), and
--   2. ONE email per monthly period, sent when the threshold is first crossed. The idempotency is
--      the `sms_alert_sent_period` column below: it records the last YYYY-MM that fired, so a
--      busy sender is emailed at most once a month, never on every text.
--
-- No new table: both columns live on `accounts` (the tenant root, already FORCE RLS and already
-- classified by the tenant-isolation generator). BYO-key mode is never alerted — that workspace
-- pays its own provider bill, so its balance here is untouched.
--
-- Idempotent: IF NOT EXISTS / guarded DROP-ADD.

ALTER TABLE public.accounts
    ADD COLUMN IF NOT EXISTS sms_alert_threshold integer;

COMMENT ON COLUMN public.accounts.sms_alert_threshold IS
    'This workspace''s own low-balance alert threshold in text credits, set on the Texting screen. NULL = the default: 20% of the plan''s monthly grant, or 10 credits when the plan grants none (pack-only / Free).';

ALTER TABLE public.accounts
    ADD COLUMN IF NOT EXISTS sms_alert_sent_period text;

COMMENT ON COLUMN public.accounts.sms_alert_sent_period IS
    'The YYYY-MM (UTC) period in which this workspace''s low-balance email was last sent. The email fires at most once per monthly period (this column IS the idempotency), so a busy sender is never emailed on every text.';

ALTER TABLE public.accounts DROP CONSTRAINT IF EXISTS accounts_sms_alert_threshold_check;
ALTER TABLE public.accounts ADD CONSTRAINT accounts_sms_alert_threshold_check
    CHECK (sms_alert_threshold IS NULL OR sms_alert_threshold >= 0);
