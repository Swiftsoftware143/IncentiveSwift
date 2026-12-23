//! Photo-contest entries — the photo half of a judged contest (kanban t_db284739).
//!
//! WHY: a judged contest could list entries, count votes and rank them, but an entry had no
//! picture and there was no upload path, so a "best photo" contest could not exist. This module
//! is that path, built the way every other image in this app is built:
//!
//! * **The bytes live in Cloudflare R2**, under the account's OWN bucket prefix
//!   (`incentiveswift/<account_id>/contest-<photo_id>.<ext>`), never in Postgres and never on the
//!   server disk. `entries.photo_r2_key` is a pointer, not the picture.
//! * **The type is read from the file's bytes** ([`crate::image_store::sniff`]) and the size is
//!   capped at the app's ONE image ceiling ([`crate::image_store::MAX_IMAGE_BYTES`] / 2 MB
//!   envelope). The refusals carry the same sentences every other upload door uses.
//! * **A public upload is not public until an operator says so.** A photo entry is written
//!   `pending`; `moderation_status` keeps it out of the public gallery and out of voting until
//!   `POST …/gallery/entries/:entry_id/moderate` approves it. A rejection stores the reason.
//! * **The photo is served through the app, token-gated** — one signed address per entry
//!   (`/api/v1/gallery-photo/<entry_id>?t=…`), the same shape as the media bank's public address,
//!   so a bare entry id is never a usable picture URL.

