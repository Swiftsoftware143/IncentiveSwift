# IncentiveSwift Admin Guide

## Overview
Multi-tenant engagement & capture engine powering loyalty programs, purchase verification, rotating cross-promotions, referral systems, and credit management. Works for **any business or tenant** — not wired to any specific directory.

## Tenant Roles

| Role | Description |
|---|---|
| `admin` | Full system access, impersonation, all tenants |
| `portfolio_company` | Sister company tenant — owns its campaigns and loyalty |
| `company_admin` | External business tenant — isolated from other tenants |

## Core Concepts

### Campaigns
Campaigns are the top-level container. Every loyalty program, referral system, and reward tier belongs to a campaign. Campaigns have slugs (used in API URLs), types (lead_gen, loyalty, sweepstakes), and config that controls mechanics, webhooks, and delivery.

### Loyalty Programs
Programs define earning rules within a campaign:
- **Check-in points** — points per daily check-in
- **Purchase points** — points per verified purchase (PIN)
- **Referral points** — points when a referral converts
- **Social share points** — points for social actions

### Currency
Each tenant has branded currency configured on their account:
- `currency_name` — e.g., "Points", "ZaarCash", "Stars"
- `currency_icon` — emoji or text icon
- `currency_color` — hex color for UI
- `b2b_currency_name` — separate currency name for B2B (optional)

### Reward Tiers
Rewards that consumers can redeem points/credits for. Supports:
- **Auto** — immediate redemption, no approval
- **Admin approval** — requires manual review before issuance

### Pledges (Business Offers)
Pledge offers progress `pending` → admin review → `approved` or `rejected`; only approved pledges become business offers. The anonymous business-facing arms (`POST /api/v1/business/pledge`, `GET /api/v1/business/pledges/:business_id`) were RETIRED (kanban t_5e244255) — pledges are reviewed in the admin console.

### Rotating Cross-Promotion Engine — RETIRED
The rotating cross-promotion voucher engine and its rotation-group configuration CRUD
(`/api/v1/admin/rotation-configs`, `/api/v1/admin/rotation-members`) were **RETIRED** (kanban
t_7a16bf0b retired the issuer, t_8e9d3a52 the five CRUD arms, which were the last writers of
`rotation_configs` / `rotation_group_members`). Nothing consumed what those tables held and a
customer-facing replacement would need the anonymous unscoped generator that was also retired.
The routes now answer a bare 404.

### Purchase Verification (PIN)
The live flow is the tenant's own PIN: the account sets `accounts.purchase_pin` and the
authenticated caller verifies a purchase with `POST /api/v1/loyalty/purchase/verify`
(`loyalty_v2::purchase_verify`, scoped to the calling account). The retired 4-digit
`generate_pin`/`verify-purchase` pair — and the auto-issued cross-promo voucher that hung off it —
are gone, and so is the rest of the voucher surface: the `vouchers` table, its three readers and
the console's Vouchers tab were retired in t_30dfc98c (0 writers fleet-wide, 0 rows ever, no
producer left after t_b209d263 / t_7a16bf0b / t_3bde2e27).

### Referral System
- Campaign-scoped referral codes and earn channels
- Click tracking, points awarding, milestone triggers
- Leaderboard for top referrers
- Supports anonymous clicks (logged, no points) and identified clicks (points awarded)

#### MultiDirectory Referral Integration — RETIRED

The external loyalty API this section documented (`POST /api/v1/loyalty/external/grant-credits`,
`tag-contact`, `register-member` and the external program lookup) was **RETIRED** (kanban
t_f76c9950). Measured on the live app: nothing in the fleet called it — MultiDirectory's referral
system credits Zaarcash natively in its own database (`referrals.zaarcash_earned`) — and two of its
four arms carried no credential at all. Every `/api/v1/loyalty/external/*` path now answers `404`;
IncentiveSwift's host-to-host seam is the `x-internal-key` `/api/v1/internal/*` family.

