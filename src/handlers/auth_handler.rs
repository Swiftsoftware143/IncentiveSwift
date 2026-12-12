//! Auth handlers — login, me, profile, password, profile picture, forgot/reset password.

use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::security::email_addr;
use crate::state::AppState;
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::{Path, Request, State},
    http::HeaderMap,
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

/// Spend ONE failed attempt at `door` on BOTH arms — the account and the client address — and
/// write one audit line per lock this attempt just tripped.
///
/// The counters live in Postgres (`crate::login_throttle`), so this is the only place a failed
/// guess is recorded: a handler arm cannot forget one of the two keys, and the count is not lost
/// when the process restarts. An error here is propagated — a database that cannot count a failure
/// cannot verify a credential either, and silently answering 401 without counting would be a
/// lockout that quietly stopped existing.
async fn spend_failure(
    state: &AppState,
    door: crate::login_throttle::Door,
    account_digest: &str,
    ip: &str,
    subject: &str,
) -> Result<(), AppError> {
    let locks = state
        .login_throttle
        .record_failure(door, account_digest, ip)
        .await?;
    for lock in &locks {
        crate::login_throttle::audit_lock(door.as_str(), &lock.bucket, ip, subject, lock);
    }
    Ok(())
}

/// Login request body.
#[derive(Deserialize)]
pub struct LoginInput {
    pub email: String,
    pub password: String,
}

/// Password change request body.
#[derive(Deserialize)]
pub struct ChangePasswordInput {
    pub current_password: String,
    pub new_password: String,
}

/// `POST /api/v1/auth/initial-password` body — the customer's OWN choice of first password.
#[derive(Deserialize)]
pub struct SetInitialPasswordInput {
    pub password: String,
}

/// Forgot password request body.
#[derive(Deserialize)]
pub struct ForgotPasswordInput {
    pub email: String,
}

/// Reset password request body.
#[derive(Deserialize)]
pub struct ResetPasswordInput {
    pub token: String,
    pub new_password: String,
}

/// Register request body.
#[derive(Deserialize)]
pub struct RegisterInput {
    pub email: String,
    /// OPTIONAL since 2026-10-01. David's rule: *"users have a option to become an affiliate… the
    /// system for all the software generates a password that works for each new user"* — a signup is
    /// NAME + EMAIL and the credential is minted here and emailed, never asked for. A caller that still
    /// supplies one (an API client, a test, a legacy form) keeps exactly that password.
    #[serde(default)]
    pub password: String,
    pub name: Option<String>,
    pub referral_code: Option<String>,
    pub industry_slug: Option<String>,
    /// The paid tier the visitor picked on the public pricing page (`/signup?plan=pro`). Accepted
    /// under BOTH names for the same reason the sibling door does (cron 2026-10-21 there): the page
    /// speaks `plan`, API callers speak `plan_slug`, and a field only one caller can fill silently
    /// does nothing. Recorded as the same `plan_request` row the dashboard's upgrade button files
    /// (cron 2026-10-23) — before this, the pick was dropped and the operator never knew.
    #[serde(default, alias = "plan_slug")]
    pub plan: Option<String>,
    /// The name the customer gave their first workspace (the signup page's "Workspace name" field,
    /// David's rule — a customer names their workspace, never a placeholder). OPTIONAL: a caller
    /// that omits it (the machine door never reaches this handler, but an API client might) keeps
    /// the "My Workspace" default the mint falls back to. `account_name` is accepted as an alias so
    /// a CoreSwift-shaped caller does not silently drop the field.
    #[serde(default, alias = "account_name")]
    pub workspace_name: Option<String>,
}

/// POST /api/v1/auth/register — self-service signup, assigns Free plan.
///
/// `headers` is here for ONE reason: the served signup is the fleet's only anonymous door that
/// mints a workspace, so it is the only door that records the `X-Swift-Harness` marker a test
/// harness may send (kanban t_4a744754). A `HeaderMap` is a `FromRequestParts` extractor, so it
/// must be listed BEFORE the `Json` body extractor, which consumes the request.
pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterInput>,
) -> Result<Json<Value>, AppError> {
    // Attribution for a workspace this route is about to mint (extended 2026-10-17): the
    // `X-Swift-Harness` HEADER names the harness when the caller sends one; otherwise the
    // recipient's own harness/reserved domain decides (`probe_harness::for_signup`, which reuses
    // `security::probe_addr` — the predicate that suppresses those sends). Neither arm reads the
    // body, and a real customer's domain matches neither, so their account row is unchanged.
    // (Computed below, once the address has been normalised.)
    // ── Address boundary (kanban t_d7ef4a88, class t_4722a331) ─────────────────────────────
    // FIRST, before any SELECT and long before any INSERT. `accounts.email` is both the login
    // identity and the only address the generated-credentials mail can ever reach; the handler
    // used to bind `body.email` verbatim after an `is_empty()` check, so the literal string `bad`
    // became a real, permanently-unreachable account. Normalises (trim + lowercase) as well as
    // validates, and the normalised value is what is checked, derived from, stored, put in the
    // token and mailed.
    // 422 (not 400) for a refused address: the fleet's field-level refusal status, matching the
    // FunnelSwift reference (auth::handlers::register) and this app's own body-rejection arm.
    let email = email_addr::normalize(&body.email).map_err(AppError::UnprocessableEntity)?;
    // Harness attribution for the account this door is about to mint — the header arm names the
    // harness, the address arm derives it from the recipient's own harness/reserved domain.
    let probe_harness = crate::probe_harness::for_signup(&headers, &email);
    // A supplied password is still honoured, but it is no longer required: the generated one below is
    // what David's model asks for, and it is what the credential email binds.
    if !body.password.is_empty() && body.password.len() < 6 {
        return Err(AppError::BadRequest(
            "Password must be at least 6 characters".to_string(),
        ));
    }
    let generated_password: Option<String> = if body.password.is_empty() {
        Some(crate::billing::webhooks::generate_temp_password())
    } else {
        None
    };
    // The one plaintext that will be hashed AND emailed — so the password a new user is sent is
    // provably the password their account accepts.
    let plaintext_password = generated_password
        .clone()
        .unwrap_or_else(|| body.password.clone());

    // The account UNIT is minted by the app's ONE signup writer (`account_mint::mint_account`) —
    // the same function the FunnelSwift tag door calls — so the two doors cannot drift. It owns the
    // duplicate check, the free-tier resolution (`plan_tiers`, the table `accounts.plan_tier_id`
    // actually has the FK to), the `accounts` row, the generated purchase PIN and the default
    // industry. `register` keeps only what is signup-specific: the JWT, the referral bonus, the
    // welcome mail and this door's response shape.
    let name = body
        .name
        .unwrap_or_else(|| email.split('@').next().unwrap_or("User").to_string());
    let minted = match crate::account_mint::mint_account(
        &state.db,
        crate::account_mint::MintRequest {
            email: &email,
            name: &name,
            password: &plaintext_password,
            // The self-serve signup is always the platform's own free tier, never a setting.
            entry_plan_slug: "free",
            probe_harness: probe_harness.as_deref(),
            // The first workspace is named from the signup's "Workspace name" field; `None` keeps
            // the historical "My Workspace" default.
            workspace_name: body.workspace_name.as_deref(),
            // Self-serve signups arrive unattributed; attribution is written by the affiliate
            // provisioning receiver (kanban t_6637b55f), never by the public signup.
            referred_by_affiliate_id: None,
        },
    )
    .await
    {
        Ok(m) => m,
        // A taken address is a CONFLICT (409) — the answer every sibling app's signup door gives
        // (FunnelSwift 409, WorkflowSwift 409, ADASwift 409, MissedCall 409, and CoreSwift pinned
        // 409 as the fleet standard in kanban t_1f6e509c). This door historically downgraded the
        // Conflict to 400, so a client that tells "already registered" apart from "bad input" by
        // STATUS was wrong here and only here. The machine door's own pre-check is unchanged.
        Err(e) => return Err(e),
    };
    let account_id = minted.account_id;

    // ── TELL THE OPERATOR A CUSTOMER ARRIVED (2026-11-09, parity with FunnelSwift/WorkflowSwift) ──
    // The account and its free tier are committed by now, and nothing told the person who runs the
    // install: the arrival only appeared in a console nobody had been told to open. The
    // plan-request and support-request arms next door already mail `operator_alert_email`, and a
    // new workspace is the one event the operator most wants to see. Best effort — the account is
    // real either way, so a mail failure is logged and the signup stands. A harness-attributed or
    // reserved-address signup is SILENT, exactly like its credentials mail: machinery must never
    // mail the operator.
    if probe_harness.is_none()
        && !crate::email::recipient_is_undeliverable(&email)
        && !crate::email::send_signup_operator_alert(
            &state.db,
            account_id,
            &name,
            &email,
            "the signup page",
        )
        .await
    {
        tracing::debug!(
            email = %email,
            "signup: operator alert not sent (no operator address configured, or the send was refused)"
        );
    }

    // Generate JWT. The token carries the new account's session version, so a later revoke is a
    // counter bump and not a comparison of whole seconds (2026-11-01). One primary-key read: the
    // column defaults to 1 and is written by this app only. Cast to bigint: the column is integer,
    // and a typed decode of INT4 into i64 is a 500 on a path every signup walks.
    let session_epoch = sqlx::query_scalar::<_, i64>(
        "SELECT COALESCE(session_epoch, 1)::bigint FROM accounts WHERE id = $1",
    )
    .bind(account_id)
    .fetch_optional(&state.db)
    .await?
    .unwrap_or(1);
    let token = create_jwt(
        &account_id.to_string(),
        &email,
        "company_admin",
        &state.config.jwt_secret,
        Some(session_epoch),
        None,
    )?;

    // Award referral bonus if referral_code provided
    if let Some(ref ref_code) = body.referral_code {
        // Look up referrer by their referral code
        let referrer = sqlx::query_as::<_, crate::db::loyalty::LoyaltyMember>(
            r#"SELECT id, program_id, contact_id, member_since, last_checkin_at,
                      COALESCE(points_balance, 0) AS points_balance, COALESCE(lifetime_points, 0) AS lifetime_points
               FROM loyalty_members WHERE referral_code = $1"#,
        )
        .bind(ref_code)
        .fetch_optional(&state.db)
        .await?;

        if let Some(program_member) = referrer {
            // Get program for referral_bonus amount
            let program = sqlx::query_as::<_, crate::db::loyalty::LoyaltyProgram>(
                r#"SELECT id, campaign_id, name, slug, recognition_method,
                          points_per_checkin, max_checkins_per_day,
                          point_decay_days, is_active, created_at,
                          tiers_enabled, milestones_enabled, streak_enabled,
                          streak_bonus, streak_days, referral_bonus, birthday_bonus,
                          points_expire_days, social_share_points, points_per_visit,
                          currency_name, currency_icon, currency_color
                   FROM loyalty_programs WHERE id = $1 AND is_active = true"#,
            )
            .bind(program_member.program_id)
            .fetch_optional(&state.db)
            .await?;

            if let Some(ref prog) = program {
                let bonus = if prog.referral_bonus > 0 {
                    prog.referral_bonus as i64
                } else {
                    50i64
                };

                // Award points to referrer
                sqlx::query(
                    r#"UPDATE loyalty_members
                       SET points_balance = COALESCE(points_balance, 0) + $1,
                           lifetime_points = COALESCE(lifetime_points, 0) + $1
                       WHERE id = $2"#,
                )
                .bind(bonus)
                .bind(program_member.id)
                .execute(&state.db)
                .await?;

                // Record the referral action
                let metadata = serde_json::json!({
                    "type": "signup_referral",
                    "referee_email": email,
                    "bonus": bonus
                });
                sqlx::query(
                    r#"INSERT INTO loyalty_online_actions (member_id, action_type, points_earned, metadata)
                       VALUES ($1, 'referral_signup', $2, $3::jsonb)"#
                )
                .bind(program_member.id)
                .bind(bonus)
                .bind(metadata.to_string())
                .execute(&state.db)
                .await?;

                // Award points to referee (new user) — create a member record for them
                // First find or create a contact for this new user
                let contact_id = sqlx::query_scalar::<_, Uuid>(
                    r#"SELECT id FROM contacts WHERE lower(email) = lower($1) LIMIT 1"#,
                )
                .bind(&email)
                .fetch_optional(&state.db)
                .await?;

                if let Some(cid) = contact_id {
                    // Check if they already have a membership in this program
                    let existing_member = sqlx::query_scalar::<_, i64>(
                        r#"SELECT COUNT(*) FROM loyalty_members WHERE contact_id = $1 AND program_id = $2"#
                    )
                    .bind(cid)
                    .bind(program_member.program_id)
                    .fetch_one(&state.db)
                    .await?;

                    if existing_member == 0 {
                        // Create member record for referee with welcome bonus
                        sqlx::query(
                            r#"INSERT INTO loyalty_members (program_id, contact_id, points_balance, lifetime_points, referral_code)
                               VALUES ($1, $2, $3, $3, $4)"#
                        )
                        .bind(program_member.program_id)
                        .bind(cid)
                        .bind(bonus / 2) // Referee gets half the bonus
                        .bind(format!("ref-{}", &Uuid::new_v4().to_string()[..8]))
                        .execute(&state.db)
                        .await?;
                    }
                }
            }
        }
    }

    // Account signup is not a lead-capture event (there is no contact yet); the
    // legacy account-as-contact CoreSwift push that lived here was removed. Captured
    // leads reach CoreSwift through the shared push in the entry / IQS paths.

    // Send welcome email
    // ── AWAITED, and its outcome REPORTED (kanban t_41da58ca) ─────────────────────────────────
    // This used to be a detached `tokio::spawn`: the handler answered before the send had happened,
    // so the response carried nothing about it and the signup page had to promise "check your
    // email" whether or not any mail left. A send error (or a withheld recipient) then stranded a
    // customer holding an account whose generated password nobody could read. The send is therefore
    // awaited and its outcome becomes `credentials_emailed` in the response below.
    //
    // The cost is deliberate: signup latency now includes one provider round-trip. It buys a
    // truthful answer, which is the whole point of the mail being the only way in. The account is
    // already committed before this line, so a slow or failing provider can never undo it — the
    // worst case is the page saying "the mail could not be sent", which is true.
    //
    // `welcome_credentials` is the only template that carries a Password line, so it is sent
    // exactly when THIS handler minted the password — through the SAME shared writer the
    // tag-provision door uses, so both doors mail one rendering of the credential. A caller
    // that brought its own password keeps the plain `welcome` mail, because mailing a password
    // the user chose seconds ago is the thing the fleet's other credential mails avoid.
    let credentials_emailed = match generated_password.as_deref() {
        Some(pw) => {
            crate::account_mint::send_credentials_email(&state.db, account_id, &email, &name, pw)
                .await
        }
        None => {
            let vars = serde_json::json!({
                "name": name,
                "email": email,
                "password": "",
                "app_name": "IncentiveSwift",
                "login_url": "https://app.incentiveswift.com"
            });
            // Same truth rule as the credentials arm: a withheld recipient answers `Ok` from the
            // email choke point (nothing was attempted), so it must not be reported as sent.
            let withheld = crate::email::recipient_is_undeliverable(&email);
            match crate::email::send_template_email(
                &state.db,
                Some(account_id),
                &email,
                "welcome",
                &vars,
            )
            .await
            {
                Ok(()) => !withheld,
                Err(e) => {
                    tracing::error!("Welcome email failed for {}: {}", email, e);
                    false
                }
            }
        }
    };

    // The state both the signup page and `POST /auth/initial-password` key on: this door MINTED the
    // first password and the mail carrying it did not go out, so the customer holds an account whose
    // password nobody has ever read. Only the minted arm can set this — a caller who brought their
    // own password already knows it, whatever the welcome mail did.
    if generated_password.is_some() && !credentials_emailed {
        if let Err(e) = sqlx::query("UPDATE accounts SET password_undelivered = true WHERE id = $1")
            .bind(account_id)
            .execute(&state.db)
            .await
        {
            // Best-effort: the account is already minted, and refusing the signup here would be
            // worse than the state it describes — the customer can still use the sign-in page.
            tracing::warn!("register: could not mark the undelivered credential for {email}: {e}");
        }
    }

    // The tier the visitor picked on the pricing page, kept as a WORKABLE request (cron 2026-10-23).
    // The card carries `?plan=pro` into the signup page and that page told them "You picked Pro", but
    // the POST carried name+email only — so the pick died here and the operator's Plan requests view
    // never saw a paid interest from a fresh signup. Filed as the same `source='plan_request'` row the
    // dashboard's upgrade button creates, which is what that view reads and what its Resolve action
    // switches the workspace with. Best-effort: a free/unknown/retired slug files nothing and the
    // account still succeeds — the workspace always starts on Free.
    let plan_request = match body
        .plan
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(picked) => {
            match crate::handlers::support_tickets::record_signup_plan_request(
                &state.db, account_id, picked,
            )
            .await
            {
                Ok(filed) => filed,
                Err(e) => {
                    tracing::warn!("signup plan pick '{picked}' was not recorded: {e}");
                    None
                }
            }
        }
        None => None,
    };

    Ok(Json(json!({
        // Did the login mail actually leave? `false` means this customer has an account and NO
        // password in their inbox — a send failure, or an address the sender withholds. The signup
        // page must say so instead of promising mail that was never sent (kanban t_41da58ca). The
        // shape is copied from ADASwift's register and FunnelSwift's public signup, so every fleet
        // door answers the same question the same way.
        "credentials_emailed": credentials_emailed,
        "token": token,
        "user": {
            "id": account_id,
            "email": email,
            "name": name,
            "role": "company_admin",
            "plan": "free",
        },
        // What the signup page reads to tell the visitor their pick was received (null when they
        // picked Free or named no tier): `{plan_slug, plan_name}`.
        "plan_request": match plan_request {
            Some((slug, plan_name)) => json!({ "plan_slug": slug, "plan_name": plan_name }),
            None => Value::Null,
        },
    })))
}

