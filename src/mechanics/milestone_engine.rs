#![allow(unused)]
//! Phase 2: Campaign Milestones Engine
//!
//! After any points addition, check if the contact crossed a milestone threshold
//! and fire the configured action (award coupon, bonus entry, fire webhook, etc.)

use crate::error::AppError;
use crate::state::AppState;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize, serde::Deserialize)]
pub struct CampaignMilestone {
    pub id: Uuid,
    pub campaign_id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub points_required: i32,
    pub action_type: String,
    pub action_config: Value,
    pub is_repeatable: bool,
    pub max_repeats: Option<i32>,
    pub cooldown_hours: Option<i32>,
    pub is_active: bool,
    pub sort_order: i32,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct MilestoneAchieved {
    pub id: Uuid,
    pub milestone_id: Uuid,
    pub campaign_id: Uuid,
    pub contact_id: Uuid,
    pub action_executed: bool,
    pub action_result: Option<Value>,
    pub achieved_at: chrono::DateTime<chrono::Utc>,
}

/// Get active milestones for a campaign, ordered by points_required ascending
pub async fn get_active_milestones(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
) -> Result<Vec<CampaignMilestone>, AppError> {
    let milestones = sqlx::query_as::<_, CampaignMilestone>(
        r#"SELECT id, campaign_id, name, description, points_required,
                  action_type, action_config, is_repeatable, max_repeats,
                  cooldown_hours, is_active, sort_order, created_at
           FROM campaign_milestones
           WHERE campaign_id = $1 AND is_active = true
           ORDER BY points_required ASC"#,
    )
    .bind(campaign_id)
    .fetch_all(pool)
    .await
    .map_err(AppError::Database)?;
    Ok(milestones)
}

/// Get achieved milestones for a contact in a campaign
pub async fn get_achieved_milestones(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
    contact_id: &Uuid,
) -> Result<Vec<MilestoneAchieved>, AppError> {
    let achieved = sqlx::query_as::<_, MilestoneAchieved>(
        r#"SELECT id, milestone_id, campaign_id, contact_id,
                  action_executed, action_result, achieved_at
           FROM campaign_milestones_achieved
           WHERE campaign_id = $1 AND contact_id = $2"#,
    )
    .bind(campaign_id)
    .bind(contact_id)
    .fetch_all(pool)
    .await
    .map_err(AppError::Database)?;
    Ok(achieved)
}

/// Record a milestone achievement
async fn record_achieved(
    pool: &sqlx::PgPool,
    milestone_id: &Uuid,
    campaign_id: &Uuid,
    contact_id: &Uuid,
    action_result: Option<Value>,
) -> Result<(), AppError> {
    sqlx::query(
        r#"INSERT INTO campaign_milestones_achieved
           (milestone_id, campaign_id, contact_id, action_executed, action_result)
           VALUES ($1, $2, $3, true, $4)
           ON CONFLICT (milestone_id, contact_id) DO UPDATE
             SET achieved_at = now(),
                 action_executed = true,
                 action_result = EXCLUDED.action_result"#,
    )
    .bind(milestone_id)
    .bind(campaign_id)
    .bind(contact_id)
    .bind(&action_result)
    .execute(pool)
    .await
    .map_err(AppError::Database)?;
    Ok(())
}

/// Main entry point: check milestones after points update.
/// Returns list of milestone names that were triggered.
pub async fn check_milestones(
    state: &AppState,
    campaign_id: &Uuid,
    contact_id: &Uuid,
    current_points: i32,
) -> Result<Vec<(String, String)>, AppError> {
    let milestones = get_active_milestones(&state.db, campaign_id).await?;
    if milestones.is_empty() {
        return Ok(Vec::new());
    }

    let achieved = get_achieved_milestones(&state.db, campaign_id, contact_id).await?;
    let achieved_at: std::collections::HashMap<Uuid, chrono::DateTime<chrono::Utc>> = achieved
        .iter()
        .map(|a| (a.milestone_id, a.achieved_at))
        .collect();

    let now = chrono::Utc::now();
    let mut triggered = Vec::new();

    for m in &milestones {
        if current_points < m.points_required {
            break; // ordered by points, so no later milestone will match either
        }

        if let Some(when) = achieved_at.get(&m.id) {
            if !m.is_repeatable {
                continue; // already earned — a milestone fires once
            }
            // Repeatable: honour the cooldown, otherwise a single points award
            // stream (daily check-ins) re-fires the action on every award.
            let cooldown_hours = m.cooldown_hours.unwrap_or(0).max(0) as i64;
            if cooldown_hours > 0 && *when + chrono::Duration::hours(cooldown_hours) > now {
                continue;
            }
        }

        // Fire action
        let result = match m.action_type.as_str() {
            "award_coupon" => fire_award_coupon(&state.db, campaign_id, contact_id, m).await,
            "bonus_entry" => fire_bonus_entry(&state.db, campaign_id, contact_id, m).await,
            "fire_webhook" => fire_webhook_action(&state.db, campaign_id, contact_id, m).await,
            "send_email" => fire_email_action(&state.db, campaign_id, contact_id, m).await,
            _ => Ok(None),
        };

        let action_result = match result {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("milestone action failed: {} - {}", m.name, e);
                None
            }
        };

        record_achieved(&state.db, &m.id, campaign_id, contact_id, action_result).await?;
        triggered.push((m.name.clone(), m.action_type.clone()));
    }

