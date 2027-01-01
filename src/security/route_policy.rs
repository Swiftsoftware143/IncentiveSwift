//! Default-deny routing (kanban t_28a832dd).
//!
//! # The rule
//!
//! **A mounted route is PRIVATE unless it appears in [`PUBLIC_ROUTES`] (any method) or in
//! [`PUBLIC_METHOD_ROUTES`] together with the caller's method.** The router is flat — one
//! `Router::new()` with ~224 `.route(...)` calls and per-handler `AuthenticatedUser` extractors —
//! so before this module the only thing standing between a newly mounted route and the public
//! internet was the author remembering to add an extractor. `security::auth::admin_guard` covers
//! the operator surface (`/api/v1/admin/*` + `OPERATOR_ONLY_PATHS`), and NOTHING covered the rest:
//! a `get(handler)` whose handler forgot the extractor answered an anonymous caller 200.
//!
//! This middleware closes that class at the boundary: any request to a matched route whose path
//! does not match a committed public template must present a credential.
//!
//! # What counts as a credential (the three arms)
//!
//! 1. `Authorization: Bearer <api key>` — an IncentiveSwift-issued key (`is_key_…`, bcrypt in
//!    `api_keys`), the credential FunnelSwift-Mobile presents to `GET /api/v1/campaigns`.
//! 2. `Authorization: Bearer <jwt>` — an app session (HS256 over the app's `JWT_SECRET`).
//! 3. `X-Internal-Sync-Key: <INTERNAL_SYNC_KEY>` (a sibling service / cron), and its sibling
//!    spelling `X-Internal-Key` — the same shared secret `security::auth::admin_guard` and
//!    `register_business`'s own auth already accept, so an internal caller that works today keeps
//!    working.
//!
//! The middleware asks only "is there a credential?"; the handler still owns *authorisation*
//! (which account, which role). So this can never widen a caller's reach — it can only refuse an
//! anonymous one.
//!
//! # Where the allowlist came from (measured 2026-10-05)
//!
//! Every one of the 224 mounted routes was classified from source: 151 take `AuthenticatedUser`
//! (already private), 15 more sit behind `admin_guard`, and 58 answered an anonymous caller. Of
//! those 58, 49 are deliberately-public (participant/player surfaces, auth, catalogues, webhooks
//! whose own signature or shared key is the credential) and are listed below. The remaining four
//! were anonymous by accident and become private here — the intended behaviour change:
//!
//! ```text
//! GET  /api/v1/available-providers                  (read-only catalogue; only the console calls it)
//! GET  /api/v1/loyalty/plans                        (read-only catalogue; only the console calls it)
//! POST /api/v1/loyalty/supplier/milestone           <- AN ANONYMOUS WRITER, 0 callers anywhere
//! GET  /api/v1/loyalty/supplier/milestones/:id      <- an anonymous read of a business's milestones
//! ```
//!
//! # The census had a blind spot, and it cost a receiver (kanban t_3c98f2b6, measured 2026-10-14)
//!
//! The census read `src/main.rs` alone, so the six routes mounted by the `merge`d sub-router
//! `src/billing/mod.rs` were never classified: the payment-provider CRUD, `checkout/*` — and BOTH
//! inbound payment receivers. `POST /api/v1/webhooks/stripe` and `/paypal` therefore sat in
//! neither list and answered an anonymous POST `401 Authentication required`, which is why no
//! Stripe or PayPal delivery could ever reach this app's receiver. The census now reads every
//! merged sub-router, `merged_routers_are_censused` fails when a new `::router` merge is not added
//! to it, and the two receivers are listed in [`PUBLIC_ROUTES`] beside the loyalty one — a payment
//! provider presents no credential of ours, so the signature over the raw body is the credential.
//!
//! # One Stripe address, not two (kanban t_b474bd74)
//!
//! `POST /api/v1/loyalty/webhook/stripe` was the second inbound Stripe receiver and its entry is
//! GONE from the list below, because the route itself is gone. Stripe issues a distinct signing
//! secret per registered ENDPOINT while `payment_providers` stores one signing secret per
//! `(account_id, provider_type)`, so the second address could never be authenticated by the key the
//! console accepts. `POST /api/v1/webhooks/stripe` now completes every Stripe flow (platform plan,
//! loyalty plan, subscription cancellation) and is the app's only Stripe address.
//!
//! # Adding a route
//!
//! Leave it out of both lists and it is private. Do NOT add an entry unless the route must answer a
//! caller that presents no credential — and then add a unit-test leg for it in `route_policy`'s test
//! module so the decision is recorded with its reason.
//!
//! When ONE path carries both a public read and a private write, it belongs in
//! [`PUBLIC_METHOD_ROUTES`] with the READ's method only — never in [`PUBLIC_ROUTES`], which is
//! method-blind and would hand the write arm to the internet. `/api/v1/knowledge-base` is the
//! worked example (kanban t_61be5ccc).

use crate::error::AppError;
use axum::extract::Request;
use axum::http::Method;
use axum::middleware::Next;
use axum::response::Response;

