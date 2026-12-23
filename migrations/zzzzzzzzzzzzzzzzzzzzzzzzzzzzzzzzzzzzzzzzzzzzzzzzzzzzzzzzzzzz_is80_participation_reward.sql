-- is80 — an automatic PARTICIPATION reward for a judged photo contest (kanban t_5952bfee).
--
-- WHY (David, 2026-12-23): the contest operator had one manual door — give a bank reward to a
-- winner by hand (t_3d47ac22) — and nothing paid a participant automatically. David's rule, kept
-- PER CONTEST because other operators run their contests differently:
--
--   1. every participant who submits a photo AND gives a name + email gets a reward just for
--      taking part — once per participant per contest;
--   2. the reward is the one ASSIGNED to that contest (a per-contest picker), falling back to the
--      reward bank's lowest-value active reward when none is picked;
--   3. one switch per contest turns automatic participation rewards on or off;
--   4. a submission without an email still counts — it just pays nothing automatically;
--   5. the grand prize is still given BY HAND from the ranked tally;
--   6. the bank's own stock cap and an optional per-contest cap are both respected: when either is
--      empty the attempt is recorded `out_of_stock` and shown, never silently dropped.
--
-- Nothing here is hard-coded: every value lives on the contest's own settings row. The three new
-- columns are additive (an existing row keeps `participation_reward_enabled = false`), so a contest
-- that was open before this migration behaves exactly as it did.
--
-- Idempotent: ADD COLUMN IF NOT EXISTS, and the FK / CHECK are created only when absent.

ALTER TABLE public.campaign_gallery_settings
    ADD COLUMN IF NOT EXISTS participation_reward_enabled boolean NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS participation_reward_id uuid,
    ADD COLUMN IF NOT EXISTS participation_reward_cap integer;

COMMENT ON COLUMN public.campaign_gallery_settings.participation_reward_enabled IS
    'Automatic participation reward switch (kanban t_5952bfee): ON = a participant who enters with a photo, name and email is sent the assigned reward once per contest.';
COMMENT ON COLUMN public.campaign_gallery_settings.participation_reward_id IS
    'The reward handed to each participant (rewards.id in the same account). NULL falls back to the reward bank''s lowest-value active reward.';
COMMENT ON COLUMN public.campaign_gallery_settings.participation_reward_cap IS
    'How many participants this contest may reward: NULL = no per-contest limit (the bank stock still applies), 0 = automatic payouts paused for this contest.';

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
         WHERE conname = 'campaign_gallery_settings_participation_reward_fkey'
           AND conrelid = 'public.campaign_gallery_settings'::regclass
    ) THEN
        ALTER TABLE public.campaign_gallery_settings
            ADD CONSTRAINT campaign_gallery_settings_participation_reward_fkey
            FOREIGN KEY (participation_reward_id) REFERENCES public.rewards(id) ON DELETE SET NULL;
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
         WHERE conname = 'campaign_gallery_settings_participation_cap_check'
           AND conrelid = 'public.campaign_gallery_settings'::regclass
    ) THEN
        ALTER TABLE public.campaign_gallery_settings
            ADD CONSTRAINT campaign_gallery_settings_participation_cap_check
            CHECK (participation_reward_cap IS NULL OR participation_reward_cap >= 0);
    END IF;
END $$;