/// Create a signed JWT token for an authenticated user.
pub(crate) fn create_jwt(
    account_id: &str,
    email: &str,
    role: &str,
    secret: &str,
    session_epoch: Option<i64>,
    wsid: Option<&str>,
) -> Result<String, AppError> {
    use base64::Engine;
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    type HmacSha256 = Hmac<Sha256>;

    let header = json!({
        "alg": "HS256",
        "typ": "JWT",
    });

    let now = chrono::Utc::now().timestamp();
    let mut payload = json!({
        "sub": account_id,
        "email": email,
        "role": role,
        "iat": now,
        "exp": now + 86400, // 24 hours
    });
    // The session VERSION this token is minted under (2026-11-01). `security::auth` refuses a token
    // whose `sv` no longer matches the account's `session_epoch`, which is how a revoke reaches a
    // device signed in during the same wall-clock second as the bump. Absent only for a minted
    // impersonation token, which keeps the older `iat` rule.
    if let Some(sv) = session_epoch {
        payload["sv"] = json!(sv);
    }
    if let Some(ws) = wsid {
        payload["wsid"] = json!(ws);
    }

    let header_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(serde_json::to_string(&header).unwrap().as_bytes());
    let payload_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(serde_json::to_string(&payload).unwrap().as_bytes());

    let message = format!("{}.{}", header_b64, payload_b64);

    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .map_err(|_| AppError::Internal("Failed to create HMAC".to_string()))?;
    mac.update(message.as_bytes());
    let sig = mac.finalize().into_bytes();

    let sig_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sig);

    Ok(format!("{}.{}", message, sig_b64))
}

/// Verify a password against a stored hash (argon2 or bcrypt).
pub(crate) fn verify_password(password: &str, hash: &str) -> bool {
    // Try argon2 first
    if let Ok(parsed) = PasswordHash::new(hash) {
        if Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
        {
            return true;
        }
    }
    // Fallback: try bcrypt for backward compatibility
    bcrypt::verify(password, hash).unwrap_or(false)
}

/// Hash a password with argon2 — delegated to the app's ONE hasher
/// ([`crate::account_mint::hash_password`]), which the signup mint and the tag door also use.
fn hash_password(password: &str) -> Result<String, AppError> {
    crate::account_mint::hash_password(password)
}

/// POST /api/v1/auth/login
/// Lazily-generated dummy Argon2 hash, so a sign-in for an address with NO account costs the
/// same verify as a real one (cron 2026-10-25: measured live at ~1.7 ms for an unknown address
/// against ~23.0 ms for a known one — a 13x gap that named which addresses are customers).
fn dummy_password_hash() -> &'static str {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DUMMY.get_or_init(|| {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(b"incentiveswift-timing-equalizer", &salt)
            .map(|h| h.to_string())
            .unwrap_or_default()
    })
}

pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LoginInput>,
) -> Result<Json<Value>, AppError> {
    // Failed-sign-in lockout (fleet standard, kanban t_d23c3605). A failure is counted against
    // TWO keys — the ACCOUNT (sha256 of the normalized address) and the CLIENT ADDRESS — and both
    // are checked BEFORE the password is judged, so (a) a correct password cannot punch through a
    // lock, (b) rotating addresses does not dodge the account arm, (c) rotating emails does not
    // dodge the address arm. The old code counted the address only, at a threshold of 30.
    let ip = crate::login_throttle::client_identity(&headers);
    let account_digest = crate::login_throttle::account_digest(&body.email);
    let door = crate::login_throttle::Door::Login;
    // One SELECT covers both arms, because the counters are rows: the account bucket and the
    // address bucket are checked against the same durable lock table.
    if let Some(hit) = state
        .login_throttle
        .check(door, &account_digest, &ip)
        .await?
    {
        let bucket = hit.bucket;
        tracing::warn!(
            target: "auth_audit",
            event = "auth_refused",
            door = door.as_str(),
            bucket = bucket.as_str(),
            ip = ip.as_str(),
            seconds_left = hit.seconds,
            "sign-in refused (locked): bucket={bucket} ip={ip} seconds_left={}",
            hit.seconds
        );
        return Err(AppError::TooManyAttempts {
            retry_after_secs: hit.seconds,
        });
    }
    // Look up account by email
    let row = sqlx::query(
        r#"SELECT id, email, password_hash, role, closed_at,
                  COALESCE(session_epoch, 1)::bigint AS session_epoch
           FROM accounts WHERE lower(email) = $1"#,
    )
    .bind(email_addr::lookup_key(&body.email))
    .fetch_optional(&state.db)
    .await?;

    // One closure for every failed-credential answer, so the counter can never be forgotten
    // on one arm and not another. BOTH keys are spent and, on the failure that locks a bucket,
    // exactly one audit line is emitted for that bucket.
    let subject = crate::login_throttle::masked_email(&body.email);

    // A CLOSED account answers by NAME, before any credential is judged (2026-11-11): its hash
    // column is cleared, so "Invalid email or password" would be technically true and completely
    // useless to the person — they need to be told the account was closed, not that they mistyped.
    if let Some(row) = row.as_ref() {
        let closed: Option<chrono::DateTime<chrono::Utc>> = row.get("closed_at");
        if closed.is_some() {
            return Err(AppError::Forbidden(
                "This account has been closed. Contact support to reopen it.".to_string(),
            ));
        }
    }

    // ONE Argon2 verify either way: against the stored hash when it is a usable PHC string,
    // otherwise against the dummy (see `dummy_password_hash`). A stored hash that is missing
    // or unparsable is NOT a credential — no password can match it — so it answers the same
    // generic 401 and never a 500 that announces a broken row.
    let stored_hash: Option<String> = row
        .as_ref()
        .and_then(|r| r.get::<Option<String>, _>("password_hash"));
    let hash_to_check = match stored_hash {
        Some(hash) if PasswordHash::new(&hash).is_ok() => hash,
        _ => dummy_password_hash().to_string(),
    };
    let valid = verify_password(&body.password, &hash_to_check);

    let row = match (row, valid) {
        (Some(row), true) => row,
        _ => {
            spend_failure(&state, door, &account_digest, &ip, &subject).await?;
            return Err(AppError::Unauthorized(
                "Invalid email or password".to_string(),
            ));
        }
    };

    // A correct password clears this address's AND this account's failures, so a customer who
    // mistyped twice inside the window is not left counting down.
    // A correct password ends both of this door's bursts. Best effort: this is bookkeeping and must
    // never turn a correct password into a failed sign-in.
    if let Err(e) = state
        .login_throttle
        .clear_both(door, &account_digest, &ip)
        .await
    {
        tracing::warn!("could not clear the sign-in failure counters: {e}");
    }

    let account_id: Uuid = row.get("id");
    let email: String = row.get("email");
    let role: String = row.get("role");

    // STAMP THE SIGN-IN (cron 2026-10-27). Every signup mints an account and mails its
    // credentials, but nothing recorded whether the person then actually got in — so on the
    // operator's Tenants panel a workspace that was never once used read exactly like one in daily
    // use. `accounts.last_login_at` (migration zz_is22) is that answer; this is its only writer.
    // BEST EFFORT on purpose: a bookkeeping failure must never turn a correct password into a
    // failed login, so the error is logged and the customer still receives their token.
    if let Err(e) = sqlx::query("UPDATE accounts SET last_login_at = NOW() WHERE id = $1")
        .bind(account_id)
        .execute(&state.db)
        .await
    {
        tracing::warn!("could not stamp last_login_at for {account_id}: {e}");
    }

    // A sign-in that WORKED is proof the customer knows their password, whatever the signup mail
    // did. Clearing the latch here closes the "choose your own password" door as soon as it is no
    // longer needed, so the offer cannot outlive the reason it exists. Best effort: this is
    // bookkeeping and must never turn a correct password into a failed sign-in.
    if let Err(e) = sqlx::query(
        "UPDATE accounts SET password_undelivered = false WHERE id = $1 AND password_undelivered",
    )
    .bind(account_id)
    .execute(&state.db)
    .await
    {
        tracing::warn!("could not clear the undelivered-credential latch for {account_id}: {e}");
    }

    // Generate JWT. The token carries the account's session version, so a revoke after this
    // sign-in reaches it without depending on a whole-second comparison (2026-11-01). `try_get`
    // with a 1 fallback: a decode surprise must never turn a correct password into a 500 (measured
    // 2026-11-01 — an INT4 column read as i64 panicked here and killed the request).
    let session_epoch: i64 = row.try_get("session_epoch").unwrap_or(1);
    let token = create_jwt(
        &account_id.to_string(),
        &email,
        &role,
        &state.config.jwt_secret,
        Some(session_epoch),
        None,
    )?;

    Ok(Json(json!({
        "token": token,
        "user": {
            "id": account_id,
            "email": email,
            "role": role,
        }
    })))
}