    Ok(triggered)
}

/// Award a coupon code
async fn fire_award_coupon(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
    contact_id: &Uuid,
    milestone: &CampaignMilestone,
) -> Result<Option<Value>, AppError> {
    let coupon_code = format!("MS-{:06x}", Uuid::new_v4().as_u128() % 0xFFFFFF);
    let value = milestone
        .action_config
        .get("value")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    // campaign_wins has no `coupon_code` / `is_redeemed`: the real columns are
    // prize_id (NOT NULL), prize_label, prize_type and redemption_code — the same
    // shape prize_draw and the scratch card write. prize_id carries the milestone
    // identity so the win is traceable back to the milestone that produced it.
    sqlx::query(
        r#"INSERT INTO campaign_wins
             (contact_id, campaign_id, prize_id, prize_label, prize_type, redemption_code)
           VALUES ($1, $2, $3, $4, 'coupon', $5)"#,
    )
    .bind(contact_id)
    .bind(campaign_id)
    .bind(format!("milestone:{}", milestone.id))
    .bind(format!("Milestone: {} - ${} coupon", milestone.name, value))
    .bind(&coupon_code)
    .execute(pool)
    .await
    .map_err(AppError::Database)?;

    // TELL THE WINNER (David 2026-12-02: "when someone reaches a certain point they get the prize
    // email"). Measured before this: `milestone_engine` contained ZERO email calls — a threshold
    // wrote a `campaign_wins` row with a redemption code and the participant was never told. The
    // email is the campaign's OWN winner template (seeded per campaign, tenant-editable), rendered
    // here and queued as `campaign_custom`, so the words are the tenant's.
    if let Ok(Some(row)) = sqlx::query(
        "SELECT ct.email, ct.first_name, c.name AS campaign_name, c.account_id
         FROM contacts ct, campaigns c
         WHERE ct.id = $1 AND c.id = $2",
    )
    .bind(contact_id)
    .bind(campaign_id)
    .fetch_optional(pool)
    .await
    {
        use sqlx::Row;
        let email: Option<String> = row.get("email");
        if let Some(to) = email.filter(|e| !e.trim().is_empty()) {
            let first_name: Option<String> = row.get("first_name");
            let campaign_name: String = row.get("campaign_name");
            let account_id: uuid::Uuid = row.get("account_id");
            let deadline = chrono::Utc::now() + chrono::Duration::days(14);
            let mut vars = json!({
                "first_name": first_name.unwrap_or_else(|| "Friend".to_string()),
                "campaign_name": campaign_name,
                "prize_name": milestone.name,
                "reward_code": coupon_code,
                "consolation_code": "",
                "winner_claim_deadline": deadline.format("%Y-%m-%d").to_string(),
                "brand_name": crate::email::APP_NAME,
                "support_email": "",
            });
            let rendered = crate::campaign_emails::resolve(
                pool,
                *campaign_id,
                crate::campaign_emails::T_WINNER,
            )
            .await
            .ok()
            .flatten();
            let (subject, body) = match rendered {
                Some((s, b, _)) => (
                    crate::campaign_emails::render(&s, &vars),
                    crate::campaign_emails::render(&b, &vars),
                ),
                None => (
                    format!("You reached {} — {}", milestone.points_required, milestone.name),
                    format!(
                        "Hi {},\n\nYou reached {} points in {} and won {}.\nYour code: {}\nClaim it by {}.\n\n— {}",
                        vars["first_name"].as_str().unwrap_or("Friend"),
                        milestone.points_required,
                        vars["campaign_name"].as_str().unwrap_or("the campaign"),
                        milestone.name,
                        coupon_code,
                        vars["winner_claim_deadline"].as_str().unwrap_or(""),
                        crate::email::APP_NAME
                    ),
                ),
            };
            if let Some(obj) = vars.as_object_mut() {
                obj.insert("subject".into(), json!(subject));
                obj.insert("body".into(), json!(body));
            }
            if let Err(e) = crate::email_queue::schedule_email(
                pool,
                account_id,
                &to,
                "campaign_custom",
                &vars,
                chrono::Utc::now(),
            )
            .await
            {
                tracing::warn!(%to, "milestone prize email could not be queued: {e}");
            }
        }
    }

    Ok(Some(json!({
        "coupon_code": coupon_code,
        "value": value,
        "prize_id": format!("milestone:{}", milestone.id),
    })))
}