use crate::error::AppError;
use crate::image_store;
use crate::state::AppState;
use axum::{
    extract::{FromRequest, Multipart, Path, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

/// The most characters an entrant's caption (also the photo's alt text) may carry.
pub const MAX_CAPTION_CHARS: usize = 140;
/// The most characters the entrant's display name may carry.
pub const MAX_NAME_CHARS: usize = 80;
/// The most characters an operator's rejection reason may carry.
pub const MAX_REASON_CHARS: usize = 200;

/// Where one contest photo's bytes live in the bucket: `incentiveswift/<account>/contest-<id>.<ext>`.
/// The account prefix is the same rule the media bank enforces (is75) so a contest photo can never
/// be written outside the owning account's folder.
pub fn photo_object_key(account: Uuid, photo_id: Uuid, content_type: &str) -> String {
    let ext = match content_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        _ => "webp",
    };
    format!("incentiveswift/{account}/contest-{photo_id}.{ext}")
}

/// True only when `key` sits under the account's OWN prefix in the app's bucket.
pub fn photo_key_owned_by(account: Uuid, key: &str) -> bool {
    key.starts_with(&format!("incentiveswift/{account}/"))
}

fn secret() -> String {
    std::env::var("MEDIA_URL_SECRET")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("JWT_SECRET")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .unwrap_or_default()
}

/// The per-entry share token carried by the public photo address (`?t=`). Derived from the entry
/// id with the server's secret, so the bare id is never a usable address.
pub fn photo_public_token(entry_id: Uuid) -> String {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret().as_bytes()).expect("HMAC accepts any key length");
    mac.update(b"incentiveswift:contest-photo-v1:");
    mac.update(entry_id.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Compare a presented token against the entry's own token without an early exit.
pub fn photo_token_ok(entry_id: Uuid, presented: &str) -> bool {
    let want = photo_public_token(entry_id);
    want.len() == presented.len()
        && want
            .bytes()
            .zip(presented.bytes())
            .fold(true, |ok, (a, b)| ok & (a == b))
}

/// The address one contest photo is served from (token-signed, so an entry id alone is not one).
pub fn photo_url(entry_id: Uuid) -> String {
    format!(
        "/api/v1/gallery-photo/{}?t={}",
        entry_id,
        photo_public_token(entry_id)
    )
}

#[derive(Debug, Deserialize)]
pub struct PhotoServeQuery {
    pub t: Option<String>,
}

/// GET /api/v1/gallery-photo/:entry_id?t=… — PUBLIC: the entry's photo, straight from R2.
///
/// The token is the credential (the same rule as the media bank's public address). A valid token
/// for an entry that no longer has a photo answers 404.
pub async fn serve_photo(
    State(state): State<AppState>,
    Path(entry_id): Path<Uuid>,
    Query(q): Query<PhotoServeQuery>,
) -> Result<Response, AppError> {
    let presented = q.t.as_deref().unwrap_or("");
    if !photo_token_ok(entry_id, presented) {
        return Err(AppError::NotFound("No such photo".into()));
    }
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT photo_r2_key, photo_content_type FROM entries WHERE id = $1")
            .bind(entry_id)
            .fetch_optional(&state.db)
            .await?;
    let (key, content_type) = row.ok_or_else(|| AppError::NotFound("No such photo".into()))?;
    let key = key.ok_or_else(|| AppError::NotFound("No photo stored for this entry".into()))?;
    let content_type = content_type.unwrap_or_else(|| "image/jpeg".to_string());
    let r2 = state.r2.as_ref().ok_or_else(|| {
        AppError::ServiceUnavailable("Cloud media storage is not configured".into())
    })?;
    let bytes = r2.get(&key).await.map_err(|e| {
        tracing::warn!(key = %key, error = %e, "contest photo could not be read from the bucket");
        AppError::ServiceUnavailable("Could not read the photo from cloud storage".into())
    })?;
    crate::image_store::image_response(content_type, bytes)
}

/// One multipart photo-entry submission, parsed and validated before any write happens.
struct PhotoSubmission {
    first_name: String,
    email: Option<String>,
    caption: String,
    content_type: String,
    bytes: Vec<u8>,
}

fn over_limit(status: StatusCode) -> Option<AppError> {
    (status == StatusCode::PAYLOAD_TOO_LARGE)
        .then(|| AppError::PayloadTooLarge(image_store::TOO_LARGE.to_string()))
}

/// Read the multipart body: text parts (first_name / email / caption) and the photo file part.
/// The image is recognised by its BYTES, never by the part's declared type, and the size ceiling
/// is the app's ONE image ceiling — the same refusal sentence as every other image upload.
async fn read_submission(state: &AppState, request: Request) -> Result<PhotoSubmission, AppError> {
    let mut first_name = String::new();
    let mut email: Option<String> = None;
    let mut caption = String::new();
    let mut photo: Option<(String, Vec<u8>)> = None;

    let mut multipart = Multipart::from_request(request, state).await.map_err(|e| {
        over_limit(e.status())
            .unwrap_or_else(|| AppError::BadRequest(format!("Invalid multipart body: {e}")))
    })?;

    while let Some(field) = multipart.next_field().await.map_err(|e| {
        over_limit(e.status())
            .unwrap_or_else(|| AppError::BadRequest(format!("Multipart error: {e}")))
    })? {
        let name = field.name().unwrap_or_default().to_string();
        if field.file_name().is_some() {
            let data = field.bytes().await.map_err(|e| {
                over_limit(e.status()).unwrap_or_else(|| {
                    AppError::BadRequest(format!("Failed to read the photo: {e}"))
                })
            })?;
            if data.is_empty() {
                return Err(AppError::BadRequest("The photo file is empty.".into()));
            }
            if data.len() > image_store::MAX_IMAGE_BYTES {
                return Err(AppError::PayloadTooLarge(
                    image_store::TOO_LARGE.to_string(),
                ));
            }
            let kind = image_store::sniff(&data).ok_or_else(|| {
                AppError::BadRequest(
                    "Upload a PNG, JPEG, GIF or WebP photo — that file is not one of them.".into(),
                )
            })?;
            photo = Some((kind.to_string(), data.to_vec()));
            continue;
        }
        let text = field.text().await.map_err(|e| {
            over_limit(e.status())
                .unwrap_or_else(|| AppError::BadRequest(format!("Invalid form field: {e}")))
        })?;
        match name.as_str() {
            "first_name" | "name" => first_name = text.trim().to_string(),
            "email" => {
                let t = text.trim().to_string();
                if !t.is_empty() {
                    email = Some(t);
                }
            }
            "caption" | "alt" => caption = text.trim().to_string(),
            _ => {}
        }
    }

    if first_name.is_empty() {
        return Err(AppError::BadRequest(
            "Tell us the name to credit for the photo.".into(),
        ));
    }
    if first_name.chars().count() > MAX_NAME_CHARS {
        return Err(AppError::BadRequest(format!(
            "Keep the name to {MAX_NAME_CHARS} characters or fewer."
        )));
    }
    if caption.chars().count() > MAX_CAPTION_CHARS {
        return Err(AppError::BadRequest(format!(
            "Keep the caption to {MAX_CAPTION_CHARS} characters or fewer."
        )));
    }
    let (content_type, bytes) = photo
        .ok_or_else(|| AppError::BadRequest("Attach a photo to enter this contest.".into()))?;
    Ok(PhotoSubmission {
        first_name,
        email,
        caption,
        content_type,
        bytes,
    })
}

/// POST /api/v1/campaigns/:slug/gallery/entries — PUBLIC photo-contest entry (multipart).
///
/// Anyone holding the campaign's gallery link may enter with ONE photo. The entry is created
/// `pending`: it is not in the public gallery and cannot be voted on until an operator approves it.
pub async fn submit_entry(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    request: Request,
) -> Result<Json<Value>, AppError> {
    let tenant = crate::campaign_gallery::tenant_scope(&state, &headers).await?;
    let (cid, name, account_id) =
        crate::campaign_gallery::campaign_id(&state, &slug, tenant).await?;

    let (enabled, _) = crate::campaign_gallery::settings(&state.db, cid).await?;
    if !enabled {
        return Err(AppError::BadRequest(
            "This contest is not open for entries yet.".into(),
        ));
    }

    // Same door guard as the vote and every other public capture: an upload is a write and a
    // script magnet.
    let sub = read_submission(&state, request).await?;
    crate::anti_fraud::guard_capture("gallery_entry", &headers, sub.email.as_deref())?;

    let r2 = state.r2.as_ref().ok_or_else(|| {
        AppError::ServiceUnavailable("Cloud media storage is not configured".into())
    })?;

    let contact_id = crate::db::contacts::upsert_contact(
        &state.db,
        &crate::db::contacts::ContactInput {
            first_name: Some(sub.first_name.clone()),
            last_name: None,
            email: sub.email.clone(),
            phone: None,
            business_name: None,
            website: None,
        },
        Some(account_id),
        "gallery_entry",
    )
    .await?;

    let campaign = crate::db::campaigns::get_campaign_by_id(&state.db, &cid).await?;
    crate::mechanics::pity_timer::check_daily_limit(&state.db, &cid, &contact_id, &campaign.config)
        .await?;

    // The bytes go to R2 FIRST, under the account's own prefix, before any row points at them.
    // A bucket failure leaves no entry behind to clean up.
    let photo_id = Uuid::new_v4();
    let key = photo_object_key(account_id, photo_id, &sub.content_type);
    r2.put(&key, sub.bytes.clone(), &sub.content_type)
        .await
        .map_err(|e| {
            tracing::warn!(key = %key, error = %e, "contest photo could not be stored in the bucket");
            AppError::ServiceUnavailable(
                "Could not store the photo in cloud storage — please try again.".into(),
            )
        })?;

    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let input = crate::db::entries::CreateEntryInput {
        contact_id,
        campaign_id: cid,
        answers: json!({ "caption": sub.caption, "photo": true }),
        score: None,
        outcome: Some("entered".to_string()),
        tags_applied: None,
        utm_source: None,
        utm_medium: None,
        utm_campaign: None,
        referrer_url: None,
        page_url: None,
        user_agent,
        ip_address: Some(crate::anti_fraud::client_ip(&headers)),
    };
    let entry_id = match crate::db::entries::create_entry(&state.db, &input).await {
        Ok(id) => id,
        Err(e) => {
            let _ = r2.delete(&key).await;
            return Err(e);
        }
    };

    let alt = if sub.caption.is_empty() {
        format!("Photo by {}", sub.first_name)
    } else {
        sub.caption.clone()
    };
    let written = sqlx::query(
        "UPDATE entries SET photo_r2_key = $2, photo_content_type = $3, photo_byte_size = $4,
                            photo_alt = $5, moderation_status = 'pending', moderation_reason = NULL
          WHERE id = $1",
    )
    .bind(entry_id)
    .bind(&key)
    .bind(&sub.content_type)
    .bind(sub.bytes.len() as i32)
    .bind(&alt)
    .execute(&state.db)
    .await;
    if let Err(e) = written {
        let _ = r2.delete(&key).await;
        let _ = sqlx::query("DELETE FROM entries WHERE id = $1")
            .bind(entry_id)
            .execute(&state.db)
            .await;
        return Err(e.into());
    }

    // Automatic participation reward (kanban t_5952bfee): the entry is stored, now let the
    // contest's own settings decide whether this entrant is paid. Runs AFTER the photo is safely
    // saved and never fails the entry — a reward problem is reported, not raised.
    let participation_reward = crate::campaign_participation::on_entry_submitted(
        &state,
        cid,
        account_id,
        entry_id,
        contact_id,
        sub.email.as_deref(),
    )
    .await;
    let mut message = "Thanks — your photo is waiting for the organiser to approve it before it appears in the gallery.".to_string();
    if let Some(note) = participation_reward
        .as_ref()
        .and_then(|r| r.get("message"))
        .and_then(Value::as_str)
    {
        message.push(' ');
        message.push_str(note);
    }

    Ok(Json(json!({
        "submitted": true,
        "entry_id": entry_id,
        "campaign": name,
        "moderation_status": "pending",
        "message": message,
        "participation_reward": participation_reward,
    })))
}

#[derive(Debug, Deserialize)]
pub struct ModerationBody {
    /// `approve` or `reject`.
    pub decision: String,
    /// Required on a reject — the reason the operator gives for refusing the photo.
    #[serde(default)]
    pub reason: Option<String>,
}

/// POST /api/v1/campaigns/:slug/gallery/entries/:entry_id/moderate — operator decision.
///
/// Approve makes the entry publicly visible and votable; reject hides it and stores the reason.
/// Only an entry that HAS a photo is moderated here — a non-photo entry is approved by default.
pub async fn moderate(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path((slug, entry_id)): Path<(String, String)>,
    Json(body): Json<ModerationBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let eid =
        Uuid::parse_str(&entry_id).map_err(|_| AppError::BadRequest("Invalid entry id".into()))?;

    let (status, reason): (&str, Option<String>) =
        match body.decision.trim().to_ascii_lowercase().as_str() {
            "approve" | "approved" => ("approved", None),
            "reject" | "rejected" => {
                let r = body
                    .reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AppError::BadRequest(
                        "Say why the photo is being rejected — the reason is kept with the entry."
                            .into(),
                    )
                    })?;
                if r.chars().count() > MAX_REASON_CHARS {
                    return Err(AppError::BadRequest(format!(
                        "Keep the rejection reason to {MAX_REASON_CHARS} characters or fewer."
                    )));
                }
                ("rejected", Some(r.to_string()))
            }
            _ => {
                return Err(AppError::BadRequest(
                    "Decision must be approve or reject.".into(),
                ))
            }
        };

    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT photo_r2_key FROM entries WHERE id = $1 AND campaign_id = $2")
            .bind(eid)
            .bind(campaign.id)
            .fetch_optional(&state.db)
            .await?;
    let (photo_key,) =
        row.ok_or_else(|| AppError::NotFound("That entry is not in this campaign.".into()))?;
    if photo_key.is_none() {
        return Err(AppError::BadRequest(
            "This entry has no photo to moderate.".into(),
        ));
    }

    sqlx::query(
        "UPDATE entries SET moderation_status = $3, moderation_reason = $4, moderated_at = now()
          WHERE id = $1 AND campaign_id = $2",
    )
    .bind(eid)
    .bind(campaign.id)
    .bind(status)
    .bind(&reason)
    .execute(&state.db)
    .await?;

    Ok(Json(json!({
        "moderated": true,
        "entry_id": eid,
        "moderation_status": status,
        "moderation_reason": reason,
        "photo_url": photo_url(eid),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_key_sits_under_the_accounts_own_prefix() {
        let acct = Uuid::new_v4();
        let other = Uuid::new_v4();
        let key = photo_object_key(acct, Uuid::new_v4(), "image/png");
        assert!(key.starts_with(&format!("incentiveswift/{acct}/contest-")));
        assert!(key.ends_with(".png"));
        assert!(photo_key_owned_by(acct, &key));
        assert!(!photo_key_owned_by(other, &key));
    }

    #[test]
    fn photo_url_is_token_signed_and_the_bare_id_is_refused() {
        let id = Uuid::new_v4();
        let url = photo_url(id);
        assert!(url.starts_with(&format!("/api/v1/gallery-photo/{id}?t=")));
        let token = url.split("t=").nth(1).unwrap().to_string();
        assert!(photo_token_ok(id, &token));
        assert!(!photo_token_ok(id, ""));
        assert!(!photo_token_ok(Uuid::new_v4(), &token));
    }
}
