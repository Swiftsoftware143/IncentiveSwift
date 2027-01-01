//! Versioned quiz definitions — the write/read arm for ARCHITECTURE.md D1 + D2 (kanban t_3a94edb4).
//!
//! The model, in one paragraph: a quiz is a JSON DAG (`{"start": <step uuid>, "steps": {<uuid>: {...}}}`)
//! held in `quiz_versions` — the whole question tree lives in that row's `schema` jsonb. A row with
//! `published_at IS NULL` is the working DRAFT; publishing INSERTs a published version and points
//! `quizzes.active_version_id` at it, so editing means publishing version N+1 and a published version
//! can never change (a DB trigger refuses UPDATE/DELETE on it). Every completed play writes one
//! `quiz_sessions` row bound to the version the visitor actually saw, which is what makes a disputed
//! score reproducible a year later. Every row carries `tenant_id` (the account) and every index leads
//! with it.
//!
//! Every question AND every option carries an immutable UUID, so re-ordering or re-wording never
//! breaks a logic link. Step shape:
//! `{"type": "single"|"multi"|"text", "text": "...", "options": [{"id","label","next","points","tags"}]}`
//! where `next` is a step uuid, `"result:<id>"`, or `"optin"`.
//!
//! TWO VIEWS OF ONE DOCUMENT, and the difference is a security boundary:
//!   * the STORED document (drafts, `quiz-versions/:version_id`) is the operator's exact bytes;
//!   * the PUBLIC document (`GET /api/v1/quizzes/:slug/version`) is a projection that drops every
//!     `points`, `tags`, `crm_field` and `crm_mapping` — the scoring key must never reach a player, or
//!     the quiz is a labelled answer sheet. `public_document` is the only thing the public route
//!     serialises; the validator and scorer never run on the projection.

use crate::error::AppError;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;

/// A published document is a page of JSON, not a database dump. Bounded so one bad paste cannot make
/// every version read expensive.
const MAX_STEPS: usize = 200;
const MAX_OPTIONS_PER_STEP: usize = 50;
const MAX_DOCUMENT_BYTES: usize = 256 * 1024;
/// A path can never legitimately be longer than the document; this is the walk loop's own fuse.
const MAX_WALK: usize = 256;

// ── document helpers (pure: none of these touch the database) ───────────────────────────────────

/// Deterministic UUID for a backfilled step/option. Re-running a backfill therefore produces the same
/// document, which is what makes "publish -> read -> identical JSON" recomputable after the fact.
fn stable_uuid(seed: &str) -> Uuid {
    let digest = md5::Md5::digest(seed.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest);
    bytes[6] = (bytes[6] & 0x0f) | 0x50; // name-based (version 5) shape
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // RFC 4122 variant
    Uuid::from_bytes(bytes)
}

/// SHA-256 over the canonical JSON. `serde_json`'s default map is key-ordered, so the same document
/// always hashes the same way and a later read can be compared to the value written at publish time.
fn checksum(doc: &Value) -> String {
    let canonical = serde_json::to_vec(doc).unwrap_or_default();
    hex::encode(Sha256::digest(canonical))
}

/// The MCP door (`src/mcp.rs`) shares this validator and this checksum but not this module's error
/// type, so it reaches them through these two wrappers rather than a second copy of either rule.
pub fn checksum_public(doc: &Value) -> String {
    checksum(doc)
}

pub fn validate_for_publish(doc: &Value) -> Result<(), String> {
    validate_document(doc).map_err(|e| e.to_string())
}

fn is_clean_tag(tag: &str) -> bool {
    if tag.is_empty() || tag.len() > 64 {
        return false;
    }
    let mut chars = tag.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    tag.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
}

fn step_type(step: &Value) -> &str {
    step.get("type").and_then(Value::as_str).unwrap_or("single")
}

