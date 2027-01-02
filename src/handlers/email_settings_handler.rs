//! System email provider settings (admin).
//!
//! The provider is a stored choice (`smtp | mailgun | sendgrid | sendiio`) held in
//! `admin_settings` key `email`. Credentials live in the database and are entered in the
//! admin panel — nothing is read from the process environment.
//!
//! Routes:
//!   GET  /api/v1/admin/email-settings       — current config, secrets masked
//!   PUT  /api/v1/admin/email-settings       — save (a masked secret never clobbers the stored one)
//!   POST /api/v1/admin/email-settings/test  — send a real test message

use crate::email_provider;
use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{extract::Query, extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};

/// The one string a masked secret is replaced with in responses.
const MASK: &str = "••••••••";

fn is_masked(v: &str) -> bool {
    v.is_empty() || v.chars().all(|c| c == '•' || c == '*')
}

/// The non-empty credential fields a stored mail row can carry: the two the panel writes, plus the
/// legacy names this app's own DB CHECK constraint also recognises.
const CREDENTIAL_FIELDS: [&str; 4] = ["api_key", "smtp_password", "password", "pass"];

/// `(credential_present, sealed)` for a STORED `admin_settings.email` row, read from the row's own
/// bytes instead of from the decrypted config.
///
/// `configured` says a provider is stored. It does NOT say the copy in the database is encrypted:
/// the row can be restored from a dump taken before sealing, or written by hand, and this app only
/// seals such a row on its next start. The console printed "Secrets are stored encrypted" as a flat
/// claim until 2026-10-16; both facts are now MEASURED here, through the same predicate the storage
/// layer uses, so the panel cannot disagree with the database. Fleet contract: WorkflowSwift's
/// `stored_credential_present`/`stored_credential_sealed` and CoreSwift's `stored`/`sealed`.
fn at_rest_posture(raw: &Value) -> (bool, bool) {
    let mut present = false;
    let mut all_sealed = true;
    for field in CREDENTIAL_FIELDS {
        let Some(v) = raw.get(field).and_then(Value::as_str) else {
            continue;
        };
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        present = true;
        if !crate::security::provider_key_crypto::is_encrypted(v) {
            all_sealed = false;
        }
    }
    // Nothing saved is not "sealed" either — there is no copy to describe.
    (present, present && all_sealed)
}

async fn load_row(state: &AppState) -> Option<Value> {
    sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(value, '{}'::jsonb) FROM admin_settings WHERE key = 'email'",
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
}