**Zaarcash amounts by direction** (MultiDirectory's native referral rewards): visitor→visitor: 50,
business→business: 200, business→visitor: 50, visitor→business: 100.

## Affiliate Products — FunnelSwift-Owned, No Plan Sync

IncentiveSwift does **not** push its plans into FunnelSwift's `affiliate_products` table. The endpoint
that used to do it, `POST /api/v1/internal/sync-affiliate-plan`, was RETIRED and deleted (kanban
t_141162e7): it required the plan to exist in FunnelSwift's own `plans` table while a sibling's
`plan_id` is a uuid from another database (a perfectly-keyed call answers `400 plan <uuid> not found`),
and migration 070 allows an affiliate product for a free plan only.

FunnelSwift's catalogue therefore holds one `… Free` / `$0` product per app — IncentiveSwift's is
`IncentiveSwift Free`, linked by its system tag — and FunnelSwift owns those rows.

What IncentiveSwift DOES send is the commission trigger when a referred customer moves onto a paid
plan: `POST /api/v1/internal/affiliate/upgrade-event` (`x-internal-key` header). It needs the
`FUNNELSWIFT_URL` environment variable and credits the referring affiliate permanently.

### Credit System
Account-level credits, earned and adjusted by the API; nothing deducts them today:
- **Balance** — current available credits + plan limits (monthly allowance, overdraft)
- **History** — paginated transaction log with type, amount, description
- **All tenants** — every account's balance, lifetime used, ZC pool and credit rate (admin)
- **Admin adjust** — manual credit adjustment (admin only)
- **Deduct** — programmatic deduction helper; no caller in the crate (see `deduct_credits`)
- **SMS inbound** — not a credit path and not a route this module owns: the live receiver is `sms_handler::channel_inbound_webhook` at `POST /api/v1/channels/inbound`. (A duplicate `credits_handler::sms_inbound_webhook` used to sit in this module claiming `POST /api/v1/channels/sms/inbound`; it was deleted — kanban t_a62db27c — and both paths it named answer 404.)

Credits are tracked at the account level with `credits_balance` and `credits_lifetime_used` columns. Plan tiers carry `credits_monthly` and `credits_overdraft` as `tier_features` rows on the account's own tier (no limit assigned = 0 = none included). There is **no credit top-up / purchase flow**: credits are not sold, and the live payments path is the loyalty plan subscription (`POST /api/v1/loyalty/subscribe`, whose completion is delivered to the app's ONE Stripe address `POST /api/v1/webhooks/stripe`).

The loyalty-plan checkout and its receiver both work off **this workspace's own `stripe` row on the Payment Providers screen** (kanban t_1b8d96f6): the checkout creates the Stripe Checkout session with the account's own secret key, and the delivery is authenticated by the app's ONE Stripe receiver — `POST /api/v1/webhooks/stripe` — with the account's own webhook signing secret (`Stripe-Signature: t=…,v1=…`, HMAC-SHA256 over `"{t}.{raw body}"`). Register **one** Stripe webhook endpoint per Stripe account, pointed at `/api/v1/webhooks/stripe`: Stripe issues a distinct signing secret per endpoint, and the console (and the table) holds exactly one signing secret per account, so that one endpoint is the only configuration this app can verify (kanban t_b474bd74, which retired the second address `/api/v1/loyalty/webhook/stripe` — its arms now run inside the one receiver). The workspace credited is resolved from the **signed event's own session id** against `stripe_checkout_sessions` and the plan slug from `accounts.loyalty_plan`; an account id in the request body is never read, so a verified event can only ever move the session it names. An unsigned or wrongly-signed delivery is refused with `400` and nothing moves; an install with no signing secret at all is refused with `503 stripe_webhook_secret_not_configured` (a `5xx` here would make Stripe retry forever and tell the operator nothing). Before this change the receiver read no signature at all and credited whichever account id the caller posted.

### The float rule — the three conditions the guard enforces (2026-10-04, kanban t_69e6598e)

The loyalty programme has its **own float**: businesses fund the rewards their members earn, and the
platform HOLDS the payment to the business for a redemption that would leave the float short (the
customer has already been given their reward; nothing is confiscated and the business is reimbursed once
the float is back above every condition). The rule is three independent conditions, and a redemption is held if
**any** fails:

| condition | test | default | why |
|---|---|---|---|
| coverage | `available >= float_coverage_pct% x outstanding_liability` | 100 | accounting — never redeem points nobody funded |
| burn | `available >= float_burn_months x trailing-30-day redemptions` | 1 | operational — several members can redeem at once |
| floor | `available >= minimum_float` | 100.00 | risk — a new programme has ~zero liability AND ~zero burn |

