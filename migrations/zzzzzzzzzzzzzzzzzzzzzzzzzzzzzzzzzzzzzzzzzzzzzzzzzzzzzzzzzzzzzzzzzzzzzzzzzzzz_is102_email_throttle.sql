-- SEND THROTTLE (David, 2027-01-02): a per-WORKSPACE and a per-RECIPIENT hourly send cap for
-- campaign email. One runaway loop used to reach the shared provider cap: 296 identical sends to
-- one address in an hour (2026-12-29). This table is the one record the throttle counts from —
-- written the moment a send is accepted, read as a count in the last rolling hour.
CREATE TABLE IF NOT EXISTS email_throttle_events (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id  uuid NOT NULL,               -- the workspace (account) that sent
    to_email   text NOT NULL,               -- lower-cased recipient address
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_email_throttle_tenant_time
    ON email_throttle_events (tenant_id, created_at);
CREATE INDEX IF NOT EXISTS idx_email_throttle_recipient
    ON email_throttle_events (tenant_id, lower(to_email), created_at);
