-- is66_integration_catalogue.sql
-- Integration Center catalogue (owner ruling 2026-12-15): show ONLY the integrations this app
-- actually spends credentials against — Marketing Boost, payment providers (Stripe), CoreSwift,
-- FunnelSwift and the platform email provider. No placeholder cards, no "coming soon", no
-- Connect button that does nothing.
--
-- Why a SEPARATE table and not more columns on available_providers: available_providers is the
-- BYOK allow-list that POST /api/v1/provider-keys validates against (a row with coming_soon=false
-- is store-able). FunnelSwift and Email are NOT BYOK provider_key slots — FunnelSwift is tag
-- provisioning (FUNNELSWIFT_URL env) and Email is the platform mail server (/admin/email-settings) —
-- so adding those two keys to available_providers would reopen the "stored credential nothing
-- reads" defect class (kanban t_289bc8b0). This table is read by GET /api/v1/integration-catalogue
-- only, and its connect_screen names the console screen each Connect button opens.
--
-- The console reads each card's CONNECTED state from that provider's own config endpoint
-- (/marketing-boost/config, /payment-providers, /integrations/coreswift/status, etc.), never from
-- this table, so adding a row here can never invent a connection.

CREATE TABLE IF NOT EXISTS integration_catalogue (
    key            text PRIMARY KEY,
    name           text NOT NULL,
    category       text NOT NULL,
    signup_url     text,
    connect_screen text NOT NULL,
    admin_only     boolean NOT NULL DEFAULT false,
    sort_order     integer NOT NULL DEFAULT 0
);

-- Idempotent seed: clear and re-insert so a re-run (the filename-keyed runner records by filename,
-- but a restored DB re-applies) converges on exactly these five rows.
DELETE FROM integration_catalogue;

INSERT INTO integration_catalogue (key, name, category, signup_url, connect_screen, admin_only, sort_order) VALUES
    ('marketing_boost', 'Marketing Boost',     'Rewards delivery', NULL,                        'marketing-boost',    false, 1),
    ('stripe',          'Payment Providers',   'Payments',         'https://stripe.com',        'payment-providers',  true,  2),
    ('coreswift',       'CoreSwift CRM',       'CRM',              'https://coreswiftcrm.com',  'coreswift',          false, 3),
    ('funnelswift',     'FunnelSwift',         'Lead source',      'https://funnelswift.net',   'funnelswift',        true,  4),
    ('email',           'Email Provider',      'Email',            'https://www.mailgun.com',   'email-provider',     true,  5);
