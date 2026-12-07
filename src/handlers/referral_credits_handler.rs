//! `referral_credits_handler` — the console face of David's 2026-12-07 decision:
//! **a referral is credited only on a verified purchase.**
//!
//! Every route is scoped to a campaign the CALLER owns (`campaign_for_caller`), so a tenant can never
//! read or edit another workspace's credits. The rules live in `crate::referral_vesting`; this module
//! only validates input, scopes the read, and shapes the sentence an operator reads.
//!
//! The four routes:
//!   GET  /api/v1/campaigns/{ident}/referral-credits            — the list + the trigger picker
//!   PUT  /api/v1/campaigns/{ident}/referral-credits/settings   — choose when credit vests
//!   POST /api/v1/campaigns/{ident}/referral-credits/manual-sale — operator records a sale (money in)
//!   POST /api/v1/campaigns/{ident}/referral-credits/reverse    — operator records a refund/void
//!
//! A client-side "I bought it" call does not exist on purpose: only the signed payment webhook and an
//! authenticated operator action can emit a verified purchase.

use crate::error::AppError;
use crate::referral_engine;
use crate::referral_vesting::{self, TRIGGER_PURCHASE, TRIGGER_SIGNUP};
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

fn day(t: Option<DateTime<Utc>>) -> String {
    t.map(|d| d.format("%b %-d, %Y").to_string())
        .unwrap_or_else(|| "an unknown date".to_string())
}

/// The one sentence each row carries. The console renders THIS text, so a new state cannot reach an
/// operator as a raw token, and "pending" always says WHY and SINCE WHEN (David's acceptance 5).
fn sentence(
    status: &str,
    kind: &str,
    trigger: &str,
    signup_at: Option<DateTime<Utc>>,
    vested_at: Option<DateTime<Utc>>,
    purchase_id: Option<&str>,
    detail: &str,
) -> String {
    match (kind, status) {
        ("debit", _) => format!("Reversal — the payment was refunded or voided. {detail}"),
        (_, "pending") => format!("Waiting for a verified purchase since {}", day(signup_at)),
        (_, "vested") if trigger == TRIGGER_SIGNUP => {
            format!("Credited on signup ({})", day(vested_at))
        }
        (_, "vested") => format!(
            "Credited on a verified purchase ({}) on {}",
            purchase_id.unwrap_or("no purchase id"),
            day(vested_at)
        ),
        (_, "reversed") => format!(
            "Reversed — the payment behind this credit was refunded or voided ({})",
            day(vested_at)
        ),
        _ => detail.to_string(),
    }
}

