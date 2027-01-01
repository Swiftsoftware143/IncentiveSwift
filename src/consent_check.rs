//! Consent layer SHADOW two-check wiring (kanban t_ab6d547f).
//!
//! Every email/SMS sender asks the shared consent service "may this business contact this
//! address on this channel for this purpose right now?" TWICE — once before QUEUEING, again
//! before SENDING. SHADOW / READ-ONLY ONLY: the answer is recorded in `consent_check_log` and
//! never changes whether the mail/SMS goes out, unless the kill switch (`consent_enforce` in
//! `admin_settings`) is flipped on. REUSES `crate::consent_capture::service_url()` and
//! `crate::consent_capture::credential()` — do not duplicate those helpers.

pub const ENFORCE_SETTING_KEY: &str = "consent_enforce";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Point {
    Queue,
    Send,
}

impl Point {
    pub fn as_str(&self) -> &'static str {
        match self {
            Point::Queue => "queue",
            Point::Send => "send",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Allowed,
    Denied,
    Error,
}

impl Outcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Outcome::Allowed => "allowed",
            Outcome::Denied => "denied",
            Outcome::Error => "error",
        }
    }
}

pub struct CheckRequest<'a> {
    pub account_id: uuid::Uuid,
    pub channel: &'a str,         // "email" | "sms"
    pub purpose: &'a str,         // consent-service vocabulary (see purpose_for_template)
    pub identifier_kind: &'a str, // "email" | "phone"
    pub identifier: &'a str,      // the address / phone (as the sender uses it)
    pub correlation_key: &'a str,
    pub point: Point,
    pub template_type: Option<&'a str>,
    pub never_block: bool, // carrier-required STOP/HELP/START confirmation: recorded, never blocks
}

pub struct CheckDecision {
    pub outcome: Outcome,
    pub allowed: bool, // ALWAYS false for Outcome::Error
    pub code: Option<String>,
    pub decision_id: Option<uuid::Uuid>,
    pub reason: Option<String>,
    pub enforcement_mode: Option<String>, // answer's own field: "shadow" | "read_only" | "enforce"
    pub must_block: bool,
    pub error: Option<String>,
}

/// Map a `template_type` to the consent-service purpose it belongs to. Looked up from the
/// existing vocabulary in `crate::template_types` / `crate::lifecycle_emails` — never a parallel
/// hard-coded list of template names.
pub fn purpose_for_template(template_type: &str) -> &'static str {
    let t = template_type.trim();
    if t.is_empty() {
        return "other";
    }

    if t == "winner" || t.ends_with("_winner") {
        return "contest_loyalty";
    }

    if crate::lifecycle_emails::lifecycle_template_names().contains(&t) {
        return "contest_loyalty";
    }

    if crate::template_types::sendable_types()
        .iter()
        .any(|st| st.group == crate::template_types::GROUP_ACCOUNT && st.key == t)
    {
        return "transactional";
    }

    "other"
}

/// The kill switch: reads `admin_settings` for `consent_enforce`. Absent, unreadable, or a DB
/// error reads as `false` (shadow) — flipping this to `true` turns a refusal into a real block,
/// so the default must stay shadow.
pub async fn enforce_enabled(pool: &sqlx::PgPool) -> bool {
    let value = match sqlx::query_scalar::<_, serde_json::Value>(
        "SELECT value FROM admin_settings WHERE key = $1",
    )
    .bind(ENFORCE_SETTING_KEY)
    .fetch_optional(pool)
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("consent_check: enforce_enabled lookup failed: {e}");
            return false;
        }
    };

    let Some(value) = value else {
        return false;
    };

    if let Some(b) = value.as_bool() {
        return b;
    }

    value
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Does this decision actually stop the send? Shadow (`!enforce`) and a carrier-required
/// confirmation (`never_block`) never block. Transactional mail is exempt from opt-out by law but
/// not from hard bounce/complaint, so it only blocks on `must_block`. Everything else fails closed
/// on any non-`Allowed` outcome once enforcement is on.
pub fn blocks(decision: &CheckDecision, enforce: bool, purpose: &str, never_block: bool) -> bool {
    if !enforce || never_block {
        return false;
    }

    if purpose == "transactional" {
        return decision.must_block;
    }

    decision.outcome != Outcome::Allowed
}

/// ONE POST, NO RETRY LOOP — a denial is a decision, a retry is a new decision. Errors are never
/// recorded as allowed.
pub async fn run_check(pool: &sqlx::PgPool, req: &CheckRequest<'_>) -> CheckDecision {
    fn error_decision(error: String) -> CheckDecision {
        CheckDecision {
            outcome: Outcome::Error,
            allowed: false,
            code: None,
            decision_id: None,
            reason: None,
            enforcement_mode: None,
            must_block: false,
            error: Some(error),
        }
    }

    let Some(base) = crate::consent_capture::service_url() else {
        return error_decision(
            "consent service not configured (CONSENT_API_URL unset)".to_string(),
        );
    };
    let Some(token) = crate::consent_capture::credential(pool, req.account_id).await else {
        return error_decision("no consent credential for the account".to_string());
    };

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    {
        Ok(c) => c,
        Err(e) => return error_decision(format!("failed to build http client: {e}")),
    };

    let body = serde_json::json!({
        "subject": {"identifier": {"kind": req.identifier_kind, "value": req.identifier.trim()}},
        "channel": req.channel,
        "purpose": req.purpose,
        "correlation_key": req.correlation_key,
    });

    let resp = match client
        .post(format!("{base}/v1/contact-checks"))
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return error_decision(e.to_string()),
    };

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();

    if !status.is_success() {
        let error = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| {
                let code = v.get("error")?.get("code")?.as_str()?.to_string();
                let message = v.get("error")?.get("message")?.as_str()?.to_string();
                Some(format!("HTTP {status}: {code} {message}"))
            })
            .unwrap_or_else(|| {
                let snippet: String = text.chars().take(200).collect();
                format!("HTTP {status}: {snippet}")
            });
        return error_decision(error);
    }

    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return error_decision("unreadable reply".to_string());
    };
    let Some(allowed) = v.get("allowed").and_then(|a| a.as_bool()) else {
        return error_decision("unreadable reply".to_string());
    };

    let decision_id = v
        .get("decision_id")
        .and_then(|d| d.as_str())
        .and_then(|s| uuid::Uuid::parse_str(s).ok());
    let code = v.get("code").and_then(|c| c.as_str()).map(str::to_string);
    let reason = v.get("reason").and_then(|r| r.as_str()).map(str::to_string);
    let enforcement_mode = v
        .get("enforcement_mode")
        .and_then(|m| m.as_str())
        .map(str::to_string);
    let must_block = v
        .get("must_block")
        .and_then(|m| m.as_bool())
        .unwrap_or(false);

    CheckDecision {
        outcome: if allowed {
            Outcome::Allowed
        } else {
            Outcome::Denied
        },
        allowed,
        code,
        decision_id,
        reason,
        enforcement_mode,
        must_block,
        error: None,
    }
}

