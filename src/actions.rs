//! The generic action -> reward engine (adopted gap 1/2/3, kanban t_570d3193).
//!
//! One action type enum covers the five adopted kinds — verified purchase, quiz completion, page
//! visit (signed redirect), webhook event, daily/streak — and every completion goes through the
//! SAME door, so a new kind is a row, never a new payment path.
//!
//! # What this module guarantees, and why the guarantor is the DATABASE
//!
//! * **Once and only once.** `campaign_action_completions` has UNIQUE(action_id,
//!   idempotency_key). The insert is `ON CONFLICT DO NOTHING`; when it writes nothing the caller
//!   gets 409. A retry cannot pay twice because there is no second row to pay against, and a
//!   check-then-write race cannot exist (the old earn door counted rows AFTER awarding, so two
//!   concurrent presses both passed the cap and paid).
//! * **The balance is derived.** Every award is an append-only `campaign_points_ledger` row
//!   guarded by UNIQUE(campaign_id, idempotency_key). The balance is then SET to
//!   `SUM(delta)` inside the SAME transaction — never incremented in place, so a lost update can
//!   only ever be a stale cache value, never lost points.
//! * **A coupon pool is finite.** A claim is ONE `UPDATE ... WHERE id = (SELECT ... FOR UPDATE
//!   SKIP LOCKED)` — two concurrent winners are handed two different rows, and when the pool is
//!   dry the claim is recorded as `pending_manual` (or the owner's fallback code) rather than a
//!   silent "delivered".
//! * **Abuse is judged before the money.** Velocity per hashed IP and per email domain, a
//!   duplicate-contact check and a same-subnet self-referral check all run BEFORE the ledger.
//!   A self-referral does not refuse the participant silently: it lands the completion in
//!   `pending_review` for the owner.
//!
//! The hashed IP is pseudonymised personal data (GDPR), so the raw address is never stored and
//! evidence rows are pruned after 90 days (`RETENTION_DAYS`).

use crate::error::AppError;
use crate::state::AppState;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;

/// The five adopted action types. Expanding the list is a deliberate migration + handler change,
/// never a free-text field: an unknown type is a 400, not a silently unpaid action.
pub const ACTION_TYPES: [&str; 5] = [
    "verified_purchase",
    "quiz_completion",
    "page_visit",
    "webhook_event",
    "daily_streak",
];

/// How long abuse evidence (including the hashed IP) is kept. GDPR: short and documented.
pub const RETENTION_DAYS: i64 = 90;

pub fn is_action_type(t: &str) -> bool {
    ACTION_TYPES.contains(&t)
}

/// Salted SHA-256 of the client address. The salt is the app's own secret, so a rainbow table on
/// the /24 space cannot reverse an address; only equality and counting are possible, which is all
/// the velocity check needs.
pub fn ip_hash(raw: Option<&str>) -> Option<String> {
    let raw = raw.map(str::trim).filter(|v| !v.is_empty())?;
    let salt = std::env::var("ABUSE_IP_SALT")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var("JWT_SECRET").ok())
        .unwrap_or_else(|| "incentiveswift-abuse".to_string());
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update(b"|");
    h.update(raw.as_bytes());
    Some(hex::encode(h.finalize()))
}

pub fn email_domain(email: Option<&str>) -> Option<String> {
    let e = email.map(str::trim).filter(|v| !v.is_empty())?;
    e.rsplit_once('@').map(|(_, d)| d.to_lowercase())
}

/// IPv4 /24 or IPv6 /64 equality. A shared office address is not proof of a double identity, so a
/// same-subnet referral is REVIEWED, never auto-refused (the card's rule).
pub fn same_subnet(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if a.is_empty() || b.is_empty() || a == b {
        return a == b;
    }
    if let (Ok(ia), Ok(ib)) = (a.parse::<std::net::IpAddr>(), b.parse::<std::net::IpAddr>()) {
        return match (ia, ib) {
            (std::net::IpAddr::V4(x), std::net::IpAddr::V4(y)) => {
                let ox = x.octets();
                let oy = y.octets();
                ox[0] == oy[0] && ox[1] == oy[1] && ox[2] == oy[2]
            }
            (std::net::IpAddr::V6(x), std::net::IpAddr::V6(y)) => {
                let ox = x.segments();
                let oy = y.segments();
                ox[..4] == oy[..4]
            }
            _ => false,
        };
    }
    false
}