/// GET /api/v1/admin/email-settings
pub async fn get_email_settings(
    State(state): State<AppState>,
    _auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let value = load_row(&state).await;
    let cfg = value
        .as_ref()
        .map(|v| email_provider::EmailConfig::from_json(v, "smtp"));

    let last_send: Option<Value> = sqlx::query_scalar::<_, Value>(
        "SELECT value FROM admin_settings WHERE key = 'email_last_send'",
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    // Measured BEFORE the masking below rewrites the credential fields: the posture has to be read
    // off the stored row, and the mask is what replaces it in the response.
    let stored = value.clone().unwrap_or_else(|| json!({}));
    let (credential_present, sealed) = at_rest_posture(&stored);

    let mut out = value.unwrap_or_else(|| json!({}));
    if let Some(obj) = out.as_object_mut() {
        if obj.contains_key("api_key") {
            let set = cfg.as_ref().map(|c| !c.api_key.is_empty()).unwrap_or(false);
            obj.insert("api_key".into(), json!(if set { MASK } else { "" }));
            obj.insert("api_key_set".into(), json!(set));
        }
        if obj.contains_key("smtp_password") {
            let set = cfg
                .as_ref()
                .map(|c| !c.smtp_password.is_empty())
                .unwrap_or(false);
            obj.insert("smtp_password".into(), json!(if set { MASK } else { "" }));
            obj.insert("smtp_password_set".into(), json!(set));
        }
    }

    Ok(Json(json!({
        "config": out,
        "configured": cfg.as_ref().map(|c| c.is_configured()).unwrap_or(false),
        "provider": cfg.as_ref().map(|c| c.provider.clone()).unwrap_or_default(),
        "providers": email_provider::available(),
        "last_send": last_send,
        // At-rest posture of the SAVED row, PRINTED rather than asserted (kanban t_d1fcda7e).
        "credential_present": credential_present,
        "sealed": sealed,
        // FLEET MAILGUN ACCOUNT CAP guard (2026-12-29): the rolling-hour ceiling this app honours
        // (admin_settings.email.hourly_cap, default mail_cap::DEFAULT_HOURLY_CAP) and any active
        // provider STOP — printed so an operator can see WHY platform sends stopped.
        "hourly_cap": crate::mail_cap::hourly_cap(&state.db).await,
        "send_paused_until": crate::mail_cap::paused_until(&state.db)
            .await
            .map(|t| t.to_rfc3339()),
    })))
}

/// PUT /api/v1/admin/email-settings
pub async fn update_email_settings(
    State(state): State<AppState>,
    _auth: AuthenticatedUser,
    Json(mut body): Json<Value>,
) -> Result<Json<Value>, AppError> {
    let existing = load_row(&state).await.unwrap_or_else(|| json!({}));

    let obj = body
        .as_object_mut()
        .ok_or_else(|| AppError::BadRequest("Expected a JSON object".to_string()))?;

    for secret in ["api_key", "smtp_password"] {
        let incoming = obj.get(secret).and_then(|v| v.as_str()).unwrap_or("");
        if is_masked(incoming) {
            let kept = existing.get(secret).cloned().unwrap_or(json!(""));
            obj.insert(secret.to_string(), kept);
        }
    }
    obj.remove("api_key_set");
    obj.remove("smtp_password_set");

    // The operator's plan-request alert inbox (2026-11-09). Trimmed, and refused when it is not an
    // address, so a typo cannot silently swallow every buying alert; an empty value clears it — and
    // a cleared value means nothing is sent, which is the honest "not configured" state.
    if let Some(raw) = obj
        .get("operator_alert_email")
        .and_then(|v| v.as_str())
        .map(str::to_string)
    {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            obj.insert("operator_alert_email".into(), json!(""));
        } else if !trimmed.contains('@') || trimmed.split_whitespace().count() != 1 {
            return Err(AppError::BadRequest(
                "operator_alert_email: that is not an email address, so nothing was saved."
                    .to_string(),
            ));
        } else {
            obj.insert("operator_alert_email".into(), json!(trimmed));
        }
    }

    // FLEET MAILGUN ACCOUNT CAP guard (2026-12-29): the optional rolling-hour ceiling this app
    // spends against the shared Mailgun account cap. Refused at the write when it is not a
    // positive whole number, so a typo cannot silently leave the default in force.
    if let Some(raw) = obj.get("hourly_cap") {
        let ok = raw.as_i64().is_some_and(|n| n > 0 && n <= 1000);
        if !ok {
            return Err(AppError::BadRequest(
                "hourly_cap: must be a positive whole number of platform sends per rolling hour, \
                 so nothing was saved."
                    .to_string(),
            ));
        }
    }

    if let Some(p) = body.get("provider").and_then(|v| v.as_str()) {
        let valid = email_provider::available()
            .iter()
            .any(|v| v.get("value").and_then(|x| x.as_str()) == Some(p));
        if !valid {
            return Err(AppError::BadRequest(format!(
                "Unknown email provider '{p}'. Use one of the values served by GET /api/v1/admin/email-settings."
            )));
        }
    }

    // The endpoint in this body is used as the FULL request URL for mailgun/sendgrid/sendiio (and
    // the smtp_host as the socket target), by any authenticated caller of this route — gate it at
    // the source as well as at send time (kanban t_f3c75b2a).
    email_provider::gate_config_json(&state.db, &body, "smtp")
        .await
        .map_err(|reason| {
            AppError::BadRequest(format!(
                "Email endpoint refused by security policy: {}",
                reason
            ))
        })?;

    // The credential is SEALED before it reaches the database (kanban t_a794cb09). This row holds
    // the fleet-wide Mailgun private key and used to be written in the clear, so a dump or a
    // read-only psql handed out a working key for every fleet domain.
    email_provider::seal_config_secrets(&state.db, &mut body)
        .await
        .map_err(|e| AppError::Internal(format!("Failed to seal email credentials: {}", e)))?;

    sqlx::query(
        "INSERT INTO admin_settings (key, value, description, updated_at)
         VALUES ('email', $1::jsonb, 'Global system email provider (admin-editable)', NOW())
         ON CONFLICT (key) DO UPDATE SET value = $1::jsonb, updated_at = NOW()",
    )
    .bind(&body)
    .execute(&state.db)
    .await
    .map_err(|e| AppError::Internal(format!("Failed to save email settings: {e}")))?;

    Ok(Json(json!({ "success": true })))
}

