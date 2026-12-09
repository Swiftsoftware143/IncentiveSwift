//! Tenant addresses: `<subdomain>.incentiveswift.com` and the customer's own domain.
//!
//! David, 2026-12-08: "IncentiveSwift should be just like the other software and have subdomains for
//! each user so we don't run out of urls". Before this module the app had exactly ONE public shape —
//! `app.incentiveswift.com/q/<slug>` — so every campaign a customer ran lived on the platform's own
//! host and the console had no address to show them.
//!
//! # The two halves, one reader
//!
//! 1. **The platform suffix.** `<label>.incentiveswift.com` resolves by
//!    `accounts.subdomain` (case-insensitive, unique). A label on the reserved list can never be a
//!    tenant, because those labels are infrastructure (`app`, `admin`, `api`, `mail`, …) — a
//!    customer who picked `admin` would be sold the operator console's own address.
//! 2. **The customer's own domain.** A Host that is not the platform suffix (or a suffix label
//!    nobody holds) is looked up in `custom_domains`, verified + active rows only — the same reader
//!    the console's Domains screen writes.
//!
//! Both answers are [`crate::db::domains::ServedHost`]-shaped: the tenant id and the host that
//! resolved. [`tenant_for_host`] is the ONE resolver every public page calls, so the quiz player,
//! the gallery, the rules page and the public home cannot disagree about who a Host is.
//!
//! # Unknown hosts
//!
//! An unknown host resolves to `None` and every caller answers a branded 404. It must never fall
//! back to "the first account" or to the platform's own content: that would make one customer's
//! host serve another customer's pages, which is the class of defect this module exists to prevent.

use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;

/// Labels that can never belong to a tenant. `app`/`admin`/`www`/`api`/`mail`/`inbox` are the
/// infrastructure names David named; the rest are the fleet's shared vocabulary: a customer host
/// called `play` or `gallery` would shadow a public page path, and `support`/`billing` read as
/// official SwiftSoftware mail.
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

/// The suffix a tenant address lives under. An override exists for a second environment, but the
/// product's own suffix is the default and the served link always prints it.
pub fn base_domain() -> String {
    std::env::var("TENANT_BASE_DOMAIN")
        .ok()
        .map(|v| v.trim().trim_matches('.').to_ascii_lowercase())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "incentiveswift.com".to_string())
}

/// The live URL a customer shares for `label`.
pub fn url_for(label: &str) -> String {
    format!("https://{}.{}", label, base_domain())
}

/// Reduce what a customer typed to the label alone: a full URL, a bare host, or just the label all
/// become the same string. Then validate it.
///
/// The refusals are written as sentences because the console prints them verbatim next to the
/// field; a status code alone tells a customer nothing about what to change.
pub fn validate(raw: &str) -> Result<String, String> {
    let mut label = raw.trim().to_ascii_lowercase();
    // A pasted URL: keep the host part, then drop a port.
    if let Some((_, rest)) = label.split_once("//") {
        label = rest.to_string();
    }
    label = label
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_string();
    label = label.split(':').next().unwrap_or("").to_string();
    // A pasted full tenant host: keep only the label in front of our own suffix.
    let base = base_domain();
    if let Some(prefix) = label.strip_suffix(&format!(".{base}")) {
        label = prefix.to_string();
    }
    label = label.trim_matches('.').to_string();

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
    if RESERVED_LABELS.contains(&label.as_str()) {
        return Err(
            "That address is kept for the platform. Please choose another one.".to_string(),
        );
    }
    Ok(label)
}

/// A customer-facing suggestion derived from the workspace name. The customer confirms or edits it —
/// David, 2026-12-08: "auto-suggest from their business name, they confirm or edit."
pub fn suggest(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in name.trim().to_ascii_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let base: String = out.trim_matches('-').chars().take(30).collect();
    let base = base.trim_matches('-').to_string();
    if base.is_empty() {
        return "my-workspace".to_string();
    }
    if base.len() < 3 {
        return format!("{base}-app");
    }
    if RESERVED_LABELS.contains(&base.as_str()) {
        let capped: String = base.chars().take(21).collect();
        return format!("{}-workspace", capped.trim_end_matches('-'));
    }
    base
}

