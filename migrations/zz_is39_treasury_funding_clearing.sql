-- IncentiveSwift — MONEY IN CLEARS BEFORE IT CAN FUND A PAYOUT (kanban t_8e014de6).
--
-- David, 2026-12-01: *"HOLD payouts until a balance clears (safest). Implement hold-until-cleared as the
-- rule, and say so where a payout is shown."*
--
-- WHAT WAS MISSING (measured 2026-12-02, before this file): `treasury_funding.status` could only say
-- 'received' or 'refunded', and `record_funding` credited `point_treasury.total_revenue_collected` in the
-- same breath as the INSERT. So a payment recorded the minute it was promised — an ACH that had not
-- settled, a provider payment under review — counted toward the float IMMEDIATELY and could fund a payout
-- the same minute. "The balance cleared" had no state to read: every row was, by construction, cleared.
--
-- THE STATE THIS ADDS. A funding row now reads one of four statuses, and the balance counts exactly ONE:
--   pending   — recorded as incoming, NOT yet settled at the bank/provider. Not money yet.
--   on_hold   — the provider is holding the funds (dispute, review, reversal window). Not money yet.
--   received  — cleared. Counts toward the float and may back a payout.
--   refunded  — reversed. Never counts.
-- `cleared_at` records WHEN it cleared, so a payout can be traced to the settled money behind it; a row
-- that is pending or on hold has it NULL by construction.
ALTER TABLE treasury_funding ADD COLUMN IF NOT EXISTS cleared_at timestamptz;
-- Why a provider is holding the funds, in the provider's own words. Never a reason a payment DID clear.
ALTER TABLE treasury_funding ADD COLUMN IF NOT EXISTS held_reason text;

ALTER TABLE treasury_funding DROP CONSTRAINT IF EXISTS treasury_funding_status_check;
ALTER TABLE treasury_funding ADD CONSTRAINT treasury_funding_status_check
    CHECK (status IN ('pending','on_hold','received','refunded'));

-- Every row that already says 'received' was recorded as money in hand under the old vocabulary, so it
-- is cleared from the moment it was received. Stamping it here keeps the new column from making an
-- existing balance look uncleared — the upgrade is additive and changes no verdict on its own.
UPDATE treasury_funding SET cleared_at = received_at WHERE status = 'received' AND cleared_at IS NULL;

-- The payout gate asks "is any of this business's money not cleared yet?" on every refusal, so it is an
-- indexed question rather than a table scan. The partial predicate is the only row class it can return.
CREATE INDEX IF NOT EXISTS treasury_funding_uncleared_idx
    ON treasury_funding (received_at DESC) WHERE status IN ('pending','on_hold');
CREATE INDEX IF NOT EXISTS treasury_funding_business_uncleared_idx
    ON treasury_funding (business_id, received_at DESC) WHERE status IN ('pending','on_hold');
