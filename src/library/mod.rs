//! `library` — the account-level LIBRARY BANKS (kanban t_86868d36, David 2026-12-15).
//!
//! "anything typed more than once lives in an account-level bank and is PICKED, not retyped."
//! Five stores, all keyed on the ACCOUNT (`accounts.id`) exactly like the reward bank (is61), so a
//! workspace inside the account draws from the account's library and nothing is copy-pasted between
//! campaigns, rewards or workspaces:
//!
//! * `questions`     — reusable quiz questions WITH their scoring (options carry points + tags)
//! * `media` — reward art, logos, banners; bytes live in the database (`reward_images`
//!   precedent, is68) and one item can be swapped in one place
//! * `messages` — reward messages, email subjects, SMS wording
//! * `destinations` — named destination URLs (redirect, claim, review, booking)
//! * `legal` — the account's legal text stored ONCE per doc kind + acknowledgement line
//! * sender identity — the company name / colour / logo every email + certificate carries; it reads
//!   and writes the SAME `email_branding` document the Settings screen owns
//!   (`crate::branding`), so there is one identity, not two.
//!
//! ONE implementation serves every door: the REST routes below, the MCP tools (`src/mcp.rs`) and
//! the console screen (`www-admin/console/modules/libraries.js`) all call the `*_for` functions.
//! Every read/write is scoped to the caller's own account; the media bytes are served PUBLICLY by
//! an unguessable uuid (`GET /api/v1/library-media/:id`), the same rule as the reward image.

use axum::{
    extract::{Extension, Path, Query, Request, State},
    http::HeaderMap,
    middleware,
    response::Response,
    routing::{get, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::access::claims::{claims_middleware, Claims};
use crate::error::AppError;
use crate::r2_storage::R2;
use crate::state::AppState;

/// Route prefix of the authenticated library surface.
pub const PREFIX: &str = "/api/v1/library";

/// The five banks behind the one REST shape.
pub const BANKS: [&str; 5] = ["questions", "media", "messages", "destinations", "legal"];

/// The known kinds per bank. Kinds are text (no enum migration for a new one) but the write door
/// refuses anything outside this list in words, so a typo cannot create an unpickable row.
pub const QUESTION_TYPES: [&str; 3] = ["single", "multi", "text"];
pub const MEDIA_KINDS: [&str; 4] = ["reward_art", "logo", "banner", "general"];

/// Object-key prefix of the media bank in the app's R2 bucket (kanban t_397e80be): every image
/// object lives at `incentiveswift/<account_id>/<id>.<ext>` — never in Postgres, never on disk.
pub const MEDIA_KEY_PREFIX: &str = "incentiveswift";

/// The file extension a sniffed content type is stored under (the key carries it so the bucket
/// serves the object with the right type even when a host ignores the stored header).
fn media_ext_of(content_type: &str) -> &'static str {
    match content_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        _ => "webp",
    }
}

/// Where one media-bank item's bytes live in the bucket.
pub fn media_object_key(account: Uuid, id: Uuid, content_type: &str) -> String {
    format!(
        "{MEDIA_KEY_PREFIX}/{account}/{id}.{}",
        media_ext_of(content_type)
    )
}

/// True only when `key` sits under the caller's OWN account prefix in the app's bucket. Every
/// signed link and every bucket delete checks this, so a row can never hand a caller a link to
/// (or delete) another account's object (kanban t_e5241354).
pub fn media_key_owned_by(account: Uuid, key: &str) -> bool {
    key.starts_with(&format!("{MEDIA_KEY_PREFIX}/{account}/"))
}

/// A signed bucket link for a key the caller owns. Any other key answers `None` — never a link.
fn media_serve_url(r2: Option<&R2>, account: Uuid, key: &str) -> Option<String> {
    if !media_key_owned_by(account, key) {
        return None;
    }
    r2?.serve_url(key)
}

/// Secret that signs a media item's public share token. A dedicated `MEDIA_URL_SECRET` wins;
/// otherwise the app's `JWT_SECRET` (already loaded in every deployment) signs it.
fn media_url_secret() -> String {
    std::env::var("MEDIA_URL_SECRET")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("JWT_SECRET")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .unwrap_or_default()
}

/// The per-asset share token carried by the public media address (`?t=`). It is derived from the
/// asset id with the server's secret, so a BARE asset id is never a usable address: requesting
/// another account's `/api/v1/library-media/<id>` without its token answers 404 (kanban
/// t_e5241354). A URL minted by the app (an email `<img>`, a reward card) carries its token and
/// keeps rendering with no session, the same public-read rule as the reward image.
pub fn media_public_token(id: Uuid) -> String {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    let mut mac = Hmac::<Sha256>::new_from_slice(media_url_secret().as_bytes())
        .expect("HMAC accepts any key length");
    mac.update(b"incentiveswift:media-public-v1:");
    mac.update(id.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Compare a presented share token against the asset's own token without an early exit.
pub fn media_token_ok(id: Uuid, presented: &str) -> bool {
    let want = media_public_token(id);
    want.len() == presented.len()
        && want
            .bytes()
            .zip(presented.bytes())
            .fold(true, |ok, (a, b)| ok & (a == b))
}
pub const MESSAGE_KINDS: [&str; 5] = [
    "reward_message",
    "email_subject",
    "email_body",
    "sms",
    "general",
];
pub const DESTINATION_KINDS: [&str; 5] = ["url", "redirect", "claim", "review", "booking"];
/// The legal library's doc keys are the reward types the ONE resolver already reads
/// (`crate::rewards::terms::load_terms_for`, is69 legal_defaults) — one store, not two.
pub const LEGAL_KEYS: [&str; 3] = crate::rewards::terms::REWARD_TYPES;

/// Every authenticated library route. The one public read (media bytes) is mounted in `main.rs`
/// OUTSIDE this router, beside the reward image, so the claims middleware cannot 401 a mail client.
pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/sender-identity",
            get(get_sender_identity).put(put_sender_identity),
        )
        .route("/media-upload", axum::routing::post(upload_media))
        .route("/media/:id/image", put(replace_media_image))
        .route("/media/:id/url", get(media_signed_url_route))
        .route("/:bank", get(list_bank_route).post(save_bank_route))
        .route("/:bank/:id", axum::routing::delete(delete_bank_route))
        .layer(middleware::from_fn_with_state(state, claims_middleware))
}

