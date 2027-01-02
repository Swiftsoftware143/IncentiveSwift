//! SMS opt-out compliance — the STOP / START / HELP keyword handling and the do-not-text list.
//!
//! WHY THIS EXISTS (kanban t_2953aded). Carriers and the TCPA require that an inbound SMS
//! carrying STOP (or STOPALL / UNSUBSCRIBE / CANCEL / END / QUIT) binds the sender: one final
//! confirmation, then nothing — ever again, from ANY campaign of this app. HELP / INFO must be
//! answered with the program name, message frequency and the STOP/HELP instructions; START /
//! UNSTOP lifts the block. Before this module the inbound webhook only knew how to start a chat
//! funnel, so a STOP started a funnel instead of ending texts, and every outbound path (campaign
//! output action, chat-funnel reply) sent with no list to consult at all.
//!
//! THE LIST IS ONE LIST. This app sends from one Telnyx identity (the first active
//! `telnyx_sms` key — `handlers::sms_handler::send_telnyx_sms`), so a person who replies STOP is
//! suppressed for the SENDER, not for one campaign: `is_suppressed` matches the number across
//! every tenant. A suppression row is attributed (tenant_id + account_id) to the account whose
//! campaign received the STOP, and falls back to the platform tenant when no campaign is known.
//!
//! THE COPY LIVES IN THE DATABASE. Every sentence the customer sees (consent line, STOP
//! confirmation, HELP reply, START confirmation) is read from `admin_settings.sms_compliance`
//! and only falls back to the defaults below if that row is missing — so an operator can reword
//! the texts without a deploy.

use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::compliance::PLATFORM_TENANT;

/// admin_settings key holding the SMS compliance wording.
pub const SETTINGS_KEY: &str = "sms_compliance";

/// A phone number is compared on its digits; a leading `+` or punctuation never decides.
pub fn normalize_phone(phone: &str) -> String {
    phone.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// The spellings of one number that must match each other: the digits as given, and — for a
/// US/E.164 11-digit form — the same number without the leading country `1`. Measured need: the
/// inbound webhook strips the `+` (`13055551212`) while a form may store `3055551212`.
pub fn phone_variants(phone: &str) -> Vec<String> {
    let digits = normalize_phone(phone);
    let mut v = vec![digits.clone()];
    if digits.len() == 11 && digits.starts_with('1') {
        v.push(digits[1..].to_string());
    }
    v
}

/// The three keyword families a carrier requires us to act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyword {
    Stop,
    Start,
    Help,
}

impl Keyword {
    pub fn as_str(&self) -> &'static str {
        match self {
            Keyword::Stop => "stop",
            Keyword::Start => "start",
            Keyword::Help => "help",
        }
    }
}

const STOP_WORDS: &[&str] = &["STOP", "STOPALL", "UNSUBSCRIBE", "CANCEL", "END", "QUIT"];
const START_WORDS: &[&str] = &["START", "UNSTOP", "RESUME", "SUBSCRIBE"];
const HELP_WORDS: &[&str] = &["HELP", "INFO"];

/// The first upper-cased word of the message, punctuation ignored.
pub fn first_word(body: &str) -> String {
    body.split(|c: char| !c.is_ascii_alphanumeric())
        .find(|w| !w.is_empty())
        .unwrap_or("")
        .to_ascii_uppercase()
}

/// Classify an inbound SMS body. The keyword is the LEADING word (so `STOP`, `stop please`,
/// `STOP!` and `STOPALL` all count, while "I will stop by the store" does not): a message that
/// merely contains the word STOP somewhere is a conversation, not an opt-out.
pub fn classify(body: &str) -> Option<Keyword> {
    let words: Vec<String> = body
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_uppercase())
        .collect();
    let first = words.first()?;
    // Two-word spellings of the same keyword ("OPT OUT", "STOP ALL").
    let pair = if words.len() >= 2 {
        Some(format!("{}{}", words[0], words[1]))
    } else {
        None
    };
    if STOP_WORDS.contains(&first.as_str())
        || matches!(pair.as_deref(), Some("OPTOUT") | Some("STOPALL"))
    {
        return Some(Keyword::Stop);
    }
    if START_WORDS.contains(&first.as_str()) {
        return Some(Keyword::Start);
    }
    if HELP_WORDS.contains(&first.as_str()) {
        return Some(Keyword::Help);
    }
    None
}

