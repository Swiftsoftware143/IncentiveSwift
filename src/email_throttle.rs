//! Campaign-email SEND THROTTLE (David, 2027-01-02) — one per-workspace hourly cap and one
//! per-recipient hourly cap.
//!
//! WHY: one runaway loop reached the shared provider cap with 296 identical emails to one address
//! in an hour (2026-12-29). The queue's own dedupe stops identical PENDING rows, but a caller that
//! sends directly (a reward, an output action) or a loop that varies its text had no ceiling.
//!
//! Both caps are DATA: `tenant_settings` keys `email_hourly_cap` (whole workspace, last rolling
//! hour) and `email_recipient_hourly_cap` (one address, last rolling hour). Absent / 0 = the
//! defaults below. A refusal carries [`THROTTLED_PREFIX`], which `mail_cap::is_cap_deferral`
//! recognises so a queued row is PARKED (attempts untouched) instead of dead-lettered.
//!
//! The count is the `email_throttle_events` table: one row per accepted send (written by
//! `delivery::sender::send_email` the moment the provider accepted the message).

use sqlx::PgPool;
use uuid::Uuid;

pub const WORKSPACE_HOURLY_KEY: &str = "email_hourly_cap";
pub const RECIPIENT_HOURLY_KEY: &str = "email_recipient_hourly_cap";
/// Default per-workspace ceiling per rolling hour when the workspace carries no override.
pub const DEFAULT_WORKSPACE_HOURLY: i64 = 300;
/// Default per-recipient ceiling per rolling hour when the workspace carries no override.
pub const DEFAULT_RECIPIENT_HOURLY: i64 = 5;
/// Error prefix every throttle refusal carries (the queue parks such a row, never dead-letters it).
pub const THROTTLED_PREFIX: &str = "throttled: ";

async fn cap(pool: &PgPool, tenant: Uuid, key: &str, default: i64) -> i64 {
    let raw: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM tenant_settings WHERE tenant_id = $1 AND key = $2")
            .bind(tenant)
            .bind(key)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    match raw {
        Some(v) => match v.as_i64() {
            Some(n) => n,
            None => v
                .as_str()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(default),
        },
        None => default,
    }
}

/// Would a send to `to` by `tenant` exceed the workspace cap or that recipient's cap?
pub async fn check(pool: &PgPool, tenant: Uuid, to: &str) -> Result<(), String> {
    let ws_cap = cap(pool, tenant, WORKSPACE_HOURLY_KEY, DEFAULT_WORKSPACE_HOURLY).await;
    if ws_cap > 0 {
        let sent: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM email_throttle_events
              WHERE tenant_id = $1 AND created_at > now() - interval '1 hour'",
        )
        .bind(tenant)
        .fetch_one(pool)
        .await
        .map_err(|e| format!("throttle count failed: {e}"))?;
        if sent >= ws_cap {
            return Err(format!(
                "{THROTTLED_PREFIX}this workspace has already sent {sent} emails in the last hour \
                 (its cap is {ws_cap}) — the rest are held until the hour turns."
            ));
        }
    }

    let addr = to.trim().to_lowercase();
    let rc_cap = cap(pool, tenant, RECIPIENT_HOURLY_KEY, DEFAULT_RECIPIENT_HOURLY).await;
    if rc_cap > 0 && !addr.is_empty() {
        let sent: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM email_throttle_events
              WHERE tenant_id = $1 AND lower(to_email) = $2
                AND created_at > now() - interval '1 hour'",
        )
        .bind(tenant)
        .bind(&addr)
        .fetch_one(pool)
        .await
        .map_err(|e| format!("throttle count failed: {e}"))?;
        if sent >= rc_cap {
            return Err(format!(
                "{THROTTLED_PREFIX}{addr} has already had {sent} emails from this workspace in the \
                 last hour (its cap is {rc_cap}) — held, not sent again."
            ));
        }
    }
    Ok(())
}

/// Record one accepted send (the row the caps count).
pub async fn record(pool: &PgPool, tenant: Uuid, to: &str) {
    if let Err(e) = sqlx::query(
        "INSERT INTO email_throttle_events (tenant_id, to_email) VALUES ($1, lower($2))",
    )
    .bind(tenant)
    .bind(to.trim())
    .execute(pool)
    .await
    {
        // Never fail a send that the provider already accepted: the throttle is a ceiling, not the
        // delivery record.
        tracing::warn!(error = %e, "could not write the throttle event for an accepted send");
    }
}
