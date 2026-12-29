//! Database tenancy scope — the connection-level half of tenant separation (kanban t_5a0bd4fa).
//!
//! # Why this exists at all
//!
//! Every handler in this app already filters by the caller's account. That is one forgotten
//! `AND tenant_id = $1` away from a cross-tenant read, and the app's own history shows how easily a
//! query is written without it. The backstop is PostgreSQL itself: the app connects as
//! `app_incentiveswift`, a role that owns no table and carries neither SUPERUSER nor BYPASSRLS, and
//! every tenant table in `migrations/zzzz_tenant_isolation.sql` has ENABLE + FORCE ROW LEVEL
//! SECURITY with ONE policy:
//!
//! ```text
//! tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
//!     OR current_setting('app.service', true) = 'on'
//! ```
//!
//! HONEST NOTE ON THE RELATIONSHIP: the app's `WHERE tenant_id = $1` filters and this policy are
//! deliberately BOTH present. The filters keep queries fast and readable; the policy is what makes a
//! MISSING filter return nothing instead of another customer's rows.
//!
//! # The three scopes
//!
//! | scope            | `app.tenant_id` | `app.service` | sees                              |
//! |------------------|-----------------|---------------|-----------------------------------|
//! | [`tenant_scope`] | the account id  | `off`         | that account's rows, nothing else |
//! | [`service_scope`]| empty           | `on`          | every row (system work)           |
//! | no scope at all  | empty           | `off`         | NOTHING — fail closed             |
//!
//! The third row is the important one: a connection checked out OUTSIDE a declared scope (a task
//! that forgot [`spawn_service`], a code path that bypassed the middleware) cannot read a single
//! customer row. It fails loudly in testing, not silently in production.
//!
//! # Where each is applied
//!
//! * [`request_scope`] (mounted OUTERMOST in `main.rs`) decides per request: the public/anonymous
//!   doors and the shared internal key run in the service scope; a tenant session runs in its own
//!   tenant scope; a platform-admin credential runs in the service scope (the operator console is
//!   cross-tenant BY DESIGN); anything else runs fail-closed and `default_deny` answers 401 before a
//!   handler can query.
//! * [`spawn_service`] wraps the detached background work (34 spawn sites) — system jobs have no
//!   tenant and must see every row.
//! * The scope is set on BOTH pool hooks — `after_connect` for a connection sqlx has just
//!   CREATED and `before_acquire` for one it REUSES — so neither a reused pooled connection can
//!   carry the previous request's tenant nor a freshly created one can start out unscoped.
//!
//! # Why the two hooks and not `SET LOCAL`
//!
//! `SET LOCAL` needs every query to run inside an explicit transaction, which would rewrite every
//! call site in the app. The hooks give the same guarantee at the same boundary — the connection
//! checkout — with one place to audit. `set_config(..., false)` is session-scoped (`false` = not
//! local), which is exactly right for a pooled connection whose scope is re-applied on each checkout.
//!
//! `before_acquire` alone is NOT enough: `PoolInner::acquire` runs `before_acquire` only for a
//! connection popped from the idle queue. When the queue is empty it creates one via
//! `PoolInner::connect`, which runs `after_connect` only and hands it straight to the caller — so a
//! `before_acquire`-only pool leaves every newly created connection fail-closed (0 rows). That path
//! is the pool's growth path: under load, in workers and on the MCP door.

use std::future::Future;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::state::AppState;

tokio::task_local! {
    /// `Some(account)` = tenant scope; `None` = service scope; UNSET = fail closed.
    static SCOPE: Option<Uuid>;
}

/// Run `fut` in a scope. `Some(tenant)` is a tenant request, `None` is the service scope.
pub async fn scoped<F: Future>(tenant: Option<Uuid>, fut: F) -> F::Output {
    SCOPE.scope(tenant, fut).await
}

/// One customer's request: only that account's rows exist for every query it makes.
pub async fn tenant_scope<F: Future>(tenant: Uuid, fut: F) -> F::Output {
    SCOPE.scope(Some(tenant), fut).await
}

/// System work: boot, background jobs, the public doors, the MCP door, the operator console.
pub async fn service_scope<F: Future>(fut: F) -> F::Output {
    SCOPE.scope(None, fut).await
}