/// POST /api/v1/admin/email-settings/test — real send, returns the provider's true answer.
/// Optional explicit recipient for the "Send test email" button: `POST …/email-settings/test?to=<addr>`.
///
/// Absent, the test goes to the signed-in admin's own address — behaviour unchanged. Added
/// 2026-10-10 (test-mail-hygiene): an automated fleet probe must be able to aim the test at a
/// disposable mailbox, because otherwise every probe run mails whatever inbox the admin owns.
#[derive(Deserialize)]
pub struct TestRecipientQuery {
    pub to: Option<String>,
}

/// The recipient of an admin test send: an explicit `?to=`, else the caller's OWN sign-in address.
///
/// A literal address is NEVER a fallback (test-mail hygiene): an empty sign-in address used to fall
/// back to a hardcoded inbox, so a test press could mail an address the fleet does not own. It is a
/// refusal the operator can act on instead, and it says how to aim the test explicitly.
fn test_recipient(explicit: Option<&str>, own: &str) -> Result<String, AppError> {
    let picked = explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| own.trim());
    if picked.is_empty() {
        return Err(AppError::BadRequest(
            "No inbox to aim the test at: your sign-in address could not be read, so no message was \
             sent. Sign in again, or name a recipient explicitly with ?to=<address>."
                .to_string(),
        ));
    }
    if !picked.contains('@') {
        return Err(AppError::BadRequest(
            "That is not a usable email address, so nothing was sent.".to_string(),
        ));
    }
    Ok(picked.to_string())
}

