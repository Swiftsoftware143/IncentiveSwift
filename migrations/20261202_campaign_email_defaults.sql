-- 20261202_campaign_email_defaults.sql — the six lifecycle emails' DEFAULT COPY, in the database.
--
-- WHY (David 2026-12-02): "nothing is hard coded". The copy a campaign is seeded with must be data a
-- platform admin can edit, not Rust string literals. Until this table the defaults lived in
-- src/campaign_emails.rs, so changing a sentence meant a rebuild and a deploy.
--
-- SHAPE
--   * One row per (family, trigger). `family` is the MECHANIC FAMILY, not the mechanic: a spin wheel,
--     a scratch card, a mystery box and a raffle all say "your entry"; a quiz, personality test,
--     calculator, score reveal and long-form qualifier all say "your result". Those are the sentences
--     that actually differ, and they are what a new campaign copies at creation.
--   * Seeding a campaign COPIES these rows into `campaign_email_templates`; a tenant's later edit is
--     their own row and is never touched by a change here.
--   * Idempotent: re-running only inserts a (family, trigger) that is absent.

CREATE TABLE IF NOT EXISTS campaign_email_defaults (
    family           text        NOT NULL,
    trigger_event    text        NOT NULL,
    name             text        NOT NULL,
    subject_template text        NOT NULL,
    body_template    text        NOT NULL,
    is_active        boolean     NOT NULL DEFAULT true,
    updated_at       timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (family, trigger_event)
);

INSERT INTO campaign_email_defaults (family, trigger_event, name, subject_template, body_template)
VALUES
-- ---- prize family: spin / scratch / mystery / raffle / countdown ----
('prize','entry_confirmation','1 · Entry confirmation & share','You''re entered — {{campaign_name}}',
 'Hi {{first_name}},'||chr(10)||chr(10)||'You are in! Your entry for {{campaign_name}} is confirmed.'||chr(10)||'Share your link — every friend who joins earns you more: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('prize','referral_milestone','2 · Referral milestone','{{referral_count}} friend(s) joined through you',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{referral_count}} friend(s) joined {{campaign_name}} through your link — you now hold {{total_entries}} points.'||chr(10)||'Keep it going: {{referral_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('prize','midpoint_boost','3 · Halfway boost','{{campaign_name}} is halfway there',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} is halfway through and your name is still in the draw.'||chr(10)||'More entries means more chances: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('prize','last_chance','4 · 24-hour last chance','Last chance — {{campaign_name}} closes in 24 hours',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} closes in 24 hours. You are on {{total_entries}} points.'||chr(10)||'One last share: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('prize','winner_notification','5 · Winner notification','You won — {{campaign_name}}',
 'Hi {{first_name}},'||chr(10)||chr(10)||'You won {{prize_name}} in {{campaign_name}}!'||chr(10)||'Claim it by {{winner_claim_deadline}} or we redraw.'||chr(10)||'Your code: {{reward_code}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('prize','wrap_up','6 · Wrap-up (non-winners)','{{campaign_name}} has a winner',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} has closed and the prize has been claimed. Thank you for taking part — you finished on {{total_entries}} points.'||chr(10)||'Here is a thank-you code: {{consolation_code}}'||chr(10)||chr(10)||'— {{brand_name}}'),

-- ---- scored family: quiz / personality / calculator / score reveal / long-form ----
('scored','entry_confirmation','1 · Entry confirmation & share','Your result is in — {{campaign_name}}',
 'Hi {{first_name}},'||chr(10)||chr(10)||'Your result is in for {{campaign_name}}. You are on {{total_entries}} points.'||chr(10)||'Share your link — every friend who joins earns you more: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('scored','referral_milestone','2 · Referral milestone','{{referral_count}} friend(s) joined through you',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{referral_count}} friend(s) joined {{campaign_name}} through your link — you now hold {{total_entries}} points.'||chr(10)||'Keep it going: {{referral_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('scored','midpoint_boost','3 · Halfway boost','{{campaign_name}} is halfway there',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} is halfway through. You are on {{total_entries}} points.'||chr(10)||'One more share could move you up the board: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('scored','last_chance','4 · 24-hour last chance','Last chance — {{campaign_name}} closes in 24 hours',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} closes in 24 hours. You are on {{total_entries}} points.'||chr(10)||'One last share: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('scored','winner_notification','5 · Winner notification','You won — {{campaign_name}}',
 'Hi {{first_name}},'||chr(10)||chr(10)||'You finished top of {{campaign_name}} — {{prize_name}} is yours.'||chr(10)||'Claim it by {{winner_claim_deadline}} or we redraw.'||chr(10)||'Your code: {{reward_code}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('scored','wrap_up','6 · Wrap-up (non-winners)','{{campaign_name}} has a winner',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} has closed and the prize has been claimed. Thank you for taking part — you finished on {{total_entries}} points.'||chr(10)||'Here is a thank-you code: {{consolation_code}}'||chr(10)||chr(10)||'— {{brand_name}}'),

