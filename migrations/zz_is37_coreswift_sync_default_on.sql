-- Backfill: a CoreSwift connection IS the lead-sync switch (David, 2026-11-28: "once the connection
-- is made it is supposed to push by default — that is not something you fix one by one in each
-- account"). Accounts that already hold a `coreswift` provider key but have NO `coreswift_sync`
-- switch row (or a row with no explicit boolean `enabled`) get `enabled = true`, exactly as a NEW
-- connection would via `coreswift_external::ensure_coreswift_sync_default`.
--
-- A deliberate `{"enabled": false}` is NEVER reversed: a row whose `enabled` is a JSON boolean is
-- left untouched. The write only lands on rows that still need a default, so the migration is
-- idempotent and re-runnable (a second pass matches nothing).
--
-- `ts.value || '{"enabled": true}'` preserves every other stored key (list_id, tags, mapping), so
-- the backfill never drops a field the workspace already chose.
INSERT INTO tenant_settings (tenant_id, key, value)
SELECT pk.account_id,
       'coreswift_sync',
       COALESCE(ts.value, '{}'::jsonb) || '{"enabled": true}'::jsonb
FROM provider_keys pk
LEFT JOIN tenant_settings ts
       ON ts.tenant_id = pk.account_id AND ts.key = 'coreswift_sync'
WHERE lower(pk.provider) = 'coreswift'
  AND (ts.id IS NULL
       OR NOT (ts.value ? 'enabled' AND jsonb_typeof(ts.value->'enabled') = 'boolean'))
ON CONFLICT (tenant_id, key)
DO UPDATE SET value = EXCLUDED.value, updated_at = now();
