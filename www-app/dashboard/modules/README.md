# Customer dashboard modules

`../index.html` is the shell: nav, session handling, theme, toasts, the shared transport helpers
(`apiCall`, `esc`, `_utcMs`, `localStamp`), the mount points, and `dashBoot()` — which is called by
one line at the foot of the page, after every module has parsed.

Everything else lives in one file per feature. Each module injects its own card markup into its
mount point at parse time and owns its screen, its state and its API calls. Classic scripts in page
order, deliberately: this page carries ~200 inline `onclick=` handlers that call functions by global
name, so an ES-module rewrite would change behaviour.

Deleting a module file and its one `<script src>` line in `../index.html` removes exactly that
feature, card and all, and nothing else — `dashBoot()` looks each loader up before calling it.

| Module | Screens it owns |
|---|---|
| `activity.js` | Your numbers, Your usage, Recent activity, first-steps checklist |
| `loyalty-summary.js` | Loyalty programme: status, programmes, rewards, plan requests, guardrails, status ladder, members |
| `account.js` | Your account, Profile picture, Your data (JSON + CSV export), Close my account |
| `workspaces.js` | Workspaces card and the top-bar switcher |
| `inbox.js` | Private inbox: domains + mail-provider key, DNS records, addresses, recent mail, search |
| `mcp.js` | MCP card: endpoint, token, tool list, client config |
| `compliance.js` | Do-not-mail list, CSV export, delivery-events webhook address |
| `branding.js` | Email branding: logo, colours, live preview |
| `page-badge.js` | Your public pages: the powered-by badge preview and its plan-gated switch |
| `api-keys.js` | API keys: list, create, reveal, regenerate, revoke, credential ledger |
| `plan-billing.js` | Plan & billing: limits, billing term, plan-request state, payment history, checkout return |
| `support.js` | Feedback button + modal, and the fleet feedback widget |
| `support-chat.js` | In-app CoreSwift support chat bubble (signed-in only; the desk id is resolved at runtime) |

## Two names in the task card have no screen in this file (measured, not assumed)

* `provider-keys.js` — provider credentials are NOT on the customer dashboard. They live in
  `www-app/integrations.html` (`GET|POST /api/v1/provider-keys`, `POST /api/v1/provider-keys/:provider/test`),
  which the task card keeps as an existing feature module, and in the archived admin SPA
  (`archive/index-legacy-admin-spa-440k.html`). No empty file was created: a module with no screen,
  no state and no API call is dead code.
* `team.js` — this dashboard has no team screen. `grep -c 'api/v1/team'` = 0; the only member
  vocabulary here is workspace role-awareness ("a member sees Switch + Add"), which belongs to
  `workspaces.js`. Nothing to split out.

The 11 modules above are the whole feature surface of `dashboard/index.html` as measured on
2026-12-02 (25 distinct `/api/` endpoints, 16 cards).