/// GET /api/v1/auth/me
///
/// The signed-in ACCOUNT with everything the console's Profile screen and account panel render:
/// `plan_name` (the real tier — never the literal word "User"), `username`, `company` and
/// `avatar_url`. `company`/`username` live on `accounts` and `avatar_url` is DERIVED from the
/// presence of the `user_avatars` row (migration zz_is12) rather than stored, so no second writer
/// can leave a URL pointing at a picture that is not there.
#[derive(Deserialize)]
pub struct UpdateProfileInput {
    pub name: Option<String>,
    pub username: Option<String>,
    pub company: Option<String>,
    /// Retained from before this card: the industry selector is a real, plan-gated capability of
    /// this app (`features::industry_limit`), and the fleet profile contract does not remove it.
    pub industry_slug: Option<String>,
}

pub async fn me(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account id".to_string()))?;

    let row = sqlx::query(
        r#"-- The tier shape lives in `plan_tiers`: accounts.plan_tier_id has an FK to plan_tiers(id), and
           -- features.rs / access::feature_gate resolve max_campaigns, max_entries_per_month and the
           -- enabled feature keys off that same table + tier_features. `plans` is the marketing/checkout
           -- table and never had max_campaigns / max_entries_per_month / an enabled-key JSONB, so this
           -- statement 500'd on EVERY call for EVERY account (plain-statement column drift, kanban
           -- t_c7ba0473; same class as t_cf7469bb, which missed this one because it is a JOIN).
           -- GET /api/v1/auth/me and PUT /api/v1/auth/profile share this statement verbatim.
           SELECT a.name, a.email, a.role, a.plan_tier_id,
                  a.username, a.company,
                  (SELECT ua.updated_at FROM user_avatars ua WHERE ua.user_id = a.id) AS avatar_updated_at,
                  t.name as plan_name,
                  t.slug as plan_slug,
                  (t.id IS NOT NULL) as plan_assigned,
                  CASE WHEN t.id IS NOT NULL THEN NULL ELSE (
                      -- The tier the GATES actually bound a tier-less workspace with
                      -- (features::effective_tier_id): the install's price-0, active tier in its
                      -- fixed order. Same predicate, so the console names the tier its limits come
                      -- from instead of inventing one.
                      SELECT pt.name FROM plan_tiers pt
                       WHERE COALESCE(pt.price_monthly, 0) = 0 AND COALESCE(pt.is_active, true)
                       ORDER BY COALESCE(pt.sort_order, 0), pt.created_at NULLS LAST, pt.slug
                       LIMIT 1
                  ) END as plan_effective_name,
                  COALESCE((
                      -- An included BOOLEAN feature carries NO limit_value (the row is
                      -- enabled=true, limit_value NULL), so the old COALESCE turned every one of
                      -- them into 0 — i.e. /auth/me told the console that an Enterprise account
                      -- (measured LIVE 2026-10-18: 25 such rows on that tier) had all_mechanics,
                      -- custom_domains, white_label, widget_embed, delivery_webhook ... switched
                      -- OFF while `tier_features.enabled` said otherwise. `1` is the map's "yes";
                      -- a numeric feature keeps its own limit (-1 = unlimited), and a feature that
                      -- is not enabled is still absent from the map entirely.
                      SELECT jsonb_object_agg(f.key, CASE WHEN tf.limit_value IS NULL THEN 1 ELSE tf.limit_value END)
                      FROM tier_features tf
                      JOIN features f ON f.id = tf.feature_id
                      WHERE tf.tier_id = t.id AND tf.enabled
                  ), '{}'::jsonb) as features,
                  t.max_campaigns,
                  t.max_entries_per_month,
                  COALESCE(t.price_monthly::float8, 0.0) as price_monthly,
                  COALESCE(t.price_annual::float8, 0.0) as price_annual
           FROM accounts a
           LEFT JOIN plan_tiers t ON a.plan_tier_id = t.id
           WHERE a.id = $1"#,
    )
    .bind(account_uuid)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;

    let name: Option<String> = row.get("name");
    let email: String = row.get("email");
    let role: String = row.get("role");
    let plan_name: Option<String> = row.get("plan_name");
    // The account's own profile fields (migration zz_is12). `avatar_url` is DERIVED from the
    // `user_avatars` row's `updated_at` (chosen by the subquery in the SELECT above) instead of
    // being stored on `accounts`: with no stored URL there is no second writer that can leave a
    // reference to a picture that has since been replaced, and the `?v=` stamp rolls the browser
    // and CDN cache the moment a new picture lands.
    let username: Option<String> = row.get("username");
    let company: Option<String> = row.get("company");
    let avatar_at: Option<chrono::DateTime<chrono::Utc>> = row.get("avatar_updated_at");
    let avatar_url = avatar_at
        .map(|t| {
            format!(
                "/api/v1/auth/avatar/{}?v={}",
                user.account_id,
                t.timestamp()
            )
        })
        .unwrap_or_default();
    // The tier, as the console paints it. A tier-less account reads NO plan (the console says so,
    // naming the tier its limits actually come from) rather than an empty badge or an invented
    // "Free" — and never the raw role word ("User"), which is the stray label this card removes.
    // The REAL tier name, never an invented one. An account whose tier did not come back (a
    // hand-minted or fleet-probe row holding `plan_tier_id = NULL`) reads NULL here, so the console
    // says "no plan chosen yet" instead of telling the workspace it is on a tier called Free — a
    // false statement about what it bought (fleet rule: FunnelSwift / ADASwift / missedcall /
    // WorkflowSwift all publish the same pair). `plan_assigned` is that distinction, and
    // `plan_effective_name` names the tier the GATES actually bound the workspace with
    // (features::effective_tier_id: the install's price-0 tier, same predicate).
    let plan_label = plan_name.clone();
    let plan_assigned: bool = row.get("plan_assigned");
    let plan_effective_name: Option<String> = row.get("plan_effective_name");
    let plan_slug: Option<String> = row.get("plan_slug");
    // The FLAT twin of `user.plan.slug` (cron `default`, 2026-11-09): the fleet contract names a
    // tier by `plan_slug` on THIS response's top level (ADASwift, MissedCall, FunnelSwift and
    // WorkflowSwift all answer it), and a client must not have to know this app nests the plan
    // under `user`. Same computed value, cloned before the nested map consumes it, so the two
    // placements cannot disagree.
    let plan_slug_flat = plan_slug.clone();
    let features: serde_json::Value = row.get("features");
    let plan_tier_id: Option<uuid::Uuid> = row.get("plan_tier_id");
    let max_campaigns: Option<i32> = row.get("max_campaigns");
    let max_entries: Option<i32> = row.get("max_entries_per_month");
    // The account's OWN tier price (plan_tiers), so the tenant view never has to price its own
    // plan by slug-joining the public `plans` catalogue (kanban t_1a29087b). Same decode
    // convention as tier_handler.rs / admin_handler.rs: numeric -> float8 in SQL, f64 here.
    let price_monthly: f64 = row.get("price_monthly");
    let price_annual: f64 = row.get("price_annual");

    // Fetch account industries
    let industries: Vec<Value> = sqlx::query(
        r#"SELECT i.id, i.name, i.slug, i.icon, ai.is_primary
           FROM account_industries ai
           JOIN industries i ON i.id = ai.industry_id
           WHERE ai.account_id = $1
           ORDER BY ai.is_primary DESC, i.sort_order"#,
    )
    .bind(account_uuid)
    .fetch_all(&state.db)
    .await?
    .iter()
    .map(|r| {
        json!({
            "id": r.get::<Uuid, _>("id"),
            "name": r.get::<String, _>("name"),
            "slug": r.get::<String, _>("slug"),
            "icon": r.get::<Option<String>, _>("icon"),
            "is_primary": r.get::<bool, _>("is_primary"),
        })
    })
    .collect();

    // Industry limit — ONE definition of the entitlement, shared with the PUT enforcement in
    // update_profile: features::industry_limit reads `tier_features.limit_value` for this account's
    // plan tier. Deliberately not `plans.features`: that is a jsonb ARRAY on the marketing/checkout
    // table and only ever matched by id coincidence, which pinned this field at 1 for every account
    // (kanban t_0961f382). No row for the key => the documented default 1.
    let industry_limit: i32 =
        crate::features::industry_limit(&state.db, account_uuid).await? as i32;

    Ok(Json(json!({
        "user": {
            "id": user.account_id,
            "email": email,
            "name": name.unwrap_or_default(),
            "role": role,
            // The account's own profile (kanban t_4fcbe895). `plan_name` is the REAL tier; the
            // console paints this and never the raw role word.
            "username": username.clone().unwrap_or_default(),
            "company": company.clone().unwrap_or_default(),
            "avatar_url": avatar_url,
            "plan_name": plan_label,
            "plan_assigned": plan_assigned,
            "plan_effective_name": plan_effective_name,
            "plan_tier_id": plan_tier_id,
            "plan": {
                "name": plan_name,
                "slug": plan_slug,
                "features": features,
                "max_campaigns": max_campaigns.unwrap_or(0),
                "max_entries_per_month": max_entries.unwrap_or(0),
                "price_monthly": price_monthly,
                "price_annual": price_annual,
            },
            "industries": industries,
            "industry_limit": industry_limit,
            "impersonating": user.impersonating
        },
        // Flat twin of `user.plan_name`: the fleet contract names `plan_name` as a field of this
        // response, and a client must not have to know this app nests the account under `user`.
        // Both placements are the SAME computed string (`plan_label`), so they cannot disagree.
        "plan_name": plan_label,
        "plan_assigned": plan_assigned,
        "plan_effective_name": plan_effective_name,
        // The FLAT plan identifier (cron `default`, 2026-11-09) — the fleet's provisioning
        // contract names a tier by `source_app` + `plan_slug`, and every sibling app answers this
        // key flat on /auth/me. Same value as `user.plan.slug`, cloned, so they cannot disagree.
        "plan_slug": plan_slug_flat
    })))
}

