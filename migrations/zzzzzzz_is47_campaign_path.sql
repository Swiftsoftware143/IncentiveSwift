-- The campaign PATH is the identity (David, 2026-12-09 / bus 4885, 4884).
--
-- A campaign is reached as /play/<path> on whatever address its workspace currently owns. The
-- path is stored; the host is never stored, so adding a personal domain later changes only the
-- pointer and every shared link keeps working.
--
-- Before this file the only segment available was `slug`, which carries a random suffix and is
-- UNIQUE across the whole platform — two workspaces could not both own /campaign1, and there was no
-- column an operator could edit. `path` is that editable segment, and the unique index below is the
-- guard: two campaigns in ONE account may never share a path. Two different accounts may, because
-- each plays on its own address and the Host resolves the tenant first.
--
-- The refusal itself (409 + a sentence naming the existing campaign) lives in
-- src/campaign_path.rs and is enforced on the create and update doors; this index is the backstop
-- that makes the rule true under concurrency.
ALTER TABLE campaigns ADD COLUMN IF NOT EXISTS path text;

-- Every existing campaign keeps the link it already has: its slug was the public segment.
UPDATE campaigns SET path = slug WHERE path IS NULL OR btrim(path) = '';

ALTER TABLE campaigns ALTER COLUMN path SET NOT NULL;

-- Case-insensitive on purpose: paths are stored lower-cased by the app, and the index still holds
-- if a hand-written row arrives with different casing. The name is what the handler's 23505 arm
-- matches on.
CREATE UNIQUE INDEX IF NOT EXISTS campaigns_account_path_uidx
    ON campaigns (account_id, lower(path));
