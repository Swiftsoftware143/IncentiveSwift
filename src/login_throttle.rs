//! In-app sign-in lockout, per ACCOUNT and per IP (fleet standard, kanban t_d23c3605).
//!
//! ## What this replaces, measured on this app
//!
//! `src/login_throttle.rs` used to count failures under ONE key — the client address — with
//! `MAX_FAILURES = 30`. Measured before this change: seven consecutive wrong passwords were
//! answered `401` each, nothing fired at five, and the counter never learned the ACCOUNT, so a
//! guesser who rotated addresses could work a single address for ever, and an office/NAT shared
//! one bucket sized for thirty. nginx's `login_guard` (frontends commit `679c1fd`) stops a burst
//! at the edge; it is a per-IP flood control measured in seconds, NOT an account lockout, and it
//! cannot see the email. This module is the in-app half: it counts failures per account AND per
//! address, holds both under a temporary lock, and escalates on repeat offences.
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
//!    (`check` is read-only apart from pruning an expired bucket).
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

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

/// Failed attempts allowed per key inside [`WINDOW`] before the key is locked.
pub const MAX_FAILURES: u32 = 5;
/// The rolling window the failures are counted in.
pub const WINDOW: Duration = Duration::from_secs(15 * 60);
/// First-offence lock. Repeat offences double it (see [`lock_seconds`]).
pub const BASE_LOCKOUT: Duration = Duration::from_secs(15 * 60);
/// Ceiling for the backoff.
pub const MAX_LOCKOUT: Duration = Duration::from_secs(4 * 60 * 60);
/// How long a key must stay quiet before its offence count is forgotten.
pub const OFFENCE_DECAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Bound on the bucket table. Every bucket is keyed by a caller-supplied value, so an unbounded
/// map would be a memory-exhaustion vector of its own; past this size new callers share one
/// bucket instead of growing the map.
const MAX_ENTRIES: usize = 20_000;
/// Bucket shared by every caller once the table is at capacity.
const OVERFLOW_BUCKET: &str = "__overflow__";

/// The refusal sentence, formatted with the minutes still to wait.
///
/// ONE sentence for the whole fleet (kanban t_3c249820): callers, the served pages and every
/// app's tests read the same words, so "was I locked out or did I mistype?" has one answer.
pub fn refusal_sentence(minutes: u64) -> String {
    format!("Too many attempts. Try again in {minutes} minutes, or reset your password.")
}

/// What a lock did, for the audit line. Returned by [`LoginThrottle::record_failure`] exactly
/// once per lock — on the failure that spent the allowance, never again while it is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lockout {
    /// Failures counted in the window that produced the lock.
    pub failures: u32,
    /// Which offence this is (1 = first); drives [`lock_seconds`].
    pub offence: u32,
    /// How long the key is paused, in seconds.
    pub lock_secs: u64,
}

#[derive(Debug, Default, Clone, Copy)]
struct Entry {
    failures: u32,
    window_start: Option<Instant>,
    blocked_until: Option<Instant>,
    last_failure: Option<Instant>,
    offences: u32,
}

impl Entry {
    /// Whether this bucket still says something at `now` (used to prune dead buckets).
    fn live(&self, now: Instant) -> bool {
        if matches!(self.blocked_until, Some(until) if until > now) {
            return true;
        }
        if matches!(self.window_start, Some(start) if now.duration_since(start) < WINDOW) {
            return true;
        }
        // A spent offence count is kept ONLY for the backoff memory and only while it can still
        // escalate; after the decay it is worthless and the bucket goes.
        self.offences > 0
            && matches!(self.last_failure, Some(last) if now.duration_since(last) < OFFENCE_DECAY)
    }

    /// Seconds this bucket still has to wait, or `None` when the attempt may proceed.
    fn wait_for(&self, now: Instant) -> Option<u64> {
        match self.blocked_until {
            Some(until) if until > now => Some((until - now).as_secs().max(1)),
            _ => None,
        }
    }
}

/// The counter itself. `Clone` is cheap (the table is behind one `Arc`), so it lives in
/// `AppState` like every other shared handle.
#[derive(Clone)]
pub struct LoginThrottle {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
}

impl Default for LoginThrottle {
    fn default() -> Self {
        Self::new()
    }
}

impl LoginThrottle {
    pub fn new() -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Take the table lock, recovering from poisoning instead of panicking: this runs on every
    /// sign-in, so a panic elsewhere in the process must not become a permanent 500.
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `Ok(())` when this attempt may proceed; `Err(seconds)` when the key is locked.
    ///
    /// Read-only apart from dropping an expired bucket, so a blocked caller cannot extend its
    /// own lock by hammering the route, and a refusal is never counted as a failure.
    pub fn check(&self, key: &str) -> Result<(), u64> {
        self.check_at(key, Instant::now())
    }

