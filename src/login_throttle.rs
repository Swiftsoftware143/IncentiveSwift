//! In-app sign-in lockout, per ACCOUNT and per IP (fleet standard, kanban t_d23c3605).
//!
//! ## What this replaces, measured on this app
//!
//! `src/login_throttle.rs` used to count failures under ONE key — the client address — with
//! `MAX_FAILURES = 30`. Measured before that change: seven consecutive wrong passwords were
//! answered `401` each, nothing fired at five, and the counter never learned the ACCOUNT, so a
//! guesser who rotated addresses could work a single address for ever, and an office/NAT shared
//! one bucket sized for thirty. nginx's `login_guard` (frontends commit `679c1fd`) stops a burst
//! at the edge; it is a per-IP flood control measured in seconds, NOT an account lockout, and it
//! cannot see the email. This module is the in-app half: it counts failures per account AND per
//! address, holds both under a temporary lock, and escalates on repeat offences.
//!
//! ## The counter is a TABLE, not a `HashMap` (kanban t_13e61c81)
//!
//! Until 2026-12-06 the counters lived in `Arc<Mutex<HashMap<String, Entry>>>` — process memory
//! only. That failed the fleet standard the other apps already ship (ADASwift `migrations/044`,
//! missedcallrespondr `migrations/000077`) two ways:
//!
//!   * **a restart forgot every lock.** A deploy, a `docker restart`, a crash-loop — and a bot
//!     that was locked one second earlier got a fresh allowance, which is exactly when a retrying
//!     attacker is knocking.
//!   * **two instances could not agree.** Each process had its own map, so a second replica (or a
//!     second port behind the same vhost) enforced only half the count.
//!
//! The counters now live in two Postgres tables created by
//! `migrations/zzz_is43_login_throttle_durable.sql`:
//!
//!   * `login_attempts` — ONE ROW PER (door, key kind, key value): the current burst's attempt
//!     count, when that burst's window opened, and when the key was last seen failing. The row is
//!     the durable counter; it is reset when a lock is taken and deleted on a success.
//!   * `login_lockouts` — one row per LOCK event: `locked_until` is the deadline the refusal
//!     reads, `level` records the backoff rung (from the locks this key took in the last 24 h),
//!     `failures` records what tripped it.
//!
//! Every read and write goes to the pool, so the lock survives a restart and both instances share
//! one count. Keys are stored as `sha256(lower(trim(email)))` (or `sha256(reset token)`) plus the
//! client address — never a raw customer email.
//!
//! ## The standard (identical in every fleet app)
//!
//! 1. **5 failed attempts per ACCOUNT inside 15 min → lock.** The key is
//!    `sha256(lower(trim(email)))` — never the raw address, so the counter table is not a list of
//!    customer emails. Cleared by a successful sign-in.
//! 2. **5 failed attempts per IP inside 15 min → lock** — the bypass-proof twin for traffic that
//!    reaches the backend directly (bypassing the edge zone).
//! 3. **Increasing backoff** per key: 15 min, then 30, 60, 120, capped at 4 h. The offence
//!    counter decays after 24 h without a failure, so one bad afternoon does not follow a
//!    customer for ever.
//! 4. **Refusal sentence, exact:** `Too many attempts. Try again in X minutes, or reset your
//!    password.` — X = minutes remaining, ceil, minimum 1 — status 429 + `Retry-After`. The
//!    answer is identical whether or not the email exists.
//! 5. **Audit:** one line per lock in the app's audit stream (structured `auth_audit` line:
//!    bucket, masked email or hash, IP, failure count, lock seconds).
//! 6. **The reset flow is not a bypass:** `forgot-password` and `reset-password` get the same
//!    per-account + per-IP throttle in their OWN buckets. Hammering `forgot-password` can never
//!    clear a sign-in lock; a completed reset with a valid emailed token MAY clear it (it proves
//!    control of the mailbox), and this module does exactly that in `reset_password`.
//! 7. A successful attempt never locks; a throttle refusal is never counted as a new failure
//!    (`check` is read-only: it SELECTs the deadline, so a blocked caller cannot extend its own
//!    lock by hammering the route).
//!
//! ## Why the account key does not hand an attacker a denial of service
//!
//! A per-account lockout lets anyone who knows a customer's email keep them out — that is the
//! accepted cost of the fleet standard, and it is bounded two ways: the lock is TEMPORARY
//! (15 min first offence), and the victim's escape hatch is the reset flow, which proves mailbox
//! control and clears the lock. Both keys are enforced, so rotating IPs does not dodge the
//! account arm and rotating emails does not dodge the IP arm.
//!
//! ## Trusting the address
//!
//! `X-Real-IP` is read FIRST because `nginx.conf`'s `real_ip` block rewrites `$remote_addr` from
//! Cloudflare's `CF-Connecting-IP` (only when the TCP peer is inside CF's ranges) and every server
//! block then sends `X-Real-IP $remote_addr` — so the header carries the VISITOR, not the edge.
//! nginx replaces a header it sets, so a client cannot choose it. `CF-Connecting-IP` is the second
//! arm and the rightmost `X-Forwarded-For` hop the third; a caller presenting none shares one
//! bucket, so omitting the header is not an escape.

