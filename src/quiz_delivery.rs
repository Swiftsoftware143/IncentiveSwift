//! Quiz → CRM activation (ARCHITECTURE.md D3, card t_de9af479).
//!
//! The rule this module exists to enforce: **a visitor never waits on somebody else's server**.
//! Submitting a quiz writes the session row and ONE delivery job; a 30-second worker posts it,
//! retries with backoff, and leaves the last error on the row so the console can show it. The
//! destination is data (a row in `quiz_integrations`), never a constant in source: pointing leads at
//! a different CRM or webhook is an edit on a screen, not a migration.
//!
//! The envelope is the fleet contract (`docs/fleet-outbound-integration-contract-20261207.md`) so
//! every app sends the same shape: event, event_id (idempotency), workspace_id, occurred_at,
//! person, score, tags, answers (human labels), data (mapped fields), source_app, metadata (ids).
//!
//! Deleting this file removes the worker, the three endpoints and the enqueue call; the tables stay
//! (they are history, and history is never deleted by a code change).

use crate::error::AppError;
use crate::quiz_defs::checksum_public;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use hmac::{Hmac, Mac};
use serde_json::{json, Map, Value};
use sha2::Sha256;
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// The fleet's own intake today. A row may override it; nothing in the source is written twice.
pub const DEFAULT_N8N_WEBHOOK: &str =
    "https://n8n.mcontrol.fyi/webhook/incentiveswift-quiz-completed";

/// Five attempts, then the job is dead and stays visible: 1m, 5m, 30m, 2h, 6h (contract §5).
const RETRY_SECONDS: [i64; 5] = [60, 300, 1800, 7200, 21600];
const MAX_ATTEMPTS: i32 = 5;
const WORKER_TICK_SECS: u64 = 30;
const WORKER_BATCH: usize = 10;

// ── the config row ───────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Integration {
    pub destination: String,
    pub destination_url: Option<String>,
    pub core_crm_url: Option<String>,
    pub has_core_crm_key: bool,
    pub has_secret: bool,
    pub crm_mapping: Value,
    pub last_test_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_test_ok: Option<bool>,
    pub last_test_message: Option<String>,
}

impl Integration {
    /// Where an envelope for this config is posted. `None` = nothing is sent.
    fn target(&self) -> Option<&str> {
        match self.destination.as_str() {
            "off" => None,
            "n8n" => Some(
                self.destination_url
                    .as_deref()
                    .filter(|u| !u.trim().is_empty())
                    .unwrap_or(DEFAULT_N8N_WEBHOOK),
            ),
            "webhook" => self
                .destination_url
                .as_deref()
                .filter(|u| !u.trim().is_empty()),
            "core_crm" => self
                .core_crm_url
                .as_deref()
                .filter(|u| !u.trim().is_empty()),
            _ => None,
        }
    }
}

async fn load_integration(pool: &PgPool, quiz_id: Uuid) -> Result<Option<Integration>, AppError> {
    let row = sqlx::query(
        "SELECT destination, destination_url, core_crm_url,
                (core_crm_api_key IS NOT NULL AND core_crm_api_key <> '') AS has_key,
                (webhook_secret IS NOT NULL AND webhook_secret <> '') AS has_secret,
                crm_mapping, last_test_at, last_test_ok, last_test_message
           FROM quiz_integrations WHERE quiz_id = $1",
    )
    .bind(quiz_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| Integration {
        destination: r.get::<String, _>("destination"),
        destination_url: r.get::<Option<String>, _>("destination_url"),
        core_crm_url: r.get::<Option<String>, _>("core_crm_url"),
        has_core_crm_key: r.get::<bool, _>("has_key"),
        has_secret: r.get::<bool, _>("has_secret"),
        crm_mapping: r.get::<Value, _>("crm_mapping"),
        last_test_at: r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_test_at"),
        last_test_ok: r.get::<Option<bool>, _>("last_test_ok"),
        last_test_message: r.get::<Option<String>, _>("last_test_message"),
    }))
}

async fn quiz_for_campaign(
    pool: &PgPool,
    campaign_id: Uuid,
) -> Result<Option<(Uuid, Uuid)>, AppError> {
    Ok(sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, tenant_id FROM quizzes WHERE campaign_id = $1",
    )
    .bind(campaign_id)
    .fetch_optional(pool)
    .await?)
}

// ── operator endpoints ───────────────────────────────────────────────────────────────────────────