pub async fn test_email_settings(
    State(state): State<AppState>,
    Query(q): Query<TestRecipientQuery>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    // Reads the SAME row this route's GET and PUT use (the fleet-wide `admin_settings.email`): a
    // test-send that silently used a tenant override would report on a config the panel is not
    // showing. The tenant override was retired (kanban t_123b886b, see `email_provider`).
    let Some(cfg) = email_provider::resolve(&state.db).await else {
        return Ok(Json(json!({
            "success": false,
            "detail": "Global email provider not configured — save provider + credentials first."
        })));
    };

    let to = test_recipient(q.to.as_deref(), &auth.email)?;

    // The SAME record the customer send funnel writes, so a test press and a real customer mail are
    // read off one line. A recipient that cannot receive mail is WITHHELD by `deliver` (it answers
    // Ok), so the withheld case is decided here and reported as its own outcome — the test-mail-hygiene
    // rule: never hand a test address to the provider, and never call a withheld send a delivery.
    let subject = "IncentiveSwift System Email Test";
    let outcome = email_provider::deliver(
        &state.db,
        &cfg,
        &to,
        subject,
        "This is a test of the IncentiveSwift system email provider.\n\nIf you received it, sending works.\n\n- IncentiveSwift",
        None,
        // A provider test send is transactional: it proves the transport, and it must never be blocked by
        // an opt-out for the address the operator deliberately chose to test with.
        crate::compliance::TRANSACTIONAL,
    )
    .await;

    // Decided BEFORE the outcome is read (measured 2026-10-18): `deliver` refuses the RFC-2606 class
    // with `Err("recipient-refused: …")` and the fleet-harness class with `Ok(())`, so keying this on
    // `Ok` alone answered "not sent — the customer received nothing" for a test the operator had
    // aimed at a reserved address on purpose. A non-send is answered as WITHELD, whichever arm fired.
    if crate::email::recipient_is_undeliverable(&to) {
        crate::email::record_withheld(&state.db, &to, subject, "recipient cannot receive mail")
            .await;
        return Ok(Json(json!({
            "success": false,
            "withheld": true,
            "provider": cfg.provider,
            "to": to,
            "detail": "Withheld: this address cannot receive mail, so no message was sent. Point the test at a real inbox to prove delivery."
        })));
    }

    match outcome {
        Ok(crate::email::SendOutcome::Queued) => {
            crate::email::record_last_send(&state.db, &to, subject, true, "").await;
            Ok(Json(json!({
                "success": true,
                "provider": cfg.provider,
                "to": to,
                "detail": format!("{} accepted the message", cfg.provider)
            })))
        }
        Ok(crate::email::SendOutcome::Withheld { reason, .. }) => {
            crate::email::record_withheld(&state.db, &to, subject, &reason).await;
            Ok(Json(json!({
                "success": false,
                "withheld": true,
                "provider": cfg.provider,
                "to": to,
                "detail": format!("Withheld: {reason}")
            })))
        }
        Err(e) => {
            crate::email::record_last_send(&state.db, &to, subject, false, &e).await;
            Ok(Json(json!({
                "success": false,
                "provider": cfg.provider,
                "to": to,
                "detail": e
            })))
        }
    }
}

