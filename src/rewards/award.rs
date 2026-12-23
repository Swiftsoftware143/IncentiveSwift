//! Award a bank reward to one person BY HAND (kanban t_3d47ac22).
//!
//! WHY: until now the reward bank had one payer — a spin-wheel segment carrying a `reward_id` (and,
//! later, a points tier). A contest winner or a voter could not be paid from the bank at all, so the
//! only ways a real card left the building were a spin win, a points redemption nobody had
//! configured, or the operator pressing "Test delivery".
//!
//! THIS IS ONE DOOR: [`award_to_contact`] resolves the recipient (an entry's own contact, a contact
//! id, or an email address), refuses to pay the same entry the same reward twice, and then calls
//! `rewards::delivery::issue` — the SAME atomic outbox every win uses (`reward_deliveries`, approval
//! threshold, stock cap, one sender). There is no second send path here: this module never sends
//! anything itself.
//!
//! Two callers share it: the REST door (`POST /api/v1/rewards/:id/award`) used by the Reward Bank
//! screen and the Judged-contests tally, and the MCP tool.

use crate::error::{ApiResult, AppError};
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::delivery::issue;
use super::{active_workspace, tenant};
use crate::access::claims::Claims;

/// Who the reward goes to and, when there is one, the contest entry it is paying for.
#[derive(Debug, Default, Clone)]
pub struct AwardRequest {
    pub contact_id: Option<Uuid>,
    pub email: Option<String>,
    pub campaign_id: Option<Uuid>,
    pub entry_id: Option<Uuid>,
}