// ---------------------------------------------------------------------------
// Small shared validators
// ---------------------------------------------------------------------------

/// Trim and bound a text field. `None` stays `None` so a PATCH-style save only edits what it names.
fn opt_text(v: Option<&Value>, field: &str, max: usize) -> Result<Option<String>, AppError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(val) => {
            let s = val.as_str().unwrap_or("").trim().to_string();
            if s.chars().count() > max {
                return Err(AppError::UnprocessableEntity(format!(
                    "{field} is too long (maximum {max} characters)"
                )));
            }
            Ok(Some(s))
        }
    }
}

fn required_text(v: Option<&Value>, field: &str, max: usize) -> Result<String, AppError> {
    let s = opt_text(v, field, max)?.unwrap_or_default();
    if s.is_empty() {
        return Err(AppError::BadRequest(format!("{field} is required")));
    }
    Ok(s)
}

fn one_of(value: &str, allowed: &[&str], field: &str) -> Result<String, AppError> {
    if allowed.contains(&value) {
        Ok(value.to_string())
    } else {
        Err(AppError::BadRequest(format!(
            "{field} must be one of: {}",
            allowed.join(", ")
        )))
    }
}

/// A destination URL is stored on the account and later handed to a redirect or a button, so the
/// scheme is checked at the write door: http(s) only (or a same-site absolute path). The same
/// refusals the workspace Redirect URL route answers — never `javascript:`, `data:` or a bare word.
pub fn validate_destination_url(raw: &str) -> Result<String, AppError> {
    let url = raw.trim();
    if url.is_empty() {
        return Err(AppError::BadRequest("url is required".into()));
    }
    if url.chars().count() > 2000 {
        return Err(AppError::UnprocessableEntity(
            "url is too long (maximum 2000 characters)".into(),
        ));
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        let rest = url.split("://").nth(1).unwrap_or("");
        if rest.is_empty() || rest.starts_with('/') {
            return Err(AppError::BadRequest(
                "url needs a host after https://".into(),
            ));
        }
        if url.contains(char::is_whitespace) {
            return Err(AppError::BadRequest("url cannot contain spaces".into()));
        }
        return Ok(url.to_string());
    }
    if url.starts_with('/') && !url.starts_with("//") {
        return Ok(url.to_string());
    }
    Err(AppError::BadRequest(
        "url must start with https:// (or a / path on this site)".into(),
    ))
}

/// Normalise the option list of a bank question: at most 12 answers (the quiz builder's own
/// ceiling), each label trimmed, points 0..=1000, tags trimmed and de-duplicated. Returns
/// `[{ "label", "points", "tags": [...] }]` — the quiz builder's option shape minus the per-quiz
/// routing (`next`) and ids, which belong to the copy inside a quiz.
pub fn clean_options(opts: &[Value]) -> Result<Value, AppError> {
    if opts.len() > 12 {
        return Err(AppError::BadRequest(
            "A question can hold at most 12 answers.".into(),
        ));
    }
    let mut out = Vec::new();
    for o in opts {
        let label = o
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if label.chars().count() > 300 {
            return Err(AppError::UnprocessableEntity(
                "an answer label is too long (maximum 300 characters)".into(),
            ));
        }
        let points = o.get("points").and_then(Value::as_i64).unwrap_or(0);
        if !(0..=1000).contains(&points) {
            return Err(AppError::BadRequest(
                "points must be between 0 and 1000".into(),
            ));
        }
        let mut tags: Vec<String> = Vec::new();
        if let Some(arr) = o.get("tags").and_then(Value::as_array) {
            for t in arr {
                let t = t.as_str().unwrap_or("").trim().to_string();
                if !t.is_empty() && !tags.contains(&t) && t.chars().count() <= 80 {
                    tags.push(t);
                }
            }
        }
        out.push(json!({ "label": label, "points": points, "tags": tags }));
    }
    Ok(Value::Array(out))
}

// ---------------------------------------------------------------------------
// Row -> JSON
// ---------------------------------------------------------------------------

/// The public URL one media item is served from (version-stamped so a swapped image is a new URL,
/// and share-signed so a bare asset id is never a usable address).
pub fn media_url(id: Uuid, updated_at: chrono::DateTime<chrono::Utc>) -> String {
    format!(
        "/api/v1/library-media/{}?v={}&t={}",
        id,
        updated_at.timestamp(),
        media_public_token(id)
    )
}

/// One media-bank item as the console reads it. `url` stays the app's own stable (version-stamped,
/// share-signed) address — every email, reward card and picker points there, and the route serves
/// the bytes from R2. `r2_key` is the bucket object key and `r2_url` a short-lived signed direct
/// link to the bucket object, minted ONLY when the key sits under the caller's own prefix
/// (kanban t_397e80be, t_e5241354).
fn media_json(r: &PgRow, r2: Option<&R2>, account: Uuid) -> Value {
    let id: Uuid = r.get("id");
    let updated_at: chrono::DateTime<chrono::Utc> = r.get("updated_at");
    let r2_key: Option<String> = r.try_get("r2_key").ok().flatten();
    let r2_url = match r2_key.as_deref() {
        Some(k) => media_serve_url(r2, account, k),
        None => None,
    };
    json!({
        "id": id,
        "name": r.get::<String, _>("name"),
        "kind": r.get::<String, _>("kind"),
        "alt_text": r.get::<String, _>("alt_text"),
        "content_type": r.get::<String, _>("content_type"),
        "byte_size": r.get::<i32, _>("byte_size"),
        "r2_key": r2_key,
        "r2_url": r2_url,
        "url": media_url(id, updated_at),
        "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
        "updated_at": updated_at,
    })
}