/// Routes that may be reached with NO credential at all.
///
/// Templates use axum's `:param` spelling and match by segment (see [`is_public_route`]), so
/// `/api/v1/play/:id` accepts `/api/v1/play/anything` but not `/api/v1/play/a/b`.
pub const PUBLIC_ROUTES: &[&str] = &[
    // --- liveness ---------------------------------------------------------------
    "/api/v1/health",
    // The FunnelSwift AFFILIATE provisioning receiver (kanban t_0349df76). PUBLIC by design, and
    // its own credential — an HMAC-SHA256 over the raw request bytes, judged before anything is
    // parsed (`affiliate_provision::handle_provision`) — is the ONLY thing that lets it mint. It is
    // deliberately outside `/api/v1`: a session and the shared `x-internal-key` both stay out of
    // this door, exactly like the payment receivers below, and `default_deny` must not answer 401
    // before the handler can make its own verdict.
    "/api/internal/provision",
    // The customer's own hostname, served (fleet rule 2026-12-08). PUBLIC by design: a visitor on a
    // customer's domain has no account here. The handler is a READ whose only authority is the Host
    // it was asked for, and an unknown Host answers 404 (`src/custom_site.rs`).
    "/",
    // The address a customer wants, checked as they type (kanban t_a3b25c31). PUBLIC by design and
    // read-only: it answers one boolean about one label and never names a tenant, so the signup
    // form can use it before any session exists. Only GET is mounted on this path.
    "/api/v1/subdomain-available",
    // The MCP door (kanban t_bfdfdd25). PUBLIC by necessity, not by accident: the door IS its own
    // credential boundary — `crate::mcp::ApiKeyResolver` resolves the bearer on every call and the
    // transport answers 401 with the JSON-RPC unauthorized code. If `default_deny` saw it first,
    // a missing/bogus key would get the app's own 401 JSON instead of the protocol's -32001 shape,
    // and a valid key would be checked twice. Read tools only; no write arm exists to leak.
    "/mcp",
    // --- account entry points ---------------------------------------------------
    "/api/v1/auth/register",
    "/api/v1/auth/login",
    "/api/v1/auth/forgot-password",
    "/api/v1/auth/reset-password",
    // The sign-in address change's CONFIRMATION arm (kanban t_6b2702e3). Anonymous by necessity:
    // the customer opens the link from a mailbox, in a browser that carries no session, and the
    // token in the body IS the credential — it reads one unexpired `email_changes` row, moves that
    // row's OWN `accounts.email` and nothing else, then marks the row used. The REQUEST twin
    // (`POST /api/v1/auth/email-change`) is NOT here and must never be: asking to move an address is
    // an authenticated act on the caller's own account.
    "/api/v1/auth/email-change/confirm",
    "/api/v1/business/register",
    // --- public catalogues ------------------------------------------------------
    "/api/v1/plans",
    // The SAME catalogue at the address the rest of the fleet serves it on (cron 2026-11-22):
    // funnelswift, workflowswift, missedcallrespondr and coreswift expose
    // `/api/v1/public/plans`, so a shared consumer written against that spelling 404s here (and on
    // ADASwift). Both entries reach the same handler; keeping both public makes the two spellings
    // interchangeable instead of a per-app difference a caller has to know about.
    "/api/v1/public/plans",
    // --- the contact page's own filing arm (2026-11-06) --------------------------
    // A visitor who is NOT signed in files a help request. Every support address this product
    // printed lived on a domain publishing MX = 0, so a locked-out customer's message bounced; the
    // form now files it into the operator's support queue instead. The handler takes no credential
    // and reads no workspace: ONE row with a NULL tenant, the address the visitor typed and a
    // bounded message, at most three per address per hour.
    "/api/v1/public/support-request",
    // --- the embeddable loyalty leaderboard (kanban t_9fb638ee) -------------------
    // A business embeds this on its own site, where no IncentiveSwift credential exists. The
    // handler is a deliberate projection: shortened names, points, badge counts and the
    // workspace's own brand — never a contact id, an address or an account id. The SCRIPT form is
    // what an embed actually pastes: it answers JavaScript that draws the card in place.
    "/api/v1/widget/leaderboard/:slug",
    // --- reading the ANSWER to that message (2026-11-06) ------------------------
    // The visitor who filed it is not signed in, so the answer cannot sit behind a session. The
    // reference (an unguessable uuid) plus the address they filed with ARE the credential;
    // anything that does not match BOTH answers one neutral 404. Narrow by construction: ONE
    // workspace-less row, returning the subject, the status and the team's visible answers.
    "/api/v1/public/support-answer",
    // A sibling service verifies a pasted API key here by contract (the app's own
    // `POST /api/v1/api-keys/verify` answers `{"valid": …}` for any well-formed request).
    "/api/v1/api-keys/verify",
    // --- account email branding (kanban t_feab8aff) ------------------------------
    // The LOGO read, and only the read. A mail client renders `<img src>` with no credential of any
    // kind, so a token-gated logo simply never appears in the recipient's inbox. It returns the
    // bytes one account uploaded, keyed by an unguessable uuid, with the content type sniffed from
    // those bytes at upload time. Its two WRITE twins
    // (`POST|DELETE /api/v1/settings/branding/logo`) are deliberately NOT here: writing a logo is an
    // authenticated act on the caller's own account.
    "/api/v1/branding/logo/:tenant_id",
    // --- the reward image + claim surface (kanban t_bdb1eb18 follow-on) --------------------------
    // The image read, and only the read: a result page or an email `<img>` renders with no
    // credential. Its write twins (`POST|DELETE /api/v1/rewards/:id/image`) are NOT here. The claim
    // pair is PUBLIC by necessity — the winner opens it from a mailbox or a shared link with no
    // session, and the credential is the unguessable delivery code in the path, which the handler
    // resolves to ONE delivery row; the POST refuses (400) until a vacation incentive's
    // acknowledgement is ticked.
    "/api/v1/reward-image/:reward_id",
    "/api/v1/reward-claim/:code",
    // --- a media-bank image (kanban t_86868d36): the READ only, same reasoning as the reward image
    // above — an email `<img>`, a result page or a certificate carries no credential. Its write
    // twins (POST /api/v1/library/media …) are private behind the library router's claims layer.
    "/api/v1/library-media/:id",
    // The served legal page (owner 2026-12-15): portfolio/admin accounts link their result page's
    // "Terms" here; everyone else opens the same DB text in a modal. Rendered from the database.
    "/legal",
    // --- the account's own profile picture (kanban t_4fcbe895) -------------------
    // The READ, and only the read. Same reasoning as the branding logo above: an HTML `<img src>`
    // carries no credential, so a token-gated picture would simply never render in the console. It
    // returns the bytes one account uploaded, keyed by an unguessable uuid, with the content type
    // sniffed from those bytes at upload time; an account with no picture answers 404. Its WRITE
    // twin (`POST /api/v1/auth/avatar`) is deliberately NOT here: uploading a picture is an
    // authenticated act on the caller's own account.
    "/api/v1/auth/avatar/:user_id",
    // --- a stored IQS asset's READ (cron `default`, 2026-10-15) -------------------
    // The file-type question's answer stores the URL this route serves, and a respondent (or the
    // operator reading the submission) opens it as a plain link — which carries no bearer token, so
    // a token-gated asset would simply never open. It returns exactly one stored file, keyed by an
    // unguessable uuid, and 404s otherwise. The bytes are caller-supplied, so what is served INLINE
    // is decided by a safelist at serve time (`handlers::iqs_handler::INLINE_SAFE_TYPES`) with
    // `nosniff` pinned; anything else is an opaque `application/octet-stream` download. Its WRITE
    // twin (`POST /api/v1/iqs/upload`) is deliberately NOT here: uploading is an authenticated act.
    "/api/v1/iqs/assets/:id",
    // --- participant / player surfaces (the campaign's own audience) -------------
    "/api/v1/play/:id",
    "/api/v1/campaigns/:slug/gallery",
    "/api/v1/quizzes/:slug/version",
    "/api/v1/quizzes/:slug/responses",
    "/api/v1/campaigns/:slug/gallery/:entry_id/vote",
    // Photo contests (kanban t_db284739): a member of the public enters with ONE photo and the
    // gallery page shows it. Both are participant surfaces by design — the entrant has no account.
    // The write is bounded by the same guard as the vote (anti_fraud::guard_capture), the image is
    // read by its magic bytes and capped at the app's 2 MB image envelope, and the entry stays
    // hidden (`pending`) until an operator approves it. Its moderation twin
    // (`…/gallery/entries/:entry_id/moderate`, an extra path segment) is NOT public: it takes an
    // authenticated operator and is deliberately absent from this list.
    "/api/v1/campaigns/:slug/gallery/entries",
    // The photo itself, served token-signed: the `?t=` token derived from the entry id with the
    // server's secret is the credential, the same rule as the media bank's public address
    // (`/api/v1/library-media/:id`). A bare entry id answers 404.
    "/api/v1/gallery-photo/:entry_id",
    "/gallery/:slug",
    // The public quiz player page (/q/<slug>): a visitor must be able to open a quiz without an
    // account — the page itself only renders the published definition.
    "/q/:slug",
    // THE LETTER FOLDERS (David, 2027-01-01) — one public address per mechanic. Same page, same
    // rule as /q/ and /play/: a visitor with a shared link has no account here, so each folder is
    // deliberately public. Missing entries meant the default-deny middleware answered 401 on
    // every folder but /q/ (measured live: /w/<slug> -> 401 right after the routes shipped).
    "/w/:slug",
    "/c/:slug",
    "/g/:slug",
    "/p/:slug",
    "/m/:slug",
    "/f/:slug",
    "/h/:slug",
    "/n/:slug",
    "/e/:slug",
    // (`/r/<segment>` is the same mounted route as the referral alias "/r/:code" already listed
    // above — one handler answers a referral code first and a raffle campaign path second.)
    // The kiosk page a tablet opens: public by design (the tablet authenticates with its own
    // device token, never a user session). Missing here meant a tablet got 401 instead of the game.
    "/s/:slug",
    // The canonical tablet (surface) address — `/surface/<path>`. Public for the SAME reason as
    // `/s/<path>`: the tablet holds a device token, never a user session, and must render the
    // attract screen anonymously. Missing here meant the tablet address answered 401 (measured
    // live: /surface/<path> -> 401 while /s/<path> -> 200).
    "/surface/:slug",
    // The public campaign player page (/play/<slug>), served by the APP since kanban t_fad1d4ce:
    // a tenant host proxies every path here, and the handler answers 200 only for a campaign the
    // Host's OWN account owns (a foreign slug is the same branded 404 as a missing one). Anonymous
    // by necessity — the visitor being handed a campaign link has no account here.
    "/play/:slug",
    "/api/v1/campaigns/:slug/rules",
    "/rules/:slug",
    "/api/v1/play/:id/dashboard",
    // The viral earn half: the play page lists a campaign's actions and completes one. PUBLIC by
    // design — a participant has no operator session. Both handlers scope to the campaign's own
    // account; the answer that proves the action is never returned by the list.
    "/api/v1/play/:id/actions",
    // The generic completion door (kanban t_570d3193): one POST, idempotent at the DATABASE.
    // It has no read arm, so it cannot be listed method-blind by accident without a test leg.
    "/api/v1/play/:id/actions/:action_id/complete",
    // The READ twin the player renders from (kanban t_570d3193). It was left off this list, so the
    // served play page's "ways to earn" panel answered 401 and the whole action model was invisible
    // in the browser — a completion door nobody could reach. It carries labels and points only,
    // never a code, and scopes to the campaign's own account.
    "/api/v1/play/:id/tasks",
    "/api/v1/play/:id/earn/verify",
    "/api/v1/play/:campaign_id/questions",
    // The signed embed page and the signed page-visit redirect. The signature IS the credential
    // and is verified before any campaign row is read (crate::embed).
    "/embed/:slug",
    "/go/:token",
    "/api/v1/embed/campaign/all",
    "/api/v1/embed/campaign/:slug",
    "/api/v1/embed/:id",
    "/api/v1/widget/:hash",
    "/api/v1/widget/:hash/config",
    "/api/v1/quiz/:campaign_id/submit",
    "/api/v1/iqs/play/:slug",
    "/api/v1/iqs/play/:slug/submit",
    "/api/v1/campaigns/subdomain/:t_slug",
    "/api/v1/campaigns/:slug/widget",
    "/api/v1/campaigns/:slug/spin",
    "/api/v1/campaigns/:slug/spin-status",
    "/api/v1/campaigns/:slug/score-reveal",
    "/api/v1/campaigns/:slug/scratch-card",
    "/api/v1/campaigns/:slug/mystery",
    "/api/v1/campaigns/:slug/countdown",
    "/api/v1/campaigns/:slug/poll",
    "/api/v1/campaigns/:slug/poll/results",
    "/api/v1/campaigns/:slug/chat",
    "/api/v1/campaigns/:slug/long-form-qualifier",
    "/api/v1/campaigns/:slug/earn/verify",
    "/api/v1/campaigns/:slug/leaderboard",
    // Deliberately public by design: the player redeems a promo code with no session.
    "/api/v1/campaigns/:campaign_id/redeem-code",
    "/api/v1/entries",
    "/api/v1/raffles/:slug/enter",
    // Viral share links: the participant clicks through from a social post.
    "/api/v1/earn/:channel_code",
    "/api/v1/c/:campaign_slug",
    // Per-campaign referral links (kanban: viral referral links with tracking). Public by design: a
    // visitor arrives through a referrer's link with no account here; the host decides the
    // workspace and the code names its campaign. READ-only redirect routes — no write arm exists.
    "/r/:code",
    "/:campaign_path/r/:code",
    // --- loyalty participant surfaces -------------------------------------------
    "/api/v1/loyalty/checkin",
    "/api/v1/loyalty/online/visit",
    "/api/v1/loyalty/online/share",
    "/api/v1/loyalty/online/referral-click",
    "/api/v1/loyalty/online/stats/:code",
    "/api/v1/loyalty/public/program/:slug",
    "/api/v1/loyalty/secret-code/verify",
    // Loyalty points redemption of bank rewards: the member's own referral handle is the scope,
    // exactly like the online surfaces above (a member has no account session in this app).
    "/api/v1/loyalty/points/rewards",
    "/api/v1/loyalty/points/redeem",
    // --- inbound webhooks (their own signature / shared key is the credential) --
    // The billing receivers (kanban t_3c98f2b6). A payment provider delivers with NO credential of
    // ours — the HMAC over the raw body, verified against the account's own stored signing secret,
    // IS the credential (src/billing/webhooks.rs). They were reachable before this middleware
    // existed and were left out of the 2026-10-05 census's deliberately-public list, so both
    // answered `401 Authentication required` to an anonymous POST — measured 2026-10-14, and the
    // reason Stripe/PayPal could never deliver: the receiver was dead, not merely unverified. Only
    // POST is mounted on these two paths, so the method-blind entry cannot expose a write arm
    // beyond the receiver itself; the sibling `/api/v1/checkout/create` stays private below.
    "/api/v1/webhooks/stripe",
    "/api/v1/webhooks/paypal",
    // The THREE payment-processor receivers (kanban t_0ad5f2d3). A provider posts here with no
    // session; the credential is the workspace's own webhook signing secret, and the handler
    // verifies the provider's HMAC over the raw body BEFORE parsing — then records the event and
    // changes no money. Only POST is mounted on these paths.
    "/api/v1/payment-webhooks/stripe",
    "/api/v1/payment-webhooks/nmi",
    "/api/v1/payment-webhooks/epi",
    // INBOUND MAIL IS RETIRED (David, 2027-01-01): IncentiveSwift receives nothing. The Mailgun
    // inbound receiver and the SendGrid Inbound Parse receiver are no longer mounted, so they are
    // not listed here either. The mailgun DELIVERY-events receiver below stays — a bounce or a
    // complaint suppresses the address and protects the shared sending reputation.
    // The provider's DELIVERY events (2026-11-22): a hard bounce, a spam complaint and a list
    // unsubscribe, posted with no session like every provider webhook. The credential is a secret
    // this app generates and carries IN THE PATH (`mailgun_events_token`), compared in constant
    // time before anything is written; a wrong token is a 403 and records nothing.
    "/api/v1/webhooks/mailgun/events/:token",
    // The Telnyx inbound SMS webhook (kanban t_6c4eed85). ANONYMOUS BY NECESSITY: Telnyx holds no
    // session of ours. The credential is the Ed25519 signature over `telnyx-timestamp|body`
    // (`telnyx-signature-ed25519` + `telnyx-timestamp`), verified against the account public key
    // (TELNYX_PUBLIC_KEY or admin_settings.telnyx_public_key) in
    // `security::telnyx_signature` BEFORE anything is parsed or written. No key configured = 503
    // for every caller; a missing/forged/stale/replayed delivery = 401 and writes nothing.
    "/api/v1/channels/inbound",
    // Read by the businesses themselves (the served admin guide documents it).
    "/api/v1/treasury/rules",
    // Authenticates itself with the business's OWN credential scheme (`X-Internal-Key`, or an
    // argon2 API key) inside `business_handler::verify_business_auth` — a scheme this middleware
    // cannot and must not duplicate, so the handler keeps ownership of it.
    "/api/v1/business/:business_id/stats",
    // The email opt-out (2026-11-20). Anonymous BY NECESSITY: the person clicking a link in a message
    // has no session, and a mailbox provider's one-click post has no human at all. The signed token in
    // the path IS the credential — it names one account and one address, and it can only ever write a
    // suppression for that pair. Filed HERE rather than on a credential list, because a route on the
    // wrong list answers 401 while reading as open (the lesson CoreSwift paid for on 2026-11-19).
    // The kiosk surface (kanban t_3afd8d6a). PUBLIC by necessity, not by accident: a tablet in a
    // shop holds a DEVICE token, never an account session. `register` mints a pairing code for a
    // device that belongs to nobody yet (a pending row with no account); `config` answers only for
    // the device whose token hash matches, and answers "unpaired" for anything else. Both are
    // wrapped by `kiosk::guard`'s own credential check, which is why they are listed here rather
    // than in the key lists.
    "/api/v1/kiosk/register",
    "/api/v1/kiosk/config",
    "/api/public/unsubscribe/:token",
];