- The guard applies the SAME rule the console shows (`handlers/float_rule.rs::evaluate`) to the position a
  payout would LEAVE BEHIND, and the hold record names WHICH condition was short (machine keys
  `coverage` / `burn` / `floor` in `get_state.failed_rules`).
- Burn is measured from `point_redemption_log.total_reimbursement` over the last 30 days — the same rows
  the programme actually paid. No redemption history means the burn condition cannot fail.
- A malformed / absent / zero setting falls back to the conservative default (100% / 1 month) and a
  zero-or-negative coverage/burn is refused 400 by both writers (`PUT /api/v1/admin/treasury/rule` and
  `PUT /api/v1/admin/clearinghouse/config`) — a bad value fails safe, never open.
- Knobs live in the console: Ledger tab → "Change the rule" (behaviour, floor, coverage %, burn months);
  Settings shows Min Treasury Float / Float Coverage / Float Burn. Read them at
  `GET /api/v1/admin/treasury/state` and `GET /api/v1/admin/clearinghouse/config`.
- The businesses' published rules (`GET /api/v1/treasury/rules`, `www-app/rules.html`) are GENERATED from
  the rule in force, so copy and enforcement cannot drift. Both guides carry the same conditions and say
  what is expected of a business: fund before launch, top up before growing, a pause is not a loss.

### CORS Configuration
IncentiveSwift uses predicate-based CORS — allowed origins are loaded at startup from the `ALLOWED_ORIGINS` environment variable (comma-separated list). Requests from non-matching origins are rejected. Default allowed origins include:
- `funnelswift.net`, `www.funnelswift.net`
- `incentiveswift.com`, `www.incentiveswift.com`
- `localhost:5173`, `localhost:3000` (local dev)

All methods and headers are permitted. Update `ALLOWED_ORIGINS` in the environment to add or remove tenants.

## Campaign Theming (Campaign-Level Color Scheme)

Every campaign can carry its own **theme** (color scheme) stored at `surface_config.theme`. When no `theme` key is present, the surface_config object itself is read for theme keys (backwards compatible). The theme renders live into the widget JS, widget config, and embed views, and is editable from the **admin SPA → Campaign → Theme** tab.

### Theme Object Keys

| Key | Default | Description |
|---|---|---|
| `primary_color` | `#2563eb` | Primary brand color (buttons, CTAs) → CSS var `--is-primary` |
| `accent_color` | `#7c3aed` | Accent/highlight color → CSS var `--is-accent` |
| `background_color` | `#ffffff` | Widget background → CSS var `--is-bg` |
| `text_color` | `#1e293b` | Text color → CSS var `--is-text` |
| `button_text_color` | `#ffffff` | Button label color → CSS var `--is-btn-text` |
| `font_family` | `Inter, system-ui, sans-serif` | Font stack → CSS var `--is-font` |
| `border_radius` | `12` | Corner radius (px) → CSS var `--is-radius` |
| `dark_mode` | `false` | Dark-mode flag |

Hex colors are validated/normalized (`#rgb` expanded to `#rrggbb`); invalid values fall back to the default. Missing keys fall back to defaults so existing surfaces never break.

### Where the Theme Renders (all live, verified)

| Surface | Endpoint | Renders |
|---|---|---|
| Widget JS | `GET /api/v1/widget/:hash` | Serves the embeddable runtime (JavaScript): a `<style>` block with `--is-primary:...` vars plus the themed trigger button + campaign overlay; `?format=json` returns the snippet JSON |
| Widget config | `GET /api/v1/widget/:hash/config` | Returns resolved `theme` object + raw `surface_config.theme` |
| Embed views | `GET /api/v1/embed/campaign/:slug`, `GET /api/v1/embed/:id` | Injects theme CSS vars into the embed HTML `<style data-incentiveswift-theme>` |
| Admin save path | `PUT /api/v1/campaigns/:slug` (body `theme`) | `update_campaign` → `merge_campaign_theme` deep-merges into `surface_config.theme` |