-- ---- vote family: poll ----
('vote','entry_confirmation','1 · Entry confirmation & share','Your vote is counted — {{campaign_name}}',
 'Hi {{first_name}},'||chr(10)||chr(10)||'Your vote is counted in {{campaign_name}}. Thank you for taking part.'||chr(10)||'Share your link — every friend who joins earns you more: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('vote','referral_milestone','2 · Referral milestone','{{referral_count}} friend(s) joined through you',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{referral_count}} friend(s) joined {{campaign_name}} through your link — you now hold {{total_entries}} points.'||chr(10)||'Keep it going: {{referral_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('vote','midpoint_boost','3 · Halfway boost','{{campaign_name}} is halfway there',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} is halfway through and your vote still counts.'||chr(10)||'Bring a friend into it: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('vote','last_chance','4 · 24-hour last chance','Last chance — {{campaign_name}} closes in 24 hours',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} closes in 24 hours. You are on {{total_entries}} points.'||chr(10)||'One last share: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('vote','winner_notification','5 · Winner notification','You won — {{campaign_name}}',
 'Hi {{first_name}},'||chr(10)||chr(10)||'Your side won {{campaign_name}} — {{prize_name}} is yours.'||chr(10)||'Claim it by {{winner_claim_deadline}}.'||chr(10)||chr(10)||'— {{brand_name}}'),
('vote','wrap_up','6 · Wrap-up (non-winners)','{{campaign_name}} has a winner',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} has closed and the prize has been claimed. Thank you for taking part — you finished on {{total_entries}} points.'||chr(10)||'Here is a thank-you code: {{consolation_code}}'||chr(10)||chr(10)||'— {{brand_name}}'),

-- ---- points family: loyalty / b2b loyalty ----
('points','entry_confirmation','1 · Entry confirmation & share','You''re in — {{campaign_name}}',
 'Hi {{first_name}},'||chr(10)||chr(10)||'You are in {{campaign_name}} with {{total_entries}} points.'||chr(10)||'Share your link — every friend who joins earns you more: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('points','referral_milestone','2 · Referral milestone','{{referral_count}} friend(s) joined through you',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{referral_count}} friend(s) joined {{campaign_name}} through your link — you now hold {{total_entries}} points.'||chr(10)||'Keep it going: {{referral_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('points','midpoint_boost','3 · Halfway boost','{{campaign_name}} is halfway there',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} is halfway through. You hold {{total_entries}} points.'||chr(10)||'Share your link: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('points','last_chance','4 · 24-hour last chance','Last chance — {{campaign_name}} closes in 24 hours',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} closes in 24 hours. You are on {{total_entries}} points.'||chr(10)||'One last share: {{share_link}}'||chr(10)||chr(10)||'— {{brand_name}}'),
('points','winner_notification','5 · Winner notification','You won — {{campaign_name}}',
 'Hi {{first_name}},'||chr(10)||chr(10)||'You reached the top of {{campaign_name}} — {{prize_name}} is yours.'||chr(10)||'Claim it by {{winner_claim_deadline}}.'||chr(10)||chr(10)||'— {{brand_name}}'),
('points','wrap_up','6 · Wrap-up (non-winners)','{{campaign_name}} has a winner',
 'Hi {{first_name}},'||chr(10)||chr(10)||'{{campaign_name}} has closed and the prize has been claimed. Thank you for taking part — you finished on {{total_entries}} points.'||chr(10)||'Here is a thank-you code: {{consolation_code}}'||chr(10)||chr(10)||'— {{brand_name}}')
ON CONFLICT (family, trigger_event) DO NOTHING;