/// Routes that may be reached with NO credential, but ONLY by the listed HTTP methods.
///
/// # Why this list exists (kanban t_61be5ccc)
///
/// [`PUBLIC_ROUTES`] is method-blind: it can only describe a path that is public or private as a
/// whole. `/api/v1/knowledge-base` is neither. The GET is the participant-facing walkthrough —
/// `handlers::knowledge_base_handler::list_articles` documents it as public, "the people being
/// walked through the product are frequently not signed in (a player on a kiosk, someone who
/// followed a link)" — while the POST on the SAME path is authoring, which every account holder may
/// do and an anonymous caller may not. Listing the path in [`PUBLIC_ROUTES`] would have made the
/// WRITE anonymous; leaving it out left the documented READ answering 401 to every anonymous
/// caller instead (measured 2026-10-11 before this list existed: `GET
/// /api/v1/knowledge-base?audience=user` → `401 Authentication required`, so the served anonymous
/// reader `www/kb.html` never rendered an article).
///
/// # The rule for an entry here
///
/// The method list carries a READ method (`GET`; `HEAD` is treated as `GET`, see
/// [`is_public_request`]) and nothing that can change a row. Every other method on the same
/// template stays as private as any other route, and the path itself stays out of
/// [`PUBLIC_ROUTES`] so the method-blind census below still sees it as private. The tests in this
/// module assert both halves for each entry: the listed read answers anonymously, and the path's
/// write arms still refuse one.
pub const PUBLIC_METHOD_ROUTES: &[(&str, &[Method])] = &[
    // The user side of the knowledge base: the platform-wide walkthrough that ships with the
    // product, read by a player on a kiosk who followed a link. GET only — the POST on this path
    // authors an article for either audience and is an account-holder act.
    ("/api/v1/knowledge-base", &[Method::GET]),
    // One article WITH its body — the read behind the same served page. The write arms live on
    // other templates (`/api/v1/knowledge-base/:id`), which are deliberately absent from this list.
    ("/api/v1/knowledge-base/article/:slug", &[Method::GET]),
    // The account-scoped internal campaign list for a sibling app (kanban t_28ecf461). Public for
    // the GET only, and the door IS its own credential boundary: the handler resolves the
    // connected account's own IncentiveSwift API key (`is_key_…`, presented as `x-internal-key` or
    // as a Bearer) and refuses everything else itself — the shared `INTERNAL_SYNC_KEY` names no
    // account and is refused there by name. The path stays out of `PUBLIC_ROUTES` so any write
    // method is refused by `default_deny` before it can reach a handler.
    ("/api/v1/internal/campaigns", &[Method::GET]),
];

