//! Application configuration loaded from environment variables at startup.

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub database_url: String,
    /// The OWNING role's URL — migrations and boot DDL only (kanban t_5a0bd4fa). The app role in
    /// `database_url` cannot run DDL and must not: an app role that owns its tables bypasses RLS.
    pub migration_database_url: String,
    pub redis_url: String,
    pub host: String,
    pub port: u16,
    pub aes_encryption_key: String,
    pub db_min_connections: u32,
    pub jwt_secret: String,
    pub db_max_connections: u32,
    pub internal_sync_key: String,
    pub coreswift_url: String,
    pub funnelswift_url: String,
    pub allowed_origins: Vec<String>,
    /// How long the body of a request that carries one may take to arrive before it is answered
    /// `408` (kanban t_af70c0ca). `BODY_READ_DEADLINE_SECS` beats the default, clamped to
    /// `5..=300` so neither a typo nor a fat finger can shed real traffic.
    pub body_read_deadline_secs: u64,
    /// How far a Stripe delivery's `t=` stamp may be from this host's clock before the delivery is
    /// refused (kanban t_d9fb9e1b). `STRIPE_WEBHOOK_TOLERANCE_SECS` beats the default — Stripe's own
    /// 300 s — and is clamped to `30..=86_400`, so neither a typo nor a fat finger can make every
    /// genuine delivery stale, or stretch the replay bound into meaninglessness. `main.rs` prints the
    /// value this returns at boot, so the number an operator sees is the number the receiver
    /// enforces (there is ONE Stripe receiver since kanban t_b474bd74).
    pub stripe_webhook_tolerance_secs: i64,
    /// Telnyx's ACCOUNT Ed25519 public key (base64, 32 bytes) the inbound SMS webhook is verified
    /// against (kanban t_6c4eed85). `TELNYX_PUBLIC_KEY` from the deploy environment; `None` when
    /// unset or empty, and an operator can alternatively save the key in the `admin_settings` row
    /// `telnyx_public_key` (`security::telnyx_signature::signing_key`). With neither set the
    /// receiver answers 503 and applies nothing — failing closed is the point.
    pub telnyx_public_key: Option<String>,
    /// How far a Telnyx delivery's `telnyx-timestamp` may be from this host's clock before it is
    /// refused (kanban t_6c4eed85). Unset/unparseable falls back to Telnyx's own 300 s and is
    /// clamped, so a typo cannot make every delivery stale or stretch the replay window.
    pub telnyx_signature_tolerance_secs: i64,
}

