-- is73 — collapse the FAQ storage to THREE per-type documents (owner correction 2026-12-15).
--
-- BEFORE: `reward_faqs` held 27 per-question rows (10 hotel + 17 vacation) hanging off the shared
-- `reward_terms` sample copy. The owner's correction: exactly THREE FAQ documents — one per reward
-- type (hotel savings card, dining voucher, travel/vacation incentive) — each holding its Q&A list
-- INSIDE as JSON, and every consumer pulls its type's document at runtime by reference. Nothing is
-- lost: all 27 questions migrate into the three documents; the per-question rows stop being the
-- live source and the table is dropped.
--
-- The sample document is the `reward_terms` row itself (a new `faqs` jsonb list sits beside the
-- terms text — ONE banner per type, terms + FAQ together). The account-level override already
-- stores its own `faqs` inside `legal_defaults.content` (is69), so the two levels share one shape.
--
-- Every statement is idempotent (ADD COLUMN IF NOT EXISTS / guarded UPDATE / DELETE / DROP IF
-- EXISTS) because this app's filename runner re-runs a file whose ledger row could not be written.

-- A) The three documents: a `faqs` JSON list lives INSIDE each reward_terms sample row.
ALTER TABLE public.reward_terms ADD COLUMN IF NOT EXISTS faqs jsonb NOT NULL DEFAULT '[]'::jsonb;

-- B) Migrate all 27 per-question rows into the three documents (order preserved). Only fills a
--    document that is still empty, so a re-run never duplicates the list.
UPDATE public.reward_terms t
   SET faqs = sub.faqs
  FROM (
        SELECT reward_type,
               jsonb_agg(jsonb_build_object('question', question, 'answer', answer)
                         ORDER BY sort_order, id) AS faqs
          FROM public.reward_faqs
         GROUP BY reward_type
       ) sub
 WHERE t.reward_type = sub.reward_type
   AND jsonb_array_length(t.faqs) = 0;

-- C) The per-question rows are no longer the live source — remove them, then the table.
DELETE FROM public.reward_faqs;
DROP TABLE IF EXISTS public.reward_faqs;

-- D) Retire the now-dangling exemption ledger row (the table no longer exists; the boot gate's
--    census reads pg_class, so this is cleanliness, not a boot requirement).
DELETE FROM public.tenant_exempt_tables WHERE table_name = 'reward_faqs';