    fn check_at(&self, key: &str, now: Instant) -> Result<(), u64> {
        let mut entries = self.lock();
        if let Some(entry) = entries.get(key) {
            if let Some(wait) = entry.wait_for(now) {
                return Err(wait);
            }
            if !entry.live(now) {
                entries.remove(key);
            }
        }
        Ok(())
    }

    /// Count one failed attempt. Returns `Some(Lockout)` on the failure that spends the
    /// allowance — the ONE moment an audit line is due — and `None` otherwise.
    pub fn record_failure(&self, key: &str) -> Option<Lockout> {
        self.record_failure_at(key, Instant::now())
    }

    fn record_failure_at(&self, key: &str, now: Instant) -> Option<Lockout> {
        let mut entries = self.lock();
        if entries.len() >= MAX_ENTRIES && !entries.contains_key(key) {
            entries.retain(|_, e| e.live(now));
            if entries.len() >= MAX_ENTRIES {
                // Still full of live buckets: share one instead of growing the map.
                let entry = entries.entry(OVERFLOW_BUCKET.to_string()).or_default();
                return bump(entry, now);
            }
        }
        let entry = entries.entry(key.to_string()).or_default();
        bump(entry, now)
    }

    /// A successful attempt clears the key's history — failures AND offence count, so a customer
    /// who mistyped five times and then got in starts from zero.
    pub fn clear(&self, key: &str) {
        self.lock().remove(key);
    }
}

/// Add one failure to a bucket, starting a fresh window when the old one has elapsed and locking
/// the key once the allowance is spent.
fn bump(entry: &mut Entry, now: Instant) -> Option<Lockout> {
    // The offence count only survives while the key keeps failing: 24 h of quiet forgets it.
    if matches!(entry.last_failure, Some(last) if now.duration_since(last) >= OFFENCE_DECAY) {
        entry.offences = 0;
    }
    let window_spent = match entry.window_start {
        Some(start) => now.duration_since(start) >= WINDOW,
        None => true,
    };
    if window_spent {
        entry.failures = 1;
        entry.window_start = Some(now);
    } else {
        entry.failures = entry.failures.saturating_add(1);
    }
    entry.last_failure = Some(now);

    if window_spent || entry.failures < MAX_FAILURES {
        return None;
    }

    entry.offences = entry.offences.saturating_add(1);
    let lock_secs = lock_seconds(entry.offences);
    entry.blocked_until = Some(now + Duration::from_secs(lock_secs));
    Some(Lockout {
        failures: entry.failures,
        offence: entry.offences,
        lock_secs,
    })
}

/// The backoff table: 15 min, 30, 60, 120, capped at 4 h, per key and per offence.
pub fn lock_seconds(offence: u32) -> u64 {
    let doublings = offence.saturating_sub(1).min(4);
    let secs = BASE_LOCKOUT.as_secs().saturating_mul(1u64 << doublings);
    secs.min(MAX_LOCKOUT.as_secs())
}

/// Bucket name for an ACCOUNT, per door (`login`, `forgot`, `reset`). Hashing at this seam means
/// the in-memory table never holds a customer's address in clear.
pub fn account_key(door: &str, email: &str) -> String {
    let normalized = crate::security::email_addr::lookup_key(email);
    let digest = Sha256::digest(normalized.as_bytes());
    format!("{door}:acct:{}", hex::encode(digest))
}

/// Bucket name for the reset door's account-scoped arm: a reset token selects exactly one
/// account, so its digest is the account identity available before the row is read.
pub fn reset_token_key(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    format!("reset:token:{}", hex::encode(digest))
}

