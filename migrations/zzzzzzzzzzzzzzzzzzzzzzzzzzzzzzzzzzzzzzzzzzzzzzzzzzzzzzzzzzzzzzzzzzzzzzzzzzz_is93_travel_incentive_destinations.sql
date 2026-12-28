-- is93 — travel incentives: the Marketing Boost vacation destination catalogue + each travel
-- reward's own curated destination set + the destination a delivery row is sent to.
--
-- David (2026-12-28): "I don't have to add any more restaurants or hotel savings cards, just
-- travel incentives." The reward bank gains a TRAVEL reward: value/name/image/terms, its own
-- curated destination ids (one to many — the customer picks one, one destination per voucher),
-- a per-reward fees-and-taxes field (editable, shipped empty), and delivery through
-- POST https://members.marketingboost.com/api/vacation-incentives/send.
--
-- The destination catalogue is DATA, not code: `travel_destinations` holds the provider's list
-- (fetched from GET https://members.marketingboost.com/api/all-destination-list/3822 with the
-- account's X-Api-Key, refreshed at runtime by src/rewards/marketing_boost.rs), and the three
-- rows below are the real provider ids for the three seeded travel rewards so they resolve
-- before the first refresh. The remaining ~145 destinations land on the first refresh.
--
--   * Las Vegas, NV      id 41    4d/3n   total_fee 99.72
--   * Nashville, TN      id 5355  4d/3n   total_fee 196.77
--   * Cancun, Mexico     id 10    6d/5n   total_fee 194.75
--
-- Idempotent: CREATE IF NOT EXISTS, ON CONFLICT DO NOTHING, ADD COLUMN IF NOT EXISTS, and the
-- status CHECK is dropped and re-added with ONE new value ('awaiting_destination') so a travel
-- win parks until the winner picks a destination (never auto-sent with no destination).

-- 1. The destination catalogue — platform data (global, no tenant column). Refreshed from the
--    provider at runtime; the seed rows are the real ids the three travel rewards reference.
CREATE TABLE IF NOT EXISTS public.travel_destinations (
    destination_id   text PRIMARY KEY,
    destination_name text NOT NULL,
    country_name     text NOT NULL,
    status           text NOT NULL DEFAULT 'Active',
    package_name     text,
    nights           text,
    days             integer,
    nightly_fee      double precision,
    total_fee        double precision,
    updated_at       timestamptz NOT NULL DEFAULT now()
);
COMMENT ON TABLE public.travel_destinations IS
    'Marketing Boost vacation destination catalogue (GET /api/all-destination-list/3822), refreshed at runtime. Platform data, no tenant column.';

INSERT INTO public.travel_destinations
    (destination_id, destination_name, country_name, status, package_name, nights, days, nightly_fee, total_fee)
VALUES
    ('41',   'Las Vegas, NV', 'United States', 'Active', 'Las Vegas, NV - 4 Days / 3 Nights', '3', 4, 33.24, 99.72),
    ('5355', 'Nashville, TN', 'United States', 'Active', 'Nashville, TN - 4 Days / 3 Nights', '3', 4, 65.59, 196.77),
    ('10',   'Cancun',        'Mexico',        'Active', 'Cancun - 6 Days / 5 Nights',        '5', 6, 38.95, 194.75)
ON CONFLICT (destination_id) DO NOTHING;

-- 2. A travel reward's curated destination set — the customer may pick ONE of these. Multiple
--    allowed destinations per reward (David 2026-12-28): a reward may offer a choice of 2-3;
--    one destination per voucher, never one call carrying two ids. Hangs off the reward row
--    (tenant_id + RLS added by the generated tenant-isolation refresh, exactly like reward_images).
CREATE TABLE IF NOT EXISTS public.reward_travel_destinations (
    reward_id      uuid NOT NULL REFERENCES public.rewards(id) ON DELETE CASCADE,
    destination_id text NOT NULL REFERENCES public.travel_destinations(destination_id) ON DELETE CASCADE,
    created_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (reward_id, destination_id)
);
COMMENT ON TABLE public.reward_travel_destinations IS
    'A travel reward''s allowed destinations (one row per destination; the customer picks one).';

-- 3. The destination a delivery row was sent to (travel incentives only; NULL for cards/vouchers).
ALTER TABLE public.reward_deliveries
    ADD COLUMN IF NOT EXISTS destination_id text;

-- 3b. An optional operator label for a travel reward's destination (Engine parity, David
-- 2026-12-28): free text shown beside the destination, e.g. "Orlando resorts".
ALTER TABLE public.rewards
    ADD COLUMN IF NOT EXISTS destination_label text;

-- 4. A travel win parks in 'awaiting_destination' until the winner picks a destination at claim
--    time. Additive: the existing eight statuses keep working.
ALTER TABLE public.reward_deliveries
    DROP CONSTRAINT IF EXISTS reward_deliveries_status_check;
ALTER TABLE public.reward_deliveries
    ADD CONSTRAINT reward_deliveries_status_check
        CHECK (status IN ('awaiting_approval', 'queued', 'sending', 'sent', 'failed',
                          'suppressed', 'denied', 'out_of_stock', 'awaiting_destination'));

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'app_incentiveswift') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON public.travel_destinations TO app_incentiveswift;
        GRANT SELECT, INSERT, UPDATE, DELETE ON public.reward_travel_destinations TO app_incentiveswift;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'mcp_reader') THEN
        GRANT SELECT ON public.travel_destinations TO mcp_reader;
        GRANT SELECT ON public.reward_travel_destinations TO mcp_reader;
    END IF;
END $$;
