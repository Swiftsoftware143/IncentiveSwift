-- zzz_is44_tenant_addresses.sql — every tenant gets its OWN address (kanban t_a3b25c31).
--
-- David, 2026-12-08: "IncentiveSwift should be just like the other software and have subdomains for
-- each user so we don't run out of urls", and 2026-12-09: the plan entitlement that decides who may
-- attach a CUSTOM domain is DATA, not code — "that can be changed in the admin account".
--
-- WHAT THIS ADDS
--   accounts.subdomain               the tenant's own host label: <subdomain>.incentiveswift.com.
--                                    Validated in src/subdomains.rs (3-30 chars, [a-z0-9-], no
--                                    leading/trailing hyphen, reserved platform words refused) and
--                                    unique case-insensitively. Backfilled from the existing
--                                    `slug` so no live tenant loses its address on deploy.
--   plan_tiers.custom_domain_allowed  the plan row the runtime reads. FALSE = that tier's customers
--                                    may not attach a custom domain; TRUE = they may. Seeded from
--                                    David's decision (free false, pro true, enterprise true) and
--                                    editable from the operator console with no deploy.
--
-- WHY plan_tiers AND NOT plans: `accounts.plan_tier_id` has an FK to `plan_tiers(id)`;
-- `plans` is the marketing/checkout table with NO relationship to an account row, and this app
-- already documents its `features` jsonb as inert for entitlements (see src/features.rs). A gate
-- that read `plans` would answer the same value for every tenant — the exact decorative shape the
-- fleet rule forbids. The tier row is "the plan row" an account actually holds.

ALTER TABLE accounts ADD COLUMN IF NOT EXISTS subdomain text;
ALTER TABLE plan_tiers ADD COLUMN IF NOT EXISTS custom_domain_allowed boolean NOT NULL DEFAULT false;

-- Seed from the feature grid that already carried the same fact (tier_features.custom_domains), then
-- apply David's decision explicitly. This is migration-time seed data; the request path never
-- compares a plan slug.
UPDATE plan_tiers pt
   SET custom_domain_allowed = true
 WHERE EXISTS (
        SELECT 1 FROM tier_features tf
          JOIN features f ON f.id = tf.feature_id
         WHERE tf.tier_id = pt.id AND f.key = 'custom_domains' AND tf.enabled = true);

UPDATE plan_tiers
   SET custom_domain_allowed = CASE WHEN slug IN ('pro', 'enterprise') THEN true ELSE false END
 WHERE slug IN ('free', 'pro', 'enterprise');

-- Backfill: derive a safe label from the existing slug. `slug` is already unique per account, but
-- the transformations below (lowercase, non-alphanumerics to '-', 30-char cap) can collide, so the
-- DO block resolves collisions and reserved words before the unique index is created.
UPDATE accounts
   SET subdomain = left(
         trim(both '-' from regexp_replace(
           lower(coalesce(nullif(trim(slug), ''), 'workspace-' || left(id::text, 8))),
           '[^a-z0-9-]+', '-', 'g')),
         30)
 WHERE subdomain IS NULL;

DO $$
DECLARE
  r record;
  base text;
  candidate text;
  n int;
  reserved text[] := ARRAY['app','admin','www','api','mail','inbox','smtp','imap','pop','pop3','ftp',
    'sftp','status','support','help','billing','quiz','quizzes','demo','mcp','cdn','assets','static',
    'blog','docs','dev','staging','test','secure','login','signup','account','accounts','dashboard',
    'console','ns1','ns2','ns3','autodiscover','calendar','cpanel','webmail','shop','store','pay',
    'payments','go','link','links','my','beta','vpn','dns','mx','email','news','media','analytics',
    'track','tracking','forms','form','play','gallery','rules','embed','widget','pricing','terms',
    'privacy','legal','about','contact'];
BEGIN
  FOR r IN SELECT id, subdomain FROM accounts WHERE subdomain IS NOT NULL LOOP
    base := r.subdomain;
    IF length(base) < 3 OR base !~ '^[a-z0-9]([a-z0-9-]*[a-z0-9])?$' THEN
      base := 'workspace-' || left(replace(r.id::text, '-', ''), 8);
    END IF;
    IF base = ANY (reserved) THEN
      base := left(base, 24) || '-workspace';
    END IF;
    candidate := base;
    n := 1;
    WHILE EXISTS (
      SELECT 1 FROM accounts WHERE lower(subdomain) = lower(candidate) AND id <> r.id
    ) LOOP
      n := n + 1;
      candidate := left(base, 26) || '-' || n::text;
    END LOOP;
    IF candidate IS DISTINCT FROM r.subdomain THEN
      UPDATE accounts SET subdomain = candidate WHERE id = r.id;
    END IF;
  END LOOP;
END $$;

CREATE UNIQUE INDEX IF NOT EXISTS accounts_subdomain_lower_key
  ON accounts (lower(subdomain)) WHERE subdomain IS NOT NULL;

ALTER TABLE accounts DROP CONSTRAINT IF EXISTS accounts_subdomain_shape;
ALTER TABLE accounts ADD CONSTRAINT accounts_subdomain_shape
  CHECK (subdomain IS NULL OR (
    subdomain = lower(subdomain)
    AND subdomain ~ '^[a-z0-9][a-z0-9-]{1,28}[a-z0-9]$'
  ));

-- The operator's consequence sentence, stored as data so the screen is not a bare checkbox.
UPDATE features
   SET description = 'Customers on this plan can point their own domain (for example offers.yourbusiness.com) at their pages. Off means the Domains screen shows them an upgrade panel instead of a form.'
 WHERE key = 'custom_domains';
