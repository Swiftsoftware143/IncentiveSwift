-- Per-account CoreSwift lead-sync switch + a visible outcome per captured person
-- (kanban t_4b20c221, port of FunnelSwift migrations 146 + 152).
--
-- David, 2026-11-28: every capture app gives its workspace the SAME switch, pushes the captured
-- person into CoreSwift with list_id and the captured tags, records the outcome on the row, and
-- retries failures. No n8n hop.
--
-- THIS APP'S TENANT IS `accounts` (not `tenants`): the switch lives in `tenant_settings` under
-- `tenant_id` = account_id (the column the app's settings handler already keys on), and the queue
-- below carries `account_id` — the SAME identity the CoreSwift credential (`provider_keys`) uses,
-- so "enabled" and "credential" can never disagree.
--
-- 1. `tenant_settings` key `coreswift_sync` is the switch (jsonb):
--      {"enabled": true, "list_id": "<hub list uuid>", "tags": ["tag", "..."]}
--    ABSENT means OFF. No backfill: this app pushes today through its own existing per-account
--    code, and none of the live accounts hold an active `coreswift` provider key, so nobody's
--    working integration is mid-flight.
--
-- 2. The outcome of each person's push is recorded on the row the operator opens:
--      coreswift_sync_status  pushed | failed | skipped   (NULL = sync was off, never attempted)
--      coreswift_sync_detail  the hub's own words when it refused
--      coreswift_synced_at    when it last succeeded
--    `contacts` is the primary person table; `leads` is the MCP `incentiveswift_create_lead`
--    door's table. `contacts` has no tenant_id (it is a shared identity pool joined through
--    contact_tenants), so only `leads` gets the partial "which captures did not reach my CRM" index.
--
-- 3. The durable retry queue. The row IS the queue (same shape as webhook_delivery_log). The BODY
--    is stored, not the credentials: the hub base URL and the account's key are resolved again at
--    send time, so a rotated key or a changed base URL is honoured by the retry.

CREATE TABLE IF NOT EXISTS coreswift_push_queue (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id UUID NOT NULL,
    payload JSONB NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',   -- pending | sending | sent | failed | cancelled
    attempt INT NOT NULL DEFAULT 0,
    max_attempts INT NOT NULL DEFAULT 6,
    last_error TEXT,
    next_retry_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    sent_at TIMESTAMPTZ,
    contact_id UUID,                          -- contacts.id (the row the operator opens)
    lead_id UUID                              -- leads.id for the MCP create-lead door
);

CREATE INDEX IF NOT EXISTS coreswift_push_queue_due
    ON coreswift_push_queue (status, next_retry_at);

CREATE INDEX IF NOT EXISTS coreswift_push_queue_account
    ON coreswift_push_queue (account_id, created_at DESC);

ALTER TABLE contacts ADD COLUMN IF NOT EXISTS coreswift_sync_status TEXT;
ALTER TABLE contacts ADD COLUMN IF NOT EXISTS coreswift_sync_detail TEXT;
ALTER TABLE contacts ADD COLUMN IF NOT EXISTS coreswift_synced_at TIMESTAMPTZ;

ALTER TABLE leads ADD COLUMN IF NOT EXISTS coreswift_sync_status TEXT;
ALTER TABLE leads ADD COLUMN IF NOT EXISTS coreswift_sync_detail TEXT;
ALTER TABLE leads ADD COLUMN IF NOT EXISTS coreswift_synced_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS idx_leads_coreswift_sync_failed
    ON leads (tenant_id, created_at DESC)
    WHERE coreswift_sync_status = 'failed';