/// Everything the Integrations tab needs in one read: the saved config (never the key itself, only
/// whether one is stored), the quiz's own fields for the left-hand column, and the recent jobs.
pub async fn get_integration(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let (quiz_id, _tenant) = quiz_for_campaign(&state.db, campaign.id)
        .await?
        .ok_or_else(|| AppError::NotFound("This campaign has no quiz yet.".into()))?;
    let cfg = load_integration(&state.db, quiz_id).await?;
    let draft = sqlx::query_scalar::<_, Value>(
        "SELECT schema FROM quiz_versions
          WHERE quiz_id = $1 AND published_at IS NULL
          ORDER BY version_number DESC LIMIT 1",
    )
    .bind(quiz_id)
    .fetch_optional(&state.db)
    .await?;
    // The mapping lives INSIDE the versioned document (David, 2027-01-01). A quiz whose draft has
    // no `crm_mapping` key has never saved one there, so the legacy per-quiz row still answers.
    let mapping = crate::quiz_defs::draft_crm_mapping(&state.db, quiz_id)
        .await?
        .unwrap_or_else(|| {
            cfg.as_ref()
                .map(|c| c.crm_mapping.clone())
                .unwrap_or_else(|| json!({}))
        });
    let questions = question_sources(draft.as_ref());
    let jobs = recent_jobs(&state.db, quiz_id).await?;
    Ok(Json(json!({
        "campaign": campaign.name,
        "campaign_slug": campaign.slug,
        "quiz_id": quiz_id,
        "default_webhook": DEFAULT_N8N_WEBHOOK,
        "integration": match cfg {
            Some(c) => json!({
                "destination": c.destination,
                "destination_url": c.destination_url,
                "core_crm_url": c.core_crm_url,
                "has_core_crm_key": c.has_core_crm_key,
                "has_secret": c.has_secret,
                "crm_mapping": mapping,
                "last_test_at": c.last_test_at,
                "last_test_ok": c.last_test_ok,
                "last_test_message": c.last_test_message,
            }),
            None => json!({
                "destination": "off",
                "destination_url": Value::Null,
                "core_crm_url": Value::Null,
                "has_core_crm_key": false,
                "has_secret": false,
                "crm_mapping": mapping,
                "last_test_at": Value::Null,
                "last_test_ok": Value::Null,
                "last_test_message": Value::Null,
            }),
        },
        "question_sources": questions,
        "deliveries": jobs,
        "guide": "The left column is what this quiz knows; the right column is where a field lands in your CRM. Saving only changes the plan — nothing is sent until a visitor finishes the quiz, and then it is sent by a background job so the visitor never waits.",
    })))
}

fn question_sources(draft: Option<&Value>) -> Value {
    let mut out = vec![
        json!({"key": "email", "label": "Email", "hint": "The lead's email address."}),
        json!({"key": "first_name", "label": "First name", "hint": "The lead's first name."}),
        json!({"key": "last_name", "label": "Last name", "hint": "The lead's last name."}),
        json!({"key": "phone", "label": "Phone", "hint": "The lead's phone number."}),
        json!({"key": "score", "label": "Result score", "hint": "The points this lead collected."}),
        json!({"key": "result", "label": "Result", "hint": "The branch the lead ended on."}),
    ];
    if let Some(doc) = draft {
        if let Some(steps) = doc.get("steps").and_then(Value::as_object) {
            for (id, step) in steps {
                out.push(json!({
                    "key": id,
                    "label": step.get("text").and_then(Value::as_str).unwrap_or("(untitled question)"),
                    "hint": "This question's answer, in the lead's own words.",
                }));
            }
        }
    }
    Value::Array(out)
}

async fn recent_jobs(pool: &PgPool, quiz_id: Uuid) -> Result<Value, AppError> {
    let rows = sqlx::query(
        "SELECT j.id, j.kind, j.status, j.attempts, j.last_error, j.last_status_code,
                j.created_at, j.sent_at, j.next_attempt_at, s.lead_email
           FROM quiz_delivery_jobs j
           JOIN quiz_sessions s ON s.id = j.session_id
           JOIN quiz_versions v ON v.id = s.quiz_version_id
          WHERE v.quiz_id = $1
          ORDER BY j.created_at DESC LIMIT 20",
    )
    .bind(quiz_id)
    .fetch_all(pool)
    .await?;
    Ok(Value::Array(
        rows.into_iter()
            .map(|r| {
                json!({
                    "id": r.get::<Uuid, _>("id"),
                    "kind": r.get::<String, _>("kind"),
                    "status": r.get::<String, _>("status"),
                    "attempts": r.get::<i32, _>("attempts"),
                    "last_error": r.get::<Option<String>, _>("last_error"),
                    "last_status_code": r.get::<Option<i32>, _>("last_status_code"),
                    "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
                    "sent_at": r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("sent_at"),
                    "next_attempt_at": r.get::<chrono::DateTime<chrono::Utc>, _>("next_attempt_at"),
                    "lead_email": r.get::<Option<String>, _>("lead_email"),
                })
            })
            .collect(),
    ))
}