/// Is `label` free? `exclude` is the caller's own account, so saving an unchanged address is not a
/// conflict with itself.
pub async fn available(
    pool: &PgPool,
    label: &str,
    exclude: Option<Uuid>,
) -> Result<bool, AppError> {
    let taken: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM accounts WHERE lower(subdomain) = $1 AND ($2::uuid IS NULL OR id <> $2) LIMIT 1",
    )
    .bind(label)
    .bind(exclude)
    .fetch_optional(pool)
    .await?;
    Ok(taken.is_none())
}

pub async fn get_for_account(pool: &PgPool, account_id: Uuid) -> Result<Option<String>, AppError> {
    let row: Option<Option<String>> =
        sqlx::query_scalar("SELECT subdomain FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_optional(pool)
            .await?;
    Ok(row.flatten())
}

/// Save the caller's address. Validates, refuses a taken label in words, and returns the label that
/// is now stored (the request path and the MCP door both come through here, so the sentences cannot
/// drift between them).
pub async fn set_for_account(
    pool: &PgPool,
    account_id: Uuid,
    raw: &str,
) -> Result<String, AppError> {
    let label = validate(raw).map_err(AppError::BadRequest)?;
    if !available(pool, &label, Some(account_id)).await? {
        return Err(AppError::Conflict(
            "That address is already taken. Try another one.".to_string(),
        ));
    }
    let res = sqlx::query("UPDATE accounts SET subdomain = $1 WHERE id = $2")
        .bind(&label)
        .bind(account_id)
        .execute(pool)
        .await;
    if let Err(e) = res {
        if let sqlx::Error::Database(db_err) = &e {
            if matches!(
                db_err.constraint(),
                Some("accounts_subdomain_lower_key") | Some("accounts_subdomain_shape")
            ) {
                return Err(AppError::Conflict(
                    "That address is already taken. Try another one.".to_string(),
                ));
            }
        }
        return Err(e.into());
    }
    Ok(label)
}

/// The whole address picture for one account: what they have, what we would suggest, whether the
/// suggestion is free, the live URL, and whether their PLAN row allows a custom domain.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AddressInfo {
    pub subdomain: Option<String>,
    pub suggestion: String,
    pub available: bool,
    pub url: Option<String>,
    pub base_domain: String,
    pub custom_domains_allowed: bool,
    pub plan_name: Option<String>,
}

