-- is68 — reward images, per-reward-type terms, and customer-facing FAQs (additive).
--
-- A) REWARD IMAGE: one optional image per bank reward, bytes in the database exactly like
--    `tenant_logos` / `user_avatars` (this container binds only its release binary + migrations, so
--    a file written at run time would not survive a restart). The reward carries no image column of
--    its own — the presence of a `reward_images` row IS the flag, so the reads stay a LEFT JOIN.
-- B) TERMS: one row per reward TYPE (hotel_savings_card | dining_voucher | vacation_incentive).
--    All customer-facing copy is data, editable in the console without a deploy, and contains NO
--    provider name ("Marketing Boost" never appears). The fulfiler names are RedeemVacations and
--    Dining Advantage, exactly as the owner's own copy names them.
-- C) FAQ: customer-facing questions and answers per reward type, shown under the terms.
--
-- Every statement is idempotent (CREATE TABLE IF NOT EXISTS / ON CONFLICT DO NOTHING / guarded
-- INSERT) because this app's filename runner re-runs a file whose ledger row could not be written.

-- ── A) Reward images ────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS reward_images (
    reward_id     uuid         PRIMARY KEY REFERENCES rewards(id) ON DELETE CASCADE,
    content_type  varchar(100) NOT NULL,
    bytes         bytea        NOT NULL,
    updated_at    timestamptz  NOT NULL DEFAULT NOW()
);

-- ── B) Terms per reward type ────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS reward_terms (
    reward_type              text PRIMARY KEY,
    title                    text NOT NULL DEFAULT '',
    short_block              text NOT NULL DEFAULT '',
    fee_line                 text NOT NULL DEFAULT '',
    fee_amount               text NOT NULL DEFAULT '',
    full_terms               text NOT NULL DEFAULT '',
    acknowledgement          text NOT NULL DEFAULT '',
    requires_acknowledgement boolean NOT NULL DEFAULT false,
    is_active                boolean NOT NULL DEFAULT true,
    updated_at               timestamptz NOT NULL DEFAULT NOW()
);

