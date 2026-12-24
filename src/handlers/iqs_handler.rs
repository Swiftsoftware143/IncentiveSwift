//! IQS (Intelligent Qualifying Survey) — rule-based qualifying funnel system.
//!
//! Completely separate from campaigns. Funnels are survey/questionnaire flows
//! with field-type validation at submission time.
//!
//! ## Tagging System
//!
//! Each funnel has a `source_tag` applied to every submission.
//! Each question's options can declare an answer→tag mapping:
//!   `{"label": "Yes", "value": "yes", "tag": "interested_in_premium"}`
//! When the user selects that answer, the tag is applied to the contact.

use crate::delivery::coreswift_external::IqsAnswerField;
use crate::error::AppError;
use crate::handlers::tri_state::double_option;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct IqsFunnel {
    pub id: Uuid,
    pub account_id: Uuid,
    pub name: String,
    pub funnel_type: String,
    pub description: Option<String>,
    pub status: String,
    pub source_tag: Option<String>,
    pub theme: Value,
    pub config: Value,
    pub slug: String,
    pub response_count: i32,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct IqsQuestion {
    pub id: Uuid,
    pub funnel_id: Uuid,
    pub question_key: String,
    pub question_text: String,
    pub question_type: String,
    pub sort_order: i32,
    pub required: bool,
    pub options: Value,
    pub config: Value,
    pub crm_field: Option<String>,
    pub crm_field_type: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct IqsSubmission {
    pub id: Uuid,
    pub funnel_id: Uuid,
    pub contact_id: Uuid,
    pub answers: Value,
    pub total_score: i32,
    pub outcome: Option<String>,
    pub tags_applied: Vec<String>,
    pub source: Value,
    pub classification: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

// ---------------------------------------------------------------------------
// Input structs
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct CreateFunnelInput {
    pub name: String,
    pub funnel_type: Option<String>,
    pub description: Option<String>,
    pub source_tag: Option<String>,
    pub theme: Option<Value>,
    pub config: Option<Value>,
    pub slug: Option<String>,
}

#[derive(Deserialize)]
pub struct UpdateFunnelInput {
    pub name: Option<String>,
    pub funnel_type: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    /// Tri-state (kanban t_2371942d): absent = keep, `null` = clear, a value = set. Before this the
    /// plain `Option<Option<String>>` read `null` as "keep", so a funnel's source tag could never be
    /// removed. See `crate::handlers::tri_state::double_option`.
    #[serde(default, deserialize_with = "double_option")]
    pub source_tag: Option<Option<String>>,
    pub theme: Option<Value>,
    pub config: Option<Value>,
    pub slug: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateQuestionInput {
    pub question_key: String,
    pub question_text: String,
    pub question_type: Option<String>,
    pub sort_order: Option<i32>,
    pub required: Option<bool>,
    pub options: Option<Value>,
    pub config: Option<Value>,
    pub crm_field: Option<String>,
    pub crm_field_type: Option<String>,
}

#[derive(Deserialize)]
pub struct UpdateQuestionInput {
    pub question_key: Option<String>,
    pub question_text: Option<String>,
    pub question_type: Option<String>,
    pub sort_order: Option<i32>,
    pub required: Option<bool>,
    pub options: Option<Value>,
    pub config: Option<Value>,
    /// Tri-state (kanban t_2371942d): the served builder (`www-app/iqs.html`) sends
    /// `crm_field: q.crm_field || null` when the operator blanks the box, and before this the
    /// writer read that `null` as "keep" — a CRM mapping could never be removed from the UI.
    #[serde(default, deserialize_with = "double_option")]
    pub crm_field: Option<Option<String>>,
    /// Same tri-state as `crm_field` — the served builder blanks both together.
    #[serde(default, deserialize_with = "double_option")]
    pub crm_field_type: Option<Option<String>>,
}

#[derive(Deserialize)]
pub struct ReorderInput {
    pub question_ids: Vec<Uuid>,
}

// `iqs_rules` RETIRED 2026-12-01 (kanban t_95faac11, GAP C) — the input types went with the
// handlers below. See migrations/20261201_retire_iqs_rules.sql for the census that made it safe.

/// `iqs_funnels` column widths, measured from the LIVE `information_schema` 2026-10-17:
/// `name`/`slug`/`source_tag` are `varchar(255)`, `funnel_type` `varchar(50)`, `status`
/// `varchar(20)`. Neither writer checked any of them, so a 300-character funnel name — or an
/// explicit over-long slug, or a 300-character generated one, since `slugify` derives the slug from
/// the name — reached the INSERT and the operator's screen answered
/// `500 {"code":500,"error":"Internal server error"}` (measured LIVE 2026-10-17 on a probe
/// account). Refused at the door instead, with the field and its width named.
const FUNNEL_NAME_CHARS: usize = 255;
const FUNNEL_SLUG_CHARS: usize = 255;
const FUNNEL_TYPE_CHARS: usize = 50;
const FUNNEL_SOURCE_TAG_CHARS: usize = 255;
const FUNNEL_STATUS_CHARS: usize = 20;

/// Refuse any funnel text a column cannot hold, before the write.
fn check_funnel_text(pairs: &[(&str, &str, usize)]) -> Result<(), AppError> {
    for (label, value, cap) in pairs {
        crate::security::display_name::check_len(value, *cap, label)
            .map_err(AppError::UnprocessableEntity)?;
    }
    Ok(())
}

/// One answer in a submission.
#[derive(Deserialize)]
pub struct AnswerBody {
    pub question_id: Uuid,
    pub value: String,
    pub score: Option<i32>,
}

#[derive(Deserialize)]
pub struct SubmitBody {
    pub contact: ContactBody,
    /// The entrant's age confirmation, enforced when the campaign's rules set a minimum age.
    #[serde(default)]
    pub age_confirmed: Option<bool>,
    pub answers: Vec<AnswerBody>,
    pub source: Option<Value>,
}

#[derive(Deserialize)]
pub struct ContactBody {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
}

#[derive(Deserialize)]
pub struct PaginationQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

// ---------------------------------------------------------------------------
// Funnel CRUD
// ---------------------------------------------------------------------------

/// GET /api/v1/iqs/funnels — list funnels for the authenticated account.
pub async fn list_funnels(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Query(pag): Query<PaginationQuery>,
) -> Result<Json<Value>, AppError> {
    let limit = pag.limit.unwrap_or(50).min(200);
    let offset = pag.offset.unwrap_or(0);

    let rows = sqlx::query_as::<_, IqsFunnel>(
        r#"SELECT id, account_id, name, funnel_type, description, status,
                   source_tag, theme, config, slug, response_count,
                   created_at, updated_at
            FROM iqs_funnels
           WHERE account_id = $1::uuid
           ORDER BY created_at DESC
           LIMIT $2 OFFSET $3"#,
    )
    .bind(&user.account_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(json!({ "data": rows })))
}

/// POST /api/v1/iqs/funnels — create a new funnel.
pub async fn create_funnel(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<CreateFunnelInput>,
) -> Result<Json<Value>, AppError> {
    let id = Uuid::new_v4();
    // A NAME IS NOT A LAND GRAB (2026-11-04). `iqs_funnels.slug` is unique across the WHOLE
    // install because the public player answers by it (`/iqs/play/<slug>`), and this handler
    // used to refuse a name-derived slug that any other workspace already held — 400 "A funnel
    // with slug 'x' already exists". Measured live: a brand-new account could not create a
    // survey called "Probe builder survey" because a probe workspace had minted it, the builder
    // has no slug field to edit, and the sentence told the customer another workspace held that
    // name. A DERIVED slug takes the next free suffix below; a CALLER-SUPPLIED slug keeps the
    // strict refusal, because that caller asked for that exact address.
    let requested_slug = body.slug.clone();
    let mut slug = requested_slug
        .clone()
        .unwrap_or_else(|| slugify(&body.name));
    // The base every suffixed candidate is built from: the ORIGINAL derived slug, never the one the
    // loop is holding (re-deriving from it would eat the name's own trailing digits).
    let derived_slug = slug.clone();
    let funnel_type = body.funnel_type.unwrap_or_else(|| "survey".to_string());
    check_funnel_text(&[
        ("name", &body.name, FUNNEL_NAME_CHARS),
        ("slug", &slug, FUNNEL_SLUG_CHARS),
        ("funnel_type", &funnel_type, FUNNEL_TYPE_CHARS),
        (
            "source_tag",
            body.source_tag.as_deref().unwrap_or(""),
            FUNNEL_SOURCE_TAG_CHARS,
        ),
    ])?;
    let theme = body.theme.unwrap_or_else(|| {
        json!({
            "preset": "dark_modern",
            "bg_gradient": "linear-gradient(135deg, #0f172a 0%, #1e293b 100%)",
            "accent_color": "#8b5cf6",
            "font_family": "Inter",
            "logo_url": null,
            "button_style": "rounded"
        })
    });
    let config = body.config.unwrap_or_else(|| {
        json!({
            "show_progress_bar": true,
            "allow_skip": false,
            "collect_email": true,
            "collect_name": true,
            "collect_phone": false,
            "redirect_url": null,
            "passing_score": 70,
            "max_attempts": 1
        })
    });

    // SLUG UNIQUENESS: a derived slug walks suffixes until one is free; an explicit one is exact.
    let mut n: u32 = 2;
    loop {
        let taken: Option<String> =
            sqlx::query_scalar("SELECT slug FROM iqs_funnels WHERE slug = $1")
                .bind(&slug)
                .fetch_optional(&state.db)
                .await?;
        if taken.is_none() {
            break;
        }
        if requested_slug.is_some() {
            return Err(AppError::BadRequest(format!(
                "A funnel with slug '{}' already exists",
                slug
            )));
        }
        // The SUFFIX is what must survive the column: trim the BASE, never the counter.
        let suffix = format!("-{n}");
        let keep = FUNNEL_SLUG_CHARS.saturating_sub(suffix.len()).max(1);
        let base: String = derived_slug
            .trim_end_matches('-')
            .chars()
            .take(keep)
            .collect();
        let base = if base.is_empty() {
            "survey".to_string()
        } else {
            base
        };
        slug = format!("{base}{suffix}");
        n += 1;
        if n > 100 {
            return Err(AppError::Conflict(
                "Could not find a free survey address — rename the survey and try again."
                    .to_string(),
            ));
        }
    }

    sqlx::query(
        r#"INSERT INTO iqs_funnels
           (id, account_id, name, funnel_type, description, status, source_tag,
            theme, config, slug, response_count)
           VALUES ($1, $2::uuid, $3, $4, $5, 'draft', $6, $7::jsonb, $8::jsonb, $9, 0)"#,
    )
    .bind(id)
    .bind(&user.account_id)
    .bind(&body.name)
    .bind(&funnel_type)
    .bind(&body.description)
    .bind(&body.source_tag)
    .bind(&theme)
    .bind(&config)
    .bind(&slug)
    .execute(&state.db)
    .await?;

    let funnel = sqlx::query_as::<_, IqsFunnel>("SELECT * FROM iqs_funnels WHERE id = $1")
        .bind(id)
        .fetch_one(&state.db)
        .await?;

    Ok(Json(json!({ "data": funnel, "slug": slug })))
}

/// GET /api/v1/iqs/funnels/:id — get a single funnel by ID.
pub async fn get_funnel(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    let funnel = sqlx::query_as::<_, IqsFunnel>(
        "SELECT * FROM iqs_funnels WHERE id = $1 AND account_id = $2::uuid",
    )
    .bind(id)
    .bind(&user.account_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Funnel not found".into()))?;

    Ok(Json(json!({ "data": funnel })))
}

/// PUT /api/v1/iqs/funnels/:id — update a funnel.
pub async fn update_funnel(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateFunnelInput>,
) -> Result<Json<Value>, AppError> {
    // Fetch existing to merge
    let existing = sqlx::query_as::<_, IqsFunnel>(
        "SELECT * FROM iqs_funnels WHERE id = $1 AND account_id = $2::uuid",
    )
    .bind(id)
    .bind(&user.account_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Funnel not found".into()))?;

    let name = body.name.unwrap_or(existing.name);
    let funnel_type = body.funnel_type.unwrap_or(existing.funnel_type);
    let description = body.description.or(existing.description);
    let status = body.status.unwrap_or(existing.status);
    let source_tag = body.source_tag.unwrap_or(existing.source_tag);
    let theme = body.theme.unwrap_or(existing.theme);
    let config = body.config.unwrap_or(existing.config);
    let slug = body.slug.unwrap_or(existing.slug);

    check_funnel_text(&[
        ("name", &name, FUNNEL_NAME_CHARS),
        ("slug", &slug, FUNNEL_SLUG_CHARS),
        ("funnel_type", &funnel_type, FUNNEL_TYPE_CHARS),
        ("status", &status, FUNNEL_STATUS_CHARS),
        (
            "source_tag",
            source_tag.as_deref().unwrap_or(""),
            FUNNEL_SOURCE_TAG_CHARS,
        ),
    ])?;

    sqlx::query(
        r#"UPDATE iqs_funnels
              SET name = $1, funnel_type = $2, description = $3, status = $4,
                  source_tag = $5, theme = $6::jsonb, config = $7::jsonb,
                  slug = $8, updated_at = NOW()
            WHERE id = $9"#,
    )
    .bind(&name)
    .bind(&funnel_type)
    .bind(&description)
    .bind(&status)
    .bind(&source_tag)
    .bind(&theme)
    .bind(&config)
    .bind(&slug)
    .bind(id)
    .execute(&state.db)
    .await?;

    let updated = sqlx::query_as::<_, IqsFunnel>("SELECT * FROM iqs_funnels WHERE id = $1")
        .bind(id)
        .fetch_one(&state.db)
        .await?;

    Ok(Json(json!({ "data": updated })))
}

/// DELETE /api/v1/iqs/funnels/:id — delete a funnel (cascades questions, rules, submissions).
pub async fn delete_funnel(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    let result = sqlx::query("DELETE FROM iqs_funnels WHERE id = $1 AND account_id = $2::uuid")
        .bind(id)
        .bind(&user.account_id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(AppError::NotFound("Funnel not found".into()));
    }

    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// Questions CRUD
// ---------------------------------------------------------------------------

/// GET /api/v1/iqs/funnels/:id/questions — list questions for a funnel.
pub async fn list_questions(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    // Verify ownership
    verify_funnel_ownership(&state.db, &user.account_id, id).await?;

    let questions = sqlx::query_as::<_, IqsQuestion>(
        r#"SELECT * FROM iqs_questions
            WHERE funnel_id = $1
            ORDER BY sort_order ASC, created_at ASC"#,
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(json!({ "data": questions })))
}

/// POST /api/v1/iqs/funnels/:id/questions — create a new question.
pub async fn create_question(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
    Json(body): Json<CreateQuestionInput>,
) -> Result<Json<Value>, AppError> {
    verify_funnel_ownership(&state.db, &user.account_id, id).await?;

    let qid = Uuid::new_v4();
    let question_type = body
        .question_type
        .unwrap_or_else(|| "single_choice".to_string());
    let required = body.required.unwrap_or(true);
    let options = body.options.unwrap_or_else(|| json!([]));
    let question_config = body.config.unwrap_or_else(|| json!({}));

    // Auto-assign sort_order if not given
    let sort_order = match body.sort_order {
        Some(s) => s,
        None => {
            let max: Option<i32> = sqlx::query_scalar(
                "SELECT MAX(sort_order) FROM iqs_questions WHERE funnel_id = $1",
            )
            .bind(id)
            .fetch_one(&state.db)
            .await?;
            max.unwrap_or(-1) + 1
        }
    };

    sqlx::query(
        r#"INSERT INTO iqs_questions
           (id, funnel_id, question_key, question_text, question_type,
            sort_order, required, options, config, crm_field, crm_field_type)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8::jsonb, $9::jsonb, $10, $11)"#,
    )
    .bind(qid)
    .bind(id)
    .bind(&body.question_key)
    .bind(&body.question_text)
    .bind(&question_type)
    .bind(sort_order)
    .bind(required)
    .bind(&options)
    .bind(&question_config)
    .bind(&body.crm_field)
    .bind(&body.crm_field_type)
    .execute(&state.db)
    .await?;

    let question = sqlx::query_as::<_, IqsQuestion>("SELECT * FROM iqs_questions WHERE id = $1")
        .bind(qid)
        .fetch_one(&state.db)
        .await?;

    Ok(Json(json!({ "data": question })))
}

/// PUT /api/v1/iqs/funnels/:id/questions/reorder — batch reorder questions.
pub async fn reorder_questions(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ReorderInput>,
) -> Result<Json<Value>, AppError> {
    verify_funnel_ownership(&state.db, &user.account_id, id).await?;

    for (i, qid) in body.question_ids.iter().enumerate() {
        sqlx::query("UPDATE iqs_questions SET sort_order = $1 WHERE id = $2 AND funnel_id = $3")
            .bind(i as i32)
            .bind(qid)
            .bind(id)
            .execute(&state.db)
            .await?;
    }

    Ok(Json(json!({ "reordered": true })))
}

/// PUT /api/v1/iqs/funnels/:id/questions/:qid — update a question.
pub async fn update_question(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((_fid, qid)): Path<(Uuid, Uuid)>,
    Json(body): Json<UpdateQuestionInput>,
) -> Result<Json<Value>, AppError> {
    // Fetch existing question (ownership verified through funnel)
    let existing = sqlx::query_as::<_, IqsQuestion>(
        r#"SELECT q.* FROM iqs_questions q
            JOIN iqs_funnels f ON f.id = q.funnel_id
           WHERE q.id = $1 AND f.account_id = $2::uuid"#,
    )
    .bind(qid)
    .bind(&user.account_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Question not found".into()))?;

    let question_key = body.question_key.unwrap_or(existing.question_key);
    let question_text = body.question_text.unwrap_or(existing.question_text);
    let question_type = body.question_type.unwrap_or(existing.question_type);
    let sort_order = body.sort_order.unwrap_or(existing.sort_order);
    let required = body.required.unwrap_or(existing.required);
    let options = body.options.unwrap_or(existing.options);
    let config = body.config.unwrap_or(existing.config);
    let crm_field = match body.crm_field {
        None => existing.crm_field,
        Some(cf) => cf,
    };
    let crm_field_type = match body.crm_field_type {
        None => existing.crm_field_type,
        Some(cf) => cf,
    };

    sqlx::query(
        r#"UPDATE iqs_questions
              SET question_key = $1, question_text = $2, question_type = $3,
                  sort_order = $4, required = $5, options = $6::jsonb,
                  config = $7::jsonb, crm_field = $8, crm_field_type = $9,
                  updated_at = NOW()
            WHERE id = $10"#,
    )
    .bind(&question_key)
    .bind(&question_text)
    .bind(&question_type)
    .bind(sort_order)
    .bind(required)
    .bind(&options)
    .bind(&config)
    .bind(&crm_field)
    .bind(&crm_field_type)
    .bind(qid)
    .execute(&state.db)
    .await?;

    let updated = sqlx::query_as::<_, IqsQuestion>("SELECT * FROM iqs_questions WHERE id = $1")
        .bind(qid)
        .fetch_one(&state.db)
        .await?;

    Ok(Json(json!({ "data": updated })))
}

/// DELETE /api/v1/iqs/funnels/:id/questions/:qid — delete a question.
pub async fn delete_question(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((_fid, qid)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, AppError> {
    // Verify ownership through funnel join
    let existing: Option<Uuid> = sqlx::query_scalar(
        r#"SELECT q.id FROM iqs_questions q
            JOIN iqs_funnels f ON f.id = q.funnel_id
           WHERE q.id = $1 AND f.account_id = $2::uuid"#,
    )
    .bind(qid)
    .bind(&user.account_id)
    .fetch_optional(&state.db)
    .await?;

    if existing.is_none() {
        return Err(AppError::NotFound("Question not found".into()));
    }

    sqlx::query("DELETE FROM iqs_questions WHERE id = $1")
        .bind(qid)
        .execute(&state.db)
        .await?;

    Ok(Json(json!({ "deleted": true })))
}
// `iqs_rules` RETIRED 2026-12-01 (kanban t_95faac11, GAP C): list_rules / create_rule /
// update_rule / delete_rule and their input types are gone, together with the two routes in
// `src/main.rs` and the dead fetch in `www-app/iqs.html`. No play path ever read a rule, so a
// saved rule changed nothing; the branching that DOES run is the per-question `show_if` object
// honoured by `iqs-play.html::evaluateShowIf` and `submit_funnel`. The empty table is dropped by
// `migrations/20261201_retire_iqs_rules.sql`.

// ---------------------------------------------------------------------------
// Public play endpoints (no auth required)
// ---------------------------------------------------------------------------

/// GET /api/v1/iqs/play/:slug — get funnel config + questions (public embed data).
pub async fn get_play_funnel(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let funnel = sqlx::query_as::<_, IqsFunnel>(
        r#"SELECT * FROM iqs_funnels WHERE slug = $1 AND status = 'active'"#,
    )
    .bind(&slug)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Funnel not found or not active".into()))?;

    let questions = sqlx::query_as::<_, IqsQuestion>(
        r#"SELECT * FROM iqs_questions
            WHERE funnel_id = $1
            ORDER BY sort_order ASC"#,
    )
    .bind(funnel.id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(json!({
        "funnel": {
            "id": funnel.id,
            "name": funnel.name,
            "funnel_type": funnel.funnel_type,
            "description": funnel.description,
            "theme": funnel.theme,
            "config": funnel.config,
            "slug": funnel.slug,
        },
        "questions": questions
    })))
}

/// POST /api/v1/iqs/play/:slug/submit — submit answers (public, with field validation).
pub async fn submit_funnel(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: axum::http::HeaderMap,
    Json(body): Json<SubmitBody>,
) -> Result<Json<Value>, AppError> {
    // 0. Anti-fraud: per-IP window + disposable-address refusal (src/anti_fraud.rs).
    crate::anti_fraud::guard_capture("iqs_submit", &headers, body.contact.email.as_deref())?;
    // 1. Fetch the funnel
    let funnel = sqlx::query_as::<_, IqsFunnel>(
        r#"SELECT * FROM iqs_funnels WHERE slug = $1 AND status = 'active'"#,
    )
    .bind(&slug)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Funnel not found or not active".into()))?;

    // 2. Fetch all questions for this funnel, keyed by id
    let questions = sqlx::query_as::<_, IqsQuestion>(
        r#"SELECT * FROM iqs_questions WHERE funnel_id = $1 ORDER BY sort_order ASC"#,
    )
    .bind(funnel.id)
    .fetch_all(&state.db)
    .await?;

    // 1a. ELIGIBILITY (campaign_rules): the funnel's owning campaign may set a minimum age.
    //     Enforced BEFORE any write, and refused loudly — a gate that logs and continues is not a gate.
    let owning_campaign: Option<uuid::Uuid> = sqlx::query_scalar(
        "SELECT id FROM campaigns WHERE iqs_funnel_id = $1::text ORDER BY created_at LIMIT 1",
    )
    .bind(funnel.id)
    .fetch_optional(&state.db)
    .await?;
    if let Some(cid) = owning_campaign {
        crate::campaign_rules::enforce_age_gate(
            &state,
            cid,
            body.age_confirmed.unwrap_or(false),
            &headers,
        )
        .await?;
    }

    let question_map: std::collections::HashMap<Uuid, IqsQuestion> =
        questions.into_iter().map(|q| (q.id, q)).collect();

    // 3. Upsert contact
    let contact_id = crate::db::contacts::upsert_contact(
        &state.db,
        &crate::db::contacts::ContactInput {
            first_name: body.contact.first_name.clone(),
            last_name: body.contact.last_name.clone(),
            email: body.contact.email.clone(),
            phone: body.contact.phone.clone(),
            business_name: None,
            website: None,
        },
        Some(funnel.account_id),
        "iqs",
    )
    .await?;

    // 4. Validate each answer against field-type rules and calculate score
    let mut total_score = 0i32;
    let mut answer_records = Vec::new();
    let mut collected_tags: Vec<String> = Vec::new();
    let mut skipped_question_ids: std::collections::HashSet<Uuid> =
        std::collections::HashSet::new();

    // Add source_tag from funnel if present
    if let Some(ref tag) = funnel.source_tag {
        collected_tags.push(tag.clone());
    }

    // Build a map of question_key -> answer for show_if evaluation
    let mut answers_by_key: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for ans in &body.answers {
        if let Some(q) = question_map.get(&ans.question_id) {
            answers_by_key.insert(q.question_key.clone(), ans.value.clone());
        }
    }

    // Pre-check show_if conditions — mark questions that should be skipped
    for (_qid, question) in &question_map {
        if let Some(show_if) = question.config.get("show_if") {
            if let (Some(dep_key), Some(operator), Some(required_val)) = (
                show_if.get("depends_on").and_then(|v| v.as_str()),
                show_if.get("operator").and_then(|v| v.as_str()),
                show_if.get("value").and_then(|v| v.as_str()),
            ) {
                let dep_answer = answers_by_key
                    .get(dep_key)
                    .map(|s| s.as_str())
                    .unwrap_or("");
                let condition_met = match operator {
                    "equals" => dep_answer == required_val,
                    "not_equals" => dep_answer != required_val,
                    "contains" => dep_answer.contains(required_val),
                    _ => true, // unknown operator = show by default
                };
                if !condition_met {
                    skipped_question_ids.insert(*_qid);
                }
            }
        }
    }

    for ans in &body.answers {
        let question = question_map.get(&ans.question_id).ok_or_else(|| {
            AppError::BadRequest(format!(
                "Question {} not found in this funnel",
                ans.question_id
            ))
        })?;

        // Skip questions that fail show_if conditions
        if skipped_question_ids.contains(&ans.question_id) {
            answer_records.push(json!({
                "question_id": ans.question_id,
                "question_key": question.question_key,
                "value": ans.value,
                "score": 0,
                "skipped": true,
            }));
            continue;
        }
        let question = question_map.get(&ans.question_id).ok_or_else(|| {
            AppError::BadRequest(format!(
                "Question {} not found in this funnel",
                ans.question_id
            ))
        })?;

        // Validate field type — skip validation for empty answers on non-required questions
        if question.required || !ans.value.is_empty() || question.question_type == "field_consent" {
            let mut validation_config = question.config.clone();
            if question.options.as_array().is_some_and(|o| !o.is_empty()) {
                validation_config["options"] = question.options.clone();
            }
            crate::iqs_validation::validate_field(
                &question.question_type,
                &validation_config,
                &ans.value,
            )?;
        }

        // Calculate score for this answer
        let score = ans.score.unwrap_or_else(|| {
            // Auto-score: check if the selected value matches a scoring option
            if let Some(options) = question.options.as_array() {
                for opt in options {
                    if let (Some(val), Some(pts)) = (
                        opt.get("value").and_then(|v| v.as_str()),
                        opt.get("score").and_then(|s| s.as_i64()),
                    ) {
                        if val == ans.value {
                            return pts as i32;
                        }
                    }
                }
            }
            0
        });

        total_score += score;

        // Check for answer→tag mapping
        if let Some(options) = question.options.as_array() {
            for opt in options {
                if let (Some(val), Some(tag)) = (
                    opt.get("value").and_then(|v| v.as_str()),
                    opt.get("tag").and_then(|t| t.as_str()),
                ) {
                    if val == ans.value && !tag.is_empty() {
                        collected_tags.push(tag.to_string());
                    }
                }
            }
        }

        answer_records.push(json!({
            "question_id": ans.question_id,
            "question_key": question.question_key,
            "value": ans.value,
            "score": score,
        }));
    }

    // 5. Determine outcome based on passing_score
    let config = &funnel.config;
    let passing_score = config
        .get("passing_score")
        .and_then(|v| v.as_i64())
        .unwrap_or(70);
    // Calculate the maximum possible score — sum of highest score per non-skipped question
    let max_possible: i32 = question_map
        .values()
        .filter_map(|q| {
            if skipped_question_ids.contains(&q.id) {
                return None;
            }
            if let Some(options) = q.options.as_array() {
                options
                    .iter()
                    .filter_map(|o| o.get("score").and_then(|s| s.as_i64()))
                    .max()
                    .map(|v| v as i32)
            } else {
                Some(0)
            }
        })
        .sum();
    let percentage = if max_possible > 0 {
        (total_score as f64 / max_possible as f64) * 100.0
    } else {
        100.0
    };

    let outcome = if percentage >= passing_score as f64 {
        Some("qualified".to_string())
    } else {
        Some("disqualified".to_string())
    };

    // 6. Auto-Classification (Hot/Warm/Cold) based on classification_ranges
    let mut classification: Option<String> = None;
    if let Some(ranges) = config
        .get("classification_ranges")
        .and_then(|v| v.as_array())
    {
        for range in ranges {
            if let (Some(label), Some(min)) = (
                range.get("label").and_then(|v| v.as_str()),
                range.get("min").and_then(|v| v.as_f64()),
            ) {
                if percentage >= min {
                    classification = Some(label.to_string());
                    // Also add the range's tag if present
                    if let Some(tag) = range.get("tag").and_then(|v| v.as_str()) {
                        if !tag.is_empty() {
                            collected_tags.push(tag.to_string());
                        }
                    }
                    break;
                }
            }
        }
    }

    // 7. De-duplicate tags
    collected_tags.sort();
    collected_tags.dedup();

    // 8. Insert submission
    let submission_id = Uuid::new_v4();
    let source = body.source.unwrap_or_else(|| json!({}));

    sqlx::query(
        r#"INSERT INTO iqs_submissions
           (id, funnel_id, contact_id, answers, total_score, outcome, tags_applied, source, classification)
           VALUES ($1, $2, $3, $4::jsonb, $5, $6, $7::text[], $8::jsonb, $9)"#,
    )
    .bind(submission_id)
    .bind(funnel.id)
    .bind(contact_id)
    .bind(json!(answer_records))
    .bind(total_score)
    .bind(&outcome)
    .bind(&collected_tags)
    .bind(&source)
    .bind(&classification)
    .execute(&state.db)
    .await?;

    // 9. Increment response_count
    sqlx::query("UPDATE iqs_funnels SET response_count = response_count + 1 WHERE id = $1")
        .bind(funnel.id)
        .execute(&state.db)
        .await?;

    // 9b. Persist the collected tags on the contact.
    //
    // MEASURED 2026-12-01 on the served binary: a public submit answered 200 with
    // `tags_applied:["probe_lead_capture"]` and left `contact_tags` EMPTY — the tag existed only
    // in the HTTP response and in `iqs_submissions.tags_applied`, so nothing downstream (the CRM
    // push, the console, a segment) could ever act on it. A classification an operator configured
    // and never reaches the contact is the cosmetic-control failure this app is held to.
    for tag in &collected_tags {
        match crate::db::contacts::ensure_tag_named(&state.db, &funnel.account_id, tag).await {
            Ok(tag_id) => {
                if let Err(e) = crate::db::contacts::assign_contact_tag(
                    &state.db,
                    &funnel.account_id,
                    &contact_id,
                    &tag_id,
                    "iqs_submission",
                )
                .await
                {
                    tracing::warn!(
                        "iqs submission {}: could not assign tag {} to contact {}: {}",
                        submission_id,
                        tag,
                        contact_id,
                        e
                    );
                }
            }
            Err(e) => tracing::warn!(
                "iqs submission {}: could not resolve tag {}: {}",
                submission_id,
                tag,
                e
            ),
        }
    }

    // 9c. Land the capture as this app's lead record.
    //
    // In this app a lead IS an entry of a campaign (`src/features.rs`: the `leads` table is a
    // phantom stub with zero writers and is expected to stay empty). Before this arm, an IQS
    // submission wrote only `iqs_submissions`: the capture never appeared in `/api/v1/leads`,
    // in a dashboard count, or in any usage meter, even though the public page had told the
    // respondent their answers were in. A funnel that a campaign owns therefore produces that
    // campaign's entry here. A funnel nothing owns still captured a contact and its tags above —
    // it simply has no campaign to be an entry of, which the console must show as unlinked.
    let owning_campaign: Option<Uuid> = sqlx::query_scalar(
        // `campaigns.iqs_funnel_id` is CHARACTER VARYING, not uuid: binding a Uuid here answers
        // `operator does not exist: character varying = uuid` (500). Cast the bind, not the column.
        "SELECT id FROM campaigns WHERE iqs_funnel_id = $1::text ORDER BY created_at LIMIT 1",
    )
    .bind(funnel.id)
    .fetch_optional(&state.db)
    .await?;

    let entry_id: Option<Uuid> = if let Some(campaign_id) = owning_campaign {
        let id = Uuid::new_v4();
        // SMS consent recorded WITH the entry (kanban t_2953aded): when this campaign texts (it
        // has an `sms` output action) and the respondent ticked a consent checkbox, the exact
        // consent sentence that was shown is stored on the entry — the audit trail for what they
        // agreed to. A campaign with no SMS action stores nothing.
        let consent_ticked = answer_records.iter().any(|rec| {
            let qid = rec
                .get("question_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok());
            let value = rec.get("value").and_then(|v| v.as_str()).unwrap_or("");
            qid.and_then(|q| question_map.get(&q))
                .map(|q| q.question_type == "field_consent" && value.eq_ignore_ascii_case("true"))
                .unwrap_or(false)
        });
        let sms_consent_text = if consent_ticked {
            crate::sms_opt_out::campaign_consent_text(&state.db, &campaign_id).await
        } else {
            None
        };
        let sms_consent_at = if sms_consent_text.is_some() {
            Some(chrono::Utc::now())
        } else {
            None
        };
        sqlx::query(
            r#"INSERT INTO entries (id, contact_id, campaign_id, answers, score, outcome, tags_applied,
                                   sms_consent_text, sms_consent_at)
               VALUES ($1, $2, $3, $4::jsonb, $5, $6, $7::text[], $8, $9)"#,
        )
        .bind(id)
        .bind(contact_id)
        .bind(campaign_id)
        .bind(json!(answer_records))
        .bind(total_score)
        .bind(&outcome)
        .bind(&collected_tags)
        .bind(&sms_consent_text)
        .bind(sms_consent_at)
        .execute(&state.db)
        .await?;
        Some(id)
    } else {
        tracing::warn!(
            "iqs submission {}: funnel {} has no owning campaign, so the capture is a contact only",
            submission_id,
            funnel.id
        );
        None
    };

    // 10. Push to CoreSwift (per-user connection + per-campaign list + field mapping)
    let iqs_answer_fields: Vec<IqsAnswerField> = answer_records
        .iter()
        .filter_map(|rec| {
            let qid = rec.get("question_id")?.as_str()?;
            let qid = Uuid::parse_str(qid).ok()?;
            let q = question_map.get(&qid)?;
            Some(IqsAnswerField {
                question_key: q.question_key.clone(),
                question_text: q.question_text.clone(),
                value: rec.get("value")?.as_str().unwrap_or_default().to_string(),
                crm_field: q.crm_field.clone(),
            })
        })
        .collect();

    let state_clone = state.clone();
    let push_contact_id = contact_id;
    let push_account_id = funnel.account_id;
    let push_funnel_id = funnel.id;
    let push_tags: Vec<String> = collected_tags.to_vec();
    crate::db::spawn_service(async move {
        crate::delivery::coreswift_external::push_iqs_submission_to_coreswift(
            &state_clone,
            &push_account_id,
            &push_funnel_id,
            &push_contact_id,
            &push_tags,
            &iqs_answer_fields,
        )
        .await;
    });

    Ok(Json(json!({
        "data": {
            "submission_id": submission_id,
            "outcome": outcome,
            "score": total_score,
            "percentage": (percentage * 100.0).round() / 100.0,
            "tags_applied": collected_tags,
            "passed": percentage >= passing_score as f64,
            "classification": classification,
            // The lead record this capture produced. `null` means the funnel has no owning
            // campaign yet, so only the contact and its tags were written (see 9c above).
            "entry_id": entry_id,
            "linked": entry_id.is_some(),
        }
    })))
}

// ---------------------------------------------------------------------------
// Campaign-linked IQS funnel questions
// ---------------------------------------------------------------------------

/// GET /api/v1/campaigns/:id/iqs-funnel-questions
/// Fetch questions from the IQS funnel attached to a campaign.
pub async fn get_campaign_iqs_questions(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    // Resolve campaign by slug or UUID
    let campaign = if let Ok(id) = uuid::Uuid::parse_str(&slug) {
        sqlx::query_as::<_, crate::db::campaigns::Campaign>(
            r#"SELECT id, name, slug, path, type as "type", status,
                      config, tag_namespace,
                      outcome_tags,
                      delivery_method, delivery_config,
                      created_at,
                      account_id,
                      loyalty_program_id,
                      loyalty_points_per_play,
                      auto_enroll_loyalty,
                      iqs_funnel_id
               FROM campaigns WHERE id = $1 AND account_id = $2::uuid"#,
        )
        .bind(id)
        .bind(&user.account_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Campaign not found".into()))?
    } else {
        // Fetch by slug — but we need account context for ownership
        sqlx::query_as::<_, crate::db::campaigns::Campaign>(
            r#"SELECT id, name, slug, path, type as "type", status,
                      config, tag_namespace,
                      outcome_tags,
                      delivery_method, delivery_config,
                      created_at,
                      account_id,
                      loyalty_program_id,
                      loyalty_points_per_play,
                      auto_enroll_loyalty,
                      iqs_funnel_id
               FROM campaigns WHERE slug = $1 AND account_id = $2::uuid"#,
        )
        .bind(&slug)
        .bind(&user.account_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Campaign not found".into()))?
    };

    let funnel_id_str = match campaign.iqs_funnel_id {
        Some(fid) => fid,
        None => {
            return Err(AppError::BadRequest(
                "Campaign has no IQS funnel attached".into(),
            ))
        }
    };
    let funnel_id = Uuid::parse_str(&funnel_id_str)
        .map_err(|_| AppError::BadRequest("Invalid IQS funnel id".into()))?;

    // Fetch the funnel
    let funnel = sqlx::query_as::<_, IqsFunnel>("SELECT * FROM iqs_funnels WHERE id = $1")
        .bind(funnel_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("IQS funnel not found".into()))?;

    // Fetch questions
    let questions = sqlx::query_as::<_, IqsQuestion>(
        r#"SELECT * FROM iqs_questions
            WHERE funnel_id = $1
            ORDER BY sort_order ASC, created_at ASC"#,
    )
    .bind(funnel_id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(json!({
        "funnel": {
            "id": funnel.id,
            "name": funnel.name,
            "description": funnel.description,
            "slug": funnel.slug,
            "config": funnel.config,
        },
        "questions": questions,
    })))
}

// ---------------------------------------------------------------------------
// Submissions list (authenticated)
// ---------------------------------------------------------------------------

/// GET /api/v1/iqs/funnels/:id/submissions — list submissions for a funnel.
pub async fn list_submissions(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
    Query(pag): Query<PaginationQuery>,
) -> Result<Json<Value>, AppError> {
    verify_funnel_ownership(&state.db, &user.account_id, id).await?;

    let limit = pag.limit.unwrap_or(50).min(200);
    let offset = pag.offset.unwrap_or(0);

    let submissions = sqlx::query_as::<_, IqsSubmission>(
        r#"SELECT * FROM iqs_submissions
            WHERE funnel_id = $1
            ORDER BY created_at DESC
            LIMIT $2 OFFSET $3"#,
    )
    .bind(id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;

    // The operator's Submissions table has an Email column, but `IqsSubmission` carries only a
    // `contact_id` — so the screen painted every lead with a BLANK address (measured live
    // 2026-11-10: a real lead listed as `0 qualified — 2026-11-10`, no email anywhere in the row).
    // The row keeps its shape and gains a `contact` object, which the served builder already reads
    // (`www-app/iqs.html` -> `s.contact && s.contact.email`), so no page change is needed.
    let contact_ids: Vec<Uuid> = submissions.iter().map(|s| s.contact_id).collect();
    let contacts: Vec<(Uuid, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT id, email, first_name, last_name FROM contacts WHERE id = ANY($1)"#,
    )
    .bind(&contact_ids)
    .fetch_all(&state.db)
    .await?;
    let by_id: std::collections::HashMap<Uuid, (Option<String>, Option<String>, Option<String>)> =
        contacts
            .into_iter()
            .map(|(id, email, first, last)| (id, (email, first, last)))
            .collect();

    let rows: Vec<Value> = submissions
        .iter()
        .map(|s| {
            let (email, first_name, last_name) = by_id
                .get(&s.contact_id)
                .cloned()
                .unwrap_or((None, None, None));
            json!({
                "id": s.id,
                "funnel_id": s.funnel_id,
                "contact_id": s.contact_id,
                "answers": s.answers,
                "total_score": s.total_score,
                "outcome": s.outcome,
                "tags_applied": s.tags_applied,
                "source": s.source,
                "classification": s.classification,
                "created_at": s.created_at,
                "contact": {
                    "email": email,
                    "first_name": first_name,
                    "last_name": last_name,
                },
            })
        })
        .collect();

    Ok(Json(json!({ "data": rows })))
}

// ---------------------------------------------------------------------------
// File upload
// ---------------------------------------------------------------------------

/// Largest IQS asset this route accepts — the file-type question's own contract
/// (`iqs_validation::validate_file` documents `max_size_mb: 10`).
pub const MAX_ASSET_BYTES: usize = 10 * 1024 * 1024;

/// Multipart envelope headroom: the filed bytes are bounded by [`MAX_ASSET_BYTES`], and axum's
/// body limit must be a little larger or a legitimate part at the cap is refused before the
/// handler ever sees it (each part carries its own headers, boundary and CRLFs).
pub const ASSET_ENVELOPE_BYTES: usize = MAX_ASSET_BYTES + 64 * 1024;

/// Content types this route will ever render INLINE from its own origin.
///
/// A file-type question takes arbitrary documents, so the stored type is the CALLER'S declaration.
/// A safelist at serve time is what stops an uploaded `.html`/SVG from becoming script running on
/// `app.incentiveswift.com` — the stored declaration is never trusted as a rendering decision.
const INLINE_SAFE_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "application/pdf",
];

/// The type to store for an upload: the caller's declaration reduced to its base type, lowercased,
/// bounded, and refused outright if it is not a well-formed `type/subtype`. Anything else is stored
/// as an opaque binary rather than echoed back into a header.
fn normalise_declared_type(declared: &str) -> String {
    let base = declared
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let well_formed = !base.is_empty()
        && base.len() <= 100
        && base.matches('/').count() == 1
        && base
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '+' | '.' | '_'));
    if well_formed {
        base
    } else {
        "application/octet-stream".to_string()
    }
}

/// May `content_type` be rendered inline by the browser?
fn inline_safe(content_type: &str) -> bool {
    INLINE_SAFE_TYPES.contains(&normalise_declared_type(content_type).as_str())
}

/// A filename that is safe to place inside a `Content-Disposition` header: printable ASCII only,
/// no quote/backslash/semicolon/slash (header-injection and path shapes), bounded length.
fn safe_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | ';' | '/'))
        .take(120)
        .collect();
    if cleaned.is_empty() {
        "download".to_string()
    } else {
        cleaned
    }
}

/// POST /api/v1/iqs/upload — upload a file for a file-type question.
///
/// Returns the public URL of the stored file. The BYTES live in `iqs_assets` (migration
/// `zz_is13`) and are streamed back by [`get_asset`]: this container binds only its release binary
/// and `migrations/`, so a file written at run time lives inside the container, dies on the next
/// recreate, and no host webroot could serve it either — the same storage decision `user_avatars`
/// (`zz_is12`) and `tenant_logos` (`zz_is11`) already made.
///
/// FIXED 2026-10-15 (cron `default`): the older implementation wrote with
/// `std::fs::File::create("/var/www/incentiveswift-app/uploads/…")`, a path that does not exist in
/// this container (`/var/www` is absent, and `File::create` does not create parents), so EVERY call
/// answered 500 `Failed to save file: No such file or directory (os error 2)` — measured live
/// 2026-10-15 10:38 UTC. Its returned URL (`https://app.incentiveswift.com/uploads/<name>`) was not
/// served by anything either: that host's `/uploads/` answers the SPA shell. Scoped to the uploading
/// account so deleting an account takes its assets with it (the FK's ON DELETE CASCADE).
pub async fn upload_file(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    mut multipart: axum::extract::Multipart,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Invalid account id".to_string()))?;

    let mut file_urls = Vec::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(format!("Multipart error: {}", e)))?
    {
        let file_name: String = field
            .file_name()
            .unwrap_or("unknown")
            .to_string()
            .chars()
            .take(255)
            .collect();
        let declared = field
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_string();
        let data = field
            .bytes()
            .await
            .map_err(|e| AppError::BadRequest(format!("Failed to read file: {}", e)))?;

        if data.is_empty() {
            return Err(AppError::BadRequest(format!(
                "File '{}' is empty",
                file_name
            )));
        }
        if data.len() > MAX_ASSET_BYTES {
            return Err(AppError::BadRequest(format!(
                "File '{}' exceeds maximum size of 10MB",
                file_name
            )));
        }

        let content_type = normalise_declared_type(&declared);
        let id = Uuid::new_v4();

        sqlx::query(
            "INSERT INTO iqs_assets (id, account_id, original_name, content_type, size_bytes, bytes) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(account_id)
        .bind(&file_name)
        .bind(&content_type)
        .bind(data.len() as i32)
        .bind(data.as_ref())
        .execute(&state.db)
        .await?;

        file_urls.push(json!({
            "id": id,
            "original_name": file_name,
            "content_type": content_type,
            "size": data.len(),
            "url": format!("https://app.incentiveswift.com/api/v1/iqs/assets/{id}"),
        }));
    }

    if file_urls.is_empty() {
        return Err(AppError::BadRequest(
            "No file part was received".to_string(),
        ));
    }

    let data = if file_urls.len() == 1 {
        file_urls.into_iter().next().unwrap_or(Value::Null)
    } else {
        json!(file_urls)
    };

    Ok(Json(json!({ "data": data })))
}

/// GET /api/v1/iqs/assets/:id — stream a stored IQS asset back.
///
/// PUBLIC by design (the same reasoning as the profile picture): the URL is what a file-type
/// question's answer stores and what a respondent or the operator's console then opens — a link
/// carries no bearer token. It is addressed by an unguessable uuid, returns exactly one stored
/// file, and 404s otherwise.
///
/// The served type is decided HERE, not by the upload: only [`INLINE_SAFE_TYPES`] are rendered
/// (`inline`), everything else is an opaque `application/octet-stream` download with the original
/// name, and `nosniff` is pinned either way — so an uploaded document can never be executed as
/// markup on this origin.
pub async fn get_asset(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let asset_id =
        Uuid::parse_str(&id).map_err(|_| AppError::NotFound("No such asset".to_string()))?;

    let row: Option<(String, String, Vec<u8>)> =
        sqlx::query_as("SELECT content_type, original_name, bytes FROM iqs_assets WHERE id = $1")
            .bind(asset_id)
            .fetch_optional(&state.db)
            .await?;

    let (content_type, original_name, bytes) =
        row.ok_or_else(|| AppError::NotFound("No such asset".to_string()))?;

    let inline = inline_safe(&content_type);
    let served_type = if inline {
        normalise_declared_type(&content_type)
    } else {
        "application/octet-stream".to_string()
    };
    let disposition = if inline {
        "inline".to_string()
    } else {
        format!("attachment; filename=\"{}\"", safe_filename(&original_name))
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, served_type)
        .header(header::CONTENT_DISPOSITION, disposition)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CACHE_CONTROL, "private, max-age=300")
        .body(Body::from(bytes))
        .map_err(|e| AppError::Internal(format!("Could not build the asset response: {e}")))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn verify_funnel_ownership(
    db: &sqlx::PgPool,
    account_id: &str,
    funnel_id: Uuid,
) -> Result<(), AppError> {
    let exists: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM iqs_funnels WHERE id = $1 AND account_id = $2::uuid")
            .bind(funnel_id)
            .bind(account_id)
            .fetch_optional(db)
            .await?;

    if exists.is_none() {
        return Err(AppError::NotFound("Funnel not found".into()));
    }

    Ok(())
}

fn slugify(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 300-character funnel name and slug that answered a bare `500 Internal server error` on
    /// the LIVE app 2026-10-17 are refused by NAME now, so the console can point at the field the
    /// operator typed rather than showing a server fault.
    #[test]
    fn an_over_long_funnel_field_is_refused_by_name() {
        let long = "A".repeat(300);
        let err = check_funnel_text(&[("name", &long, FUNNEL_NAME_CHARS)]).unwrap_err();
        assert!(
            matches!(&err, AppError::UnprocessableEntity(m) if m.contains("name") && m.contains("255")),
            "unexpected refusal: {err:?}"
        );
        // A generated slug is derived from the name, so the same refusal must catch it too.
        let err = check_funnel_text(&[("slug", &long, FUNNEL_SLUG_CHARS)]).unwrap_err();
        assert!(matches!(&err, AppError::UnprocessableEntity(_)));
        // The control: values the columns hold are still accepted.
        assert!(check_funnel_text(&[("name", "Spring survey", FUNNEL_NAME_CHARS)]).is_ok());
        assert!(check_funnel_text(&[("funnel_type", "survey", FUNNEL_TYPE_CHARS)]).is_ok());
    }

    #[test]
    fn declared_types_are_reduced_to_a_well_formed_base() {
        assert_eq!(normalise_declared_type("image/png"), "image/png");
        assert_eq!(normalise_declared_type("IMAGE/PNG"), "image/png");
        assert_eq!(
            normalise_declared_type("image/jpeg; charset=binary"),
            "image/jpeg"
        );
        assert_eq!(normalise_declared_type(""), "application/octet-stream");
        assert_eq!(
            normalise_declared_type("nonsense"),
            "application/octet-stream"
        );
        // A CRLF or a quote is not part of a media type: neither may reach a response header.
        assert_eq!(
            normalise_declared_type("image/png\r\nX-Evil: 1"),
            "application/octet-stream"
        );
        assert_eq!(
            normalise_declared_type("text/plain\""),
            "application/octet-stream"
        );
    }

    #[test]
    fn only_the_safelist_is_rendered_inline() {
        assert!(inline_safe("image/png"));
        assert!(inline_safe("image/jpeg; q=1"));
        assert!(inline_safe("application/pdf"));
        // The stored type is the CALLER'S declaration, so these — the scriptable ones — must always
        // come back as an opaque download instead of rendering on this origin.
        assert!(!inline_safe("text/html"));
        assert!(!inline_safe("image/svg+xml"));
        assert!(!inline_safe("application/javascript"));
        assert!(!inline_safe("text/xml"));
        assert!(!inline_safe("application/octet-stream"));
    }

    #[test]
    fn a_download_filename_cannot_break_out_of_the_header() {
        assert_eq!(safe_filename("report.pdf"), "report.pdf");
        assert_eq!(safe_filename("a\"b\\c;d/e.txt"), "abcde.txt");
        assert_eq!(safe_filename("\r\nSet-Cookie: x=1"), "Set-Cookie:x=1");
        assert_eq!(safe_filename("../../etc/passwd"), "....etcpasswd");
        assert_eq!(safe_filename(""), "download");
    }

    /// Compile-time invariant: the multipart envelope must always exceed the filed-byte cap so a
    /// legitimate part at the cap is never refused 413 before the handler sees it.
    const _: () = assert!(ASSET_ENVELOPE_BYTES > MAX_ASSET_BYTES);

    #[test]
    fn the_body_limit_leaves_room_for_multipart_overhead() {
        // The filed bytes are capped at 10 MB.
        assert_eq!(MAX_ASSET_BYTES, 10 * 1024 * 1024);
    }
}