**Admin SPA:** the Campaign editor has a **Theme** tab with a color picker per key (`input[type=color]`) and font/radius selects, saving via `API.put('/campaigns/' + slug, { theme })`. Theme changes reflect immediately in the widget/embed render.

**Verified live (off-peak 2026-08-19):** a campaign created with `theme: { primary_color: "#ff0000" }` rendered `--is-primary:#ff0000` in the widget JS, `theme.primary_color = #ff0000` in the widget config, and the equivalent CSS vars in both embed views. Updating the theme re-rendered instantly.

## Plan Tiers, Features & Mechanic Gating

Plan tiers (`plan_tiers`) define **feature access** through the `tier_features` join table (feature definitions live in `features`). This is the single source of truth for feature gating — the legacy `plans.features` JSONB is no longer consulted.

### Feature Model

- `plan_tiers` — base tier (name, slug, price, `max_campaigns`, `max_entries_per_month`, `is_active`)
- `features` — feature definitions by `key` (e.g. `mechanic_spin_wheel`, `all_mechanics`, `surface_*`, `module_*`)
- `tier_features` — `(tier_id, feature_id, enabled, limit_value)`; per-tier grants

### Mechanic Access Resolution

`has_mechanic_access` (in `access/feature_gate.rs`) resolves a mechanic like `spin_wheel`:

1. `mechanic_spin_wheel` row `enabled = true` → **allow**
2. `mechanic_spin_wheel` row `enabled = false` → **deny** (explicit disable overrides catch-all)
3. No row → allow iff **`all_mechanics`** is enabled

At play time, `enforce_mechanic_feature` returns **402 Upgrade Required** when the account's tier lacks the mechanic. Every game mechanic (spin wheel, scratch card, mystery, countdown, poll, chat, long-form qualifier, leaderboard, personality, calculator, raffle, score reveal, quiz) is gated this way.

### Admin UI — the Plan Tiers tab (the Features & Plans panel)

`admin.incentiveswift.com` → **🥇 Plan Tiers**. This tab is the ONLY place plan entitlements are read
or written. The **💳 Plans** tab beside it edits only the marketing/checkout rows (Name, Monthly
price, Yearly price) and has no feature fields at all.

What the screen renders, exactly:

* Left column — one card per `plan_tiers` row: name, slug, `$<price_monthly>/mo`, an
  `Active`/`Off` badge, and **Edit tier** (name, slug, monthly/annual price, active,
  `max_campaigns`, `max_entries_per_month`).
* Right column — `<Tier> — Features` with that tier's own Campaigns / Entries&nbsp;per&nbsp;month /
  Annual numbers, then **one card per `features.category`**, in the order
  `mechanic, delivery, branding, surface, module, loyalty, limits, billing`.
* One row per registry key inside its category: a **checkbox** (`tier_features.enabled`, with a
  green `ADDED` or red `REMOVED` badge), the bold label, the monospace key, and a **number box**
  (`tier_features.limit_value`).
* **Every registry key is listed for every tier** — the endpoint LEFT JOINs `features`, so a key the
  tier has no row for still renders (unticked / `REMOVED`). Nothing is hidden.

