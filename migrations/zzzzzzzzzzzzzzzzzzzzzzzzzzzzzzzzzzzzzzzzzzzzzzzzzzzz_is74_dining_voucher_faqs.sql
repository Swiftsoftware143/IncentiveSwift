-- is74 — seed the dining voucher FAQ document (owner copy 2026-12-15, "Restaurant Certificates FAQs").
--
-- The owner pasted the Restaurant Certificates FAQ copy (source: members.marketingboost.com
-- restaurant-certificates-faqs) for the third of the three per-type documents (is73). The hotel and
-- vacation documents were migrated from the old `reward_faqs` rows; the dining document was still
-- empty ([]). This file fills it with the cleaned Q&A list the owner's copy implies.
--
-- The customer-facing text must NEVER name the provider ("Marketing Boost" appears nowhere): the
-- fulfiler names are Dining Advantage and DiningGuru, exactly as the owner's copy names them. The
-- activation-fee figure ($9.50 per $100) is per-reward data (`rewards.fee_amount`) and is deliberately
-- NOT hard-coded here — the answer states the rule and points at the fee shown on the reward.
--
-- Idempotent: only fills a document that is still empty, so the filename runner re-running this file
-- (a ledger write that failed) never duplicates the list.

UPDATE public.reward_terms t
   SET faqs = sub.faqs
  FROM (
        SELECT 'dining_voucher'::text AS reward_type,
               jsonb_build_array(
                   jsonb_build_object(
                       'question', 'What is a restaurant certificate?',
                       'answer', $a$Restaurant certificates are powered by DiningGuru.com and Dining Advantage, which give you discounts on dining offers throughout the USA and Canada. Over 100,000 offers with discounts up to 50% off, all backed by the Entertainment group.$a$
                   ),
                   jsonb_build_object(
                       'question', 'What offers can I choose from?',
                       'answer', $a$You can choose from a broad selection of deals across all dining categories and cuisines — from local favorites to popular national brands.$a$
                   ),
                   jsonb_build_object(
                       'question', 'How is my certificate sent?',
                       'answer', $a$It is as easy as 1-2-3. The business simply enters your name and email, and the certificate is sent on behalf of that company's name.$a$
                   ),
                   jsonb_build_object(
                       'question', 'Is there an activation fee?',
                       'answer', $a$Yes. An activation fee applies to restaurant certificates, based on the voucher value. You can see the exact activation fee shown on the reward. The fee is paid by you, the end user, or it can be prepaid by the business that gave you the certificate.$a$
                   ),
                   jsonb_build_object(
                       'question', 'How do I see the offers in my area?',
                       'answer', $a$Visit diningadvantage.com and enter your ZIP code to see the offers available near you.$a$
                   ),
                   jsonb_build_object(
                       'question', 'How do I activate my certificate code?',
                       'answer', $a$To activate your certificate code, go to diningguru.com.$a$
                   ),
                   jsonb_build_object(
                       'question', 'Where can I find the rules of use?',
                       'answer', $a$The rules of use are at diningadvantage.com/pages/terms-of-use.$a$
                   )
               ) AS faqs
       ) sub
 WHERE t.reward_type = sub.reward_type
   AND jsonb_array_length(t.faqs) = 0;
