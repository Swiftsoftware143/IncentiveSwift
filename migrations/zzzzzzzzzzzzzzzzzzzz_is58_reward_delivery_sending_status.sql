-- Fix the outbox worker's claim step.
--
-- `rewards::delivery::claim_and_send` atomically claims a queued job with
-- `UPDATE reward_deliveries SET status = 'sending'`, then moves it to 'sent' or back to
-- 'queued'/'failed'. is55's `reward_deliveries_status_check` never admitted the transient
-- 'sending' state, so every claim failed the constraint and no reward delivery (email, webhook,
-- claim link, or Marketing Boost) could ever be processed. Add the missing status — additive:
-- the existing seven stay valid, and 'sending' is only ever written by the claim step.

ALTER TABLE public.reward_deliveries
    DROP CONSTRAINT IF EXISTS reward_deliveries_status_check;
ALTER TABLE public.reward_deliveries
    ADD CONSTRAINT reward_deliveries_status_check
        CHECK (status IN ('awaiting_approval', 'queued', 'sending', 'sent', 'failed',
                          'suppressed', 'denied', 'out_of_stock'));
