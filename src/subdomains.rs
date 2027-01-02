//! Workspace addresses: `<subdomain>.incentiveswift.com` and the customer's own domain.
//!
//! David, 2026-12-11 (kanban t_a3b25c31 — corrected three times, these are the spec):
//!
//! 1. **A subdomain belongs to a WORKSPACE, not an account.** One business may run several
//!    workspaces and each needs its own address. The home is `workspaces.subdomain`, never
//!    `accounts.subdomain` (that column is the earlier attempt and is no longer authoritative).
//! 2. **The platform domain never hosts a customer campaign.** Every campaign lives on its
//!    workspace's address; a custom domain may sit on top when the plan allows it, and the
//!    workspace address is ALWAYS the fallback.
//! 3. **Onboarding forces "Create your workspace", and the workspace NAME's slug becomes its
//!    subdomain** — "Joe's Gym" suggests `joesgym`, the customer confirms or edits it.
//!
//! # One reader, one writer
//!
//! [`resolve_host`] is the ONE Host → workspace resolver: the player, the gallery, the rules page,
//! the public home and the platform-URL redirect all call it, so they cannot disagree about who a
//! Host is. [`claim_address`] is the ONE place a label is validated, checked for availability and
//! written — the REST console, the console's live availability check and the MCP tools all pass
//! through it (no second implementation).
//!
//! An unknown host resolves to `None` and every caller answers a branded 404 naming nobody. It must
//! never fall back to "the first workspace" or to the platform's own content: that is the class of
//! defect this module exists to prevent.

use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::error::AppError;

/// Labels that can never belong to a workspace. `app`/`admin`/`www`/`api`/`mail`/`inbox` are the
/// infrastructure names; the rest are the fleet's shared vocabulary: a host called `play` or
/// `gallery` would shadow a public page path, and `support`/`billing` read as official mail.
///
/// These are refused to CUSTOMERS by [`validate`]. The platform operator may still grant one to a
/// workspace (`reserved_label_grants`, e.g. `demo`), in which case it resolves like any address.
pub const RESERVED_LABELS: &[&str] = &[
    "app",
    "admin",
    "www",
    "api",
    "mail",
    "inbox",
    "pmail",
    "smtp",
    "imap",
    "pop",
    "pop3",
    "ftp",
    "sftp",
    "status",
    "support",
    "help",
    "billing",
    "quiz",
    "quizzes",
    "demo",
    "mcp",
    "cdn",
    "assets",
    "static",
    "blog",
    "docs",
    "dev",
    "staging",
    "test",
    "secure",
    "login",
    "signup",
    "account",
    "accounts",
    "dashboard",
    "console",
    "ns1",
    "ns2",
    "ns3",
    "autodiscover",
    "calendar",
    "cpanel",
    "webmail",
    "shop",
    "store",
    "pay",
    "payments",
    "go",
    "link",
    "links",
    "my",
    "beta",
    "vpn",
    "dns",
    "mx",
    "email",
    "news",
    "media",
    "analytics",
    "track",
    "tracking",
    "forms",
    "form",
    "play",
    "gallery",
    "rules",
    "embed",
    "widget",
    "pricing",
    "terms",
    "privacy",
    "legal",
    "about",
    "contact",
];

/// The labels that stay platform infrastructure even when a row exists in the database. Everything
/// else — including a granted reserved name like `demo` — is resolved through the database, so an
/// operator grant actually serves.
const INFRASTRUCTURE_LABELS: &[&str] = &[
    "app",
    "admin",
    "www",
    "api",
    "mail",
    "inbox",
    "pmail",
    "smtp",
    "imap",
    "pop",
    "pop3",
    "ftp",
    "sftp",
    "status",
    "mcp",
    "cdn",
    "assets",
    "static",
    "ns1",
    "ns2",
    "ns3",
    "autodiscover",
    "webmail",
    "cpanel",
    "dns",
    "mx",
    "vpn",
    "secure",
];

/// The suffix a workspace address lives under.
pub fn base_domain() -> String {
    std::env::var("TENANT_BASE_DOMAIN")
        .ok()
        .map(|v| v.trim().trim_matches('.').to_ascii_lowercase())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "incentiveswift.com".to_string())
}

