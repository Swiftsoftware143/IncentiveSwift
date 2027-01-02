//! The ONE reward-delivery worker (kanban t_bdb1eb18).
//!
//! A reward win becomes a `reward_deliveries` row — the single outbox job for that win. This module
//! is the only thing that sends it, and it does so from the REWARD's own configuration
//! (`delivery_kind`, integration, copy, claim-link path). A campaign never carries delivery code.
//!
//! Arms: `email` sends the rendered message through the app's own mail path
//! (`delivery::sender::send_email` — the workspace's OWN mail server only; with none connected the
//! send is refused and held, never sent from the platform mailer; the fleet's harness/withheld
//! policy still applies). `claim_link` POSTs the win to the reward's
//! Integration Center target and reads the claim link out of the provider's JSON answer at the
//! configured dot path, storing it on the job and showing it to the winner (and mailing it when
//! there is an address). `webhook` POSTs the win to the target; no claim link is expected. `none`
//! is on-screen only: the code is already on the row and on the win screen.
//!
//! Never twice: a queued row is claimed with ONE atomic `UPDATE … WHERE status = 'queued'`, so the
//! inline send on a spin and the background worker can never both send the same job. Approval flips
//! the SAME row from `awaiting_approval` to `queued`.

use crate::error::AppError;
use crate::state::AppState;
use chrono::Utc;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use super::terms;

const TICK_SECS: u64 = 5;
/// Attempts before a delivery is given up on and marked `failed`. A console Retry starts a new run
/// on the SAME row (kanban t_dac169c6) — it never creates a second job or a second code.
const MAX_ATTEMPTS: i32 = 6;
/// Backoff between automatic retries, keyed by the attempts already made (inlined as a literal in
/// the sweep's own query so no SQL is assembled at run time). Five ticks of five seconds burned
/// every attempt in ~25 seconds, so a provider outage or a rotated key lost the card. Attempts 1..=5
/// now wait 30 s, 2 m, 5 m, 15 m and 30 m — about 53 minutes for an outage to clear.

#[derive(Debug, Clone)]
pub struct Scope {
    pub tenant_id: Uuid,
    pub workspace_id: Uuid,
    pub workspace_name: String,
    pub subdomain: Option<String>,
}

/// A delivery job, exactly as the row holds it.
struct Job {
    id: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    reward_id: Uuid,
    campaign_id: Option<Uuid>,
    contact_id: Option<Uuid>,
    value_cents: i32,
    code: String,
    recipient_email: Option<String>,
    attempts: i32,
    /// reward config, joined at claim time
    reward_name: String,
    kind: String,
    delivery_kind: String,
    delivery_integration_id: Option<Uuid>,
    delivery_template_id: Option<Uuid>,
    delivery_subject: Option<String>,
    delivery_body: Option<String>,
    claim_link_path: Option<String>,
    /// The winner's chosen destination id (travel incentives only). NULL until the winner picks.
    destination_id: Option<String>,
}

fn job_from_row(r: &sqlx::postgres::PgRow) -> Job {
    Job {
        id: r.get("id"),
        tenant_id: r.get("tenant_id"),
        workspace_id: r.get("workspace_id"),
        reward_id: r.get("reward_id"),
        campaign_id: r.get("campaign_id"),
        contact_id: r.get("contact_id"),
        value_cents: r.get("value_cents"),
        code: r.get("code"),
        recipient_email: r.get("recipient_email"),
        attempts: r.get("attempts"),
        reward_name: r.get("reward_name"),
        kind: r.get("kind"),
        delivery_kind: r.get("delivery_kind"),
        delivery_integration_id: r.get("delivery_integration_id"),
        delivery_template_id: r.get("delivery_template_id"),
        delivery_subject: r.get("delivery_subject"),
        delivery_body: r.get("delivery_body"),
        claim_link_path: r.get("claim_link_path"),
        destination_id: r.get("destination_id"),
    }
}

/// Mint a reward code. Distinct prefix from the coupon `REDEEM-` codes so an operator can tell where
/// a code came from at a glance.
pub fn mint_code() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let raw: String = (0..4).map(|_| format!("{:02X}", rng.gen::<u8>())).collect();
    format!("RWD-{raw}")
}

fn value_label(kind: &str, cents: i32) -> String {
    if kind == "points" {
        format!("{cents} points")
    } else {
        crate::rewards::money(cents)
    }
}

fn workspace_scope(tenant_id: Uuid, wid: Uuid, name: String, subdomain: Option<String>) -> Scope {
    Scope {
        tenant_id,
        workspace_id: wid,
        workspace_name: name,
        subdomain,
    }
}

// ---------------------------------------------------------------------------
// Issue: a win becomes ONE job
// ---------------------------------------------------------------------------