/// PUT /api/v1/campaigns/{slug}/quiz-integration — save where leads go.
///
/// Secrets are write-only: an absent key keeps the stored one, `""` clears it. The API key and the
/// webhook secret are sealed before they touch the row (PII/secrets rule), and the response says
/// only whether one exists.
pub async fn put_integration(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let (quiz_id, tenant_id) = quiz_for_campaign(&state.db, campaign.id)
        .await?
        .ok_or_else(|| AppError::NotFound("This campaign has no quiz yet.".into()))?;

    let destination = body
        .get("destination")
        .and_then(Value::as_str)
        .unwrap_or("off")
        .trim()
        .to_string();
    if !matches!(destination.as_str(), "off" | "n8n" | "webhook" | "core_crm") {
        return Err(AppError::BadRequest(
            "Choose one destination: off, the fleet webhook, your own webhook, or CoreSwift."
                .into(),
        ));
    }
    let text = |key: &str| -> Option<String> {
        body.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let mapping = match body.get("crm_mapping") {
        Some(Value::Object(m)) => Value::Object(m.clone()),
        Some(Value::Null) | None => json!({}),
        _ => {
            return Err(AppError::BadRequest(
                "The field mapping must be an object of source key → CRM field.".into(),
            ))
        }
    };
    // Mapping keys are this quiz's own question ids (or one of the six lead keys). Refuse anything
    // else here rather than storing a plan that can never fire.
    let known = question_sources(
        sqlx::query_scalar::<_, Value>(
            "SELECT schema FROM quiz_versions WHERE quiz_id = $1 AND published_at IS NULL
              ORDER BY version_number DESC LIMIT 1",
        )
        .bind(quiz_id)
        .fetch_optional(&state.db)
        .await?
        .as_ref(),
    );
    let known_keys: Vec<String> = known
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.get("key").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if let Value::Object(m) = &mapping {
        for key in m.keys() {
            if !known_keys.iter().any(|k| k == key) {
                return Err(AppError::BadRequest(format!(
                    "'{key}' is not a question or lead field of this quiz, so a mapping for it could never fire."
                )));
            }
        }
    }

    // Write-only secrets: absent = keep, "" = clear, a value = seal.
    let key_action = body.get("core_crm_api_key").and_then(Value::as_str);
    let secret_action = body.get("webhook_secret").and_then(Value::as_str);

    let existing = load_integration(&state.db, quiz_id).await?;
    let sealed_key: Option<String> = match key_action {
        Some("") => None,
        Some(v) => Some(crate::secret_box::seal(tenant_id, v.trim())?),
        None if existing.as_ref().is_some_and(|e| e.has_core_crm_key) => {
            sqlx::query_scalar("SELECT core_crm_api_key FROM quiz_integrations WHERE quiz_id = $1")
                .bind(quiz_id)
                .fetch_optional(&state.db)
                .await?
                .flatten()
        }
        None => None,
    };
    let sealed_secret: Option<String> = match secret_action {
        Some("") => None,
        Some(v) => Some(crate::secret_box::seal(tenant_id, v.trim())?),
        None if existing.as_ref().is_some_and(|e| e.has_secret) => {
            sqlx::query_scalar("SELECT webhook_secret FROM quiz_integrations WHERE quiz_id = $1")
                .bind(quiz_id)
                .fetch_optional(&state.db)
                .await?
                .flatten()
        }
        None => None,
    };

    if destination == "core_crm" && text("core_crm_url").is_none() && sealed_key.is_none() {
        return Err(AppError::BadRequest(
            "To send to CoreSwift, paste the workspace's API key first.".into(),
        ));
    }
    if destination == "webhook" && text("destination_url").is_none() {
        return Err(AppError::BadRequest(
            "To use your own webhook, paste the URL it should post to.".into(),
        ));
    }

    // The field mapping is written INTO the draft version's schema (versioned with the questions
    // it names), never into the legacy per-quiz column.
    crate::quiz_defs::set_draft_crm_mapping(&state.db, quiz_id, tenant_id, &mapping).await?;

    sqlx::query(
        "INSERT INTO quiz_integrations
           (tenant_id, quiz_id, destination, destination_url, core_crm_url, core_crm_api_key,
            webhook_secret)
         VALUES ($1,$2,$3,$4,$5,$6,$7)
         ON CONFLICT (quiz_id) DO UPDATE SET
            destination = EXCLUDED.destination,
            destination_url = EXCLUDED.destination_url,
            core_crm_url = EXCLUDED.core_crm_url,
            core_crm_api_key = EXCLUDED.core_crm_api_key,
            webhook_secret = EXCLUDED.webhook_secret,
            updated_at = now()",
    )
    .bind(tenant_id)
    .bind(quiz_id)
    .bind(&destination)
    .bind(text("destination_url"))
    .bind(text("core_crm_url"))
    .bind(&sealed_key)
    .bind(&sealed_secret)
    .execute(&state.db)
    .await?;

    Ok(Json(json!({
        "saved": true,
        "destination": destination,
        "has_core_crm_key": sealed_key.is_some(),
        "has_secret": sealed_secret.is_some(),
        "mapped_fields": mapping.as_object().map(|m| m.len()).unwrap_or(0),
    })))
}

/// POST /api/v1/campaigns/{slug}/quiz-integration/test — one call to the destination, in words.
///
/// For CoreSwift this reads the field catalogue (`GET /api/external/contact-fields`), which is both
/// a real authentication test and the right-hand column of the mapper. For a webhook it posts one
/// `quiz.integration.test` envelope and reports the status the receiver answered.
pub async fn test_integration(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let (quiz_id, tenant_id) = quiz_for_campaign(&state.db, campaign.id)
        .await?
        .ok_or_else(|| AppError::NotFound("This campaign has no quiz yet.".into()))?;
    let cfg = load_integration(&state.db, quiz_id).await?.ok_or_else(|| {
        AppError::BadRequest("Save the connection first, then test it.".to_string())
    })?;

    // Unsaved form values may be tested directly, so the operator does not have to save a key just
    // to find out it is wrong.
    let override_key = body
        .get("core_crm_api_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let override_url = body
        .get("destination_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let override_crm_url = body
        .get("core_crm_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let (ok, message, fields) = match cfg.destination.as_str() {
        "core_crm" => {
            let base = override_crm_url
                .clone()
                .or_else(|| cfg.core_crm_url.clone())
                .unwrap_or_else(|| "https://coreswiftcrm.com".to_string());
            let key = match override_key.clone() {
                Some(k) => Some(k),
                None => sqlx::query_scalar::<_, Option<String>>(
                    "SELECT core_crm_api_key FROM quiz_integrations WHERE quiz_id = $1",
                )
                .bind(quiz_id)
                .fetch_optional(&state.db)
                .await?
                .flatten()
                .map(|sealed| crate::secret_box::open(tenant_id, &sealed)),
            };
            if let Some(key) = key {
                let url = format!("{}/api/external/contact-fields", base.trim_end_matches('/'));
                match state
                    .http_client
                    .get(&url)
                    .header("Authorization", format!("Bearer {key}"))
                    .timeout(std::time::Duration::from_secs(10))
                    .send()
                    .await
                {
                    Ok(resp) => {
                        let status = resp.status();
                        let text = resp.text().await.unwrap_or_default();
                        if status.is_success() {
                            let parsed: Value = serde_json::from_str(&text).unwrap_or(json!({}));
                            let fields = parsed.get("fields").cloned().unwrap_or(json!([]));
                            let n = fields.as_array().map(|a| a.len()).unwrap_or(0);
                            (
                                true,
                                format!("Connected — the CRM returned {n} field(s) for this key."),
                                fields,
                            )
                        } else if status.as_u16() == 401 || status.as_u16() == 403 {
                            (
                                false,
                                "The CRM refused this key. Check that it is the workspace's own API key and that it is still active.".to_string(),
                                Value::Null,
                            )
                        } else {
                            (
                                false,
                                format!("The CRM answered {} — {}.", status.as_u16(), short(&text)),
                                Value::Null,
                            )
                        }
                    }
                    Err(e) => (
                        false,
                        format!("Could not reach the CRM at {url}: {e}"),
                        Value::Null,
                    ),
                }
            } else {
                (
                    false,
                    "No CoreSwift API key is stored yet — paste one and save.".to_string(),
                    Value::Null,
                )
            }
        }
        "webhook" | "n8n" => {
            let url = override_url
                .or_else(|| cfg.destination_url.clone())
                .filter(|u| !u.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_N8N_WEBHOOK.to_string());
            if let Err(e) = crate::security::webhook_security::gate_outbound_webhook(
                &state.db, &tenant_id, &url,
            )
            .await
            {
                (
                    false,
                    format!("That address is not allowed: {e}"),
                    Value::Null,
                )
            } else {
                let payload = json!({
                    "event": "quiz.integration.test",
                    "event_id": Uuid::new_v4(),
                    "workspace_id": tenant_id,
                    "occurred_at": chrono::Utc::now(),
                    "message": "IncentiveSwift connection test — no lead data.",
                });
                match state
                    .http_client
                    .post(&url)
                    .json(&payload)
                    .timeout(std::time::Duration::from_secs(10))
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => (
                        true,
                        format!("Connected — the address answered {}.", resp.status().as_u16()),
                        Value::Null,
                    ),
                    Ok(resp) => (
                        false,
                        format!(
                            "The address answered {} — check the webhook is switched on in the other system.",
                            resp.status().as_u16()
                        ),
                        Value::Null,
                    ),
                    Err(e) => (false, format!("Could not reach {url}: {e}"), Value::Null),
                }
            }
        }
        _ => (
            false,
            "Sending is switched off. Choose a destination first.".to_string(),
            Value::Null,
        ),
    };

    sqlx::query(
        "UPDATE quiz_integrations SET last_test_at = now(), last_test_ok = $2,
                last_test_message = $3, updated_at = now() WHERE quiz_id = $1",
    )
    .bind(quiz_id)
    .bind(ok)
    .bind(&message)
    .execute(&state.db)
    .await?;

    Ok(Json(
        json!({ "ok": ok, "message": message, "fields": fields }),
    ))
}

/// POST /api/v1/campaigns/{slug}/quiz-deliveries/{id}/retry — put a dead job back in the queue once.
pub async fn retry_delivery(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path((slug, id)): Path<(String, Uuid)>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let (quiz_id, _) = quiz_for_campaign(&state.db, campaign.id)
        .await?
        .ok_or_else(|| AppError::NotFound("This campaign has no quiz yet.".into()))?;
    let n = sqlx::query(
        "UPDATE quiz_delivery_jobs j SET status = 'pending', attempts = 0,
                next_attempt_at = now(), last_error = NULL
           FROM quiz_sessions s, quiz_versions v
          WHERE j.id = $1 AND j.session_id = s.id AND s.quiz_version_id = v.id AND v.quiz_id = $2",
    )
    .bind(id)
    .bind(quiz_id)
    .execute(&state.db)
    .await?;
    if n.rows_affected() == 0 {
        return Err(AppError::NotFound(
            "No delivery job with that id belongs to this quiz.".into(),
        ));
    }
    Ok(Json(json!({ "queued": true })))
}

// ── enqueue (called from the public submit path) ────────────────────────────────────────────────

/// Everything the request path already knows about the finished session. Passed as one struct so the
/// call site cannot forget a field and ship an envelope with a hole in it.
pub struct Completed {
    pub tenant_id: Uuid,
    pub quiz_id: Uuid,
    pub version_id: Uuid,
    pub session_id: Uuid,
    pub campaign_slug: String,
    pub person_email: Option<String>,
    pub person_first: Option<String>,
    pub person_last: Option<String>,
    pub person_phone: Option<String>,
    pub score: i32,
    pub tags: Vec<String>,
    pub answers: Map<String, Value>,
    pub path: Vec<String>,
    pub document: Value,
}

/// Translate `{question_uuid: option_uuid}` into human labels using the frozen version document.
/// The raw ids stay alongside, so a report can still join on them.
fn labels_from_document(document: &Value, answers: &Map<String, Value>) -> Map<String, Value> {
    let steps = document.get("steps").and_then(Value::as_object);
    let mut out = Map::new();
    for (q, a) in answers {
        let label = steps
            .and_then(|s| s.get(q))
            .and_then(|st| st.get("options"))
            .and_then(Value::as_array)
            .and_then(|opts| {
                opts.iter()
                    .find(|o| o.get("id").and_then(Value::as_str) == a.as_str())
            })
            .and_then(|o| o.get("label"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| a.as_str().map(str::to_string))
            .unwrap_or_default();
        out.insert(q.clone(), Value::String(label));
    }
    out
}

/// The branch the lead ended on (`result:winners` → `winners`), read from the last step on the path.
fn result_branch(document: &Value, path: &[String], answers: &Map<String, Value>) -> String {
    let steps = match document.get("steps").and_then(Value::as_object) {
        Some(s) => s,
        None => return String::new(),
    };
    for q in path.iter().rev() {
        let Some(ans) = answers.get(q).and_then(Value::as_str) else {
            continue;
        };
        let next = steps
            .get(q)
            .and_then(|st| st.get("options"))
            .and_then(Value::as_array)
            .and_then(|opts| {
                opts.iter()
                    .find(|o| o.get("id").and_then(Value::as_str) == Some(ans))
            })
            .and_then(|o| o.get("next"))
            .and_then(Value::as_str);
        match next {
            Some(n) if n.starts_with("result:") => return n["result:".len()..].to_string(),
            Some("optin") => return "optin".to_string(),
            _ => {}
        }
    }
    String::new()
}

/// Build the fleet envelope. One shape for every destination; `data` is the mapped subset.
fn envelope(c: &Completed, mapping: &Value) -> (Value, Map<String, Value>) {
    let labels = labels_from_document(&c.document, &c.answers);
    let result = result_branch(&c.document, &c.path, &c.answers);
    let mut data = Map::new();
    if let Value::Object(m) = mapping {
        for (source, dest) in m {
            let Some(dest) = dest.as_str() else { continue };
            let value: Option<String> = match source.as_str() {
                "email" => c.person_email.clone(),
                "first_name" => c.person_first.clone(),
                "last_name" => c.person_last.clone(),
                "phone" => c.person_phone.clone(),
                "score" => Some(c.score.to_string()),
                "result" => Some(result.clone()),
                q => labels.get(q).and_then(Value::as_str).map(str::to_string),
            };
            if let Some(v) = value {
                if !v.is_empty() {
                    data.insert(dest.to_string(), Value::String(v));
                }
            }
        }
    }
    let env = json!({
        "event": "quiz.completed",
        "event_id": Uuid::new_v4(),
        "workspace_id": c.tenant_id,
        "occurred_at": chrono::Utc::now(),
        "person": {
            "email": c.person_email,
            "first_name": c.person_first,
            "last_name": c.person_last,
            "phone": c.person_phone,
        },
        "score": c.score,
        "tags": c.tags,
        "answers": labels,
        "result": result,
        "data": Value::Object(data.clone()),
        "source_app": "incentiveswift",
        "metadata": {
            "quiz_id": c.quiz_id,
            "version_id": c.version_id,
            "session_id": c.session_id,
            "campaign": c.campaign_slug,
            "checksum": checksum_public(&c.document),
        },
    });
    (env, data)
}

/// Write ONE job for a finished session. Never fails the visitor: a delivery that cannot even be
/// queued is logged and the submit still answers 200 (the session row is the source of truth).
pub async fn enqueue_completed(pool: &PgPool, c: &Completed) {
    let cfg = match load_integration(pool, c.quiz_id).await {
        Ok(Some(cfg)) => cfg,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(error = %e, "quiz delivery: could not read the integration config");
            return;
        }
    };
    let Some(target) = cfg.target().map(str::to_string) else {
        return;
    };
    if cfg.destination == "core_crm" && !cfg.has_core_crm_key {
        tracing::warn!("quiz delivery: CoreSwift is selected but no key is stored; job not queued");
        return;
    }
    // The mapping is frozen WITH the version the visitor took; the legacy per-quiz row answers only
    // for a version published before the mapping moved into the document.
    let mapping = c
        .document
        .get("crm_mapping")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| cfg.crm_mapping.clone());
    let (env, _data) = envelope(c, &mapping);
    let insert = sqlx::query(
        "INSERT INTO quiz_delivery_jobs (tenant_id, session_id, kind, event_id, destination, payload)
         VALUES ($1,$2,$3,$4,$5,$6)
         ON CONFLICT (session_id, kind) DO NOTHING",
    )
    .bind(c.tenant_id)
    .bind(c.session_id)
    .bind(&cfg.destination)
    .bind(env.get("event_id").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()))
    .bind(&target)
    .bind(&env)
    .execute(pool)
    .await;
    if let Err(e) = insert {
        tracing::warn!(error = %e, session = %c.session_id, "quiz delivery: job insert failed");
    }
}