/// PUT /api/v1/auth/profile
pub async fn update_profile(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<UpdateProfileInput>,
) -> Result<Json<Value>, AppError> {
    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account id".to_string()))?;

    // A blank NAME would leave the console header and every "signed in as" line empty, so it is
    // refused rather than stored. `company` and `username` may legitimately be cleared, so an empty
    // value is written for them (COALESCE only keeps a field the caller did not send at all).
    //
    // LENGTH, before the write: `accounts.company` and `accounts.username` are `varchar(255)` and
    // `accounts.name` is TEXT, and none of the three was checked — so a 300-character company or
    // username reached the UPDATE, Postgres refused it with 22001, and the caller got a bare
    // `500 {"code":500,"error":"Internal server error"}` while a 5000-character name stored
    // silently. Measured LIVE 2026-10-16 (company=300 -> 500, username=300 -> 500, name=5000 -> 200
    // stored); see `security::display_name`. All three are now refused at the door with the field
    // and the cap named, so the operator's screen shows something actionable.
    let name = match body.name.as_deref() {
        Some(raw) => {
            Some(crate::security::display_name::normalize_name(raw).map_err(AppError::BadRequest)?)
        }
        None => None,
    };
    crate::security::display_name::check_len(
        body.company.as_deref().unwrap_or(""),
        crate::security::display_name::MAX_PROFILE_FIELD_CHARS,
        "company",
    )
    .map_err(AppError::BadRequest)?;
    crate::security::display_name::check_len(
        body.username.as_deref().unwrap_or(""),
        crate::security::display_name::MAX_PROFILE_FIELD_CHARS,
        "username",
    )
    .map_err(AppError::BadRequest)?;

    // ONE statement, so a request carrying name + company + username either lands whole or not at
    // all; `updated_at` is stamped here (nothing else in this app writes these columns).
    sqlx::query(
        r#"-- The fleet profile contract (kanban t_4fcbe895): name is required non-blank above,
           -- company/username are optional and clearable. `updated_at` is nullable-safe:
           -- accounts.updated_at is NOT NULL with a default, so NOW() is always writable.
           UPDATE accounts SET name = COALESCE($1, name),
                               username = COALESCE($2, username),
                               company = COALESCE($3, company),
                               updated_at = NOW()
           WHERE id = $4"#,
    )
    .bind(name.as_deref())
    .bind(body.username.as_deref().map(str::trim))
    .bind(body.company.as_deref().map(str::trim))
    .bind(account_uuid)
    .execute(&state.db)
    .await?;

    // Industry change: set as primary, swapping out previous primary if at limit
    if let Some(ref industry_slug) = body.industry_slug {
        // Get the industry ID
        let industry_id: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM industries WHERE slug = $1 AND is_active = true")
                .bind(industry_slug)
                .fetch_optional(&state.db)
                .await?
                .flatten();

        if let Some(ind_id) = industry_id {
            // Check if already assigned — if so just make it primary
            let already_assigned: bool = sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM account_industries WHERE account_id = $1 AND industry_id = $2"
            )
            .bind(account_uuid)
            .bind(ind_id)
            .fetch_one(&state.db)
            .await?
            > 0;

            if !already_assigned {
                // Plan limit, resolved from the entitlement model (`tier_features.limit_value` for
                // the account's plan tier) by `features::industry_limit`. This statement used to
                // join `plans` — the marketing/checkout table, whose `features` column is a jsonb
                // ARRAY and whose ids only coincide with `plan_tiers` for one row — so the cap was
                // silently ALWAYS 1 (never a 500, which is why two sweeps missed it; kanban
                // t_0961f382). Semantics of the returned value: -1 unlimited, 0 not available on
                // this plan, N > 0 cap N, and 1 when the tier does not configure the key.
                let industry_limit =
                    crate::features::industry_limit(&state.db, account_uuid).await?;

                let current_count = sqlx::query_scalar::<_, Option<i64>>(
                    "SELECT COUNT(*) FROM account_industries WHERE account_id = $1",
                )
                .bind(account_uuid)
                .fetch_one(&state.db)
                .await?
                .unwrap_or(0);

                if industry_limit == 0 {
                    return Err(AppError::UpgradeRequired(
                        "Industry dashboards are not available on your current plan. Upgrade to add one."
                            .to_string(),
                    ));
                }

                if industry_limit > 0 && current_count >= industry_limit {
                    return Err(AppError::BadRequest(format!(
                        "Plan limit reached: maximum {} industries. Upgrade your plan to add more.",
                        industry_limit
                    )));
                }

                sqlx::query(
                    r#"INSERT INTO account_industries (account_id, industry_id, is_primary)
                       VALUES ($1, $2, true)
                       ON CONFLICT (account_id, industry_id) DO UPDATE SET is_primary = true"#,
                )
                .bind(account_uuid)
                .bind(ind_id)
                .execute(&state.db)
                .await?;
            } else {
                // Already assigned — just set as primary
                sqlx::query(
                    "UPDATE account_industries SET is_primary = true WHERE account_id = $1 AND industry_id = $2"
                )
                .bind(account_uuid)
                .bind(ind_id)
                .execute(&state.db)
                .await?;
            }

            // Unset other primaries
            sqlx::query(
                r#"UPDATE account_industries SET is_primary = false
                   WHERE account_id = $1 AND industry_id != $2 AND is_primary = true"#,
            )
            .bind(account_uuid)
            .bind(ind_id)
            .execute(&state.db)
            .await?;
        }
    }

    // Return full profile (same shape as /me for consistency)
    let row = sqlx::query(
        r#"-- The tier shape lives in `plan_tiers`: accounts.plan_tier_id has an FK to plan_tiers(id), and
           -- features.rs / access::feature_gate resolve max_campaigns, max_entries_per_month and the
           -- enabled feature keys off that same table + tier_features. `plans` is the marketing/checkout
           -- table and never had max_campaigns / max_entries_per_month / an enabled-key JSONB, so this
           -- statement 500'd on EVERY call for EVERY account (plain-statement column drift, kanban
           -- t_c7ba0473; same class as t_cf7469bb, which missed this one because it is a JOIN).
           -- GET /api/v1/auth/me and PUT /api/v1/auth/profile share this statement verbatim.
           SELECT a.name, a.email, a.role, a.plan_tier_id,
                  a.username, a.company,
                  (SELECT ua.updated_at FROM user_avatars ua WHERE ua.user_id = a.id) AS avatar_updated_at,
                  t.name as plan_name,
                  t.slug as plan_slug,
                  (t.id IS NOT NULL) as plan_assigned,
                  CASE WHEN t.id IS NOT NULL THEN NULL ELSE (
                      -- The tier the GATES actually bound a tier-less workspace with
                      -- (features::effective_tier_id): the install's price-0, active tier in its
                      -- fixed order. Same predicate, so the console names the tier its limits come
                      -- from instead of inventing one.
                      SELECT pt.name FROM plan_tiers pt
                       WHERE COALESCE(pt.price_monthly, 0) = 0 AND COALESCE(pt.is_active, true)
                       ORDER BY COALESCE(pt.sort_order, 0), pt.created_at NULLS LAST, pt.slug
                       LIMIT 1
                  ) END as plan_effective_name,
                  COALESCE((
                      -- An included BOOLEAN feature carries NO limit_value (the row is
                      -- enabled=true, limit_value NULL), so the old COALESCE turned every one of
                      -- them into 0 — i.e. /auth/me told the console that an Enterprise account
                      -- (measured LIVE 2026-10-18: 25 such rows on that tier) had all_mechanics,
                      -- custom_domains, white_label, widget_embed, delivery_webhook ... switched
                      -- OFF while `tier_features.enabled` said otherwise. `1` is the map's "yes";
                      -- a numeric feature keeps its own limit (-1 = unlimited), and a feature that
                      -- is not enabled is still absent from the map entirely.
                      SELECT jsonb_object_agg(f.key, CASE WHEN tf.limit_value IS NULL THEN 1 ELSE tf.limit_value END)
                      FROM tier_features tf
                      JOIN features f ON f.id = tf.feature_id
                      WHERE tf.tier_id = t.id AND tf.enabled
                  ), '{}'::jsonb) as features,
                  t.max_campaigns,
                  t.max_entries_per_month,
                  COALESCE(t.price_monthly::float8, 0.0) as price_monthly,
                  COALESCE(t.price_annual::float8, 0.0) as price_annual
           FROM accounts a
           LEFT JOIN plan_tiers t ON a.plan_tier_id = t.id
           WHERE a.id = $1"#,
    )
    .bind(account_uuid)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;

    let name: Option<String> = row.get("name");
    let email: String = row.get("email");
    let role: String = row.get("role");
    let features: serde_json::Value = row.get("features");

    let industries: Vec<Value> = sqlx::query(
        r#"SELECT i.id, i.name, i.slug, i.icon, ai.is_primary
           FROM account_industries ai
           JOIN industries i ON i.id = ai.industry_id
           WHERE ai.account_id = $1
           ORDER BY ai.is_primary DESC, i.sort_order"#,
    )
    .bind(account_uuid)
    .fetch_all(&state.db)
    .await?
    .iter()
    .map(|r| {
        json!({
            "id": r.get::<Uuid, _>("id"),
            "name": r.get::<String, _>("name"),
            "slug": r.get::<String, _>("slug"),
            "icon": r.get::<Option<String>, _>("icon"),
            "is_primary": r.get::<bool, _>("is_primary"),
        })
    })
    .collect();

    // Same entitlement definition as me() and as the PUT enforcement above — see
    // features::industry_limit (kanban t_0961f382).
    let industry_limit: i32 =
        crate::features::industry_limit(&state.db, account_uuid).await? as i32;

    // Same profile fields as /me, from the same shared statement (see the note on that SELECT):
    // the console reads this response back into the form it just saved, so the two shapes must
    // agree or the form would repaint itself from a different source than the one it saved to.
    let username: Option<String> = row.get("username");
    let company: Option<String> = row.get("company");
    let avatar_at: Option<chrono::DateTime<chrono::Utc>> = row.get("avatar_updated_at");
    let avatar_url = avatar_at
        .map(|t| {
            format!(
                "/api/v1/auth/avatar/{}?v={}",
                user.account_id,
                t.timestamp()
            )
        })
        .unwrap_or_default();
    let plan_name: Option<String> = row.get("plan_name");
    // The REAL tier name, never an invented one. An account whose tier did not come back (a
    // hand-minted or fleet-probe row holding `plan_tier_id = NULL`) reads NULL here, so the console
    // says "no plan chosen yet" instead of telling the workspace it is on a tier called Free — a
    // false statement about what it bought (fleet rule: FunnelSwift / ADASwift / missedcall /
    // WorkflowSwift all publish the same pair). `plan_assigned` is that distinction, and
    // `plan_effective_name` names the tier the GATES actually bound the workspace with
    // (features::effective_tier_id: the install's price-0 tier, same predicate).
    let plan_label = plan_name.clone();
    let plan_assigned: bool = row.get("plan_assigned");
    let plan_effective_name: Option<String> = row.get("plan_effective_name");
    let plan_slug: Option<String> = row.get("plan_slug");
    let plan_tier_id: Option<uuid::Uuid> = row.get("plan_tier_id");
    let max_campaigns: Option<i32> = row.get("max_campaigns");
    let max_entries: Option<i32> = row.get("max_entries_per_month");
    // The account's OWN tier price (plan_tiers), so the tenant view never has to price its own
    // plan by slug-joining the public `plans` catalogue (kanban t_1a29087b). Same decode
    // convention as tier_handler.rs / admin_handler.rs: numeric -> float8 in SQL, f64 here.
    let price_monthly: f64 = row.get("price_monthly");
    let price_annual: f64 = row.get("price_annual");

    Ok(Json(json!({
        "user": {
            "id": user.account_id,
            "email": email,
            "name": name.unwrap_or_default(),
            "role": role,
            // The account's own profile (kanban t_4fcbe895). `plan_name` is the REAL tier; the
            // console paints this and never the raw role word.
            "username": username.clone().unwrap_or_default(),
            "company": company.clone().unwrap_or_default(),
            "avatar_url": avatar_url,
            "plan_name": plan_label,
            "plan_assigned": plan_assigned,
            "plan_effective_name": plan_effective_name,
            "plan_tier_id": plan_tier_id,
            "plan": {
                "name": plan_name,
                "slug": plan_slug,
                "features": features,
                "max_campaigns": max_campaigns.unwrap_or(0),
                "max_entries_per_month": max_entries.unwrap_or(0),
                "price_monthly": price_monthly,
                "price_annual": price_annual,
            },
            "industries": industries,
            "industry_limit": industry_limit,
        },
        // The fleet profile contract's own reply shape (kanban t_4fcbe895, matching the FunnelSwift
        // reference): the write reports `{"status":"ok"}`. The full user object rides along too,
        // because this app's console re-reads the row it just saved from this same response.
        "status": "ok"
    })))
}