pub async fn info(pool: &PgPool, account_id: Uuid) -> Result<AddressInfo, AppError> {
    let row = sqlx::query(
        "SELECT a.name, a.subdomain, pt.name AS plan_name, \
                COALESCE(pt.custom_domain_allowed, false) AS custom_domains_allowed \
           FROM accounts a LEFT JOIN plan_tiers pt ON pt.id = a.plan_tier_id \
          WHERE a.id = $1",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;

    let name: String = row.get("name");
    let subdomain: Option<String> = row.get("subdomain");
    let plan_name: Option<String> = row.get("plan_name");
    let custom_domains_allowed: bool = row.get("custom_domains_allowed");

    let suggestion = subdomain.clone().unwrap_or_else(|| suggest(&name));
    let available = if subdomain.is_some() {
        true
    } else {
        available(pool, &suggestion, Some(account_id)).await?
    };

    Ok(AddressInfo {
        url: subdomain.as_deref().map(url_for),
        subdomain,
        suggestion,
        available,
        base_domain: base_domain(),
        custom_domains_allowed,
        plan_name,
    })
}

/// The sentence every write path uses when the account has not chosen an address yet. David's
/// decision (2026-12-08): a campaign cannot be created before the address is saved, and the refusal
/// must say what to do rather than print a status code.
pub const ADDRESS_REQUIRED_SENTENCE: &str =
    "Choose your address first — every quiz and campaign lives on your own link.";

/// Refuse the caller until they have an address. Returns the label when they do.
pub async fn require_address(pool: &PgPool, account_id: Uuid) -> Result<String, AppError> {
    match get_for_account(pool, account_id).await? {
        Some(label) => Ok(label),
        None => Err(AppError::Conflict(ADDRESS_REQUIRED_SENTENCE.to_string())),
    }
}

/// A host that resolved to a tenant.
#[derive(Debug, Clone)]
pub struct ServedTenant {
    pub tenant_id: Uuid,
    /// The host that resolved (the tenant address or the customer's own domain).
    pub host: String,
}

/// The label in front of the platform suffix, if `host` is exactly `<one-label>.<base>` and the
/// label could be a tenant. Infrastructure labels answer `None` so they can never be shadowed.
pub fn platform_label(host: &str) -> Option<String> {
    let host = crate::db::domains::normalise_request_host(host);
    let base = base_domain();
    let prefix = host.strip_suffix(&format!(".{base}"))?;
    if prefix.is_empty() || prefix.contains('.') {
        return None;
    }
    if RESERVED_LABELS.contains(&prefix) {
        return None;
    }
    Some(prefix.to_string())
}

/// Is this one of the platform's own hosts? Anything on the bare suffix (or `www.`) and every
/// reserved label is platform infrastructure.
pub fn is_platform_host(host: &str) -> bool {
    let host = crate::db::domains::normalise_request_host(host);
    let base = base_domain();
    if host == base || host == format!("www.{base}") || host == "localhost" || host == "127.0.0.1" {
        return true;
    }
    match host.strip_suffix(&format!(".{base}")) {
        Some(prefix) => prefix.is_empty() || RESERVED_LABELS.contains(&prefix),
        None => false,
    }
}

/// **The one resolver.** Host -> tenant, for every public page.
///
/// Order is deliberate: a tenant address on our own suffix wins (the customer chose it), then a
/// verified custom domain, then `None`. A suffix label nobody holds is still checked against
/// `custom_domains`, so a customer may attach `offers.incentiveswift.com` as their own domain.
pub async fn tenant_for_host(
    pool: &PgPool,
    raw_host: &str,
) -> Result<Option<ServedTenant>, AppError> {
    let host = crate::db::domains::normalise_request_host(raw_host);
    if host.is_empty() || is_platform_host(&host) {
        return Ok(None);
    }
    if let Some(label) = platform_label(&host) {
        let found: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM accounts WHERE lower(subdomain) = $1 LIMIT 1")
                .bind(&label)
                .fetch_optional(pool)
                .await?;
        if let Some(id) = found {
            return Ok(Some(ServedTenant {
                tenant_id: id,
                host: host.clone(),
            }));
        }
    }
    if let Some(served) = crate::db::domains::active_host(pool, &host).await? {
        return Ok(Some(ServedTenant {
            tenant_id: served.tenant_id,
            host: served.domain,
        }));
    }
    Ok(None)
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

// `Row::get` needs the trait in scope for the `info` query above.
use sqlx::Row as _;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_lowercased_and_urls_are_salvaged() {
        assert_eq!(validate("  Fitness-Demo ").unwrap(), "fitness-demo");
        assert_eq!(
            validate("https://Fitness-Demo.incentiveswift.com/quiz?x=1").unwrap(),
            "fitness-demo"
        );
        assert_eq!(
            validate("fitness-demo.incentiveswift.com:443").unwrap(),
            "fitness-demo"
        );
    }

    #[test]
    fn shape_and_reserved_words_are_refused_in_words() {
        assert!(validate("ab").unwrap_err().contains("at least 3"));
        assert!(validate("-lead").unwrap_err().contains("hyphen"));
        assert!(validate("bad_name")
            .unwrap_err()
            .contains("letters, numbers"));
        assert!(validate("admin")
            .unwrap_err()
            .contains("kept for the platform"));
        assert!(validate("mail").is_err());
        assert!(validate(&"a".repeat(31))
            .unwrap_err()
            .contains("at most 30"));
    }

    #[test]
    fn suggestions_are_safe_labels() {
        assert_eq!(suggest("Fitness Demo"), "fitness-demo");
        assert_eq!(suggest("  Guthrie's Coffee & Co. "), "guthrie-s-coffee-co");
        assert_eq!(suggest("App"), "app-workspace");
        assert!(suggest("Ab").len() >= 3);
        assert_eq!(suggest(""), "my-workspace");
        assert!(validate(&suggest("Admin")).is_ok());
        assert!(validate(&suggest("Fitness Demo")).is_ok());
    }

    #[test]
    fn platform_labels_and_hosts_are_separated_from_tenant_hosts() {
        assert_eq!(
            platform_label("Fitness-Demo.incentiveswift.com"),
            Some("fitness-demo".into())
        );
        assert_eq!(platform_label("admin.incentiveswift.com"), None);
        assert_eq!(platform_label("a.b.incentiveswift.com"), None);
        assert_eq!(platform_label("example.com"), None);
        assert!(is_platform_host("app.incentiveswift.com"));
        assert!(is_platform_host("incentiveswift.com"));
        assert!(is_platform_host("www.incentiveswift.com"));
        assert!(!is_platform_host("fitness-demo.incentiveswift.com"));
        assert!(!is_platform_host("offers.example.com"));
    }
}
