//! Reward terms, FAQs, images and the public claim surface (kanban t_bdb1eb18 follow-on).
//!
//! Three kinds of DATA live here, all customer-facing and all editable in the console without a
//! deploy:
//!
//! * [`reward_terms`] — one row per reward TYPE (`hotel_savings_card`, `dining_voucher`,
//!   `vacation_incentive`): an always-visible short block, the activation-fee line + amount, the
//!   full text behind the Terms link, and (for the vacation incentive) the acknowledgement the
//!   claimant must tick before the claim is accepted.
//! * `reward_terms.faqs` — the cleaned customer FAQ list, stored INSIDE each type's document
//!   (exactly three, one per reward type) and shown under the terms.
//! * [`reward_images`] — one optional image per reward, bytes in the DB (see `crate::image_store`
//!   for why), served PUBLIC so a result page and an email `<img>` both render without a session.
//!
//! The provider's own name never appears in any of this text: the fulfiler names are RedeemVacations
//! and Dining Advantage, exactly as the owner's copy names them.

use axum::{
    extract::{Path, Query, Request, State},
    http::HeaderMap,
    response::{Html, Response},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashMap;
use uuid::Uuid;

use crate::access::claims::Claims;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;

pub const REWARD_TYPE_HOTEL: &str = "hotel_savings_card";
pub const REWARD_TYPE_DINING: &str = "dining_voucher";
pub const REWARD_TYPE_VACATION: &str = "vacation_incentive";

/// The three reward types that carry terms, in the order the console shows them.
pub const REWARD_TYPES: [&str; 3] = [REWARD_TYPE_VACATION, REWARD_TYPE_DINING, REWARD_TYPE_HOTEL];

/// Map a reward's name to its terms type. A name naming none of them has no terms.
pub fn reward_type_of(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    if n.contains("vacation") || n.contains("travel") || n.contains("trip") {
        Some(REWARD_TYPE_VACATION)
    } else if n.contains("dining") || n.contains("restaurant") {
        Some(REWARD_TYPE_DINING)
    } else if n.contains("hotel") {
        Some(REWARD_TYPE_HOTEL)
    } else {
        None
    }
}

/// Where a reward's image is served from. Version-stamped because the bytes change while the path
/// stays the same; the query arg keeps a browser/mail-client cache from holding a stale image.
/// The path is deliberately OUTSIDE the `/api/v1/rewards` nest (that nest is wrapped in the session
/// middleware), so the public read arm cannot be shadowed by the claims layer.
pub fn image_url(reward_id: Uuid) -> String {
    format!(
        "/api/v1/reward-image/{reward_id}?v={}",
        chrono::Utc::now().timestamp()
    )
}

async fn has_image(pool: &sqlx::PgPool, reward_id: Uuid) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM reward_images WHERE reward_id = $1")
        .bind(reward_id)
        .fetch_one(pool)
        .await
        .unwrap_or(0)
        > 0
}

/// One terms row, exactly as stored.
#[derive(Debug, Clone, Default)]
pub struct Terms {
    pub reward_type: String,
    pub title: String,
    pub short_block: String,
    pub fee_line: String,
    pub fee_amount: String,
    pub full_terms: String,
    pub acknowledgement: String,
    pub requires_acknowledgement: bool,
    pub is_active: bool,
}

impl Terms {
    fn from_row(r: &sqlx::postgres::PgRow) -> Terms {
        Terms {
            reward_type: r.get("reward_type"),
            title: r.get("title"),
            short_block: r.get("short_block"),
            fee_line: r.get("fee_line"),
            fee_amount: r.get("fee_amount"),
            full_terms: r.get("full_terms"),
            acknowledgement: r.get("acknowledgement"),
            requires_acknowledgement: r.get("requires_acknowledgement"),
            is_active: r.get("is_active"),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "reward_type": self.reward_type,
            "title": self.title,
            "short_block": self.short_block,
            "fee_line": self.fee_line,
            "fee_amount": self.fee_amount,
            "full_terms": self.full_terms,
            "acknowledgement": self.acknowledgement,
            "requires_acknowledgement": self.requires_acknowledgement,
            "is_active": self.is_active,
        })
    }

    /// Merge the account-default override (a `legal_defaults.content` document) over the sample.
    /// Only keys present in the document win; everything else keeps its sample value, so an account
    /// can override just its fee line without re-pasting the whole certificate.
    fn apply_default(&mut self, v: &Value) {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(|x| x.to_string());
        if let Some(x) = s("title") {
            self.title = x;
        }
        if let Some(x) = s("short_block") {
            self.short_block = x;
        }
        if let Some(x) = s("fee_line") {
            self.fee_line = x;
        }
        // `fee_amount` is deliberately NOT applied here: the exact fee number is per-reward DATA
        // (`rewards.fee_amount`), never a legal-library field (owner 2026-12-15). The terms text
        // carries the rule in words; the number comes from the reward row at render time.
        if let Some(x) = s("full_terms") {
            self.full_terms = x;
        }
        if let Some(x) = s("acknowledgement") {
            self.acknowledgement = x;
        }
        if let Some(x) = v.get("requires_acknowledgement").and_then(Value::as_bool) {
            self.requires_acknowledgement = x;
        }
        if let Some(x) = v.get("is_active").and_then(Value::as_bool) {
            self.is_active = x;
        }
    }
}