fn row_json(bank: &str, r: &PgRow) -> Value {
    match bank {
        "questions" => json!({
            "id": r.get::<Uuid, _>("id"),
            "label": r.get::<String, _>("label"),
            "question_text": r.get::<String, _>("question_text"),
            "question_type": r.get::<String, _>("question_type"),
            "options": r.get::<Value, _>("options"),
            "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
            "updated_at": r.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
        }),
        "media" => media_json(r, None, Uuid::nil()),
        "messages" => json!({
            "id": r.get::<Uuid, _>("id"),
            "name": r.get::<String, _>("name"),
            "kind": r.get::<String, _>("kind"),
            "subject": r.get::<String, _>("subject"),
            "body": r.get::<String, _>("body"),
            "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
            "updated_at": r.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
        }),
        "destinations" => json!({
            "id": r.get::<Uuid, _>("id"),
            "name": r.get::<String, _>("name"),
            "kind": r.get::<String, _>("kind"),
            "url": r.get::<String, _>("url"),
            "notes": r.get::<String, _>("notes"),
            "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
            "updated_at": r.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
        }),
        "legal" => json!({
            "doc_key": r.get::<String, _>("doc_key"),
            "title": r.get::<String, _>("title"),
            "body": r.get::<String, _>("body"),
            "ack_line": r.get::<String, _>("ack_line"),
            "version": r.get::<i32, _>("version"),
            "updated_at": r.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
        }),
        _ => json!({}),
    }
}

fn bank_name(raw: &str) -> Result<String, AppError> {
    let b = raw.trim().to_ascii_lowercase();
    if BANKS.contains(&b.as_str()) {
        Ok(b)
    } else {
        Err(AppError::NotFound(format!(
            "Unknown library bank. Use one of: {}",
            BANKS.join(", ")
        )))
    }
}

// ---------------------------------------------------------------------------
// THE ONE implementation, per bank — REST handlers and MCP tools both call these
// ---------------------------------------------------------------------------

/// List one bank for the account. Media lists METADATA only (bytes are never listed); each item
/// carries its `r2_key` and a short-lived `r2_url` when the bucket is wired.
pub async fn list_bank(
    pool: &PgPool,
    account: Uuid,
    bank: &str,
    r2: Option<&R2>,
) -> Result<Value, AppError> {
    let bank = bank_name(bank)?;
    let rows: Vec<PgRow> = match bank.as_str() {
        "questions" => {
            sqlx::query(
                "SELECT id, label, question_text, question_type, options, created_at, updated_at \
                   FROM library_questions WHERE account_id = $1 \
                  ORDER BY lower(label), created_at",
            )
            .bind(account)
            .fetch_all(pool)
            .await?
        }
        "media" => {
            let rows = sqlx::query(
                    "SELECT id, name, kind, alt_text, content_type, byte_size, r2_key, created_at, updated_at \
                       FROM library_media WHERE account_id = $1 ORDER BY kind, lower(name)",
                )
                .bind(account)
                .fetch_all(pool)
                .await?;
            let items: Vec<Value> = rows.iter().map(|r| media_json(r, r2, account)).collect();
            return Ok(json!({ "bank": bank, "count": items.len(), "items": items }));
        }
        "messages" => {
            sqlx::query(
                "SELECT id, name, kind, subject, body, created_at, updated_at \
                   FROM library_messages WHERE account_id = $1 ORDER BY kind, lower(name)",
            )
            .bind(account)
            .fetch_all(pool)
            .await?
        }
        "destinations" => {
            sqlx::query(
                "SELECT id, name, kind, url, notes, created_at, updated_at \
                   FROM library_destinations WHERE account_id = $1 ORDER BY lower(name)",
            )
            .bind(account)
            .fetch_all(pool)
            .await?
        }
        _ => Vec::new(),
    };
    if bank == "legal" {
        // The account's legal defaults, resolved through the is69 resolver (same list the Reward
        // Terms & FAQ screen reads): one entry per reward type, with the sample it falls back to.
        let mut items = Vec::new();
        for entry in crate::rewards::terms::legal_library(pool, account).await {
            let ty = entry
                .get("terms")
                .and_then(|t| t.get("reward_type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let terms_json = entry.get("terms").cloned().unwrap_or(Value::Null);
            items.push(json!({
                "doc_key": ty,
                "title": terms_json.get("title").cloned().unwrap_or(Value::Null),
                "terms": terms_json,
                // The banner's FAQ Q&A list, resolved (account default -> sample) — same banner.
                "faqs": entry.get("faqs").cloned().unwrap_or_else(|| json!([])),
                "sample_faqs": entry.get("sample_faqs").cloned().unwrap_or_else(|| json!([])),
                "source": entry.get("source").cloned().unwrap_or(Value::Null),
            }));
        }
        return Ok(json!({ "bank": bank, "count": items.len(), "items": items }));
    }
    let items: Vec<Value> = rows.iter().map(|r| row_json(&bank, r)).collect();
    Ok(json!({ "bank": bank, "count": items.len(), "items": items }))
}

/// Create (no `id`) or update (`id` present) ONE item in a bank. Every field is optional: an
/// update edits only what the body names; a create requires that bank's required fields. Returns
/// the stored item as the screen reads it.
pub async fn save_item(
    pool: &PgPool,
    account: Uuid,
    bank: &str,
    body: &Value,
) -> Result<Value, AppError> {
    let bank = bank_name(bank)?;
    let id = match body.get("id") {
        None | Some(Value::Null) => None,
        Some(v) if v.as_str().map(|s| s.trim().is_empty()).unwrap_or(false) => None,
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| AppError::BadRequest("id must be a uuid string".into()))
                .and_then(|s| {
                    Uuid::parse_str(s).map_err(|_| AppError::BadRequest("id must be a uuid".into()))
                })?,
        ),
    };

    match bank.as_str() {
        "questions" => save_question(pool, account, id, body).await,
        "media" => save_media(pool, account, id, body).await,
        "messages" => save_message(pool, account, id, body).await,
        "destinations" => save_destination(pool, account, id, body).await,
        _ => save_legal(pool, account, body).await,
    }
}

