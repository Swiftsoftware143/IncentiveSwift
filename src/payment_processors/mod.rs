//! Payment processors — THREE selectable slots and ONE active processor per workspace (kanban t_0ad5f2d3).
//!
//! Port of the CoreSwift pattern (proved live on t_4241f51d). Every money path in this app was built
//! around one hosted-link / legacy `payment_providers` model, and the owner is now choosing between
//! Stripe direct, NMI and Electronic Payments (EPI). Rather than bake a processor into code, the choice
//! is a SETTING: each workspace may hold all three slots, exactly one of them is active, and switching
//! is one request.
//!
//! What this module owns:
//!   * the three slots, stored in `provider_keys` beside every other credential. The primary secret is
//!     `api_key` (sealed `enc:v1:` per workspace) and the companion credentials live one-per-value in
//!     `provider_keys.secrets`, sealed the same way. Nothing here is ever logged or returned in clear —
//!     reads answer `api_key_masked` and `secrets_masked`.
//!   * the active-processor setting (`payment_processor_settings`, one row per workspace).
//!   * a TEST CONNECTION per slot that never moves money: Stripe's `GET /v1/account`, NMI's read-only
//!     query API, and EPI/Merchant360's `GET /me`.
//!   * one signed receiver per provider. Each refuses an unsigned, forged or stale delivery with a 4xx
//!     BEFORE parsing the body, and a signed event is RECORDED, never acted on — no money state changes
//!     here. A receiver for a processor that is configured but NOT active answers 409 in words, which is
//!     what makes "switching the active processor changes which receiver is consulted" observable.
//!
//! Deliberately out of scope: prices, charging, subscriptions. This card makes the processor a setting.

pub mod slots;
pub mod test_connection;
pub mod webhooks;

use crate::state::AppState;
use axum::Router;

/// The account-admin surface. Session-authenticated like every other console module; the seat of the
/// credential is `provider_keys`, which is why this lives next to it rather than inside billing. There
/// is no feature gate here — IncentiveSwift's provider-keys screen carries none, and `route_policy`'s
/// `default_deny` is the app's authentication boundary.
pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        // GET  — the three slots, which is active, and the webhook address for each.
        // PUT  — choose the active processor (a setting, not a deploy).
        .route(
            "/",
            axum::routing::get(slots::list_processors).put(slots::set_active),
        )
        // POST — prove one slot's credentials with a call that cannot move money.
        .route(
            "/:provider/test",
            axum::routing::post(test_connection::test_processor),
        )
        .with_state(state)
}