Saving (the panel's own behaviour, unchanged):

* Ticking/unticking the checkbox saves immediately (`PUT /api/v1/admin/tiers/<tier>/features/<key>`)
  and the list reloads — "Changes hit the live runtime gate immediately."
* The number box saves when you click away from it, and it sends the checkbox state **as it is at
  that moment**. On a key with no row yet, **tick the box first, then type the number**: typing a
  number into an unticked row saves `enabled = false` alongside that number.

`limit_value` semantics (identical in every reader — `src/features.rs`):

| value | meaning |
|---|---|
| `-1` | unlimited |
| `0` | not included on this tier |
| `N > 0` | cap of N |
| blank | no number configured (a plain capability flag) |

### The top tier grants everything (2026-10-02)

David's rule: **the top tier plan gets everything.** The top tier — highest `price_monthly`, then
highest `sort_order`: **Enterprise**, $199/mo — now carries a row for **every** key in `features`:
**38 of 38**, up from 18. The 20 missing keys were seated by
`migrations/20261002_enterprise_top_tier_all_features.sql`, which fills gaps only (it never
overwrites a grant or a number the operator set) and gives every `limits`-category key `-1`. Free (5)
and Pro (17) are untouched.

To keep the rule true when a NEW key is registered later: open this tab, click the **Enterprise**
card and tick the new key's box. That is the same write the migration makes, and it is the only step
needed. There is no "grant everything" button.

### Which keys the runtime actually reads

The panel lists a key whether or not any code reads it, so a full grid is not the same thing as a
fully enforced product:

* `all_mechanics` + `mechanic_<type>` → **402** at play time (`access::feature_gate`).
* `max_leads`, `max_tags` → **402** on the create path (`features::enforce_feature_limit`).
* `max_campaigns`, `max_entries_per_month` → the tier's own columns, set with **Edit tier**.
* `industry_limit` → the industry-dashboard cap (`PUT /api/v1/auth/profile`; **402** when the value
  is `0`, a 400 "maximum N industries" when the cap is N).
* `custom_domains` → the plan verdict on `GET /api/v1/admin/plans/:id/domains`.
* `credits_monthly`, `credits_overdraft` → the allowances on `GET /api/v1/credits/balance`.
* `module_loyalty_program` → the loyalty plan check (absent row means allowed).

The `surface_*` / `branding_*` duplicate registry rows were **flattened on 2026-10-02** (kanban
t_c307f7a7): the registry now carries ONE name per capability — `custom_domains`, `white_label`,
`tablet_mode`, `widget_embed`, `full_page` — because the Plan Tiers panel draws one switch per row,
so a duplicate row was a switch that looked real and moved nothing. Migration
`20261002_flatten_duplicate_feature_keys.sql` re-points every grant the retired row carried onto the
survivor before deleting it (the FK is `ON DELETE CASCADE`), so no tier lost a capability; the top
tier went 38 -> 31 rows, Free stayed at 5 and Pro at 17.

Which keys are still catalogue-only (they render and they grant, but no code path reads them yet):
`delivery_webhook`, `delivery_direct_api`, `limit_unlimited_campaigns`, `stripe_credit_topups`, and
the four surviving surface/option keys (`full_page`, `tablet_mode`, `white_label`, `widget_embed`).
Whether those should be wired is a pricing decision (for example, gating `delivery_webhook` would
deny webhook delivery to Free and Pro, which every live campaign uses today) and is recorded in
kanban t_c307f7a7 rather than taken silently.

This replaced the previous `plan_tier_features`/`feature_limits` tables (removed — see reconciliation note in `src/features.rs`).

## Setup for a New Tenant

1. **Create an account** — via API or direct DB
2. **Configure branded currency** — set `currency_name`, `currency_icon`, `currency_color`
3. **Create a campaign** — set type, slug, delivery config
4. **Create loyalty programs** — define earning rules per campaign
5. **Create reward tiers** — set redemption costs and approval type
6. **Review pledges** in the admin console → approved pledges become business offers
7. **Set up webhooks** — configure Marketing Boost and delivery config for real-time event notifications

## Support Tickets, Reviews & Calendar Modules

The admin dashboard includes three support modules added with the ticketing/reviews/calendar feature set. All are scoped per-tenant (owned by the calling account).

### Support Tickets
Customer/support request tracking with an internal-note thread.

- **View:** `Support Tickets` (sidebar 🎫)
- Create a ticket (subject, description, priority, category), filter by status (all / open / in_progress / resolved / closed), open a detail drawer, post internal notes, and flip status (`Set In Progress / Resolved / Closed`).
- **API:**
  - `GET /api/v1/support-tickets` — list
  - `POST /api/v1/support-tickets` — create `{ subject, description?, priority?, category?, campaign_id?, contact_id? }`
  - `GET /api/v1/support-tickets/:id` — ticket + message thread
  - `PUT /api/v1/support-tickets/:id` — update `{ status?, priority?, category?, assignee_id?, subject? }` (status `resolved`/`closed` stamps `resolved_at`)
  - `DELETE /api/v1/support-tickets/:id`
  - `POST /api/v1/support-tickets/:id/messages` — add message `{ body, is_internal? }`

### Reviews & Ratings
Customer reviews with a 1–5 rating and approve/reject moderation.

- **View:** `Reviews & Ratings` (sidebar ⭐) — shows count, average rating, pending approvals; create review, approve/reject, delete.
- **API:**
  - `GET /api/v1/reviews` — list + `{ count, average_rating }` aggregates
  - `POST /api/v1/reviews` — create `{ rating (1..5), title?, body?, reviewer_name?, campaign_id?, contact_id?, status? }`
  - `PUT /api/v1/reviews/:id` — moderate `{ status?, moderation_note?, ... }`
  - `DELETE /api/v1/reviews/:id`

### Calendar Events
Schedule/event tracking per tenant (event / reminder / appointment), optional campaign link.

- **View:** `Calendar` (sidebar 📅) — upcoming/past/completed counts, create event, confirm/complete/cancel, delete.
- **API:**
  - `GET /api/v1/calendar-events?from=&to=` — list (RFC3339 range filter)
  - `POST /api/v1/calendar-events` — create `{ title, starts_at, ends_at?, event_type?, all_day?, color?, campaign_id?, contact_id? }`
  - `PUT /api/v1/calendar-events/:id` — update `{ title?, status?, color?, starts_at?, ends_at?, ... }`
  - `DELETE /api/v1/calendar-events/:id`

> **Note:** pass range timestamps in `Z` / RFC3339 format (e.g. `2026-08-21T12:00:00Z`). A raw unencoded `+00:00` in the URL will be treated as a space and fail to parse.

## API Endpoints

### Authentication
| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/auth/register` | POST | Register new user |
| `/api/v1/auth/login` | POST | Login, returns JWT |
| `/api/v1/auth/me` | GET | Verify token |
| `/api/v1/auth/profile` | PUT | Update profile |
| `/api/v1/auth/password` | PUT | Change password |

### Loyalty — Vouchers — RETIRED
The voucher surface (`GET /api/v1/loyalty/vouchers` -> `loyalty_v2::get_vouchers`,
`GET /api/v1/loyalty/my-vouchers/:contact_id` -> `list_my_vouchers`,
`POST /api/v1/loyalty/claim-voucher` -> `claim_voucher`) and the `vouchers` table were **RETIRED**
(kanban t_30dfc98c). The table had 0 rows ever and no writer survived in the 8-app fleet — its
last one (`survey_response`) went in t_3bde2e27, `generate_pin`/`issue_voucher` in t_b209d263 and
`verify_purchase`/`issue_rotation_voucher` in t_7a16bf0b — so the three readers could never return
a row and the console's Vouchers tab could never show one. All three paths now answer a bare
404. `/api/v1/loyalty/generate-pin` and `/api/v1/loyalty/issue-voucher` were retired earlier
(t_b209d263): both were anonymous and unscoped, and neither had a live caller.

### Loyalty — Pledges (admin review)
| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/admin/pledges` | GET | List pending pledges for review |
| `/api/v1/admin/pledges/:id/review` | POST | Approve or reject a pledge |

### Loyalty — Rewards
| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/loyalty/rewards-earned/:contact_id` | GET | List rewards earned by a contact |

### Credit System
| Endpoint | Method | Auth | Description |
|---|---|---|---|
| `/api/v1/credits/balance` | GET | User | Current balance + plan limits (credits_monthly, credits_overdraft) |
| `/api/v1/credits/history` | GET | User | Paginated transaction history (type, amount, description) |
| `/api/v1/admin/credits` | GET | Admin | Every account's balance, lifetime used, ZC pool and credit rate |
| `/api/v1/admin/credits/adjust` | POST | Admin | Manually adjust any user's credits (amount, reason) |

### Campaign Management
| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/campaigns` | GET | List campaigns |
| `/api/v1/campaigns/:slug/leaderboard` | GET | Campaign referral leaderboard |
| `/api/v1/campaigns/:slug/milestones` | GET/POST | List/create milestone rewards |
| `/api/v1/campaigns/:slug/milestones/:id` | PUT/DELETE | Update/delete milestone |
| `/api/v1/campaigns/:slug/questions` | GET/POST | Quiz trivia questions |
| `/api/v1/campaigns/:slug/quiz-draft` | GET/PUT | Versioned quiz definition — working draft (JSON DAG) |
| `/api/v1/campaigns/:slug/quiz-publish` | POST | Freeze the draft as the next immutable version |
| `/api/v1/campaigns/:slug/quiz-versions` | GET | Version history (number, checksum, published at) |
| `/api/v1/campaigns/:slug/quiz-versions/:version_id` | GET | The exact frozen JSON + recomputed checksum |
| `/api/v1/campaigns/:slug/quiz-backfill` | POST | Convert legacy question rows into published v1 (refuses if one exists) |
| `/api/v1/campaigns/:slug/custom-fields` | GET/POST | Custom entry fields |
| `/api/v1/campaigns/:slug/marketing-boost` | GET/PUT | Marketing webhook config |

### Referral / Viral Engine
| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/campaigns/:slug/referral-stats` | GET | Referral stats + list |
| `/api/v1/campaigns/:slug/earn-channels` | GET/POST | List/create earn channels |
| `/api/v1/campaigns/:slug/earn-channels/:id` | PATCH/DELETE | Update/delete channel |
| `/api/v1/campaigns/:slug/earn/verify` | POST | Verify an earn action |
| `/api/v1/earn/:channel_code` | GET | Public earn click-through (tracks + awards points) |
| `/api/v1/c/:campaign_slug` | GET | Public campaign share link |

### Secret Codes (Promo Codes)
| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/loyalty/secret-codes` | GET/POST | List/create secret codes |
| `/api/v1/loyalty/secret-codes/:id` | DELETE | Delete a code |
| `/api/v1/loyalty/secret-code/verify` | POST | Verify a code entry |
| `/api/v1/campaigns/:campaign_id/secret-codes` | GET/POST | Campaign-scoped codes |
| `/api/v1/campaigns/:campaign_id/redeem-code` | POST | Redeem a code against campaign |

### Rotation Config (Cross-Promotion) — RETIRED
The five `/api/v1/admin/rotation-*` endpoints were **RETIRED** (kanban t_8e9d3a52). They were
admin-guarded, but their only consumer (`loyalty_v2::issue_rotation_voucher`) was retired in
t_7a16bf0b, so nothing read `rotation_configs` / `rotation_group_members` (0 rows ever). All five
answer a bare 404 now.

### Admin
| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/admin/portfolio-sync` | POST | Cross-app portfolio sync |
| `/api/v1/admin/impersonate` | POST | Switch to another tenant |
| `/api/v1/admin/tenants` | GET | List all tenants |
| `/api/v1/admin/plans` | GET/POST | List/create plan tiers |
| `/api/v1/admin/plans/:id` | PUT/DELETE | Update/delete a plan tier |
| `/api/v1/admin/plans/:id/features` | PUT/POST | Update/set plan feature mapping (legacy alias) |
| `/api/v1/admin/tiers` | GET | List plan tiers (tier_handler) |
| `/api/v1/admin/tiers/:tier_id` | PUT | Update a tier |
| `/api/v1/admin/tiers/:tier_id/features` | GET | List features for a tier (tier_features) |
| `/api/v1/admin/tiers/:tier_id/features/:feature_key` | PUT | Enable/disable a feature for a tier (canonical tier_features CRUD) |
| `/api/v1/admin/credits/adjust` | POST | Adjust user credits |
| `/api/v1/admin/credits` | GET | View all tenant credits |

### Admin Impersonation

Admins can impersonate any portfolio company to manage their campaigns directly.

**How to use:**
1. Navigate to **Admin → Portfolio Co.** in the sidebar
2. Find the company you want to manage
3. Click the **👤 Login As** button in their row
4. Confirm the impersonation dialog

**What happens when you impersonate:**
- You immediately switch to the company's view — their dashboard, campaigns, loyalty programs, etc.
- A yellow ⚠️ banner appears at the top: *"Impersonating: [Company Name] | [Stop Impersonation]"*
- All API calls are authenticated as the portfolio company until you stop

**How to stop:**
- Click the **❌ Stop Impersonation** button in the yellow banner
- The page reloads and you return to your original admin account

**Important notes:**
- Impersonation tokens expire after **1 hour**
- Your original admin token is preserved in browser storage and restored on stop
- The banner persists across page navigation so you never lose track

| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/admin/impersonate` | POST | Start impersonating (`{ account_id }` → returns JWT with `impersonating` claim) |
| `/api/v1/admin/stop-impersonation` | POST | End impersonation, restore original identity |

### Spin / Prize Draw
| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/campaigns/:slug/spin` | POST | Spin the wheel |
| `/api/v1/campaigns/:slug/spin-status` | GET | Check spin availability |
| `/api/v1/campaigns/:slug/wins` | GET | List wins for campaign |
| `/api/v1/campaigns/:slug/wins/:win_id/redeem` | POST | Redeem a win |

### Public Embed / Widget
| Endpoint | Method | Description |
|---|---|---|
| `/api/v1/play/:id` | GET | Public campaign play view |
| `/api/v1/widget/:hash` | GET | Embeddable widget runtime (JavaScript; `?format=json` for JSON) |
| `/api/v1/campaigns/:slug/widget-snippet` | POST | Mint/return the campaign's embed snippet; the response carries the copy-paste `<script>` tag |
| `/api/v1/campaigns/:slug/widget-snippet` | DELETE | Stop serving the campaign's embed |
| `/api/v1/embed/campaign/all` | GET | Embed campaign list |
| `/api/v1/embed/:id` | GET | Embed view |

The **Widget Script** option returned by `GET /api/v1/embed/campaign/:slug` is emitted only when
the campaign has an active snippet (mint one with the POST above); before kanban t_e3a33d15 it was
emitted unconditionally and pointed at a URL that answered 404. Both options in that payload
(`embed_code`, `widget_snippet`) now carry ABSOLUTE urls, because they are pasted onto the
customer's own site.

A TENANT reaches both producers from its own detail views, not only from the operator console
(kanban t_bf1978d6): the console's **Campaigns** view — which a `company_admin` session does see; only
the *Operator Console* tab is admin-gated — has an **Embed** button on every campaign row (Direct
Link / Iframe Embed / Widget Script, with create + stop-serving controls), and the tenant IQS funnel
builder at `app.<domain>/iqs.html` has the **🔌 Widget** button in a funnel's Campaign Gate block,
which mints the snippet for the campaign that funnel gates.

## Webhook Events

IncentiveSwift fires webhooks for real-time event notifications. Configure via campaign `delivery_config.entry_webhook_url` or Marketing Boost per-campaign webhooks.

### Events

| Event | Trigger |
|---|---|
| `reward_redeemed` | Reward claimed by consumer |
| `purchase_verified` | PIN entered and verified |
| `entry_created` | New campaign entry submitted |
| `milestone_achieved` | Consumer hit a milestone |

> `voucher_issued` was REMOVED from the default event vocabulary (kanban t_30dfc98c): its only
> emitter was the retired anonymous survey-response mint, and the `vouchers` table it announced is
> dropped in the same pass.

### Marketing Boost

A per-campaign webhook that fires on high-value events. Configured via the `marketing-boost` endpoint. Supports auth header passthrough and event filtering.

**Example payload:**
```json
{
  "event": "reward_redeemed",
  "campaign_id": "uuid",
  "timestamp": "2026-07-20T00:00:00Z",
  "data": {
    "reward_id": "uuid",
    "contact_id": "uuid",
    "points_spent": 100
  }
}
```

## Auto-Expire

The anonymous `POST /api/v1/loyalty/expire-vouchers` cron arm was RETIRED (kanban t_5e244255), and
the `vouchers` table it swept was dropped (kanban t_30dfc98c); no scheduled voucher sweep runs
today.

## Reward Tiers Table (Example)

| Reward Name | Points Cost | Approval | Tags |
|---|---|---|---|
| Free Coffee Voucher | 100 | Auto | `free_coffee` |
| 25% Off Dining | 300 | Auto | `dining_discount` |
| VIP Service Credit ($100) | 1,000 | Admin | `vip_service` |
| Featured Spotlight (30 days) | 2,500 | Admin | `featured_spotlight` |

## B2B Credit Tiers (Example)

| Reward Name | Credits Cost | Approval | Tags |
|---|---|---|---|
| Featured Supplier Badge (30d) | 500 | Admin | `featured_supplier` |
| Newsletter Ad Placement | 1,500 | Admin | `newsletter_ad` |
| AI Lead Campaign (100 leads) | 3,000 | Admin | `lead_campaign` |
