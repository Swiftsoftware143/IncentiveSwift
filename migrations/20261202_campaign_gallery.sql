-- 20261202_campaign_gallery.sql — skill-based contests: a public gallery where people vote.
--
-- WHY (David 2026-12-02, "everything but captcha"): the app could draw a random winner (raffle) but
-- had NO way to run a judged contest — no gallery, no votes, no ranking. A sweepstakes platform that
-- cannot run "best photo / best entry" is half a platform.
--
-- DATA, NOT CODE: whether a campaign's gallery is open, and how many votes one voter may cast, are
-- rows an operator edits.

CREATE TABLE IF NOT EXISTS campaign_gallery_settings (
    campaign_id     uuid PRIMARY KEY REFERENCES campaigns(id) ON DELETE CASCADE,
    enabled         boolean NOT NULL DEFAULT false,
    votes_per_voter integer NOT NULL DEFAULT 1,   -- 0 = unlimited (button-mashing contests)
    updated_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS campaign_gallery_votes (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    campaign_id uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    entry_id    uuid NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    -- A stable, non-personal key for one voter: sha256(lower(email)) when we have one, else the
    -- client IP. Stored hashed so the vote table is not a second address book.
    voter_key   text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS campaign_gallery_votes_entry_idx ON campaign_gallery_votes (entry_id);
CREATE INDEX IF NOT EXISTS campaign_gallery_votes_voter_idx ON campaign_gallery_votes (campaign_id, voter_key);
