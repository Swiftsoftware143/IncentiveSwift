//! Team seats (David, 2027-01-02): the workspace owner invites people in with a ROLE and per-member
//! LIMITS.
//!
//! Model: a member is an ordinary `accounts` row (so it signs in and claims its password through
//! the ONE account_claim link, exactly like a new signup) plus a `team_members` row that names the
//! workspace (the owner's account id), the role and the limits. On login the member's session is
//! minted with the OWNER as its tenant — every existing tenant-scoped query and RLS policy then
//! answers the workspace's rows with no change — and the member's identity, role and limits ride
//! as token claims (`security::team_guard` enforces the role; `team_ctx` carries the limits).
//!
//! Seats are a PLAN ENTITLEMENT: `features.key = 'team_seats'`, `tier_features.limit_value` = how
//! many seats the tier includes. No row / 0 → no seats on this plan, refused with UpgradeRequired.
//!
//! Routes (all owner-only — a member's token carries role `team_member`, so `require_owner` refuses):
//!   GET    /api/v1/team               — members, seats used/limit
//!   POST   /api/v1/team/invite        — invite {email, role, limits}
//!   PUT    /api/v1/team/:id           — change {role, limits}
//!   POST   /api/v1/team/:id/resend    — mint a fresh login link and mail it
//!   DELETE /api/v1/team/:id           — remove the member (its login is deleted too)

use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

pub const ROLES: [&str; 3] = ["admin", "editor", "viewer"];

/// The two numeric limits an owner may set on a member. Absent = no cap.
pub const LIMIT_KEYS: [&str; 2] = ["max_campaigns", "monthly_credits"];

fn valid_email(e: &str) -> bool {
    let e = e.trim();
    !e.is_empty()
        && e.len() <= 320
        && !e.contains(char::is_whitespace)
        && e.matches('@').count() == 1
        && !e.starts_with('@')
        && !e.ends_with('@')
}

fn parse_role(role: Option<String>) -> Result<String, AppError> {
    let role = role.unwrap_or_else(|| "editor".to_string());
    let role = role.trim().to_ascii_lowercase();
    if !ROLES.contains(&role.as_str()) {
        return Err(AppError::BadRequest(format!(
            "role must be one of: {}",
            ROLES.join(", ")
        )));
    }
    Ok(role)
}

/// The limits object, cleaned: only the two known keys, non-negative whole numbers (0 = no cap).
fn parse_limits(v: &Value) -> Result<Value, AppError> {
    let mut out = serde_json::Map::new();
    if let Some(obj) = v.as_object() {
        for key in LIMIT_KEYS {
            match obj.get(key) {
                None | Some(Value::Null) => {}
                Some(x) => {
                    let n = x.as_i64().ok_or_else(|| {
                        AppError::BadRequest(format!("limits.{key} must be a whole number"))
                    })?;
                    if n < 0 {
                        return Err(AppError::BadRequest(format!(
                            "limits.{key} cannot be negative"
                        )));
                    }
                    if n > 0 {
                        out.insert(key.to_string(), json!(n));
                    }
                }
            }
        }
    } else if !v.is_null() {
        return Err(AppError::BadRequest(
            "limits must be an object such as {\"max_campaigns\": 3}".to_string(),
        ));
    }
    Ok(Value::Object(out))
}

/// Only the workspace owner manages seats. A team member's token carries role `team_member`.
async fn require_owner(user: &AuthenticatedUser) -> Result<Uuid, AppError> {
    let allowed =
        user.role == "company_admin" || crate::security::auth::is_platform_admin(&user.role);
    if !allowed {
        return Err(AppError::Forbidden(
            "Only the workspace owner can manage team seats.".to_string(),
        ));
    }
    Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Invalid session".to_string()))
}

/// How many seats this workspace's plan includes (`team_seats` limit_value; 0 = none).
pub async fn seat_limit(state: &AppState, owner: Uuid) -> Result<i64, AppError> {
    let Some(tier) = crate::features::effective_tier_id(&state.db, owner).await? else {
        return Ok(0);
    };
    let limit: Option<i64> = sqlx::query_scalar(
        "SELECT COALESCE(tf.limit_value, 0)::bigint
           FROM tier_features tf
           JOIN features f ON f.id = tf.feature_id
          WHERE tf.tier_id = $1 AND f.key = 'team_seats' AND tf.enabled = true",
    )
    .bind(tier)
    .fetch_optional(&state.db)
    .await?;
    Ok(limit.unwrap_or(0))
}

