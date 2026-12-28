//! Reward limits enforced in SOFTWARE (kanban t_f1196d2c).
//!
//! Owner decision 2026-12-23 (Muse relay, bus seq 7801):
//!
//! * ONE Hotel Savings Card per email address per 12 months IS enforced in software: a second card
//!   to the same address inside the window is refused and the answer says "already received".
//! * The other printed terms (7-day activation expiry, 18 months to travel, 30-day advance booking,
//!   100-mile radius, one per household) stay provider-enforced prose — the provider API answers
//!   only `{status, message}` (no card id, no expiry date to store) and no household data exists.
//!
//! SCOPE: the check is by EMAIL ADDRESS and spans the whole platform. `contacts` is a shared
//! identity pool (one human per email) and the provider issues the card to the person, so a second
//! card to the same address is refused even when the win lands in another account's campaign. The
//! lookup therefore runs in the SERVICE scope — inside a tenant request the connection-level policy
//! would filter `reward_deliveries` to the caller's own account and miss an earlier card.
//!
//! A delivery counts as "already received" when a card was issued or is on its way:
//! `awaiting_approval`, `queued`, `sending`, `sent`. A `failed` (never delivered), `denied` (owner
//! refused it), `out_of_stock` or `suppressed` attempt sent no card and does not block a later win.

use crate::db::scope::service_scope;
use crate::error::AppError;
use crate::state::AppState;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

/// Months a Hotel Savings Card blocks a second one for the same email address.
pub const HOTEL_CARD_WINDOW_MONTHS: i32 = 12;

/// The reward is a Hotel Savings Card — the same name-based classification the delivery arm uses
/// (`marketing_boost::classify` / `terms::reward_type_of`: "hotel" in the reward's name).
pub fn is_hotel_card(reward_name: &str) -> bool {
    super::terms::reward_type_of(reward_name) == Some(super::terms::REWARD_TYPE_HOTEL)
}

/// Serialise two issuers for the same email address (one transaction-scoped advisory lock keyed by
/// the address). Held until the transaction ends, so the second issuer's prior-card check always
/// sees the first one's committed row.
pub async fn lock_email(conn: &mut sqlx::PgConnection, email: &str) -> Result<(), AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended(lower($1), 0))")
        .bind(email.trim())
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The code of a Hotel Savings Card already issued to `email` inside the last 12 months, if any.
/// Runs in the service scope so a card issued by ANY account is seen (see the module note).
pub async fn prior_hotel_card(pool: &PgPool, email: &str) -> Result<Option<String>, AppError> {
    let email = email.trim();
    if email.is_empty() {
        return Ok(None);
    }
    let found = service_scope(async {
        sqlx::query_scalar::<_, String>(
            "SELECT d.code FROM reward_deliveries d JOIN rewards r ON r.id = d.reward_id \
              WHERE lower(d.recipient_email) = lower($1) \
                AND d.status IN ('awaiting_approval','queued','sending','sent') \
                AND lower(r.name) LIKE '%hotel%' \
                AND COALESCE(d.sent_at, d.created_at) > now() - interval '12 months' \
              ORDER BY COALESCE(d.sent_at, d.created_at) DESC LIMIT 1",
        )
        .bind(email)
        .fetch_optional(pool)
        .await
    })
    .await
    .map_err(AppError::from)?;
    Ok(found)
}

/// The customer/operator sentence for a refused second card. Names the rule and the date the
/// window frees (the earlier card's code is on the row, not needed here).
pub fn already_received_message(reward_name: &str, prior_code: &str) -> String {
    format!(
        "This email address already received a Hotel Savings Card in the last 12 months \
         (code {prior_code}) — only one card is allowed per email address every \
         {HOTEL_CARD_WINDOW_MONTHS} months. “{reward_name}” was not sent."
    )
}

/// Shared guard for the two reward_deliveries writers (`delivery::issue` and the points
/// redemption in `rewards::mod`): true when this reward is a hotel card and the recipient email
/// already holds one inside the window. The caller must already hold [`lock_email`] inside its
/// transaction when the answer is to be acted on.
pub async fn hotel_card_already_received(
    state: &AppState,
    reward_name: &str,
    recipient_email: Option<&str>,
) -> Result<Option<String>, AppError> {
    if !is_hotel_card(reward_name) {
        return Ok(None);
    }
    let Some(email) = recipient_email.map(str::trim).filter(|e| !e.is_empty()) else {
        return Ok(None);
    };
    prior_hotel_card(&state.db, email).await
}

// ---------------------------------------------------------------------------
// Travel incentive redemption cooldown (David 2026-12-28)
// ---------------------------------------------------------------------------
//
// A person (same email, SAME account) may receive a travel incentive ONCE per N months by default.
// Unlike the hotel-card rule (platform-wide, a fixed 12 months), N is DATA: the account's
// `workspaces.travel_redemption_cooldown_months` reward setting (default 12, 0 = no limit, editable
// in the console). Only a successful travel delivery counts — `sent` and carrying a destination —
// a failed/denied/out-of-stock/retried attempt sent nothing and never blocks a later trip.

/// Whether the reward is a travel incentive — the same name-based classification the delivery arm
/// uses (`marketing_boost::classify` / `terms::reward_type_of`: travel/vacation/trip in the name).
pub fn is_travel_incentive(reward_name: &str) -> bool {
    super::marketing_boost::classify(reward_name) == Some(super::marketing_boost::CardType::Travel)
}

/// The date a travel incentive was last DELIVERED (status `sent`, with a chosen destination) to
/// `email` inside this account within the last `months`, if any. `months <= 0` means no limit.
/// `exclude_delivery` (the row a claim is working on) is skipped so a repeat press of an
/// already-sent claim is never refused against its own prior send. Case-insensitive email match.
pub async fn prior_travel_incentive(
    pool: &PgPool,
    account_id: Uuid,
    email: &str,
    months: i32,
    exclude_delivery: Option<Uuid>,
) -> Result<Option<DateTime<Utc>>, AppError> {
    let email = email.trim();
    if email.is_empty() || months <= 0 {
        return Ok(None);
    }
    let prior = sqlx::query_scalar::<_, DateTime<Utc>>(
        "SELECT COALESCE(d.sent_at, d.created_at) \
           FROM reward_deliveries d \
           JOIN rewards r ON r.id = d.reward_id \
          WHERE d.tenant_id = $1 \
            AND lower(d.recipient_email) = lower($2) \
            AND d.status = 'sent' \
            AND d.destination_id IS NOT NULL \
            AND r.delivery_kind = 'marketing_boost' \
            AND (lower(r.name) LIKE '%travel%' OR lower(r.name) LIKE '%vacation%' OR lower(r.name) LIKE '%trip%') \
            AND d.id <> $4 \
            AND COALESCE(d.sent_at, d.created_at) > now() - make_interval(months => $3) \
          ORDER BY COALESCE(d.sent_at, d.created_at) DESC \
          LIMIT 1",
    )
    .bind(account_id)
    .bind(email)
    .bind(months)
    .bind(exclude_delivery.unwrap_or_else(Uuid::nil))
    .fetch_optional(pool)
    .await?;
    Ok(prior)
}

/// The customer/operator sentence for a refused second travel incentive. Names the date the window
/// frees and the account's own cooldown length (never a hard-coded number).
pub fn travel_cooldown_message(prior: DateTime<Utc>, months: i32) -> String {
    let date = prior.format("%Y-%m-%d");
    format!(
        "This email already received a travel incentive on {date} — travel incentives are limited \
         to once every {months} months."
    )
}