pub struct CompleteInput<'a> {
    pub campaign_id: Uuid,
    pub action_id: Uuid,
    pub contact_id: Uuid,
    /// Supplied by a replayable door (kiosk queue, webhook retry). For a once-per-participant
    /// action the engine derives `once:<action>:<contact>` so even an omitted key cannot pay twice.
    pub idempotency_key: Option<&'a str>,
    pub raw_ip: Option<&'a str>,
    pub email: Option<&'a str>,
    pub evidence: Value,
}

#[derive(Debug, Clone)]
pub struct Claimed {
    pub tier: String,
    pub reward: String,
    pub status: String,
    pub code: Option<String>,
}

/// A points tier that names a bank reward (kanban t_5a2a252f). Its claim row is written inside the
/// points transaction — the tier is paid once and only once — and the reward's own delivery is
/// issued through `rewards::delivery::issue` right after the commit, creating the ONE
/// `reward_deliveries` row the outbox worker drains (the same row a spin-wheel win creates).
struct BankClaim {
    claim_id: Uuid,
    reward_id: Uuid,
    /// Index into `CompleteOutcome::claimed`, so the winner's answer carries the real code.
    index: usize,
}

pub struct CompleteOutcome {
    pub status: &'static str,
    pub points_awarded: i32,
    pub balance: i32,
    pub claimed: Vec<Claimed>,
    pub reason: Option<String>,
}

impl CompleteOutcome {
    pub fn to_json(&self) -> Value {
        json!({
            "status": self.status,
            "points_awarded": self.points_awarded,
            "new_balance": self.balance,
            "rewards": self.claimed.iter().map(|c| json!({
                "tier": c.tier,
                "reward": c.reward,
                "status": c.status,
                "code": c.code,
            })).collect::<Vec<_>>(),
            "reason": self.reason,
        })
    }
}

/// One action row, read inside the action's own transaction (locked, see `complete`).
struct ActionRow {
    action_type: String,
    label: String,
    points: i32,
    cooldown_seconds: i32,
    max_completions: i32,
    is_active: bool,
}

fn limit(config: &Value, key: &str, default: i64) -> i64 {
    config
        .get("abuse")
        .and_then(|a| a.get(key))
        .and_then(Value::as_i64)
        .filter(|v| *v > 0)
        .unwrap_or(default)
}