/// Run the check, log the decision, and return a refusal sentence ONLY when the kill switch turns
/// it into a real block. A failed log insert is a `tracing::warn!`, never a change to the send.
pub async fn gate(pool: &sqlx::PgPool, req: &CheckRequest<'_>) -> Option<String> {
    let decision = run_check(pool, req).await;
    let enforce = enforce_enabled(pool).await;
    let blocked = blocks(&decision, enforce, req.purpose, req.never_block);

    let result = sqlx::query(
        "INSERT INTO consent_check_log \
         (account_id, point, channel, purpose, identifier_kind, address, correlation_key, \
          template_type, outcome, allowed, decision_id, code, reason, enforcement_mode, \
          must_block, enforced, error) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
    )
    .bind(req.account_id)
    .bind(req.point.as_str())
    .bind(req.channel)
    .bind(req.purpose)
    .bind(req.identifier_kind)
    .bind(req.identifier.trim())
    .bind(req.correlation_key)
    .bind(req.template_type)
    .bind(decision.outcome.as_str())
    .bind(decision.allowed)
    .bind(decision.decision_id)
    .bind(decision.code.as_deref())
    .bind(decision.reason.as_deref())
    .bind(decision.enforcement_mode.as_deref())
    .bind(decision.must_block)
    .bind(blocked)
    .bind(decision.error.as_deref())
    .execute(pool)
    .await;

    if let Err(e) = result {
        tracing::warn!(
            account_id = %req.account_id,
            "consent_check: failed to log decision: {e}"
        );
    }

    tracing::info!(
        point = req.point.as_str(),
        channel = req.channel,
        purpose = req.purpose,
        outcome = decision.outcome.as_str(),
        decision_id = ?decision.decision_id,
        enforcement_mode = ?decision.enforcement_mode,
        blocked,
        account_id = %req.account_id,
        "consent check"
    );

    if blocked {
        Some(
            decision
                .reason
                .clone()
                .unwrap_or_else(|| format!("consent check withheld this {} send", req.channel)),
        )
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision_of(outcome: Outcome, must_block: bool) -> CheckDecision {
        CheckDecision {
            outcome,
            allowed: outcome == Outcome::Allowed,
            code: None,
            decision_id: None,
            reason: None,
            enforcement_mode: None,
            must_block,
            error: None,
        }
    }

    #[test]
    fn purpose_for_template_maps_winner_and_lifecycle_to_contest_loyalty() {
        assert_eq!(purpose_for_template("winner"), "contest_loyalty");
        assert_eq!(purpose_for_template("spin_winner"), "contest_loyalty");
        let lifecycle_name = crate::lifecycle_emails::lifecycle_template_names()[0];
        assert_eq!(purpose_for_template(lifecycle_name), "contest_loyalty");
    }

    #[test]
    fn purpose_for_template_maps_account_mail_to_transactional() {
        assert_eq!(purpose_for_template("welcome"), "transactional");
        assert_eq!(purpose_for_template("password_reset"), "transactional");
    }

    #[test]
    fn purpose_for_template_falls_back_to_other() {
        assert_eq!(purpose_for_template(""), "other");
        assert_eq!(purpose_for_template("   "), "other");
        assert_eq!(purpose_for_template("someone_elses_key"), "other");
    }

    #[test]
    fn blocks_shadow_never_blocks_even_on_denied_or_error() {
        assert!(!blocks(
            &decision_of(Outcome::Denied, false),
            false,
            "other",
            false
        ));
        assert!(!blocks(
            &decision_of(Outcome::Error, false),
            false,
            "other",
            false
        ));
    }

    #[test]
    fn blocks_enforced_blocks_denied_and_error() {
        assert!(blocks(
            &decision_of(Outcome::Denied, false),
            true,
            "other",
            false
        ));
        assert!(blocks(
            &decision_of(Outcome::Error, false),
            true,
            "other",
            false
        ));
    }

    #[test]
    fn blocks_transactional_only_blocks_on_must_block() {
        assert!(!blocks(
            &decision_of(Outcome::Denied, false),
            true,
            "transactional",
            false
        ));
        assert!(blocks(
            &decision_of(Outcome::Denied, true),
            true,
            "transactional",
            false
        ));
    }

    #[test]
    fn blocks_never_block_is_never_blocked() {
        assert!(!blocks(
            &decision_of(Outcome::Denied, false),
            true,
            "other",
            true
        ));
    }
}
