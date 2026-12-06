//! Shared custom-domain reads — ONE implementation, two callers.
//!
//! WHY: the REST handler (`handlers::surface_handler::list_domains`) and the MCP tool
//! (`mcp::incentiveswift_list_domains`) each carried their own SQL over `custom_domains`. They had
//! already drifted: the REST arm resolves the owning account through `resolve_owner_account_id`
//! (which honours `accounts.tenant_id` when it really names an account), while the MCP arm bound the
//! session account id directly — so the same workspace could see its domains in the console and not
//! over MCP (kanban t_0c713ce1, gate 3: "no second implementation").
//!
//! The resolution now happens once, here, and both doors call this function.

use crate::error::AppError;
use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

/// One row of `custom_domains`. `verification_token` is included because the REST console shows it
/// (the operator needs it to place the TXT record); callers that must not echo a secret — the MCP
/// tool — simply leave it out of their JSON, they do not query around this function.
#[derive(Debug, Clone, FromRow, serde::Serialize)]
pub struct DomainRow {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub domain: String,
    pub target_type: String,
    pub verification_token: Option<String>,
    pub verified_at: Option<DateTime<Utc>>,
    pub ssl_provisioned_at: Option<DateTime<Utc>>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Every custom domain owned by `account_id`, newest first, with the owner resolved the shared way.
pub async fn list_for_account(pool: &PgPool, account_id: Uuid) -> Result<Vec<DomainRow>, AppError> {
    let tenant_id = crate::handlers::api_keys::resolve_owner_account_id(pool, account_id).await?;
    let rows = sqlx::query_as::<_, DomainRow>(
        r#"SELECT id, tenant_id, domain, target_type, verification_token,
                  verified_at, ssl_provisioned_at, is_active, created_at, updated_at
           FROM custom_domains WHERE tenant_id = $1
           ORDER BY created_at DESC"#,
    )
    .bind(tenant_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}
