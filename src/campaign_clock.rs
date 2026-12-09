//! Campaign clock — the three lifecycle emails that need a date to fire against.
//!
//! WHY THIS MODULE EXISTS (2026-12-02, David's PerkZilla parity list): a viral campaign needs
//! three timed emails — a midpoint boost, a 24-hour last chance, and a wrap-up after close. Before
//! this module `campaigns` had NO start or end date at all, so those triggers had nothing to fire
//! against and the email component of a campaign was one (entry confirmation) of six.
//!
//! DESIGN
//!   * The clock is a scanner, not a timer per campaign: one query finds campaigns whose window has
//!     a due trigger, so a campaign created five minutes ago behaves exactly like one that has been
//!     running for a month, and a restart loses nothing.
//!   * Firing is recorded in `campaign_email_fires` (PK campaign_id + trigger). The row is inserted
//!     AFTER the emails are queued and carries `sent_count`, so the ledger is also the answer to
//!     "did the last-chance mail go out, and to how many people?".
//!   * Delivery goes through the EXISTING queue (`email_queue::schedule_email` → `pending_emails`),
//!     which the app's own ticker drains every 30 s with its retry policy. This module never talks
//!     to a provider directly; per-campaign sender identity and provider choice stay in the one
//!     delivery seam.
//!   * A campaign with no `starts_at` uses `created_at` as the window start, so the midpoint trigger
//!     still works for campaigns created before the columns existed.
//!
//! NOT DONE HERE (deliberately, module by module): the wrap-up mail goes to every entrant; excluding
//! the actual winner needs the draw to mark one, which belongs to the winner module. Per-campaign
//! sender identity (from_name / from_email / reply_to, SMTP or Mailgun key) belongs to the email
//! settings module and is not invented here.

use crate::email_queue;
use crate::state::AppState;
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;

/// The three triggers, in the order a campaign hits them.
pub const TRIGGER_MIDPOINT: &str = "midpoint_boost";
pub const TRIGGER_LAST_CHANCE: &str = "last_chance";
pub const TRIGGER_WRAP_UP: &str = "wrap_up";

struct ClockCampaign {
    id: Uuid,
    account_id: Uuid,
    name: String,
    slug: String,
    window_start: DateTime<Utc>,
    ends_at: DateTime<Utc>,
}

/// Start the scanner. 5-minute cadence: the tightest thing it must catch is a 24-hour boundary, and
/// a campaign page load must never wait on this.
pub fn spawn_campaign_clock(state: AppState) {
    crate::db::spawn_service(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(300));
        interval.tick().await; // first tick completes immediately
        loop {
            interval.tick().await;
            match run_once(&state).await {
                Ok(0) => {}
                Ok(n) => tracing::info!("campaign clock queued {n} lifecycle email(s)"),
                Err(e) => tracing::warn!("campaign clock pass failed: {e}"),
            }
        }
    });
}

/// One pass over every live campaign. Returns how many emails were queued.
pub async fn run_once(state: &AppState) -> Result<usize, String> {
    let rows = sqlx::query(
        r#"-- Only campaigns with a closing date can have a due trigger, and only live ones should
           -- mail: a paused/draft campaign must not tell people it is halfway through.
           SELECT id, account_id, name, slug,
                  COALESCE(starts_at, created_at) AS window_start,
                  ends_at
           FROM campaigns
           WHERE ends_at IS NOT NULL AND status = 'active'"#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("campaign clock query: {e}"))?;

    let now = Utc::now();
    let mut queued = 0usize;

    for row in rows {
        // `ends_at` is NULLABLE in schema even though this statement filters it — the gate judges
        // the COLUMN, not the WHERE clause, and it is right: a panic=abort build must never decode
        // a column that can be NULL as a non-Option. Decode the Option and skip a row that lost its
        // date to a concurrent edit.
        let Some(ends_at) = row.get::<Option<DateTime<Utc>>, _>("ends_at") else {
            continue;
        };
        let c = ClockCampaign {
            id: row.get("id"),
            account_id: row.get("account_id"),
            name: row.get("name"),
            slug: row.get("slug"),
            window_start: row.get("window_start"),
            ends_at,
        };

        for trigger in due_triggers(&c, now) {
            let already: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM campaign_email_fires WHERE campaign_id = $1 AND trigger = $2)",
            )
            .bind(c.id)
            .bind(trigger)
            .fetch_one(&state.db)
            .await
            .map_err(|e| format!("campaign clock ledger read: {e}"))?;
            if already {
                continue;
            }

            let sent = fire(state, &c, trigger).await?;
            sqlx::query(
                "INSERT INTO campaign_email_fires (campaign_id, trigger, fired_at, sent_count)
                 VALUES ($1, $2, now(), $3)
                 ON CONFLICT (campaign_id, trigger) DO NOTHING",
            )
            .bind(c.id)
            .bind(trigger)
            .bind(sent as i32)
            .execute(&state.db)
            .await
            .map_err(|e| format!("campaign clock ledger write: {e}"))?;

            tracing::info!(
                campaign = %c.slug,
                trigger,
                recipients = sent,
                "campaign clock fired"
            );
            queued += sent as usize;
        }
    }

    Ok(queued)
}