const TERMS_SELECT_SQL: &str = "SELECT reward_type, title, short_block, fee_line, fee_amount, \
     full_terms, acknowledgement, requires_acknowledgement, is_active \
     FROM reward_terms WHERE reward_type = $1 AND is_active = true";

pub async fn load_terms(pool: &sqlx::PgPool, reward_type: &str) -> Option<Terms> {
    let row = sqlx::query(TERMS_SELECT_SQL)
        .bind(reward_type)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()?;
    Some(Terms::from_row(&row))
}

/// The legal-library item a reward type's terms resolve through (CEO rule, bus seq 6129).
fn item_key(reward_type: &str) -> String {
    format!("reward_terms_{reward_type}")
}

/// The account-default level of the resolver: an account's own text for a reward type's terms,
/// stored in `legal_defaults` and merged over the pre-populated sample by [`load_terms_for`].
async fn load_account_default(
    pool: &sqlx::PgPool,
    account_id: Uuid,
    reward_type: &str,
) -> Option<Value> {
    sqlx::query_scalar::<_, Value>(
        "SELECT content FROM legal_defaults WHERE account_id = $1 AND item_key = $2",
    )
    .bind(account_id)
    .bind(item_key(reward_type))
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

/// THE resolver — one function, evaluated at runtime by every consumer. Chain:
/// surface (the caller names its reward type) -> item override (this account's `legal_defaults`
/// row) -> account default (same row's fields) -> pre-populated sample (`reward_terms`). A field
/// present in the account default wins; anything unset falls through to the sample.
pub async fn load_terms_for(
    pool: &sqlx::PgPool,
    account_id: Option<Uuid>,
    reward_type: &str,
) -> Option<Terms> {
    let mut t = load_terms(pool, reward_type).await?;
    if let Some(aid) = account_id {
        if let Some(ov) = load_account_default(pool, aid, reward_type).await {
            t.apply_default(&ov);
        }
    }
    Some(t)
}

pub async fn load_faqs(pool: &sqlx::PgPool, reward_type: &str) -> Vec<Value> {
    // The FAQ list lives INSIDE the reward type's sample document (`reward_terms.faqs`) — exactly
    // three documents, one per reward type (owner correction 2026-12-15), no per-question rows.
    let doc: Option<Value> =
        sqlx::query_scalar("SELECT faqs FROM reward_terms WHERE reward_type = $1")
            .bind(reward_type)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    doc.map(|v| clean_faq_list(&v)).unwrap_or_default()
}

/// The cleaned `{question, answer}` list inside one document's `faqs` JSON array. Skips an entry
/// with no text on either side (the console can clear a question without leaving a stray blank).
fn clean_faq_list(v: &Value) -> Vec<Value> {
    let Some(arr) = v.as_array() else {
        return vec![];
    };
    arr.iter()
        .filter_map(|f| {
            let q = f
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let a = f
                .get("answer")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if q.is_empty() && a.is_empty() {
                None
            } else {
                Some(json!({ "question": q, "answer": a }))
            }
        })
        .collect()
}

/// An account's FAQ list stored INSIDE the same banner document as its terms (`legal_defaults`).
/// `None` means the account has not set a list of its own, so the sample still applies.
fn faqs_from_content(v: &Value) -> Option<Vec<Value>> {
    v.get("faqs").map(clean_faq_list)
}

/// The FAQ list for a reward type, resolved through the SAME chain as the terms: the account
/// default's own list (inside its banner document) wins, otherwise the pre-populated sample.
pub async fn load_faqs_for(
    pool: &sqlx::PgPool,
    account_id: Option<Uuid>,
    reward_type: &str,
) -> Vec<Value> {
    if let Some(aid) = account_id {
        if let Some(v) = load_account_default(pool, aid, reward_type).await {
            if let Some(list) = faqs_from_content(&v) {
                return list;
            }
        }
    }
    load_faqs(pool, reward_type).await
}

/// The resolved legal banner for ONE reward type (or every active type when none is named) as
/// plain text: title, short block, fee rule, full terms and the FAQ Q&A list inside it. This is
/// what a `{{terms}}` / `{{legal}}` merge field renders to.
pub async fn resolved_legal_text(
    pool: &sqlx::PgPool,
    account_id: Option<Uuid>,
    reward_type: Option<&str>,
) -> String {
    let types: Vec<&str> = match reward_type {
        Some(t) if REWARD_TYPES.contains(&t) => vec![t],
        _ => REWARD_TYPES.to_vec(),
    };
    let mut blocks: Vec<String> = Vec::new();
    for ty in types {
        let Some(t) = load_terms_for(pool, account_id, ty).await else {
            continue;
        };
        if !t.is_active {
            continue;
        }
        let mut b = String::new();
        let title = if t.title.trim().is_empty() {
            ty.replace('_', " ")
        } else {
            t.title.trim().to_string()
        };
        b.push_str(&title);
        b.push('\n');
        for part in [&t.short_block, &t.fee_line, &t.full_terms] {
            let p = part.trim();
            if !p.is_empty() {
                b.push('\n');
                b.push_str(p);
                b.push('\n');
            }
        }
        let faqs = load_faqs_for(pool, account_id, ty).await;
        if !faqs.is_empty() {
            b.push_str("\nFrequently asked questions\n");
            for f in &faqs {
                let q = f
                    .get("question")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let a = f.get("answer").and_then(Value::as_str).unwrap_or("").trim();
                b.push_str(&format!("Q: {q}\nA: {a}\n"));
            }
        }
        blocks.push(b.trim().to_string());
    }
    blocks.join("\n\n")
}

/// The SHORT legal line for SMS / consent text: the always-visible short block plus the fee rule
/// in words (no exact number — that is per-reward data), for one type or the whole library.
pub async fn resolved_legal_line(
    pool: &sqlx::PgPool,
    account_id: Option<Uuid>,
    reward_type: Option<&str>,
) -> String {
    let types: Vec<&str> = match reward_type {
        Some(t) if REWARD_TYPES.contains(&t) => vec![t],
        _ => REWARD_TYPES.to_vec(),
    };
    let mut parts: Vec<String> = Vec::new();
    for ty in types {
        let Some(t) = load_terms_for(pool, account_id, ty).await else {
            continue;
        };
        if !t.is_active {
            continue;
        }
        for p in [&t.short_block, &t.fee_line] {
            let p = p.trim();
            if !p.is_empty() {
                parts.push(p.to_string());
            }
        }
    }
    parts.join(" ")
}

/// THE merge field: a campaign, reward, email, SMS or page stores the TOKEN `{{terms}}` (or
/// `{{legal}}`, or the short `{{legal_line}}` for an SMS / consent line), never a pasted copy.
/// Resolved at RENDER time through the one resolver (account default -> pre-populated sample) for
/// the surface's reward type, or the whole library when the surface names no type. Editing the
/// account default changes every surface with no redeploy.
pub async fn resolve_legal_tokens(
    pool: &sqlx::PgPool,
    account_id: Option<Uuid>,
    reward_type: Option<&str>,
    text: &str,
) -> String {
    let mut out = text.to_string();
    if out.contains("{{terms}}") || out.contains("{{legal}}") {
        let resolved = resolved_legal_text(pool, account_id, reward_type).await;
        out = out
            .replace("{{terms}}", &resolved)
            .replace("{{legal}}", &resolved);
    }
    if out.contains("{{legal_line}}") {
        let line = resolved_legal_line(pool, account_id, reward_type).await;
        out = out.replace("{{legal_line}}", &line);
    }
    out
}

/// The customer-facing surface a reward win shows: its type, the custom message, the image (when
/// one is set) and the terms + FAQ for that type. Used by both `delivery::issue` (the spin
/// response) and the public claim read — ONE shape, so the two never disagree.
pub async fn reward_surface(
    pool: &sqlx::PgPool,
    reward_id: Uuid,
    reward_name: &str,
    delivery_body: Option<String>,
) -> Value {
    let reward_type = reward_type_of(reward_name).unwrap_or("");
    // The account this reward belongs to, and the flag that chooses how the terms are presented
    // (portfolio/admin link to the served legal page; every other account opens a modal). Both are
    // read from the row, never from a list of names — a new portfolio account picks it up for free.
    let account_row: Option<(Uuid, bool, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT a.id, a.is_portfolio, r.fee_amount, r.destination_label \
           FROM rewards r JOIN accounts a ON a.id = r.account_id \
          WHERE r.id = $1",
    )
    .bind(reward_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    let (account_id, is_portfolio, fee_amount, destination_label) = match account_row {
        Some((aid, p, f, l)) => (Some(aid), p, f, l),
        None => (None, false, None, None),
    };
    // A reward's custom message stores a TOKEN (`{{terms}}` / `{{legal}}`), never a pasted copy:
    // the server resolves it here, at render time, for THIS reward's type.
    let custom_message = match delivery_body.filter(|s| !s.trim().is_empty()) {
        Some(b) => Some(
            resolve_legal_tokens(
                pool,
                account_id,
                (!reward_type.is_empty()).then_some(reward_type),
                &b,
            )
            .await,
        ),
        None => None,
    };
    let mut out = json!({
        "reward_type": reward_type,
        "custom_message": custom_message,
        "image_url": null,
        "is_portfolio": is_portfolio,
        "fee_amount": fee_amount.clone().filter(|s| !s.trim().is_empty()),
        "destination_label": destination_label.clone().filter(|s| !s.trim().is_empty()),
        "destinations": crate::rewards::reward_destinations(pool, reward_id).await,
        "terms": null,
        "faqs": [],
    });
    if has_image(pool, reward_id).await {
        out["image_url"] = json!(image_url(reward_id));
    }
    if !reward_type.is_empty() {
        // The ONE resolver: account default over the pre-populated sample (CEO rule, bus seq 6129).
        if let Some(t) = load_terms_for(pool, account_id, reward_type).await {
            let mut tj = t.to_json();
            // The exact fee number is THIS reward's own data (owner 2026-12-15) — the terms banner
            // shows the rule in words and this reward's number beside it.
            tj["fee_amount"] = json!(fee_amount
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_default());
            out["terms"] = tj;
        }
        // The FAQ list lives INSIDE the same banner and resolves through the same chain.
        out["faqs"] = json!(load_faqs_for(pool, account_id, reward_type).await);
    }
    // The account's SENDER IDENTITY (company name + logo) rides on the same surface: the
    // certificate / result page is one of the places it must appear (kanban t_86868d36). The terms
    // themselves already resolved through `load_terms_for` above (account default over sample).
    if let Some(aid) = account_id {
        if let Ok(idn) = crate::library::sender_identity_value(pool, aid).await {
            if let Some(name) = idn.get("brand_name").and_then(|v| v.as_str()) {
                if !name.trim().is_empty() {
                    out["sender_name"] = json!(name);
                }
            }
            if let Some(logo) = idn.get("logo_absolute_url").and_then(|v| v.as_str()) {
                if !logo.trim().is_empty() {
                    out["sender_logo_url"] = json!(logo);
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Console: list and edit the terms + FAQ
// ---------------------------------------------------------------------------

/// GET /api/v1/rewards/terms — every reward type's RESOLVED terms and FAQ, for the console editor.
/// Each entry carries the resolved text (`terms`), the pre-populated sample it fell back to
/// (`sample`), and which one won (`source`).
pub async fn list_terms(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> ApiResult<Json<Value>> {
    let account_id = claims.account_uuid()?;
    Ok(Json(
        json!({ "terms": legal_library(&state.db, account_id).await }),
    ))
}

/// The account's legal library, one entry per reward type: the resolved text, the sample it
/// falls back to, and which one won. Shared by `GET /rewards/terms` and `GET /api/v1/library/legal`.
pub async fn legal_library(pool: &sqlx::PgPool, account_id: Uuid) -> Vec<Value> {
    let mut terms = Vec::new();
    for ty in REWARD_TYPES {
        let sample = load_terms(pool, ty).await.unwrap_or_else(|| Terms {
            reward_type: ty.to_string(),
            is_active: true,
            ..Terms::default()
        });
        let has_default = load_account_default(pool, account_id, ty).await.is_some();
        let resolved = load_terms_for(pool, Some(account_id), ty)
            .await
            .unwrap_or_else(|| sample.clone());
        terms.push(json!({
            "terms": resolved.to_json(),
            "sample": sample.to_json(),
            "source": if has_default { "account" } else { "sample" },
            // The FAQ list sits INSIDE the same banner and resolves through the same chain:
            // the account default's own list wins, otherwise the pre-populated sample.
            "faqs": load_faqs_for(pool, Some(account_id), ty).await,
            "sample_faqs": load_faqs(pool, ty).await,
        }));
    }
    terms
}

#[derive(Deserialize, Default)]
pub struct FaqInput {
    pub question: String,
    pub answer: String,
}

#[derive(Deserialize, Default)]
pub struct TermsInput {
    pub title: Option<String>,
    pub short_block: Option<String>,
    pub fee_line: Option<String>,
    pub fee_amount: Option<String>,
    pub full_terms: Option<String>,
    pub acknowledgement: Option<String>,
    pub requires_acknowledgement: Option<bool>,
    pub is_active: Option<bool>,
    pub faqs: Option<Vec<FaqInput>>,
}

/// PUT /api/v1/rewards/terms/:type — the ONE writer for a reward type's terms + FAQ. Absent fields
/// keep their stored value; a present `faqs` list REPLACES the type's FAQ set. The terms write goes
/// to the ACCOUNT DEFAULT level of the legal library (`legal_defaults`), never to the shared
/// sample — the sample is the pre-populated fallback every other account still reads (CEO 6129).
pub async fn put_terms(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(reward_type): Path<String>,
    Json(body): Json<TermsInput>,
) -> ApiResult<Json<Value>> {
    let account_id = claims.account_uuid()?;
    let rt = reward_type.trim().to_string();
    if !REWARD_TYPES.contains(&rt.as_str()) {
        return Err(AppError::BadRequest(format!(
            "Unknown reward type '{rt}' — expected one of {}.",
            REWARD_TYPES.join(", ")
        )));
    }
    let v = save_terms_for(&state.db, account_id, &rt, &body).await?;
    Ok(Json(v))
}

/// Save ONE reward type's account default in the legal library (`legal_defaults`). THE write
/// both the Reward Terms & FAQ screen (`PUT /rewards/terms/:type`) and the Libraries → Legal
/// screen (`POST /api/v1/library/legal`) call, so the two doors can never disagree.
pub async fn save_terms_for(
    pool: &sqlx::PgPool,
    account_id: Uuid,
    rt: &str,
    body: &TermsInput,
) -> Result<Value, AppError> {
    // Resolve the CURRENT text (account default over sample) so a partial save never drops a field.
    let existing = load_terms_for(pool, Some(account_id), rt)
        .await
        .unwrap_or_else(|| Terms {
            reward_type: rt.to_string(),
            is_active: true,
            ..Terms::default()
        });
    let pick = |new: &Option<String>, old: String| -> String {
        new.as_ref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() || new.is_some())
            .unwrap_or(old)
    };
    let title = pick(&body.title, existing.title);
    let short_block = pick(&body.short_block, existing.short_block);
    let fee_line = pick(&body.fee_line, existing.fee_line);
    let full_terms = pick(&body.full_terms, existing.full_terms);
    let acknowledgement = pick(&body.acknowledgement, existing.acknowledgement);
    let requires_acknowledgement = body
        .requires_acknowledgement
        .unwrap_or(existing.requires_acknowledgement);
    let is_active = body.is_active.unwrap_or(existing.is_active);

    // The FAQ Q&A list lives INSIDE this same banner document (ONE banner per reward type, never
    // loose FAQ rows). A present `faqs` list replaces the ACCOUNT'S own list; an absent one keeps
    // whatever the account already stored (the sample keeps applying when it stored none). The
    // shared sample (`reward_terms.faqs`) is NEVER written from an account save — every other
    // account still reads it as the pre-populated fallback.
    let faqs_value: Option<Value> = match &body.faqs {
        Some(list) => {
            let cleaned: Vec<Value> = list
                .iter()
                .filter_map(|f| {
                    let q = f.question.trim();
                    let a = f.answer.trim();
                    if q.is_empty() && a.is_empty() {
                        None
                    } else {
                        Some(json!({ "question": q, "answer": a }))
                    }
                })
                .collect();
            Some(json!(cleaned))
        }
        None => load_account_default(pool, account_id, rt)
            .await
            .and_then(|v| v.get("faqs").cloned()),
    };

    let mut content = json!({
        "title": title,
        "short_block": short_block,
        "fee_line": fee_line,
        "full_terms": full_terms,
        "acknowledgement": acknowledgement,
        "requires_acknowledgement": requires_acknowledgement,
        "is_active": is_active,
    });
    if let Some(f) = faqs_value {
        content["faqs"] = f;
    }

    sqlx::query(
        "INSERT INTO legal_defaults (account_id, item_key, content, updated_at) \
         VALUES ($1, $2, $3, now()) \
         ON CONFLICT (account_id, item_key) DO UPDATE SET \
             content = EXCLUDED.content, updated_at = now()",
    )
    .bind(account_id)
    .bind(item_key(rt))
    .bind(content)
    .execute(pool)
    .await?;

    Ok(json!({ "ok": true, "reward_type": rt, "source": "account" }))
}

// ---------------------------------------------------------------------------
// Reward image: authenticated write, public read
// ---------------------------------------------------------------------------

/// POST /api/v1/rewards/:id/image — store a reward's image (authenticated, the caller's own bank).
pub async fn upload_reward_image(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    request: Request,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    let owned: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM rewards WHERE id = $1 AND account_id = $2")
            .bind(id)
            .bind(tid)
            .fetch_one(&state.db)
            .await?;
    if owned == 0 {
        return Err(AppError::NotFound(
            "Reward not found in your reward bank".into(),
        ));
    }
    let (content_type, bytes) =
        crate::image_store::read_request_image(&state, &headers, request).await?;
    sqlx::query(
        "INSERT INTO reward_images (reward_id, content_type, bytes, updated_at) \
         VALUES ($1,$2,$3,now()) \
         ON CONFLICT (reward_id) DO UPDATE SET \
             content_type = EXCLUDED.content_type, bytes = EXCLUDED.bytes, updated_at = now()",
    )
    .bind(id)
    .bind(&content_type)
    .bind(&bytes)
    .execute(&state.db)
    .await
    .map_err(|e| AppError::Internal(format!("DB error: {e}")))?;
    Ok(Json(
        json!({ "status": "ok", "image_url": image_url(id), "content_type": content_type }),
    ))
}

/// DELETE /api/v1/rewards/:id/image — remove a reward's image (authenticated).
pub async fn delete_reward_image(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    let tid = claims.account_uuid()?;
    let owned: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM rewards WHERE id = $1 AND account_id = $2")
            .bind(id)
            .bind(tid)
            .fetch_one(&state.db)
            .await?;
    if owned == 0 {
        return Err(AppError::NotFound(
            "Reward not found in your reward bank".into(),
        ));
    }
    let removed = sqlx::query("DELETE FROM reward_images WHERE reward_id = $1")
        .bind(id)
        .execute(&state.db)
        .await?
        .rows_affected();
    Ok(Json(json!({ "status": "ok", "removed": removed })))
}

/// GET /api/v1/rewards/:id/image — PUBLIC by design: a result page or an email `<img>` renders with
/// no credential. Only ever returns the bytes one account uploaded, keyed by an unguessable uuid.
pub async fn get_reward_image(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Response, AppError> {
    let row: Option<(String, Vec<u8>)> =
        sqlx::query_as("SELECT content_type, bytes FROM reward_images WHERE reward_id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| AppError::Internal(format!("DB error: {e}")))?;
    let (content_type, bytes) =
        row.ok_or_else(|| AppError::NotFound("No image for this reward".into()))?;
    crate::image_store::image_response(content_type, bytes)
}

// ---------------------------------------------------------------------------
// The public claim surface (result page → claim)
// ---------------------------------------------------------------------------

/// A delivery + reward joined for the claim surface. The code is an unguessable `RWD-XXXX` minted at
/// win time, so it is the credential: no account id is ever exposed.
async fn claim_row(
    state: &AppState,
    code: &str,
) -> Result<(sqlx::postgres::PgRow, Uuid), AppError> {
    let row = sqlx::query(
        "SELECT d.id, d.reward_id, d.code, d.status, d.recipient_email, d.workspace_id, \
                d.acknowledged_at, \
                d.activation_fee_opted, r.name AS reward_name, r.value_cents, r.kind, \
                r.delivery_body, r.account_id \
           FROM reward_deliveries d \
           JOIN rewards r ON r.id = d.reward_id \
          WHERE d.code = $1",
    )
    .bind(code.trim())
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("No such reward code".into()))?;
    let reward_id: Uuid = row.get("reward_id");
    Ok((row, reward_id))
}

/// GET /api/v1/rewards/claim/:code — the result page's data: image, custom message, terms, FAQ and
/// the acknowledgement the claimant must tick (vacation incentives only).
pub async fn get_claim(
    State(state): State<AppState>,
    Path(code): Path<String>,
) -> Result<Json<Value>, AppError> {
    let (row, reward_id) = claim_row(&state, &code).await?;
    let reward_name: String = row.get("reward_name");
    let delivery_body: Option<String> = row.get("delivery_body");
    let surface = reward_surface(&state.db, reward_id, &reward_name, delivery_body).await;
    let acknowledged_at: Option<chrono::DateTime<chrono::Utc>> = row.get("acknowledged_at");
    Ok(Json(json!({
        "code": row.get::<String, _>("code"),
        "reward_name": reward_name,
        "value_label": crate::rewards::money(row.get::<i32, _>("value_cents")),
        "status": row.get::<String, _>("status"),
        "acknowledged": acknowledged_at.is_some(),
        "activation_fee_opted": row.get::<bool, _>("activation_fee_opted"),
        "reward_type": surface.get("reward_type").cloned().unwrap_or(Value::Null),
        "custom_message": surface.get("custom_message").cloned().unwrap_or(Value::Null),
        "image_url": surface.get("image_url").cloned().unwrap_or(Value::Null),
        "is_portfolio": surface.get("is_portfolio").cloned().unwrap_or(json!(false)),
        "fee_amount": surface.get("fee_amount").cloned().unwrap_or(Value::Null),
        "destination_label": surface.get("destination_label").cloned().unwrap_or(Value::Null),
        "destinations": surface.get("destinations").cloned().unwrap_or_else(|| json!([])),
        "terms": surface.get("terms").cloned().unwrap_or(Value::Null),
        "faqs": surface.get("faqs").cloned().unwrap_or_else(|| json!([])),
    })))
}

#[derive(Deserialize)]
pub struct ClaimInput {
    #[serde(default)]
    pub acknowledged: bool,
    #[serde(default)]
    pub pay_activation_fee: bool,
    /// Travel incentives only: the destination the winner picked (one per voucher).
    #[serde(default)]
    pub destination_id: Option<String>,
}

/// POST /api/v1/rewards/claim/:code — accept the acknowledgement and (optionally) the activation-fee
/// opt-in. A reward type whose terms require acknowledgement refuses the claim until the tick is
/// given; everything else claims without one.
pub async fn post_claim(
    State(state): State<AppState>,
    Path(code): Path<String>,
    Json(body): Json<ClaimInput>,
) -> Result<Json<Value>, AppError> {
    let (row, reward_id) = claim_row(&state, &code).await?;
    let reward_name: String = row.get("reward_name");
    let account_id: Uuid = row.get("account_id");

    if let Some(rt) = reward_type_of(&reward_name) {
        // The ONE resolver, so an account default that flips the acknowledgement requirement is
        // honoured here exactly as on the result page (CEO rule, bus seq 6129).
        if let Some(t) = load_terms_for(&state.db, Some(account_id), rt).await {
            if t.requires_acknowledgement && !body.acknowledged {
                let sentence = if t.acknowledgement.trim().is_empty() {
                    "Please tick the acknowledgement before you claim this reward.".to_string()
                } else {
                    t.acknowledgement.clone()
                };
                return Err(AppError::BadRequest(sentence));
            }
        }
    }

    let id: Uuid = row.get("id");
    // Travel incentive: the winner's destination is recorded here (one per voucher). If the row is
    // parked awaiting a destination, recording it queues the row so the ONE worker sends it.
    let mut destination_sent: Option<bool> = None;
    if let Some(destination) = body
        .destination_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let is_travel = crate::rewards::marketing_boost::classify(&reward_name)
            == Some(crate::rewards::marketing_boost::CardType::Travel);
        if is_travel {
            let allowed: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM reward_travel_destinations \
                 WHERE reward_id = $1 AND destination_id = $2",
            )
            .bind(reward_id)
            .bind(destination)
            .fetch_one(&state.db)
            .await?;
            if allowed == 0 {
                return Err(AppError::BadRequest(
                    "That destination is not offered on this reward.".into(),
                ));
            }

            // Travel redemption cooldown (David 2026-12-28): a person may receive a travel
            // incentive ONCE per N months (the account's setting, default 12, 0 = no limit). Only
            // a successful (sent) earlier travel delivery to this email counts; the row being
            // claimed is excluded so its own repeat press is not refused against itself. Refused
            // here records nothing new — no destination, no queue, no send.
            let recipient_email: Option<String> = row.get("recipient_email");
            if let Some(email) = recipient_email
                .as_deref()
                .map(str::trim)
                .filter(|e| !e.is_empty())
            {
                let workspace_id: Uuid = row.get("workspace_id");
                let months: i32 = sqlx::query_scalar(
                    "SELECT travel_redemption_cooldown_months FROM workspaces WHERE id = $1",
                )
                .bind(workspace_id)
                .fetch_one(&state.db)
                .await?;
                if months > 0 {
                    if let Some(prior) = super::limits::prior_travel_incentive(
                        &state.db,
                        account_id,
                        email,
                        months,
                        Some(id),
                    )
                    .await?
                    {
                        return Err(AppError::BadRequest(
                            super::limits::travel_cooldown_message(prior, months),
                        ));
                    }
                }
            }

            let queued: Option<Uuid> = sqlx::query_scalar(
                "UPDATE reward_deliveries \
                    SET destination_id = $2, \
                        status = CASE WHEN status = 'awaiting_destination' THEN 'queued' ELSE status END, \
                        updated_at = now() \
                  WHERE id = $1 RETURNING id",
            )
            .bind(id)
            .bind(destination)
            .fetch_optional(&state.db)
            .await?;
            if queued.is_some() {
                destination_sent = Some(true);
                let _ = crate::rewards::delivery::claim_and_send(&state, id).await;
            }
        }
    }

    sqlx::query(
        "UPDATE reward_deliveries SET \
             acknowledged_at = COALESCE(acknowledged_at, now()), \
             activation_fee_opted = activation_fee_opted OR $2, \
             updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(body.pay_activation_fee)
    .execute(&state.db)
    .await?;

    let surface =
        reward_surface(&state.db, reward_id, &reward_name, row.get("delivery_body")).await;
    Ok(Json(json!({
        "claimed": true,
        "code": row.get::<String, _>("code"),
        "reward_name": reward_name,
        "acknowledged": true,
        "activation_fee_opted": body.pay_activation_fee,
        "destination_id": body.destination_id,
        "destination_sent": destination_sent,
        "terms": surface.get("terms").cloned().unwrap_or(Value::Null),
        "faqs": surface.get("faqs").cloned().unwrap_or_else(|| json!([])),
        "image_url": surface.get("image_url").cloned().unwrap_or(Value::Null),
        "message": "Your reward is claimed. The activation step opens on RedeemVacations / Dining Advantage as applicable.",
    })))
}

// ---------------------------------------------------------------------------
// The served legal page (portfolio/admin accounts link here; everyone else modals)
// ---------------------------------------------------------------------------

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// GET /legal — the reward terms as a served page. Rendered from the database, so an edit in the
/// console reaches this page with no deploy. `?type=` scopes it to one reward type; without it every
/// active type is listed. Portfolio and admin accounts point their result page's "Terms" link here;
/// every other account opens the same text in a modal instead (the text is identical — only the
/// presentation differs, keyed off `accounts.is_portfolio`).
pub async fn legal_page(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Html<String>, AppError> {
    // Resolve the requesting tenant from the Host so a tenant-host /legal reflects that account's
    // default, exactly like the result page does (CEO rule, bus seq 6129). On a platform host there
    // is no tenant, so the page falls through to the pre-populated sample.
    let host = crate::subdomains::request_host(&headers);
    let tenant = crate::subdomains::resolve_host(&state.db, &host)
        .await
        .ok()
        .flatten()
        .map(|ws| ws.tenant_id);

    let requested = params
        .get("type")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let types: Vec<String> = match requested {
        Some(t) if REWARD_TYPES.contains(&t.as_str()) => vec![t],
        _ => REWARD_TYPES.iter().map(|s| s.to_string()).collect(),
    };

    let mut sections = String::new();
    let mut any = false;
    for ty in &types {
        // The ONE resolver: this tenant's account default over the pre-populated sample.
        let Some(t) = load_terms_for(&state.db, tenant, ty).await else {
            continue;
        };
        if t.full_terms.trim().is_empty() && t.short_block.trim().is_empty() {
            continue;
        }
        any = true;
        let title = if t.title.trim().is_empty() {
            ty.replace('_', " ")
        } else {
            t.title.clone()
        };
        let faqs = load_faqs_for(&state.db, tenant, ty).await;
        let mut faq_html = String::new();
        for f in &faqs {
            let q = f.get("question").and_then(Value::as_str).unwrap_or("");
            let a = f.get("answer").and_then(Value::as_str).unwrap_or("");
            faq_html.push_str(&format!(
                "<div style=\"margin-top:14px\"><strong>{}</strong><br>{}</div>",
                esc_html(q),
                esc_html(a).replace('\n', "<br>")
            ));
        }
        sections.push_str(&format!(
            "<section style=\"margin-bottom:32px\"><h2 style=\"font-size:18px;margin:0 0 12px\">{}</h2>\
             <div style=\"white-space:pre-line;font-size:14px;line-height:1.6\">{}</div>{}</section>",
            esc_html(&title),
            esc_html(&t.full_terms),
            if faqs.is_empty() {
                String::new()
            } else {
                format!(
                    "<h3 style=\"font-size:15px;margin:18px 0 6px\">Frequently asked questions</h3>{}",
                    faq_html
                )
            }
        ));
    }

    if !any {
        return Ok(Html(
            "<!doctype html><html><body style=\"font-family:system-ui,sans-serif;max-width:720px;margin:40px auto;padding:0 20px\">\
             <p>Terms are being prepared.</p></body></html>"
                .to_string(),
        ));
    }

    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>Reward terms</title></head>\
         <body style=\"font-family:system-ui,sans-serif;max-width:720px;margin:40px auto;padding:0 20px;color:#0f172a\">\
         <h1 style=\"font-size:22px\">Reward terms</h1>{}</body></html>",
        sections
    );
    Ok(Html(html))
}