/// The ONE host that serves every workspace's public pages (David, 2027-01-01): the workspace
/// username is the FIRST PATH SEGMENT — `https://go.incentiveswift.com/<username>/...`.
///
/// One exact name (no wildcard, no wildcard certificate). It can be changed per-install with the
/// `WORKSPACE_HOST` env var; the default is `go.` in front of the platform domain.
pub fn workspace_host() -> String {
    std::env::var("WORKSPACE_HOST")
        .ok()
        .map(|v| v.trim().trim_matches('.').to_ascii_lowercase())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("go.{}", base_domain()))
}

/// Is this the ONE workspace host (where the username is the first path segment)?
pub fn is_workspace_host(host: &str) -> bool {
    crate::db::domains::normalise_request_host(host) == workspace_host()
}

/// The live URL of a workspace: the ONE workspace host plus the username as the first path
/// segment (David, 2027-01-01) — `https://go.incentiveswift.com/<username>`.
pub fn url_for(label: &str) -> String {
    format!("https://{}/{}", workspace_host(), label.trim_matches('/'))
}

/// The canonical public URL of one campaign: the workspace address plus its path. This is what the
/// console prints, what a share copies, and what the platform URL redirects to.
pub fn campaign_url(label: &str, mechanic: &str, path: &str) -> String {
    format!(
        "https://{}/{}{}",
        workspace_host(),
        label.trim_matches('/'),
        crate::campaign_paths::public_path(mechanic, path)
    )
}

/// The suffix of the surface ALIAS host. The canonical tablet address is the workspace host's own
/// `/surface/` folder (`https://<label>.<base>/surface/<campaign-path>`); the `-surface` host still
/// answers and redirects there, so a tablet already pointed at it does not break.
pub const SURFACE_SUFFIX: &str = "-surface";

/// The path folder the SURFACE (kiosk) page lives under on a workspace host or a custom domain:
/// `https://<host>/surface/<campaign-path>`. One shape on every host, so the tablet address is the
/// same whichever address the business uses.
pub const SURFACE_FOLDER: &str = "surface";

/// The ALIAS host of a workspace's surface (kiosk mode). Deprecated as a canonical address: it
/// answers and 301s to the `/surface/` folder on the workspace host (see `public_fallback`).
pub fn surface_url_for(label: &str) -> String {
    format!("https://{}{}.{}", label, SURFACE_SUFFIX, base_domain())
}

/// The canonical tablet address of a campaign on a given host: `https://<host>/surface/<path>`.
/// `host` is the workspace host or a verified custom domain (no scheme, no trailing slash).
pub fn surface_address(host: &str, path: &str) -> String {
    format!(
        "https://{}/surface/{}",
        host.trim_end_matches('.').trim_matches('/'),
        path.trim_matches('/')
    )
}

/// The workspace label a surface host answers for, when `host` is exactly
/// `<label>-surface.<base>`. `None` for any other host (including a bare `-surface`).
pub fn surface_base_label(host: &str) -> Option<String> {
    let label = platform_label(host)?;
    let base = label.strip_suffix(SURFACE_SUFFIX)?;
    if base.is_empty() {
        return None;
    }
    Some(base.to_string())
}

/// Reduce what a customer typed to the label alone: a full URL, a bare host, or just the label all
/// become the same string, then validate it.
pub fn validate(raw: &str) -> Result<String, String> {
    validate_inner(raw, false)
}

/// The operator's door: same shape rules, reserved words allowed (they are granted by a row).
pub fn validate_granted(raw: &str) -> Result<String, String> {
    validate_inner(raw, true)
}