/// Which triggers are due for this campaign and this instant. Pure, so it is what a test asserts.
fn due_triggers(c: &ClockCampaign, now: DateTime<Utc>) -> Vec<&'static str> {
    let mut due = Vec::new();
    if now >= c.ends_at {
        due.push(TRIGGER_WRAP_UP);
        return due; // closed: the earlier nudges are moot
    }
    if now >= c.ends_at - Duration::hours(24) {
        due.push(TRIGGER_LAST_CHANCE);
        return due;
    }
    let span = c.ends_at - c.window_start;
    if span > Duration::zero() && now >= c.window_start + span / 2 {
        due.push(TRIGGER_MIDPOINT);
    }
    due
}

/// Queue the trigger's mail to every entrant of the campaign. Returns the number queued.
async fn fire(state: &AppState, c: &ClockCampaign, trigger: &str) -> Result<u32, String> {
    let template = match trigger {
        TRIGGER_MIDPOINT => "campaign_midpoint_boost",
        TRIGGER_LAST_CHANCE => "campaign_last_chance",
        _ => "campaign_wrap_up",
    };

    let share_link = format!("{}/play/{}", crate::email::APP_URL, c.slug);
    let brand = crate::email::APP_NAME;

    // One row per person: DISTINCT ON the contact, with their points for this campaign.
    let people = sqlx::query(
        r#"SELECT DISTINCT ON (ct.id) ct.id, ct.email, ct.first_name,
                  COALESCE(b.points_balance, 0) AS points
           FROM entries e
           JOIN contacts ct ON ct.id = e.contact_id
           LEFT JOIN campaign_points_balance b
                  ON b.campaign_id = e.campaign_id AND b.contact_id = ct.id
           WHERE e.campaign_id = $1 AND ct.email IS NOT NULL AND ct.email <> ''
           ORDER BY ct.id"#,
    )
    .bind(c.id)
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("campaign clock recipients: {e}"))?;

    let mut sent = 0u32;
    for p in people {
        let email: String = p.get("email");
        let first_name: Option<String> = p.get("first_name");
        let points: i32 = p.get("points");
        let vars = json!({
            "first_name": first_name.unwrap_or_else(|| "Friend".to_string()),
            "campaign_name": c.name,
            "share_link": share_link,
            "referral_link": share_link,
            "total_entries": points,
            "brand_name": brand,
            // Empty until the wrap-up module learns the real consolation code; a blank line beats
            // mailing the literal braces.
            "consolation_code": ""
        });
        // A tenant's own row for this trigger wins: it is what they edited in the console. It is
        // rendered here and queued as the generic `campaign_custom` type, whose global subject/body
        // are literally `{{subject}}` / `{{body}}` — so the words that leave the building are the
        // tenant's, without a second template lookup path.
        let rendered = crate::campaign_emails::resolve(&state.db, c.id, trigger).await;
        let (kind, payload) = match rendered {
            Ok(Some((subject_tpl, body_tpl, _from))) => {
                let mut v = vars.clone();
                if let Some(obj) = v.as_object_mut() {
                    obj.insert(
                        "subject".into(),
                        json!(crate::campaign_emails::render(&subject_tpl, &vars)),
                    );
                    obj.insert(
                        "body".into(),
                        json!(crate::campaign_emails::render(&body_tpl, &vars)),
                    );
                }
                ("campaign_custom", v)
            }
            _ => (template, vars.clone()),
        };
        match email_queue::schedule_email(
            &state.db,
            c.account_id,
            &email,
            kind,
            &payload,
            Utc::now(),
        )
        .await
        {
            Ok(_) => sent += 1,
            Err(e) => {
                tracing::warn!(campaign = %c.slug, %email, "campaign clock queue failed: {e}")
            }
        }
    }
    Ok(sent)
}

