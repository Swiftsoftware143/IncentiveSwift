-- THE ADDRESS BELONGS TO THE WORKSPACE (David, 2026-12-11, kanban t_a3b25c31).
--
-- Earlier cuts hung the customer address on the ACCOUNT (`accounts.subdomain`). David corrected the
-- model three times, and this file is the schema half of that correction:
--
--   1. A subdomain belongs to a WORKSPACE, not an account. One business may run several
--      workspaces, and each one needs its own address.
--   2. The platform domain never hosts a customer campaign. Every campaign lives on its
--      workspace's address; a custom domain may sit on top when the plan allows it, and the
--      workspace address is always the fallback.
--   3. Onboarding forces "Create your workspace", and the WORKSPACE NAME's slug becomes its
--      subdomain.
--
-- Everything here is additive. The old `accounts.subdomain` column is kept (other readers still
-- print it) but it is no longer the home of the address: values move to the account's default
-- workspace below, so no customer who already picked an address loses it.
--
-- A campaign keeps its public PATH, never a baked host: the host is resolved from the request, so
-- adding a custom domain later changes only the pointer. Path uniqueness is PER WORKSPACE — two
-- workspaces may both own /summer, because each plays on its own address; one workspace may not.

-- ── 1. The workspace address ────────────────────────────────────────────────────────────────────
ALTER TABLE workspaces ADD COLUMN IF NOT EXISTS subdomain text;

-- Case-insensitive across ALL tenants: two workspaces may never answer the same host.
CREATE UNIQUE INDEX IF NOT EXISTS workspaces_subdomain_lower_key
    ON workspaces (lower(subdomain)) WHERE subdomain IS NOT NULL;

-- Same shape rule the account column used, so a hand-written row cannot store an unusable host.
DO $$
BEGIN
    ALTER TABLE workspaces ADD CONSTRAINT workspaces_subdomain_shape
        CHECK (subdomain IS NULL OR (
            subdomain = lower(subdomain)
            AND subdomain ~ '^[a-z0-9][a-z0-9-]{1,28}[a-z0-9]$'
        ));
EXCEPTION
    WHEN duplicate_object THEN NULL;
END $$;

-- Reserved names are refused to customers by the app (src/subdomains.rs), but the platform operator
-- may GRANT one to its own workspace — `demo` is the standing example. The grant is a row, so who
-- holds a reserved name is auditable and is not a code constant.
CREATE TABLE IF NOT EXISTS reserved_label_grants (
    label        text PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    granted_by   text,
    granted_at   timestamptz NOT NULL DEFAULT now()
);

-- ── 2. Every account keeps at least one workspace (a fresh install has no accounts: no rows) ────
INSERT INTO workspaces (tenant_id, name, is_default)
SELECT a.id, COALESCE(NULLIF(btrim(a.name), ''), split_part(a.email, '@', 1)), true
  FROM accounts a
 WHERE NOT EXISTS (SELECT 1 FROM workspaces w WHERE w.tenant_id = a.id)
ON CONFLICT DO NOTHING;

-- The address a customer already picked moves to their default workspace, so no live link breaks.
UPDATE workspaces w
   SET subdomain = lower(a.subdomain)
  FROM accounts a
 WHERE w.tenant_id = a.id
   AND a.subdomain IS NOT NULL
   AND w.subdomain IS NULL
   AND NOT EXISTS (SELECT 1 FROM workspaces x WHERE lower(x.subdomain) = lower(a.subdomain));

-- ── 3. Campaigns belong to a workspace ─────────────────────────────────────────────────────────
ALTER TABLE campaigns ADD COLUMN IF NOT EXISTS workspace_id uuid;
ALTER TABLE campaigns ADD COLUMN IF NOT EXISTS path text;

-- Backfill to the tenant's DEFAULT workspace. The fallback arm catches an account whose default
-- flag is mid-move; ordering is the same one the console uses.
UPDATE campaigns c
   SET workspace_id = w.id
  FROM workspaces w
 WHERE c.workspace_id IS NULL AND w.tenant_id = c.account_id AND w.is_default;

UPDATE campaigns c
   SET workspace_id = (
        SELECT w.id FROM workspaces w
         WHERE w.tenant_id = c.account_id
         ORDER BY w.is_default DESC, w.created_at ASC
         LIMIT 1)
 WHERE c.workspace_id IS NULL;

DO $$
BEGIN
    ALTER TABLE campaigns ADD CONSTRAINT campaigns_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE RESTRICT;
EXCEPTION
    WHEN duplicate_object THEN NULL;
END $$;

CREATE INDEX IF NOT EXISTS idx_campaigns_workspace ON campaigns (workspace_id);

-- Every existing campaign keeps the link it already has: its slug was the public segment.
UPDATE campaigns SET path = slug WHERE path IS NULL OR btrim(path) = '';
ALTER TABLE campaigns ALTER COLUMN path SET NOT NULL;

-- The uniqueness guard is PER WORKSPACE (bus 4885, CEO's duplicate guardrail). The earlier
-- account-wide index is superseded: it would have stopped a second workspace on the same account
-- from owning the same path, which the model now allows.
DROP INDEX IF EXISTS campaigns_account_path_uidx;
CREATE UNIQUE INDEX IF NOT EXISTS campaigns_workspace_path_uidx
    ON campaigns (workspace_id, lower(path)) WHERE workspace_id IS NOT NULL;

-- ── 4. A custom domain serves ONE workspace ───────────────────────────────────────────────────
ALTER TABLE custom_domains ADD COLUMN IF NOT EXISTS workspace_id uuid;

UPDATE custom_domains d
   SET workspace_id = COALESCE(
        (SELECT w.id FROM workspaces w
          WHERE w.tenant_id = d.tenant_id AND w.is_default
          ORDER BY w.created_at ASC LIMIT 1),
        (SELECT w.id FROM workspaces w
          WHERE w.tenant_id = d.tenant_id
          ORDER BY w.created_at ASC LIMIT 1))
 WHERE d.workspace_id IS NULL;

DO $$
BEGIN
    ALTER TABLE custom_domains ADD CONSTRAINT custom_domains_workspace_id_fkey
        FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE SET NULL;
EXCEPTION
    WHEN duplicate_object THEN NULL;
END $$;

-- ── 5. The operator grant for a reserved name ────────────────────────────────────────────────
-- `demo` stays unclaimable by customers and is held by SwiftSoftware's own workspace. On a fresh
-- install there is no such account yet, so this inserts nothing — the app grants it on first boot
-- of the seeded operator account.
INSERT INTO reserved_label_grants (label, workspace_id, granted_by)
SELECT 'demo', w.id, 'migration:zzzzzzzz_is48'
  FROM workspaces w
  JOIN accounts a ON a.id = w.tenant_id
 WHERE (lower(a.email) = 'swiftsoftware143@yahoo.com' OR lower(a.name) LIKE '%swiftsoftware%')
   AND NOT EXISTS (SELECT 1 FROM reserved_label_grants g WHERE g.label = 'demo')
   AND NOT EXISTS (SELECT 1 FROM workspaces x WHERE lower(x.subdomain) = 'demo')
 ORDER BY w.is_default DESC, w.created_at ASC
 LIMIT 1
ON CONFLICT (label) DO NOTHING;

UPDATE workspaces w
   SET subdomain = 'demo'
  FROM reserved_label_grants g
 WHERE g.workspace_id = w.id
   AND g.label = 'demo'
   AND w.subdomain IS DISTINCT FROM 'demo'
   AND NOT EXISTS (SELECT 1 FROM workspaces x WHERE lower(x.subdomain) = 'demo' AND x.id <> w.id);
