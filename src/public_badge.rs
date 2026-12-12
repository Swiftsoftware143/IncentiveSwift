//! THE POWERED-BY BADGE — fleet rule ARCHITECTURE 4.18 (David, 2026-12-11).
//!
//! Every public page a customer publishes carries a two-line badge at the bottom:
//!
//! ```text
//! Powered by IncentiveSwift
//! Claim your free <what this page is>
//! ```
//!
//! The rules this module exists to make true:
//!
//! * **Both lines are DERIVED, never typed.** The product is the app serving the page ([`PRODUCT`]);
//!   the second line's noun is a property of the SURFACE ([`Surface::claim_noun`]), so a quiz page
//!   can never say "card" and a campaign page names its own mechanic.
//! * **It cannot be removed by hiding it.** The badge is rendered by the SERVER into the page bytes,
//!   outside any settings-driven footer or shell, with inline `!important` declarations, so no CSS
//!   override, empty-footer setting or white-on-white trick removes it. Removal is a PLAN
//!   ENTITLEMENT (the `white_label` feature key, read from `tier_features`), refused server-side
//!   with a sentence — see [`put_badge_setting`].
//! * **Our mark appears nowhere else on a customer page.** [`strip_internal`] removes the operator
//!   guide widget from a rendered customer page, [`icon_tag`] answers a BLANK icon when the customer
//!   has none (never a fallback to our own), and the renderers replace our own favicon tags.
//! * **The badge links to our signup page**, so the marketing works ([`CLAIM_URL`]).
//!
//! The gate is DERIVED at render time, not cached: a workspace that downgrades shows the badge again
//! on the next request even if the stored preference still says "hidden" — [`shows_for`] asks the
//! plan AND the preference on every render.

use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

/// The product name in the badge, and the only place our name is allowed to appear on a customer's
/// page. Changing the product name is a one-line edit here, never a find-and-replace across pages.
pub const PRODUCT: &str = "IncentiveSwift";

/// The product's own signup/claim page — where the badge links ("the marketing works").
pub const CLAIM_URL: &str = "https://incentiveswift.com/signup.html";

/// `tenant_settings` key holding the customer's own choice (`{"badge_hidden": bool}`).
pub const SETTINGS_KEY: &str = "public_page";

/// The plan entitlement that includes removing the badge. Read from `features`/`tier_features` —
/// never a plan-name literal, so the price list decides and the code follows.
pub const ENTITLEMENT_KEY: &str = "white_label";

/// The field inside the stored preference document.
const HIDDEN_FIELD: &str = "badge_hidden";

/// Markers around the parts of a public page that exist for the OPERATOR (the inline guide widget)
/// and must not reach a customer's page. The renderers strip the whole region — see [`strip_internal`].
const INTERNAL_START: &str = "<!-- is-internal-only:start";
const INTERNAL_END: &str = "<!-- is-internal-only:end";

/// A BLANK favicon: it stops the browser's automatic `/favicon.ico` request (which on a tenant host
/// would be answered by the platform's own static icon) without painting any mark at all.
pub const BLANK_ICON: &str = r#"<link rel="icon" href="data:,">"#;

/// The surface a badge is rendered on. The second line is a property of the surface: the noun lives
/// in [`Surface::claim_noun`], never at a call site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface<'a> {
    /// A campaign's player page. The noun follows the campaign's own mechanic.
    Campaign { mechanic: &'a str },
    /// The public quiz player (`/q/<slug>`).
    Quiz,
    /// A judged-contest gallery (`/gallery/<slug>`).
    Gallery,
    /// A campaign's official rules (`/rules/<slug>`).
    Rules,
}

impl Surface<'_> {
    /// What the visitor just saw, as the object of "Claim your free …".
    pub fn claim_noun(self) -> &'static str {
        match self {
            Surface::Campaign { mechanic } => mechanic_noun(mechanic),
            Surface::Quiz => "quiz",
            Surface::Gallery => "judged contest",
            Surface::Rules => "giveaway",
        }
    }

    /// The second badge line, derived from the surface.
    pub fn claim_line(self) -> String {
        format!("Claim your free {}", self.claim_noun())
    }
}

/// The mechanic's own noun. Unknown/new mechanics fall back to "campaign" — never to another
/// surface's word, which is the drift the fleet rule forbids.
fn mechanic_noun(mechanic: &str) -> &'static str {
    match mechanic.trim().to_ascii_lowercase().as_str() {
        "spin_wheel" | "spin" => "spin-to-win campaign",
        "scratch_card" | "scratch" => "scratch card",
        "quiz" | "trivia" => "quiz",
        "personality" => "personality quiz",
        "raffle" => "raffle",
        "poll" => "poll",
        "mystery" => "mystery reveal",
        "loyalty" => "loyalty program",
        "calculator" => "calculator",
        "countdown" => "countdown campaign",
        _ => "campaign",
    }
}

