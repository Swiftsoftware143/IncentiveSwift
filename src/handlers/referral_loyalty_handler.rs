//! `referral_loyalty_handler` — the console/API faces of David's 2026-12-02 list, items 1–3
//! (kanban t_9fb638ee).
//!
//! Every route here is scoped to a campaign the CALLER owns (`campaign_for_caller`), so a tenant
//! cannot read or edit another tenant's ladder, flags, standings or badges. The one public route
//! (`public_leaderboard`) is a deliberate, name-shortened projection of standings for the embeddable
//! widget, and it never carries an address or a contact id.
//!
//! The rules themselves live in `crate::referral_engine`; this module only validates input, scopes
//! the read and shapes the answer. Nothing here moves money.

use crate::error::AppError;
use crate::referral_engine::{self, RULE_KINDS};
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

const MAX_POINTS: i32 = 1_000_000;

fn campaign_id_of(user: &AuthenticatedUser) -> Result<Uuid, AppError> {
    Uuid::parse_str(&user.account_id).map_err(|_| AppError::BadRequest("Invalid account ID".into()))
}

// ── The referral ladder ────────────────────────────────────────────────────────────────────────

/// GET /api/v1/campaigns/{ident}/referral-ladder
pub async fn get_ladder(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let _ =
        referral_engine::ensure_default_badges(&state.db, campaign.account_id, campaign.id).await;
    let camp = referral_engine::load_campaign(&state.db, campaign.id).await?;
    let ladder = referral_engine::load_ladder(&state.db, &camp).await;

    let counts = sqlx::query(
        "SELECT COUNT(*) AS total, COUNT(*) FILTER (WHERE converted) AS converted, \
                COUNT(*) FILTER (WHERE fraud_status = 'flagged') AS flagged \
         FROM campaign_referrals WHERE campaign_id = $1",
    )
    .bind(campaign.id)
    .fetch_one(&state.db)
    .await?;

    let paid = sqlx::query(
        "SELECT COALESCE(SUM(points) FILTER (WHERE side = 'referrer'), 0) AS referrer_points, \
                COALESCE(SUM(points) FILTER (WHERE side = 'referee'), 0) AS referee_points, \
                COALESCE(SUM(points) FILTER (WHERE side = 'milestone'), 0) AS milestone_points \
         FROM referral_reward_log WHERE campaign_id = $1",
    )
    .bind(campaign.id)
    .fetch_one(&state.db)
    .await?;

    let recent = sqlx::query(
        "SELECT side, points, detail, created_at FROM referral_reward_log \
         WHERE campaign_id = $1 ORDER BY created_at DESC LIMIT 10",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(json!({
        "campaign_slug": campaign.slug,
        "linked": camp.loyalty_program_id.is_some(),
        "ladder": {
            "referrer_points": ladder.referrer_points,
            "referee_points": ladder.referee_points,
            "milestone_count": ladder.milestone_count,
            "milestone_bonus": ladder.milestone_bonus,
            "velocity_per_hour": ladder.velocity_per_hour,
            "block_same_ip": ladder.block_same_ip,
        },
        "referrals": {
            "total": counts.get::<i64, _>("total"),
            "converted": counts.get::<i64, _>("converted"),
            "flagged": counts.get::<i64, _>("flagged"),
        },
        "paid": {
            "referrer_points": paid.get::<i64, _>("referrer_points"),
            "referee_points": paid.get::<i64, _>("referee_points"),
            "milestone_points": paid.get::<i64, _>("milestone_points"),
        },
        "recent_rewards": recent.into_iter().map(|r| json!({
            "side": r.get::<String, _>("side"),
            "points": r.get::<i32, _>("points"),
            "detail": r.get::<String, _>("detail"),
            "at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
        })).collect::<Vec<_>>(),
        "guide": "A referral pays twice: the person who shared the link and the friend who joined. \
                  A milestone bonus lands every N joined friends, and the abuse rules refuse a \
                  reward that comes from the same person or the same address.",
    })))
}

#[derive(Debug, Deserialize)]
pub struct LadderBody {
    pub referrer_points: i32,
    pub referee_points: i32,
    #[serde(default)]
    pub milestone_count: i32,
    #[serde(default)]
    pub milestone_bonus: i32,
    #[serde(default = "default_velocity")]
    pub velocity_per_hour: i32,
    #[serde(default = "default_true")]
    pub block_same_ip: bool,
}

