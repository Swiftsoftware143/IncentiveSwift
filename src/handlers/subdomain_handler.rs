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

/// GET /api/v1/account/subdomain
pub async fn get_address(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let info = crate::subdomains::info(&state.db, account(&user)?).await?;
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
    let id = account(&user)?;
    let label = crate::subdomains::set_for_account(&state.db, id, &body.subdomain).await?;
    let info = crate::subdomains::info(&state.db, id).await?;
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
