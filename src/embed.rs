//! Signed tokens: the embed path (adopted gap 5) and the page-visit action (adopted gap 1).
//!
//! Both are the same primitive — an HMAC-SHA256 over a small payload with an expiry, keyed by the
//! platform secret (`EMBED_SIGNING_SECRET`, falling back to `JWT_SECRET`). Stateless by design:
//! nothing to store, nothing to leak, and a tenant cannot mint one because the key never leaves
//! the server.
//!
//! * **campaign embed token** — `campaign:{slug}:{exp}`. The `/embed/:slug?t=…` page verifies it
//!   before rendering, so an unsigned iframe is a 403 instead of a free campaign page.
//! * **visit token** — `visit:{action_id}:{contact_id}:{exp}`. A signed redirect is the *verified*
//!   proof for a `page_visit` action: pressing the link is server-observed, not self-reported.

use crate::error::AppError;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

fn key() -> Vec<u8> {
    std::env::var("EMBED_SIGNING_SECRET")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var("JWT_SECRET").ok())
        .unwrap_or_else(|| "incentiveswift-embed-dev".to_string())
        .into_bytes()
}

fn mac(payload: &str) -> String {
    let mut m = HmacSha256::new_from_slice(&key()).expect("HMAC accepts any key length");
    m.update(payload.as_bytes());
    URL_SAFE_NO_PAD.encode(m.finalize().into_bytes())
}

/// `payload.signature`. The payload is not secret (it is in the URL); the signature is.
pub fn sign_payload(payload: &str) -> String {
    format!("{payload}.{}", mac(payload))
}

/// Verify a token and return its payload. Constant-time comparison via the HMAC verifier.
pub fn verify_payload(token: &str) -> Option<String> {
    let (payload, sig) = token.rsplit_once('.')?;
    let sig = URL_SAFE_NO_PAD.decode(sig.as_bytes()).ok()?;
    let mut m = HmacSha256::new_from_slice(&key()).ok()?;
    m.update(payload.as_bytes());
    m.verify_slice(&sig).ok()?;
    Some(payload.to_string())
}

fn exp_in(ttl_secs: i64) -> i64 {
    chrono::Utc::now().timestamp() + ttl_secs
}

pub fn sign(slug: &str, ttl_secs: i64) -> Result<String, AppError> {
    Ok(sign_payload(&format!(
        "campaign:{slug}:{}",
        exp_in(ttl_secs)
    )))
}

/// The campaign slug a token is good for, when the token verifies and has not expired.
pub fn verify(token: &str) -> Option<String> {
    let payload = verify_payload(token)?;
    let rest = payload.strip_prefix("campaign:")?;
    let (slug, exp) = rest.rsplit_once(':')?;
    let exp: i64 = exp.parse().ok()?;
    if exp < chrono::Utc::now().timestamp() {
        return None;
    }
    Some(slug.to_string())
}

pub fn sign_visit(action_id: uuid::Uuid, contact_id: uuid::Uuid, ttl_secs: i64) -> String {
    sign_payload(&format!(
        "visit:{action_id}:{contact_id}:{}",
        exp_in(ttl_secs)
    ))
}

fn verify_visit(token: &str) -> Option<(uuid::Uuid, uuid::Uuid)> {
    let payload = verify_payload(token)?;
    let rest = payload.strip_prefix("visit:")?;
    let mut parts = rest.split(':');
    let action = uuid::Uuid::parse_str(parts.next()?).ok()?;
    let contact = uuid::Uuid::parse_str(parts.next()?).ok()?;
    let exp: i64 = parts.next()?.parse().ok()?;
    if exp < chrono::Utc::now().timestamp() {
        return None;
    }
    Some((action, contact))
}

pub fn embed_url(label: &str, slug: &str, token: &str) -> String {
    format!(
        "https://{}/{}/embed/{}?t={}",
        crate::subdomains::workspace_host(),
        label.trim_matches('/'),
        slug,
        token
    )
}

// ─────────────────────────────────────────────────────────────────────────────
// The signed embed snippet: ONE builder for both doors
// ─────────────────────────────────────────────────────────────────────────────

/// How long a signed embed link stays good. Public: the console and the guide both quote it.
pub const EMBED_TTL_SECONDS: i64 = 30 * 24 * 3600;

