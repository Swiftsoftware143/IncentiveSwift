-- Workspace usernames are PATH SEGMENTS now (David, 2027-01-01): go.incentiveswift.com/<username>/...
-- A rename keeps the OLD username here, so an old link (the previous subdomain, or a previous
-- folder) can be moved to the current address in one hop (subdomains::username_for_old_label).
CREATE TABLE IF NOT EXISTS workspace_username_history (
    label        text PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    tenant_id    uuid NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_workspace_username_history_workspace
    ON workspace_username_history (workspace_id);
