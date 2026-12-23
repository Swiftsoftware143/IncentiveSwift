-- is78_hotel_savings_card_terms_faqs.sql  (kanban t_7ce3f969)
-- The Hotel Savings Card's "Full terms" was a seeded placeholder ("being finalised") and its FAQ
-- named a brand that is not one of the two agreed consumer names ("BookVipPlus.com").
--
-- SOURCE OF THE TERMS: the Hotel Savings Card Terms of Use Policy published for the card's
-- savings website (savings.bookvipplus.com/TermsOfUse, the copy its resellers publish verbatim).
-- The text below is that policy with the brand renamed to the agreed consumer name BookVIP.com
-- and the savings-site address replaced by "the BookVIP.com savings website" so the page prints
-- no URL that does not exist. Nothing else is added: no invented fees, no invented exclusions.
--
-- FEE LINE: the provider policy and FAQ describe activation as entering the code from the
-- welcome email and list no activation fee anywhere, so the seeded line "There is no activation
-- fee for the Hotel Savings Card." matches the provider copy; it now also fills fee_line, which
-- was empty.
--
-- Idempotent: the full_terms arm only fires while the row still holds the placeholder, and the
-- FAQ arm is a no-op once the brand is renamed, so a re-run (or a fresh install that ran is68
-- first) lands on the same text and an owner edit in the console is never overwritten.

UPDATE public.reward_terms
   SET full_terms = $terms$Hotel Savings Card Terms of Use Policy

The Hotel Savings Card provides “Cash Credits” which can be used as partial payment on over 1,000,000 hotels and resorts worldwide, or on rental cars and attractions.

Your BookVIP.com code provides you specific dollar amounts of savings off the retail pricing for hotels and other travel products and services (the “Products”) offered on the BookVIP.com savings website (the “Website”). You must activate it by entering the code provided in your welcome email to use your savings dollars. Using your savings dollars, you agree to abide by this Terms of Use policy (“Policy”). This Policy, which is also posted on the Website, may change from time to time. You also agree to abide by the posted terms and conditions for each Product offered on the Website (“Product Terms”). Product Terms may also appear on your purchase confirmations. Product Terms vary and are subject to change by Product providers.

HOW IT WORKS:
- Follow the directions on your card or welcome email to activate your savings code. The face value of your code will be deposited into your account (“Savings Bank”).
- The dollar amount of savings off retail pricing is displayed on the Website with each Product offered (“Savings”). Savings are subject to change without notice. Only the Savings posted at the time a reservation is booked and paid for will be honoured.
- When making a reservation on the Website, you will see the retail price reduced by the Savings. You will pay the reduced price displayed to complete your reservation.
- After you book and pay for your reservation, the dollar amount of the savings will be deducted from your Savings Bank. The dollars remaining in your Savings Bank can be used for other reservations until your Savings Bank balance is zero.
- Once a reservation is booked and paid for, it cannot be changed or modified, but it may be cancelled if permitted under the Product Terms. Cancelled reservations may incur a cancellation fee. Any Savings used for the cancelled reservation cannot be re-deposited into your Savings Bank.
- You can continue to use your Savings Bank to reduce the retail cost of reservations until your Savings Bank has been used leaving a zero balance or the expiration of your code(s) amount, whichever occurs first.
- For Customer Service regarding savings dollars or booked reservations, please log in to the Website and click on “View Reservations” located in the “My Account” section, or use the form on the “Contact Us” page.

GENERAL TERMS:
- Customers must be 18 years of age or older to register a code and use the Website.
- You are responsible for paying for any costs not included in the product price, such as government taxes and fees imposed by providers. You are also responsible for any expenses you incur while using the Products you purchased on the Website and for purchases made outside the Website, including but not limited to transportation, meals, gratuities, telephone calls, room service, and incidentals.
- Savings codes have no value except when used by this Policy. Savings codes are not gifted certificates, nor credit nor debit cards, or prepaid vacation vouchers.
- Savings codes have no cash surrender value, credit value, or other implied value.
- Savings codes will not be replaced if lost, stolen, damaged, or expired.
- You can give your savings code to friends or family before activation, but once activated, only the person on the account can use the savings.
- Any suspected or actual abuse of the Policy or Product Terms may result in the immediate deactivation of Customer's savings passport(s) and savings bank without warning or notice, cancellation of any purchased Products, chargeback to Customers for charges incurred by BookVIP.com or its suppliers due to Customer's abuse.
- You who make use of the savings codes and the Products agree to indemnify and hold harmless BookVIP.com, its owners, affiliates, agents, contractors, assignees, and designees, from any claims, liability, and responsibility for damages, expenses, inconvenience, dissatisfaction, injury, accident, death or damage to any persons or property whatsoever, arising from or related to the use of the savings codes or Products. BookVIP.com makes no warranty of any kind concerning the Products offered by the provider. BookVIP.com shall not be liable or responsible for delays or cancellations due to weather or mechanical breakdowns, war, acts of God, or any other matters beyond its reasonable control. BookVIP.com assumes no responsibility for any verbal or written representation about savings codes by any distributor, or a third party other than what is expressly written in the Policy and Product Terms. If any conflict arises between this Policy and the Policy posted on the Website, the Website shall take precedence.
- Offer not valid where prohibited or restricted.$terms$,
       fee_line = CASE WHEN btrim(fee_line) = '' THEN 'There is no activation fee for the Hotel Savings Card.' ELSE fee_line END,
       updated_at = NOW()
 WHERE reward_type = 'hotel_savings_card'
   AND (btrim(full_terms) = '' OR full_terms ILIKE '%Placeholder%');

-- The hotel FAQ named "BookVipPlus.com" (Q1 and Q2) instead of the agreed consumer name
-- BookVIP.com. One text-level rename over the whole FAQ document keeps the JSON intact and is a
-- no-op once applied.
UPDATE public.reward_terms
   SET faqs = replace(replace(faqs::text, 'BookVipPlus.com', 'BookVIP.com'), 'BookVipPlus', 'BookVIP.com')::jsonb,
       updated_at = NOW()
 WHERE reward_type = 'hotel_savings_card'
   AND faqs::text LIKE '%BookVipPlus%';