use axum::http::HeaderMap;
use sha2::{Digest, Sha256};
use sqlx::PgPool;

/// Failed attempts allowed per key inside [`WINDOW_SECS`] before the key is locked.
pub const MAX_FAILURES: i64 = 5;
/// The rolling window the failures are counted in: 15 minutes.
pub const WINDOW_SECS: i64 = 15 * 60;
/// First-offence lock, in seconds. Repeat offences double it (see [`lock_seconds`]).
pub const BASE_LOCKOUT_SECS: i64 = 15 * 60;
/// Ceiling for the backoff: 4 hours.
pub const MAX_LOCKOUT_SECS: i64 = 4 * 60 * 60;
/// How many backoff rungs exist (15, 30, 60, 120, 240 minutes).
pub const BACKOFF_RUNGS: u32 = 5;
/// How long a key must stay quiet before its offence count is forgotten.
pub const OFFENCE_DECAY_HOURS: i64 = 24;
/// Attempt rows untouched for this long are pruned opportunistically — the limiter needs 15
/// minutes of them, the audit value of the rest lives in the app's log stream.
pub const ATTEMPT_RETENTION_HOURS: i64 = 24;
/// How often (seconds) the opportunistic prune may run at most, per process.
const PRUNE_INTERVAL_SECS: i64 = 300;

/// Which anonymous door the attempt was made at. Same thresholds and tables; separate budgets, so
/// hammering the reset door can never spend the sign-in allowance (and vice versa).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    Login,
    Forgot,
    Reset,
}

impl Door {
    pub const fn as_str(self) -> &'static str {
        match self {
            Door::Login => "login",
            Door::Forgot => "forgot",
            Door::Reset => "reset",
        }
    }

    /// Which identity the account-scoped arm counts at this door. Sign-in and reset REQUEST count
    /// the account (email digest); reset COMPLETE counts the token digest, because a reset token
    /// selects exactly one account and is the only account identity available before the row is
    /// read.
    pub const fn account_kind(self) -> &'static str {
        match self {
            Door::Reset => "token",
            _ => "acct",
        }
    }
}

/// One lock that this attempt just tripped. The caller writes ONE audit line per event.
#[derive(Clone, Debug)]
pub struct Lockout {
    /// Failures counted in the window that produced the lock.
    pub failures: i64,
    /// Which offence this is (1 = first); drives [`lock_seconds`].
    pub offence: u32,
    /// How long the key is paused, in seconds.
    pub lock_secs: i64,
    /// The bucket that locked, as a log label (`login:acct:<digest>`, `login:ip:<addr>`).
    pub bucket: String,
}

/// A live lock that refuses this attempt: which arm answered, and the seconds left on it.
#[derive(Clone, Debug)]
pub struct LockHit {
    pub key_kind: String,
    pub bucket: String,
    pub seconds: u64,
}

/// The refusal sentence, formatted with the minutes still to wait.
///
/// ONE sentence for the whole fleet (kanban t_3c249820): callers, the served pages and every
/// app's tests read the same words, so "was I locked out or did I mistype?" has one answer.
pub fn refusal_sentence(minutes: u64) -> String {
    format!("Too many attempts. Try again in {minutes} minutes, or reset your password.")
}