/// Is `path` (a concrete request path) one of the committed public templates?
///
/// Segment-wise match: the split lengths must agree and every template segment is either a
/// `:param` (any one non-empty segment) or the identical literal. That is deliberately stricter
/// than a string prefix — `/api/v1/plansX` is a different route and must not be caught, and a
/// template can never accidentally swallow a longer path.
pub fn is_public_route(path: &str) -> bool {
    PUBLIC_ROUTES.iter().any(|t| matches_template(t, path))
}

/// Is this METHOD + path pair one the boundary may let through with no credential at all?
///
/// This is the decision [`default_deny`] makes. The method-blind arm is checked first, so a path in
/// [`PUBLIC_ROUTES`] keeps answering every method (that is what those entries mean); a path in
/// [`PUBLIC_METHOD_ROUTES`] answers only the methods listed for it.
///
/// `HEAD` is judged as `GET`: axum serves a `HEAD` from a `get(..)` route, so refusing it here would
/// 401 a bodyless probe of a page that is public by decision. It can never reach a write arm, since
/// no write method is listed.
pub fn is_public_request(method: &Method, path: &str) -> bool {
    if is_public_route(path) {
        return true;
    }
    let effective = if method == Method::HEAD {
        &Method::GET
    } else {
        method
    };
    PUBLIC_METHOD_ROUTES
        .iter()
        .any(|(t, methods)| matches_template(t, path) && methods.contains(effective))
}

/// Does one template match one concrete path?
fn matches_template(template: &str, path: &str) -> bool {
    let t: Vec<&str> = template.split('/').collect();
    let p: Vec<&str> = path.split('/').collect();
    if t.len() != p.len() {
        return false;
    }
    t.iter().zip(p.iter()).all(|(tseg, pseg)| {
        if let Some(_param) = tseg.strip_prefix(':') {
            !pseg.is_empty()
        } else {
            tseg == pseg
        }
    })
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// MONEY IS NOT A KEY DOOR (David, ARCHITECTURE.md 4.14, 2026-12-11)
//
// A machine credential may not touch money — not a workspace key, not an admin key. Every route
// that reads or moves a money ledger (affiliate, commission, payout, referral CREDIT, billing,
// checkout, subscription, invoice, payment processor) answers an issued API key with a 403 whose
// sentence names the only way in: sign in to the console and use the screen.
//
// What stays OPEN is the product: campaigns, quizzes, participants, referrals themselves
// (`GET|POST /api/v1/loyalty/referrals[/create]`) and their counts, plans and the points ledger
// the MultiDirectory proxy reads. David's line: "a key may read a referral, never credit one."
// Plans stay open because creating a plan moves no money.
//
// Provider callbacks (Stripe/NMI/EPI) never reach this check: they are public routes and their
// credential is a signature, not a key.
//
// The shared internal sync key keeps its bypass. It is a service credential for provisioning, and
// measured on this app nothing credits a referral through it: the credit writers are the
// signature-authenticated payment webhooks and the signed-in operator screen.
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// The sentence a key holder reads on a finance route. One string, so the boundary, both
/// extractors and the audit that greps for it can never disagree.
pub const FINANCE_REFUSAL: &str =
    "This route moves money, so it cannot be called with an API key. Sign in to the console and use the screen instead.";

/// Whole surfaces that exist only to read or move money. Any method, any caller shape.
const FINANCE_PREFIXES: &[&str] = &[
    "/api/v1/affiliate",
    "/api/v1/admin/affiliate",
    "/api/v1/commissions",
    "/api/v1/admin/commissions",
    "/api/v1/payouts",
    "/api/v1/admin/payouts",
    "/api/v1/payout-settings",
    "/api/v1/affiliate-payouts",
    "/api/v1/affiliate-conversions",
    "/api/v1/billing",
    "/api/v1/checkout",
    "/api/v1/subscriptions",
    "/api/v1/invoices",
    "/api/v1/admin/invoices",
    "/api/v1/payment-providers",
    "/api/v1/payment-processors",
    "/api/v1/payment-webhooks",
    "/api/v1/admin/billing",
    "/api/v1/admin/checkout-requests",
    "/api/v1/admin/payments",
    "/api/v1/admin/credits",
];

/// Money surfaces NESTED under a product prefix (`/api/v1/campaigns/:slug/referral-credits/…`),
/// where a prefix list cannot name them because the slug sits in front. Matched on the segment,
/// any method: the credit ledger, its rates and the commission ladder are money whether read or
/// written.
const FINANCE_SEGMENTS: &[&str] = &["referral-credits", "referral-ladder"];

/// Is this path a money surface a key may not touch? Method-independent.
pub fn is_finance_path(path: &str) -> bool {
    if FINANCE_PREFIXES.iter().any(|p| path.starts_with(p)) {
        return true;
    }
    // The credits→money conversion rate an operator sets per tenant.
    if path.ends_with("/credits-rate") {
        return true;
    }
    path.split('/')
        .filter(|s| !s.is_empty())
        .any(|seg| FINANCE_SEGMENTS.contains(&seg))
}

/// Does THIS request belong to the closed money surface for an API key? The one method-aware arm
/// is clearing a referral abuse flag: reading the flags is product support, clearing one lets a
/// payout proceed.
pub fn finance_refused(path: &str, method: &Method) -> bool {
    if is_finance_path(path) {
        return true;
    }
    let clearing_fraud = path.contains("/referral-fraud/") && path.ends_with("/clear");
    clearing_fraud
        && matches!(
            *method,
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        )
}

/// Default-deny at the request boundary.
///
/// Mounted with `Router::route_layer` (kanban t_a0c272ec), so it only ever sees requests that
/// MATCHED a route — an unmatched path still gets the router's own 404 and never a misleading 401.
///
/// That distinction is MEASURED, not assumed. Under the original `Router::layer` mount (kanban
/// t_28a832dd) every unmatched path on the live origin (127.0.0.1:8083, probed 2026-10-06) answered
/// `401 {"code":401,"error":"Authentication required"}` — `/nonexistent.js`, `/admin`, `/foobar`,
/// `/api/v1/nope`, `/api/v1/contacts/xyz` — because `Router::layer` also wraps the fallback. Only
/// `route_layer` layers `path_router` alone (`routing/mod.rs` passes `fallback_router` through
/// untouched), which is what axum recommends for an authorization gate: it would otherwise
/// "convert a `404 Not Found` into a `401 Unauthorized`". A matched private route reached without a
/// credential still answers 401.
///
/// **Why the credential is read OUT of the request before the await.** axum's `Body` is
/// deliberately `!Sync`, so `&Request<Body>` is not `Send`; a future that held such a reference
/// across an await would make this middleware's future `!Send` and `Router::layer` would refuse the
/// whole router (`error[E0277]: the trait bound FromFn<…>: Service<…> is not satisfied`, measured
/// while building this). The request itself is owned and `Send`, so it is fine to hold; a *borrow*
/// of it across the await is not.
pub async fn default_deny(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    req: Request,
    next: Next,
) -> Response {
    use axum::response::IntoResponse;

    // Never intercept a CORS preflight: it carries no credential by construction and the
    // `CorsLayer` above answers it.
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }

    if is_public_request(req.method(), req.uri().path()) {
        return next.run(req).await;
    }

    let internal_ok = presents_internal_key(&state, &req);
    let bearer = bearer_token(&req).map(str::to_owned);

    if internal_ok {
        return next.run(req).await;
    }
    if let Some(token) = bearer {
        match credential_kind(&state, &token).await {
            Ok(Some(Credential::ApiKey)) => {
                // ARCHITECTURE 4.14 — no machine credential touches money. Admin keys included:
                // this arm sits OUTSIDE `admin_guard`, so it is the first thing an admin key meets.
                if finance_refused(req.uri().path(), req.method()) {
                    tracing::warn!(
                        path = %req.uri().path(),
                        method = %req.method(),
                        "refused a finance route for an API key — money routes need a signed-in person"
                    );
                    return AppError::Forbidden(FINANCE_REFUSAL.to_string()).into_response();
                }
                return next.run(req).await;
            }
            Ok(Some(Credential::Session)) => return next.run(req).await,
            Ok(None) => {}
            Err(e) => return e.into_response(),
        }
    }

    tracing::debug!(
        path = %req.uri().path(),
        "default-deny: private route reached with no credential"
    );
    AppError::Unauthorized("Authentication required".to_string()).into_response()
}