fn default_velocity() -> i32 {
    30
}
fn default_true() -> bool {
    true
}

/// PUT /api/v1/campaigns/{ident}/referral-ladder
pub async fn put_ladder(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
    Json(body): Json<LadderBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    // The programme is resolved by `load_campaign`, which knows all three link shapes. Reading only
    // `campaigns.loyalty_program_id` here refused every campaign whose programme the console had
    // created (those carry no forward pointer at all).
    let camp = referral_engine::load_campaign(&state.db, campaign.id).await?;
    let Some(program_id) = camp.loyalty_program_id else {
        return Err(AppError::BadRequest(
            "This campaign has no loyalty programme linked, so there is no member balance to pay \
             referral points into. Link one in the Loyalty programme card first."
                .to_string(),
        ));
    };
    if !(0..=MAX_POINTS).contains(&body.referrer_points)
        || !(0..=MAX_POINTS).contains(&body.referee_points)
        || !(0..=MAX_POINTS).contains(&body.milestone_bonus)
    {
        return Err(AppError::BadRequest(
            "Referral points must be between 0 and 1000000.".to_string(),
        ));
    }
    if body.milestone_count < 0 || body.milestone_count > 1_000 {
        return Err(AppError::BadRequest(
            "The milestone every-N must be between 0 and 1000 (0 turns it off).".to_string(),
        ));
    }
    if body.velocity_per_hour < 1 || body.velocity_per_hour > 10_000 {
        return Err(AppError::BadRequest(
            "The hourly referral ceiling must be between 1 and 10000.".to_string(),
        ));
    }

    sqlx::query(
        "UPDATE loyalty_programs SET referral_points = $2, referral_referee_points = $3, \
                referral_milestone_count = $4, referral_milestone_bonus = $5, \
                referral_velocity_per_hour = $6, referral_block_same_ip = $7 \
         WHERE id = $1 AND account_id = $8",
    )
    .bind(program_id)
    .bind(body.referrer_points)
    .bind(body.referee_points)
    .bind(body.milestone_count)
    .bind(body.milestone_bonus)
    .bind(body.velocity_per_hour)
    .bind(body.block_same_ip)
    .bind(campaign_id_of(&user)?)
    .execute(&state.db)
    .await?;

    // Re-read and answer with what the server now holds, not what was sent.
    get_ladder(State(state), Path(ident), user).await
}

// ── Fraud flags: the record of a refused reward ────────────────────────────────────────────────

