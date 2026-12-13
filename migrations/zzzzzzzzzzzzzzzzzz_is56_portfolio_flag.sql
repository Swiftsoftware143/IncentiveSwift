-- accounts.is_portfolio — a stored flag naming the accounts whose Marketing Boost reward
-- delivery is allowed (portfolio accounts). The reward bank refuses a marketing-boost
-- delivery_kind for any account whose flag is false, at create, at edit and at send.
-- Default false; the owner's portfolio accounts are set true here, matched by LOWER(email).

ALTER TABLE accounts
  ADD COLUMN IF NOT EXISTS is_portfolio boolean NOT NULL DEFAULT false;

UPDATE accounts
   SET is_portfolio = true,
       updated_at = now()
 WHERE LOWER(email) IN (
       'swiftsoftware143@yahoo.com',
       'swiftimpactsolutions@gmail.com',
       'giraudycapital@yahoo.com',
       'bvpp143@gmail.com',
       'davidjgiraudy@gmail.com'
   );