/// `GET /api/v1/admin/email-log` — the last 50 transactional sends this installation attempted.
///
/// The Email Provider panel's "last email" line answers only the most recent attempt; this is the
/// history beside it (migration zz_is15), so a credentials mail the provider refused at signup is
/// still readable after any later message succeeds. `withheld` rows are reserved/harness recipients
/// that were never attempted — a NON-SEND, not a provider refusal.
///
/// Mounted under `/api/v1/admin/*`, so `security::auth::admin_guard` gates it before this handler.
///
/// HARNESS ROWS ARE NOT IN THE LIST (2026-10-23). Every fleet probe signup writes one `withheld` row,
/// so the tail was 49/50 harness addresses when measured live on this app — the history could not
/// answer the question its own doc comment says it exists for ("did that customer ever get their
/// password?"), because real attempts had been pushed out of the window by rows that were never sends.
/// The tail now lists only attempts that went to a real address, and `withheld_7d` counts the harness
/// rows that are not shown, so nothing is silently dropped.
///
/// A DO-NOT-MAIL REFUSAL IS NOT A PROBE (2026-12-07, fleet parity: FunnelSwift 2026-11-22, MissedCall
/// 0038290). The exclusion above was written as `status <> 'withheld'`, which ALSO hid every refusal
/// the compliance gate writes for a real recipient: a customer who clicked unsubscribe, or one whose
/// address hard-bounced and landed on the list by itself. Measured live on this app before the change:
/// `probe-plan-…@euploading.com` sat in `email_send_log` as `withheld — hard_bounce`, was counted into
/// `withheld_7d`, and the panel's own sentence told the operator the whole bucket was reserved test
/// addresses and "none of them were attempts" — i.e. the one refusal an operator must act on was the
/// one the screen explained away. The tail now INCLUDES them, `opt_out_7d` counts them apart, and
/// `withheld_7d` keeps its old meaning (reserved/harness rows, which really are not attempts).
///
/// Rows written before this change named their reason without the phrase (`withheld: hard_bounce`),
/// so the filter admits any `withheld` row whose detail is NOT one of the two probe reasons, and the
/// SAME rule decides `opt_out_7d` and each row's `opt_out` flag — the count, the list and the badge
/// can never disagree.
pub async fn email_log(State(state): State<AppState>) -> Result<Json<Value>, AppError> {
    use sqlx::Row;
    let rows = sqlx::query(
        "SELECT to_email, subject, status, detail, created_at FROM email_send_log \
         WHERE status <> 'withheld' \
            OR detail LIKE '%do-not-mail list%' \
            OR (status = 'withheld' \
                AND COALESCE(detail, '') NOT LIKE '%fleet harness address%' \
                AND COALESCE(detail, '') NOT LIKE '%cannot receive mail%') \
         ORDER BY created_at DESC LIMIT 50",
    )
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let sends: Vec<Value> = rows
        .iter()
        .map(|r| {
            let status: String = r.get("status");
            let detail: Option<String> = r.get("detail");
            let d = detail.as_deref().unwrap_or("");
            // The two reasons that mean "this address can never receive mail": a probe/harness
            // recipient or an RFC-2606 reserved name. Every other `withheld` row is a refusal for a
            // real person, and the screen must say so.
            let opt_out = status == "withheld"
                && !d.contains("fleet harness address")
                && !d.contains("cannot receive mail");
            json!({
                "to": r.get::<String, _>("to_email"),
                "subject": r.get::<Option<String>, _>("subject"),
                "status": status,
                "detail": detail,
                "opt_out": opt_out,
                "at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at").to_rfc3339(),
            })
        })
        .collect();
    let (withheld, opt_out): (i64, i64) = sqlx::query(
        "SELECT \
           COUNT(*) FILTER (WHERE COALESCE(detail, '') LIKE '%fleet harness address%' \
                               OR COALESCE(detail, '') LIKE '%cannot receive mail%')::bigint AS probes, \
           COUNT(*) FILTER (WHERE COALESCE(detail, '') NOT LIKE '%fleet harness address%' \
                               AND COALESCE(detail, '') NOT LIKE '%cannot receive mail%')::bigint \
             AS opt_out \
         FROM email_send_log \
         WHERE status = 'withheld' AND created_at > NOW() - INTERVAL '7 days'",
    )
    .fetch_one(&state.db)
    .await
    .map(|r| (r.get::<i64, _>("probes"), r.get::<i64, _>("opt_out")))
    .unwrap_or((0, 0));
    Ok(Json(
        json!({ "sends": sends, "withheld_7d": withheld, "opt_out_7d": opt_out }),
    ))
}

/// `POST /api/v1/admin/email-log/send-reset` — the operator's "this customer never got in" action.
///
/// The send history above answers *what left this installation*; it gave the operator nothing to DO
/// when a customer says the credentials mail never arrived. Telling that customer to use "forgot
/// password" cannot work — they receive no mail from this app at all, so that flow fails the same way.
///
/// This mints a fresh one-hour token for the account behind the address the operator clicked and
/// sends the app's own `password_reset` template through the same sender the public flow uses, so
/// branding, templates and the reserved-address withhold all behave identically. Parity with the
/// arms FunnelSwift (`email_template_handler::admin_send_reset`) and ADASwift
/// (`email_queue_handler`) shipped on 2026-10-31.
///
/// Body: `{"email": "<address>"}`. Every arm that is not a server fault answers 200 with a plain
/// sentence; `sent` is true only when the provider hand-off actually happened.
#[derive(Debug, Deserialize)]
pub struct SendResetForLogRequest {
    pub email: String,
}

