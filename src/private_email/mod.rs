//! The private inbox (ported from CoreSwift-CRM, kanban t_cd522551) — RETIRED for IncentiveSwift.
//!
//! WHAT THIS IS. A customer's own mailboxes on their OWN domain: they bring a domain and a Mailgun
//! (or any SMTP) account, add the DNS records this module prints, and then create as many addresses
//! as their plan sells. Mail to any of those addresses is received by the provider's inbound webhook
//! and stored as a `private_email_messages` row, which is what the mail client
//! (`inbox.incentiveswift.com`) reads and answers.
//!
//! WHY IT LIVES HERE AND NOT IN CoreSwift. The model and the screens are CoreSwift's; this is the
//! port to IncentiveSwift so every Swift app offers the same multi-address inbox. The API shape, the
//! table names and the mail client are deliberately IDENTICAL, so one client can be served from
//! each app without a translation layer — and an operator who learns one app has learned them all.
//!
//! RETIRED (David, 2027-01-01). IncentiveSwift is OUTGOING only: campaign emails, notifications and
//! replies the workspace sends. Nobody has a mailbox here. `src/main.rs` no longer mounts the
//! private-email router, the Mailgun inbound receiver or the SendGrid Inbound Parse receiver (the
//! mail provider's delivery-events receiver stays — a bounce suppresses the address). The `router()`
//! fn was removed too (kanban t_3fbfd7f3): with the nest gone it declared `/domains`, `/labels/:id`
//! and the rest as un-prefixed route literals that nothing served, and the route census read them
//! as live routes with no console caller. The handler modules stay compiled but unreferenced —
//! `crate::secret_box` still uses `encryption`, and `src/security/route_policy.rs` still includes
//! `webhook_handler.rs` in its public-allowlist census.
//!
//! WHAT WAS LEFT BEHIND, on purpose:
//!   * ticket creation from a message — IncentiveSwift's queues answer on `support_tickets`, and the
//!     bridge between mail and that queue is separate work, not part of this port;
//!   * AI thread summaries — CoreSwift routes those through its own provider registry;
//!   * the platform admin limits console and the trial meter — CoreSwift's billing model, not this
//!     app's. The plan ceilings that DO apply here are read from `plans.features` (see
//!     [`crate::module_registry`]).
//!
//! Every route sat behind the app's one credential boundary (`auth::boundary`): an anonymous caller
//! was refused before routing, and every handler additionally scoped its SQL by the SESSION's tenant.

pub mod api_keys_handler;
pub mod attachments;
pub mod domain_handler;
pub mod encryption;
pub mod feature_gate;
pub mod mailbox_handler;
pub mod messages_handler;
pub mod models;
pub mod providers;
#[allow(dead_code)]
pub mod purge;
pub mod send_handler;
pub mod signature;
#[allow(dead_code)]
pub mod storage;
pub mod webhook_handler;
