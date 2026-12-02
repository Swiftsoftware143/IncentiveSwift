//! Per-campaign email templates — the six lifecycle emails every campaign carries, pre-filled to
//! fit the mechanic the tenant chose, and editable by that tenant.
//!
//! WHY (David, 2026-12-02): "every time a tenant creates a viral campaign the email campaign should
//! automatically prepopulate with the right templates that the tenant can edit" and "each template is
//! going to be different depending on the type of campaign". `campaign_email_templates` existed since
//! 2026-10-17 with a `trigger_event` column and NO writer and NO reader — this module is both.
//!
//! SHAPE
//!   * Six triggers, the PerkZilla lifecycle: entry, referral milestone, midpoint, last chance,
//!     winner, wrap-up. A tenant sees all six on day one and edits copy; they are never empty.
//!   * Copy is chosen by MECHANIC FAMILY, because a spin-wheel winner mail and a quiz result mail are
//!     not the same sentence: prize mechanics ("your spin"), scored mechanics ("your score"), polls
//!     ("your vote"), loyalty ("your points").
//!   * Sending: the campaign clock (and, next, the entry door) renders THIS row and queues it as the
//!     generic `campaign_custom` template, so a tenant's edit is what actually leaves the building.

use crate::error::AppError;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub const T_ENTRY: &str = "entry_confirmation";
pub const T_REFERRAL: &str = "referral_milestone";
pub const T_MIDPOINT: &str = "midpoint_boost";
pub const T_LAST_CHANCE: &str = "last_chance";
pub const T_WINNER: &str = "winner_notification";
pub const T_WRAP_UP: &str = "wrap_up";

/// Which sentence family a mechanic belongs to.
#[derive(Clone, Copy, PartialEq)]
enum Family {
    Prize,  // spin, scratch, mystery, raffle — the entrant wins or doesn't
    Scored, // quiz, score reveal, personality, calculator, long-form — the entrant has a result
    Vote,   // poll — the entrant's vote counted
    Points, // loyalty, b2b loyalty — the entrant accrues points
}

fn family(campaign_type: &str) -> Family {
    match campaign_type {
        "spin_wheel" | "scratch_card" | "mystery" | "raffle" | "countdown" => Family::Prize,
        "poll" => Family::Vote,
        "loyalty" | "b2b_loyalty" => Family::Points,
        _ => Family::Scored,
    }
}

/// The noun for "what you did", used in the confirmation and the share ask.
fn act_noun(f: Family) -> &'static str {
    match f {
        Family::Prize => "entry",
        Family::Scored => "result",
        Family::Vote => "vote",
        Family::Points => "points",
    }
}

/// The six rows a new campaign is seeded with, read from `campaign_email_defaults`.
///
/// NOTHING IS HARD CODED (David 2026-12-02): the copy lives in the database so a platform admin can
/// change a sentence without a build. A family with no rows seeds nothing and says so in the log —
/// louder than silently mailing generic text nobody chose.
pub async fn defaults_from_db(
    pool: &PgPool,
    campaign_type: &str,
) -> Result<Vec<(String, String, String, String)>, AppError> {
    let fam = match family(campaign_type) {
        Family::Prize => "prize",
        Family::Scored => "scored",
        Family::Vote => "vote",
        Family::Points => "points",
    };
    let rows = sqlx::query(
        "SELECT trigger_event, name, subject_template, body_template
         FROM campaign_email_defaults WHERE family = $1 AND is_active = true
         ORDER BY trigger_event",
    )
    .bind(fam)
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        tracing::warn!(
            family = fam,
            "campaign email defaults missing for this family"
        );
    }
    Ok(rows
        .iter()
        .map(|r| {
            (
                r.get::<String, _>("trigger_event"),
                r.get::<String, _>("name"),
                r.get::<String, _>("subject_template"),
                r.get::<String, _>("body_template"),
            )
        })
        .collect())
}

/// Seed the six rows for a campaign. Idempotent: an existing trigger is never overwritten, so a
/// tenant's edit survives a re-run (and a re-run is how a campaign created before this module gets
/// its templates).
pub async fn seed_defaults(
    pool: &PgPool,
    campaign_id: Uuid,
    campaign_type: &str,
) -> Result<usize, AppError> {
    let mut inserted = 0usize;
    for (trigger, name, subject, body) in defaults_from_db(pool, campaign_type).await? {
        let done = sqlx::query(
            "INSERT INTO campaign_email_templates (id, campaign_id, name, trigger_event, subject_template, body_template, from_name, is_active, created_at, updated_at)
             SELECT gen_random_uuid(), $1, $2, $3, $4, $5, '', true, now(), now()
             WHERE NOT EXISTS (SELECT 1 FROM campaign_email_templates WHERE campaign_id = $1 AND trigger_event = $3)",
        )
        .bind(campaign_id)
        .bind(name)
        .bind(trigger)
        .bind(subject)
        .bind(body)
        .execute(pool)
        .await?;
        inserted += done.rows_affected() as usize;
    }
    Ok(inserted)
}

/// The campaign's own row for a trigger, if the tenant kept it.
pub async fn resolve(
    pool: &PgPool,
    campaign_id: Uuid,
    trigger: &str,
) -> Result<Option<(String, String, String)>, AppError> {
    let row = sqlx::query(
        "SELECT subject_template, body_template, from_name FROM campaign_email_templates
         WHERE campaign_id = $1 AND trigger_event = $2 AND is_active = true
         ORDER BY created_at LIMIT 1",
    )
    .bind(campaign_id)
    .bind(trigger)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| {
        (
            r.get::<String, _>("subject_template"),
            r.get::<String, _>("body_template"),
            r.get::<Option<String>, _>("from_name").unwrap_or_default(),
        )
    }))
}

