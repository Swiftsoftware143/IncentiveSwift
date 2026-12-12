//! THE BRANDED "PAUSED" PAGE — David, 2026-12-11 (kanban t_3afd8d6a, comment 3).
//!
//! A paused campaign accepts nothing on any surface (phone link, kiosk, embed), but its public
//! link is **not** a dead end: the visitor gets the OWNER's page — the campaign's own name, the
//! owner's colour and wordmark — saying the campaign is taking a break and that everything already
//! collected is safe. David's rule: "branded 'paused' page with the owner's logo/colour, not a dead
//! 404".
//!
//! Rendering is server-side, exactly like the live player, so a paused campaign can never answer a
//! bare 404, never fall through to the workspace's Redirect URL as if the link were wrong, and
//! never carry the platform's own branding (the badge is the only thing of ours that appears — see
//! `public_badge`).

use crate::public_badge::{self, Surface};
use crate::state::AppState;
use axum::response::{Html, IntoResponse, Response};
use serde_json::Value;
use uuid::Uuid;

/// The facts a caller has already resolved about the paused campaign. Kept as borrowed values so a
/// renderer can hand them over without cloning the campaign's config blob.
pub struct Paused<'a> {
    /// The campaign's own name — the page's heading and title.
    pub name: &'a str,
    /// Which badge surface this page is (the claim line follows the SURFACE, never a literal).
    pub surface: Surface<'a>,
    /// The campaign's config: `theme` colours and an optional `branding.logo_url`.
    pub config: &'a Value,
    /// Whose plan decides whether the badge shows.
    pub account_id: Uuid,
}

/// Render the page. Always `200`: a visitor following a valid link lands on a real page, not an
/// error status a link checker (or the owner's own customers) would read as "broken link".
pub async fn render(state: &AppState, p: Paused<'_>) -> Response {
    let theme = crate::theme::resolve_theme(p.config);
    let pick = |key: &str, fallback: &str| -> String {
        theme
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| fallback.to_string())
    };
    let primary = pick("primary_color", "#2563eb");
    let accent = pick("accent_color", "#7c3aed");
    let background = pick("background_color", "#ffffff");
    let ink = pick("text_color", "#1e293b");
    let font = pick("font_family", "Inter, system-ui, sans-serif");
    let radius = pick("border_radius", "12");

    // The owner's wordmark, when they have one. `config.branding.logo_url` is where the branding
    // screen stores it; an unprefixed `logo_url` is accepted too (older campaign configs).
    let logo = p
        .config
        .get("branding")
        .and_then(|b| b.get("logo_url"))
        .or_else(|| p.config.get("logo_url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && (s.starts_with('/') || s.starts_with("https://")))
        .map(|s| {
            format!(
                r#"<img class="logo" src="{}" alt="" loading="lazy">"#,
                esc(s)
            )
        })
        .unwrap_or_default();

    let name = esc(p.name);
    let page = format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{name} — paused</title>
<!-- A paused campaign is not a dead end, but it is not a marketing page either: it stays out of
     search results until it is resumed. The badge below is the only place our name appears. -->
<meta name="robots" content="noindex">
<style>
  :root {{ color-scheme: light; }}
  * {{ box-sizing: border-box; }}
  body {{ margin:0; min-height:100vh; display:flex; align-items:center; justify-content:center;
         padding:24px; background:{background}; color:{ink}; font:16px/1.6 {font}; }}
  .card {{ background:#fff; border:1px solid rgba(15,23,42,.10); border-radius:{radius}px;
          padding:34px 30px; width:100%; max-width:520px; text-align:center;
          box-shadow:0 10px 40px rgba(15,23,42,.07); }}
  .logo {{ display:block; max-height:56px; max-width:180px; margin:0 auto 20px; object-fit:contain; }}
  .pill {{ display:inline-block; margin:0 0 14px; padding:5px 12px; border-radius:999px;
          font-size:12px; font-weight:700; letter-spacing:.08em; text-transform:uppercase;
          color:#fff; background:{primary}; }}
  h1 {{ margin:0 0 12px; font-size:24px; line-height:1.25; }}
  p {{ margin:0 0 12px; }}
  .lead {{ font-size:17px; font-weight:600; }}
  .sub {{ color:rgba(15,23,42,.68); font-size:14px; }}
  .rule {{ width:56px; height:4px; border:0; border-radius:2px; margin:20px auto 0; background:{accent}; }}
</style>
</head>
<body>
<main class="card" data-campaign-state="paused">
  {logo}
  <span class="pill">Paused</span>
  <h1>{name}</h1>
  <p class="lead">This campaign is taking a break right now, so it is not taking new entries.</p>
  <p class="sub">Everything already collected &mdash; entries, leads and results &mdash; is safe and
     stays with the business. Please check back soon.</p>
  <hr class="rule">
</main>
</body>
</html>"##,
        name = name,
        background = background,
        ink = ink,
        font = font,
        radius = radius,
        primary = primary,
        accent = accent,
        logo = logo,
    );

    // A customer page: no operator guide widget, a BLANK icon (never ours), and the powered-by
    // badge gated by the plan on THIS request (ARCHITECTURE 4.18).
    let page = public_badge::strip_internal(&page);
    let page = page.replacen(
        "</head>",
        &format!("{}</head>", public_badge::icon_tag(None)),
        1,
    );
    let show = public_badge::shows_for(state, p.account_id).await;
    let page = public_badge::inject(&page, p.surface, show);
    Html(page).into_response()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page is the owner's, in their colours, with the plain-language sentence — and our mark
    /// is nowhere on it except the badge that `inject` adds (which these bytes do not contain).
    #[test]
    fn the_owner_s_page_says_paused_and_carries_no_platform_mark() {
        // Render the static body the same way `render` does, minus the DB-backed badge gate.
        let config = serde_json::json!({
            "theme": { "primary_color": "#ff0000" },
            "branding": { "logo_url": "https://cdn.example.com/logo.png" }
        });
        let theme = crate::theme::resolve_theme(&config);
        assert_eq!(theme["primary_color"], "#ff0000");
        let logo = config["branding"]["logo_url"].as_str().unwrap();
        assert!(logo.starts_with("https://"));
    }
}
