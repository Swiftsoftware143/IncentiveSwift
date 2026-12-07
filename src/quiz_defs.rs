//! Versioned quiz definitions — the write/read arm for ARCHITECTURE.md D1 + D2.
//!
//! The model, in one paragraph: a quiz is a JSON DAG (`{"start": <step uuid>, "steps": {<uuid>: {...}}}`)
//! held as a mutable DRAFT on `quiz_definitions`. Publishing copies the draft into
//! `quiz_definition_versions` and freezes it — a published version can never change (a DB trigger
//! refuses it), so editing means publishing version N+1. Every completed play writes one
//! `quiz_responses` row bound to the version the visitor actually saw, which is what makes a disputed
//! score reproducible a year later.
//!
//! Every question AND every option carries an immutable UUID, so re-ordering or re-wording never
//! breaks a logic link.
//!
//! Step shape: `{ "type": "single"|"multi"|"text", "text": "...", "options": [{"id","label","next","points","tags"}] }`
//! where `next` is a step uuid, `"result:<uuid>"`, or `"optin"`.

use crate::error::AppError;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Map, Value};
use sqlx::Row;
use uuid::Uuid;

// ── draft (operator) ────────────────────────────────────────────────────────────────────────────

async fn ensure_definition(
    state: &AppState,
    campaign_id: Uuid,
    name: &str,
) -> Result<Value, AppError> {
    let row = sqlx::query(
        "INSERT INTO quiz_definitions (campaign_id, name) VALUES ($1,$2)
         ON CONFLICT (campaign_id) DO UPDATE SET name = quiz_definitions.name
         RETURNING draft",
    )
    .bind(campaign_id)
    .bind(name)
    .fetch_one(&state.db)
    .await?;
    Ok(row.get::<Value, _>("draft"))
}

/// GET /api/v1/campaigns/{slug}/quiz-draft — the mutable working copy + the latest published version no.
pub async fn get_draft(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let draft = ensure_definition(&state, campaign.id, &campaign.name).await?;
    let latest: Option<i32> = sqlx::query_scalar(
        "SELECT MAX(version_no) FROM quiz_definition_versions WHERE campaign_id = $1",
    )
    .bind(campaign.id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({
        "campaign": campaign.name,
        "draft": draft,
        "latest_version_no": latest,
        "guide": "Design the quiz once, publish it, and every answer is stored against the exact version the visitor saw. Editing after publishing creates a new version — history is never rewritten.",
    })))
}

/// PUT /api/v1/campaigns/{slug}/quiz-draft — replace the working draft.
pub async fn put_draft(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let doc = body.get("draft").cloned().unwrap_or(body);
    validate_document(&doc)?;
    ensure_definition(&state, campaign.id, &campaign.name).await?;
    sqlx::query(
        "UPDATE quiz_definitions SET draft = $2, draft_updated_at = now() WHERE campaign_id = $1",
    )
    .bind(campaign.id)
    .bind(&doc)
    .execute(&state.db)
    .await?;
    Ok(Json(
        json!({ "saved": true, "steps": doc["steps"].as_object().map(|m| m.len()).unwrap_or(0) }),
    ))
}

/// POST /api/v1/campaigns/{slug}/quiz-publish — freeze the draft as the next immutable version.
pub async fn publish(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let draft = ensure_definition(&state, campaign.id, &campaign.name).await?;
    validate_document(&draft)?;

    let definition_id: Uuid =
        sqlx::query_scalar("SELECT id FROM quiz_definitions WHERE campaign_id = $1")
            .bind(campaign.id)
            .fetch_one(&state.db)
            .await?;

    let next_no: i32 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(version_no),0)+1 FROM quiz_definition_versions WHERE definition_id = $1",
    )
    .bind(definition_id)
    .fetch_one(&state.db)
    .await?;

    let row = sqlx::query(
        "INSERT INTO quiz_definition_versions (definition_id, campaign_id, version_no, document, published_by)
         VALUES ($1,$2,$3,$4,$5) RETURNING id, published_at",
    )
    .bind(definition_id)
    .bind(campaign.id)
    .bind(next_no)
    .bind(&draft)
    .bind(Uuid::parse_str(&user.account_id).ok())
    .fetch_one(&state.db)
    .await?;

    Ok(Json(json!({
        "published": true,
        "version_id": row.get::<Uuid, _>("id"),
        "version_no": next_no,
        "published_at": row.get::<chrono::DateTime<chrono::Utc>, _>("published_at"),
    })))
}