/// Fill `{{name}}` placeholders. Unknown placeholders are left untouched so the send path's own
/// `warn_unsubstituted` still names them instead of mailing an empty string.
pub fn render(text: &str, vars: &Value) -> String {
    let mut out = text.to_string();
    if let Some(obj) = vars.as_object() {
        for (k, v) in obj {
            let needle = format!("{{{{{}}}}}", k);
            if out.contains(&needle) {
                let replacement = match v {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                out = out.replace(&needle, &replacement);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Operator surface
// ---------------------------------------------------------------------------

/// GET /api/v1/campaigns/:slug/emails
pub async fn list_campaign_emails(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    user: crate::security::auth::AuthenticatedUser,
    axum::extract::Path(slug): axum::extract::Path<String>,
) -> Result<axum::Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    // A campaign created before this module (or one whose rows were deleted) gets its six rows the
    // first time the operator opens the panel — the panel is never empty and never lies.
    seed_defaults(&state.db, campaign.id, &campaign.r#type).await?;
    let rows = sqlx::query(
        "SELECT id, name, trigger_event, subject_template, body_template, from_name, is_active
         FROM campaign_email_templates WHERE campaign_id = $1 ORDER BY name",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    let emails: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "name": r.get::<String, _>("name"),
                "trigger_event": r.get::<String, _>("trigger_event"),
                "subject": r.get::<String, _>("subject_template"),
                "body": r.get::<String, _>("body_template"),
                "from_name": r.get::<Option<String>, _>("from_name").unwrap_or_default(),
                "is_active": r.get::<bool, _>("is_active"),
            })
        })
        .collect();
    Ok(axum::Json(
        json!({ "campaign": campaign.slug, "templates": emails }),
    ))
}

#[derive(serde::Deserialize)]
pub struct UpdateCampaignEmailBody {
    pub subject: Option<String>,
    pub body: Option<String>,
    pub from_name: Option<String>,
    pub is_active: Option<bool>,
}

/// PUT /api/v1/campaigns/:slug/emails/:id
pub async fn update_campaign_email(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    user: crate::security::auth::AuthenticatedUser,
    axum::extract::Path((slug, id)): axum::extract::Path<(String, String)>,
    axum::Json(body): axum::Json<UpdateCampaignEmailBody>,
) -> Result<axum::Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let id =
        Uuid::parse_str(&id).map_err(|_| AppError::BadRequest("Invalid template id".into()))?;
    let updated = sqlx::query(
        "UPDATE campaign_email_templates SET
            subject_template = COALESCE($3, subject_template),
            body_template    = COALESCE($4, body_template),
            from_name        = COALESCE($5, from_name),
            is_active        = COALESCE($6, is_active),
            updated_at       = now()
         WHERE id = $1 AND campaign_id = $2",
    )
    .bind(id)
    .bind(campaign.id)
    .bind(body.subject)
    .bind(body.body)
    .bind(body.from_name)
    .bind(body.is_active)
    .execute(&state.db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::NotFound(
            "No such template on this campaign".into(),
        ));
    }
    Ok(axum::Json(json!({ "saved": true })))
}

// ---------------------------------------------------------------------------
// Shared defaults (platform admin) — the copy every NEW campaign is seeded from.
// ---------------------------------------------------------------------------

fn require_platform_admin(user: &crate::security::auth::AuthenticatedUser) -> Result<(), AppError> {
    match user.role.as_str() {
        "admin" | "super_admin" | "owner" => Ok(()),
        _ => Err(AppError::Forbidden(
            "Only an administrator can edit the shared email defaults.".to_string(),
        )),
    }
}

/// GET /api/v1/admin/campaign-email-defaults
pub async fn list_defaults(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    user: crate::security::auth::AuthenticatedUser,
) -> Result<axum::Json<Value>, AppError> {
    require_platform_admin(&user)?;
    let rows = sqlx::query(
        "SELECT family, trigger_event, name, subject_template, body_template, is_active
         FROM campaign_email_defaults ORDER BY family, trigger_event",
    )
    .fetch_all(&state.db)
    .await?;
    let out: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "family": r.get::<String, _>("family"),
                "trigger_event": r.get::<String, _>("trigger_event"),
                "name": r.get::<String, _>("name"),
                "subject": r.get::<String, _>("subject_template"),
                "body": r.get::<String, _>("body_template"),
                "is_active": r.get::<bool, _>("is_active"),
            })
        })
        .collect();
    Ok(axum::Json(json!({ "defaults": out })))
}

#[derive(serde::Deserialize)]
pub struct UpdateDefaultBody {
    pub subject: Option<String>,
    pub body: Option<String>,
    pub is_active: Option<bool>,
}

/// PUT /api/v1/admin/campaign-email-defaults/:family/:trigger
pub async fn update_default(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    user: crate::security::auth::AuthenticatedUser,
    axum::extract::Path((fam, trigger)): axum::extract::Path<(String, String)>,
    axum::Json(body): axum::Json<UpdateDefaultBody>,
) -> Result<axum::Json<Value>, AppError> {
    require_platform_admin(&user)?;
    let done = sqlx::query(
        "UPDATE campaign_email_defaults SET
            subject_template = COALESCE($3, subject_template),
            body_template    = COALESCE($4, body_template),
            is_active        = COALESCE($5, is_active),
            updated_at       = now()
         WHERE family = $1 AND trigger_event = $2",
    )
    .bind(&fam)
    .bind(&trigger)
    .bind(body.subject)
    .bind(body.body)
    .bind(body.is_active)
    .execute(&state.db)
    .await?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound("No such default".into()));
    }
    Ok(axum::Json(json!({ "saved": true })))
}