/// Judge, then pay.
#[allow(unused_assignments)] // values are seeded then overwritten on every path
pub async fn complete(
    state: &AppState,
    input: CompleteInput<'_>,
) -> Result<CompleteOutcome, AppError> {
    // The campaign owns the abuse policy, the tenant, and the workspace whose reward bank a tier
    // that names a reward draws from.
    let campaign =
        sqlx::query("SELECT account_id, workspace_id, config FROM campaigns WHERE id = $1")
            .bind(input.campaign_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::NotFound("Campaign not found".to_string()))?;
    let account_id: Option<Uuid> = campaign.try_get("account_id").ok();
    let workspace_id: Option<Uuid> = campaign.try_get("workspace_id").ok();
    let config: Value = campaign.get("config");

    let ip_h = ip_hash(input.raw_ip);
    let domain = email_domain(input.email);

    // ── 3. ABUSE, BEFORE THE LEDGER ──────────────────────────────────────────────────────────
    prune_old_evidence(state).await;

    if let Some(ip) = ip_h.as_deref() {
        let per_hour = limit(&config, "ip_per_hour", 60);
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM campaign_action_completions
              WHERE campaign_id = $1 AND ip_hash = $2 AND created_at > now() - interval '1 hour'",
        )
        .bind(input.campaign_id)
        .bind(ip)
        .fetch_one(&state.db)
        .await
        .unwrap_or(0);
        if count >= per_hour {
            record_abuse(
                state,
                input.campaign_id,
                Some(input.contact_id),
                "ip_velocity",
                ip_h.as_deref(),
                domain.as_deref(),
                json!({"count": count, "limit": per_hour}),
            )
            .await;
            return Err(AppError::TooManyRequests(
                "Too many actions from this connection in the last hour. Please try again later."
                    .to_string(),
            ));
        }
    }

    if let Some(d) = domain.as_deref() {
        let per_hour = limit(&config, "domain_per_hour", 30);
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM campaign_action_completions
              WHERE campaign_id = $1 AND email_domain = $2 AND created_at > now() - interval '1 hour'",
        )
        .bind(input.campaign_id)
        .bind(d)
        .fetch_one(&state.db)
        .await
        .unwrap_or(0);
        if count >= per_hour {
            record_abuse(
                state,
                input.campaign_id,
                Some(input.contact_id),
                "domain_velocity",
                ip_h.as_deref(),
                domain.as_deref(),
                json!({"count": count, "limit": per_hour}),
            )
            .await;
            return Err(AppError::TooManyRequests(
                "Too many actions from this email domain in the last hour. Please try again later."
                    .to_string(),
            ));
        }
    }

    // Duplicate contact: the same address attached to more than one contact in this workspace is
    // an identity we cannot judge automatically — a human reviews it.
    let mut review_reason: Option<String> = None;
    if let Some(email) = input.email.map(str::trim).filter(|e| !e.is_empty()) {
        let dup: i64 = sqlx::query_scalar(
            "SELECT COUNT(DISTINCT c.id) FROM contacts c
               JOIN contact_tenants ct ON ct.contact_id = c.id
              WHERE lower(c.email) = lower($1) AND ct.account_id = $2",
        )
        .bind(email)
        .bind(account_id)
        .fetch_one(&state.db)
        .await
        .unwrap_or(0);
        if dup > 1 {
            review_reason = Some(format!(
                "the same email address belongs to {dup} contacts in this workspace"
            ));
        }
    }

    // Self-referral on the SAME IP / SUBNET: the friend arrived through this campaign's referral
    // link from the sharer's own network. Points wait for the owner instead of auto-approving.
    if review_reason.is_none() {
        if let Some(ip) = input.raw_ip.map(str::trim).filter(|v| !v.is_empty()) {
            let referrer_ip: Option<Option<String>> = sqlx::query_scalar(
                "SELECT signup_ip FROM campaign_referrals
                  WHERE campaign_id = $1 AND referee_contact_id = $2
                  ORDER BY created_at DESC LIMIT 1",
            )
            .bind(input.campaign_id)
            .bind(input.contact_id)
            .fetch_optional(&state.db)
            .await?;
            if let Some(Some(owner_ip)) = referrer_ip {
                if same_subnet(ip, &owner_ip) {
                    review_reason = Some(
                        "the friend completed from the same IP/subnet as the sharer".to_string(),
                    );
                }
            }
        }
    }

    // ── the completion + ledger, ONE transaction ────────────────────────────────────────────
    let key = match input
        .idempotency_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        Some(k) => k.to_string(),
        None => format!("once:{}:{}", input.action_id, input.contact_id),
    };

    let mut tx = state.db.begin().await?;

    // Lock the action row: two presses on ONE action serialize here, so `max_completions` is a
    // real ceiling and not a count that both readers saw before either wrote.
    let row = sqlx::query(
        "SELECT action_type, label, points, cooldown_seconds, max_completions, is_active
           FROM campaign_actions
          WHERE id = $1 AND campaign_id = $2
          FOR UPDATE",
    )
    .bind(input.action_id)
    .bind(input.campaign_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Action not found on this campaign".to_string()))?;
    let action = ActionRow {
        action_type: row.get("action_type"),
        label: row.get("label"),
        points: row.get("points"),
        cooldown_seconds: row.get("cooldown_seconds"),
        max_completions: row.get("max_completions"),
        is_active: row.get("is_active"),
    };
    if !action.is_active {
        return Err(AppError::BadRequest(
            "This action is switched off for this campaign.".to_string(),
        ));
    }
    if !is_action_type(&action.action_type) {
        return Err(AppError::BadRequest(format!(
            "Unknown action type: {}",
            action.action_type
        )));
    }

    let done: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM campaign_action_completions
          WHERE action_id = $1 AND contact_id = $2 AND status = 'awarded'",
    )
    .bind(input.action_id)
    .bind(input.contact_id)
    .fetch_one(&mut *tx)
    .await?;
    if done >= action.max_completions as i64 {
        tx.rollback().await.ok();
        return Err(AppError::Duplicate(
            "You have already completed this action.".to_string(),
        ));
    }

    if action.cooldown_seconds > 0 {
        let last: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
            "SELECT created_at FROM campaign_action_completions
              WHERE action_id = $1 AND contact_id = $2
              ORDER BY created_at DESC LIMIT 1",
        )
        .bind(input.action_id)
        .bind(input.contact_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(last) = last {
            let elapsed = (chrono::Utc::now() - last).num_seconds();
            if elapsed < action.cooldown_seconds as i64 {
                let wait = action.cooldown_seconds as i64 - elapsed;
                tx.rollback().await.ok();
                return Err(AppError::TooManyRequests(format!(
                    "This action can be repeated in {wait} seconds."
                )));
            }
        }
    }

    // THE GUARD. A second insert with the same key writes nothing and the request is refused.
    let completion_id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO campaign_action_completions
             (action_id, campaign_id, contact_id, idempotency_key, status, points, evidence,
              ip_hash, email_domain)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (action_id, idempotency_key) DO NOTHING
         RETURNING id",
    )
    .bind(input.action_id)
    .bind(input.campaign_id)
    .bind(input.contact_id)
    .bind(&key)
    .bind(if review_reason.is_some() {
        "pending_review"
    } else {
        "awarded"
    })
    .bind(action.points)
    .bind(&input.evidence)
    .bind(ip_h.as_deref())
    .bind(domain.as_deref())
    .fetch_optional(&mut *tx)
    .await?;
    let Some(completion_id) = completion_id else {
        tx.rollback().await.ok();
        return Err(AppError::Duplicate(
            "This action was already recorded. Nothing was paid twice.".to_string(),
        ));
    };

    let Some(reason) = review_reason else {
        // ── the points ledger (append-only, idempotent) ──────────────────────────────────────
        let ledger_id: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO campaign_points_ledger
                 (campaign_id, contact_id, action_id, delta, source, idempotency_key, detail)
             VALUES ($1, $2, $3, $4, 'action', $5, $6)
             ON CONFLICT (campaign_id, idempotency_key) DO NOTHING
             RETURNING id",
        )
        .bind(input.campaign_id)
        .bind(input.contact_id)
        .bind(input.action_id)
        .bind(action.points)
        .bind(&key)
        .bind(format!("{} action completed", action.label))
        .fetch_optional(&mut *tx)
        .await?;
        if ledger_id.is_none() {
            tx.rollback().await.ok();
            return Err(AppError::Duplicate(
                "These points were already awarded. Nothing was paid twice.".to_string(),
            ));
        }

        // Balance DERIVED from the ledger — never incremented in place.
        let derived: i32 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(delta), 0)::int FROM campaign_points_ledger
              WHERE campaign_id = $1 AND contact_id = $2",
        )
        .bind(input.campaign_id)
        .bind(input.contact_id)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO campaign_points_balance
                 (campaign_id, contact_id, points_balance, lifetime_points)
             VALUES ($1, $2, $3, GREATEST($4, 0))
             ON CONFLICT (campaign_id, contact_id) DO UPDATE SET
                 points_balance = EXCLUDED.points_balance,
                 lifetime_points = campaign_points_balance.lifetime_points + GREATEST($4, 0),
                 updated_at = now()",
        )
        .bind(input.campaign_id)
        .bind(input.contact_id)
        .bind(derived)
        .bind(action.points)
        .execute(&mut *tx)
        .await?;

        // ── 2. tiers unlocked by this balance ───────────────────────────────────────────────
        let tiers = sqlx::query(
            "SELECT t.id, t.name, t.reward_label, t.delivery, t.fallback_code, t.reward_id
               FROM campaign_reward_tiers t
              WHERE t.campaign_id = $1 AND t.is_active AND t.threshold_points <= $2
                AND NOT EXISTS (
                    SELECT 1 FROM reward_claims rc
                     WHERE rc.tier_id = t.id AND rc.contact_id = $3)
              ORDER BY t.threshold_points ASC",
        )
        .bind(input.campaign_id)
        .bind(derived)
        .bind(input.contact_id)
        .fetch_all(&mut *tx)
        .await?;

        let mut claimed: Vec<Claimed> = Vec::new();
        let mut bank_claims: Vec<BankClaim> = Vec::new();
        for t in tiers {
            let tier_id: Uuid = t.get("id");
            let tier_name: String = t.get("name");
            let reward: String = t.get("reward_label");
            let delivery: String = t.get("delivery");
            let fallback: Option<String> = t.get("fallback_code");
            let reward_id: Option<Uuid> = t.get("reward_id");

            let mut code: Option<String> = None;
            let mut status = "pending_manual".to_string();

            if let Some(reward_id) = reward_id {
                // A tier that NAMES a bank reward is paid by that reward's own delivery
                // (kanban t_5a2a252f) — the delivery config lives on the reward, never here. The
                // claim row goes in with this transaction (so the tier is still paid once); the
                // outbox job is issued after the commit, below.
                let claim_id: Option<Uuid> = sqlx::query_scalar(
                    "INSERT INTO reward_claims
                         (tier_id, campaign_id, contact_id, status, code, note)
                     VALUES ($1, $2, $3, 'pending_manual', NULL, $4)
                     ON CONFLICT (tier_id, contact_id) DO NOTHING
                     RETURNING id",
                )
                .bind(tier_id)
                .bind(input.campaign_id)
                .bind(input.contact_id)
                .bind("reward bank - delivery queued")
                .fetch_optional(&mut *tx)
                .await?;
                if let Some(claim_id) = claim_id {
                    bank_claims.push(BankClaim {
                        claim_id,
                        reward_id,
                        index: claimed.len(),
                    });
                }
            } else if delivery == "coupon_pool" {
                // ONE atomic pop: the sub-select locks a free row and skips rows another claim
                // holds — two concurrent winners can never receive the same code.
                let popped: Option<(Uuid, String)> = sqlx::query_as(
                    "UPDATE reward_coupon_pool SET claimed_by = $1, claimed_at = now()
                      WHERE id = (
                          SELECT id FROM reward_coupon_pool
                           WHERE tier_id = $2 AND claimed_by IS NULL
                           ORDER BY created_at, id
                           FOR UPDATE SKIP LOCKED
                           LIMIT 1)
                      RETURNING id, code",
                )
                .bind(input.contact_id)
                .bind(tier_id)
                .fetch_optional(&mut *tx)
                .await?;
                match popped {
                    Some((coupon_id, c)) => {
                        code = Some(c);
                        status = "delivered".to_string();
                        let _ = sqlx::query(
                            "INSERT INTO reward_claims
                                 (tier_id, campaign_id, contact_id, coupon_id, status, code, note)
                             VALUES ($1, $2, $3, $4, 'delivered', $5, '')
                             ON CONFLICT (tier_id, contact_id) DO NOTHING",
                        )
                        .bind(tier_id)
                        .bind(input.campaign_id)
                        .bind(input.contact_id)
                        .bind(coupon_id)
                        .bind(code.as_deref())
                        .execute(&mut *tx)
                        .await;
                    }
                    None => {
                        // NEVER a silent "delivered" on an empty pool.
                        code = fallback.clone();
                        status = if fallback.is_some() {
                            "delivered".to_string()
                        } else {
                            "pending_manual".to_string()
                        };
                        let note = if fallback.is_some() {
                            "coupon pool empty - owner fallback code issued"
                        } else {
                            "coupon pool empty - needs manual fulfilment"
                        };
                        let _ = sqlx::query(
                            "INSERT INTO reward_claims
                                 (tier_id, campaign_id, contact_id, status, code, note)
                             VALUES ($1, $2, $3, $4, $5, $6)
                             ON CONFLICT (tier_id, contact_id) DO NOTHING",
                        )
                        .bind(tier_id)
                        .bind(input.campaign_id)
                        .bind(input.contact_id)
                        .bind(&status)
                        .bind(code.as_deref())
                        .bind(note)
                        .execute(&mut *tx)
                        .await;
                    }
                }
            } else {
                code = fallback.clone();
                status = if delivery == "static_code" && fallback.is_some() {
                    "delivered".to_string()
                } else {
                    "pending_manual".to_string()
                };
                let _ = sqlx::query(
                    "INSERT INTO reward_claims
                         (tier_id, campaign_id, contact_id, status, code, note)
                     VALUES ($1, $2, $3, $4, $5, $6)
                     ON CONFLICT (tier_id, contact_id) DO NOTHING",
                )
                .bind(tier_id)
                .bind(input.campaign_id)
                .bind(input.contact_id)
                .bind(&status)
                .bind(code.as_deref())
                .bind("tier reached - fulfilment follows")
                .execute(&mut *tx)
                .await;
            }

            claimed.push(Claimed {
                tier: tier_name,
                reward,
                status,
                code,
            });
        }

        // Evidence the velocity counter reads on the next press.
        let _ = sqlx::query(
            "INSERT INTO campaign_abuse_events
                 (campaign_id, contact_id, kind, ip_hash, email_domain, detail)
             VALUES ($1, $2, 'completion', $3, $4, $5)",
        )
        .bind(input.campaign_id)
        .bind(input.contact_id)
        .bind(ip_h.as_deref())
        .bind(domain.as_deref())
        .bind(json!({"completion_id": completion_id, "action_type": action.action_type}))
        .execute(&mut *tx)
        .await;

        tx.commit().await?;

        // ── 3. reward-bank tiers: the reward's OWN delivery (kanban t_5a2a252f) ───────────────
        // Issued after the commit so a provider call or a slow mail dial can never hold the points
        // transaction's locks. `issue` writes the ONE `reward_deliveries` row the outbox worker
        // drains — the same row a spin-wheel win creates — and the claim row written above already
        // guarantees the tier is paid once, whatever the concurrency.
        for bc in bank_claims {
            let issued = match (account_id, workspace_id) {
                (Some(tenant_id), Some(ws_id)) => {
                    crate::rewards::delivery::issue(
                        state,
                        tenant_id,
                        ws_id,
                        bc.reward_id,
                        Some(input.campaign_id),
                        Some(input.contact_id),
                        None,
                    )
                    .await
                }
                _ => Err(AppError::BadRequest(
                    "This campaign has no owning account/workspace to draw its reward bank from."
                        .to_string(),
                )),
            };
            match issued {
                Ok(v) => {
                    let bank_status = v.get("status").and_then(Value::as_str).unwrap_or("");
                    let code = v.get("code").and_then(Value::as_str).map(str::to_string);
                    let (claim_status, note) = match bank_status {
                        "sent" => (
                            "delivered",
                            format!("reward bank - delivered by {}", claimed[bc.index].reward),
                        ),
                        "awaiting_approval" => (
                            "pending_manual",
                            "reward bank - waiting for the owner's approval".to_string(),
                        ),
                        "out_of_stock" => (
                            "pending_manual",
                            "reward bank - out of stock; the owner has been told".to_string(),
                        ),
                        "failed" => (
                            "failed",
                            "reward bank - delivery failed; see the Reward Bank deliveries"
                                .to_string(),
                        ),
                        // One Hotel Savings Card per email address per 12 months (t_f1196d2c):
                        // refused by `rewards::limits` — no card issued, owner told why.
                        "already_received" => (
                            "pending_manual",
                            "reward bank - already received a hotel savings card in the last 12 months; not sent"
                                .to_string(),
                        ),
                        other => (
                            "pending_manual",
                            format!("reward bank - delivery {other}, retried automatically"),
                        ),
                    };
                    claimed[bc.index].status = claim_status.to_string();
                    claimed[bc.index].code = code.clone();
                    let _ = sqlx::query(
                        "UPDATE reward_claims SET status = $2, code = $3, note = $4 WHERE id = $1",
                    )
                    .bind(bc.claim_id)
                    .bind(claim_status)
                    .bind(code.as_deref())
                    .bind(&note)
                    .execute(&state.db)
                    .await;
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        tier_claim = %bc.claim_id,
                        "reward bank: a tier's reward could not be issued"
                    );
                    let _ = sqlx::query("UPDATE reward_claims SET note = $2 WHERE id = $1")
                        .bind(bc.claim_id)
                        .bind("reward bank - could not be issued; needs manual fulfilment")
                        .execute(&state.db)
                        .await;
                }
            }
        }

        return Ok(CompleteOutcome {
            status: "awarded",
            points_awarded: action.points,
            balance: derived,
            claimed,
            reason: None,
        });
    };

    // Pending review: the completion is recorded (so a retry is still refused) but no points are.
    record_abuse(
        state,
        input.campaign_id,
        Some(input.contact_id),
        "self_referral",
        ip_h.as_deref(),
        domain.as_deref(),
        json!({"completion_id": completion_id, "reason": reason}),
    )
    .await;
    let balance: i32 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(delta), 0)::int FROM campaign_points_ledger
          WHERE campaign_id = $1 AND contact_id = $2",
    )
    .bind(input.campaign_id)
    .bind(input.contact_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap_or(0);
    tx.commit().await?;

    Ok(CompleteOutcome {
        status: "pending_review",
        points_awarded: 0,
        balance,
        claimed: Vec::new(),
        reason: Some(reason),
    })
}

