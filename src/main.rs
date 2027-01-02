//! IncentiveSwift ??? Multi-tenant Engagement & Capture Engine
//!
// REST API server providing gamified incentive mechanics, raffle/giveaway system,
// long-form qualifier, and loyalty program module.

#![allow(unused_variables, dead_code)]
#![allow(clippy::too_many_arguments)]
#![allow(clippy::redundant_locals)]
#![allow(clippy::doc_lazy_continuation)]
#![allow(clippy::if_same_then_else)]
#![allow(clippy::collapsible_match)]
#![allow(clippy::needless_borrows_for_generic_args)]
#![allow(clippy::type_complexity)]
#![allow(clippy::incompatible_msrv)]
#![allow(non_snake_case)]
mod email;
mod email_provider;
mod email_queue;
mod email_throttle;
mod lifecycle_emails;
mod login_throttle;
mod mail_cap;

pub mod access;
/// The fleet-standard auth boundary the canonical `integration_schema` module reads (`AuthUser`
/// with `is_admin`, accepting an admin session OR the admin's API key).
pub mod auth;

/// The describe config for `GET /api/v1/integration/schema` (CoreSwift data-mapping spec
/// 2026-11-13 §2). This is the ONE app-specific datum the byte-identical
/// `crate::integration_schema` module reads.
pub const SCHEMA: &integration_schema::AppSchema = &integration_schema::AppSchema {
    app: "incentiveswift",
    version: 1,
    entities: &[
        integration_schema::EntityConfig {
            key: "contacts",
            label: "Contacts",
            table: "contacts",
        },
        integration_schema::EntityConfig {
            key: "members",
            label: "Members",
            table: "loyalty_members",
        },
        integration_schema::EntityConfig {
            key: "entries",
            label: "Campaign entries",
            table: "entries",
        },
    ],
};
pub mod account_claim;
pub mod account_mint;
/// Generic action -> reward engine (kanban t_570d3193).
mod actions;
pub mod affiliate_provision;
mod anti_fraud;
pub mod billing;
mod body_deadline;
pub mod branding;
mod campaign_clock;
mod campaign_emails;
mod campaign_gallery;
mod campaign_gallery_page;
mod campaign_gallery_photo;
/// Automatic participation reward for a judged photo contest (kanban t_5952bfee).
mod campaign_participation;
mod campaign_path;
mod campaign_paths;
/// Logic-based completion redirects (kanban t_0e525c6f) — the bin crate declares its own module
/// tree, so this must appear here as well as in `lib.rs`.
pub mod campaign_redirects;
mod campaign_rules;
/// Cloudflare Turnstile on the public play door (kanban t_570d3193).
mod captcha;
pub mod compliance;
mod compliance_events;
mod config;
pub mod consent_capture;
pub mod consent_check;
/// The consent/suppression/identity tool set for `mcp`'s door (kanban t_be0695a8), kept in its
/// own module since it is one concern: forwarding to the shared ConsentLayer service.
mod consent_mcp;
pub mod consent_push;
/// Tell the OPERATOR when a customer's first password never reached them (2026-11-16, parity with
/// MissedCall Respondr commit 273e092). Without it a locked-out customer was only a badge on a
/// screen nobody opens.
mod credential_watch;
mod custom_site;
mod db;
pub mod delivery;
/// Signed tokens: the embed page and the signed page-visit redirect (kanban t_570d3193).
mod embed;
mod error;
mod features;
/// The "Submit Feedback" queue (kanban B209, t_2b4e36f9) — a signed-in user files an
/// idea / bug / complaint that records the account, person, app and screen; the platform
/// operator reads it on `GET /api/v1/feedback`.
pub mod feedback;
pub mod handlers;
pub mod image_store;
pub mod integration_schema;
pub mod iqs_validation;
/// The kiosk surface (kanban t_3afd8d6a): a tablet in a shop plays one campaign, pairs with a
/// 6-character code, and carries a device token instead of an account credential.
pub mod kiosk;
pub mod library;
/// The MCP door (10 read-only tools over the customer's own data, scoped to the account that owns
/// the key). Declared here as well as in `lib.rs` so the lib and bin carry the same module tree.
mod mcp;
pub mod mechanics;
/// Plan resolution for the ported private-inbox module — IncentiveSwift sells through
/// `plan_tiers`/`tier_features`, not CoreSwift's module registry.
mod module_registry;
/// The powered-by badge every customer page carries (fleet rule ARCHITECTURE 4.18, David
/// 2026-12-11): one shared component, derived labels, removal gated on the `white_label`
/// entitlement, refused server-side with a sentence. See `public_badge`.
/// The branded page a PAUSED campaign's public link answers instead of a dead end
/// (kanban t_3afd8d6a).
pub mod paused_page;
/// Three selectable payment-processor slots + one active per workspace (kanban t_0ad5f2d3).
pub mod payment_processors;
/// No account is ever left without a named plan tier (measured 2026-11-14: one real customer and
/// two canaries carried `plan_tier_id = NULL`, so their console showed no plan at all).
mod plan_seating;
mod play_page;
/// The private inbox (multi-address mail on the customer's own domain) and the workspace model,
/// ported from CoreSwift/ADASwift (kanban t_101cd6ca).
pub mod private_email;
/// Attribution for a workspace a test harness mints through the public signup
/// (`X-Swift-Harness`, kanban t_4a744754) — see `probe_harness`.
pub mod probe_harness;
mod probe_sweep;
mod public_badge;
mod quiz_defs;
mod quiz_delivery;
mod quiz_fields;
mod quiz_player;
pub mod r2_storage;
mod referral_engine;
pub mod referral_vesting;
pub mod rewards;
mod secret_box;
pub mod security;
mod short_paths;
/// BYO-Telnyx-key inbound: the workspace's own account public key (webhook signing key)
/// (kanban t_09bcb6fd).
pub mod sms_byok;
/// SMS opt-out handling: STOP / START / HELP keywords and the do-not-text list (kanban t_2953aded).
pub mod sms_opt_out;
/// The SMS credit wallet: one credit per text, monthly plan grant, rollover cap, BYO Telnyx key
/// (kanban t_3695b751).
pub mod sms_wallet;
mod smtp;
mod state;
pub mod subdomains;
/// The ONE mint of a self-serve signup unit (kanban t_3724204f) — see `account_mint`.
mod team_ctx;
mod template_render;
pub mod template_types;
mod theme;
pub mod workspace_host;
mod workspace_redirect;
pub mod workspaces;

use axum::{
    http::HeaderValue,
    middleware,
    routing::{delete, get, patch, post, put},
    Router,
};
use std::sync::Arc;
use tokio::signal;
use tower_http::{cors::CorsLayer, trace::TraceLayer};
use tracing_subscriber::EnvFilter;

/// Build a CORS origin predicate from allowed origins list.
fn cors_allowed_origins(allowed: &[String]) -> tower_http::cors::AllowOrigin {
    use std::sync::Arc;
    let origins: Vec<Arc<str>> = allowed.iter().map(|s| Arc::from(s.as_str())).collect();
    tower_http::cors::AllowOrigin::predicate(
        move |origin: &HeaderValue, _parts: &axum::http::request::Parts| {
            origins.iter().any(|allowed| {
                if let Ok(origin_str) = origin.to_str() {
                    origin_str == allowed.as_ref()
                } else {
                    false
                }
            })
        },
    )
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // EVERY boot-time code path runs in the SERVICE scope (kanban t_5a0bd4fa): the boot backfills,
    // the at-rest sealing passes and the host-side applier are cross-tenant system work, and a
    // pool connection checked out with NO declared scope is deliberately fail-closed (it sees no
    // rows). Per-connection HTTP tasks do not inherit this scope — each request gets its own from
    // `db::scope::request_scope` — so this widens nothing for a caller.
    crate::db::service_scope(run()).await
}