/// PUT /api/v1/campaigns/{slug}/schedule — set (or clear) the campaign's clock.
///
/// A dedicated route instead of widening the campaign create/update body: the create insert binds
/// sixteen numbered parameters and the update path is shared with the console's whole editor; a
/// two-field write that owns its own validation is the smaller, safer surface, and it is the one
/// the schedule card calls.
#[derive(serde::Deserialize)]
pub struct ScheduleBody {
    #[serde(default)]
    pub starts_at: Option<chrono::DateTime<Utc>>,
    #[serde(default)]
    pub ends_at: Option<chrono::DateTime<Utc>>,
}

pub async fn set_schedule(
    state: axum::extract::State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    axum::extract::Path(slug): axum::extract::Path<String>,
    axum::Json(body): axum::Json<ScheduleBody>,
) -> Result<axum::Json<serde_json::Value>, crate::error::AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    if let (Some(s), Some(e)) = (body.starts_at, body.ends_at) {
        if e <= s {
            return Err(crate::error::AppError::BadRequest(
                "The closing date must be after the start date.".to_string(),
            ));
        }
    }
    if let Some(e) = body.ends_at {
        if e <= Utc::now() {
            return Err(crate::error::AppError::BadRequest(
                "The closing date is already in the past — the clock would fire every trigger at once."
                    .to_string(),
            ));
        }
    }
    sqlx::query(
        // `campaigns` has no `updated_at` column — writing one answered 500 ("column updated_at
        // of relation campaigns does not exist"). The schedule is the two dates; that is all.
        "UPDATE campaigns SET starts_at = $2, ends_at = $3 WHERE id = $1",
    )
    .bind(campaign.id)
    .bind(body.starts_at)
    .bind(body.ends_at)
    .execute(&state.db)
    .await?;
    Ok(axum::Json(json!({
        "campaign": campaign.slug,
        "starts_at": body.starts_at,
        "ends_at": body.ends_at,
    })))
}

/// POST /api/v1/campaigns/{slug}/clock/run — operator-triggered pass for ONE campaign.
///
/// Why an operator door: the scanner runs on a 5-minute timer in production, but an operator who
/// sets a closing date 10 minutes out must be able to fire the sequence now, and a proof of this
/// module must not wait for a timer. It runs the SAME `run_once` — no second code path.
pub async fn run_clock_now(
    state: axum::extract::State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    axum::extract::Path(slug): axum::extract::Path<String>,
) -> Result<axum::Json<serde_json::Value>, crate::error::AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    // Warm the due campaigns only for this account: run_once is global, so run it and then report
    // this campaign's ledger, which is the part the operator asked about.
    run_once(&state)
        .await
        .map_err(crate::error::AppError::Internal)?;
    let fired: Vec<(String, i32)> = sqlx::query_as(
        "SELECT trigger, sent_count FROM campaign_email_fires WHERE campaign_id = $1 ORDER BY fired_at",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    Ok(axum::Json(json!({
        "campaign": campaign.slug,
        "fired": fired.into_iter().map(|(t, n)| json!({"trigger": t, "sent": n})).collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camp(start: DateTime<Utc>, end: DateTime<Utc>) -> ClockCampaign {
        ClockCampaign {
            id: Uuid::nil(),
            account_id: Uuid::nil(),
            name: "c".into(),
            slug: "c".into(),
            window_start: start,
            ends_at: end,
        }
    }

    #[test]
    fn midpoint_fires_at_half_the_window_not_before() {
        let start = Utc::now() - Duration::days(2);
        let end = Utc::now() + Duration::days(2); // 4-day window, halfway = now
        let c = camp(start, end);
        assert!(due_triggers(&c, Utc::now()).contains(&TRIGGER_MIDPOINT));
        assert!(!due_triggers(&c, start + Duration::hours(1)).contains(&TRIGGER_MIDPOINT));
    }

    #[test]
    fn last_chance_wins_over_midpoint_inside_24h() {
        let now = Utc::now();
        let c = camp(now - Duration::days(3), now + Duration::hours(2));
        assert_eq!(due_triggers(&c, now), vec![TRIGGER_LAST_CHANCE]);
    }

    #[test]
    fn closed_campaign_only_wraps_up() {
        let now = Utc::now();
        let c = camp(now - Duration::days(3), now - Duration::minutes(1));
        assert_eq!(due_triggers(&c, now), vec![TRIGGER_WRAP_UP]);
    }
}
