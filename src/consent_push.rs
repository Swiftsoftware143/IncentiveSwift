//! Sender-side opt-out push to the shared consent service (kanban t_393b820e).
//!
//! IncentiveSwift's OWN opt-outs — the do-not-mail list (`compliance::suppress`) and the
//! do-not-text list (`sms_opt_out::opt_out`) — are pushed to ConsentLayer
//! (`POST {CONSENT_PUSH_URL}/v1/suppression-events`) as they happen, so the shared registry
//! answers `suppressed` / `must_block: true` for a person who asked THIS app to stop.
//!
//! Contract: `/opt/swift/apps/ConsentLayer/docs/08-host-integration.md` → "Sender-side opt-out
//! pushes — the contract for the six senders" (proven live, `deploy/proof_sender_pushes.py`).
//!
//! What is NOT pushed: a provider feed event (a hard bounce, a spam complaint or the provider's
//! own unsubscribe) — ConsentLayer already receives those through its Mailgun feed
//! (`/webhooks/email/<token>`), so `compliance::suppress(.., source = "provider_event")` skips
//! the push. A lift is never pushed either: lifts belong to the consent `admin` credential and
//! the shared console.
//!
//! The rules this module obeys (docs/08, sender-side section):
//!  1. AFTER the local row is committed, a bounded background POST (2 s timeout) — never in the
//!     request path. A failed push is logged and NEVER fails the person's opt-out.
//!  2. The idempotency key is stable per local row + class + purpose, never the clock: it is
//!     built from the row's own `id`, so replaying the same row is the same key and the SAME
//!     body (`replayed: true`), and a re-opt-out after a lift is a new row → a new key. The
//!     body is a pure function of the row (its id, its `created_at`, its class and the
//!     purpose), so a replay can never turn into a 409.
//!  3. At most 2 retries with backoff, only on 5xx or `retryable: true`. A 4xx is a bug in the
//!     body this app sent and is logged as an error, never retried.
//!  4. `source.system` is always `incentiveswift` (the credential's own source system — anything
//!     else is refused 403). No `CONSENT_PUSH_URL` / `CONSENT_PUSH_TOKEN` → skip with a log.
//!
//! Both env values are read from the app env only, never from code or the repo. They are the
//! pilot push credential today (`CONSENT_PUSH_TOKEN_INCENTIVESWIFT` in
//! `/opt/swift/secure/consent-feeds.env`); when the product tenant and its credential land the
//! env values change and nothing here does.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

/// Base URL of the shared consent service (e.g. `https://consent.example`). No trailing slash.
pub const ENV_URL: &str = "CONSENT_PUSH_URL";
/// Bearer credential this app pushes with (a `system_integration` credential for
/// `source_system = incentiveswift`).
pub const ENV_TOKEN: &str = "CONSENT_PUSH_TOKEN";
/// The source system every event this app pushes speaks for. ConsentLayer refuses a credential
/// that was issued for another system (403), so this is a constant, not configuration.
pub const SOURCE_SYSTEM: &str = "incentiveswift";
/// The sentence stored on the event. Fixed, so two pushes of one row carry the same content.
const NOTE: &str = "IncentiveSwift opt-out";
/// One POST is bounded to this (docs/08 rule 1).
const TIMEOUT_SECS: u64 = 2;
/// At most this many retries after the first attempt (docs/08 rule 3).
const MAX_RETRIES: u32 = 2;
/// Backoff before the first retry; doubled for the second.
const BACKOFF_MS: u64 = 300;

/// The URL + credential a push needs. `None` when either env value is unset or blank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub base: String,
    pub token: String,
}

pub fn config() -> Option<Config> {
    let base = std::env::var(ENV_URL).ok()?;
    let token = std::env::var(ENV_TOKEN).ok()?;
    let base = base.trim().trim_end_matches('/').to_string();
    let token = token.trim().to_string();
    if base.is_empty() || token.is_empty() {
        return None;
    }
    Some(Config { base, token })
}

