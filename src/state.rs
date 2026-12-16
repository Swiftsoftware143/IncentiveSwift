//! Shared application state passed to all handlers.

use crate::config::AppConfig;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub db: sqlx::PgPool,
    /// The fleet-standard name for the same pool (the canonical `integration_schema` module reads
    /// `state.pool`; the rest of this app reads `state.db`). Both are the SAME pool.
    pub pool: sqlx::PgPool,
    pub config: Arc<AppConfig>,
    pub http_client: reqwest::Client,
    /// Durable sign-in lockout (`crate::login_throttle`): `login_attempts` and
    /// `login_lockouts` in Postgres, so a lock survives a restart and two instances share
    /// one count (kanban t_13e61c81).
    pub login_throttle: crate::login_throttle::LoginThrottle,
    /// The MCP door (built here so the pool is available; mounted in `main.rs` at `POST /mcp`).
    pub mcp_door: std::sync::Arc<mcp_door::Door>,
    /// Cloudflare R2 object storage for the account-level MEDIA bank (kanban t_397e80be). `None`
    /// when the deployment has no bucket wired: the media upload refuses with 503 instead of
    /// silently storing bytes anywhere else.
    pub r2: Option<crate::r2_storage::R2>,
}

impl AppState {
    pub async fn new(config: &Arc<AppConfig>) -> Result<Self, anyhow::Error> {
        // THE APPLICATION POOL — the non-owner role, scoped on every checkout (kanban t_5a0bd4fa).
        // `before_acquire` means a pooled connection can never carry the previous request's tenant.
        let pool = crate::db::scope::connect_app(
            &config.database_url,
            config.db_min_connections,
            config.db_max_connections,
        )
        .await?;

        // MIGRATIONS RUN AS THE OWNER (`MIGRATION_DATABASE_URL`), on their own small pool: the app
        // role deliberately has no DDL rights, and a migration must not borrow a request connection.
        let owner_pool = crate::db::scope::connect_owner(&config.migration_database_url).await?;
        crate::db::migrations::run_migrations(&owner_pool).await;

        // THE BOOT GATE: refuse to serve a database where the policy would be inert (superuser /
        // BYPASSRLS role, or a tenant table without ENABLE+FORCE RLS).
        let app_role = crate::db::scope::role_of(&config.database_url);
        if let Err(reason) = crate::db::scope::boot_gate(&pool, &app_role).await {
            tracing::error!(reason = %reason, "TENANT GATE FAILED — refusing to serve");
            return Err(anyhow::anyhow!("tenant gate: {reason}"));
        }
        tracing::info!(app_role = %app_role, owner_role = %crate::db::scope::role_of(&config.migration_database_url),
            "Database roles: app (request) and owner (migrations) are distinct");

        // Posture line: a missing master key means BYOK writes fail closed by design. Say so
        // in the boot log instead of discovering it on the first customer write.
        if crate::security::provider_key_crypto::is_configured() {
            tracing::info!("Provider key encryption: enabled (AES-256 at rest, enc:v1 format)");
        } else {
            tracing::error!(
                "Provider key encryption: DISABLED — PROVIDER_KEY_ENC_SECRET missing/short; \
                 BYOK writes fail closed (a plaintext credential is never stored)"
            );
        }

        // The shared outbound client follows NO redirects. `reqwest`'s default follows up to 10,
        // so a destination that passed the webhook security gate (`security::webhook_security`)
        // could 30x to `169.254.169.254` or `127.0.0.1` and be a free hop past it — the same
        // policy the test-webhook route set on its own client (kanban t_016c839c). No first-party
        // destination we talk to (CoreSwift, Telnyx, the LLM providers) needs a redirect.
        let http_client = shared_http_client()?;

        let mcp_door = std::sync::Arc::new(
            crate::mcp::build_door(pool.clone(), Arc::clone(config), http_client.clone())
                .map_err(|e| anyhow::anyhow!("mcp door refused to start: {e}"))?,
        );

        // The lockout counters live in Postgres, so the handle carries the pool.
        let login_throttle = crate::login_throttle::LoginThrottle::new(pool.clone());

        // Cloudflare R2 for the media bank (kanban t_397e80be). Absent configuration is not a
        // boot error: the upload route answers 503 instead of storing bytes anywhere else.
        let r2 = crate::r2_storage::R2::from_env();
        match &r2 {
            Some(client) => {
                tracing::info!(bucket = %client.bucket(), "Media bank storage: Cloudflare R2");
            }
            None => {
                tracing::warn!(
                    "Media bank storage: NOT configured (R2_BUCKET/R2_ACCOUNT_ID/R2_ACCESS_KEY_ID/R2_SECRET_ACCESS_KEY missing) — media uploads will answer 503"
                );
            }
        }

        Ok(Self {
            db: pool.clone(),
            pool,
            config: Arc::clone(config),
            http_client,
            login_throttle,
            mcp_door,
            r2,
        })
    }

    /// CONSTRUCT-ONLY state for `<bin> check-routes` (kanban t_8f2e81d9; the boot proof in
    /// /opt/swift/rules/bootproof/incentiveswift.sh, deploy step 0f).
    ///
    /// The SAME shape `new()` builds, with the ONE structural difference the proof exists for: the
    /// pool is LAZY (`connect_lazy` parses the URL and dials nothing), `run_migrations` is NEVER
    /// called, and nothing here queries, binds or spawns. That is what lets the route graph be judged
    /// with **no database at all** — before a migration can advance the schema — so a refused probe
    /// leaves `_sqlx_migrations` exactly as it was and the last-good image still startable.
    ///
    /// Nothing in the graph dereferences a secret while CONSTRUCTING, hence the placeholder config
    /// (`config::AppConfig::from_env_construct_only`).
    pub fn construct_only(config: &Arc<AppConfig>) -> Result<Self, anyhow::Error> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .min_connections(0)
            .max_connections(1)
            .connect_lazy(&config.database_url)
            .map_err(|e| {
                anyhow::anyhow!("check-routes: DATABASE_URL is not a parseable pool URL: {e}")
            })?;

        let http_client = shared_http_client()?;

        let mcp_door = std::sync::Arc::new(
            crate::mcp::build_door(pool.clone(), Arc::clone(config), http_client.clone())
                .map_err(|e| anyhow::anyhow!("check-routes: mcp door refused to construct: {e}"))?,
        );

        let login_throttle = crate::login_throttle::LoginThrottle::new(pool.clone());

        Ok(Self {
            db: pool.clone(),
            pool,
            config: Arc::clone(config),
            http_client,
            login_throttle,
            mcp_door,
            r2: crate::r2_storage::R2::from_env(),
        })
    }
}

/// THE shared outbound client, built in ONE place so the live boot (`new`) and the construct-only
/// proof (`construct_only`) can never disagree about its timeouts or redirect policy.
fn shared_http_client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("IncentiveSwift/0.1.0")
        .build()
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("config", &self.config)
            .finish()
    }
}