/// PUT /api/v1/auth/password
pub async fn change_password(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<ChangePasswordInput>,
) -> Result<Json<Value>, AppError> {
    // The fleet profile contract's floor (kanban t_4fcbe895): the console refuses a short password
    // before sending, and this is the authoritative backstop for any other caller.
    if body.new_password.len() < 8 {
        return Err(AppError::BadRequest(
            "New password must be at least 8 characters".to_string(),
        ));
    }

    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account id".to_string()))?;

    // Verify current password
    let row = sqlx::query(r#"SELECT password_hash FROM accounts WHERE id = $1"#)
        .bind(account_uuid)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;

    let password_hash: Option<String> = row.get("password_hash");

    match password_hash {
        Some(ref hash) => {
            if !verify_password(&body.current_password, hash) {
                // 401, not 403: the fleet profile contract names this refusal, and a client cannot
                // act on "forbidden" (it reads as "you may not use this screen") whereas a 401 on a
                // credential check means exactly "that password is wrong, try again" (kanban
                // t_4fcbe895, matching the FunnelSwift reference). The caller IS authenticated —
                // their bearer token got them this far — so the only secret in question is the one
                // they just typed.
                return Err(AppError::Unauthorized(
                    "Current password is incorrect".to_string(),
                ));
            }
        }
        None => {
            return Err(AppError::Unauthorized(
                "No password set for this account".to_string(),
            ));
        }
    }

    let new_hash = hash_password(&body.new_password)?;

    // SESSION REVOCATION (2026-10-20): changing the password also ends every JWT issued BEFORE it.
    // Measured before this: a token minted before the change kept answering 200 afterwards, so the
    // one action a user takes when they believe their session is stolen revoked nothing.
    //
    // ...AND THE CALLER'S OWN SESSION IS RE-MINTED (cron 2026-11-06). The bump above kills the token
    // in hand as well, so this used to answer 200 and leave the tab that pressed the button holding
    // a dead JWT: the Profile screen said "Password changed" while every panel behind it answered
    // 401 until the customer signed out and back in. `logout_all` below has carried the fix since it
    // shipped — mint from the SAME statement's `session_epoch` (the counter, not a floored
    // timestamp, so a device that signed in during this same wall-clock second is still told apart
    // from the fresh token) and return it. Doing it here makes the fleet consistent: FunnelSwift,
    // ADASwift and MissedCall never invalidate the caller's session on a password change; this app
    // and WorkflowSwift did.
    //
    // The re-minted token carries the account's CURRENT email and role read from the same row, never
    // echoed from the old claim, so a claim narrowed since cannot be re-blessed here.
    let row = sqlx::query(
        "UPDATE accounts
            SET password_hash = $1,
                sessions_valid_from = NOW(),
                session_epoch = COALESCE(session_epoch, 1) + 1
          WHERE id = $2
      RETURNING session_epoch::bigint, email, role",
    )
    .bind(&new_hash)
    .bind(account_uuid)
    .fetch_one(&state.db)
    .await?;

    let session_epoch: i64 = row.get("session_epoch");
    let email: String = row.get("email");
    let role: String = row.get("role");
    let token = create_jwt(
        &account_uuid.to_string(),
        &email,
        &role,
        &state.config.jwt_secret,
        Some(session_epoch),
        None,
    )?;

    Ok(Json(
        json!({ "status": "password_updated", "token": token }),
    ))
}

/// `POST /api/v1/auth/logout-all` — end every OTHER signed-in device on this account.
///
/// The machinery already existed and nothing could reach it: a password change or reset bumps
/// `accounts.sessions_valid_from`, and the boundary read (`security::auth::guard_account_exists`)
/// refuses any JWT minted before it. Measured 2026-11-01: no route and no console control would bump
/// that column on its own, so a customer who believes someone else is in their account had exactly
/// one option — change the password they already know — and a customer whose picture of the intruder
/// is "an old phone I sold" had none at all.
///
/// This is the missing verb. It bumps the same column and then mints a FRESH token in the same
/// second, so the device that pressed the button stays signed in (the boundary read floors the
/// column to a second, so a session minted in the same second as the change is allowed) while every
/// other JWT dies at its next request. The new token is in the response because the caller's own old
/// token is now dead too — a 200 that silently signed the caller out of the tab they were looking at
/// would be a trap.
///
/// Idempotent: pressing it twice costs nothing, the second bump only moves the line forward. The
/// account comes from the caller's own token, so there is no id in the path to spoof.
pub async fn logout_all(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Invalid account id".to_string()))?;

    // The row is read (not the claims) so the re-minted token carries the account's CURRENT email
    // and role: a claim that has since been narrowed must not be re-blessed by this route.
    let row = sqlx::query("SELECT email, role FROM accounts WHERE id = $1")
        .bind(account_uuid)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::Unauthorized("Account not found".to_string()))?;
    let email: String = row.get("email");
    let role: String = row.get("role");

    // A counter bump, not just a timestamp (2026-11-01): the row's version moves, so every token
    // minted under the old one is refused at its next request — including a device that signed in
    // during this same wall-clock second, which the floored timestamp could not tell apart from the
    // fresh token below (measured live: it stayed signed in).
    let session_epoch: i64 = sqlx::query_scalar(
        "UPDATE accounts
            SET sessions_valid_from = NOW(),
                session_epoch = COALESCE(session_epoch, 1) + 1,
                updated_at = NOW()
          WHERE id = $1
      RETURNING session_epoch::bigint",
    )
    .bind(account_uuid)
    .fetch_one(&state.db)
    .await?;

    let token = create_jwt(
        &account_uuid.to_string(),
        &email,
        &role,
        &state.config.jwt_secret,
        Some(session_epoch),
        None,
    )?;

    Ok(Json(json!({
        "status": "ok",
        "message": "Every other device has been signed out. This one stays signed in.",
        "token": token,
    })))
}

/// `POST /api/v1/auth/initial-password` — the customer sets the first password they will ever know.
///
/// Signup mints a password and MAILS it, and that mail is the only way in. When the send does not go
/// out (the provider refuses, or the address is one the sender withholds) the account is left with a
/// password nobody has seen — and until now the signup page still promised the mail, so the customer
/// held an account they could not enter and had no self-service way to fix it.
/// `accounts.password_undelivered` marks exactly that state and nothing else; this door is the way
/// out, and it is deliberately ONE-SHOT: the UPDATE writes the chosen password and clears the latch
/// in the same statement, so a second call finds nothing to set and is refused.
///
/// No current password is asked for — the state this door exists for is precisely "the customer has
/// never seen a password". What authenticates the caller is the token the signup response already
/// carried for that minted account, and the latch keeps the offer available only while nothing has
/// delivered or been used.
pub async fn set_initial_password(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<SetInitialPasswordInput>,
) -> Result<Json<Value>, AppError> {
    if body.password.len() < 8 {
        return Err(AppError::BadRequest(
            "Password must be at least 8 characters".to_string(),
        ));
    }

    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account id".to_string()))?;

    let new_hash = hash_password(&body.password)?;

    // One statement, one shot: the latch is a WHERE condition AND is cleared by the same write, so
    // two racing calls cannot both succeed and a replay after the first finds no row.
    // THIS DOOR RE-MINTS THE CALLER'S SESSION (2026-11-06). The UPDATE above moves
    // `sessions_valid_from` and bumps `session_epoch`, so the signup token that authenticated this
    // very call is dead the moment it commits: the customer who just chose the first password they
    // will ever know was answered 200 and then threw out of the tab, straight onto the sign-in form
    // to type it. Measured live 2026-11-06: initial-password 200 {"status":"password_set"}, then
    // GET /auth/me with the same bearer 401 "This session is no longer valid". Mint from the SAME
    // statement's `session_epoch` (the counter, not a floored timestamp, so a device that signed in
    // during this same wall-clock second is still told apart) and hand the token back — the shape
    // `change_password` and `logout_all` already use. Email and role are read from the row, never
    // echoed from the claim, so a claim narrowed since cannot be re-blessed here.
    let updated = sqlx::query(
        r#"UPDATE accounts
              SET password_hash = $1, password_undelivered = false,
                  sessions_valid_from = NOW(),
                  session_epoch = COALESCE(session_epoch, 1) + 1
            WHERE id = $2 AND password_undelivered = true
        RETURNING session_epoch::bigint, email, role"#,
    )
    .bind(&new_hash)
    .bind(account_uuid)
    .fetch_optional(&state.db)
    .await?;

    match updated {
        Some(row) => {
            let session_epoch: i64 = row.get("session_epoch");
            let email: String = row.get("email");
            let role: String = row.get("role");
            let token = create_jwt(
                &account_uuid.to_string(),
                &email,
                &role,
                &state.config.jwt_secret,
                Some(session_epoch),
                None,
            )?;
            Ok(Json(json!({ "status": "password_set", "token": token })))
        }
        // NOT a 400: the request was well-formed and the caller is entitled to the account — there
        // is simply nothing left to do, because a password they can already use is on the row.
        None => Err(AppError::Conflict(
            "This account already has a password you can use. Sign in with it, or use \"Forgot password?\" to reset it.".to_string(),
        )),
    }
}

/// `POST /api/v1/auth/avatar` — store the caller's own profile picture.
///
/// Storage decision (kanban t_4fcbe895). This container binds only its release binary and
/// `migrations/` (`docker inspect incentiveswift`), so a file written at run time lives inside the
/// container and dies with the next recreate — and no host webroot could serve it either. The bytes
/// are therefore held in `user_avatars` (one row per account, migration zz_is12) and streamed back
/// by [`get_avatar`]. The multipart read, the size cap and the magic-byte sniff are
/// `crate::image_store`'s — the ONE accept/store/serve path, shared with the account's own email
/// logo (kanban t_feab8aff).
pub async fn upload_avatar(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    headers: HeaderMap,
    request: Request,
) -> Result<Json<Value>, AppError> {
    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Invalid account id".to_string()))?;

    // The ONE shared image path: a multipart form OR a raw image body, the 2 MB envelope cap, and
    // the magic-byte sniff to PNG / JPEG / GIF / WebP. Every refusal is a 4xx.
    let (content_type, bytes) =
        crate::image_store::read_request_image(&state, &headers, request).await?;

    sqlx::query(
        r#"-- One picture per account: a later upload REPLACES the bytes in place, so the row's
           -- updated_at (which /auth/me turns into the `?v=` cache stamp) always tracks the bytes.
           INSERT INTO user_avatars (user_id, content_type, bytes, updated_at)
           VALUES ($1, $2, $3, NOW())
           ON CONFLICT (user_id) DO UPDATE
             SET content_type = EXCLUDED.content_type,
                 bytes = EXCLUDED.bytes,
                 updated_at = NOW()"#,
    )
    .bind(account_uuid)
    .bind(&content_type)
    .bind(&bytes)
    .execute(&state.db)
    .await
    .map_err(|e| AppError::Internal(format!("DB error: {e}")))?;

    // NO URL is stored anywhere: /auth/me derives it from this row, so a replaced picture can never
    // leave a stale reference behind. The URL is still returned here (`?v=` stamped now) so the
    // console repaints its header without a second round trip.
    let avatar_url = format!(
        "/api/v1/auth/avatar/{}?v={}",
        user.account_id,
        chrono::Utc::now().timestamp()
    );

    Ok(Json(json!({
        "status": "ok",
        "avatar_url": avatar_url,
        "content_type": content_type,
    })))
}