/// The consent purposes one local email opt-out row stops — ONE push each.
///
/// A purpose-less email suppression would block every purpose, password resets included, so the
/// purposes are named (docs/08 rule 7). They are read off this app's own sender map
/// (`consent_check::purpose_for_template`): contest/lifecycle mail is `contest_loyalty`, the
/// newsletter is `newsletter`, account mail (receipts, resets) is `transactional`.
///
///  * `transactional` (account mail) stops account mail only;
///  * anything else (`bulk`, `notification` — the stoppable mail) stops the stoppable purposes;
///  * `all` ("stop everything", and the class a harm-control event carries) stops every purpose
///    this app mails, account mail included — `compliance::blocking_classes` stops transactional
///    mail on an `all` row too.
pub fn email_purposes(mail_class: &str) -> &'static [&'static str] {
    match mail_class.trim() {
        "transactional" => &["transactional"],
        "all" => &["contest_loyalty", "newsletter", "transactional"],
        _ => &["contest_loyalty", "newsletter"],
    }
}

/// The actor reference for one purpose. It names the LIST the person used, not the door that
/// wrote the row, so the body stays identical when a second door rewrites the same row (the
/// same idempotency key with different content is a 409 — docs/08 rule 2).
pub fn actor_reference(purpose: &str) -> &'static str {
    match purpose {
        "newsletter" => "newsletter_unsubscribe_link",
        "contest_loyalty" => "contest_opt_out",
        "transactional" => "account_mail_opt_out",
        _ => "opt_out",
    }
}

/// The actor reference for the do-not-text list. The list is one list for the whole sender (a
/// STOP binds every tenant and every campaign — `sms_opt_out`), so it is named as one.
pub const SMS_ACTOR_REFERENCE: &str = "sms_do_not_text_list";

/// One suppression event, ready to POST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Push {
    pub identifier_kind: &'static str,
    pub identifier: String,
    pub channel: &'static str,
    /// `None` = every purpose (only a restrictive event may leave it out).
    pub purpose: Option<&'static str>,
    pub action: &'static str,
    pub reason: &'static str,
    /// The LOCAL row's id — an id, never the address (ConsentLayer stores source fields forever).
    pub record_id: String,
    pub captured_at: DateTime<Utc>,
    pub actor_reference: &'static str,
    pub idempotency_key: String,
}

/// RFC 3339 UTC, seconds precision — stable for one row across replays.
pub fn rfc3339(t: &DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl Push {
    /// The exact request body proven live in `deploy/proof_sender_pushes.py`.
    pub fn body(&self) -> Value {
        let mut event = json!({
            "channel": self.channel,
            "action": self.action,
            "reason": self.reason,
            "source": { "system": SOURCE_SYSTEM, "record_id": self.record_id },
            "captured_at": rfc3339(&self.captured_at),
            "actor": { "kind": "person", "reference": self.actor_reference },
            "note": NOTE,
            "idempotency_key": self.idempotency_key,
        });
        if let Some(p) = self.purpose {
            event["purpose"] = json!(p);
        }
        json!({
            "subject": { "identifier": { "kind": self.identifier_kind, "value": self.identifier } },
            "event": event,
        })
    }
}

/// One committed `email_suppressions` row (the fields the push needs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailRow {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub address: String,
    pub mail_class: String,
    pub created_at: DateTime<Utc>,
}

/// Every push one committed `email_suppressions` row produces (one per purpose the class stops).
pub fn email_pushes(row: &EmailRow) -> Vec<Push> {
    email_purposes(&row.mail_class)
        .iter()
        .map(|purpose| Push {
            identifier_kind: "email",
            identifier: row.address.trim().to_lowercase(),
            channel: "email",
            purpose: Some(*purpose),
            action: "revoked",
            reason: "opt_out",
            record_id: row.id.to_string(),
            captured_at: row.created_at,
            actor_reference: actor_reference(purpose),
            idempotency_key: format!(
                "incentiveswift:suppression:{}:{}:{}:{}",
                row.tenant_id, row.id, row.mail_class, purpose
            ),
        })
        .collect()
}

/// The E.164 spelling of a stored number (this app stores digits only — `normalize_phone`).
/// ConsentLayer reads a number with no `+` as US/Canada, which would misread an international
/// one, so the `+` is put back here.
pub fn e164(phone: &str) -> String {
    let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return String::new();
    }
    match digits.len() {
        11 if digits.starts_with('1') => format!("+{digits}"),
        10 => format!("+1{digits}"),
        _ => format!("+{digits}"),
    }
}

/// One committed `sms_suppressions` row (the fields the push needs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmsRow {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub phone: String,
    pub created_at: DateTime<Utc>,
}