async fn save_question(
    pool: &PgPool,
    account: Uuid,
    id: Option<Uuid>,
    body: &Value,
) -> Result<Value, AppError> {
    let current = match id {
        Some(id) => Some(
            sqlx::query(
                "SELECT id, label, question_text, question_type, options, created_at, updated_at \
                   FROM library_questions WHERE id = $1 AND account_id = $2",
            )
            .bind(id)
            .bind(account)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Question not found in your question bank".into()))?,
        ),
        None => None,
    };
    let label = match opt_text(body.get("label"), "label", 160)? {
        Some(v) => v,
        None => current
            .as_ref()
            .map(|r| r.get::<String, _>("label"))
            .unwrap_or_default(),
    };
    let text = match opt_text(body.get("question_text"), "question_text", 2000)? {
        Some(v) if !v.is_empty() => v,
        Some(_) => return Err(AppError::BadRequest("question_text is required".into())),
        None => match &current {
            Some(r) => r.get::<String, _>("question_text"),
            None => return Err(AppError::BadRequest("question_text is required".into())),
        },
    };
    let qtype = match opt_text(body.get("question_type"), "question_type", 20)? {
        Some(v) if !v.is_empty() => one_of(&v, &QUESTION_TYPES, "question_type")?,
        _ => current
            .as_ref()
            .map(|r| r.get::<String, _>("question_type"))
            .unwrap_or_else(|| "single".to_string()),
    };
    let options = match body.get("options").and_then(Value::as_array) {
        Some(arr) => clean_options(arr)?,
        None => current
            .as_ref()
            .map(|r| r.get::<Value, _>("options"))
            .unwrap_or_else(|| json!([])),
    };
    if qtype != "text" && options.as_array().map(|a| a.is_empty()).unwrap_or(true) {
        return Err(AppError::BadRequest(
            "Add at least one answer to this question (or use the Free text type).".into(),
        ));
    }
    let row = match id {
        Some(id) => sqlx::query(
            "UPDATE library_questions SET label = $3, question_text = $4, question_type = $5, \
                    options = $6, updated_at = now() \
              WHERE id = $1 AND account_id = $2 \
             RETURNING id, label, question_text, question_type, options, created_at, updated_at",
        )
        .bind(id)
        .bind(account)
        .bind(&label)
        .bind(&text)
        .bind(&qtype)
        .bind(&options)
        .fetch_one(pool)
        .await?,
        None => sqlx::query(
            "INSERT INTO library_questions (account_id, label, question_text, question_type, options) \
             VALUES ($1, $2, $3, $4, $5) \
             RETURNING id, label, question_text, question_type, options, created_at, updated_at",
        )
        .bind(account)
        .bind(&label)
        .bind(&text)
        .bind(&qtype)
        .bind(&options)
        .fetch_one(pool)
        .await?,
    };
    Ok(row_json("questions", &row))
}

async fn save_media(
    pool: &PgPool,
    account: Uuid,
    id: Option<Uuid>,
    body: &Value,
) -> Result<Value, AppError> {
    let current = match id {
        Some(id) => Some(
            sqlx::query(
                "SELECT id, name, kind, alt_text, content_type, byte_size, r2_key, created_at, updated_at \
                   FROM library_media WHERE id = $1 AND account_id = $2",
            )
            .bind(id)
            .bind(account)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Image not found in your media bank".into()))?,
        ),
        None => None,
    };
    let name = match opt_text(body.get("name"), "name", 160)? {
        Some(v) if !v.is_empty() => v,
        Some(_) => return Err(AppError::BadRequest("name is required".into())),
        None => match &current {
            Some(r) => r.get::<String, _>("name"),
            None => return Err(AppError::BadRequest("name is required".into())),
        },
    };
    let kind = match opt_text(body.get("kind"), "kind", 40)? {
        Some(v) if !v.is_empty() => one_of(&v, &MEDIA_KINDS, "kind")?,
        _ => current
            .as_ref()
            .map(|r| r.get::<String, _>("kind"))
            .unwrap_or_else(|| "general".to_string()),
    };
    let alt = match opt_text(body.get("alt_text"), "alt_text", 300)? {
        Some(v) => v,
        None => current
            .as_ref()
            .map(|r| r.get::<String, _>("alt_text"))
            .unwrap_or_default(),
    };
    let row = match id {
        Some(id) => sqlx::query(
            "UPDATE library_media SET name = $3, kind = $4, alt_text = $5, updated_at = now() \
              WHERE id = $1 AND account_id = $2 \
             RETURNING id, name, kind, alt_text, content_type, byte_size, r2_key, created_at, updated_at",
        )
        .bind(id)
        .bind(account)
        .bind(&name)
        .bind(&kind)
        .bind(&alt)
        .fetch_one(pool)
        .await?,
        None => sqlx::query(
            "INSERT INTO library_media (account_id, name, kind, alt_text, content_type, bytes, byte_size) \
             VALUES ($1, $2, $3, $4, '', ''::bytea, 0) \
             RETURNING id, name, kind, alt_text, content_type, byte_size, r2_key, created_at, updated_at",
        )
        .bind(account)
        .bind(&name)
        .bind(&kind)
        .bind(&alt)
        .fetch_one(pool)
        .await?,
    };
    Ok(media_json(&row, None, account))
}