pub async fn send_reset_for_log(
    State(state): State<AppState>,
    Json(req): Json<SendResetForLogRequest>,
) -> Result<Json<Value>, AppError> {
    use sqlx::Row;
    let wanted = req.email.trim().to_lowercase();
    if wanted.is_empty() {
        return Err(AppError::BadRequest(
            "An email address is required.".to_string(),
        ));
    }

    // The ACCOUNT the address belongs to, read by the same key the public forgot-password arm uses,
    // so the operator's click and the customer's own request mint from the same place.
    let found = sqlx::query(
        "SELECT id, coalesce(name, '') AS name, email FROM accounts WHERE lower(email) = $1",
    )
    .bind(&wanted)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = found else {
        return Ok(Json(json!({
            "sent": false,
            "reason": "no_account",
            "message": "No account uses that address, so there is nobody to send sign-in help to.",
        })));
    };
    let account_id: uuid::Uuid = row.get("id");
    let account_name: String = row.get("name");
    let to: String = row.get("email");

    let token = uuid::Uuid::new_v4().to_string();
    let expires_at = chrono::Utc::now() + chrono::Duration::hours(1);
    // Retire any token the customer is still holding, exactly like `forgot_password`'s sibling arm in
    // the other five apps: two live reset links for one account is a support-call generator.
    sqlx::query(
        "UPDATE password_resets SET used = true, used_at = now() \
          WHERE account_id = $1 AND used = false",
    )
    .bind(account_id)
    .execute(&state.db)
    .await
    .ok();
    sqlx::query("INSERT INTO password_resets (account_id, token, expires_at) VALUES ($1, $2, $3)")
        .bind(account_id)
        .bind(crate::security::reset_token::hash(&token))
        .bind(expires_at)
        .execute(&state.db)
        .await?;

    // Decided BEFORE the attempt, because `send_reset_email` reports a deliberately-withheld message
    // as `Ok(())` (nothing was attempted, so nothing failed). Reading the flag afterwards would let
    // the panel tell the operator "on its way" for mail that never left.
    let undeliverable = crate::email::recipient_is_undeliverable(&to);
    let attempt =
        crate::email::send_reset_email(&state.db, account_id, &to, &token, &account_name).await;

    if undeliverable {
        return Ok(Json(json!({
            "sent": false,
            "withheld": true,
            "reason": "reserved_address",
            "message": format!(
                "{to} is a reserved test address that can never receive mail, so nothing was sent. A one-hour reset link was still issued for it."
            ),
        })));
    }
    match attempt {
        Ok(()) => Ok(Json(json!({
            "sent": true,
            "message": format!("A one-hour reset link is on its way to {to}."),
        }))),
        Err(e) => Ok(Json(json!({
            "sent": false,
            "reason": "send_failed",
            "message": format!(
                "The provider refused the message: {}",
                e.chars().take(200).collect::<String>()
            ),
        }))),
    }
}

/// The operator's own message: one plain-text email to one address, sent from the PLATFORM
/// sender (the `admin_settings.email` provider), not from any tenant's mail server.
///
/// It goes through the SAME seam every system mail uses — `email::send_email_request_outcome` — so
/// the shared-provider hourly cap, the do-not-mail list (`email_suppressions`), the fleet-harness
/// address withhold and the delivery log (`email_send_log`) all apply to it exactly as they do to
/// app mail. Nothing here is a second sender.
///
/// Body: `{"to": "...", "subject": "...", "body": "..."}` — `body` is PLAIN TEXT (the box is not
/// an HTML editor; the markup is escaped before it becomes HTML).
#[derive(Debug, Deserialize)]
pub struct SendSystemEmailRequest {
    pub to: String,
    pub subject: String,
    pub body: String,
}

/// Plain text → escaped HTML: blank lines split paragraphs, single newlines become `<br>`.
/// Angle brackets in the operator's text arrive as text, never as live markup.
fn compose_html(body: &str) -> String {
    let esc = |s: &str| crate::branding::escape_html(s).replace('\n', "<br>");
    body.split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| format!("<p>{}</p>", esc(p)))
        .collect::<Vec<_>>()
        .join("")
}

