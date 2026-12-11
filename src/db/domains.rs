//! Shared custom-domain reads and writes — ONE implementation, every door.
//!
//! WHY: the REST handlers (`handlers::surface_handler::{list,register,remove,verify}_domain`) and the
//! MCP tools (`mcp::incentiveswift_{list,create,update,archive}_domain`) each carried their own SQL
//! over `custom_domains`. They had already drifted twice:
//!
//!   * the REST arm resolves the owning account through `resolve_owner_account_id` (which honours
//!     `accounts.tenant_id` when it really names an account), while the MCP arm bound the session
//!     account id directly — so the same workspace could see its domains in the console and not over
//!     MCP (kanban t_0c713ce1, gate 3: "no second implementation");
//!   * MCP `create_domain` bound the raw argument, so `asdf not a site` was stored, while the REST
//!     door refused it — the same action with DIFFERENT validation depending on the door.
//!
//! Everything resolves here now, and both doors call these functions.
//!
//! # The request path also reads this table
//!
//! Until 2026-12-09 NOTHING in the request path read `custom_domains`: a customer could add a host,
//! verify its TXT record, and that host still served the platform's own surface (Fleet rule, David
//! 2026-12-08: "a screen that saves but nothing reads is decorative"). [`active_host`] is that
//! reader, and `crate::custom_site` is its only caller: a request whose Host matches a verified
//! active row is rendered as THAT workspace's public home instead of the platform surface.

use crate::error::AppError;
use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool, Row};
use uuid::Uuid;

