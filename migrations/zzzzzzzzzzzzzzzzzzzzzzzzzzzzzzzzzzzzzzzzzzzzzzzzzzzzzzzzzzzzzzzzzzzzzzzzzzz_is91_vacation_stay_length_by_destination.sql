-- is91: vacation-incentive FAQ stay length is per destination, not a blanket "4 days 3 nights".
--
-- Official Redeem Vacations inventory (kanban t_e46b735d, David 2026-12-25): Las Vegas, NV (id 41)
-- and Nashville, TN (id 5355) are 4 days / 3 nights; Barcelona, Spain (id 27) is 5 days / 4 nights.
-- The seeded FAQ answer said every stay was 4 days / 3 nights, which is wrong for the Barcelona
-- stay, and it is served to customers on the public reward-terms page (GET /legal).
--
-- Guarded: only the seeded sentence is rewritten, so an admin's own edit is never clobbered and a
-- replay is a no-op.
UPDATE public.reward_terms
   SET faqs = (
     SELECT jsonb_agg(
       CASE
         WHEN f->>'question' = 'Are there any other fees or expenses for my trip?'
              AND f->>'answer' ILIKE '%The recipient receives 4 days 3 nights luxury hotel accommodation%'
           THEN jsonb_set(f, '{answer}', to_jsonb($ans$The length of the complimentary hotel stay depends on the destination shown on your incentive: 4 days / 3 nights for Las Vegas, NV and Nashville, TN, and 5 days / 4 nights for Barcelona, Spain. The accommodation room rate is free of charge, valued at up to $250 per night in the US and up to $350 per night at many international destinations. The recipient is responsible for all other expenses including but not limited to airfare, transfers, food and beverages, gratuities, resort fees if applicable, and any other personal or miscellaneous expenses. Resort fees, where they apply, are disclosed when the end user chooses travel dates and property.$ans$::text))
         ELSE f
       END
       ORDER BY ord
     )
     FROM jsonb_array_elements(faqs) WITH ORDINALITY AS t(f, ord)
   ),
   updated_at = now()
 WHERE reward_type = 'vacation_incentive'
   AND is_active = true
   AND faqs::text ILIKE '%The recipient receives 4 days 3 nights luxury hotel accommodation%';