/// The ONE award implementation. Callers: the REST handler below and the MCP tool.
pub async fn award_to_contact(
    state: &AppState,
    tenant_id: Uuid,
    workspace_id: Uuid,
    reward_id: Uuid,
    req: &AwardRequest,
    awarded_by: Option<&str>,
) -> Result<Value, AppError> {
    // The reward must be live in THIS account's bank — an inactive reward is a refusal, not a send.
    let reward_name: Option<String> = sqlx::query_scalar(
        "SELECT name FROM rewards WHERE id = $1 AND account_id = $2 AND is_active = true",
    )
    .bind(reward_id)
    .bind(tenant_id)
    .fetch_optional(&state.db)
    .await?;
    let Some(reward_name) = reward_name else {
        return Err(AppError::NotFound(
            "Reward not found or turned off in this reward bank".into(),
        ));
    };

    // An entry, when given, decides the recipient (its own contact), the campaign it belongs to —
    // and is paid once per reward. The entry's own campaign row proves it belongs to this account,
    // so the tally screen (which only holds the entry id) never has to pass the campaign.
    let mut entry_contact: Option<Uuid> = None;
    let mut campaign_id = req.campaign_id;
    if let Some(eid) = req.entry_id {
        let row = sqlx::query(
            "SELECT e.contact_id, e.campaign_id \
               FROM entries e JOIN campaigns c ON c.id = e.campaign_id \
              WHERE e.id = $1 AND c.account_id = $2",
        )
        .bind(eid)
        .bind(tenant_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("That entry is not in this account.".into()))?;
        let ec: Uuid = sqlx::Row::get(&row, "contact_id");
        let ec_campaign: Uuid = sqlx::Row::get(&row, "campaign_id");
        if let Some(given) = campaign_id {
            if given != ec_campaign {
                return Err(AppError::BadRequest(
                    "That entry is not in the campaign you named.".into(),
                ));
            }
        }
        campaign_id = Some(ec_campaign);
        if let Some(given) = req.contact_id {
            if given != ec {
                return Err(AppError::BadRequest(
                    "That entry belongs to a different contact.".into(),
                ));
            }
        }
        entry_contact = Some(ec);

        // Same entry + same reward, already paid (or on its way): refuse, so a second press can
        // never pay a contest winner twice. A failed/denied/out-of-stock attempt is not a payment.
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT code FROM reward_deliveries \
              WHERE tenant_id = $1 AND entry_id = $2 AND reward_id = $3 \
                AND status NOT IN ('out_of_stock','denied','failed') \
              ORDER BY created_at DESC LIMIT 1",
        )
        .bind(tenant_id)
        .bind(eid)
        .bind(reward_id)
        .fetch_optional(&state.db)
        .await?;
        if let Some(code) = existing {
            return Err(AppError::Conflict(format!(
                "This entry was already given “{reward_name}” — code {code}."
            )));
        }
    }

    // A campaign with no entry must still belong to this account.
    if entry_contact.is_none() {
        if let Some(cid) = campaign_id {
            let found: Option<Uuid> =
                sqlx::query_scalar("SELECT id FROM campaigns WHERE id = $1 AND account_id = $2")
                    .bind(cid)
                    .bind(tenant_id)
                    .fetch_optional(&state.db)
                    .await?;
            if found.is_none() {
                return Err(AppError::BadRequest(
                    "That campaign is not in this account.".into(),
                ));
            }
        }
    }

    // The delivery row lands in the campaign's own workspace when it has one (the same bucket a
    // win in that campaign lands in), otherwise the caller's active workspace.
    let workspace_id = match campaign_id {
        Some(cid) => sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT workspace_id FROM campaigns WHERE id = $1 AND account_id = $2",
        )
        .bind(cid)
        .bind(tenant_id)
        .fetch_optional(&state.db)
        .await?
        .flatten()
        .unwrap_or(workspace_id),
        None => workspace_id,
    };

    // Resolve the recipient contact: the entry's own contact wins, then an explicit id, then email.
    let contact_id: Uuid = if let Some(cid) = entry_contact.or(req.contact_id) {
        let found: Option<Uuid> = sqlx::query_scalar("SELECT id FROM contacts WHERE id = $1")
            .bind(cid)
            .fetch_optional(&state.db)
            .await?;
        found.ok_or_else(|| AppError::NotFound("That contact does not exist.".into()))?
    } else {
        let email = req
            .email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .ok_or_else(|| {
                AppError::BadRequest(
                    "Give an email address (or pick a contact) to award this reward to.".into(),
                )
            })?;
        if !email.contains('@') {
            return Err(AppError::BadRequest(
                "That does not look like an email address.".into(),
            ));
        }
        match sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM contacts WHERE lower(email) = lower($1)",
        )
        .bind(email)
        .fetch_optional(&state.db)
        .await?
        {
            Some(id) => id,
            None => {
                sqlx::query_scalar(
                    "INSERT INTO contacts (email, first_seen_at, last_seen_at) \
                 VALUES ($1, now(), now()) RETURNING id",
                )
                .bind(email)
                .fetch_one(&state.db)
                .await?
            }
        }
    };

    let recipient_email: Option<String> =
        sqlx::query_scalar("SELECT email FROM contacts WHERE id = $1")
            .bind(contact_id)
            .fetch_optional(&state.db)
            .await?
            .flatten();

    // THE SAME OUTBOX every win uses: stock cap, approval threshold, one atomic claim, one sender.
    let issued = issue(
        state,
        tenant_id,
        workspace_id,
        reward_id,
        campaign_id,
        Some(contact_id),
        req.entry_id,
    )
    .await?;

    let status = issued
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    // One Hotel Savings Card per email address per 12 months (owner decision 2026-12-23): `issue`
    // answers `already_received` without writing a row or sending anything. The console door turns
    // that into a 409 whose sentence says so — a refusal, not a send.
    if status == "already_received" {
        let msg = issued
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("This email address already received a Hotel Savings Card in the last 12 months — only one card is allowed per email address every 12 months.")
            .to_string();
        return Err(AppError::Conflict(msg));
    }
    let code = issued
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    // Provenance on the row: who handed this out by hand (best effort — the reward is already
    // issued, so a stamp failure must not read as a failed award).
    if let Some(by) = awarded_by {
        let stamp = json!({ "awarded_by": by, "award_source": "operator" });
        if let Err(e) = sqlx::query(
            "UPDATE reward_deliveries SET rendered = rendered || $3::jsonb \
              WHERE tenant_id = $1 AND code = $2",
        )
        .bind(tenant_id)
        .bind(&code)
        .bind(stamp)
        .execute(&state.db)
        .await
        {
            tracing::warn!(error = %e, "reward award: could not stamp provenance on the delivery row");
        }
    }

    let who = recipient_email
        .clone()
        .unwrap_or_else(|| "that contact".to_string());
    let sentence = match status.as_str() {
        "sent" => format!("“{reward_name}” was sent to {who} — code {code}."),
        "already_received" => format!(
            "“{reward_name}” was not sent to {who} — they already received a Hotel Savings Card in the last 12 months."
        ),
        "awaiting_approval" => format!(
            "“{reward_name}” for {who} is waiting for your approval — approve it in Recent deliveries."
        ),
        "out_of_stock" => format!(
            "“{reward_name}” is out of stock — nothing was sent to {who}."
        ),
        "failed" => format!(
            "“{reward_name}” for {who} could not be sent — it will be retried and the error is in Recent deliveries."
        ),
        _ => format!("“{reward_name}” for {who} is {status} — code {code}."),
    };

    let mut out = issued.clone();
    out["awarded"] = json!(true);
    out["contact_id"] = json!(contact_id);
    out["recipient_email"] = json!(recipient_email);
    out["sentence"] = json!(sentence);
    Ok(out)
}

#[derive(Deserialize, Default)]
pub struct AwardBody {
    #[serde(default)]
    pub contact_id: Option<Uuid>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub campaign_id: Option<Uuid>,
    #[serde(default)]
    pub entry_id: Option<Uuid>,
}

/// POST /api/v1/rewards/:id/award — the operator gives this reward to this person.
pub async fn award_reward(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
    body: Option<Json<AwardBody>>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _) = active_workspace(&state, &claims, tid).await?;
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let req = AwardRequest {
        contact_id: b.contact_id,
        email: b.email,
        campaign_id: b.campaign_id,
        entry_id: b.entry_id,
    };
    let out = award_to_contact(
        &state,
        tid,
        workspace_id,
        id,
        &req,
        Some(claims.email.as_str()),
    )
    .await?;
    Ok(Json(out))
}