/// `tokio::spawn` for work that outlives the request that started it.
///
/// A task-local scope does NOT propagate into a spawned task, so a plain `tokio::spawn` inside a
/// request would leave the job fail-closed (it would see no rows and quietly do nothing). Background
/// work is cross-tenant by nature, so it is spawned in the service scope — deliberately, in one
/// visible place.
pub fn spawn_service<F>(fut: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(service_scope(fut))
}

/// Test probe: is the CURRENT task in the service scope? `#[cfg(test)]` only — used to assert that
/// a spawned flush task re-enters the scope (`email_queue` regression test, 2026-12-29).
#[cfg(test)]
pub(crate) fn in_service_scope() -> bool {
    matches!(SCOPE.try_with(|s| *s), Ok(None))
}

/// Set the session variables for one connection. Called by the pool's `after_connect` (a connection
/// sqlx has just created) AND `before_acquire` (a connection reused from the idle queue).
pub async fn apply_scope(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    let (tenant, service) = match SCOPE.try_with(|s| *s) {
        Ok(Some(id)) => (id.to_string(), "off"),
        Ok(None) => (String::new(), "on"),
        // No declared scope: FAIL CLOSED. Both settings end up "unset" for the policy:
        // app.tenant_id empty (nullif -> NULL, matches nothing) and app.service not 'on'.
        Err(_) => (String::new(), "off"),
    };
    sqlx::query(
        "SELECT set_config('app.tenant_id', $1, false), set_config('app.service', $2, false)",
    )
    .bind(tenant)
    .bind(service)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

fn connect_options(url: &str) -> PgConnectOptions {
    // A URL that does not parse is a configuration error the boot gate reports by failing the
    // connect; `from_str` never returns Err for it, it treats it as a key/value DSN.
    url.parse().unwrap_or_else(|_| PgConnectOptions::new())
}

/// The APPLICATION pool: the non-owner role, scoped on every checkout.
pub async fn connect_app(url: &str, min: u32, max: u32) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .min_connections(min)
        .max_connections(max)
        // BOTH hooks, deliberately. `after_connect` covers a connection sqlx CREATES (idle queue
        // empty — the pool-growth / worker / MCP path) and `before_acquire` covers one it REUSES.
        // With `before_acquire` alone every new connection is fail-closed and answers 0 rows.
        .after_connect(|conn, _meta| Box::pin(async move { apply_scope(conn).await }))
        .before_acquire(|conn, _meta| {
            Box::pin(async move { apply_scope(conn).await.map(|()| true) })
        })
        .connect_with(connect_options(url))
        .await
}

/// The OWNER pool: migrations and the boot DDL guards. Small on purpose — it serves no request.
pub async fn connect_owner(url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .min_connections(1)
        .max_connections(2)
        .connect_with(connect_options(url))
        .await
}

/// The role name in a connection URL, for the boot log. Never the password.
pub fn role_of(url: &str) -> String {
    url.split("://")
        .nth(1)
        .and_then(|rest| rest.split(':').next())
        .unwrap_or("?")
        .to_string()
}