async fn seats_used(state: &AppState, owner: Uuid) -> Result<i64, AppError> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM team_members WHERE tenant_id = $1")
            .bind(owner)
            .fetch_one(&state.db)
            .await?,
    )
}

/// GET /api/v1/team
pub async fn list_team(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let owner = require_owner(&user).await?;
    let limit = seat_limit(&state, owner).await?;
    let rows = sqlx::query(
        "SELECT m.id, m.account_id, m.email, m.role, m.limits, m.status, m.created_at,
                a.last_login_at, COALESCE(a.name, '') AS name
           FROM team_members m
           JOIN accounts a ON a.id = m.account_id
          WHERE m.tenant_id = $1
          ORDER BY m.created_at ASC",
    )
    .bind(owner)
    .fetch_all(&state.db)
    .await?;
    let members: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "account_id": r.get::<Uuid, _>("account_id"),
                "email": r.get::<String, _>("email"),
                "name": r.get::<String, _>("name"),
                "role": r.get::<String, _>("role"),
                "limits": r.get::<Value, _>("limits"),
                "status": r.get::<String, _>("status"),
                "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
                "last_login_at": r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_login_at"),
            })
        })
        .collect();
    let used = members.len() as i64;
    Ok(Json(json!({
        "enabled": limit > 0,
        "seats": { "limit": limit, "used": used, "remaining": (limit - used).max(0) },
        "roles": ROLES,
        "limit_keys": LIMIT_KEYS,
        "members": members,
    })))
}

#[derive(Debug, Deserialize)]
pub struct InviteInput {
    pub email: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub limits: Option<Value>,
}

/// POST /api/v1/team/invite
pub async fn invite_member(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(req): Json<InviteInput>,
) -> Result<Json<Value>, AppError> {
    let owner = require_owner(&user).await?;
    let email = req.email.trim().to_ascii_lowercase();
    if !valid_email(&email) {
        return Err(AppError::BadRequest(
            "A valid email address is required.".to_string(),
        ));
    }
    let role = parse_role(req.role)?;
    let limits = parse_limits(&req.limits.unwrap_or_else(|| json!({})))?;

    let limit = seat_limit(&state, owner).await?;
    if limit <= 0 {
        return Err(AppError::UpgradeRequired(
            "Team seats are not included in this workspace's plan — move to a plan with team seats to invite people."
                .to_string(),
        ));
    }
    let used = seats_used(&state, owner).await?;
    if used >= limit {
        return Err(AppError::UpgradeRequired(format!(
            "All {limit} team seat(s) on this plan are in use — remove a member or move to a plan with more seats."
        )));
    }

    // One address = one login platform-wide. An existing account (of its own, or already seated
    // here) is named in words instead of a unique-index 500.
    let existing: Option<(Uuid, String)> =
        sqlx::query_as("SELECT id, role FROM accounts WHERE lower(email) = lower($1)")
            .bind(&email)
            .fetch_optional(&state.db)
            .await?;
    if let Some((existing_id, _)) = existing {
        let seated: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_members WHERE account_id = $1)")
                .bind(existing_id)
                .fetch_one(&state.db)
                .await?;
        if seated {
            return Err(AppError::Conflict(
                "That address already has a team seat here.".to_string(),
            ));
        }
        return Err(AppError::Conflict(format!(
            "{email} already has an IncentiveSwift account of its own — use another address for the seat, or sign in with that account."
        )));
    }

    let member_id = Uuid::new_v4();
    // A random password nobody is told: the ONLY way in is the single-use claim link mailed below.
    let password_hash = crate::account_mint::hash_password(&Uuid::new_v4().to_string())?;
    let name = email.split('@').next().unwrap_or("teammate").to_string();
    let slug = format!(
        "{}-{}",
        email.split('@').next().unwrap_or("user"),
        &member_id.to_string()[..8]
    );

    let mut tx = state.db.begin().await?;
    sqlx::query(
        "INSERT INTO accounts (id, name, email, password_hash, role, plan_tier_id, tenant_id, slug, purchase_pin, probe_harness)
         SELECT $1, $2, $3, $4, 'team_member', a.plan_tier_id, $5, $6, '0000', false
           FROM accounts a WHERE a.id = $5",
    )
    .bind(member_id)
    .bind(&name)
    .bind(&email)
    .bind(&password_hash)
    .bind(owner)
    .bind(&slug)
    .execute(&mut *tx)
    .await?;
    let member_row = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO team_members (id, tenant_id, account_id, email, role, limits, status, invited_by)
         VALUES ($1, $2, $3, $4, $5, $6::jsonb, 'invited', $7)",
    )
    .bind(member_row)
    .bind(owner)
    .bind(member_id)
    .bind(&email)
    .bind(&role)
    .bind(limits.to_string())
    .bind(owner)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let emailed = crate::account_claim::mint_and_mail(&state.db, member_id, &email, &name).await;
    Ok(Json(json!({
        "invited": true,
        "emailed": emailed,
        "member": { "id": member_row, "account_id": member_id, "email": email, "role": role, "limits": limits },
        "message": if emailed {
            format!("Invitation sent to {email} — they set their password from the link in that email.")
        } else {
            format!("Seat created for {email}, but the email could not be sent — press Resend login once the address is reachable.")
        },
    })))
}

