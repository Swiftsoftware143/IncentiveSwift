//! Account-scoped internal campaign list for a sibling app (kanban t_28ecf461).
//!
//! CoreSwift's automation builder offers the connected account's IncentiveSwift campaigns in a
//! dropdown (campaign name -> linked name in an email/SMS step). It runs server-to-server and
//! holds the account's OWN IncentiveSwift API key, so it needs a list it can read with that key
//! that carries only what a link needs: the stable campaign id, the name, the public URL a
//! recipient would land on, and the status.
//!
//! # Why this is not `GET /api/v1/campaigns`
//!
//! The console list answers the FULL `Campaign` row — `config` and `delivery_config` carry the
//! tenant's provider credentials (see `security::public_projection`) and the row also carries
//! `account_id` / `workspace_id` / `tenant_id`. None of that belongs in a cross-app payload.
//! This door is a fixed projection: id, name, slug, url, status, ends_at.
//!
//! # The credential is the account
//!
//! The connected account's IncentiveSwift API key (`is_key_…`, minted by `POST /api/v1/api-keys`)
//! is presented either as `x-internal-key` (the header the other `/api/v1/internal/*` doors use)
//! or as `Authorization: Bearer`. Either way `security::auth::validate_api_key` resolves it to
//! ONE account and the query is filtered by that account — never a cross-account list.
//!
//! The app's shared `INTERNAL_SYNC_KEY` is deliberately REFUSED here: it names no account, so
//! accepting it would mean either a cross-account list or a caller-supplied account id — both
//! forbidden. `security::route_policy` lists this path in `PUBLIC_METHOD_ROUTES` (GET only)
//! because this handler IS its own credential boundary, exactly like `/mcp`.
//!
//! # Statuses
//!
//! `?status=active` (the default) returns only rows whose status is `active`. `?status=all`
//! returns every status of the caller's account so the sibling app can notice a campaign that was
//! paused or left in draft (an "ended" campaign) and pause its own message instead of sending a
//! dead link. A comma list (`active,paused`) is accepted; an unknown word is a 400 naming the
//! vocabulary (`active`, `paused`, `draft`, `all`).

use axum::extract::{Query, State};
use axum::http::header::AUTHORIZATION;
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::error::AppError;
use crate::state::AppState;

/// Query for `GET /api/v1/internal/campaigns`.
#[derive(Debug, Default, Deserialize)]
pub struct InternalCampaignsQuery {
    /// Absent/blank = `active`; `all` = every status; otherwise a comma list of known statuses.
    pub status: Option<String>,
}

/// The campaign status vocabulary this app writes (`mcp.rs` validates the same three words).
const KNOWN_STATUSES: &[&str] = &["active", "paused", "draft"];

/// One sentence for every refused credential, so a caller learns the shape it should present
/// without being told which half was wrong.
const CREDENTIAL_SENTENCE: &str = "This endpoint needs the connected account's IncentiveSwift API \
     key (is_key_...) in x-internal-key or Authorization: Bearer.";

