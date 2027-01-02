//! The shared Mailgun ACCOUNT cap (fleet rule, 2026-12-29).
//!
//! Mailgun put the fleet account on probation: 403 `Your account is on probation and domains are
//! limited to 100 messages / hour`. That cap is ACCOUNT-WIDE — every one of the fleet's sending
//! domains shares the same 100/hour, so one app's burst blocks every other app's mail and burns
//! the shared sender reputation (measured 2026-12-29 on `mail.incentiveswift.com`: 296 outbound
//! sends in one hour to a single address, 147 bounces, cap hit at 15:07:20Z).
//!
//! This module is the one place that decides whether THIS app may spend a platform-provider send
//! right now, and it records a STOP when the provider says the account is capped:
//!
//! * [`send_gate`] — the gate the platform send seam (`email_provider::deliver`) and the pending
//!   queue ticker (`email_queue::process_due_emails`) both consult BEFORE spending a send. It
//!   refuses while a recorded pause is active, and while this app's own rolling-hour platform
//!   sends have reached the ceiling.
//! * [`hourly_cap`] — the ceiling, READ FROM THE DATABASE (`admin_settings.email.hourly_cap`), with
//!   [`DEFAULT_HOURLY_CAP`] when the row carries none: the value is operator-editable through the
//!   existing `PUT /api/v1/admin/email-settings` (the Email settings (save) action on the admin
//!   console's `email-ops` screen), not hard-coded.
//! * [`pause`] — records the STOP deadline (`admin_settings.email_send_paused_until`) when Mailgun
//!   answers the probation refusal, so the ticker does not retry into the cap every 30s. The
//!   deadline is the provider's own "Account will be enabled in N seconds" when the body carries
//!   one, clamped to [`MIN_COOLDOWN_SECS`]..=[`MAX_COOLDOWN_SECS`], else [`DEFAULT_COOLDOWN_SECS`].
//! * [`is_provider_cap_refusal`] / [`is_cap_deferral`] — the classifier the queue's failure arm
//!   uses: a cap refusal is NOT the row's fault, so the row is parked until the pause ends and
//!   its `attempts` counter is left alone (it must never dead-letter on an account-wide cap).
//!
//! The count is `email_send_log` rows written `sent` in the last rolling hour. That log is the
//! app's own record of provider-accepted platform sends (tenant-SMTP sends never reach Mailgun
//! and are not written there), which is exactly the traffic the account cap counts.

use chrono::{DateTime, Duration, Utc};
use sqlx::PgPool;

/// The rolling-hour ceiling for platform-provider sends this app will spend when the database
/// carries no override. IncentiveSwift's organic volume is a handful of messages an hour; 60
/// leaves the rest of the fleet's shared 100/hour headroom while still bounding a runaway.
pub const DEFAULT_HOURLY_CAP: i64 = 60;

/// The `admin_settings.email` JSON key that overrides [`DEFAULT_HOURLY_CAP`] (a positive integer).
pub const HOURLY_CAP_KEY: &str = "hourly_cap";

/// The `admin_settings` key holding an RFC 3339 STOP deadline (a JSON string).
pub const PAUSE_KEY: &str = "email_send_paused_until";

/// Error prefix: this app's own rolling-hour ceiling refused the send (no provider request made).
pub const CAP_EXHAUSTED_PREFIX: &str = "hourly-send-cap: ";

/// Error prefix: a recorded provider STOP is still active (no provider request made).
pub const PAUSE_ACTIVE_PREFIX: &str = "sender-paused: ";

/// Shortest pause honoured from a provider refusal — a cap cannot clear in seconds.
pub const MIN_COOLDOWN_SECS: i64 = 60;

/// Longest pause honoured — never park mail for more than an hour on one refusal body.
pub const MAX_COOLDOWN_SECS: i64 = 3600;

/// The pause used when the provider's refusal names no cooldown (15 minutes).
pub const DEFAULT_COOLDOWN_SECS: i64 = 900;

/// Whether `err` is the PROVIDER's own account-cap refusal — Mailgun's 403 probation / hourly
/// rate-limit answer. This is provider truth, not our guess: only this arm records a pause.
pub fn is_provider_cap_refusal(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    let probation = e.contains("on probation") || e.contains("domains are limited to");
    let hourly = e.contains("messages / hour") || e.contains("messages/hour");
    let rate = e.contains("rate limit") || e.contains("too many requests");
    e.contains("mailgun") && (probation || hourly || rate)
}

/// Whether `err` is a cap-related DEFERRAL: our own gate refusal or the provider's cap refusal.
/// Such a failure says nothing about the row, so the queue must not burn its attempts on it.
pub fn is_cap_deferral(err: &str) -> bool {
    err.starts_with(CAP_EXHAUSTED_PREFIX)
        || err.starts_with(PAUSE_ACTIVE_PREFIX)
        // the per-workspace / per-recipient throttle (email_throttle) parks the row the same way:
        // nothing is wrong with it, the hour has to turn.
        || err.starts_with(crate::email_throttle::THROTTLED_PREFIX)
        || is_provider_cap_refusal(err)
}

/// The cooldown the provider's refusal names, in seconds ("Account will be enabled in 618
/// seconds"), clamped to `MIN_COOLDOWN_SECS..=MAX_COOLDOWN_SECS`; `DEFAULT_COOLDOWN_SECS` when the
/// text carries no usable number.
pub fn cooldown_seconds(err: &str) -> i64 {
    let lower = err.to_ascii_lowercase();
    let parsed = lower.find("enabled in").and_then(|at| {
        let rest = &lower[at + "enabled in".len()..];
        let digits: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse::<i64>().ok()
    });
    match parsed {
        Some(secs) => secs.clamp(MIN_COOLDOWN_SECS, MAX_COOLDOWN_SECS),
        None => DEFAULT_COOLDOWN_SECS,
    }
}

