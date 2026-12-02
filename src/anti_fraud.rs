//! Anti-fraud seam for the PUBLIC capture doors.
//!
//! WHY (David 2026-12-02, PerkZilla parity list): a viral contest's public doors — play submit,
//! earn verify, IQS submit, secret-code redeem — are anonymous by design. Before this module there
//! was NO per-IP limiter on any of them (the only `RateLimited` use was promo-code redemption) and
//! no disposable-inbox check at all, so one script could mint unlimited entries, points and prize
//! thresholds. Points are money here; this is the cheapest real control.
//!
//! WHAT THIS IS, HONESTLY
//!   * A per-IP, per-door sliding window held IN MEMORY (one container, so one window). A restart
//!     clears it — acceptable for abuse control, not for accounting.
//!   * A disposable-domain refusal for the capture address, so a throwaway inbox cannot farm a
//!     threshold prize. The list is deliberately short and obvious; it is data, not a guess.
//!   * NOT a CAPTCHA. A CAPTCHA needs a site key and a secret from the operator, and a captcha that
//!     is wired but never verified is worse than none — that is a separate module with credentials.
//!
//! FAIL-OPEN on purpose for the limiter's own errors (a poisoned clock must not stop a legitimate
//! entrant) but FAIL-CLOSED on the disposable-domain list, which is a pure lookup.

use crate::error::AppError;
use axum::http::HeaderMap;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Windows are per (door, ip). 30 requests a minute is generous for a human filling a form and
/// tight for a script.
const WINDOW: Duration = Duration::from_secs(60);
const MAX_PER_WINDOW: usize = 30;

static WINDOWS: Mutex<Option<HashMap<String, Vec<Instant>>>> = Mutex::new(None);

/// The client IP as the edge sees it. nginx sets X-Forwarded-For; the first hop is the client.
pub fn client_ip(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
        })
        .unwrap_or_else(|| "unknown".to_string())
}

/// Count one hit for (door, ip). Errors 429 once the window is full.
pub fn enforce_rate(door: &str, headers: &HeaderMap) -> Result<(), AppError> {
    let key = format!("{}|{}", door, client_ip(headers));
    let now = Instant::now();
    let mut guard = match WINDOWS.lock() {
        Ok(g) => g,
        Err(_) => return Ok(()), // poisoned lock: never block a real entrant on our own bug
    };
    let map = guard.get_or_insert_with(HashMap::new);
    let hits = map.entry(key).or_default();
    hits.retain(|t| now.duration_since(*t) < WINDOW);
    if hits.len() >= MAX_PER_WINDOW {
        return Err(AppError::RateLimited);
    }
    hits.push(now);
    // Keep the map from growing without bound on a busy day: drop empty buckets occasionally.
    if map.len() > 10_000 {
        map.retain(|_, v| !v.is_empty());
    }
    Ok(())
}

/// Domains that exist to be thrown away. A capture from one of these is not a person.
const DISPOSABLE_DOMAINS: &[&str] = &[
    "mailinator.com",
    "guerrillamail.com",
    "10minutemail.com",
    "tempmail.com",
    "temp-mail.org",
    "throwawaymail.com",
    "yopmail.com",
    "sharklasers.com",
    "getnada.com",
    "dispostable.com",
    "trashmail.com",
    "maildrop.cc",
    "mintemail.com",
    "fakeinbox.com",
    "spam4.me",
];

/// Refuse a capture address that provably cannot belong to a returning customer.
pub fn refuse_disposable(email: &str) -> Result<(), AppError> {
    let Some((_, domain)) = email.rsplit_once('@') else {
        return Ok(()); // not an address; the capture door's own validation decides that
    };
    let d = domain.trim().to_ascii_lowercase();
    if DISPOSABLE_DOMAINS
        .iter()
        .any(|bad| d == *bad || d.ends_with(&format!(".{bad}")))
    {
        return Err(AppError::BadRequest(
            "Please use an email address you actually read — throwaway inboxes cannot claim a prize."
                .to_string(),
        ));
    }
    Ok(())
}

/// The whole door check in one call: limit the caller, then judge the address.
pub fn guard_capture(door: &str, headers: &HeaderMap, email: Option<&str>) -> Result<(), AppError> {
    enforce_rate(door, headers)?;
    if let Some(e) = email {
        refuse_disposable(e)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposable_domains_are_refused_including_subdomains() {
        assert!(refuse_disposable("x@mailinator.com").is_err());
        assert!(refuse_disposable("x@inbox.mailinator.com").is_err());
        assert!(refuse_disposable("x@gmail.com").is_ok());
    }

    #[test]
    fn rate_limit_trips_after_the_window_budget() {
        let h = HeaderMap::new();
        for _ in 0..MAX_PER_WINDOW {
            assert!(enforce_rate("unit-test-door", &h).is_ok());
        }
        assert!(enforce_rate("unit-test-door", &h).is_err());
    }
}
