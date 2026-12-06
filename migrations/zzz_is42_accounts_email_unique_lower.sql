-- One email = one account (kanban t_07261e69).
--
-- WHAT WAS WRONG: `accounts` carried only `accounts_email_key` — a UNIQUE CONSTRAINT on `email`
-- as stored, which is CASE SENSITIVE. Every login and every duplicate pre-check in this app
-- resolves an account with `WHERE lower(email) = $1` (`account_mint::mint_account`,
-- `auth_handler::login`, the profile/email-change arms, the tag door, CoreSwift portfolio sync),
-- so the database's uniqueness key and the app's own resolution key were different keys:
-- signing up `Bob@Example.com` and later `bob@example.com` created TWO accounts that then could
-- not tell each other apart at sign-in. Measured before this file shipped: 0 such twins in the
-- live table (9 rows), i.e. the index lands clean today and only prevents the future ones.
--
-- THIS INDEX is the backstop, not the door: each door still refuses with a sentence. The index is
-- what makes the refusal airtight under a race (two concurrent signups for one address both pass
-- the SELECT pre-check; the winner commits, the loser hits this index and is answered with the
-- same sentence instead of a 500).
--
-- NO SILENT FAILURE: a plain `CREATE UNIQUE INDEX` over existing twins aborts the boot with a bare
-- "Key (lower(email))=(...) is duplicated", which names a value but not the rows an operator must
-- merge or retire. The DO block below refuses FIRST with every duplicated address and its account
-- ids, so the failure message is the work order. Nothing is deleted or merged here — retiring a
-- customer account is David's call, named per row.
DO $$
DECLARE
    dupes text;
BEGIN
    SELECT string_agg(lower_email || ' (account ids: ' || ids || ')', '; ')
      INTO dupes
      FROM (
            SELECT lower(email) AS lower_email,
                   string_agg(id::text, ', ' ORDER BY created_at) AS ids
              FROM accounts
             GROUP BY lower(email)
            HAVING count(*) > 1
           ) d;
    IF dupes IS NOT NULL THEN
        RAISE EXCEPTION 'accounts: case-insensitive duplicate emails exist — one email must be one account before this index can land: %', dupes;
    END IF;
END $$;

CREATE UNIQUE INDEX IF NOT EXISTS accounts_email_lower_key ON accounts (lower(email));
