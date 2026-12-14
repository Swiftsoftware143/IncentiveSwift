-- zzzzzzzzzzzzzzzzzzzzzzzzzzzz_is64_affiliate_attributions.sql — affiliate attribution lives on
-- the (PERSON, PRODUCT) pair, write-once (kanban t_0e8b7248; David, 2026-12-14: ONE PERSON, ONE
-- RECORD, ONE AFFILIATE PER SOFTWARE).
--
-- WHY. Until now IncentiveSwift recorded "who referred this account" in ONE column on the account
-- row (`accounts.referred_by_affiliate_id`, is50). Three things that column cannot say:
--
--   * A person who arrives through a DIFFERENT affiliate for a DIFFERENT software. The account is
--     one; the attribution is per (person, product). With one column the second product's affiliate
--     was refused — the first affiliate kept a credit for software they never referred (an
--     affiliate for app A taking credit for app B), and the second was dropped.
--   * A person who is not (yet) an IncentiveSwift account. Attribution is a fact about the person
--     and the software; it does not need an account row to exist.
--   * The teammate-user shape: the person is the ADDRESS — one email, one record — never one user
--     row among several.
--
-- THE RULES THIS TABLE ENFORCES (by construction, not by a pre-check):
--   * ONE row per (person_email, product) — the unique index below. First touch wins: every writer
--     does INSERT … ON CONFLICT (person_email, product) DO NOTHING and NO code path updates
--     affiliate_id, so a later affiliate can never overwrite the first on the same product.
--   * ONE person, one record: `person_email` is the normalized (trimmed, lowercased) address — the
--     same identity `accounts.lower(email)` already declares unique (`accounts_email_lower_key`).
--   * PER SOFTWARE: `product` is the fleet's software slug (`affiliate_products.source_app` in the
--     flagship, e.g. `incentiveswift`). An attribution for one product says nothing about any other.
--   * The money path reads ONLY its own product's row: the checkout fields and the upgrade event
--     carry the affiliate of `(account email, 'incentiveswift')` and nothing else.
--
-- BACKFILL: every account attributed under the old column gets its equivalent pair row, so no
-- existing credit is lost and the column stays a derived mirror for the `incentiveswift` product.
--
-- IDEMPOTENT: CREATE … IF NOT EXISTS, ON CONFLICT DO NOTHING, DROP/CREATE POLICY — a re-run lands
-- the same shape and touches nothing.

CREATE TABLE IF NOT EXISTS affiliate_attributions (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    -- The person. Normalized lowercase exactly as the app's address identity is; one email = one person.
    person_email text NOT NULL,
    -- The software (fleet product slug). One row per (person, product) — see the unique index.
    product      text NOT NULL,
    -- The affiliate (a UUID minted by the flagship's affiliate ledger). Never rewritten.
    affiliate_id uuid NOT NULL,
    -- The person's IncentiveSwift account, when one exists. NULL for a person who has no account
    -- here yet (the attribution is still a fact about the person and the product).
    account_id   uuid REFERENCES accounts(id) ON DELETE SET NULL,
    -- How the row got here: the signed provisioning receiver, or the one-time backfill of the
    -- account column. Named so a reader can tell a recovered credit from a live one.
    source       text NOT NULL DEFAULT 'provision',
    created_at   timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT affiliate_attributions_person_email_lower CHECK (person_email = lower(person_email)),
    CONSTRAINT affiliate_attributions_product_lower CHECK (product = lower(product)),
    CONSTRAINT affiliate_attributions_source_known CHECK (source IN ('provision', 'backfill'))
);

-- THE RULE AS AN INDEX: one attribution per (person, product). A second affiliate for the same
-- pair conflicts here and the writer's DO NOTHING leaves the first in place.
CREATE UNIQUE INDEX IF NOT EXISTS idx_affiliate_attributions_person_product
    ON affiliate_attributions (person_email, product);

-- "Who did this affiliate bring in?" — the same lookup the flagship's ledger answers.
CREATE INDEX IF NOT EXISTS idx_affiliate_attributions_affiliate
    ON affiliate_attributions (affiliate_id);

-- The checkout reads the row by the account it is charging.
CREATE INDEX IF NOT EXISTS idx_affiliate_attributions_account
    ON affiliate_attributions (account_id)
    WHERE account_id IS NOT NULL;

-- Backfill the one column this table replaces (product `incentiveswift`, the software this app sells).
INSERT INTO affiliate_attributions (person_email, product, affiliate_id, account_id, source)
SELECT lower(btrim(a.email)), 'incentiveswift', a.referred_by_affiliate_id, a.id, 'backfill'
  FROM accounts a
 WHERE a.referred_by_affiliate_id IS NOT NULL
   AND a.email IS NOT NULL
ON CONFLICT (person_email, product) DO NOTHING;

-- Row-level security, the standard tenant_isolation policy (see zzzz_tenant_isolation.sql). The
-- receiver is an internal route and runs in the SERVICE scope (`app.service = 'on'`) so it can
-- write a row whose account_id is still NULL; a workspace sees only its own rows; no scope sees
-- nothing (fail closed). No policy grants an UPDATE of affiliate_id to any caller.
ALTER TABLE affiliate_attributions ENABLE ROW LEVEL SECURITY;
ALTER TABLE affiliate_attributions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON affiliate_attributions;
CREATE POLICY tenant_isolation ON affiliate_attributions
    FOR ALL
    USING ((account_id = (NULLIF(current_setting('app.tenant_id'::text, true), ''::text))::uuid)
        OR (current_setting('app.service'::text, true) = 'on'::text))
    WITH CHECK ((account_id = (NULLIF(current_setting('app.tenant_id'::text, true), ''::text))::uuid)
        OR (current_setting('app.service'::text, true) = 'on'::text));

COMMENT ON TABLE affiliate_attributions IS
    'Affiliate attribution per (person_email, product), write-once: one row per pair, first touch '
    'wins, never updated. Source of truth for IncentiveSwift''s money path (migration is64, kanban t_0e8b7248).';
COMMENT ON COLUMN affiliate_attributions.person_email IS
    'The normalized (lowercased) address = the one person record; accounts.email is unique on the '
    'same value (accounts_email_lower_key).';
COMMENT ON COLUMN affiliate_attributions.product IS
    'Fleet software slug (affiliate_products.source_app). An affiliate credited for one product '
    'takes no credit for another.';
