//! Cloudflare Turnstile on the public doors (adopted gap 4, kanban t_570d3193).
//!
//! WHY: a public play page that awards points is a script target. A bot posting the completion
//! endpoint directly — with no browser, no human — farms points and coupon codes. Turnstile is the
//! cheapest honest gate: one script tag, one server-to-server check.
//!
//! FAIL-CLOSED. A campaign that requires a captcha cannot be played when the platform has no
//! secret configured; the refusal names the missing setup rather than silently letting the door
//! open. REQUIRED_BUT_UNCONFIGURED is a 503 with an operator sentence, never a 200.
//!
//! NOTHING HERE IS PER-TENANT: the site key and secret are the platform's (env
//! `TURNSTILE_SITE_KEY` / `TURNSTILE_SECRET`). A tenant turns the gate ON per campaign with
//! `config.captcha = true` and the play page injects the widget using the site key that the
//! public campaign payload exposes.

use crate::error::AppError;
use serde::Deserialize;
use std::time::Duration;

/// The public site key, when the platform has configured one. The play page renders the widget
/// only when this is `Some` — a tenant cannot invent its own.
pub fn site_key() -> Option<String> {
    std::env::var("TURNSTILE_SITE_KEY")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn secret() -> Option<String> {
    std::env::var("TURNSTILE_SECRET")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Does this campaign's stored config ask for a captcha?
pub fn required_for(config: &serde_json::Value) -> bool {
    match config.get("captcha") {
        Some(serde_json::Value::Bool(true)) => true,
        Some(serde_json::Value::String(s)) => s == "true" || s == "required",
        _ => false,
    }
}

#[derive(Deserialize)]
struct SiteVerify {
    success: bool,
    #[serde(default)]
    #[allow(dead_code)]
    error_codes: Vec<String>,
}

/// Verify one token. `Err` is the refusal the caller returns to the participant; `Ok` is a pass.
///
/// A network failure to Cloudflare is a REFUSAL (fail closed): we cannot claim a human was
/// verified when we never asked. The sentence tells the participant to retry, which is true.
pub async fn verify(
    http: &reqwest::Client,
    token: Option<&str>,
    remote_ip: Option<&str>,
) -> Result<(), AppError> {
    let Some(secret) = secret() else {
        return Err(AppError::ServiceUnavailable(
            "This campaign asks visitors to confirm they are human, but the site has no \
             verification key configured yet. Ask the workspace owner to finish the setup."
                .to_string(),
        ));
    };
    let token = token
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            AppError::BadRequest(
                "Complete the human check, then press the action again.".to_string(),
            )
        })?;

    let mut form = vec![("secret", secret), ("response", token.to_string())];
    if let Some(ip) = remote_ip.map(str::trim).filter(|v| !v.is_empty()) {
        form.push(("remoteip", ip.to_string()));
    }

    let answer = http
        .post("https://challenges.cloudflare.com/turnstile/v0/siteverify")
        .timeout(Duration::from_secs(6))
        .form(&form)
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "turnstile siteverify unreachable - refusing (fail closed)");
            AppError::ServiceUnavailable(
                "We could not confirm the human check just now. Please try again in a moment."
                    .to_string(),
            )
        })?;

    if !answer.status().is_success() {
        tracing::warn!(status = %answer.status(), "turnstile siteverify answered non-2xx - refusing");
        return Err(AppError::ServiceUnavailable(
            "We could not confirm the human check just now. Please try again in a moment."
                .to_string(),
        ));
    }

    let body: SiteVerify = answer.json().await.map_err(|e| {
        tracing::warn!(error = %e, "turnstile siteverify body was not JSON - refusing");
        AppError::ServiceUnavailable(
            "We could not confirm the human check just now. Please try again in a moment."
                .to_string(),
        )
    })?;

    if body.success {
        Ok(())
    } else {
        Err(AppError::BadRequest(
            "The human check did not pass. Refresh the page and try once more.".to_string(),
        ))
    }
}