/// The backoff table: 15 min, 30, 60, 120, 240, capped at 4 h, per key and per offence.
pub fn lock_seconds(offence: u32) -> i64 {
    let doublings = offence.saturating_sub(1).min(BACKOFF_RUNGS - 1);
    BASE_LOCKOUT_SECS
        .saturating_mul(1i64 << doublings)
        .min(MAX_LOCKOUT_SECS)
}

/// The ACCOUNT digest: `sha256(lower(trim(email)))`, hex. Hashing at this seam means the counter
/// table never holds a customer's address in clear.
pub fn account_digest(email: &str) -> String {
    digest(crate::security::email_addr::lookup_key(email).as_bytes())
}

/// The reset door's account-scoped arm: a reset token selects exactly one account, so its digest is
/// the account identity. The raw token never reaches the database or a log line.
pub fn token_digest(token: &str) -> String {
    digest(token.as_bytes())
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The bucket label used in logs and audit lines — identical in shape to the strings the previous
/// in-memory implementation used, so existing log greps keep working.
pub fn bucket_label(door: Door, key_kind: &str, key_value: &str) -> String {
    format!("{}:{}:{}", door.as_str(), key_kind, key_value)
}

/// `d***@domain.tld` — enough to correlate a support call, not enough to harvest a list from a
/// log read. The hash half of the audit line is the account bucket itself.
pub fn masked_email(raw: &str) -> String {
    let normalized = crate::security::email_addr::lookup_key(raw);
    match normalized.split_once('@') {
        Some((local, domain)) if !domain.is_empty() => {
            let first = local.chars().next().unwrap_or('*');
            format!("{first}***@{domain}")
        }
        _ => "***".to_string(),
    }
}

/// One audit line per LOCK, in the app's audit stream.
///
/// `tracing` is this app's durable log (the container's stdout, journald behind it); the
/// `target = "auth_audit"` marker makes lockouts greppable without matching a prose sentence.
#[allow(clippy::too_many_arguments)]
pub fn audit_lock(door: &str, bucket: &str, ip: &str, subject: &str, lock: &Lockout) {
    tracing::warn!(
        target: "auth_audit",
        event = "auth_lockout",
        door = door,
        bucket = bucket,
        ip = ip,
        subject = subject,
        failures = lock.failures,
        offence = lock.offence,
        lock_seconds = lock.lock_secs,
        "auth_lockout door={door} bucket={bucket} subject={subject} ip={ip} \
         failures={} offence={} lock_seconds={}",
        lock.failures,
        lock.offence,
        lock.lock_secs
    );
}

/// The client address, in order of trust. See the module docs for why `X-Real-IP` is first.
pub fn client_identity(headers: &HeaderMap) -> String {
    let read = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    if let Some(ip) = read("x-real-ip") {
        return ip;
    }
    if let Some(ip) = read("cf-connecting-ip") {
        return ip;
    }
    if let Some(xff) = read("x-forwarded-for") {
        if let Some(last) = xff
            .rsplit(',')
            .map(|hop| hop.trim())
            .find(|hop| !hop.is_empty())
        {
            return last.to_string();
        }
    }
    "unknown".to_string()
}

/// The durable counter. `Clone` is cheap (a `PgPool` is an `Arc` internally), so it lives in
/// `AppState` like every other shared handle.
#[derive(Clone)]
pub struct LoginThrottle {
    pool: PgPool,
}

impl LoginThrottle {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// The live lock for this door's ACCOUNT arm or IP arm, if any. Read-only — a blocked caller
    /// can never extend its own lock by hammering the route, and a refusal is never counted.
    pub async fn check(
        &self,
        door: Door,
        account: &str,
        ip: &str,
    ) -> sqlx::Result<Option<LockHit>> {
        let row: Option<(String, String, i64)> = sqlx::query_as(
            "SELECT key_kind, key_value, \
                    (EXTRACT(EPOCH FROM (locked_until - now()))::bigint) AS secs \
               FROM login_lockouts \
              WHERE door = $1 AND locked_until > now() \
                AND ((key_kind = $2 AND key_value = $3) \
                  OR (key_kind = 'ip' AND key_value = $4)) \
              ORDER BY locked_until DESC LIMIT 1",
        )
        .bind(door.as_str())
        .bind(door.account_kind())
        .bind(account)
        .bind(ip)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(|(key_kind, key_value, secs)| LockHit {
            bucket: bucket_label(door, &key_kind, &key_value),
            key_kind,
            seconds: secs.max(1) as u64,
        }))
    }

    /// Count one failed attempt at `door`, and return every lock this attempt just tripped — the
    /// ONE moment an audit line is due. Both arms are spent on the same call, from one transaction,
    /// so an attempt is either counted on both keys or on neither.
    pub async fn record_failure(
        &self,
        door: Door,
        account: &str,
        ip: &str,
    ) -> sqlx::Result<Vec<Lockout>> {
        let mut tx = self.pool.begin().await?;
        let mut locks = Vec::new();

        for (key_kind, key_value) in [(door.account_kind(), account), ("ip", ip)] {
            let attempts = bump_attempts(&mut tx, door, key_kind, key_value).await?;
            if attempts >= MAX_FAILURES {
                if let Some(lock) = try_lock(&mut tx, door, key_kind, key_value, attempts).await? {
                    locks.push(lock);
                }
            }
        }

        tx.commit().await?;
        prune_opportunistically(&self.pool).await;
        Ok(locks)
    }

    /// A successful attempt clears the ACCOUNT arm's history (failures AND offence count, so a
    /// customer who mistyped twice and then got in starts from zero).
    pub async fn clear_account(&self, door: Door, account: &str) -> sqlx::Result<()> {
        clear_key(&self.pool, door, door.account_kind(), account).await
    }

    /// Clear both arms — what a successful sign-in or a completed reset does for its own door.
    pub async fn clear_both(&self, door: Door, account: &str, ip: &str) -> sqlx::Result<()> {
        clear_key(&self.pool, door, door.account_kind(), account).await?;
        clear_key(&self.pool, door, "ip", ip).await
    }
}

