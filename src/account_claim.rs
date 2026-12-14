//! ONE way in for a newly-created account (David's rule, 2026-12-14; bus seq 5597).
//!
//! Sign-up NEVER sets a password on the spot and NEVER emails a password. Every door that mints
//! an account (public signup, the FunnelSwift tag door, affiliate provisioning, the portfolio-sync
//! push, the checkout webhook, the operator's resend-credentials action) creates it with a random
//! password nobody is told, records `accounts.email_verified_at = NULL`, and mails a SINGLE-USE
//! "set your password" link through the functions here:
//!
//!   * the token lives in `password_resets` as its SHA-256 digest — the raw value is only in the
//!     mail, so a database read can never replay a link;
//!   * it works ONCE: `POST /api/v1/auth/reset-password` spends it (`used = true, used_at = now()`)
//!     and writes the customer's chosen hash in the same request;
//!   * it expires (7 days for an account claim; 1 hour for a forgot-password reset);
//!   * minting a new one retires any older live one, so exactly one claim link is live at a time;
//!   * spending it stamps `accounts.email_verified_at` — the ONLY thing that lets `login` accept
//!     the account. No link, no password, no account access.

use sqlx::PgPool;
use uuid::Uuid;

/// How long an account-claim link stays live.
pub const CLAIM_TTL_DAYS: i64 = 7;

/// The ONE template every claim mail renders. Seeded as DATA (migration is63) so the operator can
/// edit the copy in the Email panel without a deploy.
pub const CLAIM_TEMPLATE: &str = "account_claim";

/// The public link a claim mail carries (and an operator can hand over when no mail can leave).
pub fn claim_link(token: &str) -> String {
    format!("{}/reset-password?token={}", crate::email::APP_URL, token)
}

/// Mint the account's single-use setup token and return the RAW value. The row stores only the
/// digest; any still-unused link for this account is retired first.
pub async fn mint_token(pool: &PgPool, account_id: Uuid) -> Result<String, sqlx::Error> {
    let token = Uuid::new_v4().to_string();
    let expires_at = chrono::Utc::now() + chrono::Duration::days(CLAIM_TTL_DAYS);

    sqlx::query(
        "UPDATE password_resets SET used = true, used_at = now() \
          WHERE account_id = $1 AND used = false",
    )
    .bind(account_id)
    .execute(pool)
    .await?;

    sqlx::query("INSERT INTO password_resets (account_id, token, expires_at) VALUES ($1, $2, $3)")
        .bind(account_id)
        .bind(crate::security::reset_token::hash(&token))
        .bind(expires_at)
        .execute(pool)
        .await?;

    Ok(token)
}

/// Mail the claim link for a token `mint_token` already produced. Returns whether the mail was
/// accepted by the provider. `false` covers both "the address is undeliverable" (the app withholds
/// the send on purpose and records why in the Email panel) and a send failure; the account and the
/// token exist either way.
///
/// Decided BEFORE the attempt: a deliberately-withheld message reports `Ok(())`, so reading the
/// flag afterwards would claim a mail left that never did.
pub async fn mail_claim(
    pool: &PgPool,
    account_id: Uuid,
    email: &str,
    name: &str,
    token: &str,
) -> bool {
    let withheld = crate::email::recipient_is_undeliverable(email);
    match crate::email::send_claim_email(pool, account_id, email, name, token).await {
        Ok(()) if withheld => {
            tracing::info!(
                event = "account_claim_withheld",
                %account_id,
                "claim mail withheld: the address can never receive mail"
            );
            false
        }
        Ok(()) => true,
        Err(e) => {
            tracing::error!(
                event = "account_claim_failed",
                %account_id,
                error = %e,
                "claim mail failed — the account exists and its claim link is live in password_resets"
            );
            false
        }
    }
}

/// Mint a claim token AND mail it — the whole way in, in one call. Returns whether the mail left.
pub async fn mint_and_mail(pool: &PgPool, account_id: Uuid, email: &str, name: &str) -> bool {
    match mint_token(pool, account_id).await {
        Ok(token) => mail_claim(pool, account_id, email, name, &token).await,
        Err(e) => {
            tracing::error!(
                %account_id,
                error = ?e,
                "claim token could not be written — the account exists but no claim mail can be sent"
            );
            false
        }
    }
}
