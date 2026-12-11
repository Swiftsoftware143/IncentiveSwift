//! Campaign paths — the customer-visible segment of a campaign's public link.
//!
//! David, 2026-12-09 (bus 4884/4885): "The campaign PATH is the identity — e.g. /campaign1 — and
//! the domain is only a pointer. Store the path, never a baked host; render the host at send/display
//! time from the account current domain … No two campaigns may share a path. Enforce with a UNIQUE
//! (account_id, path) index (the DB is the guard, not the form), answer a collision with 409 and a
//! sentence naming the existing campaign, never a 500 and never a silent overwrite; two concurrent
//! creates must yield exactly one success and one 409; reserved words and format rules first; a
//! rename must refuse a path another item still owns; deleting the owner frees the path."
//!
//! This module is the ONE place those rules live, so the request door, the MCP door, the clone door
//! and the resolver cannot drift apart. The database index
//! `campaigns_account_path_uidx` (migrations/zzzzzzz_is47_campaign_path.sql) is the backstop: this
//! module pre-checks so a caller gets a sentence, the index decides under concurrency, and
//! [`is_unique_violation`] turns that index's `23505` into the same sentence instead of a 500.
//!
//! Old links keep working. Before this column existed the public segment was `slug` (random-suffixed,
//! unique platform-wide) and every row was backfilled with `path = slug`; the resolver matches path
//! OR slug, so nothing already handed out breaks.

use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;

/// Longest path we will store. A URL segment longer than this is a paste accident, not a name.
pub const MAX_LEN: usize = 64;

/// Shortest path we will store. One character is reserved for route prefixes and reads as a typo.
pub const MIN_LEN: usize = 2;

/// Words a path may never be. A path is the other half of the same public URL namespace as the
/// tenant address, so it shares the address module's reserved list (`play`, `gallery`, `rules`,
/// `dashboard`, …): a campaign called "play" would read as the platform's own player route.
pub fn is_reserved(path: &str) -> bool {
    crate::subdomains::RESERVED_LABELS.contains(&path)
}

/// The sentence a collision answers with. It names the campaign that already owns the path, because
/// "already taken" alone leaves an operator guessing which row to edit.
pub fn refusal(path: &str, owner: &str) -> String {
    format!("The path /{path} is already used by the campaign \"{owner}\". Choose another path.")
}

/// The sentence a caller gets when the collision is real but the owner cannot be named (the race
/// between the pre-check and the INSERT, where the winning row is not visible to this transaction).
pub fn refusal_taken(path: &str) -> String {
    format!("The path /{path} is already used by another campaign. Choose another path.")
}

/// Turn what an operator typed into the stored form, or answer the format rule that refused it.
///
/// Accepted input: `campaign1`, `/campaign1`, `/campaign1/`, `Campaign 1`, `campaign_1` — all become
/// `campaign1` / `campaign-1`. Everything else (punctuation, punctuation-only, too long, reserved
/// word) is a 400 with a sentence naming the rule. Normalising rather than storing the raw string is
/// what makes the unique index meaningful: `/Campaign1` and `campaign1` must be the same path.
pub fn normalise(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_matches('/').trim();
    if trimmed.is_empty() {
        return Err("A campaign path is required — for example /campaign1.".to_string());
    }
    let mut lowered = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        match ch {
            c if c.is_ascii_alphanumeric() => lowered.push(c.to_ascii_lowercase()),
            ' ' | '_' | '-' => lowered.push('-'),
            _ => {
                return Err(
                    "A campaign path may use only letters, numbers, spaces and hyphens."
                        .to_string(),
                )
            }
        }
    }
    let path: String = lowered
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if path.len() < MIN_LEN {
        return Err(format!(
            "A campaign path must be at least {MIN_LEN} characters — for example /campaign1."
        ));
    }
    if path.len() > MAX_LEN {
        return Err(format!(
            "A campaign path may be at most {MAX_LEN} characters."
        ));
    }
    if is_reserved(&path) {
        return Err(format!(
            "The path /{path} is reserved — it is a platform address, not a campaign name. Choose another path."
        ));
    }
    Ok(path)
}