/// GET /api/v1/campaigns/{ident}/referral-fraud
pub async fn list_fraud(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let rows = sqlx::query(
        "SELECT id, reason, detail, ip, referee_email, status, created_at, cleared_at, \
                cleared_by, cleared_via, clear_note \
         FROM referral_fraud_flags WHERE campaign_id = $1 ORDER BY created_at DESC LIMIT 100",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    let open = rows
        .iter()
        .filter(|r| r.get::<String, _>("status") == "open")
        .count();
    Ok(Json(json!({
        "campaign_slug": campaign.slug,
        "open": open,
        "flags": rows.into_iter().map(|r| {
            let reason = r.get::<String, _>("reason");
            json!({
                "id": r.get::<Uuid, _>("id"),
                "reason": reason,
                // The sentence the operator reads. The vocabulary itself is the engine's; the
                // screen never invents a label for a rule it does not know.
                "reason_label": referral_engine::reason_label(&reason),
                "detail": r.get::<String, _>("detail"),
                "ip": r.get::<Option<String>, _>("ip"),
                "referee_email": r.get::<Option<String>, _>("referee_email"),
                "status": r.get::<String, _>("status"),
                "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
                "cleared_at": r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("cleared_at"),
                "cleared_by": r.get::<Option<String>, _>("cleared_by"),
                "cleared_via": r.get::<Option<String>, _>("cleared_via"),
                "clear_note": r.get::<Option<String>, _>("clear_note"),
            })
        }).collect::<Vec<_>>(),
        "guide": "Each row is a referral reward that was REFUSED and why: the same person, the \
                  same address, or too many referrals from one code in an hour. Clearing a row \
                  records who looked at it and why; it does not pay the points.",
    })))
}

/// The body of a clear. The note is the audit trail — an empty one is refused, because a `cleared_at`
/// with no reviewer and no reason is exactly the state this route exists to end.
#[derive(Deserialize, Default)]
pub struct ClearFraudBody {
    #[serde(default)]
    pub note: String,
}

/// POST /api/v1/campaigns/{ident}/referral-fraud/{id}/clear
pub async fn clear_fraud(
    State(state): State<AppState>,
    Path((ident, flag_id)): Path<(String, String)>,
    user: AuthenticatedUser,
    body: Option<Json<ClearFraudBody>>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let flag_id = Uuid::parse_str(&flag_id)
        .map_err(|_| AppError::NotFound("Referral flag not found".to_string()))?;

    let note = body
        .as_ref()
        .map(|j| j.0.note.trim().to_string())
        .unwrap_or_default();
    if note.chars().count() < 3 {
        return Err(AppError::BadRequest(
            "Say why you are clearing this flag — the note is saved with your name.".to_string(),
        ));
    }
    if note.chars().count() > 500 {
        return Err(AppError::BadRequest(
            "Keep the audit note under 500 characters.".to_string(),
        ));
    }

    // Who: the signed-in operator. A support session says so, because "cleared by the customer" and
    // "cleared for the customer" must not look identical in the audit row.
    let cleared_by = match &user.impersonating {
        Some(customer) => format!("{} (support session for {customer})", user.email),
        None => user.email.clone(),
    };
    let cleared_via = match &user.impersonating {
        Some(_) => "console (support session)",
        None => "console",
    };

    let row = sqlx::query(
        "UPDATE referral_fraud_flags SET status = 'cleared', cleared_at = now(), \
                cleared_by = $3, cleared_via = $4, clear_note = $5 \
         WHERE id = $1 AND campaign_id = $2 AND status = 'open' \
         RETURNING cleared_at",
    )
    .bind(flag_id)
    .bind(campaign.id)
    .bind(&cleared_by)
    .bind(cleared_via)
    .bind(&note)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else {
        return Err(AppError::NotFound(
            "That referral flag is not open on this campaign.".to_string(),
        ));
    };
    Ok(Json(json!({
        "id": flag_id,
        "status": "cleared",
        "cleared_by": cleared_by,
        "cleared_via": cleared_via,
        "clear_note": note,
        "cleared_at": row.get::<chrono::DateTime<chrono::Utc>, _>("cleared_at"),
        "message": "Flag cleared. Who cleared it and why is on the row; the refused reward was not paid and stays unpaid.",
    })))
}

// ── Leaderboard ────────────────────────────────────────────────────────────────────────────────

/// GET /api/v1/campaigns/{ident}/leaderboard
pub async fn get_leaderboard(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let _ =
        referral_engine::ensure_default_badges(&state.db, campaign.account_id, campaign.id).await;
    let standings = referral_engine::leaderboard(&state.db, campaign.id, 25).await?;
    let badges = active_badges(&state, campaign.account_id, campaign.id).await?;
    Ok(Json(json!({
        "campaign_slug": campaign.slug,
        "standings": standings,
        "badges": badges,
        "guide": "Standings are the real point balances in this campaign — a member appears here \
                  only after points have actually landed. Badges are awarded by their rule; nobody \
                  can tag one on by hand.",
    })))
}

async fn active_badges(
    state: &AppState,
    account_id: Uuid,
    campaign_id: Uuid,
) -> Result<Vec<Value>, AppError> {
    let rows = sqlx::query(
        "SELECT b.id, b.key, b.name, b.description, b.rule_kind, b.threshold, b.color, \
                (SELECT COUNT(*) FROM member_badges mb WHERE mb.badge_id = b.id) AS awarded, \
                (SELECT json_agg(x.nm ORDER BY x.awarded_at DESC) FROM ( \
                    SELECT COALESCE(NULLIF(trim(c.first_name), ''), 'Member') \
                           || CASE WHEN NULLIF(trim(c.last_name), '') IS NOT NULL \
                                   THEN ' ' || left(trim(c.last_name), 1) || '.' ELSE '' END AS nm, \
                           mb.awarded_at \
                    FROM member_badges mb LEFT JOIN contacts c ON c.id = mb.contact_id \
                    WHERE mb.badge_id = b.id ORDER BY mb.awarded_at DESC LIMIT 20) x) AS holders \
         FROM loyalty_badges b \
         WHERE b.account_id = $1 AND b.is_active = true AND (b.campaign_id = $2 OR b.campaign_id IS NULL) \
         ORDER BY b.threshold, b.name",
    )
    .bind(account_id)
    .bind(campaign_id)
    .fetch_all(&state.db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "key": r.get::<String, _>("key"),
                "name": r.get::<String, _>("name"),
                "description": r.get::<String, _>("description"),
                "rule_kind": r.get::<String, _>("rule_kind"),
                "threshold": r.get::<i32, _>("threshold"),
                "color": r.get::<String, _>("color"),
                "awarded": r.get::<i64, _>("awarded"),
                // json_agg is NULL when nobody holds the badge yet — decode the option rather than
                // letting a NULL kill the process (panic=abort).
                "holders": r.get::<Option<Value>, _>("holders").unwrap_or_else(|| json!([])),
            })
        })
        .collect())
}

