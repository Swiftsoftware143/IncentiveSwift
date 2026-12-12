-- Kiosk surface (kanban t_3afd8d6a) — a tablet in a shop plays ONE campaign, pairs with a code,
-- and never holds a shared account credential.
--
-- Decisions encoded here:
--   * A device is PAIRED to a workspace and points at one campaign at a time. Switching the
--     campaign (`campaign_id`) re-points the tablet only: entries, leads, tags and results stay
--     attached to the campaign they were played on, forever.
--   * `campaigns.kiosk_enabled` is the per-campaign tablet switch. OFF pauses the tablet while
--     the campaign can stay live on phones; nothing is deleted either way.
--   * The device credential is a TOKEN HASH: the tablet mints its own random token, sends only
--     sha256(token) at registration, and keeps the plaintext on the device. The server can verify
--     but never print a kiosk credential.
--   * `kiosk_submissions` is the idempotency + attribution ledger. An offline queue replays a
--     submission with the same client reference; the guard answers the stored response instead of
--     writing a second entry, and the Devices screen counts a tablet's plays from these rows.

CREATE TABLE IF NOT EXISTS kiosk_devices (
    id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    -- NULL until an operator claims the pairing code: a tablet that shows a code belongs to nobody.
    account_id         uuid REFERENCES accounts(id) ON DELETE CASCADE,
    workspace_id       uuid REFERENCES workspaces(id) ON DELETE CASCADE,
    tenant_id          uuid,
    campaign_id        uuid REFERENCES campaigns(id) ON DELETE SET NULL,
    name               text NOT NULL DEFAULT 'Tablet',
    pairing_code       text,
    pairing_expires_at timestamptz,
    token_hash         text NOT NULL,
    token_hint         text,
    status             text NOT NULL DEFAULT 'pending',
    last_seen_at       timestamptz,
    last_play_at       timestamptz,
    paired_at          timestamptz,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT kiosk_devices_status_check CHECK (status IN ('pending', 'paired', 'revoked')),
    CONSTRAINT kiosk_devices_paired_has_owner CHECK (
        status <> 'paired' OR (account_id IS NOT NULL AND workspace_id IS NOT NULL)
    )
);

CREATE UNIQUE INDEX IF NOT EXISTS kiosk_devices_pairing_code_uidx
    ON kiosk_devices (upper(pairing_code)) WHERE pairing_code IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS kiosk_devices_token_hash_uidx
    ON kiosk_devices (token_hash);
CREATE INDEX IF NOT EXISTS kiosk_devices_account_idx ON kiosk_devices (account_id);
CREATE INDEX IF NOT EXISTS kiosk_devices_workspace_idx ON kiosk_devices (workspace_id);
CREATE INDEX IF NOT EXISTS kiosk_devices_campaign_idx ON kiosk_devices (campaign_id);

CREATE TABLE IF NOT EXISTS kiosk_submissions (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    device_id   uuid NOT NULL REFERENCES kiosk_devices(id) ON DELETE CASCADE,
    campaign_id uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    client_ref  text NOT NULL,
    endpoint    text NOT NULL,
    status_code integer NOT NULL,
    response    jsonb,
    created_at  timestamptz NOT NULL DEFAULT now()
);

-- The replay key: one device may only ever write one row per client reference, so a queued
-- submission that retries after a timeout is answered from here instead of writing twice.
CREATE UNIQUE INDEX IF NOT EXISTS kiosk_submissions_ref_uidx
    ON kiosk_submissions (device_id, client_ref);
CREATE INDEX IF NOT EXISTS kiosk_submissions_campaign_idx
    ON kiosk_submissions (campaign_id, created_at DESC);

-- The tablet switch, per campaign. TRUE (default) keeps every existing campaign doing what it did
-- yesterday; only an operator turning it OFF changes anything.
ALTER TABLE campaigns ADD COLUMN IF NOT EXISTS kiosk_enabled boolean NOT NULL DEFAULT true;

-- RLS ON THE KIOSK TABLES (incident 2026-12-12): the app's startup tenant gate REFUSED TO SERVE and
-- the container crash-looped because kiosk_devices and kiosk_submissions were created without row
-- level security. The gate is right — a tenant table without RLS is a cross-tenant leak waiting.
-- Every tenant table in this app uses the same policy shape.
ALTER TABLE kiosk_devices ENABLE ROW LEVEL SECURITY;
ALTER TABLE kiosk_devices FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS kiosk_devices_tenant ON kiosk_devices;
CREATE POLICY kiosk_devices_tenant ON kiosk_devices
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
           OR current_setting('app.service', true) = 'on');

ALTER TABLE kiosk_submissions ENABLE ROW LEVEL SECURITY;
ALTER TABLE kiosk_submissions FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS kiosk_submissions_tenant ON kiosk_submissions;
CREATE POLICY kiosk_submissions_tenant ON kiosk_submissions
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
           OR current_setting('app.service', true) = 'on');
