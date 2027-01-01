//! The Redirects panel's API — the ONE writer of `campaign_redirects` (kanban t_0e525c6f).
//!
//! Three routes, all tenant-scoped on the caller's own account (a foreign campaign is a 404, exactly
//! as `campaign_for_caller` and the prize-pool handler answer):
//!
//! * `GET    /api/v1/campaigns/:slug/redirects`          — the rule list + everything the editor needs
//!   to offer choices (questions and their options, wheel segments, outcomes) + what happens when
//!   nothing matches (the "fallback chain" shown under the list).
//! * `PUT    /api/v1/campaigns/:slug/redirects`          — replace the whole set, validated in words.
//! * `POST   /api/v1/campaigns/:slug/redirects/preview`  — "if a visitor did this, where do they go?"
//!   answered by the SAME matcher the play doors use (`campaign_redirects::resolve`), so the preview
//!   can never promise a destination the live door would not choose.
//!
//! Nothing here decides a destination at play time: the doors do that, after the entry is stored.

use crate::campaign_redirects::{self, RuleInput};
use crate::db::campaigns::Campaign;
use crate::error::AppError;
use crate::handlers::campaigns::campaign_for_caller;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

/// The page a visitor lands on, and the page a redirect must never loop back to.
fn play_path(campaign: &Campaign) -> String {
    crate::campaign_paths::public_path(&campaign.r#type, &campaign.slug)
}

/// The prize pool, as the segment chooser needs it: `[{id, label, prize_type}]`.
fn segments(campaign: &Campaign) -> Vec<Value> {
    campaign
        .config
        .get("prize_pool")
        .and_then(|p| p.get("prizes"))
        .and_then(Value::as_array)
        .map(|prizes| {
            prizes
                .iter()
                .filter_map(|p| {
                    let id = p.get("id").and_then(Value::as_str)?.trim();
                    if id.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "id": id,
                        "label": p.get("label").and_then(Value::as_str).unwrap_or(id),
                        "prize_type": p.get("prize_type").and_then(Value::as_str).unwrap_or("prize"),
                    }))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `campaigns.tenant_id` — the row's tenant, used for the INSERT (the trigger sets it too; binding it
/// explicitly keeps the NOT NULL honest for a service-context write).
async fn campaign_tenant_id(state: &AppState, campaign_id: &Uuid) -> Result<Uuid, AppError> {
    sqlx::query_scalar::<_, Uuid>("SELECT tenant_id FROM campaigns WHERE id = $1")
        .bind(campaign_id)
        .fetch_one(&state.db)
        .await
        .map_err(|e| AppError::Internal(format!("Failed to read campaign tenant: {e}")))
}

/// The workspace redirect that already exists for this campaign's workspace (the next fallback after
/// the campaign's own default). Best-effort: no workspace, or one with no redirect, is normal.
async fn workspace_url(state: &AppState, campaign: &Campaign) -> Option<String> {
    let workspace_id = campaign.workspace_id?;
    let found: Option<Option<String>> = sqlx::query_scalar(
        "SELECT redirect_url FROM workspaces WHERE id = $1 AND redirect_url IS NOT NULL",
    )
    .bind(workspace_id)
    .fetch_optional(&state.db)
    .await
    .ok();
    found.flatten()
}

fn delivery_redirect(delivery_config: &Value, arm: &str) -> Option<String> {
    delivery_config
        .get(arm)
        .and_then(|a| a.get("redirect"))
        .and_then(|r| r.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
}

/// The whole editor payload — used by GET, and again after a save so the console renders what the
/// database actually holds rather than what it sent.
async fn editor_payload(state: &AppState, campaign: &Campaign) -> Result<Value, AppError> {
    let rules = campaign_redirects::load(&state.db, &campaign.id)
        .await
        .map_err(|e| AppError::Internal(format!("Failed to read redirect rules: {e}")))?;

    let questions = crate::db::questions_answers::get_campaign_questions(&state.db, &campaign.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|q| {
            let options = q
                .options
                .as_ref()
                .and_then(Value::as_array)
                .map(|opts| {
                    opts.iter()
                        .filter_map(|o| match o {
                            // An option is the string the play page posts, so the rule stores the
                            // same string the server will later compare (see play.html).
                            Value::String(s) => Some(json!({ "label": s, "value": s })),
                            Value::Object(map) => {
                                let value = map
                                    .get("value")
                                    .and_then(Value::as_str)
                                    .or_else(|| map.get("label").and_then(Value::as_str))
                                    .or_else(|| map.get("text").and_then(Value::as_str))
                                    .map(str::trim)
                                    .filter(|v| !v.is_empty())?;
                                Some(json!({
                                    "label": map.get("label").and_then(Value::as_str).unwrap_or(value),
                                    "value": value,
                                }))
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            json!({
                "id": q.id,
                "text": q.question_text,
                "kind": q.question_type,
                "options": options,
            })
        })
        .collect::<Vec<_>>();

    let rules_json: Vec<Value> = rules
        .iter()
        .map(|r| {
            json!({
                "id": r.id,
                "rule_kind": r.rule_kind,
                "match": r.match_rule,
                "url": r.url,
                "priority": r.priority,
                "is_active": r.is_active,
                "description": campaign_redirects::describe(&r.rule_kind, &r.match_rule),
            })
        })
        .collect();

    let workspace_url = workspace_url(state, campaign).await;

    Ok(json!({
        "campaign": {
            "id": campaign.id,
            "name": campaign.name,
            "slug": campaign.slug,
            "type": campaign.r#type,
            "play_path": play_path(campaign),
            "is_spin": matches!(campaign.r#type.as_str(), "spin_wheel" | "scratch_card"),
            "is_quiz": campaign.r#type == "quiz",
        },
        "rules": rules_json,
        "choices": {
            "kinds": campaign_redirects::KINDS,
            "outcomes": campaign_redirects::OUTCOMES,
            "questions": questions,
            "segments": segments(campaign),
        },
        "fallback": {
            "delivery_win": delivery_redirect(&campaign.delivery_config, "on_win"),
            "delivery_lose": delivery_redirect(&campaign.delivery_config, "on_lose"),
            "campaign": campaign.config.get("redirect_url").and_then(Value::as_str).filter(|u| !u.is_empty()),
            "workspace": workspace_url,
            "result_screen": true,
        },
    }))
}

/// GET /api/v1/campaigns/{slug}/redirects
pub async fn get_redirects(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    Ok(Json(editor_payload(&state, &campaign).await?))
}

#[derive(Debug, Deserialize)]
pub struct ReplaceBody {
    #[serde(default)]
    pub rules: Vec<RuleInput>,
}

/// PUT /api/v1/campaigns/{slug}/redirects — replace the campaign's whole rule set.
///
/// A refused rule answers 400 with the sentence that names what to fix (`Rule 2: An answer rule needs
/// a question…`); nothing is written unless EVERY rule is valid, so a half-saved set is impossible.
pub async fn replace_redirects(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
    Json(body): Json<ReplaceBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    if body.rules.len() > 200 {
        return Err(AppError::BadRequest(
            "That is more redirect rules than a campaign can hold (200). Remove some first."
                .to_string(),
        ));
    }
    let validated = campaign_redirects::validate_set(&body.rules, &play_path(&campaign))
        .map_err(AppError::BadRequest)?;
    let tenant_id = campaign_tenant_id(&state, &campaign.id).await?;
    campaign_redirects::replace(&state.db, &campaign.id, &tenant_id, &validated)
        .await
        .map_err(|e| AppError::Internal(format!("Failed to save redirect rules: {e}")))?;

    tracing::info!(
        "campaign redirects saved: campaign={} slug={} rules={} active={}",
        campaign.id,
        campaign.slug,
        validated.len(),
        validated.iter().filter(|r| r.is_active).count()
    );

    let mut payload = editor_payload(&state, &campaign).await?;
    payload["message"] = json!(format!(
        "Saved {} redirect rule{}.",
        validated.len(),
        if validated.len() == 1 { "" } else { "s" }
    ));
    Ok(Json(payload))
}

#[derive(Debug, Deserialize, Default)]
pub struct PreviewBody {
    pub question_id: Option<Uuid>,
    #[serde(default)]
    pub answer_value: String,
    #[serde(default)]
    pub score: f64,
    #[serde(default)]
    pub outcome: String,
    pub segment_id: Option<String>,
    #[serde(default)]
    pub total_spins: i32,
    /// Preview the rules as they are ON THE SCREEN (unsaved), so the operator can try a rule before
    /// saving it. When absent the stored set is previewed.
    #[serde(default)]
    pub rules: Option<Vec<RuleInput>>,
}

/// POST /api/v1/campaigns/{slug}/redirects/preview
///
/// The same matcher as the play doors, run on the stored rules (or on an unsaved draft set). The
/// answer names the rule that decided it, or says plainly that nothing matched and the result screen
/// would show.
pub async fn preview_redirect(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Json(body): Json<PreviewBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;

    let rules = match body.rules {
        Some(draft) => {
            let validated = campaign_redirects::validate_set(&draft, &play_path(&campaign))
                .map_err(AppError::BadRequest)?;
            validated
                .into_iter()
                .map(|v| campaign_redirects::Rule {
                    id: Uuid::nil(),
                    rule_kind: v.rule_kind,
                    match_rule: v.match_rule,
                    url: v.url,
                    priority: v.priority,
                    is_active: v.is_active,
                })
                .collect::<Vec<_>>()
        }
        None => campaign_redirects::load(&state.db, &campaign.id)
            .await
            .map_err(|e| AppError::Internal(format!("Failed to read redirect rules: {e}")))?,
    };

    let completion = campaign_redirects::Completion {
        answers: match (body.question_id, body.answer_value.trim()) {
            (Some(q), v) if !v.is_empty() => vec![(q, v.to_string())],
            _ => Vec::new(),
        },
        score_percent: body.score,
        outcome: body.outcome.trim().to_lowercase(),
        segment_id: body
            .segment_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        total_spins: body.total_spins,
    };

    let host = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_string();

    let matched = campaign_redirects::resolve(&rules, &completion);
    let destination =
        campaign_redirects::resolve_destination(&rules, &completion, &host, &play_path(&campaign));

    // A rule can match and still be sent elsewhere by the serve-time loop guard; say so rather than
    // showing a destination the operator did not type without explanation.
    let guarded = match (matched, destination.as_ref()) {
        (Some(rule), Some((url, _))) => &rule.url != url,
        _ => false,
    };

    Ok(Json(json!({
        "redirect_url": destination.as_ref().map(|(u, _)| u.clone()),
        "matched": matched.map(|r| json!({
            "rule_kind": r.rule_kind,
            "url": r.url,
            "description": campaign_redirects::describe(&r.rule_kind, &r.match_rule),
            "priority": r.priority,
        })),
        "loop_guard_applied": guarded,
        "fallback_shown": if destination.is_none() {
            json!("No rule matched, so the visitor sees the result screen (or the campaign's own delivery redirect, when one is configured).")
        } else {
            Value::Null
        },
    })))
}