/// A campaign's signed embed, built once for the console handler AND the app's MCP tool so the
/// snippet a customer copies and the snippet an agent is handed can never disagree (kanban
/// t_4b1f7cf2 — the MCP door was serving only the unsigned play iframe, which is a different
/// thing: an unsigned iframe is refused with "Embed not authorised").
#[derive(Debug, Clone)]
pub struct CampaignSnippet {
    pub campaign_id: uuid::Uuid,
    pub campaign_name: String,
    pub campaign_slug: String,
    pub url: String,
    pub token: String,
    pub iframe: String,
    pub expires_in_seconds: i64,
}

/// Build the signed iframe for one campaign. The caller has already resolved the campaign under
/// its own identity (console: `campaign_for_caller`; MCP: scoped by the key's account), so this
/// function never decides who may ask — it only builds.
pub async fn campaign_snippet(
    pool: &sqlx::PgPool,
    campaign_id: uuid::Uuid,
) -> Result<CampaignSnippet, AppError> {
    use sqlx::Row;
    let row = sqlx::query("SELECT name, slug, workspace_id FROM campaigns WHERE id = $1")
        .bind(campaign_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Campaign not found".to_string()))?;
    let name: String = row.try_get("name")?;
    let slug: String = row.try_get("slug")?;
    let workspace_id: Option<uuid::Uuid> = row.try_get("workspace_id")?;
    let workspace_id = workspace_id.ok_or_else(|| {
        AppError::BadRequest(
            "This campaign has no workspace, so it cannot be embedded.".to_string(),
        )
    })?;
    let address = crate::subdomains::address_for_workspace(pool, workspace_id).await?;
    let label = address
        .as_ref()
        .and_then(|a| a.subdomain.clone())
        .ok_or_else(|| {
            AppError::BadRequest(
                "Give this workspace an address first — an embed has to point at your own page."
                    .to_string(),
            )
        })?;
    let token = sign(&slug, EMBED_TTL_SECONDS)?;
    let url = embed_url(&label, &slug, &token);
    let iframe = format!(
        "<iframe src=\"{url}\" title=\"{} campaign\" width=\"100%\" height=\"720\" \
         style=\"border:0;max-width:720px\" loading=\"lazy\" referrerpolicy=\"no-referrer-when-downgrade\"></iframe>",
        name.replace('"', "&quot;")
    );
    Ok(CampaignSnippet {
        campaign_id,
        campaign_name: name,
        campaign_slug: slug,
        url,
        token,
        iframe,
        expires_in_seconds: EMBED_TTL_SECONDS,
    })
}

fn forbidden(sentence: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        Html(format!(
            "<!doctype html><meta charset=\"utf-8\"><title>Embed not authorised</title>\
             <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:34rem;margin:4rem auto;padding:0 1rem\">\
             <h1>Embed not authorised</h1><p>{sentence}</p></body>"
        )),
    )
        .into_response()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `GET /embed/:slug?t=<token>` — the campaign page, frameable by the tenant's own site.
///
/// The page is the same player the workspace serves (`www-app/play.html`), with the slug injected
/// because the path is `/embed/:slug` rather than `/play/:slug`. The response carries the CSP the
/// global header middleware must use instead of `frame-ancestors 'none'`.
pub async fn embed_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    uri: axum::http::Uri,
) -> Response {
    let token = uri.query().and_then(|q| {
        url::form_urlencoded::parse(q.as_bytes())
            .find_map(|(k, v)| (k == "t").then(|| v.into_owned()))
    });
    let Some(token) = token else {
        return forbidden("This embed link is missing its token. Copy the snippet again.");
    };
    let Some(token_slug) = verify(&token) else {
        return forbidden(
            "This embed link has expired. Ask the workspace owner to copy a fresh snippet.",
        );
    };
    if token_slug != slug {
        return forbidden("This token belongs to a different campaign.");
    }

    let row = sqlx::query(
        "SELECT name, embed_allow_origins FROM campaigns
          WHERE slug = $1 AND status = 'active' LIMIT 1",
    )
    .bind(&slug)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let Some(row) = row else {
        return forbidden("This campaign is not live.");
    };
    use sqlx::Row;
    let name: String = row.get("name");
    let allow: Option<String> = row.try_get("embed_allow_origins").ok().flatten();

    let mut html = include_str!("../www-app/play.html").to_string();
    html = html.replace(
        "<title>Play</title>",
        &format!("<title>{}</title>", esc(&name)),
    );
    html = crate::public_badge::strip_internal(&html);
    let injected = format!(
        "<script>window.__PLAY_SLUG={};window.__EMBED=1;</script>\n",
        serde_json::to_string(&slug).unwrap_or_else(|_| "\"\"".to_string())
    );
    html = html.replacen("</head>", &format!("{injected}</head>"), 1);

    let mut response = Html(html).into_response();
    response
        .headers_mut()
        .insert("x-embed-csp", embed_csp_marker(allow.as_deref()));
    response
}