-- ── C) FAQs ─────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS reward_faqs (
    id           bigserial PRIMARY KEY,
    reward_type  text NOT NULL REFERENCES reward_terms(reward_type) ON DELETE CASCADE,
    question     text NOT NULL,
    answer       text NOT NULL,
    sort_order   int  NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS reward_faqs_type_order_idx ON reward_faqs (reward_type, sort_order, id);

-- ── Seed: vacation incentive terms (RedeemVacations, the fulfiler) ─────────────────────────────
INSERT INTO reward_terms (reward_type, title, short_block, fee_line, fee_amount, full_terms, acknowledgement, requires_acknowledgement) VALUES (
  'vacation_incentive',
  'Vacation Incentive Terms',
  $short$There are NO timeshare presentations required to use this vacation incentive. Simply activate online by prepaying the hotel taxes and fees associated with your destination, then log in and search for your preferred participating resort or hotel and travel dates.$short$,
  $fee$Check the box ONLY if you wish to pay the activation fee for your client which covers the Government Taxes and/or booking fees. (Note: Resort fees at check in may still apply in some hotel destinations)$fee$,
  'Taxes and Fees: $167.08',
  $terms$RedeemVacations.com Terms and Conditions

There are NO timeshare presentations required to use this vacation incentive or any other hoops you will need to jump to redeem. Simply activate online by prepaying the hotel taxes and fees associated with the destination. After activation, login online and search for your preferred participating resort/hotel and preferred travel dates.

The expiration date on this incentive pertains only to the redemption or activation of this incentive and not actual travel. You must activate this incentive within 7 days of receiving it. Travel can be completed within 18 months after activation. This incentive cannot be combined with any other hotel stay or promotional vacation offer. This incentive cannot be used in conjunction with another similar or same promotional offer.

GROUP travel is NOT allowed. Only one incentive per household and resort/hotel is allowed. RedeemVacations.com will only honor one incentive per family, friends, acquaintances or known groups traveling on the same, similar and/or adjoining arrival and departure dates. Unfortunately, only 1 party among friends, family, acquaintances or known groups can use the complimentary vacation incentive for the same or overlapping travel dates. Otherwise, there are additional costs associated with group travel.

The room types available with this incentive are for a maximum of 2 adults and at least 1 occupant must be over the age of 21. The incentive is designed for couples or singles and up to 2 adults in one room, some properties however may allow for up to 2 additional children up to the age of 12 in the same room based on room type, and bed configurations. When adding children to your search you are likely to see fewer hotel choices.

This incentive will be considered void if bartered or purchased by the recipient. The incentive is valid for a reservation request offering Resort/Hotel Accommodations in your choice of destinations provided by RedeemVacations.com.

Your cost to activate and redeem this incentive and book the reservation includes our recovery fees, local government taxes, and tourism fees which vary by destination. The main reservation holder must also have a Major credit or a bank debit card with a Visa or Mastercard or American Express logo, plus a valid government-issued ID to check-in.

The recipient of this incentive will receive luxury hotel accommodation room rate free of charge, which retail is valued at up to $350 US per night, however recipient is responsible for all other expenses including but not limited to: airfare, transfers, food & beverages, gratuities, resort fees if applicable and any other personal or miscellaneous expenses. (Resort fees are now commonplace in hotels around the world however not always applicable. For example in Orlando FL they run from $5.00 to $13.00 per night, In Las Vegas resort fees run from $16.00 to $38 per night Paid directly to the resort. If applicable the resort fees will be disclosed when choosing a hotel and preferred travel dates. Resort fees cover items like WiFi Internet Access, Local Calls, & Resort amenities).

All reservations require a minimum of 30 days advance notice to book. Reservations are based on availability and will not be available during major holidays or resort special events. Check-in is available 7 days a week. Weekends may have a small additional surcharge.

We proudly offer a 100% Satisfaction Guarantee on all vacation certificate activations. If the recipient wishes to cancel within 60 days of activation, we will provide a full refund or allow them to switch destinations. After 60 days, the incentive is final and non-refundable. The recipient will have 18 months from the date of activation to travel. Once travel dates are confirmed, the booking is final: No changes will be allowed. Cancellations or no-shows after confirmation will result in forfeiture of the activation fee. These incentives use deeply discounted promotional inventory provided by our resort partners. Because of that, flexibility is limited after travel dates are secured.

The user must reside at least 100 miles or 160 kilometers away from the destination resort of choice or choose a different resort offer from the available destination options.

This incentive has no cash surrender value, void if discontinued and where prohibited by law. The terms of this offer are subject to change without notice. RedeemVacations.com reserves the right to offer other hotels with equal or similar value with incentive holder approval if required due to availability.

The Hotel bed configuration/room type is subject to availability upon check-in. (unless a room upgrade was pre-selected and paid for)

Do not rely upon representations other than what is printed on this incentive.

If you have been awarded more than one vacation incentive you are only allowed to redeem 1 incentive every 12 months per household. The travel incentive destination can only be redeemed once per household lifetime.

To redeem simply activate the incentive online and then search online at redeemvacations.com for the destination of choice and participating resort/hotels and travel dates.$terms$,
  'I acknowledge that group travel is not permitted and I am not knowingly inviting multiple persons to travel together through vacation incentives.',
  true
) ON CONFLICT (reward_type) DO NOTHING;

-- ── Seed: dining voucher terms (Dining Advantage, the fulfiler) ────────────────────────────────
INSERT INTO reward_terms (reward_type, title, short_block, fee_line, fee_amount, full_terms, acknowledgement, requires_acknowledgement) VALUES (
  'dining_voucher',
  'Dining Voucher Terms',
  $short$Dining Advantage gives you discounts on dining across the USA and Canada — over 100,000 offers, up to 50% off. Your certificate is sent on behalf of the company that awarded it to you.$short$,
  $fee$Activation fee: $9.50 per $100 in dining vouchers, paid by you (or prepaid by the business that gave you the certificate).$fee$,
  '$9.50 per $100 in dining vouchers',
  $terms$About Dining Advantage vouchers

Dining Advantage vouchers give you discounts on dining across the USA and Canada — over 100,000 offers, up to 50% off.

Activation fee: $9.50 per $100 in dining vouchers. The fee is paid by the end user, or prepaid by the business that issued the certificate.

How to use your voucher:
- Browse offers by ZIP code at diningadvantage.com
- Activate your code at diningguru.com
- Rules of use: diningadvantage.com/pages/terms-of-use

Your certificate is sent on behalf of the company that awarded it to you.$terms$,
  '',
  false
) ON CONFLICT (reward_type) DO NOTHING;

-- ── Seed: hotel savings card terms (placeholder — the owner fills the real text in the console) ─
INSERT INTO reward_terms (reward_type, title, short_block, fee_line, fee_amount, full_terms, acknowledgement, requires_acknowledgement) VALUES (
  'hotel_savings_card',
  'Hotel Savings Card Terms',
  $short$There is no activation fee for the Hotel Savings Card.$short$,
  '',
  '',
  $terms$Terms for the Hotel Savings Card are being finalised and will appear here. (Placeholder — the owner can edit this text from the console without a deploy.)$terms$,
  '',
  false
) ON CONFLICT (reward_type) DO NOTHING;

-- ── Claim record on a delivery (the travel acknowledgement tick) ────────────────────────────────
-- A vacation-incentive claim refuses until the claimant ticks the acknowledgement; the tick and the
-- optional activation-fee opt-in are recorded on the SAME reward_deliveries row that was minted at
-- win time, so the win history stays in one place and a repeat claim answers the first one.
ALTER TABLE reward_deliveries ADD COLUMN IF NOT EXISTS acknowledged_at timestamptz;
ALTER TABLE reward_deliveries ADD COLUMN IF NOT EXISTS activation_fee_opted boolean NOT NULL DEFAULT false;

-- ── Seed: hotel savings card FAQs (cleaned of provider chrome) ─────────────────────────────────
INSERT INTO reward_faqs (reward_type, question, answer, sort_order)
SELECT * FROM (VALUES
  ('hotel_savings_card', 'What is the Hotel Savings Card?', $a$The Hotel Savings Cards are powered by BookVipPlus.com. Your customer will be issued Hotel "Cash Credits" which are an innovative sales and marketing incentive that offer "instant gratification" in the form of a Real Cash Savings reward that can be used within BookVipPlus.com's members-only network. The Hotel Savings Card provides "Cash Credits" which can be used as partial payment on over 1,000,000 hotels and resorts worldwide.$a$, 1),
  ('hotel_savings_card', 'What are Hotel Cash Credits?', $a$Hotel Savings Card "Cash Credits" are a cash currency that serve as a form of payment that allow users to buy down the cost of their hotel or resort bookings. Your customer can use the cash credits at over 1,000,000 hotels and resorts worldwide including name brands like Hilton, Marriott, Ritz Carlton, Holiday Inn, Hyatt, Hampton, Ramada, Four Seasons, Starwood and many more. Also available on BookVipPlus: car rentals from all the major brands like Avis, Alamo, Budget, Dollar, Enterprise, National, Thrifty and more, all at high volume travel agency wholesale rates with zero mark up, plus thousands of attractions and destination activities at cost with no mark up.$a$, 2),
  ('hotel_savings_card', 'How do I use my savings code?', $a$Activate your travel savings code to create an account. Search 1,000,000 properties around the world. Savings are displayed with each search result. Results with the greatest savings are displayed first. Place your reservation and the amount that you save will be deducted from your Savings Bank Balance.$a$, 3),
  ('hotel_savings_card', 'Do I have to use my savings code on one reservation?', $a$No. The travel savings program is flexible and permits you to use your entire Savings Bank Balance on a single or multiple reservations until your Savings Bank Balance is empty. The amount that you may apply to each reservation is determined by the parameters of your search and the savings available through the hotels and resorts that you choose.$a$, 4),
  ('hotel_savings_card', 'Can I use the entire amount of my savings towards my reservation?', $a$Yes, if the amount of savings for the selected hotel or resort is equal to the amount of your Savings Bank Balance, the entire amount will be applied to your reservation automatically. If all the cash credits could not be used on one reservation, you will have a balance available for your next booking.$a$, 5),
  ('hotel_savings_card', 'Can I combine multiple codes for additional savings?', $a$No, you are only eligible for one savings card per user account.$a$, 6),
  ('hotel_savings_card', 'Is there a minimum stay required?', $a$No. There is no minimum stay required. You can stay for a minimum of 1 night or the maximum nights allowed for that hotel.$a$, 7),
  ('hotel_savings_card', 'What hotels and resorts are available in the savings program?', $a$With over 1,000,000 properties available through the savings program, you will find familiar brands and hotels around the world.$a$, 8),
  ('hotel_savings_card', 'Can I change or cancel my reservation? Is my reservation refundable?', $a$Reservations booked on the website cannot be changed or modified once booked, but may be cancelled per the terms and conditions. Cancellation policies will vary depending on the hotel or resort you selected. Cancelled reservations may incur a cancellation fee.$a$, 9),
  ('hotel_savings_card', 'Can I give my savings code to a friend or family member?', $a$Yes. A non-activated savings code is fully transferable. Once activated, a savings code cannot be transferred and personal information cannot be changed. The person activating the savings code must be the person traveling or using the service.$a$, 10)
) AS seed(reward_type, question, answer, sort_order)
WHERE NOT EXISTS (SELECT 1 FROM reward_faqs WHERE reward_type = 'hotel_savings_card');

-- ── Seed: vacation incentive FAQs (cleaned of provider chrome and business-only questions) ─────
INSERT INTO reward_faqs (reward_type, question, answer, sort_order)
SELECT * FROM (VALUES
  ('vacation_incentive', 'What is the refund policy?', $a$We proudly offer a 100% Satisfaction Guarantee on all vacation certificate activations. If the recipient wishes to cancel within 60 days of activation, we will provide a full refund or allow them to switch destinations. After 60 days, the incentive is final and non-refundable. The recipient will have 18 months from the date of activation to travel. Once travel dates are confirmed, the booking is final: no changes will be allowed. Cancellations or no-shows after confirmation will result in forfeiture of the activation fee. These incentives use deeply discounted promotional inventory provided by our resort partners, so flexibility is limited after travel dates are secured.$a$, 1),
  ('vacation_incentive', 'Do the incentives have an expiration date?', $a$Yes. A digital incentive is assigned an expiration date 7 days out from the date it was sent. The expiration date shown on the digital incentive pertains only to the actual activation of the incentive. After your customer activates a vacation incentive, they will have 18 months to travel. To activate, the guest simply pays the daily taxes and fees that correspond to the incentive online. Currently the activation must be paid in US dollars.$a$, 2),
  ('vacation_incentive', 'Do my customers have to set their reservations and travel by the expiration date printed on the incentive?', $a$No. The expiration date pertains to activation of the vacation incentive only. Once your customer activates by paying the taxes and fees, they will then have at least 18 months to travel.$a$, 3),
  ('vacation_incentive', 'Why is there a 7-day expiration date on the incentives?', $a$The business model works best when the customer activates right away, otherwise most will forget they even received it. During this 7-day period, reminder emails or SMS text messages are sent to remind them to activate. The redemption rate is the highest in the industry because the 7-day expiration date provides a sense of urgency to activate and use it. It also protects the business in the event contracts change with the participating properties and travel companies, so discontinued incentives are not left in circulation.$a$, 4),
  ('vacation_incentive', 'Do you use my email or info for any other purpose?', $a$No, there is no other marketing to your incentive recipient. Up to 3 email reminders are sent during the first 7 days prior to the incentive expiration to remind them to activate. If they activate, they have become a customer and further communication may be needed concerning the reservation, or reminders to book dates or consider upgrades.$a$, 5),
  ('vacation_incentive', 'How do I redeem the incentive?', $a$You may activate the incentive online by paying the resort taxes and fees per night. Once you activate within 7 days of receiving the digital incentive, you will have 18 months to choose travel dates. You will get an email receipt and links to redeemvacations.com to search for dates and choose from participating hotels based on availability. The process is all online.$a$, 6),
  ('vacation_incentive', 'How many incentives can I activate?', $a$You can activate a Complimentary Hotel Stay incentive once a year maximum — one vacation incentive every twelve months from previous travel. You also cannot redeem the same destination or specific hotel or hotel chain more than once. These incentives are meant to generate new business, not for personal use or giving vacations to the same people repeatedly.$a$, 7),
  ('vacation_incentive', 'Do I get to choose the hotel?', $a$Yes, each destination may have as many as 50 participating hotels. Based on the dates selected, up to 3 different hotels are showcased for you to choose from based on availability. The properties that participate release their unoccupied inventory just 30 days ahead of time, so a minimum of 30 days advance notice is required to book dates. Weekdays versus weekends, and avoiding major holidays, gives the best hotel options and availability.$a$, 8),
  ('vacation_incentive', 'Do I get to choose which destination?', $a$Yes and no, depending on how the promotion is set up. Many promotions are based on a preselected destination. Once a destination is selected and activated it is no longer changeable except under acts of God or force majeure.$a$, 9),
  ('vacation_incentive', 'Can I book before the required 30-day advance notice?', $a$No for the complimentary vacation incentives. Customers must book with a minimum of 30 days advance notice prior to preferred or selected check-in dates. The properties release their unoccupied inventory daily 30 days out, so there is no way around this.$a$, 10),
  ('vacation_incentive', 'What are the taxes and fees, and what are they based on?', $a$The taxes and fees are based on a few factors, including but not limited to local tourism and bed taxes, value-added tax, sales tax based on the full rack rate of the accommodations, maid service fees, zone surcharges, travel agency fees, and federal, state, local, or municipal taxes. Most average only about $30 US per night.$a$, 11),
  ('vacation_incentive', 'Are there any other fees or expenses for my trip?', $a$The recipient receives 4 days 3 nights luxury hotel accommodation room rate free of charge, valued at up to $250 per night in the US and up to $350 per night at many international destinations. The recipient is responsible for all other expenses including but not limited to airfare, transfers, food and beverages, gratuities, resort fees if applicable, and any other personal or miscellaneous expenses. Resort fees, where they apply, are disclosed when the end user chooses travel dates and property.$a$, 12),
  ('vacation_incentive', 'Can I travel with my children?', $a$Yes. The incentive is designed for couples or singles with up to 2 adults in a room; some properties may allow up to 2 additional children up to the age of 12 in the same room based on room type and bed configurations. Cities like Orlando, Las Vegas and the properties in Mexico are the best options for 2 adults and up to 2 children under 12. Adding children to your search is likely to show fewer hotel choices. Only one incentive will be honored per household or friends and relatives traveling together.$a$, 13),
  ('vacation_incentive', 'Can we get together and book several rooms?', $a$No. These vacation incentives cannot be used for groups of more than 1 room. The hotels honor only one package per family, friends, acquaintances, or known groups traveling on the same, similar, and/or adjoining arrival and departure dates. There are additional costs associated with group travel, and they are not available during conventions or other special events.$a$, 14),
  ('vacation_incentive', 'Are the resorts in Mexico all inclusive?', $a$No. The resorts offered for the incentive are not all-inclusive. The recipient is responsible for all expenses including but not limited to airfare, transfers, food, gratuities, and any other miscellaneous expenses. This incentive cannot be combined with any other promotional vacation offer.$a$, 15),
  ('vacation_incentive', 'Are flights included?', $a$No. Flights are not included. The recipient is responsible for all expenses including but not limited to airfare, transfers, food, gratuities, and any other miscellaneous expenses. This incentive cannot be combined with any other promotional vacation offer.$a$, 16),
  ('vacation_incentive', 'Why do I have to be a certain age and have a credit or debit card?', $a$At least 1 person in the party must be over the age of 21 for all the resorts, and a passport is required to travel overseas. You must also have a major credit or bank debit card with a Visa or Mastercard logo plus a valid government-issued ID to check in. Incentive users must also reside at least 100 miles or 160 kilometers away from the participating resort.$a$, 17)
) AS seed(reward_type, question, answer, sort_order)
WHERE NOT EXISTS (SELECT 1 FROM reward_faqs WHERE reward_type = 'vacation_incentive');
