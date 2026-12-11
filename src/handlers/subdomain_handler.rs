//! The tenant's own address — REST door.
//!
//! Every write goes through [`crate::subdomains`], the same functions the MCP tools call, so the
//! three doors (console REST, MCP, and the public availability check the signup form uses) can never
//! answer a different sentence for the same input.
//!
//! * `GET  /api/v1/account/subdomain`      — what this account has, the suggestion, the live URL and
//!   whether their PLAN ROW allows a custom domain (data, never a slug comparison).
//! * `PUT  /api/v1/account/subdomain`      — save/change it. Refuses a taken label in words.
//! * `GET  /api/v1/subdomain-available`    — public, read-only, no tenant data: the signup/setup
//!   field checks as the customer types.

use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;

fn account(user: &AuthenticatedUser) -> Result<Uuid, AppError> {
    Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))
}

/// Resolve the session's active WORKSPACE (David, 2026-12-11: the address belongs to the
/// workspace, not the account). A token minted before the switcher, an API key or an impersonation
/// session carries no `wsid`, so the account's default workspace answers.
async fn active_workspace(
    state: &AppState,
    user: &AuthenticatedUser,
    account_id: Uuid,
) -> Result<Uuid, AppError> {
    if let Some(wsid) = user.wsid.as_deref() {
        if let Ok(id) = Uuid::parse_str(wsid) {
            let found: Option<Uuid> =
                sqlx::query_scalar("SELECT id FROM workspaces WHERE id = $1 AND tenant_id = $2")
                    .bind(id)
                    .bind(account_id)
                    .fetch_optional(&state.db)
                    .await?;
            if let Some(id) = found {
                return Ok(id);
            }
        }
    }
    crate::subdomains::default_workspace(&state.db, account_id)
        .await?
        .ok_or_else(|| AppError::Conflict(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.to_string()))
}

/// GET /api/v1/account/subdomain — the ACTIVE workspace's address.
pub async fn get_address(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = account(&user)?;
    let workspace_id = active_workspace(&state, &user, account_id).await?;
    let info = crate::subdomains::info(&state.db, account_id, workspace_id).await?;
    Ok(Json(json!(info)))
}

#[derive(Deserialize)]
pub struct SetAddressBody {
    pub subdomain: String,
}

/// PUT /api/v1/account/subdomain
pub async fn set_address(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<SetAddressBody>,
) -> Result<Json<Value>, AppError> {
    let account_id = account(&user)?;
    let workspace_id = active_workspace(&state, &user, account_id).await?;
    let label =
        crate::subdomains::claim_address(&state.db, account_id, workspace_id, &body.subdomain)
            .await?;
    let info = crate::subdomains::info(&state.db, account_id, workspace_id).await?;
    Ok(Json(json!({
        "status": "saved",
        "subdomain": label,
        "url": crate::subdomains::url_for(&label),
        "address": info,
    })))
}

#[derive(Deserialize)]
pub struct AvailableQuery {
    #[serde(default)]
    pub name: String,
}

/// GET /api/v1/subdomain-available?name=…
///
/// Public by design: the signup and setup fields ask it as the customer types. It answers ONE
/// boolean about ONE label — never whether an account exists, never whose it is — and it accepts no
/// account id, so it cannot be walked to map the customer list.
pub async fn available(
    State(state): State<AppState>,
    Query(q): Query<AvailableQuery>,
) -> Result<Json<Value>, AppError> {
    match crate::subdomains::validate(&q.name) {
        Ok(label) => {
            let free = crate::subdomains::available(&state.db, &label, None).await?;
            Ok(Json(json!({
                "name": label,
                "available": free,
                "url": crate::subdomains::url_for(&label),
                "reason": if free {
                    Value::Null
                } else {
                    Value::String("That address is already taken. Try another one.".to_string())
                },
            })))
        }
        Err(reason) => Ok(Json(json!({
            "name": q.name.trim().to_ascii_lowercase(),
            "available": false,
            "url": Value::Null,
            "reason": reason,
        }))),
    }
}
