-- WHERE A DEAD LINK GOES (David, 2026-12-11, kanban t_a3b25c31).
--
-- A workspace address must never answer "not found": a printed QR code, a poster or an old
-- campaign link that no longer resolves belongs to a business that still exists. The workspace
-- therefore carries ONE optional destination, chosen when it is created and editable afterwards:
--
--   redirect_url set   -> a bad address on this workspace sends the visitor there
--   redirect_url blank -> the visitor goes to https://incentiveswift.com/ (the marketing site)
--
-- The column is additive and nullable: every existing workspace is valid with no redirect, and a
-- fresh install boots with the column present and no rows. The app normalises what a customer
-- types (a bare domain becomes https://<domain>) before it is stored; the database only refuses a
-- value that could not be a web address at all.
--
-- Sorts after zzzzzzzz_is48_workspace_addresses.sql (the workspace row must exist first); the
-- migration runner applies files in filename order, one implicit transaction per file.

ALTER TABLE workspaces ADD COLUMN IF NOT EXISTS redirect_url text;

DO $$
BEGIN
    ALTER TABLE workspaces ADD CONSTRAINT workspaces_redirect_url_shape
        CHECK (redirect_url IS NULL OR (
            redirect_url = btrim(redirect_url)
            AND redirect_url ~ '^https?://[^[:space:]]+$'
        ));
EXCEPTION
    WHEN duplicate_object THEN NULL;
END $$;
