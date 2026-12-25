-- is89 — rollover-cap alert for the SMS wallet (kanban t_96097172).
--
-- A monthly grant that inserts a ZERO-credit ledger row means the balance was already at the
-- two-month rollover cap: that month's credits were granted on paper and dropped. Until this
-- column existed nothing told the owner — the 0-credit row was only visible to someone who opened
-- the Texting screen and read the ledger.
--
-- `sms_cap_alert_period` is the once-per-period claim (the YYYY-MM the cap email went out for) —
-- the same idiom as `sms_alert_sent_period` (is88). No new table: the column lives on `accounts`,
-- the tenant root (already FORCE RLS, already classified), so no tenant-isolation re-classification.
--
-- Idempotent: IF NOT EXISTS.

ALTER TABLE public.accounts
    ADD COLUMN IF NOT EXISTS sms_cap_alert_period text;

COMMENT ON COLUMN public.accounts.sms_cap_alert_period IS
    'The YYYY-MM (UTC) period in which this workspace was emailed that its monthly text-credit grant hit the 2-month rollover cap and added nothing. NULL = never alerted. The column IS the once-per-period idempotency of the cap alert.';