/// The rolling-hour ceiling this app honours, read from `admin_settings.email.hourly_cap`
/// (operator-editable via the admin Email settings save), falling back to [`DEFAULT_HOURLY_CAP`].
/// A missing, non-numeric, or non-positive value falls back rather than disabling the guard.
pub async fn hourly_cap(pool: &PgPool) -> i64 {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM admin_settings WHERE key = 'email'")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    value
        .as_ref()
        .and_then(|v| v.get(HOURLY_CAP_KEY))
        .and_then(|v| v.as_i64())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_HOURLY_CAP)
}

/// Platform-provider sends this app logged as `sent` in the last rolling hour — the traffic that
/// counts against the shared account cap.
pub async fn sent_last_hour(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM email_send_log \
          WHERE status = 'sent' AND created_at > NOW() - INTERVAL '1 hour'",
    )
    .fetch_one(pool)
    .await
    .unwrap_or(0)
}

/// The active STOP deadline, if one is recorded and still in the future.
pub async fn paused_until(pool: &PgPool) -> Option<DateTime<Utc>> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT value #>> '{}' FROM admin_settings WHERE key = $1")
            .bind(PAUSE_KEY)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    let raw = raw?;
    let until = DateTime::parse_from_rfc3339(raw.trim()).ok()?;
    let until = until.with_timezone(&Utc);
    (until > Utc::now()).then_some(until)
}

/// Record a STOP deadline `seconds` from now (idempotent — the latest refusal wins only if it
/// pushes the deadline further out). Logs one ERROR line naming the cooldown and the reason.
pub async fn pause(pool: &PgPool, seconds: i64, reason: &str) {
    let seconds = seconds.clamp(MIN_COOLDOWN_SECS, MAX_COOLDOWN_SECS);
    let until = Utc::now() + Duration::seconds(seconds);
    let current = paused_until(pool).await;
    if current.is_some_and(|c| c >= until) {
        return;
    }
    let stamp = until.to_rfc3339();
    let _ = sqlx::query(
        "INSERT INTO admin_settings (key, value, description, updated_at) \
         VALUES ($1, to_jsonb($2::text), \
                 'Platform mail send pause deadline (fleet Mailgun account cap guard)', NOW()) \
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
    )
    .bind(PAUSE_KEY)
    .bind(&stamp)
    .execute(pool)
    .await;
    tracing::error!(
        paused_until = %stamp,
        cooldown_secs = seconds,
        "MAILGUN ACCOUNT CAP: platform mail STOPPED until {stamp} ({seconds}s) — {reason}"
    );
}

/// May this app spend a platform-provider send right now?
///
/// `Err` text starts with [`PAUSE_ACTIVE_PREFIX`] (a recorded STOP is active) or
/// [`CAP_EXHAUSTED_PREFIX`] (this app's rolling-hour ceiling is reached) — both are cap-related
/// deferrals per [`is_cap_deferral`], and neither makes a provider request.
pub async fn send_gate(pool: &PgPool) -> Result<(), String> {
    if let Some(until) = paused_until(pool).await {
        return Err(format!(
            "{PAUSE_ACTIVE_PREFIX}platform mail is paused until {} after a provider cap refusal",
            until.to_rfc3339()
        ));
    }
    let cap = hourly_cap(pool).await;
    let sent = sent_last_hour(pool).await;
    if sent >= cap {
        return Err(format!(
            "{CAP_EXHAUSTED_PREFIX}{sent} platform sends in the last hour reached the ceiling of {cap} \
             (shared Mailgun account cap — see admin_settings.email.{HOURLY_CAP_KEY})"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact refusal the live account answered on 2026-12-29 (truncated body, same wording).
    const OBSERVED: &str = "Mailgun returned 403 Forbidden: {\"message\":\"Domain \
        mail.incentiveswift.com is not allowed to send: Your account is on probation and domains \
        are limited to 100 messages / hour. Account will be enabled in 618 seconds\"}";

    #[test]
    fn the_observed_probation_refusal_is_recognised() {
        assert!(is_provider_cap_refusal(OBSERVED));
        assert!(is_cap_deferral(OBSERVED));
    }

    #[test]
    fn an_ordinary_failure_is_not_a_cap_refusal() {
        let smtp = "SMTP refused: 550 mailbox unavailable";
        let mailbox = "Mailgun returned 401 Unauthorized: Forbidden";
        let recipient = "recipient-refused: reserved domain";
        for e in [smtp, mailbox, recipient] {
            assert!(!is_provider_cap_refusal(e), "{e}");
            assert!(!is_cap_deferral(e), "{e}");
        }
    }

    #[test]
    fn our_own_gate_errors_are_deferrals_not_provider_refusals() {
        let cap = format!("{CAP_EXHAUSTED_PREFIX}60 platform sends in the last hour");
        let pause = format!("{PAUSE_ACTIVE_PREFIX}paused until 2030-01-01T00:00:00Z");
        for e in [&cap, &pause] {
            assert!(is_cap_deferral(e), "{e}");
            assert!(!is_provider_cap_refusal(e), "{e}");
        }
    }

    #[test]
    fn the_cooldown_is_read_from_the_provider_body_and_clamped() {
        assert_eq!(cooldown_seconds(OBSERVED), 618);
        assert_eq!(
            cooldown_seconds("... enabled in 5 seconds"),
            MIN_COOLDOWN_SECS
        );
        assert_eq!(
            cooldown_seconds("... enabled in 99999 seconds"),
            MAX_COOLDOWN_SECS
        );
        assert_eq!(
            cooldown_seconds("Mailgun returned 403 Forbidden: on probation"),
            DEFAULT_COOLDOWN_SECS
        );
    }
}