/// Append an abuse evidence row. Best-effort by design: evidence must never turn a refusal into a
/// 500, but it is logged when it cannot be written so the refusal is never invisible.
async fn record_abuse(
    state: &AppState,
    campaign_id: Uuid,
    contact_id: Option<Uuid>,
    kind: &str,
    ip_h: Option<&str>,
    domain: Option<&str>,
    detail: Value,
) {
    let r = sqlx::query(
        "INSERT INTO campaign_abuse_events
             (campaign_id, contact_id, kind, ip_hash, email_domain, detail)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(campaign_id)
    .bind(contact_id)
    .bind(kind)
    .bind(ip_h)
    .bind(domain)
    .bind(detail)
    .execute(&state.db)
    .await;
    if let Err(e) = r {
        tracing::warn!(error = %e, kind, %campaign_id, "abuse evidence could not be recorded");
    }
}

/// Retention: evidence older than [`RETENTION_DAYS`] is deleted. Runs on roughly one press in 64
/// so a busy campaign prunes continuously without a background job and without a cron of its own.
async fn prune_old_evidence(state: &AppState) {
    if rand::random::<u8>() % 64 != 0 {
        return;
    }
    let _ = sqlx::query(
        "DELETE FROM campaign_abuse_events WHERE created_at < now() - make_interval(days => $1)",
    )
    .bind(RETENTION_DAYS as i32)
    .execute(&state.db)
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_five_adopted_types_only() {
        assert!(is_action_type("verified_purchase"));
        assert!(is_action_type("daily_streak"));
        assert!(!is_action_type("social_follow"));
        assert!(!is_action_type("device_fingerprint"));
    }

    #[test]
    fn same_subnet_is_a_24_and_a_64() {
        assert!(same_subnet("203.0.113.10", "203.0.113.99"));
        assert!(!same_subnet("203.0.113.10", "203.0.114.10"));
        assert!(same_subnet("2001:db8:1:2::1", "2001:db8:1:2:ffff::9"));
        assert!(!same_subnet("2001:db8:1:2::1", "2001:db8:1:3::1"));
        assert!(same_subnet("198.51.100.7", "198.51.100.7"));
        assert!(!same_subnet("", "198.51.100.7"));
    }

    #[test]
    fn email_domain_is_lowercased() {
        assert_eq!(
            email_domain(Some("Player@Example.COM")).as_deref(),
            Some("example.com")
        );
        assert_eq!(email_domain(Some("nonsense")), None);
        assert_eq!(email_domain(None), None);
    }

    #[test]
    fn the_hash_never_contains_the_address() {
        let h = ip_hash(Some("203.0.113.10")).unwrap();
        assert!(!h.contains("203.0.113.10"));
        assert_eq!(h.len(), 64);
        // stable within one process (the salt is fixed for the run)
        assert_eq!(Some(h), ip_hash(Some("203.0.113.10")));
    }
}