/// The token the caller presented, `x-internal-key` first (the family header) then `Bearer`.
fn presented_token(headers: &HeaderMap) -> Option<String> {
    if let Some(raw) = headers.get("x-internal-key").and_then(|v| v.to_str().ok()) {
        let t = raw.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Turn `?status=` into the status filter: `None` = no filter (`all`), `Some(list)` = only those
/// statuses. Absent/blank means `active`.
fn parse_status_filter(raw: Option<&str>) -> Result<Option<Vec<String>>, AppError> {
    let raw = raw.map(str::trim).unwrap_or("");
    if raw.is_empty() {
        return Ok(Some(vec!["active".to_string()]));
    }
    if raw.eq_ignore_ascii_case("all") {
        return Ok(None);
    }
    let mut wanted: Vec<String> = Vec::new();
    for part in raw.split(',') {
        let word = part.trim().to_ascii_lowercase();
        if word.is_empty() {
            continue;
        }
        if !KNOWN_STATUSES.contains(&word.as_str()) {
            return Err(AppError::BadRequest(format!(
                "Unknown campaign status '{word}'. Use active, paused, draft, or all."
            )));
        }
        if !wanted.contains(&word) {
            wanted.push(word);
        }
    }
    if wanted.is_empty() {
        return Err(AppError::BadRequest(
            "Unknown campaign status ''. Use active, paused, draft, or all.".to_string(),
        ));
    }
    Ok(Some(wanted))
}

/// `GET /api/v1/internal/campaigns?status=active` — the caller's connected account's campaigns,
/// in the minimal public projection a sibling app needs.
pub async fn list_internal_campaigns(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<InternalCampaignsQuery>,
) -> Result<Json<Value>, AppError> {
    let token = presented_token(&headers)
        .ok_or_else(|| AppError::Unauthorized(CREDENTIAL_SENTENCE.to_string()))?;

    // The shared key names no account: accepting it would hand over a cross-account list.
    let shared = state.config.internal_sync_key.as_str();
    if !shared.is_empty() && crate::security::auth::ct_eq(&token, shared) {
        return Err(AppError::Unauthorized(
            "The shared internal key does not name an account. Present the connected account's \
             IncentiveSwift API key (is_key_...) instead."
                .to_string(),
        ));
    }

    // One account per credential, resolved by the same resolver `AuthenticatedUser` uses.
    let user = match crate::security::auth::validate_api_key(&state, &token).await {
        Ok(Some(u)) => u,
        Ok(None) | Err(AppError::Unauthorized(_)) => {
            return Err(AppError::Unauthorized(CREDENTIAL_SENTENCE.to_string()))
        }
        Err(e) => return Err(e),
    };
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized(CREDENTIAL_SENTENCE.to_string()))?;

    let status_filter = parse_status_filter(q.status.as_deref())?;

    let rows = sqlx::query(
        r#"SELECT c.id, c.name, c.slug, c.path, c.type, c.status, c.ends_at, w.subdomain
             FROM campaigns c
             LEFT JOIN workspaces w ON w.id = c.workspace_id
            WHERE c.account_id = $1
              AND ($2::text[] IS NULL OR c.status = ANY($2))
            ORDER BY c.name ASC, c.id ASC"#,
    )
    .bind(account_id)
    .bind(status_filter)
    .fetch_all(&state.db)
    .await?;

    // A campaign row without its own workspace address falls back to the account's default
    // workspace address — the same fallback the console uses. Read once, only when needed.
    let needs_default = rows.iter().any(|r| {
        r.get::<Option<String>, _>("subdomain")
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
    });
    let default_subdomain: Option<String> = if needs_default {
        sqlx::query_scalar(
            "SELECT subdomain FROM workspaces WHERE tenant_id = $1 \
              ORDER BY is_default DESC, created_at ASC LIMIT 1",
        )
        .bind(account_id)
        .fetch_optional(&state.db)
        .await?
        .flatten()
    } else {
        None
    };
    let default_label = default_subdomain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            let id: Uuid = r.get("id");
            let name: String = r.get("name");
            let slug: String = r.get("slug");
            let path: String = r.get("path");
            let mechanic: String = r.get("type");
            let status: String = r.get("status");
            let ends_at: Option<chrono::DateTime<chrono::Utc>> =
                r.try_get("ends_at").ok().flatten();
            let own = r.get::<Option<String>, _>("subdomain");
            let label = own
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or(default_label);
            // The ONE public-link builder the console prints (`crate::subdomains::campaign_url`).
            let url = label.map(|l| crate::subdomains::campaign_url(l, &mechanic, &path));
            json!({
                "id": id,
                "name": name,
                "slug": slug,
                "url": url,
                "status": status,
                "ends_at": ends_at,
            })
        })
        .collect();

    Ok(Json(json!({ "campaigns": items, "count": items.len() })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn status_filter_defaults_to_active() {
        assert_eq!(
            parse_status_filter(None).unwrap(),
            Some(vec!["active".to_string()])
        );
        assert_eq!(
            parse_status_filter(Some("")).unwrap(),
            Some(vec!["active".to_string()])
        );
        assert_eq!(
            parse_status_filter(Some("  ")).unwrap(),
            Some(vec!["active".to_string()])
        );
    }

    #[test]
    fn status_filter_all_means_no_filter() {
        assert_eq!(parse_status_filter(Some("all")).unwrap(), None);
        assert_eq!(parse_status_filter(Some("ALL")).unwrap(), None);
    }

    #[test]
    fn status_filter_accepts_a_comma_list_case_insensitively() {
        assert_eq!(
            parse_status_filter(Some("ACTIVE, paused")).unwrap(),
            Some(vec!["active".to_string(), "paused".to_string()])
        );
        assert_eq!(
            parse_status_filter(Some("active,active")).unwrap(),
            Some(vec!["active".to_string()])
        );
    }

    #[test]
    fn status_filter_refuses_unknown_words() {
        let err = parse_status_filter(Some("bogus")).unwrap_err();
        assert!(format!("{err}").contains("Use active, paused, draft, or all"));
        assert!(parse_status_filter(Some(",")).is_err());
    }

    #[test]
    fn token_is_read_from_x_internal_key_or_bearer() {
        let mut h = HeaderMap::new();
        assert_eq!(presented_token(&h), None);
        h.insert("x-internal-key", HeaderValue::from_static("is_key_aaa"));
        assert_eq!(presented_token(&h).as_deref(), Some("is_key_aaa"));
        // x-internal-key wins when both are present
        h.insert(AUTHORIZATION, HeaderValue::from_static("Bearer is_key_bbb"));
        assert_eq!(presented_token(&h).as_deref(), Some("is_key_aaa"));

        let mut h2 = HeaderMap::new();
        h2.insert(AUTHORIZATION, HeaderValue::from_static("Bearer is_key_ccc"));
        assert_eq!(presented_token(&h2).as_deref(), Some("is_key_ccc"));

        let mut h3 = HeaderMap::new();
        h3.insert("x-internal-key", HeaderValue::from_static("   "));
        assert_eq!(presented_token(&h3), None);
    }
}
