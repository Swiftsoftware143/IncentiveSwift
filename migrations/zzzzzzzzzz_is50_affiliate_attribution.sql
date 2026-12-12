-- zzzzzzzzzz_is50_affiliate_attribution.sql — FunnelSwift affiliate attribution, target side
-- (kanban t_0349df76; spec /opt/swift/docs/affiliate-target-app-integration-20261211.md §1-§3).
--
-- WHY THE ACCOUNT ROW, NOT A USER ROW
--   The spec says `users.referred_by_affiliate_id`, but in THIS app the account unit is `accounts`
--   (one row = one login identity + its own tenant, `tenant_id = self`; `mint_account` in
--   `src/account_mint.rs` is the ONE writer, and `/auth/me`, the plan gate and the checkout all read
--   `accounts`). `users` here is the membership table (several users per tenant) — an attribution
--   column there would lose the referrer the moment a teammate is invited, and the upgrade that
--   pays the commission is a property of the ACCOUNT, not of whichever user pressed the button.
--   So the two columns live on `accounts`. Same decision WorkflowSwift recorded for its own tree.
--
-- WRITE ONCE
--   Both columns are nullable and are written in exactly one place — the provisioning receiver
--   (`src/affiliate_provision.rs`), under `WHERE referred_by_affiliate_id IS NULL`. There is no
--   "house affiliate" and no default: an account that arrives without an id stays NULL, and a
--   commission is never computed for it (spec §"No id, no attribution").
--
-- Idempotent by construction (IF NOT EXISTS everywhere), so a fresh install and a re-run both land
-- the same shape and neither touches an existing row.

ALTER TABLE accounts
    ADD COLUMN IF NOT EXISTS referred_by_affiliate_id UUID,
    ADD COLUMN IF NOT EXISTS referred_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS idx_accounts_referred_by_affiliate_id
    ON accounts (referred_by_affiliate_id);

-- The idempotency ledger for the provisioning door. `event_id` is the PRIMARY KEY, so a replayed
-- delivery (`INSERT ... ON CONFLICT (event_id) DO NOTHING`) answers with the account it already
-- created and never mints a second one (spec §2).
--
-- `status` records the outcome of the FIRST delivery so a retry is answerable without re-deriving
-- it: 'processing' (claim taken, writer running), 'provisioned', 'already_exists',
-- 'already_attributed', 'suppressed'.
CREATE TABLE IF NOT EXISTS provision_events (
    event_id     UUID PRIMARY KEY,
    email        TEXT,
    affiliate_id UUID,
    account_id   UUID,
    status       TEXT NOT NULL DEFAULT 'processing',
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_provision_events_created_at
    ON provision_events (created_at DESC);

-- An affiliate id is a UUID from the flagship; this index answers "who did this affiliate bring in"
-- on the operator's own roster without a sequential scan.
CREATE INDEX IF NOT EXISTS idx_provision_events_affiliate
    ON provision_events (affiliate_id);
