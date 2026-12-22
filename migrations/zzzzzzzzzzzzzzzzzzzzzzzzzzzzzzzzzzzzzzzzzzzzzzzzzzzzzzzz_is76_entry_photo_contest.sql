-- is76_entry_photo_contest.sql — a judged contest can now be a PHOTO contest (kanban t_db284739).
--
-- WHY: the gallery arm (is72 / 20261202_campaign_gallery.sql) listed entries, counted votes and
-- ranked them, but an entry had NOWHERE to carry a picture: `entries` had no image column and no
-- upload path, so a "best photo" contest could not exist. This is the missing half.
--
-- THE PHOTO lives in Cloudflare R2 under the account's own bucket prefix
-- (`incentiveswift/<account_id>/contest-<photo_id>.<ext>`) — the same rule as the media bank
-- (is75) — so these columns are a POINTER to the object (key, type, size, caption), never bytes.
--
-- MODERATION: an entry with a photo is uploaded by a member of the public, so it is NOT public
-- until an operator approves it. `moderation_status` defaults to 'approved' so every existing
-- entry (and every non-photo entry) keeps behaving exactly as it did; a photo entry is written
-- 'pending' and only becomes visible in the gallery / votable once approved. A rejection carries
-- the operator's reason so the decision is explainable.

ALTER TABLE entries
    ADD COLUMN IF NOT EXISTS photo_r2_key       text,
    ADD COLUMN IF NOT EXISTS photo_content_type varchar(100),
    ADD COLUMN IF NOT EXISTS photo_byte_size    integer,
    ADD COLUMN IF NOT EXISTS photo_alt          text NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS moderation_status  text NOT NULL DEFAULT 'approved',
    ADD COLUMN IF NOT EXISTS moderation_reason  text,
    ADD COLUMN IF NOT EXISTS moderated_at       timestamptz;

DO $$
BEGIN
    ALTER TABLE entries ADD CONSTRAINT entries_moderation_status_check
        CHECK (moderation_status IN ('approved', 'pending', 'rejected'));
EXCEPTION WHEN duplicate_object THEN
    NULL;
END $$;

-- A photo key must sit under the owning account's bucket prefix. The account is the campaign's
-- account, so the rule is enforced in one trigger below (a CHECK cannot read another table).
CREATE OR REPLACE FUNCTION isw_entry_photo_key_owned() RETURNS trigger AS $$
DECLARE
    acct uuid;
BEGIN
    IF NEW.photo_r2_key IS NULL THEN
        RETURN NEW;
    END IF;
    SELECT account_id INTO acct FROM campaigns WHERE id = NEW.campaign_id;
    IF acct IS NOT NULL
       AND NEW.photo_r2_key NOT LIKE ('incentiveswift/' || acct::text || '/%') THEN
        RAISE EXCEPTION 'entries.photo_r2_key must sit under incentiveswift/%/', acct;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS set_entry_photo_key_prefix ON entries;
CREATE TRIGGER set_entry_photo_key_prefix
    BEFORE INSERT OR UPDATE OF photo_r2_key ON entries
    FOR EACH ROW EXECUTE FUNCTION isw_entry_photo_key_owned();

CREATE INDEX IF NOT EXISTS entries_campaign_moderation_idx
    ON entries (campaign_id, moderation_status);