/// The document a PLAYER may see: ids, labels, question text and the link forward. Every scoring and
/// CRM field is dropped — a player who reads the payload must not learn the answer key.
fn public_document(doc: &Value) -> Value {
    let mut steps = Map::new();
    if let Some(map) = doc.get("steps").and_then(Value::as_object) {
        for (id, step) in map {
            let mut out = Map::new();
            out.insert("type".into(), json!(step_type(step)));
            if let Some(text) = step.get("text").and_then(Value::as_str) {
                out.insert("text".into(), json!(text));
            }
            if let Some(next) = step.get("next").and_then(Value::as_str) {
                out.insert("next".into(), json!(next));
            }
            let options: Vec<Value> = step
                .get("options")
                .and_then(Value::as_array)
                .map(|opts| {
                    opts.iter()
                        .map(|o| {
                            json!({
                                "id": o.get("id").cloned().unwrap_or(Value::Null),
                                "label": o.get("label").cloned().unwrap_or(Value::Null),
                                "next": o.get("next").cloned().unwrap_or(Value::Null),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !options.is_empty() {
                out.insert("options".into(), Value::Array(options));
            }
            steps.insert(id.clone(), Value::Object(out));
        }
    }
    json!({
        "start": doc.get("start").cloned().unwrap_or(Value::Null),
        "steps": Value::Object(steps),
    })
}

fn next_is_valid(next: &str, steps: &Map<String, Value>) -> bool {
    next == "optin"
        || next
            .strip_prefix("result:")
            .map(|id| !id.is_empty() && id.len() <= 64)
            .unwrap_or(false)
        || steps.contains_key(next)
}

/// Validate the authoring document. Everything that would make a published version unplayable or
/// ambiguous is refused HERE, at save/publish time, with a sentence naming the offender — never later,
/// in front of a visitor.
fn validate_document(doc: &Value) -> Result<(), AppError> {
    let bytes = serde_json::to_vec(doc)
        .map(|v| v.len())
        .unwrap_or(usize::MAX);
    if bytes > MAX_DOCUMENT_BYTES {
        return Err(AppError::BadRequest(format!(
            "This quiz is larger than {MAX_DOCUMENT_BYTES} bytes. Use fewer steps."
        )));
    }
    let steps = doc
        .get("steps")
        .and_then(Value::as_object)
        .ok_or_else(|| AppError::BadRequest("A quiz needs a \"steps\" object.".into()))?;
    if steps.is_empty() {
        return Err(AppError::BadRequest(
            "A quiz needs at least one step.".into(),
        ));
    }
    if steps.len() > MAX_STEPS {
        return Err(AppError::BadRequest(format!(
            "A quiz can hold at most {MAX_STEPS} steps; this one has {}.",
            steps.len()
        )));
    }
    let start = doc.get("start").and_then(Value::as_str).unwrap_or_default();
    if !steps.contains_key(start) {
        return Err(AppError::BadRequest(
            "The quiz's start step is not one of its steps.".into(),
        ));
    }
    let mut seen_options: Vec<String> = Vec::new();
    for (id, step) in steps {
        if Uuid::parse_str(id).is_err() {
            return Err(AppError::BadRequest(format!(
                "Step \"{id}\" must be keyed by a UUID."
            )));
        }
        if !matches!(step_type(step), "single" | "multi" | "text") {
            return Err(AppError::BadRequest(format!(
                "Step {id} has type \"{}\" — use \"single\", \"multi\" or \"text\".",
                step_type(step)
            )));
        }
        if step
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .is_empty()
        {
            return Err(AppError::BadRequest(format!(
                "Step {id} needs question text."
            )));
        }
        if step_type(step) == "text" {
            if step.get("options").and_then(Value::as_array).is_some() {
                return Err(AppError::BadRequest(format!(
                    "Step {id} is a text step and cannot carry answer options."
                )));
            }
            if let Some(n) = step.get("next").and_then(Value::as_str) {
                if !next_is_valid(n, steps) {
                    return Err(AppError::BadRequest(format!(
                        "Step {id} points at \"{n}\", which is not a step, a result or \"optin\"."
                    )));
                }
            }
            continue;
        }
        let options = step
            .get("options")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                AppError::BadRequest(format!("Step {id} needs an \"options\" array."))
            })?;
        if options.is_empty() || options.len() > MAX_OPTIONS_PER_STEP {
            return Err(AppError::BadRequest(format!(
                "Step {id} needs between 1 and {MAX_OPTIONS_PER_STEP} options."
            )));
        }
        for opt in options {
            let oid = opt.get("id").and_then(Value::as_str).unwrap_or_default();
            if Uuid::parse_str(oid).is_err() {
                return Err(AppError::BadRequest(format!(
                    "Every answer option in step {id} must carry a UUID in \"id\"."
                )));
            }
            if seen_options.iter().any(|x| x == oid) {
                return Err(AppError::BadRequest(format!(
                    "Option {oid} appears twice. Every option needs its own UUID."
                )));
            }
            seen_options.push(oid.to_string());
            if opt
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                return Err(AppError::BadRequest(format!("Option {oid} needs a label.")));
            }
            if let Some(n) = opt.get("next").and_then(Value::as_str) {
                if !next_is_valid(n, steps) {
                    return Err(AppError::BadRequest(format!(
                        "Option {oid} points at \"{n}\", which is not a step, a result or \"optin\"."
                    )));
                }
            }
            match opt.get("points") {
                None | Some(Value::Null) => {}
                Some(v) => {
                    let n = v.as_i64().ok_or_else(|| {
                        AppError::BadRequest(format!("Option {oid} has a non-integer \"points\"."))
                    })?;
                    if !(0..=1000).contains(&n) {
                        return Err(AppError::BadRequest(format!(
                            "Option {oid} has points {n}; use 0-1000."
                        )));
                    }
                }
            }
            if let Some(tags) = opt.get("tags") {
                let arr = tags.as_array().ok_or_else(|| {
                    AppError::BadRequest(format!("Option {oid} has a non-array \"tags\"."))
                })?;
                for t in arr {
                    let tag = t.as_str().ok_or_else(|| {
                        AppError::BadRequest(format!("Option {oid} has a non-text tag."))
                    })?;
                    if !is_clean_tag(tag) {
                        return Err(AppError::BadRequest(format!(
                            "Option {oid} has tag \"{tag}\" — tags use letters, digits, ':', '_', '-' and '.' (e.g. goal:weight_loss)."
                        )));
                    }
                }
            }
        }
    }
    if let Some(map) = doc.get("crm_mapping") {
        let obj = map.as_object().ok_or_else(|| {
            AppError::BadRequest("\"crm_mapping\" must be an object of source -> CRM field.".into())
        })?;
        for (k, v) in obj {
            if v.as_str().map(str::trim).unwrap_or_default().is_empty() {
                return Err(AppError::BadRequest(format!(
                    "\"crm_mapping\" maps {k} to an empty field name."
                )));
            }
        }
    }
    Ok(())
}

/// Walk the submitted answers through the PUBLISHED document, refusing anything the visitor could not
/// have seen: an answer to a step the document does not have, an option id that is not on the question
/// they were standing on, or an answer to a step off the path their own earlier answers built.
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

    let mut path: Vec<String> = Vec::new();
    let mut score = 0i32;
    let mut tags: Vec<String> = Vec::new();

    for _ in 0..MAX_WALK {
        let step = steps.get(&current).ok_or_else(|| {
            AppError::BadRequest("That answer path is not part of this quiz.".into())
        })?;
        let answer = match answers.get(&current) {
            Some(v) => v.clone(),
            None => break, // the visitor stopped early; what they did see is still recorded
        };
        path.push(current.clone());

        // A text step takes free text: no option lookup, no points, no tags.
        if step_type(step) == "text" {
            if !answer.is_string() {
                return Err(AppError::BadRequest(format!(
                    "Step {current} takes a text answer, not a choice."
                )));
            }
            match step.get("next").and_then(Value::as_str) {
                Some(n) if n == "optin" || n.starts_with("result:") => break,
                Some(n) => current = n.to_string(),
                None => break,
            }
            continue;
        }

        let picked: Vec<String> = match &answer {
            Value::Array(a) => a
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            Value::String(s) => vec![s.clone()],
            _ => Vec::new(),
        };
        if picked.is_empty() {
            return Err(AppError::BadRequest(format!(
                "Step {current} needs an answer."
            )));
        }
        if step_type(step) == "single" && picked.len() != 1 {
            return Err(AppError::BadRequest(format!(
                "Step {current} takes one answer."
            )));
        }
        if picked.len() > MAX_OPTIONS_PER_STEP {
            return Err(AppError::BadRequest(format!(
                "Step {current} got too many answers."
            )));
        }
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
                    AppError::UnprocessableEntity(format!(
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

    // An answer to a step the walk never reached is a claim about a path that never happened: either a
    // question the visitor was not shown, or a second attempt at one they already passed.
    for key in answers.keys() {
        if !path.iter().any(|p| p == key) {
            return Err(AppError::BadRequest(
                "You answered a question that is not on this path through the quiz.".into(),
            ));
        }
    }
    Ok((path, score, tags))
}

// ── draft (operator) ────────────────────────────────────────────────────────────────────────────

/// The quiz row that belongs to a campaign, created on first touch. `campaigns` stays the owner of
/// record (it is where the slug and the account live), so the quiz carries the 1:1 link plus the
/// account as `tenant_id` — the column every index and every scope leads with.
async fn ensure_quiz(pool: &sqlx::PgPool, campaign_id: Uuid) -> Result<(Uuid, Uuid), AppError> {
    let (quiz_id, tenant_id): (Uuid, Uuid) = sqlx::query_as(
        "INSERT INTO quizzes (tenant_id, campaign_id, slug, title, status)
         SELECT c.account_id, c.id, c.slug, c.name, 'draft'
           FROM campaigns c WHERE c.id = $1
         ON CONFLICT (campaign_id) DO UPDATE SET slug = quizzes.slug
          WHERE quizzes.tenant_id = EXCLUDED.tenant_id
         RETURNING id, tenant_id",
    )
    .bind(campaign_id)
    .fetch_one(pool)
    .await?;
    Ok((quiz_id, tenant_id))
}

async fn ensure_definition(
    state: &AppState,
    campaign_id: Uuid,
    _name: &str,
) -> Result<(Uuid, Value), AppError> {
    let (quiz_id, tenant_id) = ensure_quiz(&state.db, campaign_id).await?;
    ensure_draft(&state.db, quiz_id, tenant_id).await
}

/// The working draft of a quiz, created on demand.
///
/// The draft is a `quiz_versions` row with `published_at IS NULL` — the question tree has exactly one
/// home in this schema, and a draft is a version that has not been frozen yet. A new draft is seeded
/// from the LIVE version so authoring starts from what visitors are getting, never from an empty
/// document that would silently publish an empty quiz.
async fn ensure_draft(
    pool: &sqlx::PgPool,
    quiz_id: Uuid,
    tenant_id: Uuid,
) -> Result<(Uuid, Value), AppError> {
    if let Some(row) = sqlx::query(
        "SELECT id, schema FROM quiz_versions
          WHERE quiz_id = $1 AND tenant_id = $2 AND published_at IS NULL
          ORDER BY version_number DESC LIMIT 1",
    )
    .bind(quiz_id)
    .bind(tenant_id)
    .fetch_optional(pool)
    .await?
    {
        return Ok((row.get::<Uuid, _>("id"), row.get::<Value, _>("schema")));
    }
    let seed: Value = sqlx::query_scalar(
        "SELECT v.schema FROM quizzes q
           JOIN quiz_versions v ON v.id = q.active_version_id AND v.tenant_id = q.tenant_id
          WHERE q.id = $1 AND q.tenant_id = $2",
    )
    .bind(quiz_id)
    .bind(tenant_id)
    .fetch_optional(pool)
    .await?
    .unwrap_or_else(|| json!({"start": "", "steps": {}}));
    let hash = checksum(&seed);
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO quiz_versions (tenant_id, quiz_id, version_number, schema, schema_version,
                                    body_hash)
         SELECT $3, $1, COALESCE(MAX(version_number),0)+1, $2, 1, $4
           FROM quiz_versions WHERE quiz_id = $1 AND tenant_id = $3
         RETURNING id",
    )
    .bind(quiz_id)
    .bind(&seed)
    .bind(tenant_id)
    .bind(&hash)
    .fetch_one(pool)
    .await?;
    Ok((id, seed))
}

/// GET /api/v1/campaigns/{slug}/quiz-draft — the mutable working copy + the latest published version.
pub async fn get_draft(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let (_draft_id, draft) = ensure_definition(&state, campaign.id, &campaign.name).await?;
    let latest: Option<i32> = sqlx::query_scalar(
        "SELECT MAX(v.version_number) FROM quiz_versions v
           JOIN quizzes q ON q.id = v.quiz_id
          WHERE q.campaign_id = $1 AND q.tenant_id = $2 AND v.published_at IS NOT NULL",
    )
    .bind(campaign.id)
    .bind(campaign.account_id)
    .fetch_one(&state.db)
    .await?;
    // What a Stage-1 backfill would have to work with. Shown on the screen so "nothing to convert" is
    // a number the operator can see, never a sentence they have to trust.
    let legacy_questions: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM questions WHERE campaign_id = $1")
            .bind(campaign.id)
            .fetch_one(&state.db)
            .await?;
    Ok(Json(json!({
        "campaign": campaign.name,
        "campaign_type": campaign.r#type,
        "draft": draft,
        "latest_version_no": latest,
        "legacy_questions": legacy_questions,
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
    let (draft_id, _current) = ensure_definition(&state, campaign.id, &campaign.name).await?;
    let sum = checksum(&doc);
    sqlx::query(
        "UPDATE quiz_versions SET schema = $2, body_hash = $3
          WHERE id = $1 AND tenant_id = $4 AND published_at IS NULL",
    )
    .bind(draft_id)
    .bind(&doc)
    .bind(&sum)
    .bind(campaign.account_id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({
        "saved": true,
        "steps": doc["steps"].as_object().map(|m| m.len()).unwrap_or(0),
        "checksum": sum,
    })))
}

/// Write the CRM field mapping into the working DRAFT's versioned schema (David, 2027-01-01).
///
/// The mapping names the quiz's own question UUIDs, so it belongs WITH them: one versioned JSONB
/// document per version, frozen on publish. An empty mapping removes the key (the operator has
/// cleared it). The body hash is recomputed so the draft's checksum still matches its bytes.
pub async fn set_draft_crm_mapping(
    pool: &sqlx::PgPool,
    quiz_id: Uuid,
    tenant_id: Uuid,
    mapping: &Value,
) -> Result<(), AppError> {
    let (draft_id, mut doc) = ensure_draft(pool, quiz_id, tenant_id).await?;
    let Some(obj) = doc.as_object_mut() else {
        return Err(AppError::BadRequest(
            "The quiz document is not an object.".into(),
        ));
    };
    let empty = mapping.as_object().map(|m| m.is_empty()).unwrap_or(true);
    if empty {
        obj.remove("crm_mapping");
    } else {
        obj.insert("crm_mapping".into(), mapping.clone());
    }
    let sum = checksum(&doc);
    sqlx::query(
        "UPDATE quiz_versions SET schema = $2, body_hash = $3
          WHERE id = $1 AND tenant_id = $4 AND published_at IS NULL",
    )
    .bind(draft_id)
    .bind(&doc)
    .bind(&sum)
    .bind(tenant_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The CRM field mapping held by the quiz's working DRAFT (`schema -> 'crm_mapping'`), when it has
/// one. `None` = this quiz has never saved a mapping in the versioned schema (the caller falls back
/// to the legacy per-quiz row).
pub async fn draft_crm_mapping(
    pool: &sqlx::PgPool,
    quiz_id: Uuid,
) -> Result<Option<Value>, AppError> {
    let row: Option<Option<Value>> = sqlx::query_scalar(
        "SELECT schema -> 'crm_mapping' FROM quiz_versions
          WHERE quiz_id = $1 AND published_at IS NULL
          ORDER BY version_number DESC LIMIT 1",
    )
    .bind(quiz_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.flatten())
}

/// The row a publish produced: what the caller (and the console) needs to name it.
pub struct Published {
    pub version_id: Uuid,
    pub version_number: i32,
    pub checksum: String,
    /// NULL only for a draft row (`published_at IS NULL` by definition); a publish INSERTs
    /// `now()`, so the value is present on every row this path produces. Typed `Option` because the
    /// column is nullable and a bare decode panics on NULL under `panic=abort` (gate rule 5e,
    /// kanban t_639d6a79: the deploy gate caught this on the first real draft row).
    pub published_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Freeze a quiz's draft as the next immutable version and make it live.
///
/// ONE publish path for every door (HTTP + MCP). It never UPDATEs a published row: it INSERTs the new
/// version, points `quizzes.active_version_id` at it, and drops the draft row — which is unpublished
/// by definition, so the immutability rule (`published_at IS NOT NULL` cannot change) is not bent.
pub async fn publish_for_campaign(
    pool: &sqlx::PgPool,
    campaign_id: Uuid,
    published_by: Option<Uuid>,
) -> Result<Published, AppError> {
    let (quiz_id, tenant_id) = ensure_quiz(pool, campaign_id).await?;
    // The address gate (kanban t_a3b25c31): publishing is what makes a quiz openable at
    // `<sub>.incentiveswift.com/q/<slug>`, so a workspace with no address cannot publish. Same
    // sentence, same 409, on every door that reaches this function (REST + MCP).
    // `require_address` takes a WORKSPACE id and `workspaces.id` is its own uuid — never the
    // account/tenant id (measured live 2026-12-14: passing `tenant_id` made every publish answer
    // 409 "Create your workspace first…", because no workspace row carries the account's uuid).
    // Resolve the account's default workspace first, exactly like the campaign-creation door does.
    let workspace_id = crate::subdomains::default_workspace(pool, tenant_id)
        .await?
        .ok_or_else(|| {
            AppError::Conflict(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.to_string())
        })?;
    crate::subdomains::require_address(pool, workspace_id).await?;
    let (draft_id, draft) = ensure_draft(pool, quiz_id, tenant_id).await?;
    validate_document(&draft)?;
    let sum = checksum(&draft);

    let latest: Option<(i32, String)> = sqlx::query_as(
        "SELECT version_number, body_hash FROM quiz_versions
          WHERE quiz_id = $1 AND tenant_id = $2 AND published_at IS NOT NULL
          ORDER BY version_number DESC LIMIT 1",
    )
    .bind(quiz_id)
    .bind(tenant_id)
    .fetch_optional(pool)
    .await?;
    if let Some((no, latest_sum)) = &latest {
        if latest_sum == &sum {
            return Err(AppError::Conflict(format!(
                "The draft is identical to version {no} — there is nothing to publish. Edit the draft first."
            )));
        }
    }

    let mut tx = pool.begin().await?;
    // The draft gives up its number so the published row takes the next one. Same document either
    // way — one row per version is the whole point of the model.
    sqlx::query(
        "DELETE FROM quiz_versions WHERE id = $1 AND tenant_id = $2 AND published_at IS NULL",
    )
    .bind(draft_id)
    .bind(tenant_id)
    .execute(&mut *tx)
    .await?;
    let row = sqlx::query(
        "INSERT INTO quiz_versions
             (tenant_id, quiz_id, version_number, schema, schema_version, body_hash, published_at,
              published_by)
         SELECT $1, $2, COALESCE(MAX(version_number),0)+1, $3, 1, $4, now(), $5
           FROM quiz_versions WHERE quiz_id = $2 AND tenant_id = $1
         RETURNING id, version_number, published_at",
    )
    .bind(tenant_id)
    .bind(quiz_id)
    .bind(&draft)
    .bind(&sum)
    .bind(published_by)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(ref d) if d.is_unique_violation() => AppError::Conflict(
            "Another publish for this quiz landed at the same moment. Reload and try again.".into(),
        ),
        other => AppError::from(other),
    })?;
    let version_id = row.get::<Uuid, _>("id");
    sqlx::query(
        "UPDATE quizzes SET active_version_id = $2, status = 'published', updated_at = now()
          WHERE id = $1 AND tenant_id = $3",
    )
    .bind(quiz_id)
    .bind(version_id)
    .bind(tenant_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(Published {
        version_id,
        version_number: row.get::<i32, _>("version_number"),
        checksum: sum,
        published_at: row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("published_at"),
    })
}

/// POST /api/v1/campaigns/{slug}/quiz-publish — freeze the draft as the next immutable version.
pub async fn publish(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let p = publish_for_campaign(
        &state.db,
        campaign.id,
        Uuid::parse_str(&user.account_id).ok(),
    )
    .await?;
    Ok(Json(json!({
        "published": true,
        "version_id": p.version_id,
        "version_no": p.version_number,
        "checksum": p.checksum,
        "published_at": p.published_at,
    })))
}

/// GET /api/v1/campaigns/{slug}/quiz-versions — the version history.
pub async fn list_versions(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let rows = sqlx::query(
        "SELECT v.id, v.version_number, v.body_hash, v.published_at
           FROM quiz_versions v JOIN quizzes q ON q.id = v.quiz_id
          WHERE q.campaign_id = $1 AND q.tenant_id = $2 AND v.published_at IS NOT NULL
          ORDER BY v.version_number DESC",
    )
    .bind(campaign.id)
    .bind(campaign.account_id)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "version_id": r.get::<Uuid, _>("id"),
                "version_no": r.get::<i32, _>("version_number"),
                "checksum": r.get::<String, _>("body_hash"),
                "published_at": r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("published_at"),
            })
        })
        .collect();
    Ok(Json(json!({ "versions": items })))
}

/// GET /api/v1/campaigns/{slug}/quiz-versions/{version_id} — the exact frozen JSON plus a
/// recomputation of its checksum. This is the round-trip surface: what was published, and whether it
/// still hashes to the value written at publish time.
pub async fn get_version(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path((slug, raw_version)): Path<(String, String)>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let version_id = Uuid::parse_str(raw_version.trim())
        .map_err(|_| AppError::NotFound("No such quiz version for this campaign.".into()))?;
    let row = sqlx::query(
        "SELECT v.id, v.version_number, v.schema, v.body_hash, v.published_at
           FROM quiz_versions v JOIN quizzes q ON q.id = v.quiz_id
          WHERE v.id = $1 AND q.campaign_id = $2 AND q.tenant_id = $3
            AND v.published_at IS NOT NULL",
    )
    .bind(version_id)
    .bind(campaign.id)
    .bind(campaign.account_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("No such quiz version for this campaign.".into()))?;
    let document: Value = row.get("schema");
    let stored: String = row.get("body_hash");
    let now = checksum(&document);
    Ok(Json(json!({
        "version_id": version_id,
        "version_no": row.get::<i32, _>("version_number"),
        "published_at": row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("published_at"),
        "checksum": stored,
        "checksum_now": now,
        "unchanged": stored == now,
        "document": document,
    })))
}

// ── backfill from the legacy per-question tables ────────────────────────────────────────────────

struct LegacyQuestion {
    id: Uuid,
    question_key: String,
    question_text: String,
    question_type: String,
    sort_order: i32,
    correct_answer: Option<String>,
    score_weight: i32,
    options: Option<Value>,
    crm_field: Option<String>,
}

/// Legacy options are an array of the exact strings the player posts back; a few rows written by the
/// older editor carry `{"value"|"label": "..."}` objects instead. Both shapes are read so a backfill
/// never silently drops a question's answers.
fn legacy_labels(q: &LegacyQuestion) -> Vec<String> {
    match q.options.as_ref().and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .filter_map(|o| match o {
                Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
                Value::Object(m) => m
                    .get("value")
                    .or_else(|| m.get("label"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string),
                _ => None,
            })
            .collect(),
        None => Vec::new(),
    }
}

fn legacy_step_type(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "text" | "short_text" | "long_text" | "free_text" => "text",
        "multi" | "multiple" | "multiple_choice" | "multi_select" => "multi",
        _ => "single",
    }
}

/// Build a v1 DAG out of the legacy rows. Deterministic: identical rows produce an identical document,
/// so a re-run is comparable by checksum.
fn backfill_document(questions: &[LegacyQuestion]) -> Option<Value> {
    if questions.is_empty() {
        return None;
    }
    let mut ordered: Vec<&LegacyQuestion> = questions.iter().collect();
    ordered.sort_by_key(|q| (q.sort_order, q.id));

    let step_ids: Vec<String> = ordered
        .iter()
        .map(|q| stable_uuid(&format!("incentiveswift:quiz-step:{}", q.id)).to_string())
        .collect();

    let mut steps = Map::new();
    for (idx, q) in ordered.iter().enumerate() {
        let next = step_ids
            .get(idx + 1)
            .cloned()
            .unwrap_or_else(|| "optin".to_string());
        let mut step = Map::new();
        let kind = legacy_step_type(&q.question_type);
        step.insert("type".into(), json!(kind));
        step.insert("text".into(), json!(q.question_text));
        // The legacy editor's CRM mapping, carried through so Stage 4 does not have to re-ask for it.
        if let Some(field) = q.crm_field.as_deref().filter(|f| !f.trim().is_empty()) {
            step.insert("crm_field".into(), json!(field));
        }
        if kind == "text" {
            step.insert("next".into(), json!(next));
        } else {
            let mut labels = legacy_labels(q);
            if labels.is_empty() {
                // A choice question with no options cannot be answered. Its correct answer is the one
                // string the legacy scorer compared against, so that is what the player can give.
                if let Some(ca) = q.correct_answer.as_deref() {
                    labels = vec![ca.to_string()];
                }
            }
            if labels.is_empty() {
                // Still nothing answerable: publish it as a text step rather than a quiz the player
                // can never get past.
                step.insert("type".into(), json!("text"));
                step.insert("next".into(), json!(next));
            } else {
                let correct = q
                    .correct_answer
                    .as_deref()
                    .map(|c| c.trim().to_lowercase())
                    .unwrap_or_default();
                let options: Vec<Value> = labels
                    .iter()
                    .enumerate()
                    .map(|(i, label)| {
                        let oid = stable_uuid(&format!("incentiveswift:quiz-option:{}:{i}", q.id));
                        let points =
                            if !correct.is_empty() && label.trim().to_lowercase() == correct {
                                q.score_weight.max(0)
                            } else {
                                0
                            };
                        json!({
                            "id": oid,
                            "label": label,
                            "next": next.clone(),
                            "points": points,
                            "tags": [],
                        })
                    })
                    .collect();
                step.insert("options".into(), Value::Array(options));
            }
        }
        if !q.question_key.trim().is_empty() {
            // Informational only; the immutable id is the step key.
            step.insert("legacy_key".into(), json!(q.question_key));
        }
        steps.insert(step_ids[idx].clone(), Value::Object(step));
    }

    Some(json!({
        "start": step_ids[0],
        "steps": Value::Object(steps),
        "backfilled_from": "questions_rows",
    }))
}

/// POST /api/v1/campaigns/{slug}/quiz-backfill — turn the legacy question rows into a published v1.
///
/// Safe in the direction that matters: if any version already exists it refuses and changes nothing.
/// The OLD reader is untouched — `/play/:id/questions` keeps serving the legacy rows until Stage 6.
pub async fn backfill(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;

    let existing: Option<i32> = sqlx::query_scalar(
        "SELECT MAX(v.version_number) FROM quiz_versions v
           JOIN quizzes q ON q.id = v.quiz_id
          WHERE q.campaign_id = $1 AND q.tenant_id = $2 AND v.published_at IS NOT NULL",
    )
    .bind(campaign.id)
    .bind(campaign.account_id)
    .fetch_one(&state.db)
    .await?;
    if let Some(no) = existing {
        return Err(AppError::Conflict(format!(
            "This quiz is already published (version {no}). A backfill cannot overwrite published history — publish a new version instead."
        )));
    }

    let rows = sqlx::query(
        "SELECT id, question_key, question_text, question_type, sort_order,
                correct_answer, score_weight, options, crm_field
           FROM questions WHERE campaign_id = $1",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    let legacy: Vec<LegacyQuestion> = rows
        .iter()
        .map(|r| LegacyQuestion {
            id: r.get("id"),
            question_key: r.get("question_key"),
            question_text: r.get("question_text"),
            question_type: r
                .get::<Option<String>, _>("question_type")
                .unwrap_or_default(),
            sort_order: r.get::<Option<i32>, _>("sort_order").unwrap_or(0),
            correct_answer: r.get("correct_answer"),
            score_weight: r.get::<i32, _>("score_weight"),
            options: r.get("options"),
            crm_field: r.get("crm_field"),
        })
        .collect();

    let Some(doc) = backfill_document(&legacy) else {
        return Ok(Json(json!({
            "backfilled": false,
            "legacy_questions": 0,
            "reason": "This campaign has no legacy quiz questions, so there is nothing to convert. Its existing mechanic is unchanged.",
        })));
    };
    validate_document(&doc)?;
    let sum = checksum(&doc);
    // Seed the working draft with the converted document, then publish it as v1 through the ONE
    // publish path — a backfill can never write a version the normal door could not have written.
    let (quiz_id, tenant_id) = ensure_quiz(&state.db, campaign.id).await?;
    let (draft_id, _seed) = ensure_draft(&state.db, quiz_id, tenant_id).await?;
    sqlx::query(
        "UPDATE quiz_versions SET schema = $2, body_hash = $3
          WHERE id = $1 AND tenant_id = $4 AND published_at IS NULL",
    )
    .bind(draft_id)
    .bind(&doc)
    .bind(&sum)
    .bind(campaign.account_id)
    .execute(&state.db)
    .await?;
    let p = publish_for_campaign(
        &state.db,
        campaign.id,
        Uuid::parse_str(&user.account_id).ok(),
    )
    .await?;
    Ok(Json(json!({
        "backfilled": true,
        "version_id": p.version_id,
        "version_no": p.version_number,
        "steps": legacy.len(),
        "checksum": p.checksum,
    })))
}

// ── public read + submit ────────────────────────────────────────────────────────────────────────

/// The campaign behind a public slug, with the two play-time gates the legacy player already applies:
/// it must be ACTIVE, and the owner's tier must include the mechanic. Serving a quiz the owner is no
/// longer entitled to (or one that was paused) is how a paused campaign keeps taking answers.
async fn public_campaign(
    state: &AppState,
    slug: &str,
) -> Result<crate::db::campaigns::Campaign, AppError> {
    let campaign = crate::db::campaigns::get_campaign_by_slug(&state.db, slug)
        .await
        .map_err(|_| AppError::NotFound("This campaign has no published quiz yet.".into()))?;
    if campaign.status != "active" {
        return Err(AppError::Forbidden(
            "This campaign is not accepting entries right now.".to_string(),
        ));
    }
    crate::access::feature_gate::enforce_mechanic_feature(
        state,
        &campaign.account_id.to_string(),
        &campaign.r#type,
    )
    .await?;
    Ok(campaign)
}

async fn published_version(
    state: &AppState,
    campaign: &crate::db::campaigns::Campaign,
) -> Result<(Uuid, i32, Value), AppError> {
    let row = sqlx::query(
        "SELECT v.id, v.version_number, v.schema
           FROM quizzes q JOIN quiz_versions v ON v.id = q.active_version_id
          WHERE q.campaign_id = $1 AND q.tenant_id = $2
            AND v.tenant_id = q.tenant_id",
    )
    .bind(campaign.id)
    .bind(campaign.account_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("This campaign has no published quiz yet.".into()))?;
    Ok((
        row.get::<Uuid, _>("id"),
        row.get::<i32, _>("version_number"),
        row.get::<Value, _>("schema"),
    ))
}

/// GET /api/v1/quizzes/{slug}/version — PUBLIC, cacheable, answer-free.
pub async fn get_published(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let campaign = public_campaign(&state, &slug).await?;
    let (version_id, version_no, document) = published_version(&state, &campaign).await?;
    // The version id IS the validator: a page rendered from v3 can never be scored against v4, because
    // the submit refuses a version_id that is no longer the published one.
    let etag = format!("\"{version_id}\"");
    if let Some(inm) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    {
        if inm.split(',').any(|t| t.trim() == etag || t.trim() == "*") {
            let mut res = StatusCode::NOT_MODIFIED.into_response();
            if let Ok(v) = HeaderValue::from_str(&etag) {
                res.headers_mut().insert(header::ETAG, v);
            }
            res.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=60"),
            );
            return Ok(res);
        }
    }
    let body = json!({
        "campaign": slug,
        "version_id": version_id,
        "version_no": version_no,
        "quiz": public_document(&document),
    })
    .to_string();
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

#[derive(serde::Deserialize)]
pub struct SubmitBody {
    /// The client may pass the version it rendered. If given and stale, the submit is refused rather
    /// than scored against a document the visitor never saw.
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub answers: Map<String, Value>,
    /// Used by the anti-fraud door (rate/disposable checks) and stored on the response row, so the
    /// Stage-4 delivery worker never has to re-ask for it. Lead info is TYPED on the row (PII rule):
    /// these land in their own columns, never inside a jsonb blob.
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub business_name: Option<String>,
    /// Genuinely custom answers (a field the operator invented), never a home for the typed lead.
    #[serde(default)]
    pub custom_fields: Map<String, Value>,
}

/// POST /api/v1/quizzes/{slug}/responses — PUBLIC submit, validated against the published document.
pub async fn submit(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Json(body): Json<SubmitBody>,
) -> Result<Json<Value>, AppError> {
    crate::anti_fraud::guard_capture("quiz_submit", &headers, body.email.as_deref())?;
    let campaign = public_campaign(&state, &slug).await?;
    let (version_id, version_no, document) = published_version(&state, &campaign).await?;

    if let Some(given) = body.version_id.as_deref() {
        if given.trim() != version_id.to_string() {
            return Err(AppError::Conflict(
                "This quiz changed while you were taking it. Reload the page and answer again."
                    .into(),
            ));
        }
    }

    let (path, score, tags) = walk(&document, &body.answers)?;
    if path.is_empty() {
        return Err(AppError::BadRequest(
            "No answers were received for this quiz.".into(),
        ));
    }
    let text = |v: &Option<String>| -> Option<String> {
        v.as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty() && e.len() <= 320)
            .map(str::to_string)
    };
    let email = text(&body.email);
    let first_name = text(&body.first_name);
    let last_name = text(&body.last_name);
    let phone = text(&body.phone);
    let business_name = text(&body.business_name);

    // The phone box is the fleet's phone box (lead-capture contract §2, kanban t_639d6a79): a value
    // that cannot be stored as sent is refused with the ONE contract sentence, 422, before any row
    // exists. Checked on the raw trimmed value on purpose — `text()` drops over-long strings, and a
    // silently dropped phone is a silent save, which the contract forbids.
    if let Some(raw) = body
        .phone
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        crate::quiz_fields::validate_value("phone", raw).map_err(AppError::UnprocessableEntity)?;
    }

    let session_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO quiz_sessions
           (id, tenant_id, quiz_version_id, responses, path, score, tags, status, started_at,
            completed_at, lead_email, lead_first_name, lead_last_name, lead_phone,
            lead_business_name, custom_fields)
         VALUES ($1,$2,$3,$4,$5,$6,$7,'completed',now(),now(),$8,$9,$10,$11,$12,$13)",
    )
    .bind(session_id)
    .bind(campaign.account_id)
    .bind(version_id)
    .bind(Value::Object(body.answers.clone()))
    .bind(Value::Array(
        path.iter().cloned().map(Value::String).collect(),
    ))
    .bind(score)
    .bind(&tags)
    .bind(&email)
    .bind(&first_name)
    .bind(&last_name)
    .bind(&phone)
    .bind(&business_name)
    .bind(Value::Object(body.custom_fields.clone()))
    .execute(&state.db)
    .await?;

    // ACT ASYNC (D3, card t_de9af479): the visitor gets their result now; a delivery job carries the
    // lead outward. Never an HTTP call in this path — a slow CRM must not freeze a quiz.
    let quiz_id: Uuid =
        sqlx::query_scalar("SELECT quiz_id FROM quiz_versions WHERE id = $1 AND tenant_id = $2")
            .bind(version_id)
            .bind(campaign.account_id)
            .fetch_one(&state.db)
            .await?;
    crate::quiz_delivery::enqueue_completed(
        &state.db,
        &crate::quiz_delivery::Completed {
            tenant_id: campaign.account_id,
            quiz_id,
            version_id,
            session_id,
            campaign_slug: campaign.slug.clone(),
            person_email: email.clone(),
            person_first: first_name.clone(),
            person_last: last_name.clone(),
            person_phone: phone.clone(),
            score,
            tags: tags.clone(),
            answers: body.answers.clone(),
            path: path.clone(),
            document: document.clone(),
        },
    )
    .await;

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

#[cfg(test)]
mod tests {
    use super::*;

    fn uuid(n: u128) -> String {
        Uuid::from_u128(n).to_string()
    }

    fn sample_doc() -> Value {
        let q1 = uuid(1);
        let q2 = uuid(2);
        let o1 = uuid(101);
        let o2 = uuid(102);
        let o3 = uuid(201);
        let o4 = uuid(202);
        json!({
            "start": q1,
            "steps": {
                q1: {
                    "type": "single",
                    "text": "What is your goal?",
                    "options": [
                        {"id": o1, "label": "Lose weight", "next": q2, "points": 10, "tags": ["goal:weight_loss"]},
                        {"id": o2, "label": "Get fit", "next": q2, "points": 5, "tags": ["goal:fitness"]}
                    ]
                },
                q2: {
                    "type": "multi",
                    "text": "Which applies?",
                    "options": [
                        {"id": o3, "label": "A", "next": "result:winners", "points": 2, "tags": ["seg:a"]},
                        {"id": o4, "label": "B", "next": "optin", "points": 3, "tags": ["seg:b"]}
                    ]
                }
            }
        })
    }

    #[test]
    fn validates_a_well_formed_document() {
        assert!(validate_document(&sample_doc()).is_ok());
    }

    #[test]
    fn refuses_a_step_keyed_by_something_other_than_a_uuid() {
        let mut doc = sample_doc();
        doc["steps"]["not-a-uuid"] = json!({"type": "text", "text": "x"});
        let err = validate_document(&doc).unwrap_err().to_string();
        assert!(err.contains("must be keyed by a UUID"), "{err}");
    }

    #[test]
    fn refuses_a_dangling_link() {
        let mut doc = sample_doc();
        doc["steps"][uuid(1)]["options"][1]["next"] = json!("somewhere-else");
        let err = validate_document(&doc).unwrap_err().to_string();
        assert!(err.contains("is not a step, a result"), "{err}");
    }

    #[test]
    fn refuses_an_unclean_crm_tag() {
        let mut doc = sample_doc();
        doc["steps"][uuid(1)]["options"][0]["tags"] = json!(["Goal Weight Loss!"]);
        let err = validate_document(&doc).unwrap_err().to_string();
        assert!(err.contains("tags use letters"), "{err}");
    }

    #[test]
    fn refuses_duplicate_option_ids() {
        let mut doc = sample_doc();
        doc["steps"][uuid(2)]["options"][1]["id"] = json!(uuid(101));
        let err = validate_document(&doc).unwrap_err().to_string();
        assert!(err.contains("appears twice"), "{err}");
    }

    #[test]
    fn refuses_a_text_step_carrying_options() {
        let mut doc = sample_doc();
        doc["steps"][uuid(2)]["type"] = json!("text");
        let err = validate_document(&doc).unwrap_err().to_string();
        assert!(err.contains("cannot carry answer options"), "{err}");
    }

    #[test]
    fn walk_scores_tags_and_follows_the_path() {
        let doc = sample_doc();
        let mut answers = Map::new();
        answers.insert(uuid(1), json!(uuid(101)));
        answers.insert(uuid(2), json!([uuid(201), uuid(202)]));
        let (path, score, tags) = walk(&doc, &answers).unwrap();
        assert_eq!(path, vec![uuid(1), uuid(2)]);
        assert_eq!(score, 15);
        assert_eq!(tags, vec!["goal:weight_loss", "seg:a", "seg:b"]);
    }

    #[test]
    fn walk_refuses_an_option_from_another_question() {
        let doc = sample_doc();
        let mut answers = Map::new();
        answers.insert(uuid(1), json!(uuid(201)));
        let err = walk(&doc, &answers).unwrap_err().to_string();
        assert!(err.contains("is not an option of the question"), "{err}");
    }

    #[test]
    fn walk_refuses_an_answer_to_a_step_not_on_the_path() {
        let doc = sample_doc();
        let mut answers = Map::new();
        answers.insert(uuid(2), json!(uuid(201)));
        let err = walk(&doc, &answers).unwrap_err().to_string();
        assert!(err.contains("not on this path"), "{err}");
    }

    #[test]
    fn walk_refuses_two_answers_on_a_single_choice_step() {
        let doc = sample_doc();
        let mut answers = Map::new();
        answers.insert(uuid(1), json!([uuid(101), uuid(102)]));
        let err = walk(&doc, &answers).unwrap_err().to_string();
        assert!(err.contains("takes one answer"), "{err}");
    }

    #[test]
    fn public_projection_strips_every_scoring_and_crm_field() {
        let doc = sample_doc();
        let pubdoc = public_document(&doc);
        let text = pubdoc.to_string();
        assert!(!text.contains("points"), "{text}");
        assert!(!text.contains("tags"), "{text}");
        assert!(!text.contains("goal:weight_loss"), "{text}");
        // ids and labels survive, or the player cannot render or submit anything
        assert!(text.contains(&uuid(101)));
        assert!(text.contains("Lose weight"));
        assert_eq!(pubdoc["start"], doc["start"]);
    }

    fn legacy() -> Vec<LegacyQuestion> {
        vec![
            LegacyQuestion {
                id: Uuid::from_u128(9001),
                question_key: "q1".into(),
                question_text: "First?".into(),
                question_type: "single_choice".into(),
                sort_order: 1,
                correct_answer: Some("b".into()),
                score_weight: 2,
                options: Some(json!(["a", "b"])),
                crm_field: Some("goal".into()),
            },
            LegacyQuestion {
                id: Uuid::from_u128(9002),
                question_key: "q2".into(),
                question_text: "Second?".into(),
                question_type: "single_choice".into(),
                sort_order: 2,
                correct_answer: Some("y".into()),
                score_weight: 1,
                options: Some(json!(["y", "z"])),
                crm_field: None,
            },
        ]
    }

    #[test]
    fn backfill_builds_a_valid_dag_with_the_legacy_weights() {
        let doc = backfill_document(&legacy()).unwrap();
        validate_document(&doc).unwrap();
        let steps = doc["steps"].as_object().unwrap();
        assert_eq!(steps.len(), 2);
        let start = doc["start"].as_str().unwrap();
        let first = &doc["steps"][start];
        assert_eq!(first["text"], "First?");
        let opts = first["options"].as_array().unwrap();
        assert_eq!(opts.len(), 2);
        assert_eq!(opts[1]["points"], 2); // the correct answer carries the legacy weight
        assert_eq!(opts[0]["points"], 0);
        // the last question links to the opt-in step
        let second = steps.values().find(|s| s["text"] == "Second?").unwrap();
        assert_eq!(second["options"][1]["next"], "optin");
    }

    #[test]
    fn backfill_is_deterministic() {
        let a = checksum(&backfill_document(&legacy()).unwrap());
        let b = checksum(&backfill_document(&legacy()).unwrap());
        assert_eq!(a, b);
    }

    #[test]
    fn backfill_of_nothing_is_nothing() {
        assert!(backfill_document(&[]).is_none());
    }

    #[test]
    fn a_question_with_no_options_becomes_a_text_step() {
        let mut rows = legacy();
        rows[0].options = None;
        rows[0].correct_answer = None;
        let doc = backfill_document(&rows).unwrap();
        validate_document(&doc).unwrap();
        let start = doc["start"].as_str().unwrap();
        assert_eq!(doc["steps"][start]["type"], "text");
    }
}
