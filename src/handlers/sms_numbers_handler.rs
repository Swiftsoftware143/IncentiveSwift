//! Number pass-over — admin-only (kanban t_3695b751, David 2026-12-25).
//!
//! The operator buys numbers on the fleet Telnyx account and ASSIGNS one to a workspace. The
//! number is the workspace's sender identity when it texts with IncentiveSwift credits; inbound
//! replies route to the account that owns the RECEIVING number. Numbers are passed at cost — no
//! price lives in the table or in code.
//!
//! Routes (all behind `/api/v1/admin/*`, so `security::auth::admin_guard` runs first):
//!   GET    /api/v1/admin/sms/numbers          — every assignment
//!   POST   /api/v1/admin/sms/numbers          — add (or reassign) a number to a workspace
//!   PUT    /api/v1/admin/sms/numbers/:id      — reassign / relabel / toggle a number
//!   DELETE /api/v1/admin/sms/numbers/:id      — release a number (frees it for reassignment)

use crate::error::AppError;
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

fn require_admin(auth: &AuthenticatedUser) -> Result<(), AppError> {
    if auth.role != "admin" && auth.role != "super_admin" {
        return Err(AppError::Forbidden(
            "Only an operator can manage phone numbers.".to_string(),
        ));
    }
    Ok(())
}

/// GET /api/v1/admin/sms/numbers
pub async fn list_numbers(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    require_admin(&auth)?;
    let rows = sqlx::query(
        "SELECT n.id, n.account_id, n.number, n.messaging_profile_id, n.label, n.active,
                n.assigned_at, a.email, a.name
           FROM sms_numbers n
           JOIN accounts a ON a.id = n.account_id
          ORDER BY n.assigned_at DESC",
    )
    .fetch_all(&state.db)
    .await?;

    let numbers: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id").to_string(),
                "account_id": r.get::<Uuid, _>("account_id").to_string(),
                "number": r.get::<String, _>("number"),
                "messaging_profile_id": r.get::<Option<String>, _>("messaging_profile_id"),
                "label": r.get::<Option<String>, _>("label"),
                "active": r.get::<bool, _>("active"),
                "assigned_at": r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("assigned_at"),
                "account_email": r.get::<Option<String>, _>("email"),
                "account_name": r.get::<Option<String>, _>("name"),
            })
        })
        .collect();

    Ok(Json(json!({ "success": true, "numbers": numbers })))
}

#[derive(Debug, Deserialize)]
pub struct AssignNumber {
    pub account_id: String,
    pub number: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub messaging_profile_id: Option<String>,
}

/// POST /api/v1/admin/sms/numbers — assign a number to a workspace. Assigning a number that is
/// already assigned to someone else REASSIGNS it (one `number`, one owner).
pub async fn assign_number(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(body): Json<AssignNumber>,
) -> Result<Json<Value>, AppError> {
    require_admin(&auth)?;
    let account_id = Uuid::parse_str(body.account_id.trim())
        .map_err(|_| AppError::BadRequest("Invalid account_id".into()))?;
    let number = body.number.trim();
    if number.is_empty() {
        return Err(AppError::BadRequest("A number is required.".into()));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM accounts WHERE id = $1)")
        .bind(account_id)
        .fetch_one(&state.db)
        .await?;
    if !exists {
        return Err(AppError::BadRequest("Account not found.".into()));
    }
    let assigned_by = Uuid::parse_str(&auth.account_id).unwrap_or(Uuid::nil());

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO sms_numbers (account_id, number, label, messaging_profile_id, assigned_by)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (number) DO UPDATE SET
             account_id = EXCLUDED.account_id,
             label = EXCLUDED.label,
             messaging_profile_id = EXCLUDED.messaging_profile_id,
             active = true,
             assigned_by = EXCLUDED.assigned_by,
             assigned_at = now(),
             updated_at = now()
         RETURNING id",
    )
    .bind(account_id)
    .bind(number)
    .bind(body.label.as_deref())
    .bind(body.messaging_profile_id.as_deref())
    .bind(assigned_by)
    .fetch_one(&state.db)
    .await?;

    Ok(Json(json!({
        "success": true,
        "id": id.to_string(),
        "number": number,
        "account_id": account_id.to_string(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct UpdateNumber {
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub messaging_profile_id: Option<String>,
    #[serde(default)]
    pub active: Option<bool>,
}

/// PUT /api/v1/admin/sms/numbers/:id — reassign / relabel / toggle a number.
pub async fn update_number(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Path(id): Path<String>,
    Json(body): Json<UpdateNumber>,
) -> Result<Json<Value>, AppError> {
    require_admin(&auth)?;
    let id = Uuid::parse_str(&id).map_err(|_| AppError::BadRequest("Invalid id".into()))?;

    let account_id = match body.account_id.as_deref() {
        Some(s) if !s.trim().is_empty() => Some(
            Uuid::parse_str(s.trim())
                .map_err(|_| AppError::BadRequest("Invalid account_id".into()))?,
        ),
        _ => None,
    };
    if let Some(acct) = account_id {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM accounts WHERE id = $1)")
                .bind(acct)
                .fetch_one(&state.db)
                .await?;
        if !exists {
            return Err(AppError::BadRequest("Account not found.".into()));
        }
    }

    let updated: Option<Uuid> = sqlx::query_scalar(
        "UPDATE sms_numbers SET
             account_id = COALESCE($2, account_id),
             label = COALESCE($3, label),
             messaging_profile_id = COALESCE($4, messaging_profile_id),
             active = COALESCE($5, active),
             updated_at = now()
         WHERE id = $1
         RETURNING id",
    )
    .bind(id)
    .bind(account_id)
    .bind(body.label.as_deref())
    .bind(body.messaging_profile_id.as_deref())
    .bind(body.active)
    .fetch_optional(&state.db)
    .await?;

    match updated {
        Some(_) => Ok(Json(json!({ "success": true, "id": id.to_string() }))),
        None => Err(AppError::NotFound("Number not found.".into())),
    }
}

/// DELETE /api/v1/admin/sms/numbers/:id — release a number (frees it for reassignment).
pub async fn release_number(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    require_admin(&auth)?;
    let id = Uuid::parse_str(&id).map_err(|_| AppError::BadRequest("Invalid id".into()))?;
    let n: u64 = sqlx::query("DELETE FROM sms_numbers WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?
        .rows_affected();
    Ok(Json(json!({ "success": true, "released": n > 0 })))
}
