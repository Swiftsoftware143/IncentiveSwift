-- 20261202_campaign_rules.sql — official rules + eligibility, as DATA per campaign.
--
-- WHY (David 2026-12-02, "do everything but captcha"): a sweepstakes needs official rules, an
-- eligibility statement (age / location), and a "no purchase necessary" line. The app had a static
-- `rules.html` page and nothing per campaign, so every giveaway had to hand-write its own rules
-- outside the product. This table is the single source: the public rules page is GENERATED from it,
-- and the age ceiling is enforced on the capture doors.
--
-- Nothing here is hard coded: the text is per campaign and the operator edits it in the console.

CREATE TABLE IF NOT EXISTS campaign_rules (
    campaign_id        uuid PRIMARY KEY REFERENCES campaigns(id) ON DELETE CASCADE,
    brand_name         text NOT NULL DEFAULT '',
    prize_name         text NOT NULL DEFAULT '',
    prize_value_cents  bigint NOT NULL DEFAULT 0,
    eligibility_text   text NOT NULL DEFAULT '',
    min_age            integer NOT NULL DEFAULT 0,   -- 0 = no age gate
    no_purchase        boolean NOT NULL DEFAULT true,
    support_email      text NOT NULL DEFAULT '',
    updated_at         timestamptz NOT NULL DEFAULT now()
);
