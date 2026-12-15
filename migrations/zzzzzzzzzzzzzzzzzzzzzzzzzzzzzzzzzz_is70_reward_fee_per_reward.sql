-- is70 — fees are PER-REWARD data, never a constant (owner 2026-12-15).
--
-- Each travel incentive has its own taxes-and-fees price, and the dining activation fee varies by
-- voucher value. So the exact amount lives on the reward row (`rewards.fee_amount`, nullable,
-- editable in the rewards editor), and the terms text explains the RULE in words only — no dollar
-- figure is ever baked into the terms or into code. is68's seed already carries the rule in words;
-- this file adds the per-reward field that carries each reward's own exact number.

ALTER TABLE rewards ADD COLUMN IF NOT EXISTS fee_amount text;