async fn run() -> anyhow::Result<()> {
    // ── CONSTRUCT-ONLY ROUTE PROOF (`<bin> check-routes`) ───────────────────────────────────────
    // Dispatched BEFORE the tracing subscriber, BEFORE the config's pools are dialled and BEFORE
    // `run_migrations` (kanban t_8f2e81d9; /opt/swift/rules/bootproof/incentiveswift.sh, deploy
    // step 0f). On 2026-12-09 a build compiled clean and then panicked WHILE axum CONSTRUCTED this
    // router (a duplicate mount), after migrations 0068-0070 had already been applied: the site
    // 502'd, the last-good image refused to start (sqlx VersionMissing — schema newer than the
    // binary) and the only exit was a fix-forward build. This mode builds the same graph with lazy
    // pools that never connect, so the class is refused at deploy time with `_sqlx_migrations`
    // untouched. `--self-test-overlap` is the positive control: it must panic.
    if std::env::args().nth(1).as_deref() == Some("check-routes") {
        return check_routes_mode().await;
    }

    // Initialize tracing
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_target(true)
        .with_thread_ids(true)
        .init();

    // ── Host-side applier mode ────────────────────────────────────────────────────────────────
    // The static marketing page + the three legal pages live on the HOST
    // (/opt/swift/nginx/www/incentiveswift/) and the server runs in a container with ZERO mounts
    // for them, so the request path never writes them (that attempt is what made
    // PUT /api/v1/admin/site answer 500 after its row had already committed — kanban t_3fb0d3d2).
    // Running the SAME binary on the host with this argument is what materializes them;
    // /opt/swift/bin/is-site-apply.sh drives it from cron (*/5). Checked BEFORE the config load,
    // the migrations/backfills and the listener — it needs DATABASE_URL and nothing else, and it
    // must never start a second API against the live port.
    //
    //   incentiveswift-api apply-site-settings            write only the files whose bytes changed
    //   incentiveswift-api apply-site-settings --check    render and report, write NOTHING
    //   incentiveswift-api apply-site-settings --emit DIR also drop the rendered bytes under DIR (a
    //                                                     read-only-in-SITE_ROOT comparison artifact)
    if std::env::args().nth(1).as_deref() == Some("apply-site-settings") {
        return apply_site_settings_mode().await;
    }

    // Load configuration
    let config = config::AppConfig::from_env()?;
    let config = Arc::new(config);

    // Build shared state (this also applies the migrations)
    let state = state::AppState::new(&config).await?;

    // Kanban t_7863696b: every account that exists today holds a key it can view. One-time (a
    // `fleet_data_backfills` marker gates it) so an account whose keys were deliberately revoked is
    // never re-minted behind its back.
    match handlers::api_keys::backfill_missing_keys(&state.db).await {
        Ok(n) => tracing::info!(minted = n, "account API keys: backfill complete"),
        Err(e) => tracing::warn!(error = ?e, "account API keys: backfill skipped"),
    }

    // At-rest guard, boot halves, for the payment_providers secret columns. The migration file
    // arms both CHECK constraints NOT VALID and is ledger-tracked, so it runs exactly once — this
    // call is what re-arms a constraint that went missing, seals any plaintext row that appears
    // afterwards, and validates the guard. Runs after the migrations, before the first request.
    billing::providers::seal_payment_provider_secrets(&state.db).await;

    // Same boot half for the system-mail credential (kanban t_a794cb09): both writers of
    // `admin_settings.email` seal before they store, and this is what seals a row that arrives
    // plaintext from a database restored out of an older dump — or from a writer added later.
    // A failure is logged, never fatal: a broken credential row must not stop the app booting.
    match email_provider::seal_legacy_config_secrets(&state.db).await {
        Ok(0) => {}
        Ok(n) => tracing::warn!(
            rows = n,
            "admin_settings.email: sealed legacy plaintext credential(s) at rest"
        ),
        Err(e) => tracing::error!(
            "admin_settings.email credential backfill failed (plaintext may remain at rest): {}",
            e
        ),
    }

    // Same boot half for the TENANT's own SMTP password (kanban t_123b886b). The bare
    // `tenant_settings.smtp_password` scalar is a LIVE credential — `delivery::sender::load_smtp_config`
    // hands it to lettre for every tenant-scoped send — and the tenant settings writer seals it. This
    // seals a row that arrives plaintext from a database restored out of an older dump, or from a
    // writer added later. Never fatal: a broken credential row must not stop the app booting.
    match delivery::sender::seal_legacy_tenant_smtp_passwords(&state.db).await {
        Ok(0) => {}
        Ok(n) => tracing::warn!(
            rows = n,
            "tenant_settings smtp_password: sealed legacy plaintext credential(s) at rest"
        ),
        Err(e) => tracing::error!(
            "tenant_settings smtp_password backfill failed (plaintext may remain at rest): {}",
            e
        ),
    }

    // Start background email ticker (flushes scheduled follow-ups/reminders)
    email_queue::spawn_email_ticker(state.clone());
    // The campaign clock: midpoint / 24-hour last chance / wrap-up, fired from campaign dates.
    campaign_clock::spawn_campaign_clock(state.clone());

    // Retire harness-tagged workspaces older than the fleet's 14-day residue window (kanban cron
    // 2026-11-09). The signup door already stamps `accounts.probe_harness` from the harness header
    // and the operator lists already hide those rows as "not a customer" — but nothing ever DELETED
    // them, so they accumulated for ever. First tick is immediate, so the deploy retires the
    // backlog; never fatal, a janitor must not take the app down.
    probe_sweep::spawn_probe_sweeper(state.db.clone());

    // Name the plan on an account that has none (cron 2026-11-14, measured: 3 of 8 live accounts
    // carried `plan_tier_id = NULL`, one of them a real customer). Every surface that names a level
    // reads that column, so a bare account showed no plan at all while its limits silently fell back
    // to free. One indexed anti-NULL UPDATE at boot; zero rows is the normal answer.
    plan_seating::spawn_plan_seater(state.db.clone());

    // Tell the OPERATOR when a customer's first password never reached them (kanban t_b4ca6bfe,
    // parity with MissedCall Respondr commit 273e092 / FunnelSwift / ADASwift). The signup door
    // already latches `accounts.password_undelivered` and the console badges it, but a badge is only
    // read by somebody who opens the Accounts screen — the measured incident is a customer locked
    // out for two days. First tick is immediate, so a deploy reports the existing backlog; a failing
    // pass is logged and the loop continues, because an alerter must never take the app down.
    credential_watch::spawn_credential_watch(state.db.clone());

    // CoreSwift lead-sync retry worker (kanban t_4b20c221): claims due rows from
    // coreswift_push_queue with FOR UPDATE SKIP LOCKED and re-posts them. A capture that could
    // not reach the hub is never dropped — it is retried with exponential backoff and its outcome
    // is corrected on the person's row once it lands.
    crate::delivery::coreswift_external::spawn_push_retry_worker(state.clone());
    crate::quiz_delivery::spawn_worker(state.clone());
    crate::rewards::delivery::spawn_worker(state.clone());

    // Request-body read deadline (kanban t_af70c0ca). Printed here so the number an operator sees
    // at boot is the number the middleware enforces — both come from this one config field.
    tracing::info!(
        "Request body-read deadline: {}s on every route that reads a body, 408 above that (BODY_READ_DEADLINE_SECS overrides, clamped 5..=300)",
        config.body_read_deadline_secs
    );

    // Stripe webhook freshness (kanban t_d9fb9e1b). Printed here for the same reason as the line
    // above: the number an operator sees at boot is the tolerance BOTH receivers enforce, because
    // both read this one config field. If every delivery starts landing in the refusal arm, the host
    // clock is the suspect — and the refusal's own log line carries the age it measured.
    tracing::info!(
        "Stripe webhook signature tolerance: {}s on both receivers, a delivery whose t= stamp is further from the host clock than that is refused (STRIPE_WEBHOOK_TOLERANCE_SECS overrides, clamped 30..=86400)",
        config.stripe_webhook_tolerance_secs
    );

    // Telnyx inbound webhook verification (kanban t_6c4eed85). Printed here so an operator sees at
    // boot whether the anonymous SMS receiver can verify a delivery at all: with no key it answers
    // 503 to every call and applies nothing, by design.
    tracing::info!(
        "Telnyx inbound webhook verification: TELNYX_PUBLIC_KEY is {} (fallback: admin_settings.telnyx_public_key), timestamp tolerance {}s (TELNYX_SIGNATURE_TOLERANCE_SECS overrides, clamped 30..=86400)",
        if config.telnyx_public_key.is_some() { "set" } else { "unset" },
        config.telnyx_signature_tolerance_secs
    );

    // The MCP door is built HERE, after the state, because its tools hand the SAME `&AppState` to
    // the shared server functions the REST doors call (kanban t_c526161a). Kept out of `AppState`
    // so the state never references itself; the router carries the door to `mcp::handle`.
    let mcp_door = std::sync::Arc::new(
        crate::mcp::build_door(state.clone())
            .map_err(|e| anyhow::anyhow!("mcp door refused to start: {e}"))?,
    );

    // Build router. The graph itself lives in `build_router` so the construct-only proof
    // (`check-routes`, rules/bootproof/incentiveswift.sh) builds the SAME graph with no database.
    let app = build_router(state.clone(), mcp_door);
    // THE WORKSPACE HOST (David, 2027-01-01) — wrapped OUTSIDE the router, because axum's
    // `.layer()` runs after a path was already matched: a middleware there cannot change which
    // route answers. This fallback router runs the middleware FIRST (it rewrites
    // `/<username>/<rest>` to `<rest>` and carries the workspace in the internal Host header) and
    // then hands the request to the real router, which matches the rewritten path.
    let app = Router::new().fallback_service(
        tower::ServiceBuilder::new()
            .layer(middleware::from_fn_with_state(
                state.clone(),
                crate::workspace_host::workspace_path,
            ))
            .service(app),
    );

    // Start background email ticker (flushes scheduled follow-ups/reminders)
    // Start server
    let addr = format!("{}:{}", config.host, config.port);
    tracing::info!("Starting IncentiveSwift API on {}", addr);

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

/// THE CONSTRUCT-ONLY MODE (`<bin> check-routes`, kanban t_8f2e81d9). It builds the COMPLETE
/// router graph and exits: it executes no query, binds no listener and spawns no worker. The pools
/// it hands the graph are `connect_lazy` — a URL is parsed, nothing is dialled — so the proof runs
/// with **no database at all**, structurally before any migration could advance the schema.
///
/// `--self-test-overlap` is the POSITIVE CONTROL: it mounts one path+method twice on a throwaway
/// router and lets axum panic while constructing. The shell probe requires that panic FIRST, so a
/// green on the real graph can never come from an instrument nobody has seen fire.
async fn check_routes_mode() -> anyhow::Result<()> {
    if std::env::args().any(|a| a == "--self-test-overlap") {
        eprintln!(
            "SELFTEST: mounting GET /__bootproof/overlap twice on a throwaway router — axum must panic"
        );
        let _planted = Router::<()>::new()
            .route("/__bootproof/overlap", get(|| async { "first" }))
            .route("/__bootproof/overlap", get(|| async { "second" }));
        // Unreachable on a working axum: the second `.route` panics (`Overlapping method route`).
        anyhow::bail!(
            "SELFTEST FAILED: the duplicate mount did NOT panic — the instrument cannot fire, so a \
             pass on the real graph would prove nothing"
        );
    }

    // A missing boot secret becomes a placeholder in this mode only: nothing in the route graph
    // dereferences JWT_SECRET / AES_ENCRYPTION_KEY while CONSTRUCTING. DATABASE_URL is required to
    // be a parseable URL but is never dialled.
    let config = Arc::new(config::AppConfig::from_env_construct_only()?);
    let state = state::AppState::construct_only(&config)?;
    let mcp_door = std::sync::Arc::new(
        crate::mcp::build_door(state.clone())
            .map_err(|e| anyhow::anyhow!("check-routes: mcp door refused to construct: {e}"))?,
    );
    let _app = build_router(state, mcp_door);
    println!("ROUTES-OK");
    Ok(())
}

/// The public-page fallback (kanban t_a3b25c31).
///
/// A workspace address never answers a bare "not found": a dead campaign link on a business that
/// still exists goes to that workspace's Redirect URL, or to https://incentiveswift.com/ when it
/// has none. `/api/*` is untouched — an unknown API path is a JSON 404, and a write method is never
/// redirected. The same rule covers a verified custom domain because `resolve_host` resolves both.
async fn public_fallback(
    axum::extract::State(state): axum::extract::State<state::AppState>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let path = req.uri().path().to_string();
    if path.starts_with("/api/") || path == "/mcp" {
        return (
            axum::http::StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "error": "Not found", "code": 404 })),
        )
            .into_response();
    }
    if req.method() != axum::http::Method::GET && req.method() != axum::http::Method::HEAD {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    }
    let host = crate::subdomains::request_host(req.headers());
    if crate::subdomains::is_platform_host(&host) {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    }
    // A SURFACE host (`<label>-surface.<base>`) is now an ALIAS for the canonical tablet address:
    // it 301s to `https://<label>.<base>/surface/<campaign-path>` (the query string rides along).
    // One canonical address means a tablet bookmarked against the old host follows the redirect and
    // keeps working, and there is never a second copy of the page that could drift. Only a
    // single-segment path names a campaign; anything else falls through to the dead-path redirect.
    if let Some(label) = crate::subdomains::surface_base_label(&host) {
        let slug = path.trim_matches('/').to_string();
        if !slug.is_empty() && !slug.contains('/') {
            let mut target = format!(
                "https://{}.{}/surface/{}",
                label,
                crate::subdomains::base_domain(),
                slug
            );
            if let Some(query) = req.uri().query() {
                target.push('?');
                target.push_str(query);
            }
            return crate::workspace_redirect::moved(&target);
        }
    }
    match crate::subdomains::resolve_host(&state.db, &host).await {
        Ok(Some(served)) => {
            let target = crate::workspace_redirect::destination_for(
                &state.db,
                served.workspace_id,
                &host,
                &path,
            )
            .await
            .unwrap_or_else(|_| crate::workspace_redirect::MARKETING_URL.to_string());
            crate::workspace_redirect::found(&target)
        }
        // A label on our own suffix that nobody holds is a dead link, not an unknown site.
        Ok(None) if crate::subdomains::platform_label(&host).is_some() => {
            crate::workspace_redirect::found(crate::workspace_redirect::MARKETING_URL)
        }
        // A host that belongs to nobody (an external domain) keeps the branded 404: it never
        // borrows another tenant's page, and the platform is not its destination.
        Ok(None) => (
            axum::http::StatusCode::NOT_FOUND,
            axum::response::Html(crate::custom_site::UNKNOWN_HOST_PAGE.to_string()),
        )
            .into_response(),
        Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// THE ROUTER GRAPH, in ONE place (kanban t_8f2e81d9). The live boot calls this, and so does
/// `<bin> check-routes` (rules/bootproof/incentiveswift.sh) — which is why a duplicate mount is
/// refused at DEPLOY time instead of after migrations: axum panics WHILE CONSTRUCTING, so the
/// proof constructs the very same graph the server serves.
fn build_router(state: state::AppState, mcp_door: std::sync::Arc<mcp_door::Door>) -> Router {
    let config = Arc::clone(&state.config);
    Router::new()
        // ── Workspaces and the private inbox (kanban t_101cd6ca, ported from ADASwift) ──────
        // Two sub-routers, each carrying this app's own credential boundary as a middleware
        // (`access::claims`) so every handler reads the SESSION's account and nothing else.
        .nest(
            "/api/v1/workspaces",
            crate::workspaces::router(state.clone()),
        )
        // ── The workspace reward bank (kanban t_bdb1eb18) ────────────────────────────────────
        // Rewards defined ONCE per workspace (value, stock, destination, message) and referenced by
        // campaigns; the ONE outbox worker in `rewards::delivery` sends every win from that config.
        .nest("/api/v1/rewards", crate::rewards::router(state.clone()))
        // ── The account-level LIBRARY BANKS (kanban t_86868d36, David 2026-12-15) ───────────
        // Questions, media, messages, destinations, legal documents and the sender identity —
        // stored ONCE per account and PICKED wherever a campaign, reward or quiz needs one.
        .nest("/api/v1/library", crate::library::router(state.clone()))
        // ── Consent layer operator door (kanban t_ad1234d5) ─────────────────────────────────
        // Every control on the Consent & permissions screen calls one of these routes; each
        // forwards to the shared ConsentLayer service with the credential of the account the
        // session acts for (never a tenant from the body). Roles: account admin / company_admin
        // = consent admin; any other signed-in member = operator.
        .nest(
            "/api/v1/consent",
            handlers::consent_handler::router(state.clone()),
        )
        .nest("/api/v1/feedback", crate::feedback::router(state.clone()))
        // ── INBOUND MAIL IS RETIRED (David, 2027-01-01) ─────────────────────────────────────
        // IncentiveSwift is OUTGOING only: campaign emails, notifications and replies the
        // workspace sends. Nobody has a mailbox here, so nothing receives mail: the inbox API,
        // the Mailgun inbound receiver and the SendGrid Inbound Parse receiver are not mounted.
        // The mail provider's DELIVERY-events receiver (a bounce or a spam complaint) stays:
        // it suppresses the address, which is what protects the shared sending reputation.
        .route(
            "/api/v1/webhooks/mailgun/events/:token",
            post(compliance_events::events_webhook),
        )
        // Public routes
        .route("/api/v1/health", get(handlers::health::health_check))
        // The customer's OWN hostname (fleet rule, David 2026-12-08: a screen that saves a row
        // nothing reads is decorative). `custom_domains` had no reader in the request path, so a
        // verified domain saved and then served nothing. This route is that reader: a Host matching
        // a verified, active row renders that workspace's public home; any other Host answers 404,
        // so the platform's own roots stay nginx's (`src/custom_site.rs`).
        .route("/", get(crate::custom_site::root_page))
        // Every public page an existing workspace does not have goes to its Redirect URL (else the
        // marketing site). Mounted as the router fallback so a NEW public page is never a 404 by
        // accident; `/api/*` keeps its own JSON 404.
        .fallback(public_fallback)
        // MCP door (kanban t_bfdfdd25). Mounted PUBLIC: the door is its OWN credential boundary —
        // it answers 401 with the JSON-RPC unauthorized code on a missing/bogus/revoked key, and a
        // valid api key is resolved to its owning account by `crate::mcp`. `default_deny` must not
        // intercept it, or the protocol's 401 shape would be replaced by the app's own 401 JSON.
        .route(
            "/mcp",
            // The door is cloned per request from the `Arc` built at boot (the same hand-off
            // MissedCall uses). A `post(handle)` + Extension layer cannot infer its error type on
            // axum's MethodRouter, and the door legitimately lives outside `AppState`.
            post({
                move |headers: axum::http::HeaderMap, body: axum::body::Bytes| {
                    let door = std::sync::Arc::clone(&mcp_door);
                    async move { crate::mcp::handle(door, headers, body).await }
                }
            })
            .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024)),
        )
        // Account email-branding logo, PUBLIC by design (kanban t_feab8aff): a mail client renders
        // `<img src>` with no credential, so a token-gated logo would never appear.
        .route(
            "/api/v1/branding/logo/:tenant_id",
            get(handlers::branding_handler::get_logo),
        )
        // Telnyx inbound SMS webhook. ANONYMOUS BY NECESSITY: Telnyx holds no session of ours,
        // so the handler verifies Telnyx's Ed25519 signature over `telnyx-timestamp|body`
        // against the account public key before parsing or writing anything, and fails closed
        // (503 unconfigured / 401 refused) — kanban t_6c4eed85. Listed in
        // `security::route_policy::PUBLIC_ROUTES` for the same reason.
        .route(
            "/api/v1/channels/inbound",
            post(handlers::sms_handler::channel_inbound_webhook),
        )
        .route(
            "/api/v1/campaigns/:slug",
            get(handlers::campaigns::get_campaign)
                .put(handlers::campaigns::update_campaign)
                .delete(handlers::campaigns::delete_campaign_by_id),
        )
        // What a delete would cost, and the data itself as a file (kanban t_3afd8d6a, comment 4):
        // the warning states real counts, and "download my data" exists on its own too.
        .route(
            "/api/v1/campaigns/:slug/impact",
            get(handlers::campaigns::campaign_impact),
        )
        .route(
            "/api/v1/campaigns/:slug/export.csv",
            get(handlers::campaigns::export_campaign_csv),
        )
        // The prize pool. `prize_draw` has always READ `config.prize_pool` and nothing ever WROTE
        // it, so every campaign answered 400 "Campaign has no prize_pool configured" and the loyalty
        // mechanic could not run. This is the writer (2026-10-01).
        .route(
            "/api/v1/campaigns/:slug/prize-pool",
            get(handlers::prize_pool_handler::get_prize_pool)
                .put(handlers::prize_pool_handler::set_prize_pool),
        )
        // Logic-based completion redirects (kanban t_0e525c6f): the console's Redirects panel reads
        // and replaces the rule set here, and previews a destination with the SAME matcher the play
        // doors run at completion.
        .route(
            "/api/v1/campaigns/:slug/redirects",
            get(handlers::campaign_redirects_handler::get_redirects)
                .put(handlers::campaign_redirects_handler::replace_redirects),
        )
        .route(
            "/api/v1/campaigns/:slug/redirects/preview",
            post(handlers::campaign_redirects_handler::preview_redirect),
        )
        .route(
            "/api/v1/campaigns/subdomain/:t_slug",
            get(handlers::campaigns::get_campaigns_by_subdomain),
        )
        .route(
            "/api/v1/campaigns/test-webhook",
            post(handlers::entries::test_entry_webhook),
        )
        .route(
            "/api/v1/entries",
            crate::kiosk::submission(state.clone(), handlers::entries::create_entry),
        )
        .route(
            "/api/v1/raffles/:slug/enter",
            crate::kiosk::submission(state.clone(), handlers::raffles::enter_raffle),
        )
        // Spin wheel / prize draw routes
        .route(
            "/api/v1/campaigns/:slug/spin",
            crate::kiosk::submission(state.clone(), handlers::spin_handler::spin),
        )
        .route(
            "/api/v1/campaigns/:slug/spin-status",
            get(handlers::spin_handler::spin_status),
        )
        // Score reveal
        .route(
            "/api/v1/campaigns/:slug/score-reveal",
            crate::kiosk::submission(state.clone(), handlers::score_reveal_handler::score_reveal),
        )
        // Scratch card
        .route(
            "/api/v1/campaigns/:slug/scratch-card",
            crate::kiosk::submission(state.clone(), handlers::scratch_handler::scratch),
        )
        // Mystery reveal
        .route(
            "/api/v1/campaigns/:slug/mystery",
            crate::kiosk::submission(state.clone(), handlers::mystery_handler::mystery),
        )
        // Countdown (urgency gate)
        .route(
            "/api/v1/campaigns/:slug/countdown",
            crate::kiosk::guarded(
                state.clone(),
                get(handlers::countdown_handler::countdown_get)
                    .post(handlers::countdown_handler::countdown_post),
            ),
        )
        // Poll (single-question vote + results)
        .route(
            "/api/v1/campaigns/:slug/poll",
            crate::kiosk::submission(state.clone(), handlers::poll_handler::poll_vote),
        )
        .route(
            "/api/v1/campaigns/:slug/poll/results",
            get(handlers::poll_handler::poll_results),
        )
        // Chat funnel (conversational bubble quiz)
        .route(
            "/api/v1/campaigns/:slug/chat",
            post(handlers::chat_handler::chat),
        )
        // Long-form qualifier (logic-based scoring)
        .route(
            "/api/v1/campaigns/:slug/long-form-qualifier",
            crate::kiosk::submission(
                state.clone(),
                handlers::long_form_qualifier_handler::long_form_qualifier,
            ),
        )
        .route("/api/v1/loyalty/checkin", post(handlers::loyalty::checkin))
        .route(
            "/api/v1/loyalty/online/visit",
            post(handlers::loyalty::online_visit),
        )
        .route(
            "/api/v1/loyalty/online/share",
            post(handlers::loyalty::online_share),
        )
        .route(
            "/api/v1/loyalty/online/referral-click",
            post(handlers::loyalty::referral_click),
        )
        .route(
            "/api/v1/loyalty/online/stats/:code",
            get(handlers::loyalty::online_stats),
        )
        // Loyalty points redemption of bank rewards (member-facing, public by the member's own
        // referral handle — the same handle online stats/visit resolve). The console/MCP door is
        // `incentiveswift_list_points_rewards`, which calls the SAME server function
        // (`rewards::points_redeemable`) as the list arm below.
        .route(
            "/api/v1/loyalty/points/rewards",
            get(crate::rewards::member_points_rewards),
        )
        .route(
            "/api/v1/loyalty/points/redeem",
            post(crate::rewards::redeem_points),
        )
        // Reward image + claim surface, PUBLIC (kanban t_bdb1eb18 follow-on). The image is rendered
        // by a result page or an email `<img>` with no credential; the claim read/write is keyed by
        // an unguessable delivery code minted at win time. Both live OUTSIDE the `/api/v1/rewards`
        // nest so the session middleware cannot 401 a mail client or a winner mid-claim.
        .route(
            "/api/v1/reward-image/:reward_id",
            get(crate::rewards::terms::get_reward_image),
        )
        .route(
            "/api/v1/reward-claim/:code",
            get(crate::rewards::terms::get_claim).post(crate::rewards::terms::post_claim),
        )
        // A media-bank image, PUBLIC by design (kanban t_86868d36): an email `<img>`, a result page
        // or a certificate renders it with no credential, keyed by an unguessable uuid. Lives
        // OUTSIDE the `/api/v1/library` nest so the claims middleware cannot 401 it.
        .route(
            "/api/v1/library-media/:id",
            get(crate::library::media_image),
        )
        // The served legal page for reward terms (owner 2026-12-15): portfolio/admin accounts link
        // their result page's "Terms" here; every other account opens the same DB text in a modal.
        .route("/legal", get(crate::rewards::terms::legal_page))
        // Viral campaign engine -- Phase 1 (public)
        .route(
            "/api/v1/earn/:channel_code",
            get(handlers::viral_handler::earn_click_through),
        )
        .route(
            "/api/v1/c/:campaign_slug",
            get(handlers::viral_handler::campaign_share_link),
        )
        // Per-campaign referral links (kanban: viral referral links with tracking). The short alias
        // `/r/{code}` and the campaign-scoped `/{campaign_path}/r/{code}` both record a click and
        // send the visitor to the campaign's public page with ?ref=<code> attributed. Host-scoped:
        // the code resolves within the workspace the request host serves, and the code alone names
        // its campaign, so a wrong campaign path never credits a different campaign.
        .route(
            "/r/:code",
            get(handlers::viral_handler::referral_link_short),
        )
        .route(
            "/:campaign_path/r/:code",
            get(handlers::viral_handler::referral_link_scoped),
        )
        // FunnelSwift tag provision webhook — auto-provision contacts (no auth, internal key)
        .route(
            "/api/v1/internal/tag-provision",
            post(handlers::tag_provision_handler::handle_tag_provision),
        )
        // FunnelSwift tag → free ACCOUNT door (kanban t_3724204f). The same shared internal key
        // credentials it; the master switch SHIPS ON (code default true), so a fresh install has
        // the door open and an operator closes it in the console
        // (`admin_settings.provision_from_tags_enabled`).
        .route(
            "/api/v1/internal/provision-free-account",
            post(handlers::tag_provision_handler::handle_provision_free_account),
        )
        // FunnelSwift AFFILIATE provisioning (kanban t_0349df76). Deliberately OUTSIDE `/api/v1`:
        // its credential is an HMAC over the raw body, judged on the bytes before anything is
        // parsed (`affiliate_provision::handle_provision`), not a session and not the shared
        // `x-internal-key`. It mints through the same ONE writer as the signup door and writes the
        // account's affiliate attribution once, at creation.
        .route(
            "/api/internal/provision",
            post(affiliate_provision::handle_provision),
        )
        .route(
            "/api/v1/internal/portfolio-companies",
            post(handlers::portfolio_handler::internal_create_portfolio_company),
        )
        .route(
            "/api/v1/internal/portfolio-sync",
            post(handlers::portfolio_sync_handler::portfolio_sync_internal),
        )
        // Account-scoped internal campaign list for a sibling app (kanban t_28ecf461). The
        // credential is the connected account's OWN IncentiveSwift API key — `x-internal-key` or
        // `Authorization: Bearer`, resolved to one account by the handler — never the shared
        // internal key, which names no account.
        .route(
            "/api/v1/internal/campaigns",
            get(handlers::internal_campaigns::list_internal_campaigns),
        )
        // Loyalty V2 — Purchase Verification & Vouchers (public)
        // POST /api/v1/loyalty/generate-pin and POST /api/v1/loyalty/issue-voucher were RETIRED
        // here (kanban t_b209d263). Neither took an `AuthenticatedUser` and neither carried an
        // account predicate, so an uncredentialed caller could mint a live voucher (with a
        // caller-chosen `discount_value`) or a pending `purchase_verifications` row against ANY
        // active campaign, for ANY contact id, subject to no role check.
        //   * issue-voucher had exactly ONE caller in the 8-app fleet — MultiDirectory's
        //     `src/handlers/tag_automation.rs::execute_voucher_action` — and that call path is
        //     retired: MD retired the IncentiveSwift loyalty integration on 2026-09-23
        //     (`service="incentiveswift"` is refused with 400), its `tag_rules` table has 0 rows
        //     ever, and the MD console's tag-rule form does not even offer `issue_voucher` as an
        //     action. Nothing was left to predicate against, and no role bypass was invented.
        //   * generate-pin had 0 callers anywhere and was the sole writer of
        //     `purchase_verifications` (0 rows ever).
        // 0 nginx hits for either path over 718k log lines. Both tables were empty before and
        // after (proof: /opt/swift/audits/t_b209d263/proof.py).
        // POST /api/v1/loyalty/verify-purchase was RETIRED here too (kanban t_7a16bf0b): the
        // AuthenticatedUser-guarded reader of `purchase_verifications`. It was correctly guarded
        // (it scoped the contact through `contact_tenants`), but with its only writer
        // `generate_pin` retired above it could never find a `pending` row — 404 for every caller
        // forever — and it was the sole caller of `loyalty_v2::issue_rotation_voucher` (also
        // retired). Nothing called the route: 0 nginx hits over 719k log lines, no served page,
        // no fleet app. Proof: /opt/swift/audits/t_7a16bf0b/proof.py.
        // Account-level loyalty routes (via auth)
        .route(
            "/api/v1/loyalty/referrals",
            get(handlers::loyalty_v2::get_referrals),
        )
        .route(
            "/api/v1/loyalty/referrals/create",
            post(handlers::loyalty_v2::account_create_referral),
        )
        .route(
            "/api/v1/loyalty/rewards",
            get(handlers::loyalty_v2::get_rewards),
        )
        // The account's own redemptions (pending first). Static segment, so it cannot be confused
        // with `/loyalty/rewards/:id/approve` — a different path length entirely.
        .route(
            "/api/v1/loyalty/rewards/earned",
            get(handlers::loyalty_v2::list_account_rewards_earned),
        )
        // GET /api/v1/loyalty/vouchers, GET /api/v1/loyalty/my-vouchers/:contact_id and
        // POST /api/v1/loyalty/claim-voucher were RETIRED here (kanban t_30dfc98c), together with
        // their handlers (`loyalty_v2::get_vouchers` / `list_my_vouchers` / `claim_voucher` +
        // `ClaimVoucherRequest`) and the `vouchers` table itself. Their only producer was the
        // anonymous survey-response mint retired in t_3bde2e27; with it gone, no writer of a
        // `vouchers` row survives anywhere in the 8-app fleet (t_b209d263 retired `generate_pin`
        // /`issue_voucher`, t_7a16bf0b `verify_purchase`/`issue_rotation_voucher`), the table has
        // held 0 rows ever, and the only live caller of `GET /loyalty/vouchers` was the served
        // console's Vouchers tab (1 browser hit in 693,108 nginx lines, 0 fleet callers). Keeping
        // a mounted read surface nothing can ever populate only advertises a capability that does
        // not exist, so the whole surface goes and the table is dropped in
        // migrations/20261004_drop_vouchers.sql. Proof: /opt/swift/audits/t_30dfc98c/proof.py.
        // POST /api/v1/loyalty/expire-vouchers was RETIRED here (kanban t_5e244255): an anonymous
        // mutation on a public mount that expired EVERY active voucher for EVERY account, called by
        // no cron, no repo and no page (0 nginx hits). The fleet's expiry sweep is MultiDirectory's
        // own /api/v1/networks/<slug>/clear/expire (scripts/md-clear-expire.sh).
        // Purchase Verify (business scanner — auto-credit)
        .route(
            "/api/v1/loyalty/purchase/verify",
            post(handlers::loyalty_v2::purchase_verify),
        )
        // The counter screen shows the business its OWN PIN before a purchase is credited; the
        // admin-gated tenant route 403s a plain owner, so the read lives here, self-scoped. PUT is
        // the owner's OWN rotation of a compromised PIN (`loyalty_v2::set_purchase_pin`) — before it
        // the column was write-once at account creation and a reset was a manual DB operation.
        .route(
            "/api/v1/loyalty/purchase/pin",
            get(handlers::loyalty_v2::purchase_pin).put(handlers::loyalty_v2::set_purchase_pin),
        )
        // POST /api/v1/business/pledge and GET /api/v1/business/pledges/:business_id were RETIRED
        // here (kanban t_5e244255): the anonymous half of the never-wired MultiDirectory pledge
        // integration - 0 callers, 0 nginx hits, `business_pledges` 0 rows, and `business_id` is a
        // directory entity, so no account owner is derivable in this app. The live pledge flow is
        // the admin-guarded /api/v1/admin/pledges family the admin console already uses.
        // POST /api/v1/loyalty/redeem-reward was RETIRED here (kanban t_32c87f33): an anonymous,
        // unscoped mutation that took campaign_slug + reward_tier_id + contact_id, three ids the
        // caller does not own, then deducted that contact's points and wrote a reward row with NO
        // credential and NO treasury/float check. 0 callers in the 8-app fleet, 0 nginx hits ever,
        // no served page calls it, and it is the last remnant of a dead redemption family (its
        // sibling redemption path in loyalty_badges.rs went in t_5e244255, which was also the ONLY
        // writer of point_redemption_log — the rows the float/burn rule measures). A contact cannot
        // authenticate in this app at all, so there is no customer to scope it to; the live
        // redemption flow is the AuthenticatedUser-guarded /loyalty/rewards/:id/{approve,deny} the
        // admin console's Rewards/Ledger tabs already use.
        .route(
            "/api/v1/loyalty/rewards-earned/:contact_id",
            get(handlers::loyalty_v2::list_rewards_earned),
        )
        // The external loyalty surface (tag-contact / grant-credits / register-member /
        // external program lookup) was RETIRED here (kanban t_f76c9950): measured on the live app,
        // nothing called it, two of its four arms carried NO credential at all (an anonymous
        // caller could mint a `company_admin` account and enrol members), and its only issuance
        // path let any tenant mint a GLOBAL system_api_key. IncentiveSwift's host-to-host seam is
        // the `x-internal-key` /api/v1/internal/* family; MultiDirectory's loyalty is native.
        // Public program lookup for the QR landing page. The customer who scans
        // the QR has no account, so this one carries no auth and no API key.
        .route(
            "/api/v1/loyalty/public/program/:slug",
            get(handlers::loyalty::public_program),
        )
        // POST /api/v1/campaigns/external/survey-response was RETIRED here (kanban t_3bde2e27).
        // Measured on the deployed binary 98ab2c0012ed4396: the arm took NO credential, and an
        // anonymous caller who named a live `directory-*` campaign slug minted an ACTIVE $50
        // `restaurant_card` voucher, injected a `contacts` row from the caller-supplied email,
        // awarded 100 Zaarcash and fired the voucher webhook — repeat calls minted again
        // (unbounded). Same class as t_b209d263. Its only named caller (MultiDirectory, on
        // onboarding completion) retired the IncentiveSwift loyalty integration on 2026-09-23
        // (`service="incentiveswift"` answers 400; MD credits rewards natively now). Census:
        // 0 nginx hits over 692,556 access-log lines, 0 fleet callers, 0 served-root call sites.
        // This was also `vouchers`' LAST writer. Its three mounted readers were RETIRED and the
        // table dropped in kanban t_30dfc98c (see the note at the loyalty/vouchers mount above).
        // Business accounts (Phase 1: directory business integration)
        .route(
            "/api/v1/business/register",
            post(handlers::business_handler::register_business),
        )
        .route(
            "/api/v1/business/:business_id/stats",
            get(handlers::business_handler::get_business_stats),
        )
        // Campaign widget (embeddable for directory listings)
        .route(
            "/api/v1/campaigns/:slug/widget",
            get(handlers::business_handler::get_campaign_widget),
        )
        // Loyalty Plans — subscription tiers for business loyalty gating
        .route(
            "/api/v1/loyalty/plan/status",
            get(handlers::loyalty_plans::plan_status),
        )
        .route(
            "/api/v1/loyalty/plans",
            get(handlers::loyalty_plans::list_plans),
        )
        .route(
            "/api/v1/loyalty/subscribe",
            post(handlers::loyalty_plans::subscribe),
        )
        // POST /api/v1/loyalty/webhook/stripe was RETIRED here (kanban t_b474bd74): it was a SECOND
        // Stripe address, and Stripe issues one signing secret PER ENDPOINT while this app stores one
        // signing secret per account (`payment_providers_account_provider_type_key UNIQUE
        // (account_id, provider_type)`), so the second address could never be verified by the key the
        // console accepts and the loyalty-plan purchase was silently dead at whichever address the
        // operator's one Stripe endpoint did not point at. The loyalty-plan arms now run inside the
        // ONE Stripe address, `POST /api/v1/webhooks/stripe` (`billing::webhooks`), which dispatches a
        // `checkout.session.completed` to the arm that owns the session id it names: platform plan
        // (`checkout_sessions`, kind=plan) or loyalty plan (`stripe_checkout_sessions`).
        // Treasury / ledger
        .route(
            "/api/v1/admin/treasury/summary",
            get(handlers::treasury_handler::treasury_summary),
        )
        .route(
            "/api/v1/admin/treasury/businesses",
            get(handlers::treasury_handler::business_ledgers),
        )
        .route(
            "/api/v1/admin/treasury/issuance-log",
            get(handlers::treasury_handler::issuance_log),
        )
        .route(
            "/api/v1/admin/treasury/expire-points",
            post(handlers::point_expiry_handler::expire_points),
        )
        // B2B Supplier milestones
        .route(
            "/api/v1/loyalty/supplier/milestone",
            post(handlers::supplier_handler::record_milestone),
        )
        .route(
            "/api/v1/loyalty/supplier/milestones/:business_id",
            get(handlers::supplier_handler::get_milestones),
        )
        // Clearinghouse configuration
        .route(
            "/api/v1/admin/treasury/state",
            get(handlers::treasury_engine_handler::get_state),
        )
        .route(
            "/api/v1/admin/treasury/funding",
            get(handlers::treasury_engine_handler::list_funding)
                .post(handlers::treasury_engine_handler::record_funding),
        )
        // THE CLEARING DOORS (kanban t_8e014de6): the ONE write that makes a payment count toward the
        // balance, and its mirror when the provider puts a cleared payment on hold. Both record a state
        // that already exists at the provider; neither moves money.
        .route(
            "/api/v1/admin/treasury/funding/:id/clear",
            axum::routing::post(handlers::treasury_engine_handler::clear_funding),
        )
        .route(
            "/api/v1/admin/treasury/funding/:id/hold",
            axum::routing::post(handlers::treasury_engine_handler::hold_funding),
        )
        .route(
            "/api/v1/admin/treasury/rule",
            axum::routing::put(handlers::treasury_engine_handler::set_rule),
        )
        .route(
            "/api/v1/admin/treasury/holds",
            get(handlers::treasury_engine_handler::list_holds),
        )
        .route(
            "/api/v1/admin/treasury/holds/:id/resolve",
            axum::routing::post(handlers::treasury_engine_handler::resolve_hold),
        )
        .route(
            "/api/v1/treasury/rules",
            get(handlers::treasury_engine_handler::get_business_rules),
        )
        .route(
            "/api/v1/admin/clearinghouse/config",
            get(handlers::clearinghouse_config_handler::get_treasury_config)
                .put(handlers::clearinghouse_config_handler::update_treasury_config),
        )
        .route(
            "/api/v1/admin/clearinghouse/caps",
            get(handlers::clearinghouse_config_handler::get_category_caps)
                .put(handlers::clearinghouse_config_handler::update_category_cap),
        )
        .route(
            "/api/v1/admin/clearinghouse/supplier-config",
            get(handlers::clearinghouse_config_handler::get_supplier_config),
        )
        .route(
            "/api/v1/admin/clearinghouse/supplier-config/:id",
            put(handlers::clearinghouse_config_handler::update_supplier_config),
        )
        // The anonymous loyalty Badge + Enrollment surface was RETIRED here (kanban t_5e244255):
        // GET /api/v1/loyalty/badge/business/:business_id, .../badge/supplier/:supplier_id,
        // .../badge/member/:contact_id, GET /api/v1/loyalty/badges/program/:program_slug and
        // POST /api/v1/loyalty/enroll + /unenroll. Measured live 2026-10-04: 0 callers in the
        // 8-app fleet (MultiDirectory's loyalty is native), 0 nginx hits, `loyalty_enrollments`
        // 0 rows - and with `enroll` gone nothing can ever write one, so every badge arm could
        // only ever have answered "not enrolled". The business/supplier ids are MultiDirectory
        // entities, so no account owner is derivable in THIS app; the sibling external surface
        // was retired the same way (t_f76c9950).
        // The operator's member ROSTER (2026-10-19): `loyalty_members` rows are written by the
        // public check-in page, but every per-member arm below needs an id the console had no way
        // to obtain — the admin dashboard answered totals only. Private by default-deny: it is in
        // neither PUBLIC list, so `security::route_policy` requires a credential and the handler
        // scopes the read to the caller's own programme.
        .route(
            "/api/v1/loyalty/members",
            get(handlers::loyalty_badges::program_members),
        )
        // The same roster as a spreadsheet (2026-11-13). The list above stops at 500 rows because
        // it feeds a table; the file is the complete set, and it is the owner's own customer data.
        // Registered here so it inherits the default-deny posture: credential required, and the
        // handler scopes the read to a programme the caller owns.
        .route(
            "/api/v1/loyalty/members/export",
            get(handlers::loyalty_badges::program_members_export),
        )
        // Loyalty QR endpoints (Phase 3)
        .route(
            "/api/v1/loyalty/member/:member_id/qr",
            get(handlers::loyalty_badges::get_member_qr),
        )
        .route(
            "/api/v1/loyalty/member/:member_id/qr/regenerate",
            post(handlers::loyalty_badges::regenerate_member_qr),
        )
        // POST /api/v1/loyalty/scan (an anonymous clearinghouse points award) and GET
        // /api/v1/loyalty/scans/business/:business_id were RETIRED here (kanban t_5e244255): 0
        // callers, `loyalty_scans` 0 rows, and the counter QR flow is POST /api/v1/loyalty/checkin
        // (www-app/loyalty-checkin.html) - never this arm. The authenticated member read stays.
        .route(
            "/api/v1/loyalty/scans/member/:member_id",
            get(handlers::loyalty_badges::get_member_scans),
        )
        // Loyalty Dashboard endpoints (Phase 5)
        .route(
            "/api/v1/loyalty/dashboard/member/:member_id",
            get(handlers::loyalty_badges::member_dashboard),
        )
        .route(
            "/api/v1/loyalty/dashboard/admin/:program_slug",
            get(handlers::loyalty_badges::admin_dashboard),
        )
        // The Integration Center was RETIRED here (kanban t_5e244255): POST /api/v1/integration/keys,
        // GET /api/v1/integration/keys/:owner_type/:owner_id, DELETE /api/v1/integration/keys/:key_id
        // and GET /api/v1/integration/services. It was an ANONYMOUS mint / list / REVOKE of API keys
        // for `owner_type=business|supplier` ids that are MultiDirectory entities - no owner is
        // derivable in this app, 0 callers, 0 nginx hits. The two pre-existing `api_keys` rows are
        // directory-owned and untouched; account-scoped key management stays at /api/v1/api-keys.
        // Credits system (used by MultiDirectory proxy)
        .route(
            "/api/v1/credits/balance",
            get(handlers::credits_handler::get_balance),
        )
        .route(
            "/api/v1/credits/history",
            get(handlers::credits_handler::get_history),
        )
        // ── Texting screen + SMS credit wallet (kanban t_3695b751). The Texting screen in the
        // console is the caller of all three: the wallet read, the mode switch, and (admin pillar
        // Tenant & Billing / ops) the monthly grant run.
        .route(
            "/api/v1/sms/credits",
            get(handlers::sms_credits_handler::get_sms_credits),
        )
        .route(
            "/api/v1/sms/credits/threshold",
            put(handlers::sms_credits_handler::set_sms_alert_threshold),
        )
        .route(
            "/api/v1/sms/mode",
            put(handlers::sms_credits_handler::set_sms_mode),
        )
        .route(
            "/api/v1/sms/webhook-key",
            put(handlers::sms_credits_handler::put_webhook_key),
        )
        .route(
            "/api/v1/sms/webhook-key/fetch",
            post(handlers::sms_credits_handler::fetch_webhook_key),
        )
        .route(
            "/api/v1/admin/sms/credits",
            get(handlers::sms_credits_handler::admin_list_sms_credits),
        )
        .route(
            "/api/v1/admin/sms/credits/run-grants",
            post(handlers::sms_credits_handler::admin_run_sms_grants),
        )
        .route(
            "/api/v1/admin/sms/credits/add",
            post(handlers::sms_credits_handler::admin_add_sms_credits),
        )
        // Portfolio comp credits (kanban t_90368bb5): the operator setting that says whether the
        // portfolio companies (portfolio_companies.account_id) get an automatic monthly comp grant
        // on top of their plan grant, and how much. DATA in admin_settings.sms_portfolio_comp.
        .route(
            "/api/v1/admin/sms/credits/portfolio-comp",
            get(handlers::sms_credits_handler::get_portfolio_comp)
                .put(handlers::sms_credits_handler::set_portfolio_comp),
        )
        .route(
            "/api/v1/sms/credits/packs",
            get(handlers::sms_credits_handler::get_credit_packs),
        )
        .route(
            "/api/v1/sms/credits/packs/checkout",
            post(handlers::sms_credits_handler::checkout_credit_pack),
        )
        // Number pass-over (admin): assign / reassign / release a phone number on the fleet Telnyx
        // account to a workspace. Admin-guarded by path (/api/v1/admin/*).
        .route(
            "/api/v1/admin/sms/numbers",
            get(handlers::sms_numbers_handler::list_numbers)
                .post(handlers::sms_numbers_handler::assign_number),
        )
        .route(
            "/api/v1/admin/sms/numbers/:id",
            put(handlers::sms_numbers_handler::update_number)
                .delete(handlers::sms_numbers_handler::release_number),
        )
        // Admin routes
        .route(
            "/api/v1/admin/pledges",
            get(handlers::loyalty_v2::list_pending_pledges),
        )
        .route(
            "/api/v1/admin/pledges/:id/review",
            post(handlers::loyalty_v2::review_pledge),
        )
        // The operator's revenue view: upgrade attempts that never became money. `billing::checkout`
        // records every refused attempt as `checkout_sessions.status = 'provider_missing'` and tells
        // the CUSTOMER "the platform team can activate this plan for your workspace by hand" — until
        // this route nothing in either console read those rows, so that promise had no screen behind
        // it. Admin-guarded by path (security::auth::admin_guard over /api/v1/admin/*).
        .route(
            "/api/v1/admin/checkout-requests",
            get(handlers::admin_handler::list_checkout_requests),
        )
        // Rotation Config API — RETIRED (kanban t_8e9d3a52). The five arms
        //   POST   /api/v1/admin/rotation-configs
        //   GET    /api/v1/admin/rotation-configs/:campaign_slug
        //   POST   /api/v1/admin/rotation-members
        //   GET    /api/v1/admin/rotation-members/:config_id
        //   DELETE /api/v1/admin/rotation-members/:config_id/:business_id
        // wrote `rotation_configs` / `rotation_group_members`, whose ONLY consumer was
        // `loyalty_v2::issue_rotation_voucher` (retired in t_7a16bf0b). Both tables have 0 rows
        // ever; nothing reads what they write. The arms ARE admin-guarded (security::auth::
        // admin_guard, path-based over /api/v1/admin/*) — contrary to the card, which called them
        // anonymous; measured live, anon=401 and company_admin=403. Operator token = LIVE handler:
        // POST rotation-configs 200 + row, GET 200, POST rotation-members **500 forever** (the ON
        // CONFLICT target has no unique constraint — a second, independent defect), GET 200.
        // A scope+wire arm would need the retired anonymous generator back and a credential a
        // contact cannot hold, so RETIRE. 0 nginx hits over 692,285 access-log lines; no served
        // call site; no fleet caller. Drop of the now-orphaned tables is a separate card.
        // Proof: /opt/swift/audits/t_8e9d3a52/proof.py.
        // Offers CRUD (admin endpoints)
        .route(
            "/api/v1/admin/offers",
            get(handlers::offers_handler::list_offers).post(handlers::offers_handler::create_offer),
        )
        .route(
            "/api/v1/admin/offers/:id",
            get(handlers::offers_handler::get_offer)
                .put(handlers::offers_handler::update_offer)
                .delete(handlers::offers_handler::delete_offer),
        )
        // TENANT-SCOPED Offers CRUD (measured live 2026-10-17). The SAME handlers, reachable by the
        // business the offers belong to. Why the twin is needed: `security::auth::admin_guard`
        // refuses every `/api/v1/admin/*` path to a caller whose role is not `admin`/`super_admin`,
        // and `company_admin` is exactly the role a self-service signup gets
        // (`handlers::auth_handler::register`) — so the console's Offers screen answered
        // `403 GET /api/v1/admin/offers` for EVERY real customer (reproduced by the operator-console
        // scan on a fresh probe account), while the handlers themselves carried no role logic.
        // Writes are now restricted to the account owner inside the handlers; the tenant is always
        // derived from the caller's own token, so these paths can never address another business.
        .route(
            "/api/v1/offers",
            get(handlers::offers_handler::list_offers).post(handlers::offers_handler::create_offer),
        )
        .route(
            "/api/v1/offers/:id",
            get(handlers::offers_handler::get_offer)
                .put(handlers::offers_handler::update_offer)
                .delete(handlers::offers_handler::delete_offer),
        )
        // Authenticated routes
        .route(
            "/api/v1/campaigns",
            get(handlers::campaigns::list_campaigns).post(handlers::campaigns::create_campaign),
        )
        .route("/api/v1/raffles/:slug/draw", post(handlers::raffles::draw))
        .route(
            "/api/v1/raffles/:slug/redraw",
            post(handlers::raffles::redraw),
        )
        .route(
            "/api/v1/loyalty/programs",
            get(handlers::loyalty::list_programs).post(handlers::loyalty::create_program),
        )
        .route(
            "/api/v1/loyalty/programs/:id",
            put(handlers::loyalty::update_program).delete(handlers::loyalty::delete_program),
        )
        // The owner's STATUS ladder — name + threshold + colour + multiplier per rung. Read by the
        // check-in path and printed on the public check-in page; before this route NOTHING in the
        // product could write those rows (the reward-tier editor next door writes a different
        // table), so a programme with tiers switched on carried an empty ladder.
        .route(
            "/api/v1/loyalty/programs/:id/status-tiers",
            get(handlers::loyalty::list_status_tiers).put(handlers::loyalty::put_status_tiers),
        )
        // The printable COUNTER POSTER (cron 2026-11-11): the check-in URL plus its QR as inline
        // SVG, so an owner can print the sign a customer scans instead of being told to generate
        // one on another site. Owner-scoped exactly like the programme writer next door.
        .route(
            "/api/v1/loyalty/programs/:id/qr",
            get(handlers::loyalty::program_qr),
        )
        .route(
            "/api/v1/loyalty/rewards/:id/approve",
            post(handlers::loyalty::approve_reward),
        )
        .route(
            "/api/v1/loyalty/rewards/:id/deny",
            post(handlers::loyalty::deny_reward),
        )
        .route(
            "/api/v1/loyalty/tiers",
            get(handlers::loyalty::list_tiers).post(handlers::loyalty::create_tier),
        )
        .route(
            "/api/v1/loyalty/tiers/:id",
            put(handlers::loyalty::update_tier).delete(handlers::loyalty::delete_tier),
        )
        .route(
            "/api/v1/loyalty/check-plan",
            get(handlers::loyalty::check_plan_loyalty),
        )
        // The two guardrails the REDEMPTION WRITER enforces (`accounts.redemption_cap_pct`,
        // `accounts.min_redemption_credits`). Nothing in the product could write them: every
        // account carried the column default (10 % / 100), so an owner could not change the cap on
        // their own programme and every quote answered 10 %. Owner-scoped by the bearer — no id in
        // the path, so one account cannot touch another's.
        .route(
            "/api/v1/loyalty/redeem-settings",
            get(handlers::loyalty::get_redeem_settings).put(handlers::loyalty::put_redeem_settings),
        )
        // Secret code admin routes
        .route(
            "/api/v1/loyalty/secret-codes",
            get(handlers::secret_codes_handler::list_secret_codes)
                .post(handlers::secret_codes_handler::create_secret_code),
        )
        .route(
            "/api/v1/loyalty/secret-codes/:id",
            delete(handlers::secret_codes_handler::delete_secret_code),
        )
        .route(
            "/api/v1/loyalty/secret-codes/:id/toggle",
            post(handlers::secret_codes_handler::toggle_secret_code),
        )
        // Viral campaign engine -- Admin routes
        // POST /api/v1/campaigns/:slug/referral-codes (viral_handler::create_referral_code) was
        // RETIRED here (kanban t_9d983e50): it took no contact and no authenticated user, bound
        // NULL into campaign_referrals.referrer_contact_id (NOT NULL, no default) and therefore
        // answered 500 for every caller (live-reproduced), while no served surface ever called it.
        // The served referral contract is the account/loyalty pair
        // (GET|POST /api/v1/loyalty/referrals[/create]); see HANDOFF.md.
        .route(
            "/api/v1/campaigns/:slug/referral-stats",
            get(handlers::viral_handler::get_referral_stats),
        )
        // ── The referral ladder, its abuse flags, standings and rules-awarded badges ──────────
        // (kanban t_9fb638ee, David's 2026-12-02 list items 1 and 3). All owner-scoped through
        // `campaign_for_caller`; the single public read is the widget's standings projection.
        .route(
            "/api/v1/campaigns/:slug/referral-ladder",
            get(handlers::referral_loyalty_handler::get_ladder)
                .put(handlers::referral_loyalty_handler::put_ladder),
        )
        // ── WHEN a referral is credited (David, 2026-12-07): verified purchase ────────────────
        // The console reads the list + the two-mode picker, records an off-platform sale, and
        // reverses a credit when its payment is refunded. All owner-scoped through
        // `campaign_for_caller`; a client cannot claim a purchase here — only the payment path
        // (`/api/payment-webhooks/*`) and the operator door below can.
        .route(
            "/api/v1/campaigns/:slug/referral-credits",
            get(handlers::referral_credits_handler::get_credits),
        )
        .route(
            "/api/v1/campaigns/:slug/referral-credits/settings",
            put(handlers::referral_credits_handler::put_settings),
        )
        .route(
            "/api/v1/campaigns/:slug/referral-credits/manual-sale",
            post(handlers::referral_credits_handler::manual_sale),
        )
        .route(
            "/api/v1/campaigns/:slug/referral-credits/reverse",
            post(handlers::referral_credits_handler::reverse_credit),
        )
        .route(
            "/api/v1/campaigns/:slug/referral-fraud",
            get(handlers::referral_loyalty_handler::list_fraud),
        )
        .route(
            "/api/v1/campaigns/:slug/referral-fraud/:id/clear",
            post(handlers::referral_loyalty_handler::clear_fraud),
        )
        .route(
            "/api/v1/campaigns/:slug/leaderboard",
            get(handlers::referral_loyalty_handler::get_leaderboard),
        )
        .route(
            "/api/v1/campaigns/:slug/badges",
            get(handlers::referral_loyalty_handler::get_badges)
                .post(handlers::referral_loyalty_handler::create_badge),
        )
        .route(
            "/api/v1/campaigns/:slug/badges/:id",
            put(handlers::referral_loyalty_handler::update_badge)
                .delete(handlers::referral_loyalty_handler::delete_badge),
        )
        // David's item 2 (kanban t_9fb638ee): the ladder a member climbs, with the multiplier each
        // rung applies — the read that ties a VIP level to what a member actually gets.
        .route(
            "/api/v1/campaigns/:slug/vip-tiers",
            get(handlers::referral_loyalty_handler::get_vip_tiers),
        )
        // David's item 4: the paste-able white-label embeds, built from the workspace's own brand.
        // (A different path from the older public `/campaigns/:slug/widget`, which answers the
        // directory listing's own card — two behaviours, two names.)
        .route(
            "/api/v1/campaigns/:slug/white-label",
            get(handlers::referral_loyalty_handler::get_widget_snippet),
        )
        .route(
            "/api/v1/campaigns/:slug/earn-channels",
            get(handlers::viral_handler::list_earn_channels)
                .post(handlers::viral_handler::create_earn_channel),
        )
        .route(
            "/api/v1/campaigns/:slug/earn-channels/:channel_id",
            patch(handlers::viral_handler::update_earn_channel)
                .delete(handlers::viral_handler::delete_earn_channel),
        )
        .route(
            "/api/v1/campaigns/:slug/earn/verify",
            post(handlers::viral_handler::verify_earn_action),
        )
        .route(
            "/api/v1/admin/campaign-email-defaults",
            get(crate::campaign_emails::list_defaults),
        )
        .route(
            "/api/v1/admin/campaign-email-defaults/:family/:trigger",
            put(crate::campaign_emails::update_default),
        )
        .route(
            "/api/v1/campaigns/:slug/emails",
            get(crate::campaign_emails::list_campaign_emails),
        )
        .route(
            "/api/v1/campaigns/:slug/emails/:id",
            put(crate::campaign_emails::update_campaign_email),
        )
        // Official rules & eligibility (public page + operator editor).
        // Versioned quiz definitions (ARCHITECTURE.md D1+D2): draft -> publish -> frozen version.
        .route(
            "/api/v1/campaigns/:slug/quiz-draft",
            get(crate::quiz_defs::get_draft).put(crate::quiz_defs::put_draft),
        )
        .route(
            "/api/v1/campaigns/:slug/quiz-publish",
            post(crate::quiz_defs::publish),
        )
        .route(
            "/api/v1/campaigns/:slug/quiz-versions",
            get(crate::quiz_defs::list_versions),
        )
        .route(
            "/api/v1/campaigns/:slug/quiz-versions/:version_id",
            get(crate::quiz_defs::get_version),
        )
        .route(
            "/api/v1/campaigns/:slug/quiz-backfill",
            post(crate::quiz_defs::backfill),
        )
        // THE LETTER FOLDERS (David, 2027-01-01): one public address per mechanic, held in ONE map
        // (`crate::campaign_paths`). Each folder serves the page that owns its mechanic and a
        // wrong-folder link answers a 301 to the campaign's real address.
        .route("/q/:slug", get(crate::short_paths::short_campaign))
        .route("/w/:slug", get(crate::short_paths::short_campaign))
        .route("/c/:slug", get(crate::short_paths::short_campaign))
        .route("/g/:slug", get(crate::short_paths::short_campaign))
        .route("/p/:slug", get(crate::short_paths::short_campaign))
        .route("/m/:slug", get(crate::short_paths::short_campaign))
        .route("/f/:slug", get(crate::short_paths::short_campaign))
        .route("/h/:slug", get(crate::short_paths::short_campaign))
        .route("/n/:slug", get(crate::short_paths::short_campaign))
        .route("/e/:slug", get(crate::short_paths::short_campaign))
        // `/r/<slug>` is shared with the campaign-scoped referral links below; the handler answers
        // a referral code first and a raffle campaign path second (`viral_handler`).
        // The customer's player on the Host it was asked for (kanban t_fad1d4ce): the app host
        // keeps nginx's static /play/ shell, while a tenant host (which proxies every path here)
        // gets the same shell ONLY for a campaign its own account owns.
        .route("/play/:slug", get(crate::play_page::play_page))
        // The KIOSK shell on a workspace host (kanban t_3afd8d6a). Same campaign, different mode:
        // attract screen + pairing, and the play itself is the ordinary player in `?kiosk=1` mode.
        .route("/s/:slug", get(crate::kiosk::kiosk_page))
        // The SURFACE (kiosk) address — the workspace host (or a custom domain) plus `/surface/`
        // plus the campaign path. This is the canonical tablet address; `/s/` keeps serving the
        // same shell, and the `-surface` host 301s here (see `public_fallback`).
        .route("/surface/:slug", get(crate::kiosk::surface_page))
        // The tablet's own two calls, anonymous by necessity (a paired tablet holds a device token,
        // never an account session): register mints a pairing code, config answers "what am I
        // showing, and is it playable". Both are in `route_policy::PUBLIC_ROUTES`.
        .route("/api/v1/kiosk/register", post(crate::kiosk::register))
        .route("/api/v1/kiosk/config", get(crate::kiosk::config))
        // The console's side of the kiosk: claim the code the tablet shows, list, re-point,
        // disconnect. Session-scoped, account-scoped (never a machine key).
        .route("/api/v1/kiosk/devices", get(crate::kiosk::list_devices))
        .route("/api/v1/kiosk/claim", post(crate::kiosk::claim_device))
        // The Devices screen's campaign picker and its per-campaign tablet switch, in ONE read:
        // name, status and `kiosk_enabled` for every campaign in the caller's active workspace.
        .route(
            "/api/v1/kiosk/campaigns",
            get(crate::kiosk::list_kiosk_campaigns),
        )
        .route(
            "/api/v1/kiosk/devices/:id",
            put(crate::kiosk::update_device).delete(crate::kiosk::revoke_device),
        )
        // The customer's own tablet switch for one campaign (the console's Devices screen). It
        // cannot live under `/api/v1/admin/*`, which is operator-only: measured live 2026-12-14,
        // a shop owner pressing it answered `403 Admin role required`.
        .route(
            "/api/v1/kiosk/campaigns/:id",
            put(crate::kiosk::set_campaign_tablets),
        )
        .route(
            "/api/v1/quizzes/:slug/version",
            get(crate::quiz_defs::get_published),
        )
        .route(
            "/api/v1/quizzes/:slug/responses",
            post(crate::quiz_defs::submit),
        )
        // Quiz → CRM activation (D3): the config screen, its one-call test, and the delivery log.
        .route(
            "/api/v1/campaigns/:slug/quiz-integration",
            get(crate::quiz_delivery::get_integration).put(crate::quiz_delivery::put_integration),
        )
        .route(
            "/api/v1/campaigns/:slug/quiz-integration/test",
            post(crate::quiz_delivery::test_integration),
        )
        .route(
            "/api/v1/campaigns/:slug/quiz-deliveries/:id/retry",
            post(crate::quiz_delivery::retry_delivery),
        )
        // Judged contests: public gallery + vote, operator tally + settings.
        .route(
            "/api/v1/campaigns/:slug/gallery",
            get(crate::campaign_gallery::get_gallery).put(crate::campaign_gallery::put_settings),
        )
        .route(
            "/api/v1/campaigns/:slug/gallery/results",
            get(crate::campaign_gallery::results),
        )
        .route(
            "/api/v1/campaigns/:slug/gallery/:entry_id/vote",
            post(crate::campaign_gallery::cast_vote),
        )
        // Photo contests (kanban t_db284739): a public entrant uploads ONE photo (stored in R2 under
        // the account's prefix, pending until an operator approves it), the operator moderates it,
        // and the photo itself is served token-signed straight from the bucket.
        .route(
            "/api/v1/campaigns/:slug/gallery/entries",
            post(crate::campaign_gallery_photo::submit_entry),
        )
        .route(
            "/api/v1/campaigns/:slug/gallery/entries/:entry_id/moderate",
            post(crate::campaign_gallery_photo::moderate),
        )
        .route(
            "/api/v1/gallery-photo/:entry_id",
            get(crate::campaign_gallery_photo::serve_photo),
        )
        .route("/gallery/:slug", get(crate::short_paths::short_campaign))
        .route(
            "/api/v1/campaigns/:slug/rules",
            get(crate::campaign_rules::get_rules).put(crate::campaign_rules::put_rules),
        )
        .route("/rules/:slug", get(crate::campaign_rules::rules_page))
        .route(
            "/api/v1/campaigns/:slug/schedule",
            put(crate::campaign_clock::set_schedule),
        )
        .route(
            "/api/v1/campaigns/:slug/clock/run",
            post(crate::campaign_clock::run_clock_now),
        )
        // NOTE: the former PUBLIC `/api/v1/campaigns/:slug/leaderboard` route
        // (`viral_handler::campaign_leaderboard`) was RETIRED here (kanban t_9fb638ee): it bound the
        // same path+method as the owner-scoped standings route above, which makes axum panic at
        // router build time, and it answered every caller with member EMAIL addresses. The served
        // projection is now the owner-scoped route and the public `/api/v1/public/campaigns/:slug/leaderboard`
        // (name-shortened, no contact id, no address).
        // Phase 2: Milestone Rewards (admin)
        .route(
            "/api/v1/campaigns/:slug/milestones",
            get(handlers::milestone_handler::list_milestones)
                .post(handlers::milestone_handler::create_milestone),
        )
        .route(
            "/api/v1/campaigns/:slug/milestones/achieved",
            get(handlers::milestone_handler::list_achieved_milestones),
        )
        .route(
            "/api/v1/campaigns/:slug/milestones/:milestone_id",
            put(handlers::milestone_handler::update_milestone)
                .delete(handlers::milestone_handler::delete_milestone),
        )
        // Campaign secret codes (promo-code style, type-to-redeem)
        .route(
            "/api/v1/campaigns/:campaign_id/secret-codes",
            get(handlers::campaign_secret_codes::list_secret_codes)
                .post(handlers::campaign_secret_codes::create_secret_code),
        )
        // NOTE: the unprefixed /api/v1/secret-codes, /:id and /:id/toggle aliases were removed
        // (dead-endpoint triage t_3db21b91): they bound the exact same secret_codes_handler
        // functions as the canonical /api/v1/loyalty/secret-codes family, had no caller in any
        // shipped surface, and two names for one behaviour only invites drift.
        .route(
            "/api/v1/campaigns/:campaign_id/secret-codes/:code_id",
            put(handlers::campaign_secret_codes::update_secret_code)
                .delete(handlers::campaign_secret_codes::delete_secret_code),
        )
        .route(
            "/api/v1/campaigns/:campaign_id/secret-codes/redemptions",
            get(handlers::campaign_secret_codes::list_redemptions),
        )
        .route(
            "/api/v1/campaigns/:campaign_id/redeem-code",
            post(handlers::campaign_secret_codes::redeem_secret_code),
        )
        // Verify uses the new loyalty_secret_codes table
        .route(
            "/api/v1/loyalty/secret-code/verify",
            post(handlers::secret_codes_handler::verify_secret_code),
        )
        .route(
            "/api/v1/loyalty/programs/:id/secret-code",
            put(handlers::loyalty::set_secret_code),
        )
        // GET /api/v1/loyalty/programs/:id/qr was RETIRED here (kanban t_5e244255): an anonymous QR
        // generator nothing called (0 nginx hits, no console, no page). It built the check-in URL
        // from the programme NAME, the same derivation the collision card t_25e9f950 covers; the
        // served landing page (/loyalty-checkin/<slug>) is unchanged.
        .route("/api/v1/delivery/resend", post(handlers::delivery::resend))
        // What actually happened for this campaign's outcomes (every delivery_log row, newest first).
        // The console's Delivery modal reads it, so a failed CRM/webhook push is visible to the
        // operator instead of existing only in the server log.
        .route(
            "/api/v1/campaigns/:slug/delivery-attempts",
            get(handlers::delivery::list_delivery_attempts),
        )
        // Leads list
        .route(
            "/api/v1/leads",
            get(handlers::dashboard_handler::list_leads),
        )
        .route(
            "/api/v1/contacts",
            get(handlers::contacts::list_contacts).post(handlers::contacts::create_contact),
        )
        .route(
            "/api/v1/contacts/:id",
            get(handlers::contacts::get_contact)
                .put(handlers::contacts::update_contact)
                .delete(handlers::contacts::delete_contact),
        )
        // Contact tags (migration zz_is21): the join the Tags screen's "Apply a tag to contacts"
        // action and the Loyalty reward-tag promise both needed. Scoped by `contact_tenants` +
        // `tags.account_id`, so a shared contact never leaks another tenant's label.
        .route(
            "/api/v1/contacts/:id/tags",
            get(handlers::contacts::list_contact_tags).post(handlers::contacts::assign_contact_tag),
        )
        .route(
            "/api/v1/contacts/:id/tags/:tag_id",
            delete(handlers::contacts::remove_contact_tag),
        )
        // Tags — the tenant's own tag library. The served Operator Console has shipped a `Tags`
        // screen with create/edit/delete all along (`www-admin/index.html` nav id `tags`, view
        // `Tags` + `TagModal`), which POSTs/PUTs/DELETEs these paths, but only the GET existed here
        // (POST answered 405, PUT/DELETE 404) and `tags` had no writer anywhere in the crate — so
        // the screen could only ever render its 85 backfilled rows. The write verbs below are the
        // producer that screen was always calling; creation is gated on the account's own
        // `max_tags` allowance (kanban t_286aead1).
        .route(
            "/api/v1/tags",
            get(handlers::tags_handler::list_tags).post(handlers::tags_handler::create_tag),
        )
        .route(
            "/api/v1/tags/:id",
            put(handlers::tags_handler::update_tag).delete(handlers::tags_handler::delete_tag),
        )
        .route(
            "/api/v1/portfolio-companies",
            get(handlers::portfolio_handler::list_portfolio_companies)
                .post(handlers::portfolio_handler::create_portfolio_company),
        )
        .route(
            "/api/v1/portfolio-companies/:id",
            get(handlers::portfolio_handler::get_portfolio_company)
                .put(handlers::portfolio_handler::update_portfolio_company)
                .delete(handlers::portfolio_handler::delete_portfolio_company),
        )
        // Support / Tickets
        .route(
            "/api/v1/support-tickets",
            get(handlers::support_tickets::list_tickets)
                .post(handlers::support_tickets::create_ticket),
        )
        .route(
            "/api/v1/support-tickets/:id",
            get(handlers::support_tickets::get_ticket)
                .put(handlers::support_tickets::update_ticket)
                .delete(handlers::support_tickets::delete_ticket),
        )
        .route(
            "/api/v1/support-tickets/:id/messages",
            post(handlers::support_tickets::add_message),
        )
        // The contact page's filing arm (2026-11-06). A visitor who is NOT signed in posts here; the
        // row carries no workspace (migration zz_is10) and lands in the operator's support queue.
        .route(
            "/api/v1/public/support-request",
            post(handlers::support_tickets::create_public_ticket),
        )
        // READING the answer to that message (2026-11-06). The visitor is not signed in, so the
        // answer cannot sit behind a session: the reference plus the address they filed with ARE
        // the credential, and anything else answers one neutral 404.
        .route(
            "/api/v1/public/support-answer",
            post(handlers::support_tickets::public_answer),
        )
        // Reviews & Ratings
        .route(
            "/api/v1/reviews",
            get(handlers::reviews::list_reviews).post(handlers::reviews::create_review),
        )
        .route(
            "/api/v1/reviews/:id",
            put(handlers::reviews::update_review).delete(handlers::reviews::delete_review),
        )
        // Calendar Events
        .route(
            "/api/v1/calendar-events",
            get(handlers::calendar_events::list_events)
                .post(handlers::calendar_events::create_event),
        )
        .route(
            "/api/v1/calendar-events/:id",
            put(handlers::calendar_events::update_event)
                .delete(handlers::calendar_events::delete_event),
        )
        .route(
            "/api/v1/integration-targets",
            get(handlers::integration_target_handler::list_integration_targets)
                .post(handlers::integration_target_handler::create_integration_target),
        )
        .route(
            "/api/v1/integration-targets/:id",
            put(handlers::integration_target_handler::update_integration_target)
                .delete(handlers::integration_target_handler::delete_integration_target),
        )
        // The data-mapping schema describe (CoreSwift spec 2026-11-13 §2). The handler is the
        // byte-identical `crate::integration_schema::integration_schema`, which does its OWN
        // admin check via `AuthUser` (admin session OR the admin's API key); anonymous callers are
        // refused 401 by the default-deny credential boundary.
        .route(
            "/api/v1/integration/schema",
            get(crate::integration_schema::integration_schema),
        )
        // Auth endpoints
        .route(
            "/api/v1/auth/register",
            post(crate::handlers::auth_handler::register),
        )
        .route(
            "/api/v1/auth/login",
            post(crate::handlers::auth_handler::login),
        )
        .route("/api/v1/auth/me", get(crate::handlers::auth_handler::me))
        .route(
            "/api/v1/me/usage",
            get(crate::handlers::auth_handler::get_usage),
        )
        .route(
            "/api/v1/auth/profile",
            put(crate::handlers::auth_handler::update_profile),
        )
        .route(
            "/api/v1/auth/password",
            put(crate::handlers::auth_handler::change_password),
        )
        // "Sign out every other device" (cron 2026-11-01). The machinery behind it already
        // existed — a password change or reset bumps `accounts.sessions_valid_from` and the
        // boundary read refuses every session minted before it — but nothing could reach it, so a
        // customer whose old phone was still signed in had no way to end that session without also
        // changing the password they knew. Private like its neighbours: the account comes from the
        // caller's own token, so there is no id in the path to spoof.
        .route(
            "/api/v1/auth/logout-all",
            post(crate::handlers::auth_handler::logout_all),
        )
        // Closing one's OWN account (2026-11-11). Private like its neighbours: the account comes
        // from the caller's own token and the password is re-verified, so there is no id in the
        // path to spoof and a stolen session alone cannot close the account.
        .route(
            "/api/v1/auth/close-account",
            post(crate::handlers::auth_handler::close_account),
        )
        // Erasing one's OWN account and data (2026-11-24, kanban t_07e3f130). The destructive twin
        // of close-account: the account row is deleted and every FK CASCADEs, with billing
        // documents retained (detached) and one erasure audit row. Session-only, password
        // re-verified, the word DELETE judged server-side — never an API key.
        .route(
            "/api/v1/auth/erase-data",
            post(crate::handlers::auth_handler::erase_data),
        )
        // The account's own profile picture (kanban t_4fcbe895). The UPLOAD is an authenticated act
        // on the caller's own account; the READ is deliberately public (see
        // `security::route_policy::PUBLIC_ROUTES`) because an HTML `<img src>` carries no bearer
        // token. Storage is `user_avatars` — bytes in the DB, streamed back by the read — because
        // this container binds no path a run-time upload could survive in; see the migration.
        .route(
            "/api/v1/auth/avatar",
            post(crate::handlers::auth_handler::upload_avatar)
                .delete(crate::handlers::auth_handler::delete_avatar),
        )
        .route(
            "/api/v1/auth/avatar/:user_id",
            get(crate::handlers::auth_handler::get_avatar),
        )
        .route(
            "/api/v1/auth/forgot-password",
            post(crate::handlers::auth_handler::forgot_password),
        )
        .route(
            "/api/v1/auth/reset-password",
            post(crate::handlers::auth_handler::reset_password),
        )
        // Sign-in address change (kanban t_6b2702e3). Two arms on purpose: the REQUEST is an
        // authenticated act on the caller's own account and stays behind the auth layer, while the
        // CONFIRM is opened from a mailbox and therefore carries no session — its token IS the
        // credential, and `/api/v1/auth/email-change/confirm` is listed in
        // `security::route_policy::PUBLIC_ROUTES` for exactly that reason (the REQUEST twin above is
        // NOT, and must never be).
        .route(
            "/api/v1/auth/email-change",
            post(crate::handlers::auth_handler::request_email_change),
        )
        .route(
            "/api/v1/auth/email-change/confirm",
            post(crate::handlers::auth_handler::confirm_email_change),
        )
        // Admin endpoints (cross-app portfolio sync + impersonation)
        .route(
            "/api/v1/admin/portfolio-sync",
            post(crate::handlers::admin_handler::portfolio_sync),
        )
        .route(
            "/api/v1/admin/impersonate",
            post(crate::handlers::admin_handler::impersonate),
        )
        .route(
            "/api/v1/admin/stop-impersonation",
            post(crate::handlers::admin_handler::stop_impersonation),
        )
        .route(
            "/api/v1/admin/allcampaigns",
            get(crate::handlers::admin_handler::admin_list_all_campaigns),
        )
        .route(
            "/api/v1/admin/tenants",
            get(crate::handlers::admin_handler::list_all_tenants),
        )
        .route(
            "/api/v1/admin/tenants/:id",
            delete(crate::handlers::admin_handler::delete_tenant),
        )
        // The stored portfolio flag that gates Marketing Boost reward delivery. The account
        // surface publishes it read-only; this admin-only door is the one writer.
        .route(
            "/api/v1/admin/tenants/:id/portfolio",
            put(crate::handlers::admin_handler::set_tenant_portfolio),
        )
        // The operator's remedy for a customer who never received their first password
        // (cron 2026-11-05). `accounts.password_undelivered` marks exactly that state; the list
        // publishes it on the row (see `list_all_tenants`) and this is the action behind the badge.
        // POST, not PUT: the call mints a NEW password and mails it, so a retry is a new credential
        // rather than an idempotent write.
        .route(
            "/api/v1/admin/tenants/:id/resend-credentials",
            post(crate::handlers::admin_handler::resend_account_credentials),
        )
        // Bulk tenant retirement for the console's "Delete selected" control (kanban t_9f3d85dc).
        // POST, not DELETE: the id list IS the request body, so it cannot ride a path. The
        // single-id DELETE above is unchanged, and both call the same one-transaction retire.
        // The `/api/v1/admin/` prefix is the operator gate (`security::auth::is_admin_surface`).
        .route(
            "/api/v1/admin/tenants/bulk-delete",
            post(crate::handlers::admin_handler::bulk_delete_tenants),
        )
        .route(
            "/api/v1/admin/tenants/:tenant_id/credits-rate",
            get(crate::handlers::admin_handler::get_credit_rate)
                .put(crate::handlers::admin_handler::update_credit_rate),
        )
        .route(
            "/api/v1/admin/tenants/:tenant_id/purchase-pin",
            get(crate::handlers::admin_handler::get_purchase_pin),
        )
        // The credits READ surface. The served admin guide has documented GET /api/v1/admin/credits
        // since the guide was written ("View all tenant credits (admin)") and no route was ever
        // mounted, so an operator had to sign in AS an account to see its balance (kanban
        // t_24b17131). The console's "18 · Credits (all accounts)" panel is its caller.
        .route(
            "/api/v1/admin/credits",
            get(handlers::credits_handler::admin_list_credits),
        )
        // Operator control for the credits ledger. The handler existed but no route
        // was ever mounted, so the admin console could not reach it (kanban t_0fc42946).
        // Wired here AND given a caller: the "Adjust credits" action on the served admin
        // console's Tenants panel (www-admin/index.html, OPS_PANELS).
        .route(
            "/api/v1/admin/credits/adjust",
            post(handlers::credits_handler::admin_adjust_credits),
        )
        // The email queue's operator surface (kanban t_9d711589). The ticker flushed only
        // 'pending' and recorded a failure in `last_error` alone, so 18 dead rows sat invisible
        // from 2026-09-20. READ-ONLY: counts per status + the dead letters with their reason.
        // The console's "22 · Email queue (dead letters)" panel is its caller.
        .route(
            "/api/v1/admin/email-queue",
            get(handlers::admin_handler::email_queue),
        )
        // Phase 1: Business account management
        .route(
            "/api/v1/admin/businesses",
            get(handlers::business_handler::admin_list_businesses),
        )
        .route(
            "/api/v1/admin/businesses/:business_id",
            get(handlers::business_handler::admin_get_business),
        )
        .route(
            "/api/v1/admin/businesses/:business_id/rotate-key",
            post(handlers::business_handler::admin_rotate_business_key),
        )
        // Admin plan management
        // Public plans listing
        .route(
            "/api/v1/plans",
            get(handlers::dashboard_handler::list_public_plans),
        )
        // FLEET-CONSISTENT PUBLIC CATALOGUE ADDRESS (cron 2026-11-22). funnelswift, workflowswift,
        // missedcallrespondr and coreswift serve the anonymous price list at
        // `/api/v1/public/plans` (coreswift's own pricing page calls exactly that path); this app
        // and ADASwift answered it 404 while serving the same handler one segment over at
        // `/api/v1/plans`. A shared consumer — an ecosystem widget, a partner integration, a
        // price-comparison surface — therefore worked on four apps and broke on two depending on
        // which spelling it was written against. The alias reaches the SAME handler: no second
        // implementation, and both paths are public for the same reason (the catalogue is read
        // before a session exists).
        .route(
            "/api/v1/public/plans",
            get(handlers::dashboard_handler::list_public_plans),
        )
        .route(
            "/api/v1/admin/plans",
            get(crate::handlers::plans_handler::list_plans)
                .post(crate::handlers::plans_handler::create_plan),
        )
        .route(
            "/api/v1/admin/plans/assign",
            post(crate::handlers::plans_handler::admin_assign_plan),
        )
        // Re-open every stored payment page NOW (2026-11-13). A link is proven once, when it is
        // pasted; nothing looked again, so a page retired by the provider left the plan reading
        // sellable while a buyer pressed Upgrade onto a dead page. Read-only, operator-only by the
        // `/api/v1/admin/` gate.
        .route(
            "/api/v1/admin/plans/payment-pages/check",
            post(crate::handlers::plans_handler::check_plan_payment_pages),
        )
        // Can this install take money at all, right now? (2026-11-17) The panel could show three
        // sellable plans while NONE of them carried a payment page, and nothing said so. Read-only,
        // operator-only through the `/api/v1/admin/` gate.
        .route(
            "/api/v1/admin/plans/payment-readiness",
            get(crate::handlers::plans_handler::payment_readiness),
        )
        // The operator's "switch this loyalty plan on" action (cron 2026-11-08). A loyalty
        // purchase request reaches the queue as a `loyalty_plan_request` ticket, and until this
        // route existed NOTHING but the Stripe webhook could set `loyalty_plan_status = 'active'`
        // — so on an installation with no payment provider the request could never be granted.
        .route(
            "/api/v1/admin/loyalty/activate",
            post(crate::handlers::loyalty_plans::operator_activate),
        )
        .route(
            "/api/v1/admin/plans/:id",
            get(crate::handlers::plans_handler::get_plan)
                .put(crate::handlers::plans_handler::update_plan)
                .delete(crate::handlers::plans_handler::delete_plan),
        )
        .route(
            "/api/v1/admin/plans/:id/features",
            put(crate::handlers::plans_handler::admin_update_plan_features)
                .post(crate::handlers::tier_handler::post_plan_features),
        )
        // Plan tier feature management (canonical tier_features CRUD)
        .route(
            "/api/v1/admin/tiers",
            get(crate::handlers::tier_handler::list_tiers),
        )
        .route(
            "/api/v1/admin/tiers/:tier_id",
            put(crate::handlers::tier_handler::update_tier),
        )
        .route(
            "/api/v1/admin/tiers/:tier_id/features",
            get(crate::handlers::tier_handler::get_tier_features),
        )
        .route(
            "/api/v1/admin/tiers/:tier_id/features/:feature_key",
            put(crate::handlers::tier_handler::update_tier_feature),
        )
        // Industry routes
        .route(
            "/api/v1/industries",
            get(crate::handlers::industries_handler::list_active_industries),
        )
        .route(
            "/api/v1/admin/industries",
            get(crate::handlers::industries_handler::admin_list_industries)
                .post(crate::handlers::industries_handler::admin_create_industry),
        )
        .route(
            "/api/v1/admin/industries/:id",
            put(crate::handlers::industries_handler::admin_update_industry)
                .delete(crate::handlers::industries_handler::admin_delete_industry),
        )
        .route(
            "/api/v1/api-keys",
            get(handlers::api_keys::list_api_keys).post(handlers::api_keys::create_api_key),
        )
        // Public by contract: sibling services (Multi-Directory's "Connect
        // IncentiveSwift" flow) verify a pasted key here. Answers 200 {"valid": ...}
        // for any well-formed request — see handlers::api_keys::verify_api_key.
        .route(
            "/api/v1/api-keys/verify",
            post(handlers::api_keys::verify_api_key),
        )
        .route(
            "/api/v1/api-keys/:id",
            put(handlers::api_keys::update_api_key).delete(handlers::api_keys::delete_api_key),
        )
        // View the SAME key again (re-auth + audit) and rotate it atomically (kanban t_7863696b).
        .route(
            "/api/v1/api-keys/:id/reveal",
            post(handlers::api_keys::reveal_api_key),
        )
        .route(
            "/api/v1/api-keys/:id/regenerate",
            post(handlers::api_keys::regenerate_api_key),
        )
        // The reader for the credential lifecycle ledger (handlers::api_keys::list_api_key_events).
        // Until it existed the app recorded every mint / rotate / revoke and could show none of them.
        .route(
            "/api/v1/api-key-events",
            get(handlers::api_keys::list_api_key_events),
        )
        // Surface routes (public ??? no auth required)
        .route(
            "/api/v1/widget/:hash",
            get(handlers::surface_handler::get_widget_js),
        )
        .route(
            "/api/v1/widget/:hash/config",
            get(handlers::surface_handler::get_widget_config),
        )
        // The white-label STANDINGS card (kanban t_9fb638ee item 4): one script tag renders the
        // workspace's own leaderboard — their name, logo and colour, no vendor string. Public by
        // design (it is pasted onto the customer's site) and its payload carries no contact id.
        .route(
            "/api/v1/widget/leaderboard/:slug",
            get(handlers::surface_handler::get_leaderboard_widget),
        )
        // Widget embed snippets: the producer for `widget_snippets`. Before this pair
        // existed nothing on the box could insert that row, so GET /api/v1/widget/:hash
        // could only ever serve hand-made rows and the embed route handed customers a
        // script URL that 404s (kanban t_e3a33d15).
        .route(
            "/api/v1/campaigns/:slug/widget-snippet",
            post(handlers::surface_handler::create_widget_snippet)
                .delete(handlers::surface_handler::disable_widget_snippet),
        )
        .route(
            "/api/v1/dashboard/stats",
            get(handlers::dashboard_handler::dashboard_stats),
        )
        // Dashboard recent activity feed
        .route(
            "/api/v1/dashboard/activity",
            get(handlers::dashboard_handler::dashboard_activity),
        )
        .route(
            "/api/v1/play/:id",
            get(handlers::surface_handler::get_play_view),
        )
        .route(
            "/api/v1/play/:id/dashboard",
            get(handlers::surface_handler::get_loyalty_dashboard),
        )
        // The participant half of the viral engine. Both are PUBLIC and take the campaign slug:
        // the play page lists a campaign's active actions with the visitor's own points, and
        // completes one (auto / answer / manual) without an operator session.
        .route(
            "/api/v1/play/:id/actions",
            get(handlers::viral_handler::public_campaign_actions),
        )
        .route(
            "/api/v1/play/:id/earn/verify",
            post(handlers::viral_handler::verify_earn_action),
        )
        // ── generic action -> reward model (kanban t_570d3193) ──────────────────────────────
        // One row per action kind (verified purchase, quiz, page visit, webhook, daily streak).
        // The completion door is PUBLIC and idempotent at the DATABASE: a retry is refused by
        // UNIQUE(action_id, idempotency_key), never by a read-then-write in the handler.
        .route(
            "/api/v1/play/:id/actions/:action_id/complete",
            post(handlers::actions_handler::public_complete),
        )
        // What a participant can earn, for the player to RENDER. Without this read the action model
        // existed only behind the completion POST (front-door rule, kanban t_570d3193).
        .route(
            "/api/v1/play/:id/tasks",
            get(handlers::actions_handler::public_tasks),
        )
        .route(
            "/api/v1/campaigns/:slug/actions",
            get(handlers::actions_handler::list_actions)
                .post(handlers::actions_handler::create_action),
        )
        .route(
            "/api/v1/campaigns/:slug/actions/:action_id",
            patch(handlers::actions_handler::update_action)
                .delete(handlers::actions_handler::delete_action),
        )
        // Reward tiers: a threshold unlocks a reward; a coupon pool is popped atomically.
        .route(
            "/api/v1/campaigns/:slug/reward-tiers",
            get(handlers::actions_handler::list_tiers).post(handlers::actions_handler::create_tier),
        )
        .route(
            "/api/v1/campaigns/:slug/reward-tiers/:tier_id/coupons",
            post(handlers::actions_handler::add_coupons),
        )
        .route(
            "/api/v1/campaigns/:slug/reward-claims",
            get(handlers::actions_handler::list_claims),
        )
        // Abuse evidence (hashed IP only) and the owner's decision on a held completion.
        .route(
            "/api/v1/campaigns/:slug/abuse-events",
            get(handlers::actions_handler::list_abuse_events),
        )
        .route(
            "/api/v1/campaigns/:slug/abuse-events/:event_id/resolve",
            post(handlers::actions_handler::resolve_abuse_event),
        )
        // The signed embed snippet: an iframe URL that expires, never an open campaign page.
        .route(
            "/api/v1/campaigns/:slug/embed-snippet",
            get(handlers::actions_handler::embed_snippet),
        )
        // The embed itself and the signed page-visit redirect. Both PUBLIC: the signature is
        // the credential, and it is verified before any campaign row is read.
        .route("/embed/:slug", get(crate::embed::embed_page))
        .route("/go/:token", get(crate::embed::visit_redirect))
        .route(
            "/api/v1/embed/campaign/all",
            get(handlers::surface_handler::get_embed_campaign_list),
        )
        .route(
            "/api/v1/embed/campaign/:slug",
            get(handlers::surface_handler::get_campaign_embed),
        )
        .route(
            "/api/v1/embed/:id",
            get(handlers::surface_handler::get_embed_view),
        )
        // Surface routes (admin ??? protected by auth middleware)
        // Quiz/Trivia question CRUD + submission
        .route(
            "/api/v1/campaigns/:slug/questions",
            get(handlers::quiz_handler::list_campaign_questions)
                .post(handlers::quiz_handler::create_question),
        )
        .route(
            "/api/v1/campaigns/:slug/questions/:question_id",
            put(handlers::quiz_handler::update_question)
                .delete(handlers::quiz_handler::delete_question),
        )
        .route(
            "/api/v1/play/:campaign_id/questions",
            get(handlers::quiz_handler::play_campaign_questions),
        )
        .route(
            "/api/v1/quiz/:campaign_id/submit",
            crate::kiosk::submission(state.clone(), handlers::quiz_handler::submit_quiz),
        )
        .route(
            "/api/v1/admin/campaigns/:id/surface",
            get(handlers::surface_handler::get_surface_config)
                .put(handlers::surface_handler::update_surface_config),
        )
        .route(
            "/api/v1/admin/domains",
            get(handlers::surface_handler::list_domains)
                .post(handlers::surface_handler::register_domain),
        )
        .route(
            "/api/v1/admin/domains/:id",
            delete(handlers::surface_handler::remove_domain),
        )
        .route(
            "/api/v1/admin/domains/:id/verify",
            post(handlers::surface_handler::verify_domain),
        )
        .route(
            "/api/v1/admin/plans/:id/domains",
            get(handlers::surface_handler::check_plan_domains),
        )
        // Site configuration (SEO, tracking, legal pages, homepage)
        .route(
            "/api/v1/admin/site",
            get(handlers::site_handler::get_site).put(handlers::site_handler::update_site),
        )
        // Surfaces REST CRUD routes
        .route(
            "/api/v1/surfaces",
            get(handlers::surfaces_handler::list).post(handlers::surfaces_handler::create),
        )
        .route(
            "/api/v1/surfaces/:id",
            get(handlers::surfaces_handler::get)
                .put(handlers::surfaces_handler::update)
                .delete(handlers::surfaces_handler::delete),
        )
        // Provider Keys routes
        .route(
            "/api/v1/admin/billing-settings",
            get(handlers::billing_settings_handler::get_billing_settings)
                .put(handlers::billing_settings_handler::update_billing_settings),
        )
        .route(
            "/api/v1/admin/email-settings",
            get(handlers::email_settings_handler::get_email_settings)
                .put(handlers::email_settings_handler::update_email_settings),
        )
        .route(
            "/api/v1/admin/email-settings/test",
            post(handlers::email_settings_handler::test_email_settings),
        )
        // The send HISTORY beside the one-slot "last email" record (migration zz_is15). Append-only,
        // so a credentials mail refused at signup stays visible after later mail succeeds.
        .route(
            "/api/v1/admin/email-log",
            get(handlers::email_settings_handler::email_log),
        )
        // The ACTION beside that history (cron 2026-10-31): the log tells the operator a customer's
        // credentials mail was refused, and until this route there was nothing to do about it from
        // the panel. A customer who receives no mail from us cannot complete "forgot password"
        // either, so this mints a fresh one-hour token for the address and sends the app's own
        // password_reset template through the same sender the public flow uses.
        .route(
            "/api/v1/admin/email-log/send-reset",
            post(handlers::email_settings_handler::send_reset_for_log),
        )
        // An operator's own message to one address, from the PLATFORM sender — the same seam,
        // cap, do-not-mail list and delivery log every system mail passes through (admin only:
        // `/api/v1/admin/*` is the operator gate).
        .route(
            "/api/v1/admin/system-email",
            post(handlers::email_settings_handler::send_system_email),
        )
        // TEAM SEATS (David, 2027-01-02): the workspace owner invites people with a role and
        // per-member limits. Owner-only by the handler's own check (a member token is role
        // `team_member`); the tier's `team_seats` limit_value is the seat count.
        .route("/api/v1/team", get(handlers::team_handler::list_team))
        .route(
            "/api/v1/team/invite",
            post(handlers::team_handler::invite_member),
        )
        .route(
            "/api/v1/team/:id",
            put(handlers::team_handler::update_member)
                .delete(handlers::team_handler::remove_member),
        )
        .route(
            "/api/v1/team/:id/resend",
            post(handlers::team_handler::resend_member),
        )
        // Tag-provisioning console (kanban t_3724204f): the master switch and the entry-tier
        // picker. `/api/v1/admin/*` is covered by `security::auth::admin_guard` (platform
        // operator only), so a tenant owner is refused here exactly like every other admin route.
        .route(
            "/api/v1/admin/provisioning-config",
            get(handlers::tag_provision_handler::get_provisioning_config)
                .put(handlers::tag_provision_handler::update_provisioning_config),
        )
        .route(
            "/api/v1/provider-keys",
            get(handlers::provider_keys_handler::list_provider_keys)
                .post(handlers::provider_keys_handler::upsert_provider_key),
        )
        .route(
            "/api/v1/provider-keys/:provider",
            get(handlers::provider_keys_handler::get_provider_key)
                .delete(handlers::provider_keys_handler::delete_provider_key),
        )
        .route(
            "/api/v1/available-providers",
            get(handlers::provider_keys_handler::list_available_providers),
        )
        .route(
            "/api/v1/integration-catalogue",
            get(handlers::provider_keys_handler::integration_catalogue),
        )
        .route(
            "/api/v1/integrations/coreswift/lists",
            get(handlers::provider_keys_handler::coreswift_lists),
        )
        .route(
            "/api/v1/integrations/coreswift/status",
            get(handlers::provider_keys_handler::coreswift_status),
        )
        .route(
            "/api/v1/integrations/coreswift/push",
            post(handlers::provider_keys_handler::coreswift_push),
        )
        .route(
            "/api/v1/provider-keys/:provider/test",
            post(handlers::provider_keys_handler::test_provider_key),
        )
        // Payment provider, checkout & webhook routes (via billing module)
        .merge(billing::router(state.clone()))
        // THE PROCESSOR CHOICE (kanban t_0ad5f2d3): the three slots, one active per workspace, and a
        // test connection per slot that cannot move money. The credential seat is `provider_keys`.
        .nest(
            "/api/v1/payment-processors",
            crate::payment_processors::router(state.clone()),
        )
        // THE SIGNED RECEIVERS. Public by necessity (a provider holds no session); each verifies the
        // provider's own signature BEFORE parsing and records the event without changing money.
        // Named in `security::route_policy::PUBLIC_ROUTES`.
        .nest(
            "/api/v1/payment-webhooks",
            crate::payment_processors::webhooks::router(state.clone()),
        )
        // THE OPT-OUT ARMS, MOUNTED HERE RATHER THAN MERGED (2026-11-20). This app's route census
        // reads `.route(..)` literals out of the named sources, so a route that arrives through a merged
        // router is invisible to it — and an anonymous route the census cannot see is one nobody
        // reviews. Both arms are declared here so `PUBLIC_ROUTES` and the mount are checked together.
        .route(
            "/api/public/unsubscribe/:token",
            get(compliance::show_unsubscribe).post(compliance::one_click),
        )
        // Email compliance: the account's own do-not-mail list and its download. The PUBLIC opt-out
        // arms are merged at the ROOT (see below) because a mail client reaching them has no session.
        .nest("/api/compliance", compliance::router(state.clone()))
        // The provider's delivery-events address, read by the operator's do-not-mail card so it can
        // be pasted into the provider once. PRIVATE: it hands out a capability URL, so the boundary
        // must refuse an anonymous caller before the handler runs.
        .route(
            "/api/v1/settings/do-not-mail/webhook",
            get(compliance_events::webhook_url),
        )
        // Campaign Integration Hub routes
        .route(
            "/api/v1/campaigns/:slug/integrations",
            get(handlers::campaign_integrations::list_campaign_integrations)
                .post(handlers::campaign_integrations::link_campaign_integration),
        )
        .route(
            "/api/v1/campaigns/:slug/integrations/:integration_id",
            delete(handlers::campaign_integrations::unlink_campaign_integration),
        )
        // Marketing Boost -- per-campaign webhook for external marketing systems
        .route(
            "/api/v1/campaigns/:slug/marketing-boost",
            get(handlers::campaign_integrations::get_marketing_boost)
                .put(handlers::campaign_integrations::set_marketing_boost),
        )
        // Marketing Boost destinations list (cached, requires auth)
        .route(
            "/api/v1/marketing-boost/destinations",
            get(handlers::marketing_boost_handler::get_destinations),
        )
        // Marketing Boost reward delivery config (Integration Center -> Marketing Boost): the
        // account's sender, business number and encrypted key (never echoed back).
        .route(
            "/api/v1/marketing-boost/config",
            get(handlers::marketing_boost_handler::get_config)
                .put(handlers::marketing_boost_handler::set_config),
        )
        .route(
            "/api/v1/marketing-boost/config/test",
            post(handlers::marketing_boost_handler::test_config),
        )
        // Campaign wins / admin routes
        .route(
            "/api/v1/campaigns/:slug/clone",
            post(handlers::campaigns::clone_campaign),
        )
        .route(
            "/api/v1/campaigns/:slug/wins",
            get(handlers::spin_handler::list_wins),
        )
        .route(
            "/api/v1/campaigns/:slug/wins/:win_id/redeem",
            post(handlers::spin_handler::redeem_win),
        )
        // The operator's ENTRY reader (kanban t_7cb597c4): the answers captured by the entry-form
        // fields this campaign defines. Private by default (route_policy), scoped in the handler by
        // `campaign_for_caller`, and it is the read side of `POST /api/v1/entries`.
        .route(
            "/api/v1/campaigns/:slug/entries",
            get(handlers::entries::list_campaign_entries),
        )
        // Custom fields routes
        .route(
            "/api/v1/campaigns/:slug/custom-fields",
            get(handlers::custom_fields_handler::list_custom_fields)
                .post(handlers::custom_fields_handler::create_custom_field),
        )
        .route(
            "/api/v1/campaigns/:slug/custom-fields/reorder",
            put(handlers::custom_fields_handler::reorder_custom_fields),
        )
        .route(
            "/api/v1/campaigns/:slug/custom-fields/:field_id",
            delete(handlers::custom_fields_handler::delete_custom_field)
                .put(handlers::custom_fields_handler::update_custom_field),
        )
        // Email Templates routes
        .route(
            "/api/v1/email-templates/merge-fields",
            get(handlers::email_templates_handler::merge_fields),
        )
        // The canonical SENDABLE type vocabulary the console's Type picker renders and the write
        // path validates against (kanban t_0eed3151). Static segment, so it outranks `:id`.
        .route(
            "/api/v1/email-templates/types",
            get(handlers::email_templates_handler::types),
        )
        .route(
            "/api/v1/email-templates",
            get(handlers::email_templates_handler::list)
                .post(handlers::email_templates_handler::create),
        )
        // kanban t_4f20bd5e: the `get(..)` arm was REMOVED — GET /api/v1/email-templates/:id had no
        // caller in any served surface (the console's Edit modal is prefilled from the row the LIST
        // already returned, with the same 10-column SELECT list) and was the family's only unscoped
        // read (`WHERE id = $1` with an unused caller). PUT/DELETE keep the path registered.
        .route(
            "/api/v1/email-templates/:id",
            put(handlers::email_templates_handler::update)
                .delete(handlers::email_templates_handler::delete),
        )
        // The business's OWN copy of its data (2026-11-15): one JSON document, scoped by the
        // session's account with no id in the path to spoof. The sibling apps ship the same door;
        // this app was the one missing it. Read-only.
        .route(
            "/api/v1/account/export",
            get(handlers::account_export::export_account),
        )
        // The tenant's OWN address (`<sub>.incentiveswift.com`) — the console's setup step and
        // Settings field (kanban t_a3b25c31). Reading and saving are the caller's own rows; the
        // availability check below is the only PUBLIC arm and names no tenant.
        .route(
            "/api/v1/account/subdomain",
            get(handlers::subdomain_handler::get_address)
                .put(handlers::subdomain_handler::set_address),
        )
        // Public, read-only: the signup/setup field asks it as the customer types. Answers one
        // boolean about one label and carries no tenant data (see the handler's own note).
        .route(
            "/api/v1/subdomain-available",
            get(handlers::subdomain_handler::available),
        )
        // Settings routes
        // ── THE POWERED-BY BADGE (fleet rule ARCHITECTURE 4.18, David 2026-12-11) ──────────────
        // Every public page carries "Powered by IncentiveSwift / Claim your free <surface>".
        // Removal is a PLAN ENTITLEMENT, not a setting: this write refuses with a 402 sentence when
        // the caller's plan lacks `white_label`, and the renderers re-derive the answer per request.
        .route(
            "/api/v1/settings/public-page/badge",
            get(crate::public_badge::get_badge_setting).put(crate::public_badge::put_badge_setting),
        )
        .route(
            "/api/v1/settings",
            get(handlers::settings_handler::get_settings)
                .put(handlers::settings_handler::update_settings),
        )
        // The TENANT's own mail server, tested for real — the shipped console's Settings → Email
        // pane drives this (kanban t_ba200ddf). Rate-limited like every other authenticated route;
        // the recipient is the caller's own address, never a body field.
        .route(
            "/api/v1/settings/email/test",
            post(handlers::settings_handler::test_settings_email),
        )
        // REMOVE the caller's own mail server, so the account goes back to the platform mail
        // service (kanban t_2e9117a5). Same pane, same family: the DELETE arm the PUT writer and
        // the blank-value refusal leave as the only way out of a saved server.
        .route(
            "/api/v1/settings/email",
            delete(handlers::settings_handler::delete_settings_mail),
        )
        // Account email branding (kanban t_feab8aff): the logo this account puts on its own
        // transactional mail. The caller's OWN account is taken from the credential — there is no
        // id in the path to spoof. The read arm is PUBLIC (see `security::route_policy`): a mail
        // client fetches `<img src>` with no credential at all.
        .route(
            "/api/v1/settings/branding/logo",
            post(handlers::branding_handler::upload_logo)
                .delete(handlers::branding_handler::delete_logo),
        )
        // The customer's own branding PREVIEW (cron 2026-10-23): mails the caller a sample of
        // what their branded header looks like, through the platform mailer. The recipient is the
        // caller's own address (the request carries no body), so this is not a relay.
        .route(
            "/api/v1/settings/branding/preview",
            post(handlers::settings_handler::preview_branding_email),
        )
        // The same email RENDERED and returned, not sent (cron 2026-10-29): the card asks for the
        // exact bytes the mail path would emit, so its sample cannot drift from the renderer.
        .route(
            "/api/v1/settings/branding/preview-body",
            get(handlers::settings_handler::preview_branding_body),
        )
        // Analytics routes
        .route(
            "/api/v1/analytics/overview",
            get(handlers::analytics_handler::overview),
        )
        .route(
            "/api/v1/analytics/campaigns",
            get(handlers::analytics_handler::campaign_list),
        )
        .route(
            "/api/v1/analytics/campaigns/:slug",
            get(handlers::analytics_handler::campaign_detail),
        )
        .route(
            "/api/v1/analytics/contacts",
            get(handlers::analytics_handler::contacts_analytics),
        )
        .route(
            "/api/v1/analytics/loyalty",
            get(handlers::analytics_handler::loyalty_analytics),
        )
        .route(
            "/api/v1/analytics/export",
            get(handlers::analytics_handler::export_csv),
        )
        .route(
            "/api/v1/analytics/import",
            post(handlers::analytics_handler::import_csv),
        )
        // ── KNOWLEDGE BASE (David 2026-10-02: an admin side and a user side, "in line respectively") ──
        // The user side is public on purpose: the people being walked through the product are often
        // not signed in (a player on a kiosk, a link follow). The admin side requires a caller, and
        // the authoring routes sit under /api/v1/admin/* so admin_guard covers them automatically.
        // Call logs and deal tracking — David's spec requires both; the tables existed with zero code
        // references, so these wire what was already there (see handlers/tracking_handler.rs).
        .route(
            "/api/v1/call-logs",
            get(handlers::tracking_handler::list_calls)
                .post(handlers::tracking_handler::create_call),
        )
        .route(
            "/api/v1/call-logs/:id",
            put(handlers::tracking_handler::update_call)
                .delete(handlers::tracking_handler::delete_call),
        )
        .route(
            "/api/v1/deals",
            get(handlers::tracking_handler::list_deals)
                .post(handlers::tracking_handler::create_deal),
        )
        .route(
            "/api/v1/deals/:id",
            put(handlers::tracking_handler::update_deal)
                .delete(handlers::tracking_handler::delete_deal),
        )
        .route(
            "/api/v1/knowledge-base",
            get(handlers::knowledge_base_handler::list_articles),
        )
        .route(
            "/api/v1/knowledge-base/article/:slug",
            get(handlers::knowledge_base_handler::get_article),
        )
        // Authoring sits at /api/v1/knowledge-base (NOT under /api/v1/admin/*): every account holder
        // signs into this console and owns their own help content, whereas admin_guard would reserve it
        // for the platform operator alone. Tenancy is enforced in the handler
        // (owner_for_new / authorise_edit): an operator writes the SHIPPED set, everyone else writes
        // their own rows, and neither may touch the other's.
        .route(
            "/api/v1/knowledge-base",
            post(handlers::knowledge_base_handler::create_article),
        )
        .route(
            "/api/v1/knowledge-base/:id",
            put(handlers::knowledge_base_handler::update_article)
                .delete(handlers::knowledge_base_handler::delete_article),
        )
        // ------------------------------------------------------------------
        // IQS — Intelligent Qualifying Surveys
        // ------------------------------------------------------------------
        // Public play endpoints (no auth)
        .route(
            "/api/v1/iqs/play/:slug",
            get(handlers::iqs_handler::get_play_funnel),
        )
        .route(
            "/api/v1/iqs/play/:slug/submit",
            post(handlers::iqs_handler::submit_funnel),
        )
        // Campaign-attached IQS questions (for gating a campaign entry)
        .route(
            "/api/v1/campaigns/:slug/iqs-questions",
            get(handlers::iqs_handler::get_campaign_iqs_questions),
        )
        // Authenticated funnel CRUD
        .route(
            "/api/v1/iqs/funnels",
            get(handlers::iqs_handler::list_funnels).post(handlers::iqs_handler::create_funnel),
        )
        .route(
            "/api/v1/iqs/funnels/:id",
            get(handlers::iqs_handler::get_funnel)
                .put(handlers::iqs_handler::update_funnel)
                .delete(handlers::iqs_handler::delete_funnel),
        )
        // Questions
        .route(
            "/api/v1/iqs/funnels/:id/questions",
            get(handlers::iqs_handler::list_questions).post(handlers::iqs_handler::create_question),
        )
        .route(
            "/api/v1/iqs/funnels/:id/questions/reorder",
            post(handlers::iqs_handler::reorder_questions),
        )
        .route(
            "/api/v1/iqs/funnels/:fid/questions/:qid",
            put(handlers::iqs_handler::update_question)
                .delete(handlers::iqs_handler::delete_question),
        )
        // `iqs_rules` RETIRED 2026-12-01 (kanban t_95faac11, GAP C). The four rule routes
        // (GET/POST /iqs/funnels/:id/rules, PUT/DELETE /iqs/funnels/:fid/rules/:rid) are gone
        // because no play path ever read a rule: rows saved and the builder fetched them into a
        // variable nothing rendered, so a rule never affected a submission. The one branching
        // vocabulary that DOES run is the per-question `show_if` object honoured by
        // `iqs-play.html::evaluateShowIf` and `submit_funnel` (proved live 2026-11-30).
        // Table dropped by migrations/20261201_retire_iqs_rules.sql.
        // Submissions
        .route(
            "/api/v1/iqs/funnels/:id/submissions",
            get(handlers::iqs_handler::list_submissions),
        )
        // File upload (image-choice question assets). The body limit is raised for THIS route only:
        // axum's default is 2 MB while a file-type question's contract allows 10 MB
        // (`iqs_handler::MAX_ASSET_BYTES`), so without this layer a legitimate 3 MB upload answered
        // 413 before the handler ever ran.
        .route(
            "/api/v1/iqs/upload",
            post(handlers::iqs_handler::upload_file).layer(axum::extract::DefaultBodyLimit::max(
                handlers::iqs_handler::ASSET_ENVELOPE_BYTES,
            )),
        )
        // The stored asset's READ, addressed by the unguessable row uuid. Public by the same rule as
        // the profile picture: the stored answer is a URL that a respondent or the operator's console
        // opens, and a link carries no bearer token. Its WRITE twin above stays private.
        .route(
            "/api/v1/iqs/assets/:id",
            get(handlers::iqs_handler::get_asset),
        )
        // Request-body read deadline (kanban t_af70c0ca). Mounted as the FIRST `.layer()` of this
        // chain, i.e. INNERMOST — in axum the first `.layer()` applied is the one closest to the
        // handlers — so `admin_guard` and the security headers stay OUTSIDE it: an unauthenticated
        // /api/v1/admin/* request answers 401 at once instead of ever waiting for a body, and a
        // declared body is never buffered before the credential is checked.
        //
        // Its own scope is method + declared body (see `body_deadline::declares_a_body`), so the
        // ~700 GET-only routes on this one flat router are handed to their handlers untouched;
        // that the scope is complete is measured, not asserted: every handler registered with
        // `get(...)` takes no body extractor.
        //
        // This REPLACES the accidental whole-request `.layer(TimeoutLayer::new(Duration::from_secs(30)))`
        // that used to sit below: that answered 408 for any request still in flight at 30 s,
        // including one whose body had arrived instantly and whose handler was legitimately still
        // working (measured live: a row-lock-held POST /api/v1/loyalty/checkin was 408'd and its
        // work dropped at t+30.0 s; on this binary the same request finishes). The resource bound
        // is the same 30 s — only a body that has STOPPED arriving is affected now — and every
        // outbound HTTP call in this app already carries its own client timeout (10-20 s).
        .layer(middleware::from_fn_with_state(
            body_deadline::BodyReadDeadline::from_secs(config.body_read_deadline_secs),
            body_deadline::body_read_deadline_middleware,
        ))
        // SECURITY: /api/v1/admin/* must never answer anonymous callers.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::auth::admin_guard,
        ))
        // DEFAULT-DENY (kanban t_28a832dd). Applied OUTSIDE `admin_guard`, so it runs first: a
        // matched route that is not in `security::route_policy::PUBLIC_ROUTES` must present a
        // credential (issued API key, app JWT, or the shared internal key) before any handler runs.
        // This is what makes a NEWLY mounted route private by default instead of relying on its
        // author remembering an `AuthenticatedUser` extractor. See the module docs for the census
        // that produced the allowlist and for the four previously-anonymous routes it closes.
        //
        // MOUNTED WITH `route_layer`, NOT `layer` (kanban t_a0c272ec; measured live 2026-10-06).
        // `Router::layer` also wraps the router's FALLBACK — see its impl (`routing/mod.rs`:
        // `fallback_router: this.fallback_router.layer(layer.clone())`) — so an UNMATCHED path was
        // refused by default-deny and answered 401 `"Authentication required"` instead of the
        // router's own 404, contradicting this middleware's doc comment. That scope is wrong for an
        // authorization gate; axum's own `route_layer` docs name this exact case: middleware "that
        // return early (such as authorization) which might otherwise convert a `404 Not Found` into
        // a `401 Unauthorized`". `route_layer` layers only `path_router`, so matched routes are
        // guarded exactly as before and an unmatched path keeps the router's 404. Safe because this
        // router serves NO static files — no `ServeDir`/`ServeFile`/`.fallback(...)` anywhere in
        // `src/`, so the fallback IS the plain 404 and hides nothing; the served statics live in
        // nginx (`/opt/swift/nginx/www*`), never in this process.
        // TEAM SEAT GUARD (David, 2027-01-02): a member's token carries mbr/mrole/mlim — the role
        // is enforced here (viewer = read only; editor = no owner-only surfaces) and the limits
        // are carried in a task-local into the handlers that spend them.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::team_guard::team_guard,
        ))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            security::route_policy::default_deny,
        ))
        .layer(middleware::from_fn(security::headers::add_security_headers))
        .layer(TraceLayer::new_for_http())
        .layer(
            CorsLayer::new()
                .allow_origin(cors_allowed_origins(&config.allowed_origins))
                .allow_methods(tower_http::cors::Any)
                .allow_headers(tower_http::cors::Any),
        )
        // A malformed id answers the app's 404 envelope, not axum's parser sentence
        // (measured 2026-10-26: 19 of this app's 124 id routes leaked
        // "Invalid URL: UUID parsing failed…"). OUTERMOST on purpose so it can rewrite the
        // response the extractor produced before any handler ran; it keeps every header the
        // inner layers set and only touches a 400 whose body is the parser's own text/plain.
        .layer(middleware::map_response(
            security::path_rejection::bad_id_is_not_found,
        ))
        // A malformed BODY answers this app's JSON with a sentence a customer can act on
        // (measured 2026-10-26: register/login/forgot-password answered `text/plain` carrying
        // "Failed to deserialize the JSON body into the target type: missing field `email`",
        // so the console's `await r.json()` threw instead of showing a message). OUTERMOST so
        // it sees the extractor's response; it only touches a 400/413/415/422 whose body is
        // text/plain, so handler-written JSON errors pass through untouched.
        .layer(middleware::map_response(
            security::body_rejection::as_app_json,
        ))
        // TENANT SCOPE (kanban t_5a0bd4fa) — OUTERMOST on purpose. Every layer beneath it
        // (`default_deny`, `admin_guard`, the body deadline) and every handler runs with a DECIDED
        // database scope: tenant for a customer session, service for the public doors / the
        // operator console / the shared internal key, and NO scope (fail closed) for anything else.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::db::scope::request_scope,
        ))
        .with_state(state)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("Failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("Failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("Shutdown signal received, starting graceful shutdown...");
}