// ── the worker ───────────────────────────────────────────────────────────────────────────────────

pub fn spawn_worker(state: AppState) {
    crate::db::spawn_service(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(WORKER_TICK_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            match sweep_once(&state).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(sent = n, "quiz delivery sweep"),
                Err(e) => tracing::warn!(error = %e, "quiz delivery sweep failed"),
            }
        }
    });
}

struct Job {
    id: Uuid,
    tenant_id: Uuid,
    kind: String,
    destination: String,
    payload: Value,
    attempts: i32,
}

async fn claim_job(pool: &PgPool) -> Result<Option<Job>, AppError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        "SELECT id, tenant_id, kind, destination, payload, attempts
           FROM quiz_delivery_jobs
          WHERE status = 'pending' AND next_attempt_at <= now()
          ORDER BY next_attempt_at ASC
          LIMIT 1 FOR UPDATE SKIP LOCKED",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else {
        tx.commit().await?;
        return Ok(None);
    };
    let job = Job {
        id: r.get("id"),
        tenant_id: r.get("tenant_id"),
        kind: r.get("kind"),
        destination: r.get("destination"),
        payload: r.get("payload"),
        attempts: r.get::<i32, _>("attempts"),
    };
    sqlx::query("UPDATE quiz_delivery_jobs SET status = 'sending' WHERE id = $1")
        .bind(job.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(job))
}