fn validate_inner(raw: &str, allow_reserved: bool) -> Result<String, String> {
    let mut label = raw.trim().to_ascii_lowercase();
    if let Some((_, rest)) = label.split_once("//") {
        label = rest.to_string();
    }
    label = label
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_string();
    label = label.split(':').next().unwrap_or("").to_string();
    let base = base_domain();
    if let Some(prefix) = label.strip_suffix(&format!(".{base}")) {
        label = prefix.to_string();
    }
    label = label.trim_matches('.').to_string();
    // A customer may paste a business name rather than a slug; normalise the friendly separators
    // the same way the campaign path does, then apply the strict rules to the result.
    label = label
        .chars()
        .map(|c| match c {
            ' ' | '_' | '\'' | '\u{2019}' => '-',
            other => other,
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");

    if label.is_empty() {
        return Err("Type the address you want. It becomes your own link.".to_string());
    }
    if label.len() < 3 {
        return Err("Your address needs at least 3 characters.".to_string());
    }
    if label.len() > 30 {
        return Err("Your address can be at most 30 characters.".to_string());
    }
    if !label
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("Use only letters, numbers and hyphens — no spaces or symbols.".to_string());
    }
    if label.starts_with('-') || label.ends_with('-') {
        return Err("Your address cannot start or end with a hyphen.".to_string());
    }
    // A `-surface` label is the derived tablet host, never a claimable address — for customers AND
    // for an operator grant, so `<label>-surface.<base>` stays unambiguous.
    if label.ends_with(SURFACE_SUFFIX) {
        return Err(
            "That address is kept for the tablet surface. Please choose another one.".to_string(),
        );
    }
    if !allow_reserved && RESERVED_LABELS.contains(&label.as_str()) {
        return Err(
            "That address is kept for the platform. Please choose another one.".to_string(),
        );
    }
    Ok(label)
}

/// The address suggested from a workspace NAME. David's rule: the name's slug BECOMES the
/// subdomain — "Joe's Gym" suggests `joesgym` (apostrophe and space dropped, not turned into
/// hyphens), and the customer confirms or edits it.
pub fn suggest(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().to_ascii_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        }
    }
    let base: String = out.chars().take(30).collect();
    if base.is_empty() {
        return "my-workspace".to_string();
    }
    if base.len() < 3 {
        return format!("{base}-app");
    }
    if RESERVED_LABELS.contains(&base.as_str()) {
        let capped: String = base.chars().take(25).collect();
        return format!("{capped}-app");
    }
    if base.ends_with(SURFACE_SUFFIX) {
        let capped: String = base.chars().take(24).collect();
        return format!("{capped}-app");
    }
    base
}

/// Is `label` free? `exclude` is the caller's own workspace, so saving an unchanged address is not
/// a conflict with itself. Checks the workspace that already answers it AND a reserved-name grant.
pub async fn available(
    pool: &PgPool,
    label: &str,
    exclude: Option<Uuid>,
) -> Result<bool, AppError> {
    let taken: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workspaces \
          WHERE lower(subdomain) = $1 AND ($2::uuid IS NULL OR id <> $2) LIMIT 1",
    )
    .bind(label)
    .bind(exclude)
    .fetch_optional(pool)
    .await?;
    if taken.is_some() {
        return Ok(false);
    }
    let granted: Option<Uuid> = sqlx::query_scalar(
        "SELECT workspace_id FROM reserved_label_grants \
          WHERE lower(label) = $1 AND ($2::uuid IS NULL OR workspace_id <> $2) LIMIT 1",
    )
    .bind(label)
    .bind(exclude)
    .fetch_optional(pool)
    .await?;
    Ok(granted.is_none())
}

/// One workspace's address row.
#[derive(Debug, Clone)]
pub struct WorkspaceAddress {
    pub workspace_id: Uuid,
    pub tenant_id: Uuid,
    pub name: String,
    pub subdomain: Option<String>,
}

pub async fn address_for_workspace(
    pool: &PgPool,
    workspace_id: Uuid,
) -> Result<Option<WorkspaceAddress>, AppError> {
    let row = sqlx::query("SELECT id, tenant_id, name, subdomain FROM workspaces WHERE id = $1")
        .bind(workspace_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| WorkspaceAddress {
        workspace_id: r.get("id"),
        tenant_id: r.get("tenant_id"),
        name: r.get("name"),
        subdomain: r.get("subdomain"),
    }))
}

/// The whole address picture for one workspace: what it has, what we would suggest, whether the
/// suggestion is free, the live URL, and whether the account's PLAN row allows a custom domain.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AddressInfo {
    pub workspace_id: Uuid,
    pub workspace_name: String,
    pub subdomain: Option<String>,
    pub suggestion: String,
    pub available: bool,
    pub url: Option<String>,
    pub base_domain: String,
    pub custom_domains_allowed: bool,
    pub plan_name: Option<String>,
    /// True when this workspace holds the label through an operator grant (a reserved name).
    pub reserved_grant: bool,
}

