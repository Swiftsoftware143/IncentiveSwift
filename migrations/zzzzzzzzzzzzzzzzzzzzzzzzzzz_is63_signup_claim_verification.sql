-- zzzzzzzzzzzzzzzzzzzzzzzzz_is63_signup_claim_verification.sql — ONE sign-up pattern for every
-- public app (David's rule, 2026-12-14; bus seq 5597): sign-up NEVER sets or emails a password.
--
-- WHY
--   The public signup used to mint a random password and EMAIL it in the welcome mail. David's
--   rule: signup collects name + email + workspace only, creates an UNVERIFIED account, and the
--   ONLY way in is a SINGLE-USE "set your password" link mailed to the address. No link, no
--   password, no account access. That is how the address is proved real. The same claim-link
--   flow the affiliate provisioning receiver already uses is now the one way in for every door
--   that creates an account (public signup, FunnelSwift tag door, affiliate provisioning,
--   portfolio-sync push, checkout webhook, operator resend-credentials).
--
-- WHAT THIS MIGRATION ADDS
--   1. `accounts.email_verified_at` — NULL until the address proves itself by spending a mailed
--      link. `POST /api/v1/auth/login` refuses an unverified account; `POST
--      /api/v1/auth/reset-password` stamps it in the same write that stores the chosen password.
--      Existing rows are grandfathered: every account that exists at migration time already had
--      a password the customer was told (or is a probe/machine account), so the backfill sets
--      `created_at`. New accounts start NULL.
--   2. The `account_claim` mail template, seeded as DATA so the operator can edit the copy in the
--      Email panel without a deploy (nothing hard coded).

ALTER TABLE accounts
    ADD COLUMN IF NOT EXISTS email_verified_at TIMESTAMPTZ;

COMMENT ON COLUMN accounts.email_verified_at IS
    'When the address was proved: a single-use link mailed to it was spent (POST /api/v1/auth/reset-password). NULL = unverified: login is refused.';

-- Grandfather every account that exists now. Additive: only fills NULLs, never overwrites.
UPDATE accounts
   SET email_verified_at = COALESCE(created_at, NOW())
 WHERE email_verified_at IS NULL;


INSERT INTO email_templates (template_type, name, subject, body, html_body, is_default)
SELECT
    'account_claim',
    'Account claim — set your password',
    'Set your {{app_name}} password',
    $tpl$Hi {{name}},

{{app_name}} has an account ready for you.

Choose your password here - the link works once and expires in 7 days:

{{login_url}}/reset-password?token={{token}}

If that link does not open the form, go to {{login_url}}/reset-password and paste this code:

{{token}}

You will never receive a password by email - this link is how you choose your own. If you did not expect this message you can ignore it: the account stays locked until the link is used.

- The {{app_name}} Team$tpl$,
    NULL,
    true
WHERE NOT EXISTS (
    SELECT 1 FROM email_templates
     WHERE template_type = 'account_claim' AND aid IS NULL
);