/// Every sentence the customer sees, with `{program}` already substituted.
#[derive(Debug, Clone)]
pub struct Wording {
    pub program_name: String,
    pub consent_line: String,
    pub stop_reply: String,
    pub help_reply: String,
    pub start_reply: String,
}

pub const DEFAULT_PROGRAM: &str = "IncentiveSwift";
pub const DEFAULT_CONSENT_LINE: &str = "By providing your number you agree to receive recurring automated texts from {program}. Message frequency varies (typically up to 4 messages per month). Message and data rates may apply. Reply STOP to opt out, HELP for help.";
pub const DEFAULT_STOP_REPLY: &str = "You have been unsubscribed from {program} texts and will not receive any further messages. Reply START to resubscribe.";
pub const DEFAULT_HELP_REPLY: &str = "{program}: automated text messages about contests, rewards and offers. Message frequency varies (typically up to 4 messages per month). Message and data rates may apply. Reply STOP to opt out, HELP for help.";
pub const DEFAULT_START_REPLY: &str =
    "You are resubscribed to {program} texts. Reply STOP to opt out, HELP for help.";

fn render(template: &str, program: &str) -> String {
    template.replace("{program}", program)
}

fn pick(value: Option<&Value>, field: &str, fallback: &str) -> String {
    value
        .and_then(|v| v.get(field))
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

/// Resolve the wording: `admin_settings.sms_compliance` first, defaults only if the row (or a
/// field) is missing. Never fails — a missing settings row must not silence a HELP reply.
pub async fn wording(db: &PgPool) -> Wording {
    let stored: Option<Value> =
        sqlx::query_scalar("SELECT value FROM admin_settings WHERE key = $1")
            .bind(SETTINGS_KEY)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
    let program = pick(stored.as_ref(), "program_name", DEFAULT_PROGRAM);
    Wording {
        consent_line: render(
            &pick(stored.as_ref(), "consent_line", DEFAULT_CONSENT_LINE),
            &program,
        ),
        stop_reply: render(
            &pick(stored.as_ref(), "stop_reply", DEFAULT_STOP_REPLY),
            &program,
        ),
        help_reply: render(
            &pick(stored.as_ref(), "help_reply", DEFAULT_HELP_REPLY),
            &program,
        ),
        start_reply: render(
            &pick(stored.as_ref(), "start_reply", DEFAULT_START_REPLY),
            &program,
        ),
        program_name: program,
    }
}

/// The reason a number is on the do-not-text list, or `None` when it may be texted.
///
/// Matches across EVERY tenant on purpose: one sender identity, one opt-out. Reads the stored
/// reason (`stop`, `manual`, …) so the skip can be logged with why.
pub async fn is_suppressed(db: &PgPool, phone: &str) -> Option<String> {
    let variants = phone_variants(phone);
    if variants.iter().all(|v| v.is_empty()) {
        return None;
    }
    sqlx::query_scalar::<_, String>(
        "SELECT reason FROM sms_suppressions WHERE phone = ANY($1) ORDER BY created_at LIMIT 1",
    )
    .bind(&variants)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
}

/// Record a STOP (or an operator's manual suppression). Idempotent on the number.
pub async fn opt_out(
    db: &PgPool,
    account_id: Option<Uuid>,
    phone: &str,
    keyword: &str,
    source: &str,
) -> Result<(), sqlx::Error> {
    let tenant = account_id.unwrap_or(PLATFORM_TENANT);
    let normalized = normalize_phone(phone);
    if normalized.is_empty() {
        return Ok(());
    }
    // `RETURNING` names the row this write landed on (the same row a second STOP hits): its id
    // and `created_at` are the stable identity the consent-layer push keys on
    // (`consent_push::sms_push`) — a START (lift) DELETEs the row, so a re-STOP is a new row and
    // therefore a new key.
    let row: Option<(Uuid, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "INSERT INTO sms_suppressions (tenant_id, account_id, phone, reason, keyword, source)
         VALUES ($1, $2, $3, 'stop', $4, $5)
         ON CONFLICT (phone) DO UPDATE
            SET reason = EXCLUDED.reason,
                keyword = EXCLUDED.keyword,
                source = EXCLUDED.source,
                account_id = COALESCE(EXCLUDED.account_id, sms_suppressions.account_id),
                tenant_id = COALESCE(EXCLUDED.tenant_id, sms_suppressions.tenant_id),
                updated_at = now()
         RETURNING id, created_at",
    )
    .bind(tenant)
    .bind(account_id)
    .bind(&normalized)
    .bind(keyword)
    .bind(source)
    .fetch_optional(db)
    .await?;

    // SENDER-SIDE OPT-OUT PUSH (kanban t_393b820e): ONE list for the whole sender, so one
    // purpose-less `sms` suppression is pushed in the background — after the row is committed,
    // never awaited, a failed push never fails the STOP.
    if let Some((id, created_at)) = row {
        crate::consent_push::spawn_sms(crate::consent_push::SmsRow {
            id,
            tenant_id: tenant,
            phone: normalized,
            created_at,
        });
    }
    Ok(())
}

/// Lift a suppression (START / UNSTOP). Returns how many rows were removed.
pub async fn opt_in(db: &PgPool, phone: &str) -> Result<u64, sqlx::Error> {
    let variants = phone_variants(phone);
    if variants.iter().all(|v| v.is_empty()) {
        return Ok(0);
    }
    let res = sqlx::query("DELETE FROM sms_suppressions WHERE phone = ANY($1)")
        .bind(&variants)
        .execute(db)
        .await?;
    Ok(res.rows_affected())
}

/// Which account's campaign last talked to this number (used to attribute the row). Best effort:
/// no session = no attribution = platform tenant, the suppression still lands.
async fn account_for_phone(db: &PgPool, phone: &str) -> Option<Uuid> {
    let variants = phone_variants(phone);
    sqlx::query_scalar::<_, Uuid>(
        "SELECT c.account_id
           FROM chat_sessions cs
           JOIN campaigns c ON c.id = cs.campaign_id
          WHERE cs.phone = ANY($1)
          ORDER BY cs.updated_at DESC
          LIMIT 1",
    )
    .bind(&variants)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
}

/// What handling one keyword did — the reply is sent by the caller (which owns the Telnyx send).
#[derive(Debug, Clone)]
pub struct Outcome {
    pub keyword: Keyword,
    /// State AFTER the keyword was applied (true = the number is on the list now).
    pub suppressed: bool,
    pub account_id: Option<Uuid>,
    pub reply: String,
}

/// Apply one keyword: STOP writes the suppression row, START lifts it, HELP changes nothing.
/// The reply text always comes back — a HELP reply is required even from a suppressed number.
pub async fn handle_keyword(db: &PgPool, phone: &str, body: &str, keyword: Keyword) -> Outcome {
    let account_id = account_for_phone(db, phone).await;
    let w = wording(db).await;
    match keyword {
        Keyword::Stop => {
            let word = first_word(body);
            let ok = match opt_out(db, account_id, phone, &word, "inbound_sms").await {
                Ok(()) => true,
                Err(e) => {
                    tracing::error!(phone = %normalize_phone(phone), error = %e,
                        "SMS opt-out: could not record the STOP suppression row");
                    false
                }
            };
            tracing::info!(
                phone = %normalize_phone(phone),
                keyword = %word,
                recorded = ok,
                account_id = ?account_id,
                "SMS opt-out: STOP received — the number will not be texted again"
            );
            Outcome {
                keyword,
                suppressed: ok,
                account_id,
                reply: w.stop_reply,
            }
        }
        Keyword::Start => {
            let removed = opt_in(db, phone).await.unwrap_or(0);
            tracing::info!(
                phone = %normalize_phone(phone),
                removed_rows = removed,
                "SMS opt-out: START received — suppression lifted"
            );
            Outcome {
                keyword,
                suppressed: false,
                account_id,
                reply: w.start_reply,
            }
        }
        Keyword::Help => Outcome {
            keyword,
            suppressed: is_suppressed(db, phone).await.is_some(),
            account_id,
            reply: w.help_reply,
        },
    }
}

/// The SMS consent wording that applies to a campaign, or `None` when the campaign has no `sms`
/// output action (it never texts, so it owes no SMS consent line).
///
/// Order: the campaign's own `sms_consent_line` (seeded from the app-wide line by the migration,
/// editable per campaign), then the app-wide line from `admin_settings.sms_compliance`.
pub async fn campaign_consent_text(db: &PgPool, campaign_id: &Uuid) -> Option<String> {
    let cfg: Option<Value> = sqlx::query_scalar("SELECT config FROM campaigns WHERE id = $1")
        .bind(campaign_id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    let cfg = cfg?;
    let sends_sms = cfg
        .get("output_actions")
        .and_then(|v| v.as_array())
        .map(|actions| {
            actions.iter().any(|a| {
                a.get("action_type")
                    .and_then(|t| t.as_str())
                    .map(|t| t.eq_ignore_ascii_case("sms"))
                    .unwrap_or(false)
                    && a.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true)
            })
        })
        .unwrap_or(false);
    if !sends_sms {
        return None;
    }
    if let Some(line) = cfg
        .get("sms_consent_line")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return Some(line.to_string());
    }
    Some(wording(db).await.consent_line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_the_stop_family() {
        for body in [
            "STOP",
            "stop",
            "Stop!",
            "  STOP please  ",
            "STOPALL",
            "stop all",
            "UNSUBSCRIBE",
            "CANCEL",
            "END",
            "quit",
            "opt out",
            "OPT-OUT",
        ] {
            assert_eq!(classify(body), Some(Keyword::Stop), "body: {body}");
        }
    }

    #[test]
    fn classifies_start_and_help() {
        for body in ["START", "start", "UNSTOP", "resume", "SUBSCRIBE"] {
            assert_eq!(classify(body), Some(Keyword::Start), "body: {body}");
        }
        for body in ["HELP", "info", "Help me"] {
            assert_eq!(classify(body), Some(Keyword::Help), "body: {body}");
        }
    }

    #[test]
    fn does_not_match_a_conversation() {
        for body in [
            "",
            "   ",
            "hello",
            "I want to stop by the store tomorrow",
            "can you help me find my entry",
            "my password is stopped",
        ] {
            assert_eq!(classify(body), None, "body: {body}");
        }
    }

    #[test]
    fn phone_variants_match_across_formats() {
        assert_eq!(normalize_phone("+1 (305) 555-1212"), "13055551212");
        let v = phone_variants("+13055551212");
        assert!(v.contains(&"13055551212".to_string()));
        assert!(v.contains(&"3055551212".to_string()));
        let short = phone_variants("3055551212");
        assert_eq!(short.len(), 1);
        assert_eq!(short[0], "3055551212");
    }

    #[test]
    fn renders_the_program_name() {
        assert_eq!(
            render(DEFAULT_STOP_REPLY, "Acme Rewards"),
            "You have been unsubscribed from Acme Rewards texts and will not receive any further messages. Reply START to resubscribe."
        );
        assert!(render(DEFAULT_HELP_REPLY, "Acme").contains("Reply STOP to opt out"));
        assert!(render(DEFAULT_CONSENT_LINE, "Acme").contains("Reply STOP to opt out"));
    }
}