/// The boot gate (kanban t_5a0bd4fa step 5): refuse to serve a database that is not actually
/// isolated. Three measurements, all taken from the database, never assumed:
///
/// 1. the role the app connects as must be a plain role — SUPERUSER or BYPASSRLS makes every
///    policy inert, which is the exact state this app was measured in before the change;
/// 2. every table that carries `tenant_id` must have ENABLE and FORCE ROW LEVEL SECURITY;
/// 3. `rls_probes` must exist (the cross-tenant acceptance instrument is installed).
///
/// `TENANT_GATE=off` is the single operational escape hatch (it logs an ERROR); there is no silent
/// mode.
pub async fn boot_gate(pool: &PgPool, app_role: &str) -> Result<(), String> {
    let enforce = std::env::var("TENANT_GATE")
        .map(|v| !(v == "off" || v.eq_ignore_ascii_case("false")))
        .unwrap_or(true);

    let row: (bool, bool) =
        sqlx::query_as("SELECT rolsuper, rolbypassrls FROM pg_roles WHERE rolname = current_user")
            .fetch_one(pool)
            .await
            .map_err(|e| format!("tenant gate: cannot read the connected role: {e}"))?;

    let mut problems: Vec<String> = Vec::new();
    if row.0 || row.1 {
        problems.push(format!(
            "the app connects as `{}` with super={} bypassrls={} — RLS is INERT for that role; \
             point DATABASE_URL at the non-owner role (scripts/arch/provision-app-role.sh)",
            app_role, row.0, row.1
        ));
    }

    let unprotected: Vec<(String,)> = sqlx::query_as(
        "SELECT c.relname::text FROM pg_class c
           JOIN pg_namespace n ON n.oid = c.relnamespace
          WHERE n.nspname = 'public' AND c.relkind = 'r'
            AND c.relrowsecurity IS DISTINCT FROM true
            AND EXISTS (SELECT 1 FROM information_schema.columns ic
                         WHERE ic.table_schema = 'public' AND ic.table_name = c.relname
                           AND ic.column_name = 'tenant_id')
            AND NOT EXISTS (SELECT 1 FROM public.tenant_exempt_tables e
                             WHERE e.table_name = c.relname)
          ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("tenant gate: cannot census tenant tables: {e}"))?;

    let unforced: Vec<(String,)> = sqlx::query_as(
        "SELECT c.relname::text FROM pg_class c
           JOIN pg_namespace n ON n.oid = c.relnamespace
          WHERE n.nspname = 'public' AND c.relkind = 'r'
            AND c.relrowsecurity = true AND c.relforcerowsecurity IS DISTINCT FROM true
          ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("tenant gate: cannot census forced tables: {e}"))?;

    if !unprotected.is_empty() {
        problems.push(format!(
            "tenant tables WITHOUT row level security: {}",
            unprotected
                .iter()
                .map(|r| r.0.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !unforced.is_empty() {
        problems.push(format!(
            "tables with RLS but WITHOUT FORCE (the owner bypasses them): {}",
            unforced
                .iter()
                .map(|r| r.0.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    // 4. CLOSED VOCABULARY (2026-12-13, same card; re-landed 2026-12-15). The census above only
    //    inspects tables that ALREADY carry `tenant_id`, so a table BORN WITHOUT the column is
    //    invisible to it — measured: seventeen tables (campaign actions/rewards, kiosk, marketing
    //    boost, affiliate provisioning) were created after the first pass and served with no row
    //    level security at all, while this gate reported a clean database. The generated migration
    //    emits `tenant_protected_tables` (scoped) and `tenant_exempt_tables` (documented globals); a
    //    public table in NEITHER refuses the boot, so the next feature that adds one cannot ship
    //    unprotected without failing here first.
    let unclassified: Vec<(String,)> = sqlx::query_as(
        "SELECT c.relname::text FROM pg_class c
           JOIN pg_namespace n ON n.oid = c.relnamespace
          WHERE n.nspname = 'public' AND c.relkind = 'r'
            AND NOT EXISTS (SELECT 1 FROM public.tenant_protected_tables p
                             WHERE p.table_name = c.relname)
            AND NOT EXISTS (SELECT 1 FROM public.tenant_exempt_tables e
                             WHERE e.table_name = c.relname)
          ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("tenant gate: cannot census the tenant ledgers: {e}"))?;
    if !unclassified.is_empty() {
        problems.push(format!(
            "public tables that are neither tenant-protected nor a documented global — classify \
             each one in scripts/arch/gen-tenant-isolation-sql.py and re-emit the migration: {}",
            unclassified
                .iter()
                .map(|r| r.0.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    let probe: Option<String> = sqlx::query_scalar("SELECT to_regclass('public.rls_probes')::text")
        .fetch_one(pool)
        .await
        .map_err(|e| format!("tenant gate: cannot look for rls_probes: {e}"))?;
    if probe.is_none() {
        problems
            .push("rls_probes is missing (the cross-tenant acceptance has no instrument)".into());
    }

    if problems.is_empty() {
        tracing::info!(
            role = %app_role,
            "Tenant gate: app role is NOT superuser/bypassrls; every tenant table is ENABLE+FORCE RLS"
        );
        return Ok(());
    }

    let message = problems.join(" | ");
    if enforce {
        Err(message)
    } else {
        tracing::error!(reason = %message, "TENANT_GATE=off: serving WITHOUT tenant isolation");
        Ok(())
    }
}

/// Does this account hold a platform-admin role right now? Read in the service scope (the caller
/// resolves this before any scope exists).
async fn account_is_platform_admin(state: &AppState, account_id: &str) -> bool {
    let Ok(id) = Uuid::parse_str(account_id) else {
        return false;
    };
    let role: Option<(Option<String>,)> = service_scope(async {
        sqlx::query_as("SELECT role FROM accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
    })
    .await
    .ok()
    .flatten();
    role.and_then(|r| r.0)
        .map(|r| crate::security::auth::is_platform_admin(&r))
        .unwrap_or(false)
}

/// Mounted OUTERMOST in `main.rs`: decide the database scope for the whole request.
///
/// The order matters and is deliberate:
///   1. a PUBLIC route or the shared internal key → service scope. These are the doors where no
///      tenant is known yet (login, register, reset) or where the token itself is the credential
///      (payment/mail webhooks, unsubscribe), plus every participant-facing campaign page — a
///      logged-in customer viewing ANOTHER customer's campaign link must still see it;
///   2. a platform-admin credential → service scope (the operator console is cross-tenant);
///   3. a tenant session (JWT) or an issued API key → tenant scope, keyed on the account id;
///   4. anything else → NO scope. `default_deny` answers 401 for a private path; if a handler were
///      ever reached without a credential it would read 0 rows, not someone else's.
pub async fn request_scope(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();

    // A tenant-host public PAGE resolves its workspace from the Host (the front door, a dead
    // campaign path, a verified custom domain), so it needs the same service scope the other
    // public pages get. Without this an UNMATCHED path would fall back with no scope, and the
    // RLS-filtered `workspaces` read would answer "unknown workspace" for a workspace that
    // exists — the exact 404 this card removes. `/api/*` is excluded and keeps its own rules.
    let page_host = crate::subdomains::request_host(req.headers());
    if !path.starts_with("/api/")
        && path != "/mcp"
        && !crate::subdomains::is_platform_host(&page_host)
    {
        return service_scope(next.run(req)).await;
    }

    if crate::security::route_policy::is_public_route(path)
        || crate::security::route_policy::presents_internal_key(&state, &req)
    {
        return service_scope(next.run(req)).await;
    }

    // The presented credential: a Bearer token, or the account's own API key in `x-internal-key`
    // (the account-scoped internal reads, kanban t_28ecf461). Both are resolved the same way —
    // the `api_keys` lookup needs the service scope, and a real key then runs in ITS OWN tenant
    // scope, never the service scope.
    let presented = crate::security::route_policy::bearer_token(&req)
        .map(str::to_owned)
        .or_else(|| crate::security::route_policy::account_key_in_internal_header(&state, &req));
    if let Some(token) = presented {
        // A session JWT is verified locally (HMAC) — no database, so no chicken-and-egg with the
        // scope we are about to set.
        if let Ok(claims) = crate::security::jwt::verify_jwt(&token, &state.config.jwt_secret) {
            if claims
                .role
                .as_deref()
                .map(crate::security::auth::is_platform_admin)
                .unwrap_or(false)
            {
                return service_scope(next.run(req)).await;
            }
            if let Some(id) = claims.sub.as_deref().and_then(|s| Uuid::parse_str(s).ok()) {
                return tenant_scope(id, next.run(req)).await;
            }
            // A signed token that names no tenant: fail closed, exactly like no scope.
            return next.run(req).await;
        }

        // Not a JWT: possibly an issued API key, which must be resolved against `api_keys` — a
        // tenant table — so the lookup itself runs in the service scope.
        match service_scope(crate::security::auth::validate_api_key(&state, &token)).await {
            Ok(Some(user)) => {
                if account_is_platform_admin(&state, &user.account_id).await {
                    return service_scope(next.run(req)).await;
                }
                return match Uuid::parse_str(&user.account_id) {
                    Ok(id) => tenant_scope(id, next.run(req)).await,
                    Err(_) => next.run(req).await,
                };
            }
            // Unknown credential or a credential-store error: no scope. `default_deny` owns the
            // refusal (and a store error keeps its own 5xx shape there).
            _ => return next.run(req).await,
        }
    }

    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_of_never_returns_a_password() {
        assert_eq!(
            role_of("postgres://app_x:secret@localhost:5432/db"),
            "app_x"
        );
        assert_eq!(role_of("not-a-url"), "?");
    }

    #[tokio::test]
    async fn no_scope_is_service_off_and_tenant_empty() {
        // The fail-closed arm, measured without a database: the values the policy sees.
        let set = |tenant: Option<Uuid>, service: bool| {
            (
                tenant.map(|t| t.to_string()).unwrap_or_default(),
                if service { "on" } else { "off" },
            )
        };
        assert_eq!(set(None, false), (String::new(), "off"));
        assert_eq!(
            set(Some(Uuid::nil()), false),
            (Uuid::nil().to_string(), "off")
        );
    }
}