/// The push one committed `sms_suppressions` row produces.
///
/// ONE list, one sending identity, every purpose: `sms_opt_out::is_suppressed` matches the number
/// across every tenant and every campaign, so the event is purpose-less (channel `sms`, no
/// purpose) — the same shape as the proven MissedCall Respondr body. It blocks every SMS
/// purpose for that number.
pub fn sms_push(row: &SmsRow) -> Push {
    Push {
        identifier_kind: "phone",
        identifier: e164(&row.phone),
        channel: "sms",
        purpose: None,
        action: "suppressed",
        reason: "opt_out",
        record_id: row.id.to_string(),
        captured_at: row.created_at,
        actor_reference: SMS_ACTOR_REFERENCE,
        idempotency_key: format!(
            "incentiveswift:suppression:{}:{}:sms:all",
            row.tenant_id, row.id
        ),
    }
}

fn http_client() -> Option<reqwest::Client> {
    match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(TIMEOUT_SECS))
        .build()
    {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::warn!("consent push: could not build the http client: {e}");
            None
        }
    }
}

/// Push one committed email opt-out row. Spawns a bounded task; the caller never waits.
pub fn spawn_email(row: EmailRow) {
    spawn(email_pushes(&row));
}

/// Push one committed SMS opt-out row. Spawns a bounded task; the caller never waits.
pub fn spawn_sms(row: SmsRow) {
    spawn(vec![sms_push(&row)]);
}

fn spawn(pushes: Vec<Push>) {
    if pushes.is_empty() {
        return;
    }
    let Some(cfg) = config() else {
        tracing::warn!(
            "{} / {} not set — the consent-layer opt-out push was skipped",
            ENV_URL,
            ENV_TOKEN
        );
        return;
    };
    let Some(client) = http_client() else {
        return;
    };
    tokio::spawn(async move {
        for push in &pushes {
            deliver(&client, &cfg, push).await;
        }
    });
}

fn error_field(text: &str, field: &str) -> Option<String> {
    serde_json::from_str::<Value>(text)
        .ok()?
        .get("error")?
        .get(field)?
        .as_str()
        .map(str::to_string)
}

fn retryable_flag(text: &str) -> bool {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| v.get("error")?.get("retryable")?.as_bool())
        .unwrap_or(false)
}

