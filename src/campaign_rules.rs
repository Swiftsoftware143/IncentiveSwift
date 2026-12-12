//! Campaign rules & eligibility — the official-rules surface a sweepstakes needs, per campaign.
//!
//! WHY (David 2026-12-02): the app shipped a static `rules.html` and nothing per campaign, so every
//! giveaway's rules lived outside the product. This module generates the rules FROM DATA the operator
//! edits, and enforces the one rule that must be mechanical: the minimum age. Nothing is hard coded —
//! the text, the prize, its value and the eligibility statement are all rows.
//!
//! FOUR DOORS: public rules page (rendered here), API (GET public / PUT operator), the console module
//! that edits it, and the inline guide sentence the console shows for the screen.

use crate::error::AppError;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::{Html, IntoResponse},
    Json,
};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

#[derive(serde::Deserialize)]
pub struct RulesBody {
    #[serde(default)]
    pub brand_name: String,
    #[serde(default)]
    pub prize_name: String,
    #[serde(default)]
    pub prize_value_cents: i64,
    #[serde(default)]
    pub eligibility_text: String,
    #[serde(default)]
    pub min_age: i32,
    #[serde(default)]
    pub no_purchase: bool,
    #[serde(default)]
    pub support_email: String,
}

/// The row, or the campaign's defaults (no age gate, no value). A campaign with no row still answers
/// the public page — an entrant must never hit a 404 where the rules should be.
async fn load(
    state: &AppState,
    slug: &str,
    tenant: Option<Uuid>,
) -> Result<(Uuid, String, RulesBody), AppError> {
    // A tenant host may only open ITS OWN campaign (kanban t_a3b25c31): a foreign slug answers the
    // same 404 as one that does not exist.
    let row = sqlx::query(
        "SELECT id, name FROM campaigns \
          WHERE slug = $1 AND status = 'active' \
            AND ($2::uuid IS NULL OR workspace_id = $2)",
    )
    .bind(slug)
    .bind(tenant)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Campaign not found".into()))?;
    let id: Uuid = row.get("id");
    let name: String = row.get("name");

    let r = sqlx::query("SELECT * FROM campaign_rules WHERE campaign_id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let body = r
        .map(|r| RulesBody {
            brand_name: r.get("brand_name"),
            prize_name: r.get("prize_name"),
            prize_value_cents: r.get("prize_value_cents"),
            eligibility_text: r.get("eligibility_text"),
            min_age: r.get("min_age"),
            no_purchase: r.get("no_purchase"),
            support_email: r.get("support_email"),
        })
        .unwrap_or(RulesBody {
            brand_name: String::new(),
            prize_name: String::new(),
            prize_value_cents: 0,
            eligibility_text: String::new(),
            min_age: 0,
            no_purchase: true,
            support_email: String::new(),
        });
    Ok((id, name, body))
}

fn money(cents: i64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

/// The rules as prose. Generated, never typed twice: the console shows the same fields this renders.
fn render_rules(campaign: &str, r: &RulesBody) -> String {
    let brand = if r.brand_name.trim().is_empty() {
        "the sponsor"
    } else {
        r.brand_name.trim()
    };
    let mut out = String::new();
    out.push_str(&format!("OFFICIAL RULES — {campaign}\n\n"));
    out.push_str(&format!("Sponsor: {brand}\n"));
    if !r.prize_name.trim().is_empty() {
        out.push_str(&format!(
            "Prize: {} (approximate retail value {})\n",
            r.prize_name.trim(),
            money(r.prize_value_cents)
        ));
    }
    if !r.eligibility_text.trim().is_empty() {
        out.push_str(&format!("Eligibility: {}\n", r.eligibility_text.trim()));
    }
    if r.min_age > 0 {
        out.push_str(&format!(
            "Entrants must be {} years of age or older.\n",
            r.min_age
        ));
    }
    if r.no_purchase {
        out.push_str(
            "NO PURCHASE NECESSARY. A purchase does not improve your chances of winning.\n",
        );
    }
    out.push_str(
        "Winners are selected from the entries received; the sponsor's decision is final.\n",
    );
    if !r.support_email.trim().is_empty() {
        out.push_str(&format!("Questions: {}\n", r.support_email.trim()));
    }
    out
}

/// GET /api/v1/campaigns/{slug}/rules — PUBLIC JSON (the console and any client read this).
pub async fn get_rules(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, AppError> {
    let tenant = tenant_scope(&state, &headers).await?;
    let (_, name, body) = load(&state, &slug, tenant).await?;
    let text = render_rules(&name, &body);
    Ok(Json(json!({
        "campaign": name,
        "rules": text,
        "min_age": body.min_age,
        "no_purchase": body.no_purchase,
        "prize_name": body.prize_name,
        "prize_value_cents": body.prize_value_cents,
        "guide": "These are the campaign's official rules, generated from the fields an operator fills in on the Rules screen — never typed twice."
    })))
}

/// GET /rules/{slug} — PUBLIC HTML page an entrant can open and a link can point at.
pub async fn rules_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, AppError> {
    let tenant = tenant_scope(&state, &headers).await?;
    let (cid, name, body) = load(&state, &slug, tenant).await?;
    // The badge's plan gate is the OWNING ACCOUNT's entitlement (fleet rule ARCHITECTURE 4.18).
    let account_id: Uuid = sqlx::query_scalar("SELECT account_id FROM campaigns WHERE id = $1")
        .bind(cid)
        .fetch_one(&state.db)
        .await?;
    let text = render_rules(&name, &body);
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>Official rules — {name}</title>\
         <style>body{{font:16px/1.6 system-ui,sans-serif;max-width:44rem;margin:2rem auto;padding:0 1rem;color:#1e293b}}\
         pre{{white-space:pre-wrap;font:inherit}}</style></head>\
         <body><pre>{escaped}</pre></body></html>"
    );
    // The customer's page carries their own (blank when they have none) icon — never ours — and the
    // powered-by badge, whose plan gate is derived per request.
    let html = html.replacen(
        "</head>",
        &format!("{}</head>", crate::public_badge::icon_tag(None)),
        1,
    );
    let show = crate::public_badge::shows_for(&state, account_id).await;
    let html = crate::public_badge::inject(&html, crate::public_badge::Surface::Rules, show);
    Ok(Html(html))
}

/// PUT /api/v1/campaigns/{slug}/rules — the operator's own row.
pub async fn put_rules(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
    Json(body): Json<RulesBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    if body.min_age < 0 || body.min_age > 120 {
        return Err(AppError::BadRequest(
            "The minimum age must be between 0 (no gate) and 120.".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO campaign_rules
           (campaign_id, brand_name, prize_name, prize_value_cents, eligibility_text, min_age, no_purchase, support_email, updated_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8, now())
         ON CONFLICT (campaign_id) DO UPDATE SET
           brand_name = excluded.brand_name, prize_name = excluded.prize_name,
           prize_value_cents = excluded.prize_value_cents, eligibility_text = excluded.eligibility_text,
           min_age = excluded.min_age, no_purchase = excluded.no_purchase,
           support_email = excluded.support_email, updated_at = now()",
    )
    .bind(campaign.id)
    .bind(body.brand_name.trim())
    .bind(body.prize_name.trim())
    .bind(body.prize_value_cents.max(0))
    .bind(body.eligibility_text.trim())
    .bind(body.min_age)
    .bind(body.no_purchase)
    .bind(body.support_email.trim())
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "saved": true, "min_age": body.min_age })))
}

/// ENFORCE the age gate at a capture door. `confirmed` is what the entrant ticked.
///
/// A campaign with `min_age = 0` has no gate. A campaign WITH a gate refuses an entry that does not
/// state the entrant is old enough — the message names the age, because "not eligible" alone is a
/// dead end for a person who simply mis-tapped.
pub async fn enforce_age_gate(
    state: &AppState,
    campaign_id: Uuid,
    confirmed: bool,
    _headers: &HeaderMap,
) -> Result<(), AppError> {
    let min_age: Option<i32> =
        sqlx::query_scalar("SELECT min_age FROM campaign_rules WHERE campaign_id = $1")
            .bind(campaign_id)
            .fetch_optional(&state.db)
            .await?
            .flatten();
    match min_age {
        Some(age) if age > 0 && !confirmed => Err(AppError::BadRequest(format!(
            "You must confirm you are {age} or older to enter."
        ))),
        _ => Ok(()),
    }
}

/// The tenant a request's own Host names, for the public rules arms (kanban t_a3b25c31).
async fn tenant_scope(state: &AppState, headers: &HeaderMap) -> Result<Option<Uuid>, AppError> {
    let host = crate::subdomains::request_host(headers);
    Ok(crate::subdomains::resolve_host(&state.db, &host)
        .await?
        .map(|t| t.workspace_id))
}
