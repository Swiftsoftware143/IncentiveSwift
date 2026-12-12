-- 20261212b — TWO RAILS AT THE TILL: card at list − 5%, PayPal at list (David, 2026-12-11 · ARCHITECTURE 4.17)
--
-- Measured on this install before the change: `checkout_sessions` recorded ONE number
-- (`price_amount`) and the gateway (`payment_provider`). A sale could not say what the list price
-- had been, what discount was given, or which rail took the money, so a PayPal purchase at list and
-- a card purchase at list − 5% would have been indistinguishable rows — and a refund had no rail to
-- match. This is the same record CoreSwift CRM carries (its migration 295); the vocabulary here uses
-- this app's own processor names (`epi`), because `rail` is the route that actually took the money.
--
-- What this migration does, and why each part is load-bearing:
--   1. `checkout_sessions` gains the sale record the invoice/history needs: `rail`
--      (stripe|nmi|epi|edi|paypal), `list_amount_cents`, `discount_cents`, and
--      `refund_amount_cents` + `refunded_at`. `price_amount` keeps its meaning: WHAT WAS CHARGED.
--   2. Invariants are enforced by the DATABASE, not by the reader:
--        * discount = list − charged            (the three numbers can never disagree)
--        * a PayPal sale takes no discount      (paypal pays list, deliberately)
--        * a refund equals what that rail charged — never the list price, never a guess.
--   3. Existing rows are backfilled as what they were: card-rail rows at today's price, with the
--      list derived by the same arithmetic the app uses (÷ 0.95, rounded to the cent).
--
-- `rail` stays NULLABLE on purpose, unlike CoreSwift: this app records REFUSED attempts in the same
-- table (`status = 'provider_missing'`, `payment_provider = 'none'`) and those never reached a
-- till choice, so a NOT NULL rail would force a lie. The constraint below requires a rail the moment
-- a row claims to be PAID.
--
-- Nothing is deleted. The money history stays append-only.

-- 1 ── THE SALE RECORD ───────────────────────────────────────────────────────────────────────────────
ALTER TABLE checkout_sessions
    ADD COLUMN IF NOT EXISTS rail varchar(16),
    ADD COLUMN IF NOT EXISTS list_amount_cents bigint,
    ADD COLUMN IF NOT EXISTS discount_cents bigint,
    ADD COLUMN IF NOT EXISTS refund_amount_cents bigint,
    ADD COLUMN IF NOT EXISTS refunded_at timestamptz;

-- 2 ── BACKFILL: what the rows already were ──────────────────────────────────────────────────────────
-- A row that named a known gateway was a card sale at today's price. A refusal row named `none`
-- and keeps a NULL rail: no till choice was made, and inventing one would corrupt reconciliation.
UPDATE checkout_sessions
   SET rail = payment_provider
 WHERE rail IS NULL
   AND payment_provider IN ('stripe', 'nmi', 'epi', 'edi', 'paypal');

-- `(cents × 20 + 9) / 19` is integer round(cents ÷ 0.95) — the same list the app derives.
UPDATE checkout_sessions
   SET list_amount_cents = ((round(price_amount * 100)::bigint * 20 + 9) / 19)
 WHERE list_amount_cents IS NULL
   AND rail IS NOT NULL;

UPDATE checkout_sessions
   SET discount_cents = GREATEST(
           list_amount_cents - round(price_amount * 100)::bigint, 0)
 WHERE discount_cents IS NULL
   AND rail IS NOT NULL;

-- A PayPal row never carried a discount, by definition of the rail.
UPDATE checkout_sessions
   SET discount_cents = 0
 WHERE rail = 'paypal' AND discount_cents IS DISTINCT FROM 0;

-- 3 ── THE INVARIANTS, AS DATABASE RULES ─────────────────────────────────────────────────────────────
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'checkout_sessions_rail_known') THEN
        ALTER TABLE checkout_sessions
            ADD CONSTRAINT checkout_sessions_rail_known
            CHECK (rail IS NULL OR rail IN ('stripe', 'nmi', 'epi', 'edi', 'paypal'));
    END IF;

    -- A row that claims the money landed must say which rail took it.
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'checkout_sessions_paid_names_its_rail') THEN
        ALTER TABLE checkout_sessions
            ADD CONSTRAINT checkout_sessions_paid_names_its_rail
            CHECK (status <> 'paid' OR rail IS NOT NULL);
    END IF;

    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'checkout_sessions_pricing_adds_up') THEN
        ALTER TABLE checkout_sessions
            ADD CONSTRAINT checkout_sessions_pricing_adds_up
            CHECK (rail IS NULL
                   OR (list_amount_cents - discount_cents = round(price_amount * 100)::bigint
                       AND list_amount_cents >= discount_cents));
    END IF;

    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'checkout_sessions_paypal_takes_no_discount') THEN
        ALTER TABLE checkout_sessions
            ADD CONSTRAINT checkout_sessions_paypal_takes_no_discount
            CHECK (rail <> 'paypal'
                   OR (discount_cents = 0
                       AND list_amount_cents = round(price_amount * 100)::bigint));
    END IF;

    -- A REFUND RETURNS WHAT THAT RAIL CHARGED. The list price is never refundable on a card sale,
    -- and a refund larger than the charge is impossible by construction.
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'checkout_sessions_refund_matches_the_rail') THEN
        ALTER TABLE checkout_sessions
            ADD CONSTRAINT checkout_sessions_refund_matches_the_rail
            CHECK (refund_amount_cents IS NULL
                   OR refund_amount_cents = round(price_amount * 100)::bigint);
    END IF;

    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'checkout_sessions_refund_has_time') THEN
        ALTER TABLE checkout_sessions
            ADD CONSTRAINT checkout_sessions_refund_has_time
            CHECK ((refund_amount_cents IS NULL) = (refunded_at IS NULL));
    END IF;
END $$;

-- The reconciliation read: "what did each rail take this month, at list and after discount".
CREATE INDEX IF NOT EXISTS checkout_sessions_rail_idx
    ON checkout_sessions (rail, created_at DESC);

COMMENT ON COLUMN checkout_sessions.rail IS
    'The route that took the money: stripe/nmi/epi/edi = a card through our merchant account, paypal = the full-list rail. Chosen at the till, never remembered in a cookie and never defaulted to paypal. NULL only on a refused attempt that reached no till choice.';
COMMENT ON COLUMN checkout_sessions.list_amount_cents IS
    'The list price this purchase was quoted at. amount - list = the card discount given (0 on paypal).';
COMMENT ON COLUMN checkout_sessions.discount_cents IS
    'The card discount actually given: 5% off list, i.e. list - charged. Always 0 on the paypal rail.';
COMMENT ON COLUMN checkout_sessions.refund_amount_cents IS
    'Set when the sale is refunded: ALWAYS equals the charged amount — a refund returns what that rail charged, never the list price.';