async fn save_message(
    pool: &PgPool,
    account: Uuid,
    id: Option<Uuid>,
    body: &Value,
) -> Result<Value, AppError> {
    let current = match id {
        Some(id) => Some(
            sqlx::query(
                "SELECT id, name, kind, subject, body, created_at, updated_at \
                   FROM library_messages WHERE id = $1 AND account_id = $2",
            )
            .bind(id)
            .bind(account)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Message not found in your message bank".into()))?,
        ),
        None => None,
    };
    let name = match opt_text(body.get("name"), "name", 160)? {
        Some(v) if !v.is_empty() => v,
        Some(_) => return Err(AppError::BadRequest("name is required".into())),
        None => match &current {
            Some(r) => r.get::<String, _>("name"),
            None => return Err(AppError::BadRequest("name is required".into())),
        },
    };
    let kind = match opt_text(body.get("kind"), "kind", 40)? {
        Some(v) if !v.is_empty() => one_of(&v, &MESSAGE_KINDS, "kind")?,
        _ => current
            .as_ref()
            .map(|r| r.get::<String, _>("kind"))
            .unwrap_or_else(|| "general".to_string()),
    };
    let subject = match opt_text(body.get("subject"), "subject", 400)? {
        Some(v) => v,
        None => current
            .as_ref()
            .map(|r| r.get::<String, _>("subject"))
            .unwrap_or_default(),
    };
    let text = match opt_text(body.get("body"), "body", 20000)? {
        Some(v) => v,
        None => current
            .as_ref()
            .map(|r| r.get::<String, _>("body"))
            .unwrap_or_default(),
    };
    if subject.is_empty() && text.is_empty() {
        return Err(AppError::BadRequest(
            "A message needs a subject or a body".into(),
        ));
    }
    let row = match id {
        Some(id) => {
            sqlx::query(
                "UPDATE library_messages SET name = $3, kind = $4, subject = $5, body = $6, \
                    updated_at = now() \
              WHERE id = $1 AND account_id = $2 \
             RETURNING id, name, kind, subject, body, created_at, updated_at",
            )
            .bind(id)
            .bind(account)
            .bind(&name)
            .bind(&kind)
            .bind(&subject)
            .bind(&text)
            .fetch_one(pool)
            .await?
        }
        None => {
            sqlx::query(
                "INSERT INTO library_messages (account_id, name, kind, subject, body) \
             VALUES ($1, $2, $3, $4, $5) \
             RETURNING id, name, kind, subject, body, created_at, updated_at",
            )
            .bind(account)
            .bind(&name)
            .bind(&kind)
            .bind(&subject)
            .bind(&text)
            .fetch_one(pool)
            .await?
        }
    };
    Ok(row_json("messages", &row))
}

async fn save_destination(
    pool: &PgPool,
    account: Uuid,
    id: Option<Uuid>,
    body: &Value,
) -> Result<Value, AppError> {
    let current = match id {
        Some(id) => Some(
            sqlx::query(
                "SELECT id, name, kind, url, notes, created_at, updated_at \
                   FROM library_destinations WHERE id = $1 AND account_id = $2",
            )
            .bind(id)
            .bind(account)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Destination not found in your library".into()))?,
        ),
        None => None,
    };
    let name = match opt_text(body.get("name"), "name", 160)? {
        Some(v) if !v.is_empty() => v,
        Some(_) => return Err(AppError::BadRequest("name is required".into())),
        None => match &current {
            Some(r) => r.get::<String, _>("name"),
            None => return Err(AppError::BadRequest("name is required".into())),
        },
    };
    let kind = match opt_text(body.get("kind"), "kind", 40)? {
        Some(v) if !v.is_empty() => one_of(&v, &DESTINATION_KINDS, "kind")?,
        _ => current
            .as_ref()
            .map(|r| r.get::<String, _>("kind"))
            .unwrap_or_else(|| "url".to_string()),
    };
    let url = match body.get("url") {
        Some(v) if !v.is_null() => validate_destination_url(v.as_str().unwrap_or(""))?,
        _ => match &current {
            Some(r) => r.get::<String, _>("url"),
            None => return Err(AppError::BadRequest("url is required".into())),
        },
    };
    let notes = match opt_text(body.get("notes"), "notes", 500)? {
        Some(v) => v,
        None => current
            .as_ref()
            .map(|r| r.get::<String, _>("notes"))
            .unwrap_or_default(),
    };
    let row = match id {
        Some(id) => {
            sqlx::query(
                "UPDATE library_destinations SET name = $3, kind = $4, url = $5, notes = $6, \
                    updated_at = now() \
              WHERE id = $1 AND account_id = $2 \
             RETURNING id, name, kind, url, notes, created_at, updated_at",
            )
            .bind(id)
            .bind(account)
            .bind(&name)
            .bind(&kind)
            .bind(&url)
            .bind(&notes)
            .fetch_one(pool)
            .await?
        }
        None => {
            sqlx::query(
                "INSERT INTO library_destinations (account_id, name, kind, url, notes) \
             VALUES ($1, $2, $3, $4, $5) \
             RETURNING id, name, kind, url, notes, created_at, updated_at",
            )
            .bind(account)
            .bind(&name)
            .bind(&kind)
            .bind(&url)
            .bind(&notes)
            .fetch_one(pool)
            .await?
        }
    };
    Ok(row_json("destinations", &row))
}

/// Save ONE reward type's account default in the legal library — the SAME function the Reward
/// Terms & FAQ screen calls (`crate::rewards::terms::save_terms_for`), so there is one store
/// (`legal_defaults`) and one writer. The body carries `doc_key` (the reward type) plus any of
/// the terms fields; absent fields keep their resolved value.
async fn save_legal(pool: &PgPool, account: Uuid, body: &Value) -> Result<Value, AppError> {
    let key = required_text(body.get("doc_key"), "doc_key", 60)?;
    if !LEGAL_KEYS.contains(&key.as_str()) {
        return Err(AppError::BadRequest(format!(
            "doc_key must be one of: {}",
            LEGAL_KEYS.join(", ")
        )));
    }
    let input: crate::rewards::terms::TermsInput = serde_json::from_value(body.clone())
        .map_err(|e| AppError::BadRequest(format!("could not read the legal document: {e}")))?;
    crate::rewards::terms::save_terms_for(pool, account, &key, &input).await?;
    let items = crate::rewards::terms::legal_library(pool, account).await;
    let item = items
        .into_iter()
        .find(|e| {
            e.get("terms")
                .and_then(|t| t.get("reward_type"))
                .and_then(Value::as_str)
                == Some(key.as_str())
        })
        .unwrap_or_else(|| json!({ "doc_key": key }));
    Ok(json!({
        "doc_key": key,
        "terms": item.get("terms").cloned().unwrap_or(Value::Null),
        "faqs": item.get("faqs").cloned().unwrap_or_else(|| json!([])),
        "sample_faqs": item.get("sample_faqs").cloned().unwrap_or_else(|| json!([])),
        "source": item.get("source").cloned().unwrap_or(Value::Null),
    }))
}

