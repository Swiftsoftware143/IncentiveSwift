-- zz_is38_payment_processors.sql
-- IncentiveSwift: THREE selectable payment-processor slots + ONE active per workspace (kanban t_0ad5f2d3).
--
-- Port of the CoreSwift pattern (proved live on t_4241f51d). The owner is choosing a processor
-- (Stripe direct, NMI, or Electronic Payments / EPI) and may drop the old hosted-link vendor. The
-- choice is a SETTING: each workspace may hold all three slots in the SAME store every other
-- provider credential already uses (`provider_keys`, sealed enc:v1 at rest), exactly one is active
-- for checkout, and switching is one request — never a deploy.
--
-- Rules it enforces:
--   * a slot's COMPANION credentials (publishable key, webhook signing secret, tokenization key)
--     are sealed one value at a time into `provider_keys.secrets` — `enc:v1:<...>` like api_key;
--   * `active_provider` is one of the three names or empty ("not chosen"), enforced by a CHECK;
--   * a webhook delivery is recorded once per (workspace, provider, replay key); a REPLAYED
--     nonce/event id cannot be stored twice — which is how a stale NMI delivery is refused (its
--     scheme signs a nonce, not a timestamp).
--
-- ROOT TABLE: `accounts`, not `tenants`. IncentiveSwift's `tenants` table holds only platform
-- fixtures; every self-serve workspace is an `accounts` row, and `provider_keys.account_id`
-- references it (FK ON DELETE CASCADE, migration 20261008). The new tables cascade the same way, so
-- deleting a probe account sweeps its processor settings and webhook evidence too.
--
-- No prices, no charging, no subscription code: this migration stores the SELECTION and the
-- evidence, never money state.

ALTER TABLE provider_keys
    ADD COLUMN IF NOT EXISTS secrets jsonb NOT NULL DEFAULT '{}'::jsonb;

ALTER TABLE available_providers
    ADD COLUMN IF NOT EXISTS requires_secrets jsonb NOT NULL DEFAULT '[]'::jsonb;

CREATE TABLE IF NOT EXISTS payment_processor_settings (
    account_id      uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    active_provider varchar(16) NOT NULL DEFAULT '',
    updated_at      timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT payment_processor_settings_active_valid
        CHECK (active_provider IN ('', 'stripe', 'nmi', 'epi'))
);

CREATE TABLE IF NOT EXISTS payment_webhook_events (
    id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id         uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    provider           varchar(16) NOT NULL,
    event_id           text,
    event_type         text,
    signature_verified boolean NOT NULL DEFAULT false,
    -- The provider's own replay handle: Stripe/EPI event id, NMI's signed nonce.
    replay_key         text,
    payload            jsonb NOT NULL DEFAULT '{}'::jsonb,
    received_at        timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX IF NOT EXISTS payment_webhook_events_replay_uniq
    ON payment_webhook_events (account_id, provider, replay_key)
    WHERE replay_key IS NOT NULL;

CREATE INDEX IF NOT EXISTS payment_webhook_events_recent
    ON payment_webhook_events (account_id, provider, received_at DESC);

-- The three slots, in the catalogue the Integration Center already renders. `coming_soon` stays
-- false: code now reads each of these (a test connection and a signed receiver), so a stored key is
-- spendable — the reverse of migration 20261011, which flagged five zero-reader rows.
INSERT INTO available_providers
    (key, name, description, requires_base_url, requires_metadata, requires_secrets, icon, coming_soon)
VALUES
    ('stripe',
     'Stripe',
     'Your own Stripe account, charged directly (no reseller in between). Paste the secret key, the publishable key and the webhook signing secret from Stripe -> Developers -> Webhooks.',
     false,
     '[]'::jsonb,
     '["publishable_key","webhook_signing_secret"]'::jsonb,
     '💳',
     false),
    ('nmi',
     'NMI',
     'Network Merchants (NMI) gateway. Paste the API security key, the Collect.js tokenization key and the webhook signing key shown under Settings -> Webhooks.',
     true,
     '["username"]'::jsonb,
     '["tokenization_key","webhook_signing_secret"]'::jsonb,
     '💳',
     false),
    ('epi',
     'Electronic Payments (EPI)',
     'Electronic Payments Inc — the Merchant360 gateway (Cygma). Paste the m360 API key and the webhook signing secret from Merchant360 -> Developers & API.',
     true,
     '["terminal_id"]'::jsonb,
     '["webhook_signing_secret"]'::jsonb,
     '💳',
     false)
ON CONFLICT (key) DO UPDATE
    SET name              = EXCLUDED.name,
        description       = EXCLUDED.description,
        requires_base_url = EXCLUDED.requires_base_url,
        requires_metadata = EXCLUDED.requires_metadata,
        requires_secrets  = EXCLUDED.requires_secrets,
        icon              = EXCLUDED.icon,
        coming_soon       = EXCLUDED.coming_soon;