impl AppConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::load(false)
    }

    /// CONSTRUCT-ONLY (`<bin> check-routes`, kanban t_8f2e81d9; /opt/swift/rules/bootproof/
    /// incentiveswift.sh): the SAME parser, but a value the route graph never READS while it is being
    /// CONSTRUCTED falls back to a placeholder instead of refusing to start. That is what lets the
    /// boot proof run with only `DATABASE_URL` set — pointed at an unreachable endpoint — so it can
    /// never prove the graph against the schema it is about to migrate.
    pub fn from_env_construct_only() -> Result<Self, ConfigError> {
        Self::load(true)
    }

    fn load(probe: bool) -> Result<Self, ConfigError> {
        // Try loading .env file, ignore if not found
        let _ = dotenvy::dotenv();

        // In probe mode a missing required value becomes a placeholder: nothing in the route graph
        // dereferences JWT_SECRET or AES_ENCRYPTION_KEY at construction time, and requiring them
        // would make the proof demand more than the card's shape
        // (`DATABASE_URL=<unreachable> MIGRATION_DATABASE_URL=$DATABASE_URL <bin> check-routes`).
        let required = |key: &str| -> Result<String, ConfigError> {
            match std::env::var(key) {
                Ok(v) if !v.trim().is_empty() => Ok(v),
                _ if probe => Ok(match key {
                    "DATABASE_URL" | "MIGRATION_DATABASE_URL" => {
                        "postgresql://bootproof@127.0.0.1:1/none".to_string()
                    }
                    _ => "bootproof-placeholder".to_string(),
                }),
                _ => Err(ConfigError::MissingVar(key.to_string())),
            }
        };

        let database_url = required("DATABASE_URL")?;
        Ok(Self {
            migration_database_url: std::env::var("MIGRATION_DATABASE_URL")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| database_url.clone()),
            database_url,

            redis_url: std::env::var("REDIS_URL")
                .unwrap_or_else(|_| "redis://localhost:6379".to_string()),
            host: std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string()),
            port: std::env::var("PORT")
                .unwrap_or_else(|_| "8082".to_string())
                .parse()
                .map_err(|e| ConfigError::InvalidValue(format!("PORT: {}", e)))?,
            aes_encryption_key: required("AES_ENCRYPTION_KEY")?,
            db_min_connections: std::env::var("DB_MIN_CONNECTIONS")
                .unwrap_or_else(|_| "5".to_string())
                .parse()
                .map_err(|e| ConfigError::InvalidValue(format!("DB_MIN_CONNECTIONS: {}", e)))?,
            jwt_secret: required("JWT_SECRET")?,

            internal_sync_key: std::env::var("INTERNAL_SYNC_KEY").unwrap_or_else(|_| String::new()),

            coreswift_url: std::env::var("CORESWIFT_URL")
                .unwrap_or_else(|_| "http://localhost:8084".to_string()),

            funnelswift_url: std::env::var("FUNNELSWIFT_URL")
                .unwrap_or_else(|_| "http://localhost:8080".to_string()),

            allowed_origins: std::env::var("ALLOWED_ORIGINS")
                .unwrap_or_else(|_| "http://localhost:3000,http://localhost:8082".to_string())
                .split(",")
                .map(|s| s.trim().to_string())
                .collect(),

            db_max_connections: std::env::var("DB_MAX_CONNECTIONS")
                .unwrap_or_else(|_| "20".to_string())
                .parse()
                .map_err(|e| ConfigError::InvalidValue(format!("DB_MAX_CONNECTIONS: {}", e)))?,

            // Request-body read deadline (kanban t_af70c0ca). Default 30 s — the same resource
            // bound the accidental whole-request `TimeoutLayer` used to provide — and clamped so a
            // misconfigured value cannot either shed real traffic (below 5 s) or stop being a bound
            // (above 300 s). The value this returns is the value `main.rs` prints at boot and the
            // value the middleware enforces, so they can never disagree.
            body_read_deadline_secs: std::env::var("BODY_READ_DEADLINE_SECS")
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(crate::body_deadline::DEFAULT_BODY_READ_DEADLINE_SECS)
                .clamp(
                    crate::body_deadline::MIN_BODY_READ_DEADLINE_SECS,
                    crate::body_deadline::MAX_BODY_READ_DEADLINE_SECS,
                ),

            // Stripe webhook freshness (kanban t_d9fb9e1b). An unset, unreadable or out-of-range
            // value falls back to the default and is clamped — the app always boots with a tolerance
            // it can enforce, and the value it enforces is the value `main.rs` prints.
            stripe_webhook_tolerance_secs: std::env::var("STRIPE_WEBHOOK_TOLERANCE_SECS")
                .ok()
                .and_then(|v| v.trim().parse::<i64>().ok())
                .unwrap_or(
                    crate::billing::stripe_signature::DEFAULT_STRIPE_SIGNATURE_TOLERANCE_SECS,
                )
                .clamp(
                    crate::billing::stripe_signature::MIN_STRIPE_SIGNATURE_TOLERANCE_SECS,
                    crate::billing::stripe_signature::MAX_STRIPE_SIGNATURE_TOLERANCE_SECS,
                ),

            // Telnyx inbound signature verification (kanban t_6c4eed85). An empty value is
            // normalised to `None` so a stray `TELNYX_PUBLIC_KEY=` line leaves the receiver
            // unconfigured (503, nothing applied) rather than "configured" with a key that verifies
            // nothing.
            telnyx_public_key: std::env::var("TELNYX_PUBLIC_KEY")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            telnyx_signature_tolerance_secs: std::env::var("TELNYX_SIGNATURE_TOLERANCE_SECS")
                .ok()
                .and_then(|v| v.trim().parse::<i64>().ok())
                .unwrap_or(crate::security::telnyx_signature::DEFAULT_SIGNATURE_TOLERANCE_SECS)
                .clamp(
                    crate::security::telnyx_signature::MIN_SIGNATURE_TOLERANCE_SECS,
                    crate::security::telnyx_signature::MAX_SIGNATURE_TOLERANCE_SECS,
                ),
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("Missing environment variable: {0}")]
    MissingVar(String),
    #[error("Invalid value: {0}")]
    InvalidValue(String),
}

impl From<ConfigError> for crate::error::AppError {
    fn from(err: ConfigError) -> Self {
        crate::error::AppError::Internal(err.to_string())
    }
}