// ── Badges: definitions and the members who hold them ──────────────────────────────────────────

/// GET /api/v1/campaigns/{ident}/badges
pub async fn get_badges(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let _ =
        referral_engine::ensure_default_badges(&state.db, campaign.account_id, campaign.id).await;
    let badges = active_badges(&state, campaign.account_id, campaign.id).await?;
    // Only awards of badges that are STILL ACTIVE: retiring a rule must clear this screen (the
    // holder list and the awards list both stop naming it), while the member's own record keeps the
    // badge it earned — `member_badges` rows are never deleted.
    let awarded = sqlx::query(
        "SELECT mb.awarded_at, mb.reason, b.name, b.key, mb.badge_id, \
                COALESCE(NULLIF(trim(c.first_name), ''), 'Member') AS first_name, \
                COALESCE(NULLIF(trim(c.last_name), ''), '') AS last_name \
         FROM member_badges mb JOIN loyalty_badges b ON b.id = mb.badge_id AND b.is_active = true \
         LEFT JOIN contacts c ON c.id = mb.contact_id \
         WHERE mb.account_id = $1 AND (mb.campaign_id = $2 OR mb.campaign_id IS NULL) \
         ORDER BY mb.awarded_at DESC LIMIT 50",
    )
    .bind(campaign.account_id)
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({
        "campaign_slug": campaign.slug,
        "badges": badges,
        "recent_awards": awarded.into_iter().map(|r| {
            // Same shortened form the public leaderboard uses (first name + last initial): the
            // operator needs to see WHO holds a badge, not to read a customer's full address here.
            // Both decoded as Option on purpose: `last_name` is NULLABLE on contacts and the rowget
            // gate is right that a plain String decode panics (panic=abort) on a member with no
            // surname — 3/7 rows hold NULL today.
            let first = r
                .get::<Option<String>, _>("first_name")
                .unwrap_or_else(|| "Member".to_string());
            let last = r.get::<Option<String>, _>("last_name").unwrap_or_default();
            let member = match last.trim().chars().next() {
                Some(i) => format!("{first} {i}."),
                None => first,
            };
            json!({
                "badge_id": r.get::<Uuid, _>("badge_id"),
                "badge": r.get::<String, _>("name"),
                "key": r.get::<String, _>("key"),
                "member": member,
                "reason": r.get::<String, _>("reason"),
                "at": r.get::<chrono::DateTime<chrono::Utc>, _>("awarded_at"),
            })
        }).collect::<Vec<_>>(),
        "rule_kinds": RULE_KINDS,
        "guide": "A badge is a rule — points reached, friends joined, check-ins made, or a streak \
                  length — and the engine awards it the moment a member's real totals satisfy it. \
                  There is no manual tag.",
    })))
}

#[derive(Debug, Deserialize)]
pub struct BadgeBody {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub rule_kind: String,
    pub threshold: i32,
    #[serde(default = "default_badge_color")]
    pub color: String,
}

fn default_badge_color() -> String {
    "#4f46e5".to_string()
}