/// `DELETE /api/v1/auth/avatar` — remove the caller's OWN profile picture.
///
/// The upload twin only ever REPLACES the row (`ON CONFLICT (user_id) DO UPDATE`), so before this
/// route existed a picture could be swapped for another one but never taken down: an operator who
/// wanted their initials back had no way to ask, and the console could only offer "Upload picture".
/// The account's own email-branding logo has had its own DELETE since it shipped
/// (`DELETE /api/v1/settings/branding/logo`), so this closes the same gap on the profile.
///
/// It writes the SESSION's own account — there is no path id to spoof, the same rule `upload_avatar`
/// follows — and it is idempotent: `removed` reports whether a row was actually there, so calling it
/// on an account with no picture answers 200 rather than inventing a 404 for a state that is already
/// what the caller asked for. `avatar_url` comes back empty so the caller can repaint from the
/// response instead of re-reading `/auth/me`.
///
/// ONE row carries the picture on this app: the BYTES in `user_avatars`. There is no pointer column
/// to clear alongside them — `accounts` has no `avatar_url` (migration zz_is12) and `/auth/me`
/// DERIVES the URL from this row's `updated_at`, so removing the row IS what clears the URL and
/// makes the console fall back to its initial-letter placeholder. (Contrast ADASwift, whose
/// `users.avatar_url` pointer has to be nulled in the same transaction or `/auth/me` keeps handing
/// the console a URL that 404s.)
pub async fn delete_avatar(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Invalid account id".to_string()))?;

    let removed = sqlx::query("DELETE FROM user_avatars WHERE user_id = $1")
        .bind(account_uuid)
        .execute(&state.db)
        .await
        .map_err(|e| AppError::Internal(format!("DB error: {e}")))?
        .rows_affected();

    Ok(Json(json!({
        "status": "ok",
        "removed": removed,
        "avatar_url": "",
    })))
}

/// `GET /api/v1/auth/avatar/:user_id` — stream a stored profile picture back.
///
/// Deliberately reachable with NO credential (see `security::route_policy::PUBLIC_ROUTES`): an HTML
/// `<img src>` cannot carry the bearer token, and a profile picture is not a secret. The route can
/// only ever return the picture one account uploaded — the id is an unguessable uuid, the stored
/// `content_type` was sniffed from the bytes at upload time, and an account with no picture answers
/// 404 so the console falls back to its initial-letter placeholder.
pub async fn get_avatar(
    State(state): State<AppState>,
    Path(user_id): Path<String>,
) -> Result<Response, AppError> {
    let uid = Uuid::parse_str(&user_id)
        .map_err(|_| AppError::NotFound("No such profile picture".to_string()))?;

    let row: Option<(String, Vec<u8>)> =
        sqlx::query_as("SELECT content_type, bytes FROM user_avatars WHERE user_id = $1")
            .bind(uid)
            .fetch_optional(&state.db)
            .await?;

    let (content_type, bytes) =
        row.ok_or_else(|| AppError::NotFound("No such profile picture".to_string()))?;

    // The shared response arm (crate::image_store): the sniffed type pinned, `nosniff`, and caching
    // that never invites a shared cache to keep one customer's picture.
    crate::image_store::image_response(content_type, bytes)
}

/// `POST /api/v1/auth/close-account` body — the owner's own decision to close the account.
#[derive(Deserialize)]
pub struct CloseAccountInput {
    pub password: String,
    /// The word the console asks them to type. Judged HERE as well as in the browser, so a bare
    /// API call cannot close an account with one careless request.
    pub confirm: String,
}

/// Fleet standard §3.1 (account closure + erasure): the ONLY path in is a signed-in human session,
/// never an issued API key. An API key resolves to the literal role `"api_key"` (see
/// `security::auth::resolve_identity`); a session JWT always carries the account's own role. This
/// is the discriminator that makes "session only" explicit rather than incidental — a key that
/// happens to also hold the password must still be refused, not let through to the password check.
fn refuse_api_key(user: &AuthenticatedUser) -> Result<(), AppError> {
    if user.role == "api_key" {
        return Err(AppError::Unauthorized(
            "This action needs a signed-in session, not an API key".to_string(),
        ));
    }
    Ok(())
}

/// `POST /api/v1/auth/close-account` — the account's own owner closes it (2026-11-11).
///
/// Before this there was no way for a customer to close their own account: the only lever was
/// asking support to DELETE the row, and every foreign key to `accounts` CASCADEs — campaigns,
/// contact_tenants, the loyalty journal, the ledger — so a privacy request would have destroyed a
/// business's history as a side effect. A closure is therefore a STATE, not a deletion:
///
///   * `closed_at` records the decision (migration zz_is27), so the operator can still see the
///     workspace, its ledger and its invoices;
///   * `password_hash` is cleared, so no password can ever match again;
///   * `session_epoch` is bumped in the SAME statement, so every token minted before the closure
///     is refused at its next request (the boundary read judges the counter, not the clock);
///   * issued API keys are retired and legacy credentials deleted, because those are DURABLE by
///     design and are never measured against the session counter — leaving them would let a closed
///     account keep calling the API;
///   * `login` and `forgot_password` both refuse a closed account by name, so a reset link cannot
///     quietly reopen it.
///
/// The password is re-verified here exactly as a password change does: the bearer token proves who
/// is asking, but only the password proves the person holding the session is the owner.
///
/// Idempotent: closing an already-closed account answers the same `account_closed`.
pub async fn close_account(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<CloseAccountInput>,
) -> Result<Json<Value>, AppError> {
    refuse_api_key(&user)?;

    if !body.confirm.trim().eq_ignore_ascii_case("CLOSE") {
        return Err(AppError::BadRequest(
            "Type CLOSE to confirm closing the account".to_string(),
        ));
    }

    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Invalid account id".to_string()))?;

    let row = sqlx::query("SELECT password_hash, role, closed_at FROM accounts WHERE id = $1")
        .bind(account_uuid)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;

    let already_closed: Option<chrono::DateTime<chrono::Utc>> = row.get("closed_at");
    if already_closed.is_some() {
        return Ok(Json(json!({
            "status": "account_closed",
            "closed_at": already_closed,
        })));
    }

    // A platform operator account closes workspaces; it is not a customer, and losing it from a
    // dashboard button would take the console away from the person who runs the install.
    let role: String = row.get("role");
    if role == "admin" || role == "super_admin" {
        return Err(AppError::Forbidden(
            "A platform operator account cannot be closed from this screen.".to_string(),
        ));
    }

    let password_hash: Option<String> = row.get("password_hash");
    match password_hash {
        Some(ref hash) => {
            if !verify_password(&body.password, hash) {
                // 401, matching the password-change refusal: the caller is authenticated, so the
                // only secret in question is the one they just typed.
                return Err(AppError::Unauthorized(
                    "Your password is incorrect".to_string(),
                ));
            }
        }
        None => {
            return Err(AppError::BadRequest(
                "This account has no password set, so it cannot be closed from this screen."
                    .to_string(),
            ));
        }
    }

    // The session counter (`session_epoch`) already kills every VERSIONED token at this instant, but
    // it cannot judge a token that carries no `sv` (the shape `admin_handler::create_jwt` mints for an
    // impersonation session) — that one is judged by `iat` against `sessions_valid_from`, and the
    // boundary floors the line to a whole second and deliberately ALLOWS a token whose `iat` EQUALS
    // it. So the line is pushed ONE SECOND past the current second (kanban t_a7117d0c), the shape
    // ADASwift proved (88803aa, beaba5f). Measured live BEFORE this fix
    // (probe-closeacct-sec-inc-*): the close answered 200, the row carried `sessions_valid_from`
    // floored to the same second as the token's `iat`, and that token still read
    // `/api/v1/auth/me` 200. Nothing can be minted in the future and a closed account cannot sign in
    // at all, so moving the line forward a second revokes every token in existence.
    let closed_at: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
        "UPDATE accounts
            SET closed_at = NOW(),
                password_hash = NULL,
                sessions_valid_from = date_trunc('second', NOW()) + interval '1 second',
                session_epoch = COALESCE(session_epoch, 1) + 1,
                password_undelivered = false
          WHERE id = $1
      RETURNING closed_at",
    )
    .bind(account_uuid)
    .fetch_one(&state.db)
    .await?;

    // Durable credentials are NOT covered by the session counter, so they are retired explicitly.
    //
    // FAILURE POLICY — the customer's right to close outranks audit completeness. The `accounts`
    // row was already committed as closed above, so NOTHING here can un-close the account. The bulk
    // revoke and its `api_key_events` ledger rows share ONE transaction, so every key that stops
    // authenticating here either lands with its `action='revoked'` row (metadata
    // `{"source":"account_close"}`) or neither change does. If that transaction fails for ANY
    // reason — including a broken `api_key_events` table — the failure is logged at ERROR level and
    // the close still returns success. Audit completeness is best-effort here and must never block
    // a customer from closing their account.
    let revoke_and_audit: Result<(), AppError> = async {
        let mut tx = state.db.begin().await?;
        // Read every key this close is about to disable (id, prefix, owner) BEFORE the write, so
        // each ledger row can name the exact credential — prefix only, never a secret.
        let keys = sqlx::query_as::<_, (Uuid, String, Uuid)>(
            "SELECT id, prefix, tenant_id FROM api_keys \
             WHERE user_id = $1 AND is_active = true FOR UPDATE",
        )
        .bind(account_uuid)
        .fetch_all(&mut *tx)
        .await?;
        sqlx::query("UPDATE api_keys SET is_active = false, updated_at = now() WHERE user_id = $1")
            .bind(account_uuid)
            .execute(&mut *tx)
            .await?;
        // The REVOKE above must survive any audit problem: a missing or broken ledger must never leave a
        // closed account holding a live credential. So the audit writes sit behind a savepoint — if they
        // fail, we roll back only the audit, log at ERROR, and still commit the revocation.
        sqlx::query("SAVEPOINT account_close_audit")
            .execute(&mut *tx)
            .await?;
        let mut audit_ok = true;
        for (key_id, prefix, owner_id) in &keys {
            if let Err(e) = crate::handlers::api_keys::record_api_key_event(
                &mut *tx,
                *key_id,
                *owner_id,
                "revoked",
                prefix,
                Some(account_uuid),
                Some(json!({ "source": "account_close" })),
            )
            .await
            {
                audit_ok = false;
                tracing::error!(
                    error = %e,
                    account = %account_uuid,
                    key = %key_id,
                    "account close: lifecycle ledger write failed; the API key is still revoked \
                     (revocation is committed, audit for this key is missing)"
                );
                break;
            }
        }
        if !audit_ok {
            sqlx::query("ROLLBACK TO SAVEPOINT account_close_audit")
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
    .await;

    if let Err(e) = revoke_and_audit {
        tracing::error!(
            error = %e,
            account = %account_uuid,
            "account close: could not retire api_keys and write their lifecycle ledger; the account remains closed"
        );
    }
    if let Err(e) = sqlx::query("DELETE FROM api_credentials WHERE account_id = $1")
        .bind(account_uuid)
        .execute(&state.db)
        .await
    {
        tracing::warn!(
            "could not retire legacy credentials for closed account {account_uuid}: {e}"
        );
    }

    tracing::info!("account {account_uuid} closed by its owner");
    Ok(Json(json!({
        "status": "account_closed",
        "closed_at": closed_at,
    })))
}

/// `POST /api/v1/auth/erase-data` body — the owner's own decision to erase their data.
#[derive(Deserialize)]
pub struct EraseDataInput {
    pub password: String,
    /// The word the console asks them to type. Judged HERE as well as in the browser.
    pub confirm: String,
}

/// `POST /api/v1/auth/erase-data` — the account's own owner erases it (2026-11-24).
///
/// Closure (above) is a STATE — `closed_at` is set and the data is kept 30 days. Erasure is the
/// destructive twin the fleet standard requires (GDPR/CCPA-style right to erasure): the account
/// row is deleted and every FK to `accounts(id)` CASCADEs (campaigns, the loyalty journal, the
/// credit ledger, …). Only what the law keeps survives:
///
///   * billing documents (invoices / payment receipts), copied DETACHED into
///     `account_erasure_billing_docs` — the money facts, never the account id/email/name;
///   * ONE audit row in `account_erasures` (actor + timestamp, never a password or token).
///
/// The gates are the same shape as closure and run in the same order:
///   * session only — an issued API key is refused before anything else (`refuse_api_key`);
///   * the literal word `DELETE`, judged server-side so a bare call cannot skip it;
///   * a platform operator account cannot be erased from a dashboard button;
///   * the password re-verified, so a stolen session alone is not enough.
///
/// Everything runs in ONE transaction: the audit row, the detached billing docs, the explicit
/// purge of the plain-uuid ledger/compliance tables (which carry no FK and would survive the
/// cascade), and the account DELETE itself. Either the account is gone with its audit row, or
/// nothing changed.
pub async fn erase_data(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<EraseDataInput>,
) -> Result<Json<Value>, AppError> {
    refuse_api_key(&user)?;

    if !body.confirm.trim().eq_ignore_ascii_case("DELETE") {
        return Err(AppError::BadRequest(
            "Type DELETE to confirm erasing your data".to_string(),
        ));
    }

    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Invalid account id".to_string()))?;

    let row = sqlx::query("SELECT password_hash, role, tenant_id FROM accounts WHERE id = $1")
        .bind(account_uuid)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;

    // A platform operator account is not a customer and cannot be erased from a dashboard button.
    let role: String = row.get("role");
    if role == "admin" || role == "super_admin" {
        return Err(AppError::Forbidden(
            "A platform operator account cannot be erased from this screen.".to_string(),
        ));
    }

    let password_hash: Option<String> = row.get("password_hash");
    match password_hash {
        Some(ref hash) => {
            if !verify_password(&body.password, hash) {
                return Err(AppError::Unauthorized(
                    "Your password is incorrect".to_string(),
                ));
            }
        }
        None => {
            return Err(AppError::BadRequest(
                "This account has no password set, so it cannot be erased from this screen."
                    .to_string(),
            ));
        }
    }

    // `tenant_id` is the account's grouping key (`tenant_id = self` for accounts minted since
    // migration zz_is28; some legacy rows carry a dangling value). The compliance/log tables
    // (`email_consent`, `email_message_log`, …) key on `tenant_id` rather than on `accounts.id`,
    // so the explicit purge below matches BOTH this account's id and its tenant_id. `tenant_id`
    // is unique per account (measured 2026-11-24), so matching it cannot reach another customer.
    let tenant_id: Option<Uuid> = row.get("tenant_id");
    let tenant_key = tenant_id.unwrap_or(account_uuid);

    let erased_at: chrono::DateTime<chrono::Utc> = async {
        let mut tx = state.db.begin().await?;

        // 1. The ONE audit row, written FIRST so a later failure cannot lose the record of who
        //    erased their data and when. `account_id` is a plain uuid on this table — no FK — so
        //    the account DELETE below cannot cascade it away.
        let (erasure_id, erased_at): (Uuid, chrono::DateTime<chrono::Utc>) = sqlx::query_as(
            "INSERT INTO account_erasures (account_id) VALUES ($1) RETURNING id, erased_at",
        )
        .bind(account_uuid)
        .fetch_one(&mut *tx)
        .await?;

        // 2. Billing documents, DETACHED from the account (no id/email/name — money facts only).
        //    Two source shapes feed one retained shape:
        //      checkout_sessions         — plan checkout / invoices (numeric amount).
        //      stripe_checkout_sessions  — payment receipts (integer cents).
        sqlx::query(
            r#"INSERT INTO account_erasure_billing_docs
                   (erasure_id, provider, amount, currency, description, status, reference, charged_at)
               SELECT $1, payment_provider, price_amount, price_currency, description, status,
                      provider_session_id, created_at
                 FROM checkout_sessions WHERE account_id = $2"#,
        )
        .bind(erasure_id)
        .bind(account_uuid)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            r#"INSERT INTO account_erasure_billing_docs
                   (erasure_id, provider, amount, currency, description, status, reference, charged_at)
               SELECT $1, 'stripe', (amount::numeric / 100.0), 'usd', 'Credit top-up', status,
                      stripe_session_id, COALESCE(completed_at, created_at)
                 FROM stripe_checkout_sessions WHERE account_id = $2"#,
        )
        .bind(erasure_id)
        .bind(account_uuid)
        .execute(&mut *tx)
        .await?;

        // 3. Plain-uuid account references that carry NO FK and would SURVIVE the cascade: the
        //    key lifecycle ledger, the reveal audit, the email compliance/log tables and feedback.
        //    They key on the account id OR its tenant_id — both spellings, for rows that predate
        //    "tenant_id = self".
        sqlx::query(
            "DELETE FROM api_key_events WHERE owner_id IN ($1, $2) OR actor_user_id IN ($1, $2)",
        )
        .bind(account_uuid)
        .bind(tenant_key)
        .bind(account_uuid)
        .bind(tenant_key)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM api_key_reveals WHERE tenant_id IN ($1, $2) OR user_id IN ($1, $2)")
            .bind(account_uuid)
            .bind(tenant_key)
            .bind(account_uuid)
            .bind(tenant_key)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM email_consent WHERE tenant_id IN ($1, $2)")
            .bind(account_uuid)
            .bind(tenant_key)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM email_message_log WHERE tenant_id IN ($1, $2)")
            .bind(account_uuid)
            .bind(tenant_key)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM email_suppressions WHERE tenant_id IN ($1, $2)")
            .bind(account_uuid)
            .bind(tenant_key)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM feedback WHERE tenant_id IN ($1, $2) OR user_id IN ($1, $2)")
            .bind(account_uuid)
            .bind(tenant_key)
            .bind(account_uuid)
            .bind(tenant_key)
            .execute(&mut *tx)
            .await?;

        // 4. The quiz RESTRICT chain, cleared BEFORE the account row so the cascade cannot stop
        //    dead on it (kanban t_67a2a2cb, 2026-12-10). `quizzes` cascades from `accounts`, but
        //    `quiz_versions.quiz_id` and `quiz_sessions.quiz_version_id` are BOTH ON DELETE
        //    RESTRICT — the only two RESTRICT foreign keys in this database — so any owner who
        //    ever built a quiz got a 500 (`quiz_versions_quiz_id_fkey`) instead of an erasure.
        //    ORDER IS THE POINT: sessions first, then break the circular
        //    `quizzes.active_version_id` reference, then the versions, then the quizzes. The
        //    audit row written in step 1 is what makes a PUBLISHED version deletable here and
        //    nowhere else (`quiz_version_is_immutable()` permits it only inside the transaction
        //    that records this account's erasure — migrations/zzzzzz_is46_*).
        sqlx::query(
            r#"DELETE FROM quiz_sessions
                WHERE quiz_version_id IN (
                    SELECT qv.id FROM quiz_versions qv
                      JOIN quizzes q ON q.id = qv.quiz_id
                     WHERE q.tenant_id IN ($1, $2))"#,
        )
        .bind(account_uuid)
        .bind(tenant_key)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE quizzes SET active_version_id = NULL WHERE tenant_id IN ($1, $2)")
            .bind(account_uuid)
            .bind(tenant_key)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "DELETE FROM quiz_versions WHERE quiz_id IN (SELECT id FROM quizzes WHERE tenant_id IN ($1, $2))",
        )
        .bind(account_uuid)
        .bind(tenant_key)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM quizzes WHERE tenant_id IN ($1, $2)")
            .bind(account_uuid)
            .bind(tenant_key)
            .execute(&mut *tx)
            .await?;

        // 5. The account row itself. Every remaining FK to `accounts(id)` CASCADEs from here
        //    (campaigns, entries, tags, offers, workspaces, api_keys, api_credentials, …). Sessions
        //    and keys die with the row: the boundary read refuses a token whose `sub` names a gone
        //    account, and the CASCADE revokes every issued key.
        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(account_uuid)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;
        Ok::<_, AppError>(erased_at)
    }
    .await?;

    tracing::info!("account {account_uuid} erased by its owner");
    Ok(Json(json!({
        "status": "account_erased",
        "erased_at": erased_at,
    })))
}