/// Bucket name for a CLIENT ADDRESS, per door.
pub fn ip_key(door: &str, identity: &str) -> String {
    format!("{door}:ip:{identity}")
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
pub fn client_identity(headers: &axum::http::HeaderMap) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Spend the allowance on `key`, returning the lockout the last failure produced.
    fn spend(t: &LoginThrottle, key: &str, at: Instant) -> Lockout {
        let mut lock = None;
        for _ in 0..MAX_FAILURES {
            assert!(t.check_at(key, at).is_ok());
            lock = t.record_failure_at(key, at);
        }
        lock.expect("the failure that spends the allowance must lock")
    }

    #[test]
    fn five_failures_lock_the_key_and_the_next_attempt_is_refused() {
        let t = LoginThrottle::new();
        let now = Instant::now();
        for _ in 0..(MAX_FAILURES - 1) {
            assert!(t.check_at("login:acct:x", now).is_ok());
            assert_eq!(t.record_failure_at("login:acct:x", now), None);
        }
        // The fifth failure is the lock.
        assert!(t.check_at("login:acct:x", now).is_ok());
        let lock = t
            .record_failure_at("login:acct:x", now)
            .expect("fifth failure must lock");
        assert_eq!(lock.failures, MAX_FAILURES);
        assert_eq!(lock.lock_secs, BASE_LOCKOUT.as_secs());
        // The sixth attempt is refused, and names the remaining wait.
        let wait = t
            .check_at("login:acct:x", now)
            .expect_err("locked key must refuse");
        assert!(wait > 0 && wait <= BASE_LOCKOUT.as_secs(), "wait={wait}");
        // Another key is untouched — the lock is per key, not global.
        assert!(t.check_at("login:acct:y", now).is_ok());
        assert!(t.check_at("login:ip:5.6.7.8", now).is_ok());
    }

    #[test]
    fn a_success_clears_failures_and_the_offence_count() {
        let t = LoginThrottle::new();
        let now = Instant::now();
        spend(&t, "login:acct:x", now);
        assert!(t.check_at("login:acct:x", now).is_err());
        t.clear("login:acct:x");
        assert!(t.check_at("login:acct:x", now).is_ok());
        // Clearing also forgets the offence: the next burst is a first offence again.
        let again = spend(&t, "login:acct:x", now);
        assert_eq!(again.offence, 1);
        assert_eq!(again.lock_secs, BASE_LOCKOUT.as_secs());
    }

    #[test]
    fn the_backoff_doubles_per_offence_and_caps_at_four_hours() {
        let t = LoginThrottle::new();
        let mut now = Instant::now();
        let mut expected = vec![900u64, 1800, 3600, 7200, 14400, 14400];
        for (i, want) in expected.drain(..).enumerate() {
            let lock = spend(&t, "login:ip:1.2.3.4", now);
            assert_eq!(lock.offence as usize, i + 1, "offence count");
            assert_eq!(lock.lock_secs, want, "offence {} lock", i + 1);
            // Walk past the lock AND the window so the next burst starts clean.
            now += Duration::from_secs(lock.lock_secs) + WINDOW + Duration::from_secs(1);
        }
    }

    #[test]
    fn the_offence_counter_decays_after_a_quiet_day() {
        let t = LoginThrottle::new();
        let mut now = Instant::now();
        let first = spend(&t, "login:acct:x", now);
        assert_eq!(first.offence, 1);
        // Second offence escalates...
        now += Duration::from_secs(BASE_LOCKOUT.as_secs()) + WINDOW + Duration::from_secs(1);
        assert_eq!(spend(&t, "login:acct:x", now).offence, 2);
        // ...and 24 h of quiet later the key starts from a first offence again.
        now += OFFENCE_DECAY + Duration::from_secs(1);
        let after_quiet = spend(&t, "login:acct:x", now);
        assert_eq!(after_quiet.offence, 1);
        assert_eq!(after_quiet.lock_secs, BASE_LOCKOUT.as_secs());
    }

    #[test]
    fn hammering_a_locked_key_does_not_extend_it_or_count_new_failures() {
        let t = LoginThrottle::new();
        let now = Instant::now();
        spend(&t, "login:ip:1.2.3.4", now);
        let first = t.check_at("login:ip:1.2.3.4", now).expect_err("locked");
        for _ in 0..50 {
            // A refusal must not record anything: no new failure, no longer lock.
            let _ = t.check_at("login:ip:1.2.3.4", now);
        }
        let after = t
            .check_at("login:ip:1.2.3.4", now)
            .expect_err("still locked");
        assert!(after <= first, "first={first} after={after}");
        // Once the lock expires the window is spent too, so the next failure is a fresh start.
        let later = now + Duration::from_secs(BASE_LOCKOUT.as_secs()) + Duration::from_secs(1);
        assert!(t.check_at("login:ip:1.2.3.4", later).is_ok());
        assert_eq!(t.record_failure_at("login:ip:1.2.3.4", later), None);
    }

    #[test]
    fn the_account_key_is_a_hash_not_the_address_and_ignores_case_and_padding() {
        let a = account_key("login", "  Customer@Example.COM ");
        let b = account_key("login", "customer@example.com");
        assert_eq!(a, b);
        assert!(!a.contains('@'), "key must not carry the address: {a}");
        assert_eq!(a.len(), "login:acct:".len() + 64);
        assert_ne!(a, account_key("login", "other@example.com"));
    }

    #[test]
    fn every_door_has_its_own_bucket() {
        let email = "customer@example.com";
        assert_ne!(account_key("login", email), account_key("forgot", email));
        assert_ne!(account_key("forgot", email), account_key("reset", email));
        assert_ne!(ip_key("login", "1.2.3.4"), ip_key("reset", "1.2.3.4"));
        assert_ne!(
            reset_token_key("token-a"),
            reset_token_key("token-b"),
            "a different reset token is a different account-scoped bucket"
        );
        assert!(!reset_token_key("token-a").contains("token-a"));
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
}