/// Grant bonus entries/spins
async fn fire_bonus_entry(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
    contact_id: &Uuid,
    milestone: &CampaignMilestone,
) -> Result<Option<Value>, AppError> {
    let spin_count = milestone
        .action_config
        .get("spin_count")
        .and_then(|v| v.as_i64())
        .unwrap_or(1);

    // `entries` has no source/is_bonus columns — the milestone provenance goes in
    // the answers jsonb, which is where every other entry writer keeps its
    // metadata. A bonus spin is a real entry row, so it shows up in analytics and
    // in the campaign's entry stream rather than being an invisible counter.
    // A bonus entry is a lead too, so it is gated by the campaign owner's plan allowance
    // (kanban t_8dfcd0a2) before the first one is written.
    crate::features::enforce_lead_limit_for_campaign(pool, *campaign_id).await?;
    for _ in 0..spin_count {
        sqlx::query(
            r#"INSERT INTO entries (contact_id, campaign_id, answers)
               VALUES ($1, $2, $3::jsonb)"#,
        )
        .bind(contact_id)
        .bind(campaign_id)
        .bind(
            json!({
                "source": "milestone",
                "is_bonus": true,
                "milestone": milestone.name,
                "milestone_id": milestone.id,
            })
            .to_string(),
        )
        .execute(pool)
        .await
        .map_err(AppError::Database)?;
    }

    Ok(Some(json!({"bonus_entries": spin_count})))
}

/// Email the contact who reached the milestone (David, 2027-01-02).
///
/// Subject and body come from `action_config` (`subject`, `body`); `{{first_name}}`, `{{name}}`,
/// `{{campaign}}`, `{{milestone}}` and `{{points}}` are replaced from the row. The body is PLAIN
/// TEXT — it is escaped and split into paragraphs, so whatever the operator typed arrives as text.
/// Sent through `delivery::sender::send_email`: the workspace's OWN provider only (no platform
/// sender fallback — a workspace with none gets the refusal recorded on the achieved row).
async fn fire_email_action(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
    contact_id: &Uuid,
    milestone: &CampaignMilestone,
) -> Result<Option<Value>, AppError> {
    let cfg = &milestone.action_config;
    let subject_tpl = cfg
        .get("subject")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let body_tpl = cfg
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if subject_tpl.is_empty() && body_tpl.is_empty() {
        return Ok(None);
    }

    let Some(account_id) =
        sqlx::query_scalar::<_, Uuid>("SELECT account_id FROM campaigns WHERE id = $1")
            .bind(campaign_id)
            .fetch_optional(pool)
            .await
            .map_err(AppError::Database)?
    else {
        return Ok(None);
    };
    let campaign_name: String =
        sqlx::query_scalar("SELECT coalesce(name, '') FROM campaigns WHERE id = $1")
            .bind(campaign_id)
            .fetch_optional(pool)
            .await
            .map_err(AppError::Database)?
            .unwrap_or_default();

    let who: Option<(Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT email, first_name, last_name FROM contacts WHERE id = $1")
            .bind(contact_id)
            .fetch_optional(pool)
            .await
            .map_err(AppError::Database)?;
    let Some((email, first, last)) = who else {
        return Ok(Some(json!({ "skipped": "no contact row" })));
    };
    let Some(email) = email
        .map(|e| e.trim().to_string())
        .filter(|e| e.contains('@'))
    else {
        return Ok(Some(json!({ "skipped": "contact has no email address" })));
    };

    let first = first.unwrap_or_default().trim().to_string();
    let last = last.unwrap_or_default().trim().to_string();
    let full = format!("{first} {last}").trim().to_string();
    let vars = json!({
        "first_name": first,
        "last_name": last,
        "name": if full.is_empty() { "there".to_string() } else { full },
        "campaign": campaign_name,
        "milestone": milestone.name,
        "points": milestone.points_required,
    });
    let subject = crate::delivery::sender::render_template(&subject_tpl, &vars);
    let body = crate::delivery::sender::render_template(&body_tpl, &vars);
    let subject = if subject.trim().is_empty() {
        format!("{} — you reached {}", campaign_name, milestone.name)
    } else {
        subject
    };
    let html = body
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            format!(
                "<p>{}</p>",
                crate::branding::escape_html(p).replace('\n', "<br>")
            )
        })
        .collect::<Vec<_>>()
        .join("");

    match crate::delivery::sender::send_email(pool, account_id, &email, &subject, &html).await {
        Ok(()) => Ok(Some(json!({ "emailed": email, "subject": subject }))),
        Err(e) => Ok(Some(json!({ "emailed": email, "error": e }))),
    }
}