/// Arm 3 of the credential rule: the shared internal key, in either spelling the app already
/// accepts for it (`admin_guard` uses the first, `business_handler::verify_business_auth` the
/// second).
pub(crate) fn presents_internal_key(state: &crate::state::AppState, req: &Request) -> bool {
    let configured = state.config.internal_sync_key.as_str();
    if configured.is_empty() {
        return false;
    }
    ["X-Internal-Sync-Key", "X-Internal-Key"]
        .iter()
        .any(|h| req.headers().get(*h).and_then(|v| v.to_str().ok()) == Some(configured))
}

/// The ACCOUNT's own API key presented in `x-internal-key`, when that value is not the app's
/// shared internal key. Some account-scoped internal reads carry the connected account's issued
/// key in that header (`/api/v1/internal/campaigns`, kanban t_28ecf461); `db::scope::request_scope`
/// resolves it so the handler runs in that account's own tenant scope, the same way it resolves a
/// Bearer key. `None` for an absent/blank header, or for the shared key — whose arm is
/// [`presents_internal_key`] (service scope, and it names no account).
pub(crate) fn account_key_in_internal_header(
    state: &crate::state::AppState,
    req: &Request,
) -> Option<String> {
    let raw = req
        .headers()
        .get("X-Internal-Key")
        .and_then(|v| v.to_str().ok())?
        .trim();
    if raw.is_empty() {
        return None;
    }
    let shared = state.config.internal_sync_key.as_str();
    if !shared.is_empty() && crate::security::auth::ct_eq(raw, shared) {
        return None;
    }
    Some(raw.to_string())
}

