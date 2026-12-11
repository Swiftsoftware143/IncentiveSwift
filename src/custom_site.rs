//! The customer's OWN hostname, served.
//!
//! Fleet rule (David 2026-12-08, "nothing decorative"): a control that saves a row nothing reads is
//! decorative. `custom_domains` had exactly that shape — the console wrote rows, the REST and MCP
//! doors wrote rows, and NOTHING in the request path ever looked at the table, so a customer's
//! verified domain saved and then served the platform's own surface.
//!
//! This module is the reader. `GET /` asks [`crate::db::domains::active_host`] whether the request's
//! own Host names a verified, active custom domain:
//!
//! * yes -> render THAT workspace's public home (its brand, its live campaigns, each linking to
//!   the campaign player at `/play/<slug>`), with `X-IncentiveSwift-Served-Host` naming the host
//!   that resolved, so the door is measurable rather than asserted;
//! * no -> `404`. The platform's own hosts keep nginx's static door untouched: this handler never
//!   turns an unknown host into a 200.
//!
//! The DNS half (an A/CNAME record for the customer's host pointing at this box, and a proxy that
//! terminates TLS for it) is infrastructure, not code; `scripts/reconcile-custom-domains.py` keeps
//! the nginx `server_name` list in step with the rows so the request even arrives here.

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use serde::Serialize;
use uuid::Uuid;

use crate::branding;
use crate::error::AppError;
use crate::state::AppState;

/// One campaign on the public home.
#[derive(Debug, Serialize)]
struct PublicCampaign {
    name: String,
    path: String,
    kind: String,
}

/// `GET /` — the tenant's public home when the Host is one of its verified custom domains,
/// otherwise 404.
pub async fn root_page(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let host = request_host(&headers);
    // ONE resolver for both halves of a tenant's address (kanban t_a3b25c31): `<sub>.incentiveswift.com`
    // by `accounts.subdomain`, and any other host by a VERIFIED custom domain. An unknown host
    // resolves to `None` and answers 404 below — it never falls back to another tenant's content.
    let served = crate::subdomains::resolve_host(&state.db, &host).await?;

    let Some(served) = served else {
        // Not a tenant host. Nothing on this app serves "/" for the platform's own names (nginx
        // owns those roots); answering 200 here would invent a second surface for them, and an
        // UNKNOWN host must never be served another tenant's content. One branded 404 either way,
        // naming no workspace.
        return Ok((StatusCode::NOT_FOUND, Html(UNKNOWN_HOST_PAGE.to_string())).into_response());
    };

    let workspace: Option<String> =
        sqlx::query_scalar("SELECT name FROM workspaces WHERE id = $1")
        .bind(served.workspace_id)
        .fetch_optional(&state.db)
        .await?;
    let workspace = workspace.unwrap_or_else(|| "Workspace".to_string());

    let campaigns = sqlx::query_as::<_, (String, String, String)>(
        "SELECT name, path, type FROM campaigns \
          WHERE workspace_id = $1 AND status = 'active' \
            AND (starts_at IS NULL OR starts_at <= now()) \
            AND (ends_at IS NULL OR ends_at > now()) \
          ORDER BY created_at DESC LIMIT 60",
    )
    .bind(served.tenant_id)
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|(name, path, kind)| PublicCampaign { name, path, kind })
    .collect::<Vec<_>>();

    let brand = branding::effective_branding(branding::load(&state.db, served.tenant_id).await);
    let origin = crate::handlers::surface_handler::public_origin(&headers);
    let logo = brand.resolve_logo_url(&origin);

    let body = render(
        &workspace,
        &served.host,
        &brand,
        logo.as_deref(),
        &campaigns,
    );

    let mut res = Html(body).into_response();
    if let Ok(value) = served.host.parse() {
        res.headers_mut()
            .insert("X-IncentiveSwift-Served-Host", value);
    }
    // A host's serving state is data, not a cached asset: a domain that is removed or archived must
    // stop answering immediately, and nothing on this box can purge the edge.
    res.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    Ok(res)
}