/// The first badge line. Derived from [`PRODUCT`], so there is exactly one spelling of our name.
pub fn powered_by_line() -> String {
    format!("Powered by {PRODUCT}")
}

/// The badge's HTML. Deliberately inline-styled with `!important`: this element is not inside any
/// customer-controlled container, and the declarations defeat an attempt to hide it with a
/// stylesheet rule. The two lines and the link are the contract.
///
/// The `<style>` block travels WITH the badge (it is emitted only when the badge renders) and exists
/// for one reason: several customer shells centre the page with `body{display:flex}` — a campaign
/// player puts its `.card` in a centred flex row — so an appended element would sit BESIDE the card
/// instead of under it, which is neither "at the bottom" nor readable. `flex-wrap:wrap` plus a
/// `flex-basis:100%` item makes the badge its own full-width line under the card; on a plain block
/// body both declarations change nothing.
pub fn html(surface: Surface<'_>) -> String {
    format!(
        r##"<style id="is-powered-by-style">body{{flex-wrap:wrap !important}}#is-powered-by{{flex:0 0 100% !important;max-width:100% !important}}</style><div id="is-powered-by" data-is-powered-by="{product}" style="display:block !important;visibility:visible !important;opacity:1 !important;position:relative !important;z-index:2147483647 !important;width:100% !important;height:auto !important;overflow:visible !important;margin:36px auto 28px !important;padding:0 16px !important;text-align:center !important;background:transparent !important;font-family:system-ui,-apple-system,'Segoe UI',sans-serif !important;font-size:14px !important;line-height:1.55 !important;color:#475569 !important"><a href="{url}" rel="noopener" data-is-powered-by-link="1" style="display:inline-block !important;visibility:visible !important;opacity:1 !important;text-decoration:none !important;padding:10px 16px !important;border:1px solid #e2e8f0 !important;border-radius:12px !important;background:#f8fafc !important;color:#334155 !important"><span style="display:block !important;visibility:visible !important;opacity:1 !important;font-weight:600 !important;color:#1e293b !important">{powered_by}</span><span style="display:block !important;visibility:visible !important;opacity:1 !important;color:#475569 !important">{claim}</span></a></div>"##,
        product = PRODUCT,
        url = CLAIM_URL,
        powered_by = powered_by_line(),
        claim = surface.claim_line(),
    )
}

/// Insert the badge (when it should show) before `</body>`; pages without a body close get it
/// appended. Rendering happens on the SERVER, into the bytes — there is no client-side toggle a
/// visitor can flip.
pub fn inject(page: &str, surface: Surface<'_>, show: bool) -> String {
    if !show {
        return page.to_string();
    }
    let badge = html(surface);
    match page.rfind("</body>") {
        Some(i) => format!("{}{}{}", &page[..i], badge, &page[i..]),
        None => format!("{page}{badge}"),
    }
}