/// Remove ONE item from a bank (never the account's legal docs: those are edited, one per kind).
/// A media row takes its R2 object with it (best effort — a failed bucket delete is logged, the
/// row still goes, and nothing is ever left on local disk).
pub async fn delete_item(
    pool: &PgPool,
    account: Uuid,
    bank: &str,
    id: Uuid,
    r2: Option<&R2>,
) -> Result<u64, AppError> {
    let bank = bank_name(bank)?;
    // ONE const statement per bank (gate 5d: no run-time-built SQL — the table name is never
    // interpolated into a statement, it only picks which literal runs).
    let n = match bank.as_str() {
        "questions" => {
            sqlx::query("DELETE FROM library_questions WHERE id = $1 AND account_id = $2")
                .bind(id)
                .bind(account)
                .execute(pool)
                .await?
                .rows_affected()
        }
        "media" => {
            let key: Option<String> = sqlx::query_scalar(
                "SELECT r2_key FROM library_media WHERE id = $1 AND account_id = $2",
            )
            .bind(id)
            .bind(account)
            .fetch_optional(pool)
            .await?
            .flatten();
            let n = sqlx::query("DELETE FROM library_media WHERE id = $1 AND account_id = $2")
                .bind(id)
                .bind(account)
                .execute(pool)
                .await?
                .rows_affected();
            if n > 0 {
                if let (Some(k), Some(client)) = (key.as_deref(), r2) {
                    // Only ever remove an object that sits under THIS account's prefix: a stray
                    // row pointing at another account's key must not delete their object.
                    if !media_key_owned_by(account, k) {
                        tracing::warn!(key = %k, "refusing to delete a bucket object outside the account prefix");
                    } else if let Err(e) = client.delete(k).await {
                        tracing::warn!(key = %k, error = %e, "media object not removed from the bucket");
                    }
                }
            }
            n
        }
        "messages" => sqlx::query("DELETE FROM library_messages WHERE id = $1 AND account_id = $2")
            .bind(id)
            .bind(account)
            .execute(pool)
            .await?
            .rows_affected(),
        "destinations" => {
            sqlx::query("DELETE FROM library_destinations WHERE id = $1 AND account_id = $2")
                .bind(id)
                .bind(account)
                .execute(pool)
                .await?
                .rows_affected()
        }
        _ => {
            return Err(AppError::BadRequest(
                "Legal documents are edited in place, one per kind — they are not deleted.".into(),
            ))
        }
    };
    if n == 0 {
        return Err(AppError::NotFound("Not found in your library".into()));
    }
    Ok(n)
}

/// Store (or replace) the bytes of ONE media-bank item IN CLOUDFLARE R2 (kanban t_397e80be).
/// Every surface that points at this item (a reward, the sender logo, a banner) now shows the new
/// image: "swap in one place". The object lives at `incentiveswift/<account_id>/<id>.<ext>`; the
/// row keeps only the pointer (`r2_key`), the sniffed type and the size — never the bytes.
pub async fn set_media_image(
    pool: &PgPool,
    account: Uuid,
    id: Uuid,
    content_type: &str,
    bytes: &[u8],
    r2: &R2,
) -> Result<Value, AppError> {
    // Ownership FIRST: the row must exist for THIS account before a single byte is written to
    // the bucket (kanban t_e5241354 — an unknown / another account's id never reaches R2).
    let existing: Option<Option<String>> =
        sqlx::query_scalar("SELECT r2_key FROM library_media WHERE id = $1 AND account_id = $2")
            .bind(id)
            .bind(account)
            .fetch_optional(pool)
            .await?;
    let previous_key: Option<String> =
        existing.ok_or_else(|| AppError::NotFound("Image not found in your media bank".into()))?;

    let key = media_object_key(account, id, content_type);
    r2.put(&key, bytes.to_vec(), content_type)
        .await
        .map_err(|e| {
            AppError::ServiceUnavailable(format!("Could not store the image in cloud storage: {e}"))
        })?;

    let row = sqlx::query(
        "UPDATE library_media SET content_type = $3, r2_key = $4, bytes = ''::bytea, \
                byte_size = $5, updated_at = now() \
          WHERE id = $1 AND account_id = $2 \
         RETURNING id, name, kind, alt_text, content_type, byte_size, r2_key, created_at, updated_at",
    )
    .bind(id)
    .bind(account)
    .bind(content_type)
    .bind(&key)
    .bind(bytes.len() as i32)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Image not found in your media bank".into()))?;

    // A replaced image whose extension changed leaves the old object behind — remove it so the
    // bucket holds no orphan (best effort: the swap itself already succeeded). The old key must
    // belong to this account too.
    if let Some(old) = previous_key.as_deref() {
        if old != key {
            if !media_key_owned_by(account, old) {
                tracing::warn!(key = %old, "refusing to delete a bucket object outside the account prefix");
            } else if let Err(e) = r2.delete(old).await {
                tracing::warn!(key = %old, error = %e, "old media object not removed from the bucket");
            }
        }
    }
    Ok(media_json(&row, Some(r2), account))
}

// ---------------------------------------------------------------------------
// SENDER IDENTITY — the ONE email_branding document (company name / colour / logo)
// ---------------------------------------------------------------------------

/// What the Sender identity screen and MCP tool return: the branding document as stored, plus
/// whether a logo is attached and the absolute URL an email header would use.
pub async fn sender_identity_value(pool: &PgPool, account_id: Uuid) -> Result<Value, AppError> {
    let stored = crate::branding::load(pool, account_id).await;
    let logo = stored
        .as_ref()
        .map(|b| b.logo_url.clone())
        .unwrap_or_default();
    let has_logo = crate::branding::logo_exists(pool, account_id).await;
    let logo_url = stored
        .as_ref()
        .and_then(|b| b.resolve_logo_url(crate::email::APP_URL));
    Ok(json!({
        "brand_name": stored.as_ref().map(|b| b.brand_name.clone()).unwrap_or_default(),
        "brand_color": stored.as_ref().map(|b| b.brand_color.clone()).unwrap_or_default(),
        "logo_url": logo,
        "logo_absolute_url": logo_url,
        "has_logo": has_logo,
        "configured": stored.is_some(),
    }))
}