/// POST /api/v1/auth/forgot-password
pub async fn forgot_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ForgotPasswordInput>,
) -> Result<Json<Value>, AppError> {
    // The reset door is NOT a bypass (fleet standard, kanban t_d23c3605). It carries the same
    // per-account + per-address lockout as sign-in, in ITS OWN buckets — so hammering it can
    // never clear a sign-in lock, and it cannot be used to probe addresses at wire speed.
    // EVERY well-formed call spends the allowance, whether or not the account exists: an
    // existing address and an absent one are indistinguishable here, which is the point.
    let ip = crate::login_throttle::client_identity(&headers);
    let account_digest = crate::login_throttle::account_digest(&body.email);
    let door = crate::login_throttle::Door::Forgot;
    if let Some(hit) = state
        .login_throttle
        .check(door, &account_digest, &ip)
        .await?
    {
        let bucket = hit.bucket;
        tracing::warn!(
            target: "auth_audit",
            event = "auth_refused",
            door = door.as_str(),
            bucket = bucket.as_str(),
            ip = ip.as_str(),
            seconds_left = hit.seconds,
            "password-reset request refused (locked): bucket={bucket} ip={ip} seconds_left={}",
            hit.seconds
        );
        return Err(AppError::TooManyAttempts {
            retry_after_secs: hit.seconds,
        });
    }
    let subject = crate::login_throttle::masked_email(&body.email);

    // The SAME boundary rule as `register`, from the same function: an address that could never
    // receive the reset mail is refused with the same 4xx/field shape instead of silently reporting
    // "if the email exists\u2026" for an address that cannot exist as a mailbox. The reply stays
    // unconditional for every well-formed address, so it still leaks nothing about accounts.
    let email = email_addr::normalize(&body.email).map_err(AppError::BadRequest)?;

    // Check if account exists. The NAME travels with the id so the reset mail can greet the
    // customer by name instead of the hard-coded "Hi there," it used to send (fixed 2026-10-13,
    // cron `default`) — the app already knows who they are.
    let account: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT id, coalesce(name, '') FROM accounts WHERE lower(email) = $1 AND closed_at IS NULL",
    )
    .bind(&email)
    .fetch_optional(&state.db)
    .await?;

    // Always return success to prevent email enumeration
    if account.is_none() {
        spend_failure(&state, door, &account_digest, &ip, &subject).await?;
        return Ok(Json(json!({
            "status": "ok",
            "message": "If the email exists, a reset link has been sent",
        })));
    }

    let (account_id, account_name) = account.unwrap();
    let token = Uuid::new_v4().to_string();
    let expires_at = chrono::Utc::now() + chrono::Duration::hours(1);

    sqlx::query(
        r#"INSERT INTO password_resets (account_id, token, expires_at)
           VALUES ($1, $2, $3)"#,
    )
    .bind(account_id)
    // DIGEST at rest (2026-11-19): the mailed link below carries the raw `token`; the row cannot
    // be replayed from a database read.
    .bind(crate::security::reset_token::hash(&token))
    .bind(expires_at)
    .execute(&state.db)
    .await?;

    // NEVER log the raw token. It is a bearer credential: whoever reads the log
    // can POST it to /api/v1/auth/reset-password and take the account over, so
    // the fallback log line was itself the vulnerability. Log a short SHA-256
    // hint instead — enough to correlate a support request with a reset row,
    // useless for redeeming one.
    let token_hint = {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(token.as_bytes());
        hex::encode(&digest[..4])
    };
    tracing::info!(
        "Password reset token issued for {} (hint {}, expires at {})",
        email,
        token_hint,
        expires_at
    );

    // Attempt to send the email via configured provider
    let email_sent =
        crate::email::send_reset_email(&state.db, account_id, &email, &token, &account_name).await;
    if let Err(e) = email_sent {
        tracing::warn!("Failed to send password reset email: {}", e);
    }

    // The request was answered (the mail is queued); it still spends the allowance, so this
    // address cannot be reset-hammered.
    spend_failure(&state, door, &account_digest, &ip, &subject).await?;

    Ok(Json(json!({
        "status": "ok",
        "message": "If the email exists, a reset link has been sent",
    })))
}