async fn sweep_once(state: &AppState) -> Result<usize, AppError> {
    let mut sent = 0usize;
    for _ in 0..WORKER_BATCH {
        let Some(job) = claim_job(&state.db).await? else {
            break;
        };
        let outcome = deliver(state, &job).await;
        let (ok, status_code, error) = outcome;
        let attempts = job.attempts + 1;
        if ok {
            sqlx::query(
                "UPDATE quiz_delivery_jobs
                    SET status = 'sent', attempts = $2, sent_at = now(), last_error = NULL,
                        last_status_code = $3
                  WHERE id = $1",
            )
            .bind(job.id)
            .bind(attempts)
            .bind(status_code)
            .execute(&state.db)
            .await?;
            sent += 1;
        } else if attempts >= MAX_ATTEMPTS {
            sqlx::query(
                "UPDATE quiz_delivery_jobs
                    SET status = 'dead', attempts = $2, last_error = $3, last_status_code = $4
                  WHERE id = $1",
            )
            .bind(job.id)
            .bind(attempts)
            .bind(&error)
            .bind(status_code)
            .execute(&state.db)
            .await?;
            tracing::warn!(job = %job.id, error = %error, "quiz delivery gave up after the last attempt");
        } else {
            let delay =
                RETRY_SECONDS[(attempts - 1).clamp(0, RETRY_SECONDS.len() as i32 - 1) as usize];
            sqlx::query(
                "UPDATE quiz_delivery_jobs
                    SET status = 'pending', attempts = $2, last_error = $3,
                        last_status_code = $4,
                        next_attempt_at = now() + make_interval(secs => $5)
                  WHERE id = $1",
            )
            .bind(job.id)
            .bind(attempts)
            .bind(&error)
            .bind(status_code)
            .bind(delay as f64)
            .execute(&state.db)
            .await?;
        }
    }
    Ok(sent)
}

