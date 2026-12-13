-- Loyalty POINTS REDEMPTION of bank rewards.
--
-- A reward becomes redeemable for a loyalty member's points once its `points_price` is set.
-- `points_price` is NULLABLE: a reward with no price (NULL) is NOT redeemable for points.
--
-- Redemption is ONE transaction (src/rewards/mod.rs::redeem_for_points): it checks stock
-- (inventory_cap vs inventory_used), checks the member's balance, deducts the points once,
-- increments inventory_used once, writes one delivery row, and writes one `point_redemptions`
-- claim row. The UNIQUE (tenant_id, claim_key) on that claim row is the idempotency guard: a
-- double-tap that resends the same claim key hits 23505 and is answered with the first claim,
-- never a second deduction and never a second delivery.
--
-- ADDITIVE and guarded: one new column + one new table. No existing row, column or policy is
-- changed destructively.

-- 1. The points price. NULL = not redeemable for points.
ALTER TABLE public.rewards
    ADD COLUMN IF NOT EXISTS points_price integer;
ALTER TABLE public.rewards
    DROP CONSTRAINT IF EXISTS rewards_points_price_check;
ALTER TABLE public.rewards
    ADD CONSTRAINT rewards_points_price_check
        CHECK (points_price IS NULL OR points_price > 0);

-- 2. The idempotent claim row (the ledger of what a member spent and which delivery it made).
CREATE TABLE IF NOT EXISTS public.point_redemptions (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id    uuid NOT NULL,
    workspace_id uuid NOT NULL REFERENCES public.workspaces(id) ON DELETE CASCADE,
    reward_id    uuid NOT NULL REFERENCES public.rewards(id) ON DELETE CASCADE,
    member_id    uuid NOT NULL,
    points_spent integer NOT NULL CHECK (points_spent > 0),
    claim_key    text NOT NULL CHECK (btrim(claim_key) <> ''),
    delivery_id  uuid,
    created_at   timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT point_redemptions_claim_key_uniq UNIQUE (tenant_id, claim_key)
);

CREATE INDEX IF NOT EXISTS point_redemptions_member_idx
    ON public.point_redemptions (member_id, created_at DESC);

-- Tenant derivation + isolation, exactly like every other workspace-scoped table: the tenant
-- comes from the parent workspace (a writer never chooses one) and the policy fails closed.
INSERT INTO public.tenant_scope_map (child_table, parent_table, parent_column, note)
VALUES ('point_redemptions', 'workspaces', 'workspace_id',
        'loyalty points redemption — tenant from its workspace')
ON CONFLICT (child_table) DO NOTHING;

DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.point_redemptions;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.point_redemptions
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();

ALTER TABLE public.point_redemptions ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.point_redemptions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.point_redemptions;
CREATE POLICY tenant_isolation ON public.point_redemptions FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'app_incentiveswift') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON public.point_redemptions TO app_incentiveswift;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'mcp_reader') THEN
        GRANT SELECT ON public.point_redemptions TO mcp_reader;
    END IF;
END $$;

COMMENT ON TABLE public.point_redemptions IS
    'One row per loyalty points redemption of a bank reward; UNIQUE(tenant_id, claim_key) makes a repeated claim idempotent.';
COMMENT ON COLUMN public.rewards.points_price IS
    'Points a member spends to redeem this reward; NULL means it is not redeemable for points.';