/// `GET /go/:token` — the signed page-visit redirect. Completing the visit is server-observed,
/// which is what makes a `page_visit` action *verified* rather than honour-system.
pub async fn visit_redirect(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some((action_id, contact_id)) = verify_visit(&token) else {
        return forbidden("This link is not valid or has expired. Ask for a fresh one.");
    };

    // The action carries its campaign and its destination.
    let row = sqlx::query("SELECT campaign_id, config FROM campaign_actions WHERE id = $1")
        .bind(action_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    let Some(row) = row else {
        return forbidden("This action no longer exists.");
    };
    use sqlx::Row;
    let campaign_id: uuid::Uuid = row.get("campaign_id");
    let config: serde_json::Value = row.get("config");

    let ip = crate::anti_fraud::client_ip(&headers);
    let outcome = crate::actions::complete(
        &state,
        crate::actions::CompleteInput {
            campaign_id,
            action_id,
            contact_id,
            idempotency_key: Some(&format!("visit:{}:{}", action_id, contact_id)),
            raw_ip: Some(ip.as_str()),
            email: None,
            evidence: serde_json::json!({"via": "signed_redirect"}),
        },
    )
    .await;

    match outcome {
        Ok(o) if o.status == "awarded" => {
            let destination = config
                .get("redirect_url")
                .and_then(|v| v.as_str())
                .filter(|u| u.starts_with("https://") || u.starts_with("http://"));
            match destination {
                Some(url) => Redirect::temporary(url).into_response(),
                None => Html(format!(
                    "<!doctype html><meta charset=\"utf-8\"><title>Points added</title>\
                     <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:34rem;margin:4rem auto;padding:0 1rem\">\
                     <h1>Points added</h1><p>You earned {} points. Your balance is {}.</p></body>",
                    o.points_awarded, o.balance
                ))
                .into_response(),
            }
        }
        Ok(o) => Html(String::from(
            "<!doctype html><meta charset=\"utf-8\"><title>Visit recorded</title>\
             <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:34rem;margin:4rem auto;padding:0 1rem\">\
             <h1>Visit recorded</h1><p>This visit is waiting for the campaign owner to review it.</p></body>"
        ))
        .with_status_note(o.status),
        Err(e) => {
            let secret = String::new();
            let _ = secret;
            let sentence = match &e {
                AppError::Duplicate(m) => m.clone(),
                AppError::TooManyRequests(m) => m.clone(),
                AppError::BadRequest(m) => m.clone(),
                _ => "This visit could not be recorded just now.".to_string(),
            };
            (StatusCode::BAD_REQUEST, Html(format!(
                "<!doctype html><meta charset=\"utf-8\"><title>Visit not recorded</title>\
                 <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:34rem;margin:4rem auto;padding:0 1rem\">\
                 <h1>Visit not recorded</h1><p>{}</p></body>",
                esc(&sentence)
            )))
                .into_response()
        }
    }
}

/// Small helper so the "pending review" arm can carry a status code without a second format!.
trait WithStatusNote {
    fn with_status_note(self, note: &str) -> Response;
}

impl WithStatusNote for Html<String> {
    fn with_status_note(self, _note: &str) -> Response {
        (StatusCode::OK, self).into_response()
    }
}

/// The CSP the global header middleware should use for an embed response. Returned as a response
/// header rather than inserted here, because the middleware rewrites security headers AFTER the
/// handler runs; it reads this marker and swaps `frame-ancestors` instead of `none`.
pub fn embed_csp_marker(allow_origins: Option<&str>) -> HeaderValue {
    let ancestors = match allow_origins.map(str::trim).filter(|v| !v.is_empty()) {
        Some(list) => list
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        None => "*".to_string(),
    };
    let csp = format!(
        "default-src 'self'; script-src 'self' 'unsafe-inline' https://challenges.cloudflare.com; \
         style-src 'self' 'unsafe-inline'; img-src 'self' data: https:; \
         connect-src 'self' https://challenges.cloudflare.com; \
         frame-src https://challenges.cloudflare.com; \
         frame-ancestors {ancestors}; form-action 'self'"
    );
    HeaderValue::from_str(&csp).unwrap_or(HeaderValue::from_static("frame-ancestors *"))
}