/// One delivery. Returns `(delivered, http status, error in words)`.
async fn deliver(state: &AppState, job: &Job) -> (bool, Option<i32>, String) {
    if let Err(e) = crate::security::webhook_security::gate_outbound_webhook(
        &state.db,
        &job.tenant_id,
        &job.destination,
    )
    .await
    {
        return (
            false,
            None,
            format!("Destination refused by the outbound security gate: {e}"),
        );
    }

    match job.kind.as_str() {
        "core_crm" => deliver_core_crm(state, job).await,
        _ => deliver_webhook(state, job).await,
    }
}

async fn deliver_core_crm(state: &AppState, job: &Job) -> (bool, Option<i32>, String) {
    let sealed: Option<String> = match sqlx::query_scalar(
        "SELECT i.core_crm_api_key FROM quiz_integrations i
           JOIN quiz_sessions s ON s.id = $1
           JOIN quiz_versions v ON v.id = s.quiz_version_id
           JOIN quizzes q ON q.id = v.quiz_id
          WHERE i.quiz_id = q.id",
    )
    .bind(job_envelope_session(job))
    .fetch_optional(&state.db)
    .await
    {
        Ok(v) => v.flatten(),
        Err(e) => {
            return (
                false,
                None,
                format!("Could not read the stored CRM key: {e}"),
            )
        }
    };
    let Some(sealed) = sealed else {
        return (
            false,
            None,
            "No CoreSwift API key stored for this quiz.".into(),
        );
    };
    let key = crate::secret_box::open(job.tenant_id, &sealed);
    let person = job.payload.get("person").cloned().unwrap_or(json!({}));
    let contact = json!({
        "email": person.get("email").cloned().unwrap_or(Value::Null),
        "first_name": person.get("first_name").cloned().unwrap_or(Value::Null),
        "last_name": person.get("last_name").cloned().unwrap_or(Value::Null),
        "phone": person.get("phone").cloned().unwrap_or(Value::Null),
        "fields": job.payload.get("data").cloned().unwrap_or(json!({})),
        "tags": crm_tags(&job.payload),
        "source_app": "incentiveswift",
        "metadata": job.payload.get("metadata").cloned().unwrap_or(json!({})),
    });
    let url = format!(
        "{}/api/external/contacts",
        job.destination.trim_end_matches('/')
    );
    match state
        .http_client
        .post(&url)
        .header("Authorization", format!("Bearer {key}"))
        .json(&contact)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
    {
        Ok(resp) => {
            let code = resp.status().as_u16() as i32;
            let body = resp.text().await.unwrap_or_default();
            if (200..300).contains(&code) {
                (true, Some(code), String::new())
            } else {
                (
                    false,
                    Some(code),
                    format!("CoreSwift answered {code}: {}", short(&body)),
                )
            }
        }
        Err(e) => (
            false,
            None,
            format!("Could not reach CoreSwift at {url}: {e}"),
        ),
    }
}