/// The `Bearer` value of the `Authorization` header, if it is one.
pub(crate) fn bearer_token(req: &Request) -> Option<&str> {
    req.headers()
        .get("Authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

/// Which kind of credential a valid token is. The finance door (ARCHITECTURE 4.14) needs the
/// distinction: a session may reach money, an issued key may not.
#[derive(Debug, PartialEq, Eq)]
enum Credential {
    ApiKey,
    Session,
}

/// Arms 1 and 2: an issued API key (bcrypt against `api_keys` / the legacy store) or an app JWT.
///
/// Takes only `&AppState` and `&str` — no reference to the request — so it is `Send` and can be
/// awaited from [`default_deny`]. `Err` means the credential store itself failed (a database
/// error), which is passed through as the store's own 5xx rather than read as "no credential".
async fn credential_kind(
    state: &crate::state::AppState,
    token: &str,
) -> Result<Option<Credential>, AppError> {
    match crate::security::auth::validate_api_key(state, token).await {
        Ok(Some(_)) => Ok(Some(Credential::ApiKey)),
        Ok(None) => {
            let session_ok =
                crate::security::jwt::verify_jwt(token, &state.config.jwt_secret).is_ok();
            Ok(session_ok.then_some(Credential::Session))
        }
        Err(AppError::Unauthorized(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        finance_refused, is_finance_path, is_public_request, is_public_route, matches_template,
        FINANCE_REFUSAL, PUBLIC_METHOD_ROUTES, PUBLIC_ROUTES,
    };
    use axum::http::Method;

    /// The route templates the router mounts, read from the sources at compile time. A route
    /// joining or leaving the router changes this set, which is what makes the parity test below
    /// fail loudly instead of the allowlist silently rotting.
    ///
    /// # Why this is a list and not just `main.rs` (kanban t_3c98f2b6)
    ///
    /// The census used to read `src/main.rs` alone, so it could not see a route mounted by a
    /// `merge`d sub-router. `src/main.rs` ends with `.merge(billing::router(state.clone()))`, and
    /// `src/billing/mod.rs` mounts six routes — the payment-provider CRUD, `checkout/*` and BOTH
    /// inbound payment receivers. Those six were therefore invisible to the 2026-10-05 census that
    /// built the public allowlist, which is exactly why `POST /api/v1/webhooks/stripe` and
    /// `/paypal` were neither classified public nor listed: they stayed out of the allowlist by
    /// omission and answered `401 Authentication required` to a payment provider (measured
    /// 2026-10-14). Add every module whose `router(...)` is merged into `main.rs` below;
    /// `merged_routers_are_censused` fails when one is missing.
    const ROUTE_SOURCES: &[(&str, &str)] = &[
        ("src/main.rs", include_str!("../main.rs")),
        // The email opt-out arms live in their own module and are mounted from main.rs; the census reads
        // the file so the public entry above has a mount to name.
        ("src/compliance.rs", include_str!("../compliance.rs")),
        ("src/billing/mod.rs", include_str!("../billing/mod.rs")),
        // Routers MOUNTED BY `.nest(prefix, router)` (kanban t_f75da95f). A nested router's own
        // templates are RELATIVE to the nest prefix, so they only become real paths once the
        // prefix is glued back on: `nested_routes()` does that, and the top-level pass skips these
        // files so nothing is counted twice. Add every module whose `router(...)` is nested into
        // `main.rs`; `nested_routers_are_censused` fails when one is missing.
        (
            "src/workspaces/mod.rs",
            include_str!("../workspaces/mod.rs"),
        ),
        ("src/feedback.rs", include_str!("../feedback.rs")),
        (
            "src/private_email/mod.rs",
            include_str!("../private_email/mod.rs"),
        ),
        (
            "src/private_email/webhook_handler.rs",
            include_str!("../private_email/webhook_handler.rs"),
        ),
        // The three-slot payment processors (kanban t_0ad5f2d3). Mounted by `.nest(prefix, router)`;
        // `mod.rs` carries the admin surface and `webhooks.rs` the public receivers, so both must be
        // visible to the census.
        (
            "src/payment_processors/mod.rs",
            include_str!("../payment_processors/mod.rs"),
        ),
        (
            "src/payment_processors/webhooks.rs",
            include_str!("../payment_processors/webhooks.rs"),
        ),
        // The reward bank + points redemption router (nested at /api/v1/rewards). Its routes are
        // private (claims_middleware) but must be visible to the census so a future public entry
        // cannot be added without naming a mount (kanban t_f75da95f).
        ("src/rewards/mod.rs", include_str!("../rewards/mod.rs")),
        // The account-level library banks (questions, media, messages, destinations, legal,
        // sender identity), nested at /api/v1/library (kanban t_86868d36). Private behind
        // claims_middleware; visible to the census so its public media read can be named.
        ("src/library/mod.rs", include_str!("../library/mod.rs")),
        // The consent layer operator door (kanban t_ad1234d5), nested at /api/v1/consent. Every
        // route is private behind claims_middleware; visible to the census so a future public
        // entry cannot be added without naming a mount.
        (
            "src/handlers/consent_handler.rs",
            include_str!("../handlers/consent_handler.rs"),
        ),
    ];

    fn quoted_after(source: &str, needle: &[u8]) -> Vec<String> {
        let bytes = source.as_bytes();
        let mut out = Vec::new();
        let mut i = 0usize;
        while i + needle.len() <= bytes.len() {
            if &bytes[i..i + needle.len()] == needle {
                let mut j = i + needle.len();
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'"' {
                    let mut k = j + 1;
                    while k < bytes.len() && bytes[k] != b'"' {
                        k += 1;
                    }
                    out.push(source[j + 1..k].to_string());
                }
                i = j;
            } else {
                i += 1;
            }
        }
        out
    }

    /// Every `nest(prefix, callee(…))` call in `main.rs`, as `(prefix, callee)`.
    fn nest_calls(main: &str) -> Vec<(String, String)> {
        let bytes = main.as_bytes();
        let needle = b".nest(";
        let mut out = Vec::new();
        let mut i = 0usize;
        while i + needle.len() <= bytes.len() {
            if &bytes[i..i + needle.len()] != needle {
                i += 1;
                continue;
            }
            let mut j = i + needle.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b'"' {
                i = j + 1;
                continue;
            }
            let mut k = j + 1;
            while k < bytes.len() && bytes[k] != b'"' {
                k += 1;
            }
            let prefix = main[j + 1..k].to_string();
            let mut m = k + 1;
            while m < bytes.len() && (bytes[m].is_ascii_whitespace() || bytes[m] == b',') {
                m += 1;
            }
            let mut e = m;
            while e < bytes.len() && bytes[e] != b'(' && bytes[e] != b')' && bytes[e] != b'\n' {
                e += 1;
            }
            let callee = main[m..e].trim().to_string();
            if !callee.is_empty() {
                out.push((prefix, callee));
            }
            i = e.max(i + needle.len());
        }
        out
    }

    /// The source name a nested router's module path resolves to, both module shapes.
    fn resolve_source(module: &str) -> Option<&'static str> {
        let flat = format!("src/{module}.rs");
        let dir = format!("src/{module}/mod.rs");
        ROUTE_SOURCES
            .iter()
            .find(|(name, _)| *name == flat || *name == dir)
            .map(|(name, _)| *name)
    }

    /// The body of `fn <name>` in `source`: from the definition to the first column-zero `}`.
    fn fn_body<'a>(source: &'a str, name: &str) -> Option<&'a str> {
        let needle = format!("fn {name}");
        let start = source.find(&needle)?;
        let rest = &source[start..];
        let end = rest.find("\n}\n").map(|e| e + 2).unwrap_or(rest.len());
        Some(&rest[..end])
    }

    /// Templates a `nest`ed router mounts, with the nest prefix glued back on so the allowlist is
    /// compared against the REAL path (`/api/v1/webhooks/sendgrid` + `/inbound/:token`).
    fn nested_routes() -> Vec<String> {
        let main = ROUTE_SOURCES
            .iter()
            .find(|(name, _)| *name == "src/main.rs")
            .map(|(_, src)| *src)
            .expect("src/main.rs must be one of ROUTE_SOURCES");
        let mut out = Vec::new();
        for (prefix, callee) in nest_calls(main) {
            let path = callee.trim_start_matches("crate::");
            let mut parts: Vec<&str> = path.split("::").collect();
            let Some(fn_name) = parts.pop() else {
                continue;
            };
            let module = parts.join("/");
            let Some(source_name) = resolve_source(&module) else {
                continue;
            };
            let Some((_, source)) = ROUTE_SOURCES.iter().find(|(n, _)| *n == source_name) else {
                continue;
            };
            let Some(body) = fn_body(source, fn_name) else {
                continue;
            };
            for r in quoted_after(body, b".route(") {
                if r == "/" {
                    out.push(prefix.clone());
                } else if r.starts_with('/') {
                    out.push(format!("{prefix}{r}"));
                } else {
                    out.push(format!("{prefix}/{r}"));
                }
            }
        }
        out
    }

    fn mounted_routes() -> Vec<String> {
        let nested = nested_routes();
        let main = ROUTE_SOURCES
            .iter()
            .find(|(name, _)| *name == "src/main.rs")
            .map(|(_, src)| *src)
            .expect("src/main.rs must be one of ROUTE_SOURCES");
        let nested_sources: Vec<String> = nest_calls(main)
            .into_iter()
            .filter_map(|(_, callee)| {
                let path = callee.trim_start_matches("crate::").to_string();
                let mut parts: Vec<&str> = path.split("::").collect();
                parts.pop();
                resolve_source(&parts.join("/")).map(|s| s.to_string())
            })
            .collect();
        let mut out = Vec::new();
        for (name, source) in ROUTE_SOURCES {
            if nested_sources.iter().any(|n| n == name) {
                continue;
            }
            out.extend(quoted_after(source, b".route("));
        }
        out.extend(nested);
        out
    }

    /// A `nest`ed sub-router that is not in [`ROUTE_SOURCES`] is invisible to the census for the
    /// same reason a `merge`d one is — and that is how the SendGrid receiver's allowlist entry read
    /// as a hole (kanban t_f75da95f). Fail at the moment the nest is written.
    #[test]
    fn nested_routers_are_censused() {
        let main = ROUTE_SOURCES
            .iter()
            .find(|(name, _)| *name == "src/main.rs")
            .map(|(_, src)| *src)
            .expect("src/main.rs must be one of ROUTE_SOURCES");
        let calls = nest_calls(main);
        assert!(
            !calls.is_empty(),
            "no `.nest(` call found in src/main.rs — this test's own extractor is broken"
        );
        for (prefix, callee) in calls {
            let path = callee.trim_start_matches("crate::");
            let mut parts: Vec<&str> = path.split("::").collect();
            parts.pop();
            let module = parts.join("/");
            assert!(
                resolve_source(&module).is_some(),
                "src/main.rs nests {callee} at {prefix} but neither src/{module}.rs nor \
                 src/{module}/mod.rs is in ROUTE_SOURCES, so its routes are invisible to the \
                 public-allowlist census"
            );
        }
    }

    /// A `merge`d sub-router that is not in [`ROUTE_SOURCES`] is invisible to the census — the
    /// allowlist can then keep rotting beside it, which is how the two billing receivers came to
    /// answer 401 to Stripe. Fail here instead, at the moment the merge is written.
    #[test]
    fn merged_routers_are_censused() {
        let main = ROUTE_SOURCES
            .iter()
            .find(|(name, _)| *name == "src/main.rs")
            .map(|(_, src)| *src)
            .expect("src/main.rs must be one of ROUTE_SOURCES");
        let merged: Vec<String> = main
            .match_indices(".merge(")
            .map(|(idx, _)| {
                let rest = &main[idx + ".merge(".len()..];
                rest.split(['(', ',', ')'])
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string()
            })
            .filter(|m| m.ends_with("::router"))
            .collect();
        assert!(
            !merged.is_empty(),
            "no merged sub-router found in src/main.rs — this test's own extractor is broken"
        );
        for m in merged {
            let module = m.trim_end_matches("::router").trim_end_matches("::");
            // A module path resolves to either `src/<module>.rs` or the directory form
            // `src/<module>/mod.rs` (billing is the latter).
            let flat = format!("src/{module}.rs");
            let dir = format!("src/{module}/mod.rs");
            assert!(
                ROUTE_SOURCES
                    .iter()
                    .any(|(name, _)| *name == flat || *name == dir),
                "src/main.rs merges {m} but neither {flat} nor {dir} is in ROUTE_SOURCES, so its \
                 routes are invisible to the public-allowlist census"
            );
        }
    }

    /// Every committed public template must name a route the router actually mounts. A typo, or an
    /// entry left behind after a route is renamed, is a live hole the moment some other route takes
    /// that path — so it fails here instead.
    #[test]
    fn every_public_entry_names_a_mounted_route() {
        let mounted = mounted_routes();
        assert!(
            mounted.len() > 200,
            "route census found only {} routes — the extractor is broken, not the allowlist",
            mounted.len()
        );
        for entry in PUBLIC_ROUTES {
            assert!(
                mounted.iter().any(|m| m == entry),
                "PUBLIC_ROUTES entry {entry:?} is not a mounted route \
                 (the router's own spelling must match exactly)"
            );
        }
    }

    /// The second Stripe address is GONE, and this is the leg that keeps it gone (kanban
    /// t_b474bd74). It was `POST /api/v1/loyalty/webhook/stripe`: a second inbound receiver, while
    /// Stripe issues one signing secret per registered ENDPOINT and `payment_providers` stores one
    /// signing secret per account — so the second address could never be authenticated by the key
    /// the console accepts. The loyalty-plan arms now run inside the ONE Stripe address, and the
    /// path must be neither mounted nor reachable anonymously: a Stripe endpoint still pointed at it
    /// must get a refusal at the edge, not a receiver that silently drops the purchase.
    #[test]
    fn the_retired_second_stripe_address_is_not_mounted_and_not_public() {
        const RETIRED: &str = "/api/v1/loyalty/webhook/stripe";
        assert!(
            !mounted_routes().iter().any(|m| m == RETIRED),
            "the router still mounts {RETIRED} — the one-signing-secret model cannot authenticate it"
        );
        assert!(
            !is_public_route(RETIRED),
            "{RETIRED} must not be in the public allowlist once the route is retired"
        );
        assert!(
            is_public_route("/api/v1/webhooks/stripe"),
            "the ONE Stripe address must stay reachable — it carries every Stripe flow now"
        );
    }

    /// The allowlist has no duplicates — a copy-paste mistake here is invisible in production but
    /// makes the census above meaningless.
    #[test]
    fn public_routes_are_unique() {
        let mut sorted: Vec<&str> = PUBLIC_ROUTES.to_vec();
        sorted.sort_unstable();
        let before = sorted.len();
        sorted.dedup();
        assert_eq!(before, sorted.len(), "duplicate entry in PUBLIC_ROUTES");
    }

    /// Tenant data surfaces and the operator prefix must stay private. These are the routes whose
    /// exposure to an anonymous caller is the whole reason this module exists, so they get an
    /// explicit negative control rather than relying on the absence of an allowlist entry.
    #[test]
    fn tenant_and_operator_surfaces_are_not_public() {
        for p in [
            "/api/v1/campaigns",
            "/api/v1/campaigns/some-slug",
            // The operator's entry reader (kanban t_7cb597c4): it returns participants' names and
            // the answers they gave, so it must never answer anonymously. Its PUBLIC twin is
            // `POST /api/v1/entries` (the capture), which stays in PUBLIC_ROUTES.
            "/api/v1/campaigns/some-slug/entries",
            "/api/v1/campaigns/some-slug/integrations",
            "/api/v1/contacts",
            "/api/v1/settings",
            "/api/v1/settings/email/test",
            "/api/v1/dashboard/stats",
            "/api/v1/analytics/overview",
            "/api/v1/tags",
            "/api/v1/email-templates",
            "/api/v1/email-templates/merge-fields",
            "/api/v1/portfolio-companies",
            "/api/v1/provider-keys",
            "/api/v1/available-providers",
            "/api/v1/loyalty/plans",
            "/api/v1/loyalty/supplier/milestone",
            "/api/v1/loyalty/supplier/milestones/0a1b2c3d",
            "/api/v1/credits/balance",
            // The texting wallet read and the mode switch (kanban t_3695b751): they name the
            // workspace's balance and redirect its texts, so they take the caller's own session
            // like the credits balance beside them.
            "/api/v1/sms/credits",
            "/api/v1/sms/credits/threshold",
            "/api/v1/sms/mode",
            "/api/v1/sms/credits/packs",
            "/api/v1/sms/credits/packs/checkout",
            "/api/v1/admin/sms/credits",
            "/api/v1/admin/sms/credits/run-grants",
            "/api/v1/admin/sms/credits/add",
            // The portfolio comp setting (kanban t_90368bb5): it decides who is comped and for how
            // much, so it is an operator surface and must never answer anonymously.
            "/api/v1/admin/sms/credits/portfolio-comp",
            "/api/v1/admin/sms/numbers",
            "/api/v1/admin/sms/numbers/some-id",
            "/api/v1/auth/me",
            // Ending every other session (2026-11-01) is an act on the caller's OWN account, so it
            // takes a credential like the password change beside it: no id in the path, nothing to
            // spoof, and an anonymous caller must never be able to end a session.
            "/api/v1/auth/logout-all",
            // The WRITE twin of the public avatar read (kanban t_4fcbe895): uploading a picture is
            // an authenticated act on the caller's own account, so it must stay private.
            "/api/v1/auth/avatar",
            "/api/v1/admin/tenants",
            "/api/v1/admin/tenants/bulk-delete",
            "/api/v1/admin/plans",
            "/api/v1/admin/treasury/summary",
            "/api/v1/admin/credits",
            "/api/v1/internal/portfolio-sync",
            "/api/v1/internal/tag-provision",
            "/api/v1/checkout/create",
            // The pre-flight answer the dashboard reads before it offers a purchase (2026-11-07):
            // it names whether a credential is stored, so it is an ACCOUNT surface and stays behind
            // the caller's own session like the till beside it.
            "/api/v1/checkout/status",
            // The operator's own payment-key check (kanban t_14081cea): it reads a stored credential
            // and can call Stripe with one supplied in the body, so it stays behind the caller's own
            // session like every other payment-provider route. It is NOT in PUBLIC_METHOD_ROUTES.
            "/api/v1/payment-providers/stripe/test",
            // The knowledge base path carries a public READ and a private WRITE, so the path
            // itself must stay method-blind-private (kanban t_61be5ccc); the read is reached
            // through PUBLIC_METHOD_ROUTES and is asserted in
            // `knowledge_base_read_is_public_and_its_writes_are_not`.
            "/api/v1/knowledge-base",
            // The counter PIN read AND its new rotation (2026-11-19): the PIN is the second check
            // before points are credited to a member, so neither reading nor changing it may be
            // reachable anonymously.
            "/api/v1/loyalty/purchase/pin",
        ] {
            assert!(!is_public_route(p), "{p} must be private by default");
        }
    }

    /// The other side: the surfaces the participants and the app's own signup flow need must stay
    /// reachable with no credential. A blanket gate is the failure mode this list exists to stop.
    #[test]
    fn participant_and_entry_surfaces_stay_public() {
        for p in [
            "/api/v1/health",
            "/api/v1/auth/register",
            "/api/v1/auth/login",
            "/api/v1/auth/forgot-password",
            "/api/v1/auth/reset-password",
            "/api/v1/business/register",
            "/api/v1/plans",
            "/api/v1/api-keys/verify",
            // The account's own profile picture (kanban t_4fcbe895): a bare `<img src>` in the
            // console cannot carry a bearer token, so this read must answer anonymously.
            "/api/v1/auth/avatar/0a1b2c3d",
            "/api/v1/entries",
            "/api/v1/play/0a1b2c3d",
            "/api/v1/play/0a1b2c3d/dashboard",
            "/api/v1/play/0a1b2c3d/questions",
            "/api/v1/embed/campaign/all",
            "/api/v1/embed/campaign/some-slug",
            "/api/v1/embed/0a1b2c3d",
            "/api/v1/widget/abc123",
            "/api/v1/widget/abc123/config",
            "/api/v1/campaigns/subdomain/some-slug",
            "/api/v1/campaigns/some-slug/spin",
            "/api/v1/campaigns/some-slug/score-reveal",
            "/api/v1/campaigns/some-slug/poll/results",
            "/api/v1/campaigns/some-slug/earn/verify",
            "/api/v1/campaigns/some-slug/leaderboard",
            "/api/v1/campaigns/0a1b2c3d/redeem-code",
            "/api/v1/raffles/some-slug/enter",
            "/api/v1/earn/SOMECODE",
            "/api/v1/c/some-slug",
            "/api/v1/loyalty/checkin",
            "/api/v1/loyalty/online/visit",
            "/api/v1/loyalty/public/program/some-slug",
            // `/api/v1/loyalty/webhook/stripe` was here until kanban t_b474bd74 retired the second
            // Stripe address (one signing secret per account cannot authenticate two endpoints).
            // The ONE Stripe address now completes the loyalty-plan purchase too.
            // The billing receivers (kanban t_3c98f2b6): a payment provider posts with no credential
            // of ours, so the signature over the raw body is the only credential there can be. Both
            // answered 401 to an anonymous POST before this entry — measured live 2026-10-14.
            "/api/v1/webhooks/stripe",
            "/api/v1/webhooks/paypal",
            // The FunnelSwift affiliate provisioning door (kanban t_0349df76): the caller is another
            // server holding a shared secret, so its HMAC over the raw body is the credential and
            // there is no session to present. A private verdict here would 401 every real call.
            "/api/internal/provision",
            "/api/v1/channels/inbound",
            "/api/v1/treasury/rules",
            "/api/v1/business/0a1b2c3d/stats",
            // The campaign player page, on the customer's own Host (kanban t_fad1d4ce).
            "/play/some-slug",
            "/q/some-slug",
            // The kiosk shell and its canonical tablet address (kanban t_3afd8d6a): a tablet holds a
            // device token, never a user session, so both page routes must answer anonymously.
            "/s/some-slug",
            "/surface/some-slug",
            // Photo contests (kanban t_db284739): the entrant's upload and the token-signed photo.
            "/api/v1/campaigns/some-slug/gallery/entries",
            "/api/v1/gallery-photo/0a1b2c3d",
        ] {
            assert!(is_public_route(p), "{p} must stay reachable anonymously");
        }
        // The moderation arm is an OPERATOR write and must stay private — it is a longer path, so
        // the public upload template must not swallow it.
        assert!(!is_public_route(
            "/api/v1/campaigns/some-slug/gallery/entries/0a1b2c3d/moderate"
        ));
    }

    /// Segment matching, not string prefixing: a template must not swallow a longer or differently
    /// shaped path, and a `:param` must not match an empty segment.
    #[test]
    fn matching_is_segment_exact() {
        assert!(matches_template("/api/v1/plans", "/api/v1/plans"));
        assert!(!matches_template("/api/v1/plans", "/api/v1/plansX"));
        assert!(!matches_template("/api/v1/plans", "/api/v1/plans/extra"));
        assert!(!matches_template("/api/v1/plans", "/api/v1/plays"));
        assert!(matches_template("/api/v1/play/:id", "/api/v1/play/x"));
        assert!(!matches_template("/api/v1/play/:id", "/api/v1/play"));
        assert!(!matches_template("/api/v1/play/:id", "/api/v1/play/x/y"));
        assert!(!matches_template("/api/v1/play/:id", "/api/v1/play/"));
    }

    /// Every method-scoped entry must name a route the router actually mounts, and must not sit in
    /// the method-blind list — an entry there is only meaningful because the path is NOT public as a
    /// whole, and a duplicate would silently re-expose the write arm it exists to protect.
    #[test]
    fn method_public_entries_are_mounted_and_not_redundant() {
        let mounted = mounted_routes();
        for (entry, methods) in PUBLIC_METHOD_ROUTES {
            assert!(
                mounted.iter().any(|m| m == entry),
                "PUBLIC_METHOD_ROUTES entry {entry:?} is not a mounted route"
            );
            assert!(
                !PUBLIC_ROUTES.contains(entry),
                "{entry:?} is method-blind public already — a method-scoped entry beside it is                  redundant and hides the write arm"
            );
            assert!(
                !methods.is_empty(),
                "{entry:?} lists no method, so it can never match"
            );
            assert!(
                !methods.iter().any(|m| *m == Method::POST
                    || *m == Method::PUT
                    || *m == Method::PATCH
                    || *m == Method::DELETE),
                "{entry:?} lists a WRITE method — a method-scoped entry may only carry a read"
            );
        }
    }

    /// The internal campaign list for a sibling app (kanban t_28ecf461) is its own credential
    /// boundary: the middleware lets the READ through so the handler can resolve the account API
    /// key from `x-internal-key`/Bearer itself, and every write method still meets `default_deny`.
    #[test]
    fn internal_campaigns_is_public_for_get_only_and_owned_by_its_handler() {
        assert!(is_public_request(
            &Method::GET,
            "/api/v1/internal/campaigns"
        ));
        assert!(!is_public_request(
            &Method::POST,
            "/api/v1/internal/campaigns"
        ));
        assert!(
            !is_public_route("/api/v1/internal/campaigns"),
            "the path must not be method-blind public — its own handler judges the credential"
        );
    }

    /// The knowledge base is ONE path carrying the participant read and the authoring write
    /// (kanban t_61be5ccc). The read must answer an anonymous caller and the write must not — that
    /// second half is exactly what a method-blind allowlist entry would have thrown away.
    #[test]
    fn knowledge_base_read_is_public_and_its_writes_are_not() {
        for read in [
            "/api/v1/knowledge-base",
            "/api/v1/knowledge-base/article/some-slug",
        ] {
            assert!(
                is_public_request(&Method::GET, read),
                "GET {read} must answer the anonymous user side of the knowledge base"
            );
            // A bodyless probe of the same read: axum serves HEAD from a `get(..)` route.
            assert!(
                is_public_request(&Method::HEAD, read),
                "HEAD {read} must answer an anonymous caller too"
            );
            assert!(
                !is_public_route(read),
                "{read} must NOT be method-blind public — it also carries write arms"
            );
        }
        // The write arms, all mounted on these templates (src/main.rs): authoring on the collection,
        // edit and delete on the item. Every one of them must present a credential.
        for (method, path) in [
            (Method::POST, "/api/v1/knowledge-base"),
            (Method::PUT, "/api/v1/knowledge-base/0a1b2c3d"),
            (Method::DELETE, "/api/v1/knowledge-base/0a1b2c3d"),
        ] {
            assert!(
                !is_public_request(&method, path),
                "{method} {path} is a write arm and must stay private"
            );
        }
        // Nothing about the list leaks to a sibling path: the item template is a different shape and
        // carries no public arm at all.
        assert!(!is_public_request(
            &Method::GET,
            "/api/v1/knowledge-base/0a1b2c3d"
        ));
    }

    /// The billing receivers must answer the PROVIDER, which can present nothing of ours — its only
    /// credential is the HMAC over the raw body, checked against the destination account's own
    /// stored signing secret inside the handler (kanban t_3c98f2b6). Measured 2026-10-14: both
    /// templates were absent from this allowlist, so the deployed app answered an anonymous POST
    /// `401 Authentication required` and no Stripe/PayPal delivery could ever reach the receiver.
    /// The negative half is the point of the second loop: making the receiver reachable must not
    /// make any neighbouring account surface anonymous.
    #[test]
    fn billing_webhook_receivers_are_public_and_their_neighbours_are_not() {
        for path in ["/api/v1/webhooks/stripe", "/api/v1/webhooks/paypal"] {
            assert!(
                is_public_request(&Method::POST, path),
                "POST {path} must reach its handler — the provider has no credential to present"
            );
            assert!(
                is_public_route(path),
                "{path} must be reachable by the provider's own delivery method"
            );
        }
        for path in [
            "/api/v1/checkout/create",
            "/api/v1/checkout/sessions",
            "/api/v1/payment-providers",
            "/api/v1/webhook",
            "/api/v1/webhooks",
        ] {
            assert!(
                !is_public_route(path),
                "{path} is an account surface and must stay private"
            );
        }
    }

    /// David's rule (ARCHITECTURE 4.14): a machine credential never touches money. Both halves
    /// matter — the first loop is the rule, the second is what stops it swallowing the product.
    #[test]
    fn money_routes_are_closed_to_keys_and_the_product_stays_open() {
        let closed = |p: &str| {
            assert!(
                is_finance_path(p),
                "{p} moves money and must be refused to a key"
            );
        };
        for p in [
            "/api/v1/billing/status",
            "/api/v1/checkout/create",
            "/api/v1/checkout/status",
            "/api/v1/payment-providers",
            "/api/v1/payment-processors/stripe/test",
            "/api/v1/payment-webhooks/stripe",
            "/api/v1/subscriptions",
            "/api/v1/invoices",
            "/api/v1/affiliate/payouts",
            "/api/v1/commissions",
            "/api/v1/admin/commissions",
            "/api/v1/admin/payouts",
            "/api/v1/admin/credits",
            "/api/v1/admin/credits/adjust",
            "/api/v1/admin/billing-settings",
            "/api/v1/admin/checkout-requests",
            "/api/v1/admin/tenants/abc/credits-rate",
            // The app's own money: the referral credit ledger and the commission ladder are
            // nested under a product prefix, so a prefix list alone would publish them.
            "/api/v1/campaigns/summer/referral-credits",
            "/api/v1/campaigns/summer/referral-credits/manual-sale",
            "/api/v1/campaigns/summer/referral-credits/reverse",
            "/api/v1/campaigns/summer/referral-credits/settings",
            "/api/v1/campaigns/summer/referral-ladder",
        ] {
            closed(p);
        }

        // The referral itself and the product around it are NOT money: a key may read a referral
        // and never credit one, and plans stay open because a plan moves no money.
        for p in [
            "/api/v1/campaigns",
            "/api/v1/campaigns/summer",
            "/api/v1/campaigns/summer/quizzes",
            "/api/v1/campaigns/summer/participants",
            "/api/v1/campaigns/summer/referral-stats",
            "/api/v1/loyalty/referrals",
            "/api/v1/loyalty/referrals/create",
            "/api/v1/loyalty/plans",
            "/api/v1/credits/balance",
            "/api/v1/credits/history",
            "/api/v1/plans",
            "/api/v1/public/plans",
        ] {
            assert!(
                !is_finance_path(p),
                "{p} is a product route and a key must keep its normal answer"
            );
        }

        // Reading the abuse flags is product support; clearing one lets a payout proceed.
        assert!(!finance_refused(
            "/api/v1/campaigns/summer/referral-fraud",
            &Method::GET
        ));
        assert!(finance_refused(
            "/api/v1/campaigns/summer/referral-fraud/7f0c/clear",
            &Method::POST
        ));

        // The sentence is the deliverable: it must tell the caller what to do instead.
        assert!(FINANCE_REFUSAL.contains("cannot be called with an API key"));
        assert!(FINANCE_REFUSAL.contains("Sign in to the console"));
    }
}