/// POST one push, with at most `MAX_RETRIES` retries on 5xx / `retryable: true` / a transport
/// failure. A 4xx that is not `retryable` is a bug in this app's body: logged as an error, never
/// retried. Never returns an error to the caller — the opt-out already happened.
async fn deliver(client: &reqwest::Client, cfg: &Config, push: &Push) {
    let url = format!("{}/v1/suppression-events", cfg.base);
    let body = push.body();
    let mut attempt: u32 = 0;
    loop {
        attempt += 1;
        let retry_reason = match client
            .post(&url)
            .bearer_auth(&cfg.token)
            .json(&body)
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                if status.is_success() {
                    let replayed = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| v.get("replayed").and_then(|r| r.as_bool()))
                        .unwrap_or(false);
                    let event_id = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| {
                            v.get("event_id")
                                .and_then(|e| e.as_str())
                                .map(str::to_string)
                        })
                        .unwrap_or_default();
                    tracing::info!(
                        record_id = %push.record_id,
                        purpose = push.purpose.unwrap_or("all"),
                        channel = push.channel,
                        replayed,
                        event_id = %event_id,
                        "consent layer: opt-out pushed"
                    );
                    return;
                }
                let code = error_field(&text, "code").unwrap_or_else(|| "unknown".to_string());
                let retryable = status.is_server_error() || retryable_flag(&text);
                if !retryable {
                    // 4xx — the body this app sent is wrong (or the credential is). A bug, and
                    // the person's opt-out still stands locally.
                    tracing::error!(
                        record_id = %push.record_id,
                        status = status.as_u16(),
                        code = %code,
                        "consent layer REFUSED the opt-out push (4xx — a bug to fix)"
                    );
                    return;
                }
                format!("HTTP {} {code}", status.as_u16())
            }
            Err(e) => format!("consent layer unreachable: {e}"),
        };
        if attempt > MAX_RETRIES {
            tracing::warn!(
                record_id = %push.record_id,
                purpose = push.purpose.unwrap_or("all"),
                attempts = attempt,
                reason = %retry_reason,
                "consent layer opt-out push failed — the local opt-out stands"
            );
            return;
        }
        let wait = BACKOFF_MS * u64::from(attempt);
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn email_row(class: &str) -> EmailRow {
        EmailRow {
            id: Uuid::from_u128(0x1234_5678_9abc_def0),
            tenant_id: Uuid::from_u128(1),
            address: "Probe@Example.INVALID".to_string(),
            mail_class: class.to_string(),
            created_at: DateTime::parse_from_rfc3339("2027-01-02T04:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
        }
    }

    #[test]
    fn purposes_are_named_per_class() {
        assert_eq!(email_purposes("transactional"), &["transactional"]);
        assert_eq!(email_purposes("bulk"), &["contest_loyalty", "newsletter"]);
        assert_eq!(
            email_purposes("notification"),
            &["contest_loyalty", "newsletter"]
        );
        assert_eq!(
            email_purposes("all"),
            &["contest_loyalty", "newsletter", "transactional"]
        );
        assert_eq!(email_purposes("  "), &["contest_loyalty", "newsletter"]);
    }

    #[test]
    fn the_key_is_the_row_not_the_clock() {
        let a = email_pushes(&email_row("bulk"));
        let b = email_pushes(&email_row("bulk"));
        assert_eq!(a, b, "same row → same pushes (identical body on replay)");
        let mut other = email_row("bulk");
        other.id = Uuid::from_u128(0x9999);
        let c = email_pushes(&other);
        assert_ne!(
            a[0].idempotency_key, c[0].idempotency_key,
            "a re-opt-out (new row) is a new key"
        );
        // one key per purpose, so two purposes never collide
        assert_ne!(a[0].idempotency_key, a[1].idempotency_key);
    }

    #[test]
    fn the_body_matches_the_proven_contract() {
        let row = email_row("bulk");
        let expected_record_id = row.id.to_string();
        let pushes = email_pushes(&row);
        let newsletter = pushes
            .iter()
            .find(|p| p.purpose == Some("newsletter"))
            .expect("bulk stops the newsletter");
        let body = newsletter.body();
        assert_eq!(body["subject"]["identifier"]["kind"], "email");
        assert_eq!(
            body["subject"]["identifier"]["value"],
            "probe@example.invalid"
        );
        assert_eq!(body["event"]["channel"], "email");
        assert_eq!(body["event"]["purpose"], "newsletter");
        assert_eq!(body["event"]["action"], "revoked");
        assert_eq!(body["event"]["reason"], "opt_out");
        assert_eq!(body["event"]["source"]["system"], "incentiveswift");
        assert_eq!(
            body["event"]["source"]["record_id"],
            expected_record_id.as_str()
        );
        assert_eq!(body["event"]["captured_at"], "2027-01-02T04:00:00Z");
        assert_eq!(body["event"]["actor"]["kind"], "person");
        assert_eq!(
            body["event"]["actor"]["reference"],
            "newsletter_unsubscribe_link"
        );
        assert_eq!(body["event"]["note"], "IncentiveSwift opt-out");
        assert!(!body["event"]["source"]["record_id"]
            .as_str()
            .unwrap()
            .contains('@'));
    }

    #[test]
    fn sms_push_is_purpose_less_and_spells_e164() {
        let row = SmsRow {
            id: Uuid::from_u128(0xabcd),
            tenant_id: Uuid::from_u128(1),
            phone: "15555550101".to_string(),
            created_at: DateTime::parse_from_rfc3339("2027-01-02T04:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
        };
        let p = sms_push(&row);
        assert_eq!(p.identifier, "+15555550101");
        let body = p.body();
        assert_eq!(body["subject"]["identifier"]["kind"], "phone");
        assert_eq!(body["event"]["channel"], "sms");
        assert!(
            body["event"].get("purpose").is_none(),
            "purpose-less: every SMS purpose"
        );
        assert_eq!(body["event"]["action"], "suppressed");
        assert_eq!(body["event"]["reason"], "opt_out");
        assert_eq!(body["event"]["actor"]["reference"], SMS_ACTOR_REFERENCE);
        assert_eq!(e164("3055550101"), "+13055550101");
        assert_eq!(e164("+1 (305) 555-0101"), "+13055550101");
    }
}