/// The `session_id` is in the envelope metadata (written at enqueue time).
fn job_envelope_session(job: &Job) -> Uuid {
    job.payload
        .get("metadata")
        .and_then(|m| m.get("session_id"))
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
        .unwrap_or(Uuid::nil())
}

/// CRM tags: a fixed `quiz_completed` plus one readable tag per path tag (`goal:weight_loss` →
/// `quiz_goal_weight_loss`). Colon tags are internal vocabulary; a CRM's tag list is not the place
/// for them.
fn crm_tags(payload: &Value) -> Vec<String> {
    let mut out = vec!["quiz_completed".to_string()];
    if let Some(tags) = payload.get("tags").and_then(Value::as_array) {
        for t in tags.iter().filter_map(Value::as_str) {
            let clean: String = t
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '_'
                    }
                })
                .collect();
            let tag = format!("quiz_{}", clean.trim_matches('_'));
            if tag != "quiz_" && !out.contains(&tag) {
                out.push(tag);
            }
        }
    }
    out
}

async fn deliver_webhook(state: &AppState, job: &Job) -> (bool, Option<i32>, String) {
    let body = match serde_json::to_vec(&job.payload) {
        Ok(b) => b,
        Err(e) => {
            return (
                false,
                None,
                format!("Could not serialise the envelope: {e}"),
            )
        }
    };
    let secret: Option<String> = match sqlx::query_scalar(
        "SELECT i.webhook_secret FROM quiz_integrations i
           JOIN quiz_versions v ON v.quiz_id = i.quiz_id
          WHERE v.id = (SELECT quiz_version_id FROM quiz_sessions WHERE id = $1)",
    )
    .bind(job_envelope_session(job))
    .fetch_optional(&state.db)
    .await
    {
        Ok(v) => v.flatten(),
        Err(_) => None,
    };
    let mut req = state
        .http_client
        .post(&job.destination)
        .header("Content-Type", "application/json")
        .timeout(std::time::Duration::from_secs(15));
    if let Some(sealed) = secret {
        let plain = crate::secret_box::open(job.tenant_id, &sealed);
        if !plain.trim().is_empty() {
            let mut mac = Hmac::<Sha256>::new_from_slice(plain.as_bytes())
                .expect("HMAC accepts any key length");
            mac.update(&body);
            req = req.header(
                "X-Quiz-Signature",
                format!("sha256={}", hex::encode(mac.finalize().into_bytes())),
            );
        }
    }
    match req.body(body).send().await {
        Ok(resp) => {
            let code = resp.status().as_u16() as i32;
            let text = resp.text().await.unwrap_or_default();
            if (200..300).contains(&code) {
                (true, Some(code), String::new())
            } else {
                (
                    false,
                    Some(code),
                    format!("The webhook answered {code}: {}", short(&text)),
                )
            }
        }
        Err(e) => (
            false,
            None,
            format!("Could not reach {}: {e}", job.destination),
        ),
    }
}

/// One line of somebody else's error text, never a pasted body.
fn short(text: &str) -> String {
    let t = text.trim().replace('\n', " ");
    let clipped: String = t.chars().take(200).collect();
    if t.chars().count() > 200 {
        format!("{clipped}…")
    } else if clipped.is_empty() {
        "(it said nothing)".to_string()
    } else {
        clipped
    }
}