/// POST /api/v1/admin/system-email — admin only (`/api/v1/admin/*` is the operator gate).
pub async fn send_system_email(
    State(state): State<AppState>,
    Json(req): Json<SendSystemEmailRequest>,
) -> Result<Json<Value>, AppError> {
    let to = req.to.trim().to_ascii_lowercase();
    if to.is_empty()
        || !to.contains('@')
        || to.starts_with('@')
        || to.ends_with('@')
        || to.len() > 320
    {
        return Err(AppError::BadRequest(
            "A recipient email address is required.".to_string(),
        ));
    }
    let subject = req.subject.trim().to_string();
    if subject.is_empty() {
        return Err(AppError::BadRequest("A subject is required.".to_string()));
    }
    if subject.chars().count() > 300 {
        return Err(AppError::BadRequest(
            "The subject is too long — keep it under 300 characters.".to_string(),
        ));
    }
    let body = req.body.trim().to_string();
    if body.is_empty() {
        return Err(AppError::BadRequest(
            "A message body is required.".to_string(),
        ));
    }
    if body.chars().count() > 20_000 {
        return Err(AppError::BadRequest(
            "The message is too long — keep it under 20,000 characters.".to_string(),
        ));
    }

    // The audience: one address, so the plain-text body IS the text part.
    let html = compose_html(&body);
    tracing::info!(to = %to, subject = %subject, "admin system email requested");

    match crate::email::send_email_request_outcome(&state.db, &to, &subject, &body, &html).await {
        Ok(crate::email::SendOutcome::Queued) => Ok(Json(json!({
            "sent": true,
            "message": format!("Message queued to {to} from the platform sender."),
        }))),
        Ok(crate::email::SendOutcome::Withheld { code, reason }) => Ok(Json(json!({
            "sent": false,
            "withheld": true,
            "reason": code,
            "message": format!("Nothing was sent — {reason}."),
        }))),
        Err(e) => Ok(Json(json!({
            "sent": false,
            "reason": "send_failed",
            "message": format!(
                "The provider refused the message: {}",
                e.chars().take(200).collect::<String>()
            ),
        }))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_send_never_falls_back_to_a_literal_inbox() {
        // The live defect: an empty sign-in address fell back to a hardcoded inbox.
        assert!(test_recipient(None, "").is_err());
        assert!(test_recipient(None, "   ").is_err());
        assert!(test_recipient(None, "not-an-address").is_err());
        assert!(test_recipient(Some("   "), "").is_err());
        // The caller's own address is the recipient when nothing is named.
        assert_eq!(
            test_recipient(None, " probe@example.invalid ").unwrap(),
            "probe@example.invalid"
        );
        // An explicit recipient wins over the caller's own address.
        assert_eq!(
            test_recipient(Some("aim@example.invalid"), "me@example.invalid").unwrap(),
            "aim@example.invalid"
        );
    }

    #[test]
    fn at_rest_posture_reads_the_stored_row_and_can_say_no() {
        // Nothing saved: no credential, so not sealed either.
        assert_eq!(at_rest_posture(&json!({})), (false, false));
        assert_eq!(
            at_rest_posture(&json!({"api_key": "", "smtp_password": "   "})),
            (false, false)
        );
        // A legacy plaintext row: present and NOT sealed — the arm the old panel could not state.
        assert_eq!(
            at_rest_posture(&json!({"api_key": "SG.plaintext"})),
            (true, false)
        );
        // A sealed row: present and sealed.
        assert_eq!(
            at_rest_posture(&json!({"api_key": "enc:v1:AAAA"})),
            (true, true)
        );
        // One plaintext field beside a sealed one makes the row NOT sealed.
        assert_eq!(
            at_rest_posture(&json!({"api_key": "enc:v1:AAAA", "smtp_password": "hunter2"})),
            (true, false)
        );
        // The legacy field names are credentials too.
        assert_eq!(
            at_rest_posture(&json!({"password": "hunter2"})),
            (true, false)
        );
    }
}