fn validate_badge(body: &BadgeBody) -> Result<(), AppError> {
    if body.key.trim().is_empty()
        || body.key.len() > 40
        || !body
            .key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        return Err(AppError::BadRequest(
            "A badge key is lowercase letters, digits and underscores (max 40).".to_string(),
        ));
    }
    if body.name.trim().is_empty() || body.name.len() > 60 {
        return Err(AppError::BadRequest(
            "A badge name is required (max 60 characters).".to_string(),
        ));
    }
    if !RULE_KINDS.contains(&body.rule_kind.as_str()) {
        return Err(AppError::BadRequest(format!(
            "A badge rule is one of {}.",
            RULE_KINDS.join(", ")
        )));
    }
    if body.threshold < 1 || body.threshold > MAX_POINTS {
        return Err(AppError::BadRequest(
            "A badge threshold must be at least 1.".to_string(),
        ));
    }
    if !crate::branding::is_hex_color(&body.color) {
        return Err(AppError::BadRequest(
            "A badge colour is a hex value such as #4f46e5.".to_string(),
        ));
    }
    Ok(())
}

/// POST /api/v1/campaigns/{ident}/badges
pub async fn create_badge(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
    Json(body): Json<BadgeBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    validate_badge(&body)?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO loyalty_badges \
         (id, account_id, campaign_id, key, name, description, rule_kind, threshold, color) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(campaign.account_id)
    .bind(campaign.id)
    .bind(body.key.trim())
    .bind(body.name.trim())
    .bind(body.description.trim())
    .bind(&body.rule_kind)
    .bind(body.threshold)
    .bind(&body.color)
    .execute(&state.db)
    .await
    .map_err(|e| {
        if e.to_string().contains("loyalty_badges_scope_key") {
            AppError::Duplicate(
                "A badge with that key already exists on this campaign.".to_string(),
            )
        } else {
            AppError::from(e)
        }
    })?;
    Ok(Json(
        json!({ "id": id, "message": "Badge created. It is awarded by its rule from now on." }),
    ))
}

/// PUT /api/v1/campaigns/{ident}/badges/{id}
pub async fn update_badge(
    State(state): State<AppState>,
    Path((ident, badge_id)): Path<(String, String)>,
    user: AuthenticatedUser,
    Json(body): Json<BadgeBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    validate_badge(&body)?;
    let badge_id = Uuid::parse_str(&badge_id)
        .map_err(|_| AppError::NotFound("Badge not found".to_string()))?;
    let res = sqlx::query(
        "UPDATE loyalty_badges SET key = $3, name = $4, description = $5, rule_kind = $6, \
                threshold = $7, color = $8, updated_at = now() \
         WHERE id = $1 AND account_id = $2",
    )
    .bind(badge_id)
    .bind(campaign.account_id)
    .bind(body.key.trim())
    .bind(body.name.trim())
    .bind(body.description.trim())
    .bind(&body.rule_kind)
    .bind(body.threshold)
    .bind(&body.color)
    .execute(&state.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound("Badge not found.".to_string()));
    }
    Ok(Json(json!({ "id": badge_id, "message": "Badge updated." })))
}

/// DELETE /api/v1/campaigns/{ident}/badges/{id} — retires the definition; awards already held
/// stay on the member's record (a badge is history, not a permission).
pub async fn delete_badge(
    State(state): State<AppState>,
    Path((ident, badge_id)): Path<(String, String)>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let badge_id = Uuid::parse_str(&badge_id)
        .map_err(|_| AppError::NotFound("Badge not found".to_string()))?;
    let res = sqlx::query(
        "UPDATE loyalty_badges SET is_active = false, updated_at = now() \
         WHERE id = $1 AND account_id = $2",
    )
    .bind(badge_id)
    .bind(campaign.account_id)
    .execute(&state.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound("Badge not found.".to_string()));
    }
    Ok(Json(json!({
        "id": badge_id,
        "message": "Badge retired. Members who already earned it keep it.",
    })))
}

// ── VIP levels: what a member's standing actually CHANGES ──────────────────────────────────────
// David's item 2 (kanban t_9fb638ee): "points, VIP levels and streaks that actually change what a
// member gets". The behaviour already existed in `mechanics::loyalty_checkin` — a member's tier
// multiplier is applied to every check-in award and the streak bonus is paid — but nothing the
// READER could see tied a rung to the multiplier, so an owner had to trust a form. This route is
// that read: every rung, the multiplier it applies, and how many members stand on it.