/// Add one failure to a key's counter and return the attempt count inside the current window.
///
/// The window is the row's own `window_started_at`: once it is older than [`WINDOW_SECS`] the count
/// restarts at 1, which is what makes the allowance genuinely fresh after a quiet spell or after a
/// lock (taking a lock resets the row — see [`try_lock`]).
async fn bump_attempts(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    door: Door,
    key_kind: &str,
    key_value: &str,
) -> sqlx::Result<i64> {
    let attempts: i32 = sqlx::query_scalar(
        "INSERT INTO login_attempts (door, key_kind, key_value, attempts, window_started_at, \
                                      last_attempt_at) \
         VALUES ($1, $2, $3, 1, now(), now()) \
         ON CONFLICT (door, key_kind, key_value) DO UPDATE SET \
             attempts = CASE \
                 WHEN login_attempts.window_started_at \
                      <= now() - make_interval(secs => $4::double precision) \
                 THEN 1 ELSE login_attempts.attempts + 1 END, \
             window_started_at = CASE \
                 WHEN login_attempts.window_started_at \
                      <= now() - make_interval(secs => $4::double precision) \
                 THEN now() ELSE login_attempts.window_started_at END, \
             last_attempt_at = now() \
         RETURNING attempts",
    )
    .bind(door.as_str())
    .bind(key_kind)
    .bind(key_value)
    .bind(WINDOW_SECS as f64)
    .fetch_one(&mut **tx)
    .await?;

    Ok(attempts as i64)
}