/// One row of `custom_domains`. `verification_token` is included because the REST console shows it
/// (the operator needs it to place the TXT record); callers that must not echo a secret — the MCP
/// tool — simply leave it out of their JSON, they do not query around this function.
#[derive(Debug, Clone, FromRow, serde::Serialize)]
pub struct DomainRow {
    pub id: Uuid,
    pub tenant_id: Uuid,
    /// The workspace this host serves (David, 2026-12-11): an address belongs to a workspace.
    pub workspace_id: Option<Uuid>,
    pub domain: String,
    pub target_type: String,
    pub verification_token: Option<String>,
    pub verified_at: Option<DateTime<Utc>>,
    pub ssl_provisioned_at: Option<DateTime<Utc>>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The column list every read uses, so a new column cannot be added to one arm and missed in
/// another (that drift is how the portfolio handler once lost `subdomain`). A `macro_rules!` (not
/// a `const`) so `concat!` can fold it into a whole compile-time query literal.
macro_rules! domain_columns {
    () => {
        "id, tenant_id, workspace_id, domain, target_type, verification_token, \
         verified_at, ssl_provisioned_at, is_active, created_at, updated_at"
    };
}

/// Each read is ONE compile-time literal: `concat!` expands the macro at build time, so the column
/// list stays written once and no query text is assembled at run time (gate 5d).
const SQL_LIST_FOR_TENANT: &str = concat!(
    "SELECT ",
    domain_columns!(),
    " FROM custom_domains WHERE tenant_id = $1 ORDER BY created_at DESC"
);
const SQL_FETCH_BY_ID: &str = concat!(
    "SELECT ",
    domain_columns!(),
    " FROM custom_domains WHERE id = $1"
);

/// The workspace a custom host serves, as the request path needs it.
#[derive(Debug, Clone)]
pub struct ServedHost {
    pub tenant_id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub domain: String,
}

/// Every custom domain owned by `account_id`, newest first, with the owner resolved the shared way.
pub async fn list_for_account(pool: &PgPool, account_id: Uuid) -> Result<Vec<DomainRow>, AppError> {
    let tenant_id = crate::handlers::api_keys::resolve_owner_account_id(pool, account_id).await?;
    let rows = sqlx::query_as::<_, DomainRow>(SQL_LIST_FOR_TENANT)
        .bind(tenant_id)
        .fetch_all(pool)
        .await?;
    Ok(rows)
}

/// Register a host for the caller's workspace.
///
/// The host is normalised BEFORE the write, by the same function both doors now share
/// (`security::domain_name::normalise_host`): a pasted `https://Evil.Example.COM/x?y=1` is salvaged
/// down to `evil.example.com` and `asdf not a site` is refused — from the console, an API key and
/// MCP alike.
pub async fn create_for_account(
    pool: &PgPool,
    account_id: Uuid,
    raw_domain: &str,
    target_type: Option<&str>,
) -> Result<(DomainRow, String), AppError> {
    let tenant_id = crate::handlers::api_keys::resolve_owner_account_id(pool, account_id).await?;

    // ── The PLAN ROW decides (David, 2026-12-08, kanban t_a3b25c31) ────────────────────────────
    // "I can change which plan gets access to custom domains. It's not hard coded, that can be
    // changed in the admin account." So this reads the caller's OWN tier row at request time and
    // never compares a plan slug. The check lives HERE, in the one writer every door calls (REST
    // console, MCP tool, reconcile script), so no door can bypass it and no deploy is needed to
    // change who is allowed: the operator flips the toggle on the Plan tiers screen.
    let allowed: bool = sqlx::query_scalar(
        "SELECT COALESCE(pt.custom_domain_allowed, false) \
           FROM accounts a LEFT JOIN plan_tiers pt ON pt.id = a.plan_tier_id \
          WHERE a.id = $1",
    )
    .bind(tenant_id)
    .fetch_optional(pool)
    .await?
    .unwrap_or(false);
    if !allowed {
        return Err(AppError::Forbidden(
            "Your plan does not include custom domains. Upgrade to add your own.".to_string(),
        ));
    }

    let domain =
        crate::security::domain_name::normalise_host(raw_domain).map_err(AppError::BadRequest)?;
    let target_type = target_type.unwrap_or("incentiveswift").to_string();
    let id = Uuid::new_v4();
    // A host serves a WORKSPACE (David, 2026-12-11). New rows attach to the account's default
    // workspace; the console can point it elsewhere later via the same row.
    let workspace_id = crate::subdomains::default_workspace(pool, tenant_id)
        .await?
        .ok_or_else(|| {
            AppError::Conflict(
                "Create your workspace first — a domain has to serve one.".to_string(),
            )
        })?;

    let insert = sqlx::query(
        r#"INSERT INTO custom_domains (id, tenant_id, workspace_id, domain, target_type)
           VALUES ($1, $2, $5, $3, $4)"#,
    )
    .bind(id)
    .bind(tenant_id)
    .bind(&domain)
    .bind(&target_type)
    .bind(workspace_id)
    .execute(pool)
    .await;

    insert.map_err(|e| match e {
        // The host is UNIQUE platform-wide (`custom_domains_domain_key`): a duplicate used to
        // surface as `500 Database error`, which tells the customer nothing. Say what happened.
        sqlx::Error::Database(ref db_err)
            if db_err.constraint() == Some("custom_domains_domain_key") =>
        {
            AppError::Conflict(format!(
                "`{domain}` is already registered. Each host can serve one workspace — remove it \
                 from the account that holds it first."
            ))
        }
        other => AppError::from(other),
    })?;

    let row = fetch_by_id(pool, id).await?;
    let instructions = format!(
        "Add a TXT record for _swift-verify.{} with value '{}', then press Verify.",
        row.domain,
        row.verification_token.as_deref().unwrap_or("")
    );
    Ok((row, instructions))
}

/// Change a host or its target type. The host is normalised here too — an update is a write door
/// like any other, and a second, weaker validation on it would be the same defect one level down.
pub async fn update_for_account(
    pool: &PgPool,
    account_id: Uuid,
    id: Uuid,
    raw_domain: Option<&str>,
    target_type: Option<&str>,
) -> Result<DomainRow, AppError> {
    let tenant_id = crate::handlers::api_keys::resolve_owner_account_id(pool, account_id).await?;
    let domain = match raw_domain {
        Some(raw) => {
            Some(crate::security::domain_name::normalise_host(raw).map_err(AppError::BadRequest)?)
        }
        None => None,
    };
    let res = sqlx::query(
        r#"UPDATE custom_domains
              SET domain = COALESCE($2, domain),
                  target_type = COALESCE($3, target_type),
                  updated_at = now()
            WHERE id = $1 AND tenant_id = $4"#,
    )
    .bind(id)
    .bind(domain)
    .bind(target_type)
    .bind(tenant_id)
    .execute(pool)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(ref db_err)
            if db_err.constraint() == Some("custom_domains_domain_key") =>
        {
            AppError::Conflict("Another workspace already holds that host.".to_string())
        }
        other => AppError::from(other),
    })?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound("Domain not found".to_string()));
    }
    fetch_by_id(pool, id).await
}

/// Remove a host from the workspace. Removing it also stops it serving: the request path reads the
/// row, so a deleted (or archived) row simply stops resolving.
pub async fn remove_for_account(pool: &PgPool, account_id: Uuid, id: Uuid) -> Result<(), AppError> {
    let tenant_id = crate::handlers::api_keys::resolve_owner_account_id(pool, account_id).await?;
    let res = sqlx::query("DELETE FROM custom_domains WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(tenant_id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound("Domain not found".to_string()));
    }
    Ok(())
}

/// Soft-archive a host: it stays on the list as history but `is_active = false`, which the request
/// path treats exactly like a deleted row (it stops serving).
pub async fn archive_for_account(
    pool: &PgPool,
    account_id: Uuid,
    id: Uuid,
    hard_delete: bool,
) -> Result<(), AppError> {
    if hard_delete {
        return remove_for_account(pool, account_id, id).await;
    }
    let tenant_id = crate::handlers::api_keys::resolve_owner_account_id(pool, account_id).await?;
    let res = sqlx::query(
        "UPDATE custom_domains SET is_active = false, updated_at = now() \
         WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(tenant_id)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound("Domain not found".to_string()));
    }
    Ok(())
}