/// Write the account's sender identity through the SAME validation the Settings screen uses, and
/// PRESERVE the logo pointer when the body does not carry one (one-writer-per-field, branding.rs).
pub async fn set_sender_identity(
    pool: &PgPool,
    account_id: Uuid,
    brand_name: &str,
    brand_color: &str,
) -> Result<Value, AppError> {
    let mut doc = json!({
        "brand_name": brand_name.trim(),
        "brand_color": brand_color.trim(),
    });
    if let Some(obj) = doc.as_object_mut() {
        let stored: Option<Value> = sqlx::query_scalar(
            "SELECT value->'logo_url' FROM tenant_settings WHERE tenant_id = $1 AND key = $2",
        )
        .bind(account_id)
        .bind(crate::branding::SETTINGS_KEY)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .flatten();
        if let Some(u) = stored {
            obj.insert("logo_url".to_string(), u);
        }
    }
    crate::branding::validate_value(&doc).map_err(AppError::BadRequest)?;
    sqlx::query(
        "INSERT INTO tenant_settings (tenant_id, key, value) VALUES ($1, $2, $3::jsonb) \
         ON CONFLICT (tenant_id, key) DO UPDATE SET value = $3::jsonb, updated_at = NOW()",
    )
    .bind(account_id)
    .bind(crate::branding::SETTINGS_KEY)
    .bind(&doc)
    .execute(pool)
    .await
    .map_err(|e| AppError::Internal(format!("DB error: {e}")))?;
    sender_identity_value(pool, account_id).await
}

// ---------------------------------------------------------------------------
// HTTP handlers (thin: read the session's account, call the ONE implementation)
// ---------------------------------------------------------------------------

async fn list_bank_route(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(bank): Path<String>,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    Ok(Json(
        list_bank(&state.db, tid, &bank, state.r2.as_ref()).await?,
    ))
}

async fn save_bank_route(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(bank): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    if !body.is_object() {
        return Err(AppError::BadRequest(
            "Send a JSON object with the item's fields".into(),
        ));
    }
    let item = save_item(&state.db, tid, &bank, &body).await?;
    Ok(Json(json!({ "status": "ok", "item": item })))
}

async fn delete_bank_route(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((bank, id)): Path<(String, Uuid)>,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    let n = delete_item(&state.db, tid, &bank, id, state.r2.as_ref()).await?;
    Ok(Json(json!({ "status": "ok", "removed": n })))
}

/// Query string of the media upload route (metadata beside the raw image body).
#[derive(Debug, Deserialize)]
pub struct MediaUploadQuery {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub alt_text: Option<String>,
}