/// Lock one key if this attempt spent its allowance. `None` when a live lock already exists — a
/// lock is a DEADLINE, never extended by hammering, so one lock per burst.
async fn try_lock(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    door: Door,
    key_kind: &str,
    key_value: &str,
    failures: i64,
) -> sqlx::Result<Option<Lockout>> {
    let already: Option<i64> = sqlx::query_scalar(
        "SELECT 1::bigint FROM login_lockouts \
          WHERE door = $1 AND key_kind = $2 AND key_value = $3 AND locked_until > now() LIMIT 1",
    )
    .bind(door.as_str())
    .bind(key_kind)
    .bind(key_value)
    .fetch_optional(&mut **tx)
    .await?;
    if already.is_some() {
        return Ok(None);
    }

    // Backoff rung = how many locks this key has already taken in the last 24 h: 15, 30, 60, 120,
    // 240 min. A key that stays quiet for a day has no prior locks left in the window, so it starts
    // from a first offence again — that is the decay.
    let prior: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM login_lockouts \
          WHERE door = $1 AND key_kind = $2 AND key_value = $3 \
            AND locked_at > now() - make_interval(hours => $4::double precision)",
    )
    .bind(door.as_str())
    .bind(key_kind)
    .bind(key_value)
    .bind(OFFENCE_DECAY_HOURS as f64)
    .fetch_one(&mut **tx)
    .await?;

    let offence = ((prior as u32) + 1).min(BACKOFF_RUNGS);
    let lock_secs = lock_seconds(offence);
    let level = offence.saturating_sub(1) as i32;

    sqlx::query(
        "INSERT INTO login_lockouts \
             (door, key_kind, key_value, locked_until, failures, lock_seconds, level) \
         VALUES ($1, $2, $3, now() + make_interval(secs => $4::double precision), $5, $6, $7)",
    )
    .bind(door.as_str())
    .bind(key_kind)
    .bind(key_value)
    .bind(lock_secs as f64)
    .bind(failures as i32)
    .bind(lock_secs as i32)
    .bind(level)
    .execute(&mut **tx)
    .await?;

    // The failures that PAID for this lock are spent. Restarting the window here is what makes the
    // post-lock allowance fresh instead of instantly re-tripping on the first new failure.
    sqlx::query(
        "UPDATE login_attempts SET attempts = 0, window_started_at = now() \
          WHERE door = $1 AND key_kind = $2 AND key_value = $3",
    )
    .bind(door.as_str())
    .bind(key_kind)
    .bind(key_value)
    .execute(&mut **tx)
    .await?;

    Ok(Some(Lockout {
        failures,
        offence,
        lock_secs,
        bucket: bucket_label(door, key_kind, key_value),
    }))
}

/// Forget one bucket: its live lock rows and its counter row. Scoped to exactly `(door, kind,
/// value)` — clearing one account can never touch another account's count, and a shared address
/// bucket is cleared as a whole (that is what "the address is not failing any more" means).
async fn clear_key(pool: &PgPool, door: Door, key_kind: &str, key_value: &str) -> sqlx::Result<()> {
    sqlx::query(
        "DELETE FROM login_lockouts \
          WHERE door = $1 AND key_kind = $2 AND key_value = $3",
    )
    .bind(door.as_str())
    .bind(key_kind)
    .bind(key_value)
    .execute(pool)
    .await?;

    sqlx::query(
        "DELETE FROM login_attempts \
          WHERE door = $1 AND key_kind = $2 AND key_value = $3",
    )
    .bind(door.as_str())
    .bind(key_kind)
    .bind(key_value)
    .execute(pool)
    .await?;

    Ok(())
}