/// POST /api/v1/auth/reset-password
pub async fn reset_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ResetPasswordInput>,
) -> Result<Json<Value>, AppError> {
    // The reset door carries the same lockout as sign-in (fleet standard, kanban t_d23c3605), in
    // its OWN buckets: the account-scoped arm is keyed on the TOKEN DIGEST (a reset token selects
    // exactly one account, and it is the only account identity available before the row is read),
    // the twin arm on the client address. A token can therefore be guessed five times per 15 min,
    // and a caller spraying many tokens is bounded per address.
    let ip = crate::login_throttle::client_identity(&headers);
    let token_bucket = crate::login_throttle::token_digest(&body.token);
    let door = crate::login_throttle::Door::Reset;
    if let Some(hit) = state.login_throttle.check(door, &token_bucket, &ip).await? {
        let bucket = hit.bucket;
        tracing::warn!(
            target: "auth_audit",
            event = "auth_refused",
            door = door.as_str(),
            bucket = bucket.as_str(),
            ip = ip.as_str(),
            seconds_left = hit.seconds,
            "password reset refused (locked): bucket={bucket} ip={ip} seconds_left={}",
            hit.seconds
        );
        return Err(AppError::TooManyAttempts {
            retry_after_secs: hit.seconds,
        });
    }
    // The audit subject is the token DIGEST, never the token: a raw reset token is a bearer
    // credential and a log line is not a place to keep one.
    let subject = format!("token-sha256:{}", &token_bucket[..16]);

    // The column holds the DIGEST (2026-11-19). Hash the presented value ONCE and use the same
    // digest for the lookup and the consume, so the mailed raw token still matches, a stolen DB
    // row never does, and the two statements cannot disagree.
    let token_digest = crate::security::reset_token::hash(&body.token);

    // Look up the reset token
    let row = match sqlx::query(
        r#"SELECT account_id, expires_at, used
           FROM password_resets WHERE token = $1"#,
    )
    .bind(&token_digest)
    .fetch_optional(&state.db)
    .await?
    {
        Some(row) => row,
        None => {
            // A guessed/stale token is a failure against both buckets, exactly like a wrong
            // password is against the sign-in buckets.
            spend_failure(&state, door, &token_bucket, &ip, &subject).await?;
            return Err(AppError::BadRequest(
                "Invalid or expired reset token".to_string(),
            ));
        }
    };

    let account_id: Uuid = row.get("account_id");
    let expires_at: chrono::DateTime<chrono::Utc> = row.get("expires_at");
    let used: bool = row.get("used");

    if used {
        spend_failure(&state, door, &token_bucket, &ip, &subject).await?;
        return Err(AppError::BadRequest(
            "Reset token has already been used".to_string(),
        ));
    }

    if chrono::Utc::now() > expires_at {
        spend_failure(&state, door, &token_bucket, &ip, &subject).await?;
        return Err(AppError::BadRequest("Reset token has expired".to_string()));
    }

    let new_hash = hash_password(&body.new_password)?;

    // Update account password and mark token as used. SESSION REVOCATION (2026-10-20): the reset
    // also ends every JWT issued BEFORE it — measured before this: a token minted before a reset
    // still answered 200 from `/auth/me` afterwards, which is the whole point of resetting.
    sqlx::query(
        "UPDATE accounts
            SET password_hash = $1,
                sessions_valid_from = NOW(),
                session_epoch = COALESCE(session_epoch, 1) + 1
          WHERE id = $2",
    )
    .bind(&new_hash)
    .bind(account_id)
    .execute(&state.db)
    .await?;

    sqlx::query("UPDATE password_resets SET used = true, used_at = now() WHERE token = $1")
        .bind(&token_digest)
        .execute(&state.db)
        .await?;

    // A COMPLETED reset with a valid emailed token proves control of the mailbox, so it clears the
    // sign-in lock on that account (fleet standard, rule 6) — the customer's way back in when the
    // lock was caused by someone else. Best effort: bookkeeping must never fail the reset itself.
    match sqlx::query_scalar::<_, String>("SELECT email FROM accounts WHERE id = $1")
        .bind(account_id)
        .fetch_optional(&state.db)
        .await
    {
        Ok(Some(email)) => {
            let login_account = crate::login_throttle::account_digest(&email);
            if let Err(e) = state
                .login_throttle
                .clear_account(crate::login_throttle::Door::Login, &login_account)
                .await
            {
                tracing::warn!("could not clear the sign-in lock after a reset: {e}");
            }
            tracing::info!(
                target: "auth_audit",
                event = "auth_lockout_cleared",
                door = "reset",
                subject = crate::login_throttle::masked_email(&email).as_str(),
                "sign-in lockout cleared by a completed password reset"
            );
        }
        Ok(None) => {}
        Err(e) => tracing::warn!("could not read the account's address after a reset: {e}"),
    }
    // The reset door's own buckets are cleared by a successful reset. Best effort: a correct token
    // has already changed the password, and a counter that could not be tidied must not undo that.
    if let Err(e) = state
        .login_throttle
        .clear_both(door, &token_bucket, &ip)
        .await
    {
        tracing::warn!("could not clear the reset door counters: {e}");
    }

    Ok(Json(json!({ "status": "password_reset" })))
}

pub async fn get_usage(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let usage = crate::features::get_usage_json(&state.db, &user.account_id).await;
    Ok(Json(usage))
}

/// Sign-in address change — REQUEST body (kanban t_6b2702e3).
#[derive(Deserialize)]
pub struct EmailChangeInput {
    pub new_email: String,
}

/// Sign-in address change — CONFIRM body. The token IS the credential the customer just received.
#[derive(Deserialize)]
pub struct ConfirmEmailChangeInput {
    pub token: String,
}

/// `POST /api/v1/auth/email-change` — ask to move the caller's OWN sign-in address.
///
/// Writes a PENDING row and mails a confirmation link to the NEW address; `accounts.email` does not
/// move until that link is opened. Two properties make it safe to expose on a profile screen:
///
///  * it writes the SESSION's own row (no path id to spoof, the same rule `upload_avatar` follows),
///    so one customer can never move another's address;
///  * the address only becomes the login identity once the person who controls that mailbox proves
///    it, which is what stops a typo (or a hostile edit) from locking someone out of their account.
///
/// Uniqueness is checked here so a clash reads as a sentence rather than as a 500 out of the
/// `lower(email)` collision, and again at confirm time because the address can be taken in between.
pub async fn request_email_change(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<EmailChangeInput>,
) -> Result<Json<Value>, AppError> {
    let account_uuid = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Invalid account id".to_string()))?;
    // Normalises (trim + lowercase) as well as validates — the stored value must be the value that
    // can receive the link, the same rule `register` follows.
    let new_email = email_addr::normalize(&body.new_email).map_err(AppError::BadRequest)?;

    let current: Option<(String, String)> =
        sqlx::query_as("SELECT email, COALESCE(name, '') FROM accounts WHERE id = $1")
            .bind(account_uuid)
            .fetch_optional(&state.db)
            .await?;
    let (current_email, name) =
        current.ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;

    if current_email.eq_ignore_ascii_case(&new_email) {
        return Err(AppError::BadRequest(
            "That is already your sign-in address".to_string(),
        ));
    }

    let taken: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM accounts WHERE lower(email) = $1 AND id <> $2 LIMIT 1")
            .bind(&new_email)
            .bind(account_uuid)
            .fetch_optional(&state.db)
            .await?;
    if taken.is_some() {
        return Err(AppError::BadRequest(
            "That address is already used by another account".to_string(),
        ));
    }

    // NOTHING IS WRITTEN FOR AN ADDRESS THAT CANNOT BE MAILED (parity with FunnelSwift, 2026-10-26).
    // This handler used to mint the token and write the pending row FIRST and only notice the
    // reserved/undeliverable class at the response: the retire step below marked the customer's
    // genuine pending change `used = true`, an unconfirmable 2-hour row was left behind, and the
    // answer still said "Nothing has been changed". Check the address BEFORE the retire/insert, so
    // the request the customer already had stays confirmable and no row is created at all.
    if crate::email::recipient_is_undeliverable(&new_email) {
        tracing::info!(
            email = %new_email,
            "email-change: reserved/undeliverable address refused before any write; nothing sent, nothing stored"
        );
        crate::email::record_withheld(
            &state.db,
            &new_email,
            "sign-in address change",
            "reserved / undeliverable recipient class",
        )
        .await;
        return Ok(Json(json!({
            "status": "pending",
            "delivered": false,
            "new_email": new_email,
            "message": "This address is a reserved test address, so no mail was sent. Nothing has been changed."
        })));
    }

    let token = Uuid::new_v4().to_string();
    let expires_at = chrono::Utc::now() + chrono::Duration::hours(2);

    // One live request per account: retire the previous one before inserting the new one, so a
    // customer who mistyped once cannot redeem the older link afterwards.
    sqlx::query("UPDATE email_changes SET used = true WHERE account_id = $1 AND used = false")
        .bind(account_uuid)
        .execute(&state.db)
        .await
        .ok();

    sqlx::query(
        "INSERT INTO email_changes (account_id, new_email, token, expires_at)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(account_uuid)
    .bind(&new_email)
    .bind(&token)
    .bind(expires_at)
    .execute(&state.db)
    .await?;

    let app_url = crate::email::APP_URL;
    let link = format!("{app_url}/confirm-email-change?token={token}");
    let greeting = if name.trim().is_empty() {
        "there"
    } else {
        name.trim()
    };
    let vars = json!({
        "name": greeting,
        "new_email": new_email,
        "link": link,
        "token": token,
        "app_url": app_url,
    });
    if let Err(e) = crate::email::send_template_email(
        &state.db,
        Some(account_uuid),
        &new_email,
        "email_change",
        &vars,
    )
    .await
    {
        tracing::error!(
            "email-change: the confirmation mail could not be handed to the provider for {}: {}",
            new_email,
            e
        );
        // No link reached the customer, so the pending row must not look redeemable.
        sqlx::query("UPDATE email_changes SET used = true WHERE token = $1")
            .bind(&token)
            .execute(&state.db)
            .await
            .ok();
        return Err(AppError::BadRequest(
            "We could not send the confirmation link, so nothing was changed. Try again in a moment."
                .to_string(),
        ));
    }

    // A reserved test address (RFC-2606 or a fleet harness domain) is withheld at the sender, so say
    // so plainly instead of telling the caller to check a mailbox that can never receive mail.
    let withheld = crate::email::recipient_is_undeliverable(&new_email);

    Ok(Json(json!({
        "status": "pending",
        "delivered": !withheld,
        "new_email": new_email,
        "message": if withheld {
            "This address is a reserved test address, so no mail was sent. Nothing has been changed."
        } else {
            "Check the new address for a confirmation link. Your sign-in email stays the same until you open it."
        },
    })))
}

/// `POST /api/v1/auth/email-change/confirm` — anonymous by necessity: the token IS the credential
/// the customer just received, and a link opened in a browser carries no session.
///
/// Reads ONE unexpired `email_changes` row, moves the caller's OWN `accounts.email` and nothing
/// else, and marks the row used so the link cannot be replayed.
pub async fn confirm_email_change(
    State(state): State<AppState>,
    Json(body): Json<ConfirmEmailChangeInput>,
) -> Result<Json<Value>, AppError> {
    let token = body.token.trim().to_string();
    if token.is_empty() {
        return Err(AppError::BadRequest(
            "The confirmation link is missing its code".to_string(),
        ));
    }

    let row: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id, account_id, new_email FROM email_changes
         WHERE token = $1 AND used = false AND expires_at > NOW()",
    )
    .bind(&token)
    .fetch_optional(&state.db)
    .await?;
    let (change_id, account_id, new_email) = row.ok_or_else(|| {
        AppError::BadRequest("That confirmation link is invalid or has expired".to_string())
    })?;

    // The address may have been taken between the request and this confirmation.
    let taken: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM accounts WHERE lower(email) = $1 AND id <> $2 LIMIT 1")
            .bind(&new_email)
            .bind(account_id)
            .fetch_optional(&state.db)
            .await?;
    if taken.is_some() {
        return Err(AppError::BadRequest(
            "That address has since been used by another account, so nothing was changed"
                .to_string(),
        ));
    }

    let moved: Option<String> = sqlx::query_scalar(
        "UPDATE accounts SET email = $1, updated_at = NOW() WHERE id = $2 RETURNING email",
    )
    .bind(&new_email)
    .bind(account_id)
    .fetch_optional(&state.db)
    .await?;
    let moved = moved.ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;

    sqlx::query("UPDATE email_changes SET used = true WHERE id = $1")
        .bind(change_id)
        .execute(&state.db)
        .await?;

    tracing::info!(
        "email-change: account {} moved its sign-in address to {}",
        account_id,
        moved
    );

    Ok(Json(json!({
        "status": "ok",
        "email": moved,
        "message": "Your sign-in address has been changed. Use it the next time you sign in.",
    })))
}
