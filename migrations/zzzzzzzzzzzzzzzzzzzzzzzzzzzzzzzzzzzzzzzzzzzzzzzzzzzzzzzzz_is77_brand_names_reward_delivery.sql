-- is77_brand_names_reward_delivery.sql  (kanban t_8c901ac6)
-- David 2026-12-22: the internal name of the reward-delivery provider must not be shown to
-- users or operators. The provider keeps its internal key (`marketing_boost`) everywhere in
-- code, env and API routes, but the names rendered in the Integration Center and Provider Keys
-- lists are the consumer brands: Dining Advantage (dining vouchers) and RedeemVacations
-- (hotel savings cards, BookVIP.com). Update is idempotent; a fresh install runs this after the
-- is66 seed and lands on the same names.

UPDATE integration_catalogue
   SET name = 'Dining Advantage & RedeemVacations'
 WHERE key = 'marketing_boost';

UPDATE available_providers
   SET name = 'Dining Advantage & RedeemVacations',
       description = 'Reward delivery for campaign winners: Dining Advantage dining vouchers and RedeemVacations hotel savings cards'
 WHERE key = 'marketing_boost';