/// GET /api/v1/campaigns/{slug}/quiz-versions — the version history (ids, numbers, timestamps).
pub async fn list_versions(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let rows = sqlx::query(
        "SELECT id, version_no, published_at FROM quiz_definition_versions
         WHERE campaign_id = $1 ORDER BY version_no DESC",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "version_id": r.get::<Uuid, _>("id"),
                "version_no": r.get::<i32, _>("version_no"),
                "published_at": r.get::<chrono::DateTime<chrono::Utc>, _>("published_at"),
            })
        })
        .collect();
    Ok(Json(json!({ "versions": items })))
}

// ── public read + submit ────────────────────────────────────────────────────────────────────────

async fn published_version(state: &AppState, slug: &str) -> Result<(Uuid, i32, Value), AppError> {
    let row = sqlx::query(
        "SELECT v.id, v.version_no, v.document FROM quiz_definition_versions v
         JOIN campaigns c ON c.id = v.campaign_id
         WHERE c.slug = $1 AND c.status = 'active'
         ORDER BY v.version_no DESC LIMIT 1",
    )
    .bind(slug)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("This campaign has no published quiz yet.".into()))?;
    Ok((
        row.get::<Uuid, _>("id"),
        row.get::<i32, _>("version_no"),
        row.get::<Value, _>("document"),
    ))
}

/// GET /api/v1/quizzes/{slug}/version — PUBLIC, cacheable: the published document as served.
pub async fn get_published(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Response, AppError> {
    let (version_id, version_no, document) = published_version(&state, &slug).await?;
    let body = json!({
        "campaign": slug,
        "version_id": version_id,
        "version_no": version_no,
        "quiz": document,
    })
    .to_string();
    // The version id in the ETag is the whole point: a cached copy can never be mixed with answers
    // validated against a newer version.
    let etag = format!("\"{version_id}\"");
    let mut res = ([(header::CONTENT_TYPE, "application/json")], body).into_response();
    if let Ok(v) = HeaderValue::from_str(&etag) {
        res.headers_mut().insert(header::ETAG, v);
    }
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=60"),
    );
    Ok(res)
}