/// The host-side applier (`incentiveswift-api apply-site-settings`, driven by
/// /opt/swift/bin/is-site-apply.sh from cron */5). It is the ONLY writer of
/// /opt/swift/nginx/www/incentiveswift/*.
///
/// It prints one machine-readable summary line — `site artifacts: written=N skipped=M` — and one
/// line per file it touched or deliberately left alone, so the cron log and the card's proof can both
/// read what happened without a second probe and an unchanged tree stays a one-line no-op.
async fn apply_site_settings_mode() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let check = args.iter().any(|a| a == "--check");
    let emit_dir = args
        .iter()
        .position(|a| a == "--emit")
        .and_then(|i| args.get(i + 1))
        .cloned();

    let url = std::env::var("DATABASE_URL").map_err(|_| {
        anyhow::anyhow!("apply-site-settings: DATABASE_URL is not set (run it through /opt/swift/bin/is-site-apply.sh)")
    })?;

    let pool = sqlx::PgPool::connect(&url).await.map_err(|e| {
        anyhow::anyhow!("apply-site-settings: cannot connect to the database: {}", e)
    })?;

    let settings = handlers::site_handler::load_settings(&pool)
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "apply-site-settings: cannot read the site settings row: {:?}",
                e
            )
        })?;

    let (targets, skipped) = handlers::site_handler::plan(&settings);

    // --emit: drop the rendered bytes somewhere else so they can be compared byte-for-byte with the
    // served file WITHOUT this process writing anything under SITE_ROOT.
    if let Some(dir) = emit_dir {
        std::fs::create_dir_all(&dir).map_err(|e| {
            anyhow::anyhow!(
                "apply-site-settings: cannot create --emit dir {}: {}",
                dir,
                e
            )
        })?;
        for (path, rendered) in &targets {
            let name = std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "rendered".to_string());
            let dest = std::path::Path::new(&dir).join(name);
            std::fs::write(&dest, rendered.as_bytes()).map_err(|e| {
                anyhow::anyhow!(
                    "apply-site-settings: cannot write {}: {}",
                    dest.display(),
                    e
                )
            })?;
            println!("emit {} -> {}", path, dest.display());
        }
    }

    if check {
        for (path, reason) in &skipped {
            println!("skip {} {}", path, reason);
        }
        for (path, rendered) in &targets {
            let now = std::fs::read_to_string(path).unwrap_or_default();
            let state = if now == *rendered {
                "unchanged"
            } else {
                "would-write"
            };
            println!(
                "check {} state={} sha256={} served_sha256={}",
                path,
                state,
                sha256_hex(rendered.as_bytes()),
                sha256_hex(now.as_bytes())
            );
        }
        println!(
            "site artifacts (check, nothing written): targets={} skipped={}",
            targets.len(),
            skipped.len()
        );
        return Ok(());
    }

    let (written, skipped) = handlers::site_handler::apply_to_disk(&settings);
    for path in &written {
        println!("write {} (the rendered bytes differ from the file)", path);
    }
    for (path, reason) in &skipped {
        println!("skip {} {}", path, reason);
    }
    println!(
        "site artifacts: written={} skipped={}",
        written.len(),
        skipped.len()
    );
    Ok(())
}

/// Lowercase SHA-256 hex, used by the `--check` leg so a rendered/served mismatch is one comparable
/// line in the log (the same shape the ADASwift applier prints).
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}
