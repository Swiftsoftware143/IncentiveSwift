-- is95 — travel incentive redemption cooldown (David 2026-12-28): a person (same email, same
-- account) may receive a travel incentive ONCE per N months by default. N is DATA, not a code
-- constant: an account reward setting on the reward-bank settings row (served by
-- GET/PUT /api/v1/rewards/settings, beside the approval threshold), default 12, 0 = no limit.
-- Additive only: ADD COLUMN IF NOT EXISTS, no data is moved or dropped.
ALTER TABLE public.workspaces
    ADD COLUMN IF NOT EXISTS travel_redemption_cooldown_months integer NOT NULL DEFAULT 12;

COMMENT ON COLUMN public.workspaces.travel_redemption_cooldown_months IS
    'Travel incentives: one per customer email every N months (0 = no limit). Account reward setting, default 12.';