/// Fire a webhook (fire-and-forget)
///
/// The URL is TENANT/ADMIN-settable (`campaign_milestones.action_config.url`), so it passes the
/// platform's outbound-webhook gate first — this was the one production webhook site the
/// outbound-webhook sweep missed (kanban t_52b93eb7 / t_f3c75b2a) — and it uses the shared client
/// that follows no redirects.
async fn fire_webhook_action(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
    contact_id: &Uuid,
    milestone: &CampaignMilestone,
) -> Result<Option<Value>, AppError> {
    let url = milestone
        .action_config
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    if url.is_empty() {
        return Ok(None);
    }

    let body = json!({
        "event": "milestone_reached",
        "campaign_id": campaign_id,
        "contact_id": contact_id,
        "milestone": milestone.name,
        "points_required": milestone.points_required,
        "action_type": milestone.action_type,
        "config": milestone.action_config,
    });

    let account_id: Option<Uuid> =
        sqlx::query_scalar("SELECT account_id FROM campaigns WHERE id = $1")
            .bind(campaign_id)
            .fetch_optional(pool)
            .await
            .map_err(AppError::Database)?;

    let Some(account_id) = account_id else {
        return Ok(None);
    };

    if !crate::security::webhook_security::outbound_webhook_allowed(pool, &account_id, url).await {
        return Ok(Some(json!({ "webhook_target": url, "refused": true })));
    }

    let Some(client) = crate::security::webhook_security::delivery_client() else {
        return Ok(None);
    };

    // Fire and forget ??? spawn a task
    let _ = client.post(url).json(&body).send().await;

    Ok(Some(json!({ "webhook_target": url })))
}

// ===== Admin CRUD for milestones (used by handlers) =====

#[derive(serde::Deserialize)]
pub struct CreateMilestoneInput {
    pub name: String,
    pub description: Option<String>,
    pub points_required: i32,
    pub action_type: String,
    pub action_config: Value,
    pub is_repeatable: Option<bool>,
    pub max_repeats: Option<i32>,
    pub cooldown_hours: Option<i32>,
}

#[derive(serde::Deserialize)]
pub struct UpdateMilestoneInput {
    pub name: Option<String>,
    pub description: Option<String>,
    pub points_required: Option<i32>,
    pub action_type: Option<String>,
    pub action_config: Option<Value>,
    pub is_repeatable: Option<bool>,
    pub max_repeats: Option<i32>,
    pub cooldown_hours: Option<i32>,
    pub is_active: Option<bool>,
}

pub async fn create_milestone(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
    input: &CreateMilestoneInput,
) -> Result<CampaignMilestone, AppError> {
    let id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO campaign_milestones
           (id, campaign_id, name, description, points_required, action_type, action_config,
            is_repeatable, max_repeats, cooldown_hours)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"#,
    )
    .bind(id)
    .bind(campaign_id)
    .bind(&input.name)
    .bind(&input.description)
    .bind(input.points_required)
    .bind(&input.action_type)
    .bind(&input.action_config)
    .bind(input.is_repeatable.unwrap_or(false))
    .bind(input.max_repeats)
    .bind(input.cooldown_hours)
    .execute(pool)
    .await
    .map_err(AppError::Database)?;

    let milestone =
        sqlx::query_as::<_, CampaignMilestone>("SELECT * FROM campaign_milestones WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
            .map_err(AppError::Database)?;

    Ok(milestone)
}

