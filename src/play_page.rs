//! Public campaign player — served by the APP so a WORKSPACE host can scope it.
//!
//! David, 2026-12-11 (kanban t_a3b25c31): the platform domain never hosts a customer campaign.
//! Every campaign lives on its workspace's address; a custom domain may sit on top, and the
//! workspace address is always the fallback. So this route answers three ways:
//!
//! * **A workspace host** (its subdomain, or a verified custom domain): the campaign is resolved by
//!   its public PATH (then by legacy slug) WITHIN THAT WORKSPACE. A campaign belonging to another
//!   workspace answers the same branded 404 as a path that does not exist — one hostname can never
//!   be walked into another customer's campaign.
//! * **A platform host** (`app.incentiveswift.com`, `www`, the bare domain): the campaign is found,
//!   then the request is **301'd to its workspace's canonical link**. The platform never renders a
//!   customer campaign, so every link already handed out keeps working and lands in the right place.
//! * **An unknown host**: the same branded 404, naming nobody.
//!
//! The page itself is unchanged: it reads the slug from the path and talks only to the public
//! `/api/v1/play/…` contracts.

use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
};

use crate::error::AppError;
use crate::state::AppState;

/// `GET /play/:slug` — the customer's campaign player on the host it was asked for.
pub async fn play_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
) -> Result<Response, AppError> {
    let host = crate::subdomains::request_host(&headers);

    // The platform's own hosts NEVER serve a customer campaign: they point at the workspace that
    // owns it. That is a permanent move, so a link shared last month lands in the right place.
    if crate::subdomains::is_platform_host(&host) {
        if let Some((label, mechanic, path)) = canonical_path_for(&state, &slug).await? {
            return Ok(redirect(&crate::subdomains::campaign_url(
                &label, &mechanic, &path,
            )));
        }
        return Ok(not_found());
    }

    let Some(served) = crate::subdomains::resolve_host(&state.db, &host).await? else {
        return Ok(not_found());
    };

    // A PAUSED campaign is resolved too: its link stays alive and answers the owner's branded
    // "paused" page instead of a dead end (David, 2026-12-11 — kanban t_3afd8d6a). A DRAFT was
    // never public, so it is still a dead link and keeps the destination rule below.
    let owned: Option<(
        String,
        uuid::Uuid,
        String,
        String,
        String,
        serde_json::Value,
    )> = sqlx::query_as(
        "SELECT path, account_id, type, name, status, config FROM campaigns
              WHERE (lower(path) = lower($1) OR slug = $1) AND status IN ('active', 'paused')
                AND workspace_id = $2
              LIMIT 1",
    )
    .bind(&slug)
    .bind(served.workspace_id)
    .fetch_optional(&state.db)
    .await?;
    // A dead path on a live workspace is a dead LINK, not a dead site: same destination rule as `/`.
    let Some((path, account_id, mechanic, campaign_name, status, config)) = owned else {
        let target = crate::workspace_redirect::destination_for(
            &state.db,
            served.workspace_id,
            &host,
            uri.path(),
        )
        .await?;
        return Ok(crate::workspace_redirect::found(&target));
    };

    // The old generic player is a permanent move to the mechanic's own folder (`/w/`, `/c/`, …).
    // A mechanic with no folder of its own (personality, calculator, …) keeps serving right here.
    if uri.path().starts_with("/play/") && crate::campaign_paths::letter_for(&mechanic).is_some() {
        // Absolute on the workspace host (keeps the /<username> segment); relative on a custom
        // domain, where the host itself names the workspace.
        let target = match served.label.as_deref() {
            Some(label) => crate::subdomains::campaign_url(label, &mechanic, &path),
            None => crate::campaign_paths::public_path(&mechanic, &path),
        };
        let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
        return Ok(redirect(&format!("{target}{query}")));
    }

    if status != "active" {
        return Ok(crate::paused_page::render(
            &state,
            crate::paused_page::Paused {
                name: &campaign_name,
                surface: crate::public_badge::Surface::Campaign {
                    mechanic: &mechanic,
                },
                config: &config,
                account_id,
            },
        )
        .await);
    }

    // Canonical: the workspace's own address when it has one, otherwise the host that served it
    // (a verified custom domain is a legitimate public address too).
    let canonical = match served.label.as_deref() {
        Some(label) => crate::subdomains::campaign_url(label, &mechanic, &path),
        None => format!(
            "https://{}{}",
            host.trim_end_matches('.'),
            crate::campaign_paths::public_path(&mechanic, &path)
        ),
    };
    let html = include_str!("../www-app/play.html").replace(
        "<title>Play</title>",
        &format!(
            "<title>{}</title>\n<link rel=\"canonical\" href=\"{}\">",
            esc(&campaign_name),
            esc(&canonical)
        ),
    );

    // ── OUR MARK APPEARS NOWHERE BUT THE BADGE (fleet rule ARCHITECTURE 4.18) ─────────────────
    // This is a CUSTOMER's page. Three things in the shipped shell are ours and are removed or
    // replaced here, at render time, so the static shell keeps them for the platform's own pages:
    //   * the operator's inline guide widget (an "how to use IncentiveSwift" bubble),
    //   * our favicon pair — a customer with no icon of their own gets a BLANK icon, never ours,
    //   * our open-graph/twitter card, which painted our name and our logo in every share preview.
    // The page reads its campaign from `window.__PLAY_SLUG` when set, so it does not care which
    // folder served it (`/w/`, `/c/`, `/p/`, … or the un-mapped `/play/`). The value is the
    // campaign's own path, injected as a JSON string literal.
    let slug_js = serde_json::to_string(&path).unwrap_or_else(|_| "\"\"".to_string());
    let html = html.replace(
        "<head>",
        &format!("<head>\n<script>window.__PLAY_SLUG={slug_js};</script>"),
    );
    let mut html = crate::public_badge::strip_internal(&html);
    html = html
        .replace(
            r#"<link rel="icon" type="image/svg+xml" href="/favicon.svg">"#,
            "",
        )
        .replace(r#"<link rel="alternate icon" href="/favicon.ico">"#, "")
        .replace(
            r#"<meta property="og:site_name" content="IncentiveSwift">"#,
            &format!(
                "<meta property=\"og:site_name\" content=\"{}\">",
                esc(&campaign_name)
            ),
        )
        .replace(
            r#"<meta property="og:title" content="IncentiveSwift">"#,
            &format!(
                "<meta property=\"og:title\" content=\"{}\">",
                esc(&campaign_name)
            ),
        )
        .replace(
            r#"<meta name="twitter:title" content="IncentiveSwift">"#,
            &format!(
                "<meta name=\"twitter:title\" content=\"{}\">",
                esc(&campaign_name)
            ),
        )
        .replace(
            r#"<meta property="og:image" content="https://incentiveswift.com/assets/og-incentiveswift.png">"#,
            "",
        )
        .replace(
            r#"<meta name="twitter:image" content="https://incentiveswift.com/assets/og-incentiveswift.png">"#,
            "",
        );
    html = html.replacen(
        "</head>",
        &format!("{}</head>", crate::public_badge::icon_tag(None)),
        1,
    );

    // The badge itself: derived labels, server-side plan gate (no CSS, no setting can remove it).
    let show = crate::public_badge::shows_for(&state, account_id).await;
    let html = crate::public_badge::inject(
        &html,
        crate::public_badge::Surface::Campaign {
            mechanic: &mechanic,
        },
        show,
    );

    // The kiosk shell (the same workspace origin, `/s/<path>`) frames this player in `?kiosk=1`
    // mode. `frame-ancestors 'self'` lets that SAME-ORIGIN frame through while still refusing any
    // foreign site (clickjacking), which the platform default `'none'` would also refuse.
    let mut resp = Html(html).into_response();
    resp.headers_mut().insert(
        "x-embed-csp",
        axum::http::HeaderValue::from_static(
            "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; \
             img-src 'self' data: https:; connect-src 'self'; frame-ancestors 'self'; form-action 'self'",
        ),
    );
    Ok(resp)
}

/// The campaign's workspace address and path, when the campaign is live and its workspace has an
/// address. `None` means "nothing to point at" and the caller answers its normal 404.
async fn canonical_path_for(
    state: &AppState,
    ident: &str,
) -> Result<Option<(String, String, String)>, AppError> {
    let row = sqlx::query_as::<_, (String, String, String)>(
        "SELECT w.subdomain, c.type, c.path
           FROM campaigns c
           JOIN workspaces w ON w.id = c.workspace_id
          WHERE (c.slug = $1 OR lower(c.path) = lower($1))
            AND c.status IN ('active', 'paused')
            AND w.subdomain IS NOT NULL
          ORDER BY c.created_at DESC
          LIMIT 1",
    )
    .bind(ident)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

fn redirect(target: &str) -> Response {
    (
        StatusCode::MOVED_PERMANENTLY,
        [(header::LOCATION, target.to_string())],
    )
        .into_response()
}

/// One branded 404 for "no such slug" and "not yours" alike — it names no workspace.
fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Html(
            "<!doctype html><meta charset=\"utf-8\"><title>Not found</title>\
             <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:36rem;margin:4rem auto;padding:0 1rem\">\
             <h1>Campaign not found</h1><p>This link is not live. Check the address you were given.</p></body>"
                .to_string(),
        ),
    )
        .into_response()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