/// Record a win on a bank reward. Returns the JSON the play screen can show immediately (code,
/// claim link when the provider answered, and whether it is waiting for approval).
pub async fn issue(
    state: &AppState,
    tenant_id: Uuid,
    workspace_id: Uuid,
    reward_id: Uuid,
    campaign_id: Option<Uuid>,
    contact_id: Option<Uuid>,
    entry_id: Option<Uuid>,
) -> Result<Value, AppError> {
    let reward = sqlx::query(
        "SELECT id, name, kind, value_cents, delivery_kind, auto_deliver, inventory_cap, \
                inventory_used, delivery_body FROM rewards \
         WHERE id = $1 AND account_id = $2 AND is_active = true",
    )
    .bind(reward_id)
    .bind(tenant_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Reward not found or inactive in this reward bank".into()))?;

    let kind: String = reward.get("kind");
    let value_cents: i32 = reward.get("value_cents");
    let reward_name: String = reward.get("name");
    let auto_deliver: bool = reward.get("auto_deliver");
    let delivery_body: Option<String> = reward.get("delivery_body");
    // The customer-facing surface a win shows: type, custom message, image, terms and FAQ. Fetched
    // once here and merged into every return shape below so a waiting-for-approval win renders the
    // same "what to know before you claim" block as an instantly-sent one.
    let surface =
        terms::reward_surface(&state.db, reward_id, &reward_name, delivery_body.clone()).await;

    let code = mint_code();
    let recipient_email: Option<String> = match contact_id {
        Some(cid) => sqlx::query_scalar("SELECT email FROM contacts WHERE id = $1")
            .bind(cid)
            .fetch_optional(&state.db)
            .await?
            .flatten(),
        None => None,
    };

    // The one-per-email hotel card rule and the stock count are ONE critical section: the email is
    // locked for the transaction (advisory lock) before the prior-card check, so two simultaneous
    // issuers for one address cannot both pass. See `rewards::limits`.
    let hotel_card = super::limits::is_hotel_card(&reward_name)
        && recipient_email
            .as_deref()
            .map(|e| !e.trim().is_empty())
            .unwrap_or(false);

    // Travel incentives (David 2026-12-28): one per customer email every N months by default, N
    // from the account's reward setting (default 12, 0 = no limit). Only a successful `sent`
    // travel delivery counts, so a win parked in `awaiting_destination` never blocks its own
    // first claim.
    let is_travel = super::limits::is_travel_incentive(&reward_name);
    let travel_cooldown: i32 = if is_travel {
        sqlx::query_scalar("SELECT travel_redemption_cooldown_months FROM workspaces WHERE id = $1")
            .bind(workspace_id)
            .fetch_one(&state.db)
            .await?
    } else {
        0
    };

    let mut tx = state.db.begin().await?;

    if hotel_card {
        if let Some(email) = recipient_email.as_deref() {
            super::limits::lock_email(&mut tx, email).await?;
        }
        if let Some(prior) = super::limits::hotel_card_already_received(
            state,
            &reward_name,
            recipient_email.as_deref(),
        )
        .await?
        {
            tx.rollback().await?;
            // One Hotel Savings Card per email address per 12 months (owner decision 2026-12-23):
            // refused BEFORE any stock is counted and no card is sent. The win itself is already
            // recorded by the caller (campaign_wins / entry); nothing is written to the outbox.
            return Ok(json!({
                "reward_id": reward_id,
                "reward_name": reward_name,
                "code": Value::Null,
                "claim_url": Value::Null,
                "status": "already_received",
                "message": super::limits::already_received_message(&reward_name, &prior),
                "reward_type": surface["reward_type"],
                "custom_message": surface["custom_message"],
                "image_url": surface["image_url"],
                "fee_amount": surface["fee_amount"],
                "destination_label": surface["destination_label"],
                "destinations": surface["destinations"],
                "terms": surface["terms"],
                "faqs": surface["faqs"],
            }));
        }
    }

    // Same critical section for travel: the email is locked, then the prior successful travel
    // delivery is read, so two simultaneous issuers for one address cannot both pass the window.
    if travel_cooldown > 0 {
        if let Some(email) = recipient_email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
        {
            super::limits::lock_email(&mut tx, email).await?;
            if let Some(prior) = super::limits::prior_travel_incentive(
                &state.db,
                tenant_id,
                email,
                travel_cooldown,
                None,
            )
            .await?
            {
                tx.rollback().await?;
                // Refused BEFORE any stock is counted and nothing is sent: the recipient already
                // received a travel incentive inside the window, and no outbox row is written.
                return Ok(json!({
                    "reward_id": reward_id,
                    "reward_name": reward_name,
                    "code": Value::Null,
                    "claim_url": Value::Null,
                    "status": "already_received",
                    "message": super::limits::travel_cooldown_message(prior, travel_cooldown),
                    "reward_type": surface["reward_type"],
                    "custom_message": surface["custom_message"],
                    "image_url": surface["image_url"],
                    "fee_amount": surface["fee_amount"],
                    "destination_label": surface["destination_label"],
                    "destinations": surface["destinations"],
                    "terms": surface["terms"],
                    "faqs": surface["faqs"],
                }));
            }
        }
    }

    // Stock across every campaign: ONE conditional update, so two wins can never oversell the bank.
    let stocked: Option<i32> = sqlx::query_scalar(
        "UPDATE rewards SET inventory_used = inventory_used + 1, updated_at = now() \
         WHERE id = $1 AND (inventory_cap IS NULL OR inventory_used < inventory_cap) \
         RETURNING inventory_used",
    )
    .bind(reward_id)
    .fetch_optional(&mut *tx)
    .await?;

    if stocked.is_none() {
        // Out of stock: the win is recorded honestly (never silently dropped) and nothing is sent.
        sqlx::query(
            "INSERT INTO reward_deliveries (tenant_id, workspace_id, reward_id, campaign_id, \
                 contact_id, entry_id, value_cents, code, recipient_email, status, \
                 rendered, last_error) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,'out_of_stock',$10,$11)",
        )
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(reward_id)
        .bind(campaign_id)
        .bind(contact_id)
        .bind(entry_id)
        .bind(value_cents)
        .bind(&code)
        .bind(&recipient_email)
        .bind(json!({ "reward_name": reward_name }))
        .bind("The reward bank had no stock left when this was won.")
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(json!({
            "reward_id": reward_id,
            "reward_name": reward_name,
            "code": code,
            "status": "out_of_stock",
            "message": "This reward is out of stock — the team has been told.",
            "reward_type": surface["reward_type"],
            "custom_message": surface["custom_message"],
            "image_url": surface["image_url"],
            "fee_amount": surface["fee_amount"],
            "destination_label": surface["destination_label"],
            "destinations": surface["destinations"],
            "terms": surface["terms"],
            "faqs": surface["faqs"],
        }));
    }

    let threshold: i32 =
        sqlx::query_scalar("SELECT reward_approval_threshold_cents FROM workspaces WHERE id = $1")
            .bind(workspace_id)
            .fetch_one(&mut *tx)
            .await?;
    let requires_approval = !auto_deliver || (threshold > 0 && value_cents > threshold);
    // A travel win parks until the winner picks a destination (one per voucher) — it must never be
    // sent without one, so it never enters 'queued' and the worker never burns a retry on it.
    // (`is_travel` is computed once, earlier, for the redemption-cooldown check.)
    let status = if requires_approval {
        "awaiting_approval"
    } else if is_travel {
        "awaiting_destination"
    } else {
        "queued"
    };

    let job_id: Uuid = sqlx::query_scalar(
        "INSERT INTO reward_deliveries (tenant_id, workspace_id, reward_id, campaign_id, \
             contact_id, entry_id, value_cents, code, recipient_email, status, requires_approval) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) RETURNING id",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(reward_id)
    .bind(campaign_id)
    .bind(contact_id)
    .bind(entry_id)
    .bind(value_cents)
    .bind(&code)
    .bind(&recipient_email)
    .bind(status)
    .bind(requires_approval)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;

    if requires_approval {
        notify_owner_of_approval(
            state,
            tenant_id,
            workspace_id,
            campaign_id,
            &reward_name,
            value_cents,
            threshold,
        )
        .await;
        return Ok(json!({
            "reward_id": reward_id,
            "reward_name": reward_name,
            "code": code,
            "status": "awaiting_approval",
            "message": "Your prize is being confirmed — the team has been asked to approve it.",
            "reward_type": surface["reward_type"],
            "custom_message": surface["custom_message"],
            "image_url": surface["image_url"],
            "fee_amount": surface["fee_amount"],
            "destination_label": surface["destination_label"],
            "destinations": surface["destinations"],
            "terms": surface["terms"],
            "faqs": surface["faqs"],
        }));
    }

    // Send now (same atomic claim as the worker) so a spin can show its claim link immediately.
    let _ = claim_and_send(state, job_id).await;
    let row =
        sqlx::query("SELECT status, claim_url, last_error FROM reward_deliveries WHERE id = $1")
            .bind(job_id)
            .fetch_one(&state.db)
            .await?;
    let status: String = row.get("status");
    Ok(json!({
        "reward_id": reward_id,
        "reward_name": reward_name,
        "code": code,
        "claim_url": row.get::<Option<String>, _>("claim_url"),
        "status": status,
        "message": if status == "sent" {
            "Your reward is on its way.".to_string()
        } else {
            "Your reward code is shown below — keep it.".to_string()
        },
        "reward_type": surface["reward_type"],
        "custom_message": surface["custom_message"],
        "image_url": surface["image_url"],
        "fee_amount": surface["fee_amount"],
        "destination_label": surface["destination_label"],
        "destinations": surface["destinations"],
        "terms": surface["terms"],
        "faqs": surface["faqs"],
    }))
}

/// Record an `out_of_stock` delivery row for a reward the bank could not hand out — the SAME row
/// shape [`issue`] writes when the reward's own stock is gone, for the case where a caller's own
/// ceiling (a contest's per-participant cap) is what ran out. The attempt is never silently
/// dropped: the row carries the reason in `last_error` and the console shows it. Returns the code
/// that identifies the attempt.
pub(crate) async fn record_out_of_stock(
    db: &sqlx::PgPool,
    tenant_id: Uuid,
    workspace_id: Uuid,
    reward_id: Uuid,
    campaign_id: Option<Uuid>,
    contact_id: Option<Uuid>,
    entry_id: Option<Uuid>,
    recipient_email: Option<&str>,
    reward_name: &str,
    reason: &str,
) -> Result<String, AppError> {
    let value_cents: i32 =
        sqlx::query_scalar("SELECT value_cents FROM rewards WHERE id = $1 AND account_id = $2")
            .bind(reward_id)
            .bind(tenant_id)
            .fetch_optional(db)
            .await?
            .unwrap_or(0);
    let code = mint_code();
    sqlx::query(
        "INSERT INTO reward_deliveries (tenant_id, workspace_id, reward_id, campaign_id, \
             contact_id, entry_id, value_cents, code, recipient_email, status, \
             rendered, last_error) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,'out_of_stock',$10,$11)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(reward_id)
    .bind(campaign_id)
    .bind(contact_id)
    .bind(entry_id)
    .bind(value_cents)
    .bind(&code)
    .bind(recipient_email)
    .bind(json!({ "reward_name": reward_name }))
    .bind(reason)
    .execute(db)
    .await?;
    Ok(code)
}

async fn notify_owner_of_approval(
    state: &AppState,
    tenant_id: Uuid,
    workspace_id: Uuid,
    campaign_id: Option<Uuid>,
    reward_name: &str,
    value_cents: i32,
    threshold: i32,
) {
    let owner: Option<String> = sqlx::query_scalar("SELECT email FROM accounts WHERE id = $1")
        .bind(tenant_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    let Some(owner) = owner.filter(|e| !e.trim().is_empty()) else {
        return;
    };
    let campaign_name: Option<String> = match campaign_id {
        Some(cid) => sqlx::query_scalar("SELECT name FROM campaigns WHERE id = $1")
            .bind(cid)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten(),
        None => None,
    };
    let ws_name: Option<String> = sqlx::query_scalar("SELECT name FROM workspaces WHERE id = $1")
        .bind(workspace_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    let vars = json!({
        "reward_name": reward_name,
        "reward_value": crate::rewards::money(value_cents),
        "campaign_name": campaign_name.unwrap_or_else(|| "a campaign".into()),
        "threshold": crate::rewards::money(threshold),
        "workspace_name": ws_name.unwrap_or_else(|| "your workspace".into()),
        "console_url": crate::rewards::console_url(),
    });
    if let Err(e) = crate::email_queue::schedule_email(
        &state.db,
        tenant_id,
        &owner,
        "reward_approval_needed",
        &vars,
        Utc::now(),
    )
    .await
    {
        tracing::warn!(error = %e, "reward: could not queue the approval notice");
    }
}

// ---------------------------------------------------------------------------
// Worker
// ---------------------------------------------------------------------------

pub fn spawn_worker(state: AppState) {
    crate::db::spawn_service(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(TICK_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        first_tick_recover(&state).await;
        loop {
            ticker.tick().await;
            match sweep(&state).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(sent = n, "reward bank delivery sweep"),
                Err(e) => tracing::warn!(error = %e, "reward bank delivery sweep failed"),
            }
        }
    });
}

/// A crash between "claimed" and "sent" leaves a job in `sending`. After ten minutes it is put back
/// to `queued` — retried, never lost. (The claim timestamp is `updated_at`.)
async fn first_tick_recover(state: &AppState) {
    let _ = sqlx::query(
        "UPDATE reward_deliveries SET status = 'queued', updated_at = now() \
         WHERE status = 'sending' AND updated_at < now() - interval '10 minutes'",
    )
    .execute(&state.db)
    .await;
}

async fn sweep(state: &AppState) -> Result<usize, AppError> {
    let mut sent = 0usize;
    for _ in 0..5 {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM reward_deliveries WHERE status = 'queued' \
             AND (attempts = 0 OR updated_at <= now() - CASE attempts \
                  WHEN 1 THEN interval '30 seconds' \
                  WHEN 2 THEN interval '2 minutes' \
                  WHEN 3 THEN interval '5 minutes' \
                  WHEN 4 THEN interval '15 minutes' \
                  ELSE interval '30 minutes' END) \
             ORDER BY created_at ASC LIMIT 5",
        )
        .fetch_all(&state.db)
        .await?;
        if ids.is_empty() {
            break;
        }
        for id in ids {
            match claim_and_send(state, id).await {
                Ok(()) => sent += 1,
                Err(e) => tracing::warn!(delivery = %id, error = %e, "reward delivery failed"),
            }
        }
    }
    Ok(sent)
}

/// Claim ONE queued job (atomic) and send it through the reward's own arm.
pub async fn claim_and_send(state: &AppState, id: Uuid) -> Result<(), AppError> {
    let claimed: Option<sqlx::postgres::PgRow> = sqlx::query(
        "UPDATE reward_deliveries SET status = 'sending', attempts = attempts + 1, \
             updated_at = now() \
         WHERE id = $1 AND status = 'queued' RETURNING attempts",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(claimed) = claimed else {
        // Someone else already claimed it — nothing to do, and definitely no second send.
        return Ok(());
    };
    let attempts: i32 = claimed.get("attempts");

    // Gate 5d: one full statement here, never a projection assembled at run time. Copy the column
    // list verbatim from `job_from_row`'s reads if it ever changes — the row census (gate 5e) reads
    // THIS literal to decide what `job_from_row` may take.
    let row = sqlx::query(
        "SELECT d.id, d.tenant_id, d.workspace_id, d.reward_id, d.campaign_id, \
         d.contact_id, d.value_cents, d.code, d.recipient_email, d.attempts, \
         r.name AS reward_name, r.kind, r.delivery_kind, r.delivery_integration_id, \
         r.delivery_template_id, r.delivery_subject, r.delivery_body, r.claim_link_path, \
         d.destination_id \
         FROM reward_deliveries d JOIN rewards r ON r.id = d.reward_id \
         WHERE d.id = $1",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    let job = job_from_row(&row);

    let outcome = send_job(state, &job).await;
    match outcome {
        Ok(result) => {
            sqlx::query(
                "UPDATE reward_deliveries SET status = $2, claim_url = $3, rendered = $4, \
                     last_error = NULL, sent_at = CASE WHEN $2 = 'sent' THEN now() ELSE sent_at END, \
                     updated_at = now() \
                 WHERE id = $1",
            )
            .bind(id)
            .bind(&result.status)
            .bind(result.claim_url.clone())
            .bind(result.rendered)
            .execute(&state.db)
            .await?;
            Ok(())
        }
        Err(e) => {
            let message = e.to_string();
            let terminal = attempts >= MAX_ATTEMPTS;
            sqlx::query(
                "UPDATE reward_deliveries SET status = $2, last_error = $3, updated_at = now() \
                 WHERE id = $1",
            )
            .bind(id)
            .bind(if terminal { "failed" } else { "queued" })
            .bind(&message)
            .execute(&state.db)
            .await?;
            Err(e)
        }
    }
}

struct SendOk {
    status: String,
    claim_url: Option<String>,
    rendered: Value,
}

// ---------------------------------------------------------------------------
// The arms
// ---------------------------------------------------------------------------

async fn send_job(state: &AppState, job: &Job) -> Result<SendOk, AppError> {
    // Send-time portfolio gate: the reward's own configuration decides, and a marketing-boost
    // delivery_kind for a non-portfolio account is refused BEFORE anything renders or any
    // network call fires. Same sentence as the create/edit door (validate_delivery).
    super::ensure_marketing_boost_portfolio(state, job.tenant_id, &job.delivery_kind).await?;
    let ws = scope_for(state, job.tenant_id, job.workspace_id).await?;
    let (subject, body, html) = render(state, job, &ws).await?;
    let mut rendered = json!({
        "subject": subject,
        "body": body,
        "delivery_kind": job.delivery_kind,
        "reward_name": job.reward_name,
        "recipient": job.recipient_email,
    });

    match job.delivery_kind.as_str() {
        "none" => Ok(SendOk {
            status: "sent".into(),
            claim_url: None,
            rendered,
        }),
        "email" => {
            let to = job
                .recipient_email
                .clone()
                .filter(|e| !e.trim().is_empty())
                .ok_or_else(|| {
                    AppError::BadRequest(
                        "No email address for this winner — the code is on the win screen.".into(),
                    )
                })?;
            crate::delivery::sender::send_email(&state.db, job.tenant_id, &to, &subject, &html)
                .await
                .map_err(|e| AppError::Internal(format!("Reward email not sent: {e}")))?;
            Ok(SendOk {
                status: "sent".into(),
                claim_url: None,
                rendered,
            })
        }
        "claim_link" | "webhook" => {
            let integration = job.delivery_integration_id.ok_or_else(|| {
                AppError::BadRequest(
                    "This reward has no integration saved — pick one on the Rewards screen.".into(),
                )
            })?;
            let target = sqlx::query(
                "SELECT webhook_url, api_key, provider, provider_metadata, allowed_domains \
                 FROM integration_targets WHERE id = $1 AND tenant_id = $2",
            )
            .bind(integration)
            .bind(job.tenant_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::BadRequest("The reward's integration is gone.".into()))?;
            let url: Option<String> = target.get("webhook_url");
            let url = url.filter(|u| !u.trim().is_empty()).ok_or_else(|| {
                AppError::BadRequest("The reward's integration has no URL.".into())
            })?;
            let allowed: Vec<String> = target
                .get::<Option<Vec<String>>, _>("allowed_domains")
                .unwrap_or_default();
            crate::security::webhook_security::validate_webhook_url(&url, &allowed)
                .await
                .map_err(|reason| AppError::BadRequest(format!("Integration refused: {reason}")))?;

            let metadata: Value = target
                .get::<Option<Value>, _>("provider_metadata")
                .unwrap_or_else(|| json!({}));
            let payload = outbound_payload(state, job, &ws, &metadata).await?;
            let api_key: Option<String> = target.get("api_key");
            let header = metadata
                .get("auth_header")
                .and_then(Value::as_str)
                .unwrap_or("X-Api-Key");

            let mut req = state.http_client.post(&url).json(&payload);
            if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
                req = req.header(header, key);
            }
            let resp = req.send().await.map_err(|e| {
                AppError::Internal(format!("Reward integration request failed: {e}"))
            })?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(AppError::Internal(format!(
                    "Reward integration answered {status}: {}",
                    text.chars().take(300).collect::<String>()
                )));
            }
            let answer: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            rendered["provider_response"] = answer.clone();
            let claim_url = if job.delivery_kind == "claim_link" {
                read_path(
                    &answer,
                    job.claim_link_path.as_deref().unwrap_or("claim_url"),
                )
                .or_else(|| read_path(&answer, "claim_url"))
                .or_else(|| read_path(&answer, "data.claim_url"))
            } else {
                None
            };
            if job.delivery_kind == "claim_link" && claim_url.is_none() {
                return Err(AppError::Internal(
                    "The reward provider answered without a claim link — check the claim-link path on the reward."
                        .into(),
                ));
            }
            // A claim link is also mailed when the winner gave an address, so it is never lost.
            if let (Some(link), Some(to)) = (claim_url.clone(), job.recipient_email.clone()) {
                let vars = json!({ "claim_url": link });
                let link_only = subject.clone();
                let body = crate::delivery::sender::render_template(
                    "Your reward is ready to claim: {{claim_url}}",
                    &vars,
                );
                let _ = crate::delivery::sender::send_email(
                    &state.db,
                    job.tenant_id,
                    &to,
                    &link_only,
                    &body,
                )
                .await;
            }
            Ok(SendOk {
                status: "sent".into(),
                claim_url,
                rendered,
            })
        }
        "marketing_boost" => {
            // The portfolio gate already ran above; the connector then refuses cleanly if there
            // is no key yet, and records the provider outcome on the win row. On success the row
            // says "sent to Dining Advantage" / "sent to RedeemVacations" — never "delivered".
            // A travel win parks until the winner picks a destination: it must never be sent
            // without one, and the worker must not burn retries on it.
            if super::marketing_boost::classify(&job.reward_name)
                == Some(super::marketing_boost::CardType::Travel)
                && job
                    .destination_id
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
            {
                return Ok(SendOk {
                    status: "awaiting_destination".into(),
                    claim_url: None,
                    rendered: json!({
                        "delivery_kind": "marketing_boost",
                        "card_type": "travel",
                        "reward_name": job.reward_name,
                        "provider_outcome": "waiting for the winner's destination",
                    }),
                });
            }
            let outcome = super::marketing_boost::deliver(
                state,
                job.tenant_id,
                &job.reward_name,
                job.value_cents,
                job.contact_id,
                job.recipient_email.as_deref(),
                job.campaign_id,
                job.destination_id.as_deref(),
            )
            .await?;
            Ok(SendOk {
                status: "sent".into(),
                claim_url: None,
                rendered: outcome,
            })
        }
        other => Err(AppError::Internal(format!(
            "Unknown reward delivery kind '{other}'"
        ))),
    }
}

async fn scope_for(
    state: &AppState,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<Scope, AppError> {
    let row = sqlx::query("SELECT name, subdomain FROM workspaces WHERE id = $1")
        .bind(workspace_id)
        .fetch_optional(&state.db)
        .await?;
    match row {
        Some(r) => Ok(workspace_scope(
            tenant_id,
            workspace_id,
            r.get::<String, _>("name"),
            r.get::<Option<String>, _>("subdomain"),
        )),
        None => Ok(workspace_scope(
            tenant_id,
            workspace_id,
            "your workspace".into(),
            None,
        )),
    }
}

/// Render the message from the reward's own copy, else the account's `reward_delivery` template.
async fn render(
    state: &AppState,
    job: &Job,
    ws: &Scope,
) -> Result<(String, String, String), AppError> {
    let (mut subject_tpl, mut body_tpl, mut html_tpl) = (
        job.delivery_subject.clone(),
        job.delivery_body.clone(),
        None::<String>,
    );
    if subject_tpl.is_none() || body_tpl.is_none() {
        let tpl = match job.delivery_template_id {
            Some(id) => {
                sqlx::query("SELECT subject, body, html_body FROM email_templates WHERE id = $1")
                    .bind(id)
                    .fetch_optional(&state.db)
                    .await?
            }
            None => {
                sqlx::query(
                    "SELECT subject, body, html_body FROM email_templates \
                     WHERE template_type = 'reward_delivery' AND (aid = $1 OR aid IS NULL) \
                     ORDER BY aid NULLS LAST LIMIT 1",
                )
                .bind(job.tenant_id)
                .fetch_optional(&state.db)
                .await?
            }
        };
        if let Some(tpl) = tpl {
            subject_tpl = subject_tpl.or_else(|| tpl.get::<Option<String>, _>("subject"));
            body_tpl = body_tpl.or_else(|| tpl.get::<Option<String>, _>("body"));
            html_tpl = tpl.get::<Option<String>, _>("html_body");
        }
    }
    let contact = match job.contact_id {
        Some(cid) => {
            sqlx::query("SELECT first_name, last_name, email FROM contacts WHERE id = $1")
                .bind(cid)
                .fetch_optional(&state.db)
                .await?
        }
        None => None,
    };
    let (first, last, email) = match &contact {
        Some(c) => (
            c.get::<Option<String>, _>("first_name").unwrap_or_default(),
            c.get::<Option<String>, _>("last_name").unwrap_or_default(),
            c.get::<Option<String>, _>("email").unwrap_or_default(),
        ),
        None => (String::new(), String::new(), String::new()),
    };
    let campaign_name: String = match job.campaign_id {
        Some(cid) => sqlx::query_scalar("SELECT name FROM campaigns WHERE id = $1")
            .bind(cid)
            .fetch_optional(&state.db)
            .await?
            .unwrap_or_default(),
        None => String::new(),
    };
    let vars = json!({
        "first_name": if first.is_empty() { "there".to_string() } else { first },
        "last_name": last,
        "email": email,
        "reward_name": job.reward_name,
        "reward_value": value_label(&job.kind, job.value_cents),
        "reward_code": job.code,
        "campaign_name": campaign_name,
        "workspace_name": ws.workspace_name,
        "claim_link": "",
        "console_url": crate::rewards::console_url(),
    });
    let subject = crate::delivery::sender::render_template(
        &subject_tpl.unwrap_or_else(|| "Your reward: {{reward_name}}".into()),
        &vars,
    );
    let body = crate::delivery::sender::render_template(
        &body_tpl.unwrap_or_else(|| {
            "Hi {{first_name}}, you won {{reward_name}} ({{reward_value}}). Your code: {{reward_code}}"
                .into()
        }),
        &vars,
    );
    let html = crate::delivery::sender::render_template(
        &html_tpl.unwrap_or_else(|| {
            "<p>Hi {{first_name}},</p><p>You won <strong>{{reward_name}}</strong> ({{reward_value}}).</p><p>Your code: <strong>{{reward_code}}</strong></p>"
                .into()
        }),
        &vars,
    );
    Ok(append_terms(state, job, subject, body, html).await)
}

/// The terms block every reward-type email carries. Text comes from the DB (`reward_terms`), never
/// from code, so the owner can edit it without a deploy. A reward type with no terms row leaves the
/// mail byte-identical to before this feature.
async fn append_terms(
    state: &AppState,
    job: &Job,
    subject: String,
    body: String,
    html: String,
) -> (String, String, String) {
    let rt_of = terms::reward_type_of(&job.reward_name);
    // A merge field in the mail (`{{terms}}` / `{{legal}}`) resolves at render time through the ONE
    // resolver — for this reward's type when it has one, else the whole legal library.
    let subject =
        terms::resolve_legal_tokens(&state.db, Some(job.tenant_id), rt_of, &subject).await;
    let body = terms::resolve_legal_tokens(&state.db, Some(job.tenant_id), rt_of, &body).await;
    let html = terms::resolve_legal_tokens(&state.db, Some(job.tenant_id), rt_of, &html).await;
    let Some(rt) = rt_of else {
        return (subject, body, html);
    };
    // The ONE resolver, so an account default edited in the console reaches the email with no
    // deploy (CEO rule, bus seq 6129).
    let Some(t) = terms::load_terms_for(&state.db, Some(job.tenant_id), rt).await else {
        return (subject, body, html);
    };
    let mut block = String::new();
    // The terms text explains the RULE in words; the exact number is per-reward data and is read
    // from the reward row below, never from the shared legal text.
    for line in [&t.short_block, &t.fee_line] {
        let l = line.trim();
        if !l.is_empty() {
            block.push_str(l);
            block.push('\n');
        }
    }
    // The exact fee/taxes amount is PER-REWARD data (owner 2026-12-15), never a constant — the
    // email carries this reward's own number beside the rule in words.
    let exact_fee: Option<String> =
        sqlx::query_scalar("SELECT fee_amount FROM rewards WHERE id = $1")
            .bind(job.reward_id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    if let Some(f) = exact_fee.filter(|s| !s.trim().is_empty()) {
        block.push_str(f.trim());
        block.push('\n');
    }
    if block.trim().is_empty() {
        return (subject, body, html);
    }
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let plain = format!("{body}\n\nWhat to know before you claim:\n{block}");
    let html_block = format!("<p>{}</p>", esc(block.trim_end()).replace('\n', "<br>"));
    let html = format!(
        "{html}<hr style=\"border:none;border-top:1px solid #e2e8f0;margin:16px 0\"/><p><strong>What to know before you claim</strong></p>{html_block}"
    );
    (subject, plain, html)
}

/// The outbound body for `webhook` / `claim_link`, with the workspace's own Marketing Boost business
/// number and sender taken from the integration row — never hardcoded anywhere in code.
async fn outbound_payload(
    state: &AppState,
    job: &Job,
    ws: &Scope,
    metadata: &Value,
) -> Result<Value, AppError> {
    let contact = match job.contact_id {
        Some(cid) => sqlx::query(
            "SELECT first_name, last_name, email, phone, business_name FROM contacts WHERE id = $1",
        )
        .bind(cid)
        .fetch_optional(&state.db)
        .await?,
        None => None,
    };
    let campaign: Value = match job.campaign_id {
        Some(cid) => sqlx::query("SELECT id, name, slug FROM campaigns WHERE id = $1")
            .bind(cid)
            .fetch_optional(&state.db)
            .await?
            .map(|r| {
                json!({
                    "id": r.get::<Uuid, _>("id"),
                    "name": r.get::<String, _>("name"),
                    "slug": r.get::<String, _>("slug"),
                })
            })
            .unwrap_or(Value::Null),
        None => Value::Null,
    };
    let business = metadata
        .get("marketingboost_business_id")
        .or_else(|| metadata.get("business_id"))
        .and_then(|v| {
            v.as_str()
                .map(|s| s.to_string())
                .or_else(|| v.as_i64().map(|n| n.to_string()))
        });
    let sender = metadata
        .get("marketingboost_sender")
        .or_else(|| metadata.get("sender"))
        .and_then(Value::as_str);
    Ok(json!({
        "event": "reward.issue",
        "reward": {
            "id": job.reward_id,
            "name": job.reward_name,
            "kind": job.kind,
            "value_cents": job.value_cents,
            "value_label": value_label(&job.kind, job.value_cents),
            "code": job.code,
        },
        "recipient": contact.map(|c| json!({
            "first_name": c.get::<Option<String>, _>("first_name"),
            "last_name": c.get::<Option<String>, _>("last_name"),
            "email": c.get::<Option<String>, _>("email"),
            "phone": c.get::<Option<String>, _>("phone"),
            "business_name": c.get::<Option<String>, _>("business_name"),
        })).unwrap_or(Value::Null),
        "campaign": campaign,
        "workspace": {
            "id": ws.workspace_id,
            "name": ws.workspace_name,
            "subdomain": ws.subdomain,
        },
        "business_id": business,
        "sender": sender,
    }))
}

/// Read a dot path (`data.claim_url`) out of a JSON answer. Only objects/arrays of objects — a path
/// that does not resolve answers `None`, which the caller treats as "the provider gave no link".
fn read_path(value: &Value, path: &str) -> Option<String> {
    let mut cur = value;
    for part in path.split('.') {
        if part.is_empty() {
            continue;
        }
        cur = cur.get(part)?;
    }
    match cur {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Test delivery — the same arm, once, for real
// ---------------------------------------------------------------------------

pub async fn send_test(
    state: &AppState,
    tenant_id: Uuid,
    reward_id: Uuid,
    to: Option<&str>,
    dry_run: bool,
    destination_id: Option<&str>,
) -> Result<Value, AppError> {
    let r = sqlx::query(
        "SELECT id, name, kind, value_cents, delivery_kind, \
                delivery_integration_id, delivery_template_id, delivery_subject, delivery_body, \
                claim_link_path FROM rewards WHERE id = $1 AND account_id = $2",
    )
    .bind(reward_id)
    .bind(tenant_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Reward not found".into()))?;

    // The bank is account-scoped; a test has no campaign workspace, so the account's default
    // workspace supplies the render context (name / subdomain). No workspace still renders.
    let workspace_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workspaces WHERE tenant_id = $1 ORDER BY is_default DESC, created_at LIMIT 1",
    )
    .bind(tenant_id)
    .fetch_optional(&state.db)
    .await?;

    let job = Job {
        id: Uuid::nil(),
        tenant_id,
        workspace_id: workspace_id.unwrap_or(Uuid::nil()),
        reward_id,
        campaign_id: None,
        contact_id: None,
        value_cents: r.get("value_cents"),
        code: "RWD-TEST".to_string(),
        recipient_email: to.map(|s| s.to_string()),
        attempts: 0,
        reward_name: r.get("name"),
        kind: r.get("kind"),
        delivery_kind: r.get("delivery_kind"),
        delivery_integration_id: r.get("delivery_integration_id"),
        delivery_template_id: r.get("delivery_template_id"),
        delivery_subject: r.get("delivery_subject"),
        delivery_body: r.get("delivery_body"),
        claim_link_path: r.get("claim_link_path"),
        destination_id: destination_id.map(|s| s.to_string()),
    };
    if job.delivery_kind == "email" && job.recipient_email.is_none() && !dry_run {
        return Err(AppError::BadRequest(
            "Type an email address to send the test to.".into(),
        ));
    }
    // Dry run (kanban t_dac169c6): render exactly what a real send would send and make NO provider
    // call and NO mail call, so an operator can check the copy before spending a real voucher.
    if dry_run {
        let preview = preview_job(state, &job).await?;
        return Ok(json!({
            "ok": true,
            "dry_run": true,
            "delivery_kind": job.delivery_kind,
            "preview": preview,
            "message": "Preview only — nothing was sent.",
        }));
    }
    match send_job(state, &job).await {
        Ok(ok) => Ok(json!({
            "ok": true,
            "delivery_kind": job.delivery_kind,
            "subject": ok.rendered.get("subject"),
            "claim_url": ok.claim_url,
            "message": "Test delivery succeeded.",
        })),
        Err(e) => Ok(json!({
            "ok": false,
            "delivery_kind": job.delivery_kind,
            "message": e.to_string(),
        })),
    }
}

/// What a real send WOULD render and post, with no network call at all. The API key is never part
/// of the answer — only the endpoint, the JSON body and the rendered copy.
async fn preview_job(state: &AppState, job: &Job) -> Result<Value, AppError> {
    let ws = scope_for(state, job.tenant_id, job.workspace_id).await?;
    let (subject, body, html) = render(state, job, &ws).await?;
    let mut out = json!({
        "delivery_kind": job.delivery_kind,
        "reward_name": job.reward_name,
        "recipient": job.recipient_email,
        "subject": subject,
        "body": body,
        "html": html,
    });
    match job.delivery_kind.as_str() {
        "none" | "email" => {}
        "claim_link" | "webhook" => {
            let mut payload = json!({
                "note": "This reward has no integration saved — pick one on the Rewards screen.",
            });
            if let Some(integration) = job.delivery_integration_id {
                let target = sqlx::query(
                    "SELECT webhook_url, provider_metadata FROM integration_targets \
                     WHERE id = $1 AND tenant_id = $2",
                )
                .bind(integration)
                .bind(job.tenant_id)
                .fetch_optional(&state.db)
                .await?;
                match target {
                    Some(t) => {
                        let metadata = t
                            .get::<Option<Value>, _>("provider_metadata")
                            .unwrap_or_else(|| json!({}));
                        payload = outbound_payload(state, job, &ws, &metadata).await?;
                        out["url"] = json!(t.get::<Option<String>, _>("webhook_url"));
                    }
                    None => {
                        payload = json!({
                            "note": "The reward's integration is gone — pick one on the Rewards screen.",
                        });
                    }
                }
            }
            out["payload"] = payload;
        }
        "marketing_boost" => {
            out["provider_request"] = super::marketing_boost::preview(
                state,
                job.tenant_id,
                &job.reward_name,
                job.value_cents,
                job.recipient_email.as_deref(),
                job.destination_id.as_deref(),
            )
            .await?;
        }
        other => {
            return Err(AppError::BadRequest(format!(
                "Unknown reward delivery kind '{other}'"
            )))
        }
    }
    Ok(out)
}
