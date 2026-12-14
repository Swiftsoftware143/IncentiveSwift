-- zzzzzzzzzzzzzzzzzzzzzzzzz_is62_affiliate_claim_token.sql — the way in for a provisioned account
-- (kanban t_6637b55f; contract /opt/swift/docs/affiliate-target-side-contract-20261211.md §5-§6).
--
-- WHY A TOKEN, NOT A PASSWORD
--   The provisioning receiver used to mint an account on the free tier and mail the generated
--   password in the `welcome_credentials` template. The affiliate contract is explicit: the mail
--   carries a SINGLE-USE SETUP TOKEN and never a password, so a forwarded or archived message can
--   never sign anybody in. The account is minted with a random password that nobody is ever told
--   and is known to no mailbox; the claim link is the only way in, and it is consumed by the same
--   transaction that writes the chosen password hash.
--
-- ONE TOKEN TABLE
--   `password_resets` is this app's one invite/reset token table (bumped to hold the SHA-256 digest
--   at rest by `zz_reset_tokens_hashed.sql`). The receiver reuses it rather than inventing a second
--   one, so a claim link and a reset link are retired by the same code and can never both be live.
--
-- WHAT THIS MIGRATION ADDS
--   1. `password_resets.used_at` — the table had `used boolean` and NO timestamp, so there was no
--      record of WHEN a link was spent. A single-use credential needs that record (support asks
--      "was it used, and when"). Additive: every existing row keeps `used_at = NULL`.
--   2. The claim mail template, seeded as DATA so the operator can edit the copy in the Email
--      panel without a deploy (nothing hard coded).

ALTER TABLE password_resets
    ADD COLUMN IF NOT EXISTS used_at TIMESTAMPTZ;

COMMENT ON COLUMN password_resets.used_at IS
    'When the link was spent (used = true). NULL on a live or simply-expired row.';


INSERT INTO email_templates (template_type, name, subject, body, html_body, is_default)
SELECT
    'affiliate_account_claim',
    'Affiliate account claim',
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
     WHERE template_type = 'affiliate_account_claim' AND aid IS NULL
);