/// GET /api/v1/campaigns/{ident}/vip-tiers
pub async fn get_vip_tiers(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    // Same three-pointer resolution the ladder uses: a programme the console created carries no
    // forward column, so reading only that column answered "no programme linked" on a workspace that
    // plainly had one.
    let camp = referral_engine::load_campaign(&state.db, campaign.id).await?;
    let guide = "A VIP level multiplies every point a member earns: a member standing on a row \
                 gets its multiplier applied to each check-in, and the streak bonus is paid on top. \
                 Each member below shows the level the engine last wrote to their record beside the \
                 level their own point balance resolves to — same rule, so the two must agree. \
                 Edit the levels, their perks and multipliers on the Loyalty Programs screen.";
    let Some(program_id) = camp.loyalty_program_id else {
        return Ok(Json(json!({
            "enabled": false,
            "tiers": [],
            "members": [],
            "member_count": 0,
            "guide": guide,
            "note": "This campaign has no loyalty programme linked, so no member stands on a level.",
        })));
    };
    let enabled: Option<bool> = sqlx::query_scalar(
        "SELECT COALESCE(tiers_enabled, false) FROM loyalty_programs \
         WHERE id = $1 AND account_id = $2",
    )
    .bind(program_id)
    .bind(campaign.account_id)
    .fetch_optional(&state.db)
    .await?;
    let enabled = enabled.unwrap_or(false);

    let rows = sqlx::query(
        "SELECT t.id::text AS id, t.name, t.min_points, t.color, t.multiplier::float8 AS multiplier, \
                COALESCE(t.perks, '[]'::jsonb) AS perks, \
                (SELECT COUNT(*) FROM loyalty_members lm \
                  WHERE lm.program_id = t.loyalty_program_id AND lm.tier_id = t.id) AS members \
           FROM loyalty_tiers t WHERE t.loyalty_program_id = $1 ORDER BY t.min_points, t.name",
    )
    .bind(program_id)
    .fetch_all(&state.db)
    .await?;

    let tiers: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<String, _>("id"),
                "name": r.get::<String, _>("name"),
                "min_points": r.get::<i64, _>("min_points"),
                "color": r.get::<String, _>("color"),
                "multiplier": r.get::<f64, _>("multiplier"),
                "members": r.get::<i64, _>("members"),
                // The rung's own list of what it unlocks — the column the tier editor writes.
                // Until now this route never carried it, so the console could only show a
                // multiplier and had to describe the perks as a promise.
                "perks": r.get::<Value, _>("perks"),
            })
        })
        .collect();

    // EACH MEMBER'S OWN RUNG, BOTH SIDES (kanban t_c84882c4). `stored` is what the check-in engine
    // last WROTE to `loyalty_members.tier_id` (mechanics::loyalty_checkin::sync_member_tier); the
    // `engine` side is the same rule `resolve_tier` applies — highest rung whose `min_points <=
    // points_balance` — evaluated here against the member's real balance. Showing both, and whether
    // they agree, is what lets an owner see the view and the engine's own arithmetic as one number
    // instead of two claims. Read-only: nothing on this route ever writes a member's rung.
    let member_rows = sqlx::query(
        "SELECT lm.id::text AS id, \
                COALESCE(NULLIF(BTRIM(CONCAT_WS(' ', c.first_name, c.last_name)), ''), c.email, 'Member') AS member, \
                c.email AS email, lm.points_balance, lm.lifetime_points, \
                st.name AS stored_tier, st.multiplier::float8 AS stored_multiplier, \
                eng.name AS engine_tier, eng.multiplier::float8 AS engine_multiplier \
           FROM loyalty_members lm \
           JOIN contacts c ON c.id = lm.contact_id \
           LEFT JOIN loyalty_tiers st ON st.id = lm.tier_id \
           LEFT JOIN LATERAL ( \
                SELECT t2.name, t2.multiplier FROM loyalty_tiers t2 \
                 WHERE t2.loyalty_program_id = lm.program_id AND t2.min_points <= lm.points_balance \
                 ORDER BY t2.min_points DESC LIMIT 1) eng ON true \
          WHERE lm.program_id = $1 \
          ORDER BY lm.points_balance DESC, member \
          LIMIT 200",
    )
    .bind(program_id)
    .fetch_all(&state.db)
    .await?;

    let members: Vec<Value> = member_rows
        .iter()
        .map(|r| {
            let stored: Option<String> = r.get("stored_tier");
            // `tiers_enabled = false` means the engine applies no rung at all (resolve_award skips
            // resolve_tier), so the engine's answer is "none" rather than the balance's rung.
            let engine: Option<String> = if enabled { r.get("engine_tier") } else { None };
            json!({
                "id": r.get::<String, _>("id"),
                "member": r.get::<String, _>("member"),
                "email": r.try_get::<Option<String>, _>("email").unwrap_or(None),
                "points_balance": r.get::<i32, _>("points_balance"),
                "lifetime_points": r.get::<i32, _>("lifetime_points"),
                "stored_tier": stored,
                "stored_multiplier": r.try_get::<Option<f64>, _>("stored_multiplier").unwrap_or(None),
                "engine_tier": engine,
                "engine_multiplier": if enabled { r.try_get::<Option<f64>, _>("engine_multiplier").unwrap_or(None) } else { None },
                "matches_engine": enabled && stored == engine,
            })
        })
        .collect();

    Ok(Json(json!({
        "enabled": enabled,
        "program_id": program_id,
        "tiers": tiers,
        "members": members,
        "member_count": members.len(),
        "guide": guide,
        "note": if enabled { Value::Null } else { json!("VIP levels are switched off on this programme, so the engine applies no multiplier — members show as standing on no level.") },
    })))
}