/// GET /api/v1/campaigns/{ident}/referral-credits
pub async fn get_credits(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let camp = referral_engine::load_campaign(&state.db, campaign.id).await?;
    let trigger = referral_engine::vesting_trigger(&camp.config);

    let rows = sqlx::query(
        "SELECT rc.id, rc.status, rc.kind, rc.trigger, rc.points, rc.referee_points, \
                rc.referred_email, rc.referred_contact_id, rc.purchase_id, rc.purchase_source, \
                rc.amount_cents, rc.currency, rc.detail, rc.created_at, rc.vested_at, \
                rc.reversed_at, cr.created_at AS signup_at, \
                COALESCE(NULLIF(trim(c.first_name), ''), '') AS first_name, \
                COALESCE(NULLIF(trim(c.last_name), ''), '') AS last_name, \
                cr.referee_email AS signup_email \
         FROM referral_credits rc \
         LEFT JOIN campaign_referrals cr ON cr.id = rc.referral_id \
         LEFT JOIN contacts c ON c.id = rc.referred_contact_id \
         WHERE rc.campaign_id = $1 \
         ORDER BY rc.created_at DESC LIMIT 200",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;

    let mut credits = Vec::with_capacity(rows.len());
    let mut pending = 0i64;
    let mut vested = 0i64;
    let mut reversed = 0i64;
    for r in rows {
        let status: String = r.get("status");
        let kind: String = r.get("kind");
        match status.as_str() {
            "pending" => pending += 1,
            "vested" => vested += 1,
            "reversed" => reversed += 1,
            _ => {}
        }
        // Both columns are NULLABLE with live NULLs: decode as Option, never as String (a NULL row
        // would panic the whole API process in a panic=abort binary — gate rule 5).
        let first = r.get::<Option<String>, _>("first_name").unwrap_or_default();
        let last = r.get::<Option<String>, _>("last_name").unwrap_or_default();
        let name = match (first.trim().is_empty(), last.trim().is_empty()) {
            (true, _) => None,
            (false, true) => Some(first.clone()),
            (false, false) => Some(format!("{first} {}", last.chars().next().unwrap_or(' '))),
        };
        let email_key: String = r.get("referred_email");
        let email: Option<String> = r
            .get::<Option<String>, _>("signup_email")
            .filter(|e| !e.trim().is_empty())
            .or_else(|| {
                if email_key.contains('@') {
                    Some(email_key.clone())
                } else {
                    None
                }
            });
        let detail: String = r.get("detail");
        let purchase_id: Option<String> = r.get("purchase_id");
        let signup_at: Option<DateTime<Utc>> = r.get("signup_at");
        let vested_at: Option<DateTime<Utc>> = r.get("vested_at");
        let row_trigger: String = r.get("trigger");
        credits.push(json!({
            "id": r.get::<Uuid, _>("id"),
            "status": status,
            "kind": kind,
            "trigger": row_trigger,
            "friend": name.unwrap_or_else(|| "A friend without a name on file".to_string()),
            "email": email,
            "points": r.get::<i32, _>("points"),
            "referee_points": r.get::<i32, _>("referee_points"),
            "purchase_id": purchase_id,
            "purchase_source": r.get::<String, _>("purchase_source"),
            "amount_cents": r.get::<Option<i64>, _>("amount_cents"),
            "currency": r.get::<String, _>("currency"),
            "sentence": sentence(&status, &kind, &row_trigger, signup_at, vested_at, purchase_id.as_deref(), &detail),
            "signup_at": signup_at,
            "vested_at": vested_at,
            "reversed_at": r.get::<Option<DateTime<Utc>>, _>("reversed_at"),
            "detail": detail,
        }));
    }

    Ok(Json(json!({
        "campaign_slug": campaign.slug,
        "trigger": trigger,
        "trigger_label": referral_vesting::trigger_label(trigger),
        "trigger_options": [
            {
                "value": TRIGGER_PURCHASE,
                "label": "Credit after a verified purchase",
                "detail": "Recommended. A signup earns nothing; the credit lands when the payment path records a real payment for the friend.",
            },
            {
                "value": TRIGGER_SIGNUP,
                "label": "Credit as soon as they sign up",
                "detail": "Faster, riskier: a referral pays on arrival, before any money changes hands.",
            }
        ],
        "counts": { "pending": pending, "vested": vested, "reversed": reversed, "total": credits.len() },
        "credits": credits,
        "guide": "A referral earns its credit only when the payment path records a verified purchase \
                  for the friend — a signed provider delivery, or a sale you record here. Until then \
                  the referral waits, and this list says since when. A refund puts it back to waiting \
                  (or records a debt if the points were already spent).",
    })))
}

#[derive(Debug, Deserialize)]
pub struct SettingsBody {
    pub trigger: String,
}

/// PUT /api/v1/campaigns/{ident}/referral-credits/settings
pub async fn put_settings(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
    Json(body): Json<SettingsBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let trigger = body.trigger.trim().to_lowercase();
    if trigger != TRIGGER_PURCHASE && trigger != TRIGGER_SIGNUP {
        return Err(AppError::BadRequest(
            "Choose one of two modes: 'verified_purchase' (credit after a verified purchase) or \
             'signup' (credit as soon as they sign up)."
                .to_string(),
        ));
    }
    sqlx::query(
        "UPDATE campaigns SET config = jsonb_set(COALESCE(config, '{}'::jsonb), \
                '{referral_vesting_trigger}', to_jsonb($2::text), true) WHERE id = $1",
    )
    .bind(campaign.id)
    .bind(&trigger)
    .execute(&state.db)
    .await?;

    Ok(Json(json!({
        "campaign_slug": campaign.slug,
        "trigger": trigger,
        "trigger_label": referral_vesting::trigger_label(&trigger),
        "saved": true,
        "note": "The mode applies from now on. Credits already vested keep the mode that was in force \
                 when they vested, so changing this never rewrites history.",
    })))
}

#[derive(Debug, Deserialize)]
pub struct ManualSaleBody {
    pub buyer_email: String,
    #[serde(default)]
    pub amount_cents: Option<i64>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub purchase_id: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// POST /api/v1/campaigns/{ident}/referral-credits/manual-sale
///
/// The operator door for a sale that happened off-platform ("a human recorded the money"). It is the
/// same event the signed webhook writes, through the same `record` gate, so the idempotency and the
/// reversal behave identically.
pub async fn manual_sale(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
    Json(body): Json<ManualSaleBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let email = body.buyer_email.trim().to_lowercase();
    if email.is_empty() || !email.contains('@') {
        return Err(AppError::BadRequest(
            "A recorded sale needs the buyer's email address — that is what matches the friend to \
             the referral waiting for them."
                .to_string(),
        ));
    }
    if let Some(amount) = body.amount_cents {
        if amount < 0 {
            return Err(AppError::BadRequest(
                "The amount cannot be negative. To take money back, record a refund of the credit \
                 instead."
                    .to_string(),
            ));
        }
    }
    let purchase_id = body
        .purchase_id
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("manual-{}", Uuid::new_v4()));

    let result = referral_vesting::record(
        &state,
        referral_vesting::Purchase {
            account_id: campaign.account_id,
            source: "operator",
            kind: "purchase",
            purchase_id: &purchase_id,
            buyer_email: &email,
            amount_cents: body.amount_cents,
            currency: body.currency.as_deref().unwrap_or(""),
            detail: body.note.as_deref().unwrap_or("recorded by an operator"),
        },
    )
    .await?;

    Ok(Json(json!({
        "campaign_slug": campaign.slug,
        "purchase_id": purchase_id,
        "result": result,
    })))
}

#[derive(Debug, Deserialize)]
pub struct ReverseBody {
    pub credit_id: Uuid,
    #[serde(default)]
    pub note: Option<String>,
}

/// POST /api/v1/campaigns/{ident}/referral-credits/reverse
pub async fn reverse_credit(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
    Json(body): Json<ReverseBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let row = sqlx::query(
        "SELECT id, status, purchase_id, purchase_source FROM referral_credits \
         WHERE id = $1 AND account_id = $2 AND campaign_id = $3",
    )
    .bind(body.credit_id)
    .bind(campaign.account_id)
    .bind(campaign.id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("That credit is not on this campaign.".to_string()))?;

    let status: String = row.get("status");
    if status != "vested" {
        return Err(AppError::BadRequest(format!(
            "This credit is '{status}', not vested — there is nothing to reverse. Only a credit paid \
             on a verified purchase can be reversed."
        )));
    }
    let purchase_id: String = row.get::<Option<String>, _>("purchase_id").ok_or_else(|| {
        AppError::BadRequest(
            "This credit carries no purchase id, so it cannot be tied to a payment to reverse."
                .to_string(),
        )
    })?;
    let source: String = row.get("purchase_source");

    let result = referral_vesting::record(
        &state,
        referral_vesting::Purchase {
            account_id: campaign.account_id,
            source: if source.is_empty() {
                "operator"
            } else {
                &source
            },
            kind: "refund",
            purchase_id: &purchase_id,
            buyer_email: "",
            amount_cents: None,
            currency: "",
            detail: body
                .note
                .as_deref()
                .unwrap_or("an operator recorded a refund"),
        },
    )
    .await?;

    Ok(Json(json!({
        "campaign_slug": campaign.slug,
        "purchase_id": purchase_id,
        "result": result,
    })))
}
