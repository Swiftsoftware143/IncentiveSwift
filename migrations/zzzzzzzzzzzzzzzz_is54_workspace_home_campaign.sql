-- WORKSPACE HOME CAMPAIGN — what a visitor sees at the BARE workspace address (kanban t_eb21abda,
-- David 2026-12-12).
--
-- WHY A SEPARATE COLUMN: `workspaces.redirect_url` had two jobs at once — it answered the bare root
-- AND every dead/expired campaign link. David split them: the bare address gets its own picker
-- ("Home page"), and Redirect URL keeps exactly one job (where a broken link lands). One field, one
-- meaning, so neither setting can silently overwrite the other.
--
-- ON DELETE SET NULL: deleting a campaign must never leave a workspace pointing at a row that no
-- longer exists; the root then falls back to the marketing page, which is the same answer it gives
-- for a paused campaign. A raw FK cascade would be wrong (deleting a CAMPAIGN must not delete a
-- WORKSPACE).
--
-- BACKFILL (no data loss, no guessing): an owner who had already pointed their bare address at one
-- of their OWN campaign pages — the only way to configure it before this column existed — gets that
-- campaign as the home campaign. `redirect_url` is left untouched: it still answers dead links, which
-- is what those owners had configured. Any other redirect (an external site) stays a pure dead-link
-- destination and the root reverts to the marketing page, exactly as David's rule states.
ALTER TABLE workspaces
    ADD COLUMN IF NOT EXISTS home_campaign_id uuid REFERENCES campaigns(id) ON DELETE SET NULL;

CREATE INDEX IF NOT EXISTS workspaces_home_campaign_idx ON workspaces (home_campaign_id);

UPDATE workspaces w
   SET home_campaign_id = c.id
  FROM campaigns c
 WHERE w.home_campaign_id IS NULL
   AND c.workspace_id = w.id
   AND c.status = 'active'
   AND coalesce(w.redirect_url, '') <> ''
   AND regexp_replace(lower(w.redirect_url), '^https?://[^/]+/?', '')
       IN (
            lower(c.path),
            'q/' || lower(c.path),
            'play/' || lower(c.path),
            'gallery/' || lower(c.path)
       );