/// Delete counter and lock rows older than the retention window — at most once every
/// [`PRUNE_INTERVAL_SECS`] per process, so the limiter's hot path is not a table sweep. A lock is
/// never longer than 4 h, so a 24 h-old lock row is always finished.
async fn prune_opportunistically(pool: &PgPool) {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST_PRUNE: AtomicI64 = AtomicI64::new(0);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let last = LAST_PRUNE.load(Ordering::Relaxed);
    if now.saturating_sub(last) < PRUNE_INTERVAL_SECS
        || LAST_PRUNE
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return;
    }

    for sql in [
        "DELETE FROM login_attempts \
          WHERE last_attempt_at < now() - make_interval(hours => $1::double precision)",
        "DELETE FROM login_lockouts \
          WHERE locked_at < now() - make_interval(hours => $1::double precision)",
    ] {
        if let Err(e) = sqlx::query(sql)
            .bind(ATTEMPT_RETENTION_HOURS as f64)
            .execute(pool)
            .await
        {
            tracing::warn!(error = %e, "login_throttle prune failed (harmless; retried later)");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backoff_doubles_per_offence_and_caps_at_four_hours() {
        for (offence, want) in [
            (1u32, 900i64),
            (2, 1800),
            (3, 3600),
            (4, 7200),
            (5, 14400),
            // A sixth offence inside 24 h stays on the ceiling instead of running past it.
            (6, MAX_LOCKOUT_SECS),
        ] {
            assert_eq!(
                lock_seconds(offence),
                want.min(MAX_LOCKOUT_SECS),
                "offence {offence}"
            );
        }
        assert_eq!(lock_seconds(1), BASE_LOCKOUT_SECS);
    }

    #[test]
    fn the_account_digest_is_a_hash_not_the_address_and_ignores_case_and_padding() {
        let a = account_digest("  Customer@Example.COM ");
        let b = account_digest("customer@example.com");
        assert_eq!(a, b);
        assert!(!a.contains('@'), "digest must not carry the address: {a}");
        assert_eq!(a.len(), 64);
        assert_ne!(a, account_digest("other@example.com"));
    }

    #[test]
    fn every_door_has_its_own_bucket() {
        let email = "customer@example.com";
        let digest = account_digest(email);
        assert_ne!(
            bucket_label(Door::Login, Door::Login.account_kind(), &digest),
            bucket_label(Door::Forgot, Door::Forgot.account_kind(), &digest)
        );
        assert_eq!(Door::Login.account_kind(), "acct");
        assert_eq!(Door::Forgot.account_kind(), "acct");
        assert_eq!(Door::Reset.account_kind(), "token");
        assert_eq!(Door::Login.as_str(), "login");
        assert_eq!(Door::Forgot.as_str(), "forgot");
        assert_eq!(Door::Reset.as_str(), "reset");
    }

    #[test]
    fn a_reset_token_is_counted_by_digest_never_in_clear() {
        let a = token_digest("token-a");
        assert_ne!(a, token_digest("token-b"));
        assert!(!a.contains("token-a"));
        assert_eq!(
            bucket_label(Door::Reset, "token", &a),
            format!("reset:token:{a}")
        );
    }

    #[test]
    fn the_audit_subject_masks_the_local_part_and_keeps_the_domain() {
        assert_eq!(masked_email("David@Example.com"), "d***@example.com");
        assert_eq!(masked_email("not-an-address"), "***");
    }

    #[test]
    fn the_refusal_sentence_is_the_fleet_sentence() {
        assert_eq!(
            refusal_sentence(1),
            "Too many attempts. Try again in 1 minutes, or reset your password."
        );
        assert_eq!(
            refusal_sentence(15),
            "Too many attempts. Try again in 15 minutes, or reset your password."
        );
    }

    #[test]
    fn the_identity_prefers_the_header_nginx_sets() {
        let mut h = axum::http::HeaderMap::new();
        assert_eq!(client_identity(&h), "unknown");
        h.insert("x-forwarded-for", "9.9.9.9, 8.8.8.8".parse().unwrap());
        assert_eq!(client_identity(&h), "8.8.8.8");
        h.insert("cf-connecting-ip", "7.7.7.7".parse().unwrap());
        assert_eq!(client_identity(&h), "7.7.7.7");
        h.insert("x-real-ip", "6.6.6.6".parse().unwrap());
        assert_eq!(client_identity(&h), "6.6.6.6");
    }

    /// The durability this module now depends on lives in a migration: if the file (or one of its
    /// tables) goes missing, the throttle would start writing to tables that do not exist and every
    /// sign-in would 500. Fail the test run instead of the deploy.
    #[test]
    fn a_migration_creates_the_durable_counter_tables() {
        let dir = std::path::Path::new("migrations");
        let mut found = (false, false);
        let mut seen = 0usize;
        for entry in std::fs::read_dir(dir).expect("migrations/ must be readable") {
            let path = entry.expect("readable dir entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("sql") {
                continue;
            }
            seen += 1;
            let Ok(sql) = std::fs::read_to_string(&path) else {
                continue;
            };
            if sql.contains("CREATE TABLE IF NOT EXISTS login_attempts") {
                found.0 = true;
            }
            if sql.contains("CREATE TABLE IF NOT EXISTS login_lockouts") {
                found.1 = true;
            }
        }
        assert!(
            seen > 100,
            "migrations/ looks unreadable: only {seen} files"
        );
        assert!(
            found.0 && found.1,
            "no migration creates both login_attempts and login_lockouts: {found:?}"
        );
    }
}