/// Update a milestone that BELONGS to `campaign_id`.
///
/// SECURITY (kanban t_27e3e083): the same arm as the quiz-question CRUD. The handler resolved the
/// campaign under the caller's account and then threw the scope away (`let _campaign = …`), so the
/// UPDATE bound only `id` and a tenant owning campaign X could PUT
/// `/campaigns/X/milestones/{id}` with another tenant's milestone id and rewrite it. Foreign or
/// absent id -> `None`, which the handler answers with 404.
pub async fn update_milestone(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
    milestone_id: &Uuid,
    input: &UpdateMilestoneInput,
) -> Result<Option<CampaignMilestone>, AppError> {
    // One complete compile-time statement (gate rule 5d / class 14, kanban t_563a3f10): the old
    // builder pushed `"col = ${n}"` pieces and joined them at run time. Every column now sits at a
    // FIXED slot wrapped in COALESCE($n, col), so a NULL bind leaves the column alone — the same
    // outcome the builder had, with the statement visible at the call site.
    if input.name.is_none()
        && input.description.is_none()
        && input.points_required.is_none()
        && input.action_type.is_none()
        && input.action_config.is_none()
        && input.is_repeatable.is_none()
        && input.max_repeats.is_none()
        && input.cooldown_hours.is_none()
        && input.is_active.is_none()
    {
        return Err(AppError::BadRequest("No fields to update".to_string()));
    }

    let updated = sqlx::query(
        "UPDATE campaign_milestones SET
            name = COALESCE($1, name),
            description = COALESCE($2, description),
            points_required = COALESCE($3, points_required),
            action_type = COALESCE($4, action_type),
            action_config = COALESCE($5, action_config),
            is_repeatable = COALESCE($6, is_repeatable),
            max_repeats = COALESCE($7, max_repeats),
            cooldown_hours = COALESCE($8, cooldown_hours),
            is_active = COALESCE($9, is_active),
            updated_at = now()
         WHERE id = $10 AND campaign_id = $11",
    )
    .bind(&input.name)
    .bind(&input.description)
    .bind(input.points_required)
    .bind(&input.action_type)
    .bind(&input.action_config)
    .bind(input.is_repeatable)
    .bind(input.max_repeats)
    .bind(input.cooldown_hours)
    .bind(input.is_active)
    .bind(milestone_id)
    .bind(campaign_id)
    .execute(pool)
    .await
    .map_err(AppError::Database)?;

    // The UPDATE carries the campaign predicate, so rows_affected == 0 means the id is not in THIS
    // campaign: foreign, absent, or a milestone the caller owns under another campaign. Never read
    // it back, never report success.
    if updated.rows_affected() == 0 {
        return Ok(None);
    }

    // `fetch_optional`, not `fetch_one` (kanban t_be9344c9, arm (a)): the UPDATE proved the row was
    // there, but a row deleted between the UPDATE and this read would make `fetch_one` a
    // `RowNotFound` — a 500 for a row that is simply gone. The missing-row read answers the fleet's
    // 404, the same refusal the `rows_affected() == 0` arm above gives.
    let milestone =
        sqlx::query_as::<_, CampaignMilestone>("SELECT * FROM campaign_milestones WHERE id = $1")
            .bind(milestone_id)
            .fetch_optional(pool)
            .await
            .map_err(AppError::Database)?
            .ok_or_else(|| AppError::NotFound("Milestone not found".to_string()))?;

    Ok(Some(milestone))
}

/// Delete a milestone that BELONGS to `campaign_id` (same arm as the quiz-question DELETE).
/// `false` = nothing matched (foreign or absent id) and the handler answers 404.
pub async fn delete_milestone(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
    milestone_id: &Uuid,
) -> Result<bool, AppError> {
    let result = sqlx::query("DELETE FROM campaign_milestones WHERE id = $1 AND campaign_id = $2")
        .bind(milestone_id)
        .bind(campaign_id)
        .execute(pool)
        .await
        .map_err(AppError::Database)?;
    Ok(result.rows_affected() == 1)
}

pub async fn list_milestones(
    pool: &sqlx::PgPool,
    campaign_id: &Uuid,
) -> Result<Vec<CampaignMilestone>, AppError> {
    let milestones = sqlx::query_as::<_, CampaignMilestone>(
        r#"SELECT id, campaign_id, name, description, points_required,
                  action_type, action_config, is_repeatable, max_repeats,
                  cooldown_hours, is_active, sort_order, created_at
           FROM campaign_milestones
           WHERE campaign_id = $1
           ORDER BY sort_order ASC, points_required ASC"#,
    )
    .bind(campaign_id)
    .fetch_all(pool)
    .await
    .map_err(AppError::Database)?;
    Ok(milestones)
}
