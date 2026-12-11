//! Where a dead link goes (David, 2026-12-11, kanban t_a3b25c31).
//!
//! A workspace address is a DOOR, never a dead end. Every existing workspace answers three ways:
//!
//! * `redirect_url` set -> `302` to that URL;
//! * `redirect_url` blank -> `302` to [`MARKETING_URL`] (https://incentiveswift.com/);
//! * the same for a dead/unknown path on that workspace, and for a verified custom domain.
//!
//! `/api/*` is never redirected: an unknown API path stays a JSON 404, because a client must see a
//! real answer rather than a page it did not ask for.
//!
//! Validation is here so the REST door, the dashboard and the MCP tool all answer with the same
//! sentence. What a customer types is normalised, not merely checked: `example.com` becomes
//! `https://example.com/`. Refused, in plain words: `javascript:`/`data:` and other non-web
//! schemes, credentials embedded in the URL, and a destination that is this platform's own
//! infrastructure (a loop). A workspace's own host WITH a real path is allowed — that is how a
//! business can point its front door straight at one of its live campaigns; an exact self-redirect
//! is caught at serve time by [`safe_destination`], so a loop can never be saved.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use sqlx::PgPool;
use url::Url;
use uuid::Uuid;

/// The site a blank workspace sends visitors to.
pub const MARKETING_URL: &str = "https://incentiveswift.com/";

/// Normalise one customer answer. `Ok(None)` means "no redirect" (blank clears the field).
pub fn normalise(raw: &str) -> Result<Option<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }

    // Refuse a non-web scheme BEFORE `https://` is prepended. A host:port pair (`example.com:8080`)
    // is not a scheme: the left side contains a dot.
    if let Some((scheme, _)) = raw.split_once(':') {
        let looks_like_scheme = !scheme.is_empty()
            && !scheme.contains('.')
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.');
        if looks_like_scheme {
            let scheme = scheme.to_ascii_lowercase();
            if scheme != "http" && scheme != "https" {
                return Err(
                    "That is not a web address. Type a normal link that starts with http:// or https://."
                        .to_string(),
                );
            }
        }
    }

    let candidate = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else if raw.starts_with("//") {
        return Err("Type the full address, starting with https://.".to_string());
    } else {
        format!("https://{raw}")
    };

    let parsed = Url::parse(&candidate).map_err(|_| {
        "That does not look like a web address. Try something like https://example.com.".to_string()
    })?;

    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(
            "That is not a web address. Type a normal link that starts with http:// or https://."
                .to_string(),
        );
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(
            "A redirect address cannot carry a username or password. Remove them and save again."
                .to_string(),
        );
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "That link has no website in it. Try https://example.com.".to_string())?
        .to_ascii_lowercase();
    if host == "localhost"
        || host.ends_with(".localhost")
        || host == "127.0.0.1"
        || host == "0.0.0.0"
        || host == "::1"
    {
        return Err(
            "Point this at another website — a link back to this server can never arrive."
                .to_string(),
        );
    }
    if !parsed.as_str().is_ascii() {
        return Err("Use a normal web address with plain characters.".to_string());
    }

    // The platform's own service hosts are not a destination: they serve the console or loop.
    // The bare domain and a WORKSPACE host are allowed (the marketing site, or a live campaign).
    let base = crate::subdomains::base_domain();
    if let Some(prefix) = host.strip_suffix(&format!(".{base}")) {
        const SERVICE_HOSTS: &[&str] = &[
            "app", "admin", "api", "mcp", "www", "mail", "inbox", "pmail", "smtp", "imap", "pop",
            "pop3", "cdn", "assets", "static", "status",
        ];
        if SERVICE_HOSTS.contains(&prefix) {
            return Err(
                "Point this at another website — that address is part of IncentiveSwift itself."
                    .to_string(),
            );
        }
    }

    Ok(Some(parsed.to_string()))
}

/// A stored redirect that cannot bounce the visitor back to the page they are on.
///
/// The exact same host AND path is the only certain loop (`/` -> `/`, or `/x` -> `/x`); a
/// same-host redirect to a DIFFERENT path is legitimate and is exactly how a workspace points its
/// front door at one of its own live campaigns.
pub fn safe_destination(raw: &str, request_host: &str, request_path: &str) -> String {
    let Ok(url) = Url::parse(raw) else {
        return MARKETING_URL.to_string();
    };
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    let request_host = request_host.trim_end_matches('.').to_ascii_lowercase();
    if host == request_host && path == request_path {
        return MARKETING_URL.to_string();
    }
    raw.to_string()
}

/// The destination for one request on one workspace: its redirect, else the marketing site.
pub async fn destination_for(
    pool: &PgPool,
    workspace_id: Uuid,
    request_host: &str,
    request_path: &str,
) -> Result<String, sqlx::Error> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT redirect_url FROM workspaces WHERE id = $1")
            .bind(workspace_id)
            .fetch_optional(pool)
            .await?
            .flatten();
    Ok(match raw {
        Some(value) if !value.trim().is_empty() => {
            safe_destination(&value, request_host, request_path)
        }
        _ => MARKETING_URL.to_string(),
    })
}

/// A `302` with the destination in `Location`; never cached, because it is data.
pub fn found(target: &str) -> Response {
    let mut response = StatusCode::FOUND.into_response();
    match HeaderValue::from_str(target) {
        Ok(value) => {
            response.headers_mut().insert(header::LOCATION, value);
        }
        Err(_) => {
            if let Ok(value) = HeaderValue::from_str(MARKETING_URL) {
                response.headers_mut().insert(header::LOCATION, value);
            }
        }
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_domain_becomes_https() {
        assert_eq!(
            normalise("example.com").unwrap().as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(
            normalise("  https://example.com/thank-you  ")
                .unwrap()
                .as_deref(),
            Some("https://example.com/thank-you")
        );
        assert_eq!(normalise("   ").unwrap(), None);
    }

    #[test]
    fn dangerous_or_looping_destinations_are_refused() {
        for bad in [
            "javascript:alert(1)",
            "data:text/html,hi",
            "mailto:someone@example.com",
            "https://user:pass@example.com/",
            "localhost:3000",
            "https://app.incentiveswift.com/x",
            "https://api.incentiveswift.com/",
        ] {
            assert!(normalise(bad).is_err(), "{bad} should be refused");
        }
        // A workspace host with a real path is a legitimate destination.
        assert!(normalise("https://demo.incentiveswift.com/q/live").is_ok());
    }

    #[test]
    fn an_exact_self_redirect_falls_back_to_marketing() {
        assert_eq!(
            safe_destination(
                "https://demo.incentiveswift.com/",
                "demo.incentiveswift.com",
                "/"
            ),
            MARKETING_URL
        );
        assert_eq!(
            safe_destination(
                "https://demo.incentiveswift.com/q/live",
                "demo.incentiveswift.com",
                "/"
            ),
            "https://demo.incentiveswift.com/q/live"
        );
    }
}