/// An icon tag for a customer page: the CUSTOMER's icon when they have one, otherwise a BLANK icon.
/// Never our own mark — a customer page must not carry the platform's favicon by fallback.
pub fn icon_tag(customer_icon: Option<&str>) -> String {
    match customer_icon.map(str::trim).filter(|s| !s.is_empty()) {
        Some(url) if url.starts_with('/') || url.starts_with("https://") => {
            format!(r#"<link rel="icon" href="{}">"#, url.replace('"', "&quot;"))
        }
        _ => BLANK_ICON.to_string(),
    }
}

/// Remove every operator-only region from a page that is about to be served to a customer. The
/// region is delimited in the HTML by [`INTERNAL_START`]/[`INTERNAL_END`]; an unterminated marker
/// drops the remainder rather than leaking it.
pub fn strip_internal(page: &str) -> String {
    let mut out = String::with_capacity(page.len());
    let mut rest = page;
    while let Some(start) = rest.find(INTERNAL_START) {
        let (head, marker_and_after) = rest.split_at(start);
        out.push_str(head);
        match marker_and_after.find(INTERNAL_END) {
            Some(end) => rest = &marker_and_after[end + INTERNAL_END.len()..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// True when the account's plan includes removing the badge (the `white_label` entitlement).
/// A lookup failure or a tier-less workspace answers `false`: the badge stays, fail-safe.
pub async fn removal_included(state: &AppState, account_id: Uuid) -> bool {
    crate::access::feature_gate::has_feature_access(state, &account_id.to_string(), ENTITLEMENT_KEY)
        .await
        .unwrap_or(false)
}

/// The customer's stored preference. Only meaningful together with [`removal_included`].
async fn hidden_preference(state: &AppState, account_id: Uuid) -> bool {
    let value: Option<Value> =
        sqlx::query_scalar("SELECT value FROM tenant_settings WHERE tenant_id = $1 AND key = $2")
            .bind(account_id)
            .bind(SETTINGS_KEY)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();

    value
        .and_then(|v| v.get(HIDDEN_FIELD).and_then(Value::as_bool))
        .unwrap_or(false)
}

/// The DERIVED answer a renderer asks: the badge shows unless the plan includes removal AND the
/// customer asked for it. A downgrade re-shows the badge on the next request with no job involved.
pub async fn shows_for(state: &AppState, account_id: Uuid) -> bool {
    if !removal_included(state, account_id).await {
        return true;
    }
    !hidden_preference(state, account_id).await
}

/// The line the refusal sentence names — the cheapest active tier that includes the entitlement,
/// read from the price list (never a hardcoded plan name).
pub async fn removal_plan_name(state: &AppState) -> Option<String> {
    sqlx::query_scalar(
        "SELECT pt.name
           FROM plan_tiers pt
           JOIN tier_features tf ON tf.tier_id = pt.id
           JOIN features f ON f.id = tf.feature_id
          WHERE f.key = $1 AND tf.enabled
          ORDER BY COALESCE(pt.price_monthly, 0), pt.name
          LIMIT 1",
    )
    .bind(ENTITLEMENT_KEY)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
}

/// The sentence a plan without the entitlement is refused with. Names the plan that includes it
/// when one exists; otherwise says the truth without inventing a tier.
pub fn refusal_sentence(plan: Option<&str>) -> String {
    match plan {
        Some(plan) => format!(
            "The “{powered_by}” badge stays on every public page your workspace publishes. Switching it \
             off is included in the {plan} plan — upgrade and this switch turns on. Until then it is \
             part of the page.",
            powered_by = powered_by_line()
        ),
        None => format!(
            "The “{powered_by}” badge stays on every public page your workspace publishes. Switching it \
             off is a plan entitlement this install has not put on sale yet.",
            powered_by = powered_by_line()
        ),
    }
}

/// The payload both badge routes answer and both halves of the console render.
async fn view(state: &AppState, account_id: Uuid) -> Result<Value, AppError> {
    let removable = removal_included(state, account_id).await;
    let hidden = hidden_preference(state, account_id).await;
    let visible = !(removable && hidden);
    let plan = if removable {
        None
    } else {
        removal_plan_name(state).await
    };

    Ok(json!({
        "product": PRODUCT,
        "claim_url": CLAIM_URL,
        "powered_by": powered_by_line(),
        "claim_line": Surface::Campaign { mechanic: "" }.claim_line(),
        "visible": visible,
        "removable": removable,
        "hidden": hidden,
        "upgrade_plan": plan,
        "sentence": if removable {
            String::new()
        } else {
            refusal_sentence(plan.as_deref())
        },
    }))
}

#[derive(Debug, Deserialize)]
pub struct BadgeSettingBody {
    #[serde(default)]
    pub hidden: bool,
}

/// `GET /api/v1/settings/public-page/badge` — what the badge is, whether it is showing, and whether
/// this plan may switch it off.
pub async fn get_badge_setting(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account = account_uuid(&auth.account_id)?;
    Ok(Json(view(&state, account).await?))
}

/// `PUT /api/v1/settings/public-page/badge` — the ONLY way to ask for removal, and it refuses
/// server-side (402 with a sentence) when the plan does not include it. Storing the preference is
/// allowed for entitled plans; the renderer still re-derives the answer on every page.
pub async fn put_badge_setting(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(body): Json<BadgeSettingBody>,
) -> Result<Json<Value>, AppError> {
    let account = account_uuid(&auth.account_id)?;

    if body.hidden && !removal_included(&state, account).await {
        let plan = removal_plan_name(&state).await;
        return Err(AppError::UpgradeRequired(refusal_sentence(plan.as_deref())));
    }

    sqlx::query(
        "INSERT INTO tenant_settings (tenant_id, key, value)
         VALUES ($1, $2, $3::jsonb)
         ON CONFLICT (tenant_id, key) DO UPDATE SET value = $3::jsonb, updated_at = NOW()",
    )
    .bind(account)
    .bind(SETTINGS_KEY)
    .bind(json!({ HIDDEN_FIELD: body.hidden }).to_string())
    .execute(&state.db)
    .await
    .map_err(|e| AppError::Internal(format!("DB error: {e}")))?;

    Ok(Json(view(&state, account).await?))
}

fn account_uuid(raw: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(raw).map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_free_page_renders_both_lines_and_the_link() {
        let page = inject(
            "<html><body><p>play</p></body></html>",
            Surface::Campaign {
                mechanic: "spin_wheel",
            },
            true,
        );
        assert!(page.contains("Powered by IncentiveSwift"));
        assert!(page.contains("Claim your free spin-to-win campaign"));
        assert!(page.contains(CLAIM_URL));
        // Rendered into the bytes, before the body close.
        assert!(page.find("is-powered-by").unwrap() < page.find("</body>").unwrap());
    }

    #[test]
    fn an_entitled_plan_renders_no_badge() {
        let page = inject("<html><body>x</body></html>", Surface::Quiz, false);
        assert!(!page.contains("Powered by"));
        assert!(!page.contains("is-powered-by"));
    }

    #[test]
    fn the_noun_belongs_to_the_surface() {
        assert_eq!(Surface::Quiz.claim_line(), "Claim your free quiz");
        assert_eq!(
            Surface::Gallery.claim_line(),
            "Claim your free judged contest"
        );
        assert_eq!(Surface::Rules.claim_line(), "Claim your free giveaway");
        assert_eq!(
            Surface::Campaign {
                mechanic: "scratch_card"
            }
            .claim_line(),
            "Claim your free scratch card"
        );
        // An unknown mechanic never borrows another surface's word.
        assert_eq!(
            Surface::Campaign {
                mechanic: "brand_new_mechanic"
            }
            .claim_line(),
            "Claim your free campaign"
        );
    }

    #[test]
    fn the_badge_cannot_be_hidden_by_a_surrounding_rule() {
        // Every declaration that could hide it is pinned inline with !important.
        let html = html(Surface::Quiz);
        for prop in [
            "display:block !important",
            "visibility:visible !important",
            "opacity:1 !important",
        ] {
            assert!(html.contains(prop), "badge must pin {prop}");
        }
        assert!(!html.contains("display:none"));
        assert!(!html.contains("visibility:hidden"));
    }

    #[test]
    fn the_badge_takes_its_own_full_width_line_on_a_flex_body() {
        // The player shell centres its card with body{display:flex}; an appended badge would sit
        // BESIDE the card. The badge carries flex-wrap + a 100% basis so it wraps underneath, and
        // that pair is emitted only together with the badge — no badge, no restyle of the page.
        let html = html(Surface::Quiz);
        assert!(html.contains("body{flex-wrap:wrap !important}"));
        assert!(html.contains("#is-powered-by{flex:0 0 100%"));
        let page = inject(
            "<html><body><div class=\"card\">x</div></body></html>",
            Surface::Quiz,
            true,
        );
        assert!(page.contains("is-powered-by-style"));
        let bare = inject(
            "<html><body><div class=\"card\">x</div></body></html>",
            Surface::Quiz,
            false,
        );
        assert!(!bare.contains("is-powered-by-style"));
        assert!(!bare.contains("flex-wrap"));
    }

    #[test]
    fn a_blank_favicon_stays_blank_and_never_falls_back_to_ours() {
        assert_eq!(icon_tag(None), BLANK_ICON);
        assert_eq!(icon_tag(Some("   ")), BLANK_ICON);
        assert!(!icon_tag(None).contains("incentiveswift"));
        // The customer's own icon is honoured when one is set.
        assert_eq!(
            icon_tag(Some("/uploads/logo.ico")),
            r#"<link rel="icon" href="/uploads/logo.ico">"#
        );
        // A non-URL value can never become an icon tag.
        assert_eq!(icon_tag(Some("javascript:alert(1)")), BLANK_ICON);
    }

    #[test]
    fn the_operator_guide_widget_never_reaches_a_customer_page() {
        let page = "<p>play</p><!-- is-internal-only:start --><script>guide()</script><!-- is-internal-only:end --></body>";
        let stripped = strip_internal(page);
        assert!(!stripped.contains("guide()"));
        assert!(stripped.contains("<p>play</p>"));
        assert!(stripped.contains("</body>"));
    }

    #[test]
    fn a_refusal_names_the_plan_that_includes_removal() {
        let with_plan = refusal_sentence(Some("Enterprise"));
        assert!(with_plan.contains("Enterprise"));
        assert!(with_plan.contains("Powered by IncentiveSwift"));
        assert!(!refusal_sentence(None).contains("Enterprise"));
    }

    #[test]
    fn the_claim_noun_is_derived_from_the_mechanic_vocabulary() {
        assert_eq!(mechanic_noun("SPIN_WHEEL"), "spin-to-win campaign");
        assert_eq!(mechanic_noun(" personality "), "personality quiz");
        assert_eq!(mechanic_noun(""), "campaign");
    }
}