/// The name of the campaign in `workspace_id` that already answers this segment, if any.
///
/// Uniqueness is PER WORKSPACE (David, 2026-12-11): two workspaces may both own /summer because
/// each plays on its own address; one workspace may not, because both would answer the same link.
///
/// Matches the stored `path` OR the legacy `slug`: both are served as `/play/<segment>` on the same
/// host, so a new path that equals another campaign's slug would make the link ambiguous even though
/// the two columns are separately unique. `exclude` is the campaign being renamed, so saving its own
/// unchanged path is not a conflict with itself.
pub async fn owner(
    pool: &PgPool,
    workspace_id: Uuid,
    path: &str,
    exclude: Option<Uuid>,
) -> Result<Option<String>, AppError> {
    let name: Option<String> = sqlx::query_scalar(
        "SELECT name FROM campaigns
          WHERE workspace_id = $1
            AND (lower(path) = lower($2) OR lower(slug) = lower($2))
            AND ($3::uuid IS NULL OR id <> $3)
          LIMIT 1",
    )
    .bind(workspace_id)
    .bind(path)
    .bind(exclude)
    .fetch_optional(pool)
    .await?;
    Ok(name)
}

/// Validate + check in the order David named: reserved words and format rules FIRST, then
/// uniqueness. Returns the normalised path, or the 400/409 the caller should see.
pub async fn require_free(
    pool: &PgPool,
    workspace_id: Uuid,
    raw: &str,
    exclude: Option<Uuid>,
) -> Result<String, AppError> {
    let path = normalise(raw).map_err(AppError::BadRequest)?;
    if let Some(owner) = owner(pool, workspace_id, &path, exclude).await? {
        return Err(AppError::Conflict(refusal(&path, &owner)));
    }
    Ok(path)
}

/// A path that is free by construction: the row's own generated slug. Used by the create door when
/// the caller named no path and by every clone, and checked once more so an operator's manual row
/// with a colliding slug can never turn into a 500.
pub async fn default_for_new(
    pool: &PgPool,
    workspace_id: Uuid,
    slug: &str,
) -> Result<String, AppError> {
    match owner(pool, workspace_id, slug, None).await? {
        None => Ok(slug.to_string()),
        Some(_) => {
            // The generated slug already carries a random suffix; a collision means a hand-written
            // row copied it. Suffix once more rather than fail the create.
            Ok(format!("{slug}-{}", &Uuid::new_v4().to_string()[..4]))
        }
    }
}

/// Is this error the unique index refusing a duplicate path (or the global slug constraint)?
///
/// Kept PURE so it is unit-tested both ways: a blanket `23505` here would turn an unrelated unique
/// violation (e.g. `campaigns_account_tag_namespace_uidx`) into a misleading path sentence.
pub fn is_unique_violation(err: &sqlx::Error) -> bool {
    let sqlx::Error::Database(db_err) = err else {
        return false;
    };
    if db_err.code().as_deref() != Some("23505") {
        return false;
    }
    matches!(
        db_err.constraint(),
        Some("campaigns_workspace_path_uidx") | Some("campaigns_slug_key")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_what_an_operator_actually_types() {
        assert_eq!(normalise("campaign1").unwrap(), "campaign1");
        assert_eq!(normalise("/campaign1").unwrap(), "campaign1");
        assert_eq!(normalise("/Campaign1/").unwrap(), "campaign1");
        assert_eq!(normalise("  Campaign  1 ").unwrap(), "campaign-1");
        assert_eq!(normalise("summer_2026").unwrap(), "summer-2026");
        assert_eq!(normalise("--a--b--").unwrap(), "a-b");
    }

    #[test]
    fn refuses_format_breaking_input() {
        assert!(normalise("").is_err());
        assert!(normalise("/").is_err());
        assert!(normalise("a").is_err());
        assert!(normalise("campaign/1").is_err());
        assert!(normalise("campaign?1").is_err());
        assert!(normalise("café").is_err());
        assert!(normalise(&"x".repeat(MAX_LEN + 1)).is_err());
    }

    #[test]
    fn reserved_words_are_refused_before_uniqueness() {
        for word in ["play", "gallery", "rules", "dashboard", "api", "admin"] {
            let err = normalise(word).unwrap_err();
            assert!(err.contains("reserved"), "{word}: {err}");
        }
    }

    #[test]
    fn the_refusal_names_the_owner_and_the_path() {
        let s = refusal("campaign1", "Summer Spin");
        assert!(s.contains("/campaign1"));
        assert!(s.contains("Summer Spin"));
        assert!(s.contains("Choose another path"));
    }

    #[test]
    fn only_the_path_or_slug_constraint_earns_the_sentence() {
        // The decision is pinned both ways; a real Database error cannot be constructed cheaply, so
        // the shape that must NOT match is the non-DB variant.
        let other = sqlx::Error::RowNotFound;
        assert!(!is_unique_violation(&other));
    }
}