/// The outcome of a verification attempt, so the REST and MCP doors word it identically without
/// either one owning a second copy of the DNS logic.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "status")]
pub enum VerifyOutcome {
    #[serde(rename = "already_verified")]
    AlreadyVerified { domain: String },
    #[serde(rename = "verified")]
    Verified {
        domain: String,
        verified_at: DateTime<Utc>,
    },
    #[serde(rename = "pending")]
    Pending {
        domain: String,
        message: String,
        verification_token: String,
    },
}

impl VerifyOutcome {
    /// The domain this outcome talks about.
    pub fn domain(&self) -> &str {
        match self {
            VerifyOutcome::AlreadyVerified { domain }
            | VerifyOutcome::Verified { domain, .. }
            | VerifyOutcome::Pending { domain, .. } => domain,
        }
    }
}

/// Re-run the DNS TXT check for one host and, on success, make it serve.
pub async fn verify_for_account(
    pool: &PgPool,
    account_id: Uuid,
    id: Uuid,
) -> Result<VerifyOutcome, AppError> {
    let tenant_id = crate::handlers::api_keys::resolve_owner_account_id(pool, account_id).await?;
    let row = sqlx::query(
        "SELECT id, domain, verification_token, verified_at FROM custom_domains \
         WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(tenant_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Domain not found".to_string()))?;

    let domain: String = row.get("domain");
    let token: String = row
        .try_get::<Option<String>, _>("verification_token")?
        .unwrap_or_default();
    let verified_at: Option<DateTime<Utc>> = row.get("verified_at");

    if verified_at.is_some() {
        return Ok(VerifyOutcome::AlreadyVerified { domain });
    }

    if !check_dns_txt(&domain, &token).await {
        return Ok(VerifyOutcome::Pending {
            message: format!(
                "DNS verification record not found. Add a TXT record for _swift-verify.{domain} \
                 with value '{token}', then press Verify again."
            ),
            domain,
            verification_token: token,
        });
    }

    let verified_at = Utc::now();
    sqlx::query(
        "UPDATE custom_domains SET verified_at = $2, is_active = true, updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(verified_at)
    .execute(pool)
    .await?;

    Ok(VerifyOutcome::Verified {
        domain,
        verified_at,
    })
}

/// **The request-path reader.** The workspace a verified, active custom host serves.
///
/// `host` is the raw Host / X-Forwarded-Host value: a port and a trailing dot are stripped, and the
/// comparison is case-insensitive, because DNS is. A row that is unverified or inactive answers
/// `None` — the host is not served, which is what "Remove stops anything already served on it"
/// means in the console.
pub async fn active_host(pool: &PgPool, host: &str) -> Result<Option<ServedHost>, AppError> {
    let host = normalise_request_host(host);
    if host.is_empty() {
        return Ok(None);
    }
    let row = sqlx::query_as::<_, (Uuid, Option<Uuid>, String)>(
        "SELECT tenant_id, workspace_id, domain FROM custom_domains \
          WHERE lower(domain) = $1 AND is_active AND verified_at IS NOT NULL \
          LIMIT 1",
    )
    .bind(&host)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(tenant_id, workspace_id, domain)| ServedHost {
        tenant_id,
        workspace_id,
        domain,
    }))
}

/// Strip a port and a trailing dot from a Host header and case-fold it. `Host` may be
/// `offers.example.com:8443` (a probe) or `offers.example.com.` (an FQDN paste).
pub fn normalise_request_host(raw: &str) -> String {
    let first = raw.split(',').next().unwrap_or(raw).trim();
    let no_port = match first.rsplit_once(':') {
        // A bare host has at most one colon; keep an IPv6 literal's brackets intact.
        Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) && !head.ends_with(']') => {
            head
        }
        _ => first,
    };
    no_port.trim_end_matches('.').to_ascii_lowercase()
}

async fn fetch_by_id(pool: &PgPool, id: Uuid) -> Result<DomainRow, AppError> {
    sqlx::query_as::<_, DomainRow>(SQL_FETCH_BY_ID)
        .bind(id)
        .fetch_one(pool)
        .await
        .map_err(AppError::from)
}

/// Attempt DNS TXT record lookup for domain verification.
///
/// `_swift-verify.<domain>` carries no A record by design, so an address lookup proves nothing;
/// `dig +short TXT` is the check, and a host without `dig` verifies as "still pending" rather than
/// being marked verified on no evidence.
async fn check_dns_txt(domain: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let lookup_name = format!("_swift-verify.{domain}");
    let output = std::process::Command::new("dig")
        .arg("TXT")
        .arg("+short")
        .arg(&lookup_name)
        .output();
    match output {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            // `dig +short` prints the payload in quotes; compare the token, not the quoting.
            stdout.contains(token)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::normalise_request_host;

    #[test]
    fn host_header_is_reduced_to_the_registrable_spelling() {
        assert_eq!(
            normalise_request_host("Offers.Example.COM:8443"),
            "offers.example.com"
        );
        assert_eq!(
            normalise_request_host("offers.example.com."),
            "offers.example.com"
        );
        assert_eq!(
            normalise_request_host(" a.example, b.example "),
            "a.example"
        );
        assert_eq!(normalise_request_host(""), "");
    }
}