pub async fn info(
    pool: &PgPool,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<AddressInfo, AppError> {
    let row = sqlx::query(
        "SELECT w.name, w.subdomain, pt.name AS plan_name, \
                COALESCE(pt.custom_domain_allowed, false) AS custom_domains_allowed \
           FROM workspaces w \
           JOIN accounts a ON a.id = w.tenant_id \
           LEFT JOIN plan_tiers pt ON pt.id = a.plan_tier_id \
          WHERE w.id = $1 AND w.tenant_id = $2",
    )
    .bind(workspace_id)
    .bind(tenant_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Workspace not found.".to_string()))?;

    let name: String = row.get("name");
    let subdomain: Option<String> = row.get("subdomain");
    let plan_name: Option<String> = row.get("plan_name");
    let custom_domains_allowed: bool = row.get("custom_domains_allowed");

    let suggestion = subdomain.clone().unwrap_or_else(|| suggest(&name));
    let available = if subdomain.is_some() {
        true
    } else {
        available(pool, &suggestion, Some(workspace_id)).await?
    };
    let reserved_grant = match subdomain.as_deref() {
        Some(label) => {
            RESERVED_LABELS.contains(&label) && granted_to(pool, label, workspace_id).await?
        }
        None => false,
    };

    Ok(AddressInfo {
        workspace_id,
        workspace_name: name,
        url: subdomain.as_deref().map(url_for),
        subdomain,
        suggestion,
        available,
        base_domain: base_domain(),
        custom_domains_allowed,
        plan_name,
        reserved_grant,
    })
}

/// Does this workspace hold `label` through a grant row?
async fn granted_to(pool: &PgPool, label: &str, workspace_id: Uuid) -> Result<bool, AppError> {
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM reserved_label_grants WHERE lower(label) = $1 AND workspace_id = $2",
    )
    .bind(label)
    .bind(workspace_id)
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}

/// The CURRENT username of the workspace that USED to answer to `label` (an old subdomain or an
/// old folder, kept in `workspace_username_history`). `None` when the label was never anyone's.
pub async fn username_for_old_label(
    pool: &PgPool,
    label: &str,
) -> Result<Option<String>, AppError> {
    let row: Option<String> = sqlx::query_scalar(
        "SELECT w.subdomain FROM workspace_username_history h            JOIN workspaces w ON w.id = h.workspace_id           WHERE lower(h.label) = lower($1) AND w.subdomain IS NOT NULL LIMIT 1",
    )
    .bind(label.trim())
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

/// The ONE writer: validate, check availability, store. Returns the label now stored.
///
/// A reserved word is refused for a customer in plain words; it is accepted only when the operator
/// has already granted it to THIS workspace. The caller is told which sentence to show, never a
/// status code.
pub async fn claim_address(
    pool: &PgPool,
    tenant_id: Uuid,
    workspace_id: Uuid,
    raw: &str,
) -> Result<String, AppError> {
    let owned =
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM workspaces WHERE id = $1 AND tenant_id = $2")
            .bind(workspace_id)
            .bind(tenant_id)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Workspace not found.".to_string()))?;
    debug_assert_eq!(owned, workspace_id);

    // Try the customer rules first. If the word is reserved, it may still be legitimate when the
    // platform has granted that exact name to this workspace.
    let label = match validate(raw) {
        Ok(l) => l,
        Err(refusal) => {
            let lowered = raw.trim().trim_matches('/').to_ascii_lowercase();
            let base = base_domain();
            let candidate = lowered
                .strip_suffix(&format!(".{base}"))
                .unwrap_or(&lowered)
                .to_string();
            if RESERVED_LABELS.contains(&candidate.as_str())
                && granted_to(pool, &candidate, workspace_id).await?
            {
                validate_granted(raw).map_err(AppError::BadRequest)?
            } else {
                return Err(AppError::BadRequest(refusal));
            }
        }
    };

    if !available(pool, &label, Some(workspace_id)).await? {
        return Err(AppError::Conflict(
            "That address is already taken. Try another one.".to_string(),
        ));
    }

    // The label this workspace answered to before (if any) is kept as an OLD username, so a link
    // that names it still moves to the current address in one hop.
    let previous: Option<String> =
        sqlx::query_scalar::<_, Option<String>>("SELECT subdomain FROM workspaces WHERE id = $1")
            .bind(workspace_id)
            .fetch_optional(pool)
            .await?
            .flatten()
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty());

    let res = sqlx::query("UPDATE workspaces SET subdomain = $1, updated_at = now() WHERE id = $2")
        .bind(&label)
        .bind(workspace_id)
        .execute(pool)
        .await;
    if let Err(e) = res {
        if let sqlx::Error::Database(db_err) = &e {
            if matches!(
                db_err.constraint(),
                Some("workspaces_subdomain_lower_key") | Some("workspaces_subdomain_shape")
            ) {
                return Err(AppError::Conflict(
                    "That address is already taken. Try another one.".to_string(),
                ));
            }
        }
        return Err(e.into());
    }
    // Bookkeeping for the rename: the previous username now points at this workspace (an old link
    // 301s to the new address), and a previously used label that is being re-claimed is no longer
    // an "old" one.
    if let Some(old) = previous {
        if old != label {
            let _ = sqlx::query(
                "INSERT INTO workspace_username_history (label, workspace_id, tenant_id)                  VALUES ($1, $2, $3)                  ON CONFLICT (label) DO UPDATE SET workspace_id = EXCLUDED.workspace_id,                                                    tenant_id = EXCLUDED.tenant_id",
            )
            .bind(&old)
            .bind(workspace_id)
            .bind(tenant_id)
            .execute(pool)
            .await;
        }
    }
    let _ = sqlx::query("DELETE FROM workspace_username_history WHERE lower(label) = lower($1)")
        .bind(&label)
        .execute(pool)
        .await;
    Ok(label)
}

/// The sentence every write path uses when the workspace has not chosen an address yet. David's
/// decision: a campaign cannot be created before the workspace is set up, and the refusal must say
/// what to do rather than print a status code.
pub const ADDRESS_REQUIRED_SENTENCE: &str =
    "Create your workspace first — every quiz and campaign lives on your workspace's own link. Give it a name and an address, then come back.";

/// Refuse the caller until the workspace has an address. Returns the label when it does.
pub async fn require_address(pool: &PgPool, workspace_id: Uuid) -> Result<String, AppError> {
    let label: Option<String> =
        sqlx::query_scalar("SELECT subdomain FROM workspaces WHERE id = $1")
            .bind(workspace_id)
            .fetch_optional(pool)
            .await?
            .flatten();
    match label {
        Some(label) if !label.trim().is_empty() => Ok(label),
        _ => Err(AppError::Conflict(ADDRESS_REQUIRED_SENTENCE.to_string())),
    }
}

/// A host that resolved to a workspace.
#[derive(Debug, Clone)]
pub struct ServedWorkspace {
    pub workspace_id: Uuid,
    pub tenant_id: Uuid,
    /// The host that resolved (the workspace address or the customer's own domain).
    pub host: String,
    /// The workspace label on the platform suffix, when the host was one.
    pub label: Option<String>,
    /// True when the host was the workspace's SURFACE host (`<label>-surface.<base>`).
    pub is_surface: bool,
}

/// The single label in front of the platform suffix, if `host` is exactly `<one-label>.<base>`.
pub fn platform_label(host: &str) -> Option<String> {
    let host = crate::db::domains::normalise_request_host(host);
    if host == base_domain() {
        return None;
    }
    let prefix = host.strip_suffix(&format!(".{}", base_domain()))?;
    if prefix.is_empty() || prefix.contains('.') {
        return None;
    }
    Some(prefix.to_string())
}

/// Is this one of the platform's own hosts? The bare suffix, `www.`, and the infrastructure labels.
/// A granted reserved name (`demo`) is NOT platform infrastructure: it resolves through the
/// database so the operator's grant actually serves.
pub fn is_platform_host(host: &str) -> bool {
    let host = crate::db::domains::normalise_request_host(host);
    let base = base_domain();
    if host == base || host == format!("www.{base}") || host == "localhost" || host == "127.0.0.1" {
        return true;
    }
    match host.strip_suffix(&format!(".{base}")) {
        Some(prefix) => prefix.is_empty() || INFRASTRUCTURE_LABELS.contains(&prefix),
        None => false,
    }
}

/// **The one resolver.** Host → workspace, for every public page.
///
/// Order is deliberate: a workspace address on our own suffix wins, then an operator-granted
/// reserved label, then a verified custom domain. A suffix label nobody holds is still checked
/// against `custom_domains`, so a customer may attach `offers.incentiveswift.com` as their own.
pub async fn resolve_host(
    pool: &PgPool,
    raw_host: &str,
) -> Result<Option<ServedWorkspace>, AppError> {
    let host = crate::db::domains::normalise_request_host(raw_host);
    if host.is_empty() || is_platform_host(&host) {
        return Ok(None);
    }
    if let Some(label) = platform_label(&host) {
        // The SURFACE host: `<label>-surface.<base>` serves the SAME workspace in kiosk mode, so a
        // tablet opens one stable address on its own subdomain. A surface host whose base label
        // nobody holds is a dead link, never a workspace of its own.
        if let Some(base) = label.strip_suffix(SURFACE_SUFFIX) {
            if base.is_empty() {
                return Ok(None);
            }
            if let Some(ws) = workspace_for_label(pool, base).await? {
                return Ok(Some(ServedWorkspace {
                    workspace_id: ws.0,
                    tenant_id: ws.1,
                    host: host.clone(),
                    label: Some(base.to_string()),
                    is_surface: true,
                }));
            }
            return Ok(None);
        }
        if let Some(ws) = workspace_for_label(pool, &label).await? {
            return Ok(Some(ServedWorkspace {
                workspace_id: ws.0,
                tenant_id: ws.1,
                host: host.clone(),
                label: Some(label),
                is_surface: false,
            }));
        }
    }
    if let Some(served) = crate::db::domains::active_host(pool, &host).await? {
        let workspace_id = match served.workspace_id {
            Some(w) => w,
            None => match default_workspace(pool, served.tenant_id).await? {
                Some(w) => w,
                None => return Ok(None),
            },
        };
        return Ok(Some(ServedWorkspace {
            workspace_id,
            tenant_id: served.tenant_id,
            host: served.domain,
            label: None,
            is_surface: false,
        }));
    }
    Ok(None)
}

/// A workspace that answers `label` — through its own column or an operator grant.
pub async fn workspace_for_label(
    pool: &PgPool,
    label: &str,
) -> Result<Option<(Uuid, Uuid)>, AppError> {
    let row = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, tenant_id FROM workspaces WHERE lower(subdomain) = lower($1) LIMIT 1",
    )
    .bind(label)
    .fetch_optional(pool)
    .await?;
    if row.is_some() {
        return Ok(row);
    }
    let granted = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT w.id, w.tenant_id FROM reserved_label_grants g \
           JOIN workspaces w ON w.id = g.workspace_id \
          WHERE lower(g.label) = lower($1) LIMIT 1",
    )
    .bind(label)
    .fetch_optional(pool)
    .await?;
    Ok(granted)
}