/// POST /api/v1/library/media?name=…&kind=… — store ONE image in the account's media bank in a
/// single call. The body is the image itself (raw bytes or multipart), read through
/// `crate::image_store` so the size cap and magic-byte sniff are the fleet's one accept path.
pub async fn upload_media(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Query(q): Query<MediaUploadQuery>,
    headers: HeaderMap,
    request: Request,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    // Refuse BEFORE minting a row: with no bucket wired the image has nowhere to go, and a row
    // with no bytes is not a media item (kanban t_397e80be).
    let r2 = state.r2.as_ref().ok_or_else(|| {
        AppError::ServiceUnavailable("Cloud media storage is not configured".into())
    })?;
    let mut meta = serde_json::Map::new();
    if let Some(n) = q.name.clone() {
        meta.insert("name".into(), json!(n));
    }
    if let Some(k) = q.kind.clone() {
        meta.insert("kind".into(), json!(k));
    }
    if let Some(a) = q.alt_text.clone() {
        meta.insert("alt_text".into(), json!(a));
    }
    let created = save_media(&state.db, tid, None, &Value::Object(meta)).await?;
    let id = created
        .get("id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| AppError::Internal("could not mint the media item".into()))?;
    let (content_type, bytes) =
        crate::image_store::read_request_image(&state, &headers, request).await?;
    match set_media_image(&state.db, tid, id, &content_type, &bytes, r2).await {
        Ok(item) => Ok(Json(json!({ "status": "ok", "item": item }))),
        Err(e) => {
            // No half-written row: an item with no bytes is not a media item.
            let _ = delete_item(&state.db, tid, "media", id, None).await;
            Err(e)
        }
    }
}

/// PUT /api/v1/library/media/:id/image — replace the bytes of one item (the "swap in place" door).
pub async fn replace_media_image(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    request: Request,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    let r2 = state.r2.as_ref().ok_or_else(|| {
        AppError::ServiceUnavailable("Cloud media storage is not configured".into())
    })?;
    let owned: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_media WHERE id = $1 AND account_id = $2")
            .bind(id)
            .bind(tid)
            .fetch_one(&state.db)
            .await?;
    if owned == 0 {
        return Err(AppError::NotFound(
            "Image not found in your media bank".into(),
        ));
    }
    let (content_type, bytes) =
        crate::image_store::read_request_image(&state, &headers, request).await?;
    let item = set_media_image(&state.db, tid, id, &content_type, &bytes, r2).await?;
    Ok(Json(json!({ "status": "ok", "item": item })))
}

/// GET /api/v1/library-media/:id — PUBLIC by design: an email `<img>`, a result page or a
/// certificate renders with no credential. Only ever returns the bytes one account uploaded, and
/// ONLY when the caller presents the item's own share token (`?t=`, minted into every URL the app
/// hands out) — a bare asset id, such as another account's id, answers 404, never the file
/// (kanban t_e5241354). The bytes are read from Cloudflare R2 at the row's `r2_key` (kanban
/// t_397e80be); a legacy row with no key still serves the bytes it stored in Postgres.
#[derive(Debug, Deserialize)]
pub struct MediaServeQuery {
    /// The per-asset share token carried by the media address.
    pub t: Option<String>,
}

pub async fn media_image(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(q): Query<MediaServeQuery>,
) -> Result<Response, AppError> {
    let presented = q.t.as_deref().unwrap_or("");
    if !media_token_ok(id, presented) {
        return Err(AppError::NotFound("No such image".into()));
    }
    let row: Option<(String, Vec<u8>, Option<String>)> =
        sqlx::query_as("SELECT content_type, bytes, r2_key FROM library_media WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| AppError::Internal(format!("DB error: {e}")))?;
    let (content_type, bytes, r2_key) =
        row.ok_or_else(|| AppError::NotFound("No such image".into()))?;
    if let Some(key) = r2_key {
        let r2 = state.r2.as_ref().ok_or_else(|| {
            AppError::ServiceUnavailable("Cloud media storage is not configured".into())
        })?;
        let bytes = r2.get(&key).await.map_err(|e| {
            tracing::warn!(key = %key, error = %e, "media object could not be read from the bucket");
            AppError::ServiceUnavailable("Could not read the image from cloud storage".into())
        })?;
        return crate::image_store::image_response(content_type, bytes);
    }
    if bytes.is_empty() {
        return Err(AppError::NotFound("No image stored for this item".into()));
    }
    crate::image_store::image_response(content_type, bytes)
}

/// Mint the account-scoped link for ONE media item — the ONE signing function
/// (`GET /api/v1/library/media/:id/url`). Ownership is the gate: an id outside the caller's
/// account answers 404 and NEVER a link, and the bucket object key must also sit under the
/// caller's own prefix (kanban t_e5241354).
pub async fn media_link(
    pool: &PgPool,
    account: Uuid,
    id: Uuid,
    r2: &R2,
) -> Result<Value, AppError> {
    let not_found = || AppError::NotFound("Image not found in your media bank".into());
    let row: Option<(Option<String>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT r2_key, updated_at FROM library_media WHERE id = $1 AND account_id = $2",
    )
    .bind(id)
    .bind(account)
    .fetch_optional(pool)
    .await?;
    let (key, updated_at) = row.ok_or_else(not_found)?;
    let key = key.ok_or_else(|| AppError::NotFound("No image stored for this item".into()))?;
    if !media_key_owned_by(account, &key) {
        tracing::warn!(key = %key, "media row points outside the account prefix; refusing a link");
        return Err(not_found());
    }
    let signed_url = r2.serve_url(&key).ok_or_else(|| {
        AppError::ServiceUnavailable("Could not sign a link for this image".into())
    })?;
    Ok(json!({
        "id": id,
        "url": media_url(id, updated_at),
        "r2_key": key,
        "signed_url": signed_url,
        "expires_in": crate::r2_storage::SIGNED_URL_TTL_SECS,
    }))
}

/// GET /api/v1/library/media/:id/url — a fresh link for one of the caller's OWN media items.
pub async fn media_signed_url_route(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    let r2 = state.r2.as_ref().ok_or_else(|| {
        AppError::ServiceUnavailable("Cloud media storage is not configured".into())
    })?;
    Ok(Json(media_link(&state.db, tid, id, r2).await?))
}

/// GET /api/v1/library/sender-identity — the company name / colour / logo every email carries.
pub async fn get_sender_identity(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    Ok(Json(sender_identity_value(&state.db, tid).await?))
}

#[derive(Debug, Deserialize)]
pub struct SenderIdentityInput {
    pub brand_name: Option<String>,
    pub brand_color: Option<String>,
}

/// PUT /api/v1/library/sender-identity — set the company name and colour. The logo is the existing
/// upload route (`POST /api/v1/settings/branding/logo`) or a pick from the media bank.
pub async fn put_sender_identity(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Json(body): Json<SenderIdentityInput>,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    let name = body.brand_name.as_deref().unwrap_or("").trim().to_string();
    let color = body.brand_color.as_deref().unwrap_or("").trim().to_string();
    if name.chars().count() > 60 {
        return Err(AppError::UnprocessableEntity(
            "brand_name is too long (maximum 60 characters)".into(),
        ));
    }
    if color.chars().count() > 16 {
        return Err(AppError::UnprocessableEntity(
            "brand_color is too long (maximum 16 characters)".into(),
        ));
    }
    Ok(Json(
        set_sender_identity(&state.db, tid, &name, &color).await?,
    ))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_url_scheme_is_checked_at_the_door() {
        assert!(validate_destination_url("https://example.com/review").is_ok());
        assert!(validate_destination_url("http://example.com").is_ok());
        assert!(validate_destination_url("/dashboard/").is_ok());
        assert!(validate_destination_url("javascript:alert(1)").is_err());
        assert!(validate_destination_url("data:text/html,x").is_err());
        assert!(validate_destination_url("example.com").is_err());
        assert!(validate_destination_url("//evil.example").is_err());
        assert!(validate_destination_url("").is_err());
    }

    #[test]
    fn question_options_are_normalised_and_bounded() {
        let opts = vec![
            json!({ "label": "  Yes ", "points": 10, "tags": [" goal:yes ", "goal:yes", ""] }),
            json!({ "label": "No", "points": 0, "tags": [] }),
        ];
        let v = clean_options(&opts).expect("valid options");
        let arr = v.as_array().expect("array");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["label"], "Yes");
        assert_eq!(arr[0]["points"], 10);
        assert_eq!(arr[0]["tags"], json!(["goal:yes"]));
        let too_many: Vec<Value> = (0..13)
            .map(|i| json!({ "label": format!("o{i}"), "points": 0 }))
            .collect();
        assert!(clean_options(&too_many).is_err());
    }

    #[test]
    fn media_url_is_version_stamped() {
        let id = Uuid::nil();
        let t = chrono::DateTime::<chrono::Utc>::from_timestamp(1_700_000_000, 0).expect("ts");
        let url = media_url(id, t);
        assert!(url.starts_with(&format!("/api/v1/library-media/{id}?v=1700000000&t=")));
        let token = url.split("&t=").nth(1).unwrap_or("");
        assert!(media_token_ok(id, token));
        // A bare asset id (no token / another asset's token) is never a usable address.
        assert!(!media_token_ok(id, ""));
        assert!(!media_token_ok(Uuid::from_u128(1), token));
    }

    #[test]
    fn media_key_must_sit_under_the_callers_account_prefix() {
        let a = Uuid::from_u128(0xaaaa);
        let b = Uuid::from_u128(0xbbbb);
        let key = media_object_key(a, Uuid::from_u128(7), "image/png");
        assert!(key.starts_with(&format!("incentiveswift/{a}/")));
        assert!(media_key_owned_by(a, &key));
        assert!(!media_key_owned_by(b, &key));
        assert!(!media_key_owned_by(a, &format!("incentiveswift/{b}/x.png")));
    }
}
