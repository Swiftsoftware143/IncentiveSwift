-- is79 — every reward carries its own fee/taxes number (kanban t_47a884af).
--
-- is70 (owner 2026-12-15) put the RULE in the terms text and the EXACT amount on the reward row
-- (`rewards.fee_amount`). The field shipped, but nothing ever filled it: all 16 live bank rows
-- read NULL, so a customer claiming a dining voucher saw "an activation fee applies, based on the
-- voucher value" and no amount anywhere.
--
-- THE NUMBERS (the provider's own published copy):
--   Dining voucher — the activation fee is $9.50 per $100 of voucher value, so it tracks the
--   voucher: $25 -> $2.38 (the exact half-cent rounded to the cent), $50 -> $4.75, $100 -> $9.50,
--   $200 -> $19.00. Paid by the recipient, or prepaid by the business that gave the certificate.
--   Hotel Savings Card — the provider's Terms of Use and FAQ describe activation as entering the
--   code from the welcome email and list no activation fee: $0.00.
--   Vacation Incentive — each destination has its own taxes-and-fees price that the provider sets
--   at activation (no standard vacation reward exists in the bank), so the terms say exactly that
--   in words and name no figure (is70: no dollar figure baked into the terms).
--
-- `reward_fee_defaults` is the seed table `seed_standard` reads when it creates a new portfolio
-- account's eight standard rewards — so a fresh install or a newly-connected account starts with
-- the numbers too, instead of copying them into Rust source. It is platform data (no tenant
-- column) and is classified as a global in scripts/arch/gen-tenant-isolation-sql.py.
--
-- Idempotent: CREATE IF NOT EXISTS, INSERT ... ON CONFLICT DO NOTHING, and every backfill only
-- fills a blank or a text that does not already carry the sentence, so an owner edit in the
-- console is never overwritten and a re-run lands on the same state.

CREATE TABLE IF NOT EXISTS public.reward_fee_defaults (
    reward_name text PRIMARY KEY,
    fee_amount  text NOT NULL,
    updated_at  timestamptz NOT NULL DEFAULT now()
);
COMMENT ON TABLE public.reward_fee_defaults IS
    'Seed fee_amount for the eight standard rewards (kanban t_47a884af). Platform data, no tenant. Read by seed_standard; an existing reward row is never rewritten.';

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'app_incentiveswift') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON public.reward_fee_defaults TO app_incentiveswift;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'mcp_reader') THEN
        GRANT SELECT ON public.reward_fee_defaults TO mcp_reader;
    END IF;
END $$;

INSERT INTO public.tenant_exempt_tables (table_name, reason)
VALUES ('reward_fee_defaults', 'platform fee schedule for the eight standard rewards, read by seed_standard only; no owner column, no customer rows')
ON CONFLICT (table_name) DO UPDATE SET reason = EXCLUDED.reason;

INSERT INTO public.reward_fee_defaults (reward_name, fee_amount) VALUES
    ('Hotel Savings Card — $100', '$0.00'),
    ('Hotel Savings Card — $200', '$0.00'),
    ('Hotel Savings Card — $300', '$0.00'),
    ('Hotel Savings Card — $500', '$0.00'),
    ('Dining Voucher — $25',      '$2.38'),
    ('Dining Voucher — $50',      '$4.75'),
    ('Dining Voucher — $100',     '$9.50'),
    ('Dining Voucher — $200',     '$19.00')
ON CONFLICT (reward_name) DO NOTHING;

-- Backfill the banks that already exist: only rows still blank, matched on the standard reward
-- name (case-insensitive) and the Marketing Boost delivery kind.
UPDATE public.rewards r
   SET fee_amount = d.fee_amount,
       updated_at = NOW()
  FROM public.reward_fee_defaults d
 WHERE r.fee_amount IS NULL
   AND r.delivery_kind = 'marketing_boost'
   AND lower(r.name) = lower(d.reward_name);

-- Vacation Incentive: state plainly in the terms that the exact amount is the provider's, set at
-- activation per destination — the same rule the provider publishes. Words only, no figure.
UPDATE public.reward_terms
   SET fee_line = fee_line || ' The exact amount is set by the provider at activation, varies by destination and length of stay, and is shown to you before activation is completed.',
       updated_at = NOW()
 WHERE reward_type = 'vacation_incentive'
   AND fee_line NOT LIKE '%set by the provider at activation%';

UPDATE public.reward_terms
   SET full_terms = replace(full_terms,
           'which vary by destination.',
           'which vary by destination. The exact amount is set by the provider at activation, varies by destination and length of stay, and is shown to you before activation is completed.'),
       updated_at = NOW()
 WHERE reward_type = 'vacation_incentive'
   AND full_terms LIKE '%which vary by destination.%'
   AND full_terms NOT LIKE '%set by the provider at activation%';

-- Dining vouchers: the type-level terms point the reader at the number the reward row carries
-- (per-reward data, is70), so the Terms page is never a dead end.
UPDATE public.reward_terms
   SET full_terms = replace(full_terms,
           'An activation fee applies, based on the voucher value.',
           'An activation fee applies, based on the voucher value. The exact activation fee for your voucher is shown on the reward.'),
       updated_at = NOW()
 WHERE reward_type = 'dining_voucher'
   AND full_terms LIKE '%An activation fee applies, based on the voucher value.%'
   AND full_terms NOT LIKE '%exact activation fee for your voucher%';