/// The account's default workspace (the one a new session opens on). Used to give an older custom
/// domain a home when its row predates workspace mapping.
pub async fn default_workspace(pool: &PgPool, tenant_id: Uuid) -> Result<Option<Uuid>, AppError> {
    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workspaces WHERE tenant_id = $1 \
          ORDER BY is_default DESC, created_at ASC LIMIT 1",
    )
    .bind(tenant_id)
    .fetch_optional(pool)
    .await?;
    Ok(id)
}

/// The request's own host, preferring the proxy's `X-Forwarded-Host`.
pub fn request_host(headers: &axum::http::HeaderMap) -> String {
    headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(axum::http::header::HOST))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_name_becomes_its_slug() {
        assert_eq!(suggest("Joe's Gym"), "joesgym");
        assert_eq!(suggest("Downtown Store"), "downtownstore");
        assert_eq!(suggest("  Café 24  "), "caf24");
        assert_eq!(suggest(""), "my-workspace");
        assert_eq!(suggest("A"), "a-app");
        // A reserved word as a name must not suggest an unclaimable address.
        assert_eq!(suggest("demo"), "demo-app");
    }

    #[test]
    fn validate_keeps_the_shape_rules() {
        assert_eq!(validate("Joe's Gym").unwrap(), "joe-s-gym");
        assert!(validate("ab").is_err());
        assert!(validate("Admin").is_err());
        // Underscores are a friendly separator, not a shape: the customer may paste a business name
        // and the console's live preview shows the normalised slug before Save. The strict rules
        // below apply to the RESULT, which is what reaches the unique index and the DB CHECK.
        assert_eq!(validate("a_b").unwrap(), "a-b");
        // A character that is not a separator is still refused outright.
        assert!(validate("a@b").is_err());
    }
}