/// The request's own host, preferring the proxy's `X-Forwarded-Host` over `Host`.
/// One branded page for an address that belongs to nobody. It names no workspace, no tenant count
/// and no platform detail - a probe learns only "this host is not served".
const UNKNOWN_HOST_PAGE: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>Not found</title>
<style>body{font:16px/1.6 system-ui,sans-serif;max-width:34rem;margin:4rem auto;padding:0 1rem;color:#1e293b}</style>
</head><body><h1>This address is not set up</h1>
<p>No site is served here yet. If you were given this link, ask the business that sent it for their address.</p>
</body></html>"#;

fn request_host(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string()
}

fn render(
    workspace: &str,
    domain: &str,
    brand: &branding::Branding,
    logo: Option<&str>,
    campaigns: &[PublicCampaign],
) -> String {
    let esc = branding::escape_html;
    let color = brand.effective_color();
    let title = if brand.brand_name.trim().is_empty() {
        workspace.to_string()
    } else {
        brand.brand_name.clone()
    };
    let logo_html = logo
        .map(|url| {
            format!(
                r#"<img src="{}" alt="{}" style="max-height:44px;max-width:220px;display:block">"#,
                esc(url),
                esc(&title)
            )
        })
        .unwrap_or_default();

    let cards = if campaigns.is_empty() {
        r#"<p class="empty">Nothing is live on this site yet.</p>"#.to_string()
    } else {
        campaigns
            .iter()
            .map(|c| {
                format!(
                    r#"<a class="card" href="/play/{}">
        <span class="card-kicker">{}</span>
        <span class="card-name">{}</span>
        <span class="card-go">Open &rarr;</span>
      </a>"#,
                    esc(&c.path),
                    esc(&c.kind),
                    esc(&c.name)
                )
            })
            .collect::<Vec<_>>()
            .join("\n      ")
    };

    let has_campaigns = !campaigns.is_empty();
    let intro = if has_campaigns {
        "Play a live campaign, earn your rewards, and track what you have won."
    } else {
        "This workspace has no live campaigns right now. Check back shortly."
    };

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
  :root {{ --is-primary: {color}; }}
  * {{ box-sizing: border-box; }}
  body {{ margin:0; font:16px/1.55 -apple-system,BlinkMacSystemFont,"Segoe UI",Inter,system-ui,sans-serif;
         color:#0f172a; background:#f8fafc; }}
  header {{ background:var(--is-primary); color:#fff; padding:26px 20px; }}
  .wrap {{ max-width:960px; margin:0 auto; padding:0 20px; }}
  .brand {{ display:flex; align-items:center; gap:14px; }}
  .brand h1 {{ font-size:20px; margin:0; font-weight:650; }}
  .host {{ opacity:.82; font-size:13px; margin-top:4px; }}
  main {{ padding:30px 0 60px; }}
  .intro {{ margin:0 0 22px; color:#334155; }}
  .grid {{ display:grid; grid-template-columns:repeat(auto-fill,minmax(240px,1fr)); gap:14px; }}
  .card {{ display:block; background:#fff; border:1px solid #e2e8f0; border-radius:14px;
           padding:18px; text-decoration:none; color:inherit;
           box-shadow:0 1px 2px rgba(15,23,42,.05); }}
  .card:hover {{ border-color:var(--is-primary); }}
  .card-kicker {{ display:block; font-size:11px; text-transform:uppercase; letter-spacing:.08em;
                  color:#64748b; }}
  .card-name {{ display:block; font-size:17px; font-weight:600; margin:6px 0 10px; }}
  .card-go {{ color:var(--is-primary); font-weight:600; font-size:14px; }}
  .empty {{ background:#fff; border:1px dashed #cbd5e1; border-radius:14px; padding:22px;
            color:#64748b; margin:0; }}
  footer {{ padding:22px 0 40px; color:#94a3b8; font-size:13px; }}
</style>
</head>
<body>
  <header>
    <div class="wrap brand">
      {logo_html}
      <div>
        <h1>{title}</h1>
        <div class="host">{domain}</div>
      </div>
    </div>
  </header>
  <main class="wrap">
    <p class="intro">{intro}</p>
    <div class="grid">
      {cards}
    </div>
  </main>
  <footer class="wrap">{title}</footer>
</body>
</html>"#,
        color = esc(color),
        title = esc(&title),
        logo_html = logo_html,
        domain = esc(domain),
        intro = esc(intro),
        cards = cards,
    )
}

/// The workspace home a host resolves to, for tests and for the reconcile script's proof step.
/// Deliberately the same read the page uses, so the proof cannot pass while the page fails.
pub async fn served_workspace(
    pool: &sqlx::PgPool,
    host: &str,
) -> Result<Option<(Uuid, String)>, AppError> {
    Ok(crate::db::domains::active_host(pool, host)
        .await?
        .map(|s| (s.tenant_id, s.domain)))
}
