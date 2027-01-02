//! Who is calling, when the caller is an invited TEAM MEMBER (David, 2027-01-02).
//!
//! A member's session carries the WORKSPACE owner as its tenant (so every tenant-scoped query and
//! RLS policy answers the workspace's rows unchanged) plus three extra token claims: `mbr` (the
//! member's own `accounts` id), `mrole` (their role) and `mlim` (their limits).
//!
//! The guard middleware (`security::team_guard`) verifies the role against the request and puts
//! this context in a task-local, so a limit can be enforced where the action happens:
//!   * `campaigns::create` sets `created_by` and counts the member's own campaigns (`max_campaigns`);
//!   * `sms_wallet::charge_text` records `member_id` and counts this month's spend (`monthly_credits`).
//! Outside a member's request the task-local is absent and nothing changes for the owner.

use uuid::Uuid;

/// One signed-in team member, already verified by the guard middleware.
#[derive(Debug, Clone)]
pub struct MemberCtx {
    pub member_id: Uuid,
    pub role: String,
    pub limits: serde_json::Value,
}

tokio::task_local! {
    static MEMBER: Option<MemberCtx>;
}

/// Scope one future to a member request.
pub async fn with_member<F: std::future::Future>(member: MemberCtx, fut: F) -> F::Output {
    MEMBER.scope(Some(member), fut).await
}

/// `None` for the workspace owner and for every non-session credential.
pub fn current_member() -> Option<MemberCtx> {
    MEMBER.try_with(|m| m.clone()).ok().flatten()
}

/// One numeric limit as the owner set it (`None` = not set = no cap for that limit).
pub fn limit_of(limits: &serde_json::Value, key: &str) -> Option<i64> {
    limits.get(key).and_then(|v| v.as_i64())
}

/// The member id to stamp on a new campaign, or `None` for the owner.
pub fn member_created_by() -> Option<Uuid> {
    current_member().map(|m| m.member_id)
}

/// The per-member campaign limit (`limits.max_campaigns`): refused when this seat has already
/// created that many campaigns. Checked BEFORE the INSERT so the refusal costs no row.
pub async fn enforce_member_campaign_limit(
    pool: &sqlx::PgPool,
) -> Result<(), crate::error::AppError> {
    let Some(m) = current_member() else {
        return Ok(());
    };
    let Some(limit) = limit_of(&m.limits, "max_campaigns") else {
        return Ok(());
    };
    if limit <= 0 {
        return Ok(());
    }
    let used: i64 = sqlx::query_scalar("SELECT count(*) FROM campaigns WHERE created_by = $1")
        .bind(m.member_id)
        .fetch_one(pool)
        .await?;
    if used >= limit {
        return Err(crate::error::AppError::UpgradeRequired(format!(
            "This team seat may create up to {limit} campaign(s) — ask the workspace owner to raise its limit."
        )));
    }
    Ok(())
}