#[derive(Debug, Deserialize)]
pub struct UpdateMemberInput {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub limits: Option<Value>,
}

/// PUT /api/v1/team/:id — change the role and/or the limits.
pub async fn update_member(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateMemberInput>,
) -> Result<Json<Value>, AppError> {
    let owner = require_owner(&user).await?;
    let role = match req.role {
        Some(_) => Some(parse_role(req.role)?),
        None => None,
    };
    if role.is_none() && req.limits.is_none() {
        return Err(AppError::BadRequest(
            "Send a role, limits, or both.".to_string(),
        ));
    }
    let found: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM team_members WHERE id = $1 AND tenant_id = $2")
            .bind(id)
            .bind(owner)
            .fetch_optional(&state.db)
            .await?;
    if found.is_none() {
        return Err(AppError::NotFound("Team member not found".to_string()));
    }
    if let Some(role) = &role {
        sqlx::query("UPDATE team_members SET role = $2, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(role)
            .execute(&state.db)
            .await?;
    }
    if let Some(raw) = &req.limits {
        let limits = parse_limits(raw)?;
        sqlx::query("UPDATE team_members SET limits = $2::jsonb, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(limits.to_string())
            .execute(&state.db)
            .await?;
    }
    let row = sqlx::query(
        "SELECT id, account_id, email, role, limits, status FROM team_members WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({
        "member": {
            "id": row.get::<Uuid, _>("id"),
            "account_id": row.get::<Uuid, _>("account_id"),
            "email": row.get::<String, _>("email"),
            "role": row.get::<String, _>("role"),
            "limits": row.get::<Value, _>("limits"),
            "status": row.get::<String, _>("status"),
        },
        "message": "The member's changes take effect the next time they sign in.",
    })))
}

/// POST /api/v1/team/:id/resend — RESEND LOGIN: a fresh single-use set-password link, mailed.
pub async fn resend_member(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    let owner = require_owner(&user).await?;
    let row = sqlx::query(
        "SELECT m.account_id, m.email, COALESCE(a.name, '') AS name
           FROM team_members m JOIN accounts a ON a.id = m.account_id
          WHERE m.id = $1 AND m.tenant_id = $2",
    )
    .bind(id)
    .bind(owner)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else {
        return Err(AppError::NotFound("Team member not found".to_string()));
    };
    let account_id: Uuid = row.get("account_id");
    let email: String = row.get("email");
    let name: String = row.get("name");
    let emailed = crate::account_claim::mint_and_mail(&state.db, account_id, &email, &name).await;
    Ok(Json(json!({
        "sent": emailed,
        "message": if emailed {
            format!("A fresh sign-in link is on its way to {email}.")
        } else {
            format!("The link could not be emailed to {email} — check the address and the email provider, then try again.")
        },
    })))
}

/// DELETE /api/v1/team/:id — remove the member and its login.
pub async fn remove_member(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    let owner = require_owner(&user).await?;
    let found: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM team_members WHERE id = $1 AND tenant_id = $2")
            .bind(id)
            .bind(owner)
            .fetch_optional(&state.db)
            .await?;
    let Some(_) = found else {
        return Err(AppError::NotFound("Team member not found".to_string()));
    };
    // Deleting the member's accounts row cascades to team_members (ON DELETE CASCADE).
    let account_id: Option<Uuid> =
        sqlx::query_scalar("SELECT account_id FROM team_members WHERE id = $1 AND tenant_id = $2")
            .bind(id)
            .bind(owner)
            .fetch_optional(&state.db)
            .await?;
    if let Some(account_id) = account_id {
        sqlx::query("DELETE FROM accounts WHERE id = $1 AND id <> $2")
            .bind(account_id)
            .bind(owner)
            .execute(&state.db)
            .await?;
    }
    Ok(Json(json!({
        "removed": true,
        "message": "The seat was freed and that login can no longer sign in.",
    })))
}