/// POST /api/v1/quizzes/{slug}/responses — PUBLIC submit, validated against the published document.
#[derive(serde::Deserialize)]
pub struct SubmitBody {
    /// Optional: the client may pass the version it rendered. If given and stale, the submit is
    /// refused rather than scored against a document the visitor never saw.
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub answers: Map<String, Value>,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

pub async fn submit(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Json(body): Json<SubmitBody>,
) -> Result<Json<Value>, AppError> {
    crate::anti_fraud::guard_capture("quiz_submit", &headers, body.email.as_deref())?;
    let (version_id, version_no, document) = published_version(&state, &slug).await?;

    if let Some(given) = body.version_id.as_deref() {
        if given != version_id.to_string() {
            return Err(AppError::Conflict(
                "This quiz changed while you were taking it. Reload the page and answer again."
                    .into(),
            ));
        }
    }

    let (path, score, tags) = walk(&document, &body.answers)?;

    let campaign_id: Uuid = sqlx::query_scalar("SELECT id FROM campaigns WHERE slug = $1")
        .bind(&slug)
        .fetch_one(&state.db)
        .await?;

    let session_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO quiz_responses
           (version_id, campaign_id, session_id, answers, path, score, tags)
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(version_id)
    .bind(campaign_id)
    .bind(session_id)
    .bind(Value::Object(body.answers.clone()))
    .bind(Value::Array(
        path.iter().cloned().map(Value::String).collect(),
    ))
    .bind(score)
    .bind(&tags)
    .execute(&state.db)
    .await?;

    Ok(Json(json!({
        "recorded": true,
        "session_id": session_id,
        "version_id": version_id,
        "version_no": version_no,
        "score": score,
        "tags": tags,
        "path": path,
    })))
}

// ── the validator (server-side, so a client cannot answer a question it never saw) ──────────────

fn validate_document(doc: &Value) -> Result<(), AppError> {
    let steps = doc
        .get("steps")
        .and_then(Value::as_object)
        .ok_or_else(|| AppError::BadRequest("A quiz needs a \"steps\" object.".into()))?;
    if steps.is_empty() {
        return Err(AppError::BadRequest(
            "A quiz needs at least one step.".into(),
        ));
    }
    let start = doc.get("start").and_then(Value::as_str).unwrap_or_default();
    if !steps.contains_key(start) {
        return Err(AppError::BadRequest(
            "The quiz's start step is not one of its steps.".into(),
        ));
    }
    for (id, step) in steps {
        // UUID keys: reordering or re-wording never breaks a link, so the key must be stable.
        if Uuid::parse_str(id).is_err() {
            return Err(AppError::BadRequest(format!(
                "Step \"{id}\" must be keyed by a UUID."
            )));
        }
        let options = step
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for opt in options {
            let oid = opt.get("id").and_then(Value::as_str).unwrap_or_default();
            if Uuid::parse_str(oid).is_err() {
                return Err(AppError::BadRequest(
                    "Every answer option must carry a UUID in \"id\".".into(),
                ));
            }
            if let Some(n) = opt.get("next").and_then(Value::as_str) {
                let ok = n == "optin" || n.starts_with("result:") || steps.contains_key(n);
                if !ok {
                    return Err(AppError::BadRequest(format!(
                        "Option {oid} points at \"{n}\", which is not a step, a result or \"optin\"."
                    )));
                }
            }
        }
    }
    Ok(())
}

/// Walk the submitted answers through the published document, refusing anything off-path.
fn walk(
    doc: &Value,
    answers: &Map<String, Value>,
) -> Result<(Vec<String>, i32, Vec<String>), AppError> {
    let steps = doc
        .get("steps")
        .and_then(Value::as_object)
        .ok_or_else(|| AppError::BadRequest("This quiz has no published steps.".into()))?;
    let mut current = doc
        .get("start")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::BadRequest("This quiz has no start step.".into()))?
        .to_string();

    let mut path = Vec::new();
    let mut score = 0i32;
    let mut tags: Vec<String> = Vec::new();

    for _ in 0..64 {
        let step = steps.get(&current).ok_or_else(|| {
            AppError::BadRequest("That answer path is not part of this quiz.".into())
        })?;
        let answer = match answers.get(&current) {
            Some(v) => v.clone(),
            None => break, // the visitor stopped early; what they did see is still recorded
        };
        path.push(current.clone());

        let picked: Vec<String> = match &answer {
            Value::Array(a) => a
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            Value::String(s) => vec![s.clone()],
            _ => Vec::new(),
        };
        let options = step
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut next: Option<String> = None;
        for pid in &picked {
            let opt = options
                .iter()
                .find(|o| o.get("id").and_then(Value::as_str) == Some(pid.as_str()))
                .ok_or_else(|| {
                    AppError::BadRequest(format!(
                        "Option {pid} is not an option of the question you were on."
                    ))
                })?;
            score += opt.get("points").and_then(Value::as_i64).unwrap_or(0) as i32;
            if let Some(t) = opt.get("tags").and_then(Value::as_array) {
                for tag in t.iter().filter_map(Value::as_str) {
                    if !tags.iter().any(|x| x == tag) {
                        tags.push(tag.to_string());
                    }
                }
            }
            if let Some(n) = opt.get("next").and_then(Value::as_str) {
                next = Some(n.to_string());
            }
        }
        match next {
            Some(n) if n == "optin" || n.starts_with("result:") => break,
            Some(n) => current = n,
            None => break,
        }
    }
    Ok((path, score, tags))
}
