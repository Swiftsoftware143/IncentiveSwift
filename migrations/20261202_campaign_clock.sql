-- 20261202_campaign_clock.sql — campaign start/end clock + the ledger that stops a trigger repeating.
--
-- WHY: the three lifecycle emails a viral campaign needs (midpoint boost, 24-hour last chance,
-- wrap-up) had nothing to fire against. `campaigns` carried no start or end date at all, so the
-- audit's #1 gap was structural, not cosmetic: there was no clock.
--
-- The ledger is a UNIQUE (campaign_id, trigger) row rather than a "sent" flag on the campaign:
-- a campaign has three independent triggers, each must fire exactly once, and a flag per trigger
-- would need a column per trigger forever. One row per firing is also the audit trail an operator
-- can read ("did the last-chance mail go out, and when?").

ALTER TABLE campaigns ADD COLUMN IF NOT EXISTS starts_at timestamptz;
ALTER TABLE campaigns ADD COLUMN IF NOT EXISTS ends_at   timestamptz;

CREATE TABLE IF NOT EXISTS campaign_email_fires (
    campaign_id uuid        NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    trigger     text        NOT NULL,
    fired_at    timestamptz NOT NULL DEFAULT now(),
    sent_count  integer     NOT NULL DEFAULT 0,
    PRIMARY KEY (campaign_id, trigger)
);

CREATE INDEX IF NOT EXISTS campaign_email_fires_fired_idx ON campaign_email_fires (fired_at);

-- Default copy for the three triggers. Inserted only when the name is absent, so an operator's own
-- edit is never overwritten by a later deploy. Every placeholder used here is bound by
-- src/email.rs::bind_app_fields or by the clock itself.
INSERT INTO email_templates (id, template_type, name, subject, body, is_default, created_at, updated_at)
SELECT gen_random_uuid(), 'campaign_midpoint_boost', 'Campaign Midpoint Boost',
       '{{campaign_name}} is halfway there — still in it?',
       'Hi {{first_name}},' || chr(10) || chr(10) ||
       '{{campaign_name}} is halfway through. You are on {{total_entries}} points so far.' || chr(10) ||
       'Bring a friend with your link and climb the board: {{share_link}}' || chr(10) || chr(10) ||
       '— {{brand_name}}',
       true, now(), now()
WHERE NOT EXISTS (SELECT 1 FROM email_templates WHERE name = 'Campaign Midpoint Boost');

INSERT INTO email_templates (id, template_type, name, subject, body, is_default, created_at, updated_at)
SELECT gen_random_uuid(), 'campaign_last_chance', 'Campaign 24-Hour Last Chance',
       'Last chance — {{campaign_name}} closes in 24 hours',
       'Hi {{first_name}},' || chr(10) || chr(10) ||
       '{{campaign_name}} closes in 24 hours. Your current standing: {{total_entries}} points.' || chr(10) ||
       'One more share could change where you finish: {{share_link}}' || chr(10) || chr(10) ||
       '— {{brand_name}}',
       true, now(), now()
WHERE NOT EXISTS (SELECT 1 FROM email_templates WHERE name = 'Campaign 24-Hour Last Chance');

INSERT INTO email_templates (id, template_type, name, subject, body, is_default, created_at, updated_at)
SELECT gen_random_uuid(), 'campaign_wrap_up', 'Campaign Wrap-Up',
       '{{campaign_name}} has a winner',
       'Hi {{first_name}},' || chr(10) || chr(10) ||
       '{{campaign_name}} has closed and the winner has been drawn. Thank you for taking part — you finished on {{total_entries}} points.' || chr(10) ||
       '{{consolation_code}}' || chr(10) || chr(10) ||
       '— {{brand_name}}',
       true, now(), now()
WHERE NOT EXISTS (SELECT 1 FROM email_templates WHERE name = 'Campaign Wrap-Up');

-- The one generic template a per-campaign email is queued as: the clock (and, next, the entry door)
-- renders the TENANT's subject and body into these two vars, so their edit is what gets mailed.
INSERT INTO email_templates (id, template_type, name, subject, body, is_default, created_at, updated_at)
SELECT gen_random_uuid(), 'campaign_custom', 'Campaign custom (per-campaign copy)', '{{subject}}', '{{body}}', true, now(), now()
WHERE NOT EXISTS (SELECT 1 FROM email_templates WHERE template_type = 'campaign_custom');
