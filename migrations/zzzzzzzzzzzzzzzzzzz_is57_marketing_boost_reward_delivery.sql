-- Marketing Boost REWARD delivery connector (reward-bank arm).
--
-- Per-ACCOUNT connection config: the sender (a constant), the account's Marketing Boost business
-- number, and the encrypted API key — the key lives in the existing `provider_keys` store
-- (provider = 'marketing_boost', at-rest encrypted) so this migration adds no new secret column.
--
-- ADDITIVE and guarded: no existing row, column or policy is changed destructively.
--   * `rewards.delivery_kind` gains ONE value ('marketing_boost'); the old four still work.
--   * `marketing_boost_config` is new; `business_number` defaults to '6111' (Offer Palace, the
--     default for every account) and the three named accounts are seeded with their real numbers.
--   * Existing standard hotel/dining rewards for portfolio accounts are pointed at
--     'marketing_boost' so a win actually flows through the connector once it is connected.
--     (The seed step also sets 'marketing_boost' for NEW workspaces of portfolio accounts; this
--     backfill fixes the rows seeded before the connector existed.)

-- 1. Let a reward's delivery be handed to Marketing Boost.
ALTER TABLE public.rewards
    DROP CONSTRAINT IF EXISTS rewards_delivery_kind_check;
ALTER TABLE public.rewards
    ADD CONSTRAINT rewards_delivery_kind_check
        CHECK (delivery_kind IN ('email', 'claim_link', 'webhook', 'none', 'marketing_boost'));

-- 2. The per-account connection (sender + business number; the key lives in provider_keys).
CREATE TABLE IF NOT EXISTS public.marketing_boost_config (
    account_id      uuid PRIMARY KEY REFERENCES public.accounts(id) ON DELETE CASCADE,
    tenant_id       uuid NOT NULL,
    sender          text NOT NULL DEFAULT '3822-4706',
    business_number text NOT NULL DEFAULT '6111'
                    CHECK (business_number ~ '^[0-9]{3,8}$'),
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

-- Tenant attribution: the SAME trigger every account-scoped table uses (tenant_id := account_id),
-- so a writer can never choose a tenant.
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.marketing_boost_config;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE ON public.marketing_boost_config
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();

ALTER TABLE public.marketing_boost_config ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.marketing_boost_config FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.marketing_boost_config;
CREATE POLICY tenant_isolation ON public.marketing_boost_config FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'app_incentiveswift') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON public.marketing_boost_config TO app_incentiveswift;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'mcp_reader') THEN
        GRANT SELECT ON public.marketing_boost_config TO mcp_reader;
    END IF;
END $$;

-- 3. Seed every portfolio account's business number (data, never code). 6108 SwiftImpact,
--    6110 David JGiraudy (personal), 6112 BV Premiere; everyone else — incl. Giraudy Capital —
--    is the Offer Palace default 6111.
INSERT INTO public.marketing_boost_config (account_id, business_number)
SELECT a.id,
       CASE lower(a.email)
           WHEN 'swiftimpactsolutions@gmail.com' THEN '6108'
           WHEN 'davidjgiraudy@gmail.com'       THEN '6110'
           WHEN 'bvpp143@gmail.com'             THEN '6112'
           ELSE '6111'
       END
  FROM public.accounts a
 WHERE a.is_portfolio = true
ON CONFLICT (account_id) DO NOTHING;

-- 4. Point a portfolio account's eight standard hotel/dining rewards at Marketing Boost so a win
--    on one of them flows through the connector once the account has a key.
UPDATE public.rewards r
   SET delivery_kind = 'marketing_boost', updated_at = now()
 WHERE r.delivery_kind = 'none'
   AND (lower(r.name) LIKE 'hotel savings card %' OR lower(r.name) LIKE 'dining voucher %')
   AND EXISTS (SELECT 1 FROM public.accounts a WHERE a.id = r.tenant_id AND a.is_portfolio = true);