// ── The white-label widget: the workspace's own name, logo and colour ──────────────────────────

/// GET /api/v1/campaigns/{ident}/widget — the paste-able embeds, built from the workspace's OWN
/// brand (kanban t_9fb638ee item 4). The standings widget is a single `<script>` tag; the campaign
/// widget is the play page. Neither snippet, nor the markup it produces, carries a vendor string:
/// the header names the tenant, and an unbranded tenant gets the campaign's own name.
pub async fn get_widget_snippet(
    State(state): State<AppState>,
    Path(ident): Path<String>,
    headers: axum::http::HeaderMap,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &ident, &user).await?;
    let brand = crate::branding::load(&state.db, campaign.account_id).await;
    let origin = super::surface_handler::public_origin(&headers);
    let brand_name = brand
        .as_ref()
        .map(|b| b.brand_name.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| campaign.name.clone());
    let brand_color = brand
        .as_ref()
        .map(|b| b.effective_color().to_string())
        .unwrap_or_else(|| crate::branding::DEFAULT_BRAND_COLOR.to_string());
    let logo = brand
        .as_ref()
        .map(|b| b.logo_url.clone())
        .unwrap_or_default();

    let standings = format!(
        "<!-- {name} leaderboard -->\n<script src=\"{origin}/api/v1/widget/leaderboard/{slug}\" async></script>",
        name = brand_name,
        slug = campaign.slug
    );
    let page_path = crate::campaign_paths::public_path(&campaign.r#type, &campaign.path);
    let play = format!(
        "<!-- {name} -->\n<iframe src=\"{origin}{path}\" width=\"100%\" height=\"600\" frameborder=\"0\" style=\"border:none;border-radius:12px\" allow=\"geolocation\"></iframe>",
        name = brand_name,
        path = page_path
    );

    Ok(Json(json!({
        "brand": {
            "name": brand_name,
            "color": brand_color,
            "logo_url": logo,
            "configured": brand.is_some(),
        },
        "snippets": {
            "standings": standings,
            "play": play,
        },
        "urls": {
            "standings_script": format!("{origin}/api/v1/widget/leaderboard/{}", campaign.slug),
            "play": format!("{origin}{page_path}"),
        },
        "guide": "The widget carries YOUR name, logo and colour, and no software brand of ours. \
                  Paste the standings snippet wherever members should see the leaderboard; the play \
                  snippet is the campaign itself. Set the name, logo and colour on the Settings screen.",
        "vendor_strings": [],
    })))
}
