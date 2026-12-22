/* IncentiveSwift admin console — module `ops`.
 *
 * Screens owned here: ops.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, html, plural, useEffect, useState, register } from '../core.js';

/* ===== SwiftOps Operator Console — generic admin-parity engine (injected) ===== */
const OPSAPI = API;

const OPS_PANELS = [
{
"id": "providerkeys",
"title": "1 \u00b7 Provider Keys (system integrations)",
"list": "/provider-keys",
"actions": [
{
"label": "Save provider key",
"method": "POST",
"path": "/provider-keys",
"fields": [
"provider",
"api_key",
"base_url"
],
"note": "A catalogue row carrying coming_soon: true is not connectable: no code path in IncentiveSwift reads a key for it, and this route refuses one with 400 (kanban t_289bc8b0)."
},
{
"label": "List supported providers",
"method": "GET",
"path": "/available-providers",
"note": "Rows with coming_soon: true have no reader in this app - they render as a non-interactive Coming Soon card on the tenant Integration Center."
},
{
"label": "Delete provider key",
"method": "DELETE",
"path": "/provider-keys/:provider",
"fields": [
"provider"
]
}
]
},
{
"id": "plans",
"title": "2 \u00b7 Plans & billing",
"list": "/admin/plans",
"actions": [
{
"label": "Create plan",
"method": "POST",
"path": "/admin/plans",
"json": true,
"fields": [
"json"
],
"hint": "{\"name\":\"Pro\",\"slug\":\"pro\",\"price_monthly\":49,\"features\":[]}"
},
{
"label": "Update plan",
"method": "PUT",
"path": "/admin/plans/:id",
"json": true,
"fields": [
"id",
"json"
]
},
{
"label": "Soft-delete plan",
"method": "DELETE",
"path": "/admin/plans/:id",
"fields": [
"id"
]
},
{
"label": "Set plan features",
"method": "PUT",
"path": "/admin/plans/:id/features",
"json": true,
"fields": [
"id",
"json"
],
"hint": "{\"features\":{}}"
},
{
"label": "Assign plan to account",
"method": "POST",
"path": "/admin/plans/assign",
"fields": [
"plan_id",
"account_id"
]
},
{
"label": "Plan domains",
"method": "GET",
"path": "/admin/plans/:id/domains",
"fields": [
"id"
]
}
]
},
{
"id": "flags",
"title": "3 \u00b7 Plan tiers & feature flags",
"list": "/admin/tiers",
"actions": [
{
"label": "Update tier",
"method": "PUT",
"path": "/admin/tiers/:tier_id",
"json": true,
"fields": [
"tier_id",
"json"
],
"hint": "{\"name\":\"Gold\",\"price_monthly\":99,\"max_campaigns\":10}"
},
{
"label": "Tier features",
"method": "GET",
"path": "/admin/tiers/:tier_id/features",
"fields": [
"tier_id"
]
},
{
"label": "Set one feature value",
"method": "PUT",
"path": "/admin/tiers/:tier_id/features/:feature_key",
"json": true,
"fields": [
"tier_id",
"feature_key",
"json"
],
"hint": "{\"enabled\":true}"
}
]
},
{
"id": "tenants",
"title": "4 \u00b7 Tenants",
"list": "/admin/tenants",
"bulk": "tenant-delete",
// kanban t_3f5aab99 — this panel is where the operator FINDS an account, so it also carries the
// impersonation picker (`ImpersonateAccounts`). Nothing else on this panel changes: the mass-delete
// table below is untouched, and both controls are rendered only for the panel that declares them.
"impersonate": "tenant",
"actions": [
{
"label": "Delete tenant",
"method": "DELETE",
"path": "/admin/tenants/:id",
"fields": [
"id"
]
},
{
"label": "Portfolio flag (reward delivery)",
"method": "PUT",
"path": "/admin/tenants/:id/portfolio",
"json": true,
"fields": [
"id",
"json"
],
"hint": "{\"is_portfolio\":true}  \u2014 true lets the account deliver Dining Advantage and RedeemVacations rewards; false refuses it"
},
{
"label": "Credits rate (read)",
"method": "GET",
"path": "/admin/tenants/:tenant_id/credits-rate",
"fields": [
"tenant_id"
]
},
{
"label": "Credits rate (write)",
"method": "PUT",
"path": "/admin/tenants/:tenant_id/credits-rate",
"json": true,
"fields": [
"tenant_id",
"json"
]
},
{
"label": "Purchase PIN",
"method": "GET",
"path": "/admin/tenants/:tenant_id/purchase-pin",
"fields": [
"tenant_id"
]
},
{
"label": "Adjust credits",
"method": "POST",
"path": "/admin/credits/adjust",
"fields": [
"account_id",
"amount",
"reason"
],
"numeric": [
"amount"
],
"hint": "account_id = the id of a row listed above; amount may be negative; reason is stored on the credit_transactions row"
}
]
},
{
"id": "domains",
"title": "5 \u00b7 Domains & custom hosts",
"list": "/admin/domains",
"actions": [
{
"label": "Add domain",
"method": "POST",
"path": "/admin/domains",
"json": true,
"fields": [
"json"
],
"hint": "{\"domain\":\"example.com\",\"tenant_id\":\"...\"}"
},
{
"label": "Verify domain",
"method": "POST",
"path": "/admin/domains/:id/verify",
"fields": [
"id"
]
},
{
"label": "Delete domain",
"method": "DELETE",
"path": "/admin/domains/:id",
"fields": [
"id"
]
}
]
},
{
"id": "catalog",
"title": "6 \u00b7 Industries & offers",
"list": "/admin/industries",
"actions": [
{
"label": "Add industry",
"method": "POST",
"path": "/admin/industries",
"json": true,
"fields": [
"json"
],
"hint": "{\"name\":\"Coffee shops\",\"slug\":\"coffee-shops\"}"
},
{
"label": "Update industry",
"method": "PUT",
"path": "/admin/industries/:id",
"json": true,
"fields": [
"id",
"json"
]
},
{
"label": "Delete industry",
"method": "DELETE",
"path": "/admin/industries/:id",
"fields": [
"id"
]
},
{
"label": "List offers",
"method": "GET",
"path": "/admin/offers"
},
{
"label": "Add offer",
"method": "POST",
"path": "/admin/offers",
"json": true,
"fields": [
"json"
]
},
{
"label": "Get offer",
"method": "GET",
"path": "/admin/offers/:id",
"fields": [
"id"
]
},
{
"label": "Update offer",
"method": "PUT",
"path": "/admin/offers/:id",
"json": true,
"fields": [
"id",
"json"
]
},
{
"label": "Delete offer",
"method": "DELETE",
"path": "/admin/offers/:id",
"fields": [
"id"
]
}
]
},
{
"id": "biz",
"title": "7 \u00b7 Businesses & pledges",
"list": "/admin/businesses",
"actions": [
{
"label": "Get business",
"method": "GET",
"path": "/admin/businesses/:business_id",
"fields": [
"business_id"
]
},
{
"label": "Rotate business API key",
"method": "POST",
"path": "/admin/businesses/:business_id/rotate-key",
"fields": [
"business_id"
]
},
{
"label": "List pledges",
"method": "GET",
"path": "/admin/pledges"
},
{
"label": "Review pledge",
"method": "POST",
"path": "/admin/pledges/:id/review",
"json": true,
"fields": [
"id",
"json"
]
}
]
},
{
"id": "ops",
"title": "8 \u00b7 Treasury, clearinghouse & site ops",
"list": "/admin/treasury/summary",
"actions": [
{
"label": "Treasury businesses",
"method": "GET",
"path": "/admin/treasury/businesses"
},
{
"label": "Treasury issuance log",
"method": "GET",
"path": "/admin/treasury/issuance-log"
},
{
"label": "Expire points now",
"method": "POST",
"path": "/admin/treasury/expire-points"
},
{
"label": "Portfolio sync (pull now)",
"method": "POST",
"path": "/admin/portfolio-sync"
},
{
"label": "All campaigns",
"method": "GET",
"path": "/admin/allcampaigns"
},
{
"label": "Site config (read)",
"method": "GET",
"path": "/admin/site"
},
{
"label": "Site config (write)",
"method": "PUT",
"path": "/admin/site",
"json": true,
"fields": [
"json"
]
},
{
"label": "Clearinghouse config (read)",
"method": "GET",
"path": "/admin/clearinghouse/config"
},
{
"label": "Clearinghouse config (write)",
"method": "PUT",
"path": "/admin/clearinghouse/config",
"json": true,
"fields": [
"json"
]
},
{
"label": "Clearinghouse caps (read)",
"method": "GET",
"path": "/admin/clearinghouse/caps"
},
{
"label": "Clearinghouse caps (write)",
"method": "PUT",
"path": "/admin/clearinghouse/caps",
"json": true,
"fields": [
"json"
]
},
{
"label": "Supplier config (list)",
"method": "GET",
"path": "/admin/clearinghouse/supplier-config"
},
{
"label": "Supplier config (update)",
"method": "PUT",
"path": "/admin/clearinghouse/supplier-config/:id",
"json": true,
"fields": [
"id",
"json"
]
},
{
"label": "Campaign surface (read)",
"method": "GET",
"path": "/admin/campaigns/:id/surface",
"fields": [
"id"
]
},
{
"label": "Campaign surface (write)",
"method": "PUT",
"path": "/admin/campaigns/:id/surface",
"json": true,
"fields": [
"id",
"json"
]
}
]
},
{
"id": "impersonate",
"title": "9 \u00b7 Support impersonation",
"actions": [
{
"label": "Impersonate user",
"method": "POST",
"path": "/admin/impersonate",
"json": true,
"fields": [
"json"
],
"hint": "{\"user_id\":\"...\"}"
},
{
"label": "Stop impersonation",
"method": "POST",
"path": "/admin/stop-impersonation"
}
]
},
{"id": "campaign-earning", "title": "10 · Campaign milestones & referrals", "actions": [{"label": "List milestones", "method": "GET", "path": "/campaigns/:slug/milestones", "fields": ["slug"]}, {"label": "Milestones achieved", "method": "GET", "path": "/campaigns/:slug/milestones/achieved", "fields": ["slug"]}, {"label": "Update milestone", "method": "PUT", "path": "/campaigns/:slug/milestones/:milestone_id", "json": true, "fields": ["slug", "milestone_id", "json"], "hint": "{\"name\":\"5 visits\",\"points\":50}"}, {"label": "Delete milestone", "method": "DELETE", "path": "/campaigns/:slug/milestones/:milestone_id", "fields": ["slug", "milestone_id"]}, {"label": "Referral stats", "method": "GET", "path": "/campaigns/:slug/referral-stats", "fields": ["slug"]}]}
,
{"id": "loyalty-secret-codes", "title": "11 · Loyalty secret codes", "list": "/loyalty/secret-codes", "actions": [{"label": "List loyalty secret codes", "method": "GET", "path": "/loyalty/secret-codes"}, {"label": "Set program secret code", "method": "PUT", "path": "/loyalty/programs/:id/secret-code", "json": true, "fields": ["id", "json"], "hint": "{\"secret_code\":\"SPRING25\",\"secret_code_points\":25}"}, {"label": "Subscribe account to a loyalty plan", "method": "POST", "path": "/loyalty/subscribe", "json": true, "fields": ["json"], "hint": "{\"plan_slug\":\"...\"}"}]}
,
{"id": "email-ops", "title": "12 · Email delivery & templates", "list": "/email-templates/merge-fields", "actions": [{"label": "Email settings (read)", "method": "GET", "path": "/admin/email-settings"}, {"label": "Email settings (save)", "method": "PUT", "path": "/admin/email-settings", "json": true, "fields": ["json"], "hint": "{\"provider\":\"smtp\",\"from_email\":\"you@example.com\"}"}, {"label": "Send test email", "method": "POST", "path": "/admin/email-settings/test"}, {"label": "Resend an entry", "method": "POST", "path": "/delivery/resend", "json": true, "fields": ["json"], "hint": "{\"entry_id\":\"...\"}"}]}
,
{"id": "iqs-campaign", "title": "13 · IQS funnels on a campaign", "actions": [{"label": "Campaign IQS questions", "method": "GET", "path": "/campaigns/:slug/iqs-questions", "fields": ["slug"]}, {"label": "Upload IQS asset", "method": "POST", "path": "/iqs/upload", "multipart": true, "fields": [], "note": "pick any file up to 10 MB \u2014 the returned url is what a file-type question stores"}]}
,
{"id": "surfaces-kiosk", "title": "14 · Surfaces (kiosk page: /tablet-demo.html)", "list": "/surfaces", "actions": [{"label": "Update surface", "method": "PUT", "path": "/surfaces/:id", "json": true, "fields": ["id", "json"]}, {"label": "Delete surface", "method": "DELETE", "path": "/surfaces/:id", "fields": ["id"]}]}
,
{"id": "loyalty-analytics", "title": "15 · Loyalty analytics & raffles", "actions": [{"label": "Program dashboard", "method": "GET", "path": "/loyalty/dashboard/admin/:id", "fields": ["id"], "hint": "id = program slug, e.g. rewards"}, {"label": "Member scans", "method": "GET", "path": "/loyalty/scans/member/:member_id", "fields": ["member_id"]}, {"label": "Redraw a raffle", "method": "POST", "path": "/raffles/:slug/redraw", "fields": ["slug"]}]}
,
{"id": "campaign-secret-codes", "title": "16 · Campaign secret codes (promo codes → campaign points)", "actions": [{"label": "List codes for a campaign", "method": "GET", "path": "/campaigns/:campaign_id/secret-codes", "fields": ["campaign_id"], "hint": "campaign_id = campaign UUID"}, {"label": "Create code", "method": "POST", "path": "/campaigns/:campaign_id/secret-codes", "json": true, "fields": ["campaign_id", "json"], "hint": "{\"code\":\"SPRING25\",\"points\":100,\"max_uses\":50,\"expires_at\":\"2030-01-01T00:00:00Z\"}  (omit expires_at for a code that never expires)"}, {"label": "Update code", "method": "PUT", "path": "/campaigns/:campaign_id/secret-codes/:code_id", "json": true, "fields": ["campaign_id", "code_id", "json"], "hint": "{\"is_active\":false}   expires_at is tri-state: omit the key = keep the date, \"2031-06-30T00:00:00Z\" = change it, null = clear it (code never expires) e.g. {\"expires_at\":null}"}, {"label": "Delete code", "method": "DELETE", "path": "/campaigns/:campaign_id/secret-codes/:code_id", "fields": ["campaign_id", "code_id"]}, {"label": "List redemptions", "method": "GET", "path": "/campaigns/:campaign_id/secret-codes/redemptions", "fields": ["campaign_id"]}, {"label": "Redeem code", "method": "POST", "path": "/campaigns/:campaign_id/redeem-code", "json": true, "fields": ["campaign_id", "json"], "hint": "{\"code\":\"SPRING25\",\"contact_id\":\"...\"}"}]}
,
{"id": "earn-channels", "title": "17 · Viral earn channels (click-through earn links)", "actions": [{"label": "List earn channels", "method": "GET", "path": "/campaigns/:slug/earn-channels", "fields": ["slug"], "hint": "slug = campaign slug"}, {"label": "Create earn channel", "method": "POST", "path": "/campaigns/:slug/earn-channels", "json": true, "fields": ["slug", "json"], "hint": "{\"channel_code\":\"IG2026\",\"label\":\"Instagram post\",\"points_per_click\":25,\"redirect_url\":\"\"}"}, {"label": "Update earn channel", "method": "PATCH", "path": "/campaigns/:slug/earn-channels/:channel_id", "json": true, "fields": ["slug", "channel_id", "json"], "hint": "{\"channel_code\":\"IG2026\",\"label\":\"Instagram post\",\"points_per_click\":50,\"redirect_url\":\"\"}"}, {"label": "Delete earn channel", "method": "DELETE", "path": "/campaigns/:slug/earn-channels/:channel_id", "fields": ["slug", "channel_id"]}, {"label": "Verify earn action", "method": "POST", "path": "/campaigns/:slug/earn/verify", "json": true, "fields": ["slug", "json"], "hint": "{\"channel_id\":\"...\",\"contact_id\":\"...\"}"}]},
{"id": "credits-all", "title": "18 · Credits (all accounts)", "list": "/admin/credits", "actions": [{"label": "Adjust one account's credits", "method": "POST", "path": "/admin/credits/adjust", "fields": ["account_id", "amount", "reason"], "numeric": ["amount"], "hint": "account_id = the id of a row listed above; amount may be negative; reason is stored on the credit_transactions row"}]},
{"id": "widget-embed", "title": "19 \u00b7 Widget embed snippets (popup widget)", "actions": [{"label": "Show / create widget snippet", "method": "POST", "path": "/campaigns/:slug/widget-snippet", "fields": ["slug"], "hint": "slug = campaign slug. Creates the embed snippet if the campaign has none and returns the copy-paste script tag, its widget_url, config_url and play_url. Paste the tag before the closing body tag on the customer site."}, {"label": "Disable widget snippet", "method": "DELETE", "path": "/campaigns/:slug/widget-snippet", "fields": ["slug"], "hint": "stops serving the embed for that campaign (deactivates the snippet; the public route then answers 404)"}]},
{"id": "test-entry-webhook", "title": "20 \u00b7 Test a campaign's entry webhook", "actions": [{"label": "Send a test entry.created payload", "method": "POST", "path": "/campaigns/test-webhook", "fields": ["campaign_id"], "hint": "campaign_id = a campaign UUID owned by YOUR account. The destination is that campaign's config.entry_webhook_url (set it in the campaign editor's Config (JSON) field, e.g. {\"entry_webhook_url\":\"https://hooks.example.com/x\"}); the caller cannot choose the URL. Loopback/private/link-local destinations are refused by the outbound-webhook security gate, and the reply carries the delivery status only."}]}
,
{"id": "quiz-questions", "title": "21 · Quiz questions (what the /play quiz player asks)", "actions": [{"label": "List a campaign's questions", "method": "GET", "path": "/campaigns/:slug/questions", "fields": ["slug"], "hint": "slug = the quiz campaign's slug. This is the AUTHORING view: each row carries correct_answer. The customer's page reads the public feed (/play/<campaign_id>/questions), which never does."}, {"label": "Create a question", "method": "POST", "path": "/campaigns/:slug/questions", "json": true, "fields": ["slug", "json"], "hint": "{\"question_key\":\"q1\",\"question_text\":\"Which planet is closest to the Sun?\",\"question_type\":\"single_choice\",\"sort_order\":1,\"correct_answer\":\"Mercury\",\"score_weight\":1,\"options\":[\"Mercury\",\"Venus\",\"Mars\"]} — options are the exact strings the player shows and posts back, and correct_answer must match one of them verbatim (the server compares case-insensitively). A quiz campaign with no questions still plays, but as the plain name/email form, with no score."}, {"label": "Update a question", "method": "PUT", "path": "/campaigns/:slug/questions/:question_id", "json": true, "fields": ["slug", "question_id", "json"], "hint": "{\"question_text\":\"…\",\"correct_answer\":\"Mercury\",\"score_weight\":2} — only the fields you send change."}, {"label": "Delete a question", "method": "DELETE", "path": "/campaigns/:slug/questions/:question_id", "fields": ["slug", "question_id"]}]}
,
{"id": "email-queue", "title": "22 · Email queue (dead letters)", "list": "/admin/email-queue"}
,
{"id": "tag-provisioning", "title": "23 · Tag provisioning (free accounts from FunnelSwift tags)", "list": "/admin/provisioning-config", "actions": [{"label": "Turn tag provisioning on / off and pick the entry plan", "method": "PUT", "path": "/admin/provisioning-config", "json": true, "fields": ["json"], "hint": "{\"enabled\":true,\"entry_plan_slug\":\"free\"}   — ON by default: the door ships open, so a FunnelSwift tag mints a free account immediately; set enabled=false to close it (the door then refuses with 403 and creates nothing). entry_plan_slug must be one of this app's own free, active plan tiers (the free_plans list is shown above)."}, {"label": "Read the settings", "method": "GET", "path": "/admin/provisioning-config"}]}
];

// kanban cron — a probe account is not a customer, and this list could not say so.
//
// Every sibling console (CoreSwift CRM, FunnelSwift, WorkflowSwift, ADASwift, missedcallrespondr)
// badges an owner address no customer can hold; this one listed the account with a bare email, so a
// fleet-minted probe workspace sat in the operator's list looking exactly like an unrecognised
// signup — measured live 2026-10-15: `CS Walk9 ...'s Workspace` / `probe-...@example.invalid` sat in
// CoreSwift's tenant list, and IncentiveSwift is the app whose `accounts` table is where self-serve
// AND probe signups land (see test-tenant-sweep.py).
//
// Two arms, the fleet-wide shape:
//   * the reserved TLDs (RFC 2606/6761: .invalid/.example/.test/.local, plus example.com/.net/.org);
//   * the fleet's own probe/tooling domains (`swiftsoftware.dev`, `sw.dev`, `local.<app>`,
//     `maxxspace.com` — the fleet's probe-inbox provider is the only thing that serves it).
// `swiftsoftware.com` is deliberately NOT listed: it is the operator's own real address.

const OpsAction = ({ act }) => {
  const [v, setV] = useState({});
  const [res, setRes] = useState(null);
  const [busy, setBusy] = useState(false);
  const go = async () => {
    setBusy(true); setRes(null);
    try {
      let path = act.path;
      (act.fields || []).forEach(f => { if (path.indexOf(':' + f) >= 0) path = path.replace(':' + f, encodeURIComponent((v[f] || '').trim())); });
      if (path.indexOf(':') >= 0) throw new Error('missing path parameter: ' + path);
      let body;
      if (act.multipart) {
        const f = v.upload;
        if (!f) throw new Error('Choose a file first');
        body = new FormData();
        body.append('file', f, f.name || 'upload');
      }
      else if (act.json) { body = JSON.parse((v.json || '{}').trim() || '{}'); }
      else if (act.method === 'GET' || act.method === 'DELETE') { body = undefined; }
      else {
        body = {};
        (act.fields || []).forEach(f => {
          if (path.indexOf(':' + f) >= 0) return;
          const s = (v[f] || '').trim();
          if (s === '') return;
          body[f] = (act.numeric || []).indexOf(f) >= 0 ? Number(s) : s;
        });
      }
      const r = act.method === 'GET' ? await OPSAPI.get(path)
        : act.multipart ? await OPSAPI.postForm(path, body)
        : act.method === 'POST' ? await OPSAPI.post(path, body || {})
        : act.method === 'PUT' ? await OPSAPI.put(path, body || {})
        : await OPSAPI.del(path);
      setRes({ ok: true, text: JSON.stringify(r, null, 1).slice(0, 3000) });
    } catch (e) { setRes({ ok: false, text: String((e && e.message) || e) }); }
    setBusy(false);
  };
  return html`<div class="ops-action border rounded-lg p-2 mb-2 bg-gray-50">
    <div class="flex flex-wrap gap-2 items-end">
      ${(act.fields || []).map(f => html`<label class="text-xs text-gray-600 flex flex-col">
        <span>${f}</span>
        <input class="border rounded px-2 py-1 text-sm ops-f-${f}" style=${f === 'json' ? 'min-width:420px;font-family:monospace' : ''}
          value=${v[f] || ''} onInput=${e => setV(s => Object.assign({}, s, { [f]: e.target.value }))} />
      </label>`)}
      ${act.multipart && html`<label class="text-xs text-gray-600 flex flex-col">
        <span>file</span>
        <input type="file" class="text-xs ops-f-file" onChange=${e => setV(s => Object.assign({}, s, { upload: (e.target.files || [])[0] || null }))} />
      </label>`}
      <button class="px-3 py-1 rounded bg-indigo-600 text-white text-sm disabled:opacity-50" disabled=${busy} onClick=${go}>
        ${busy ? '...' : (act.label || act.method)}</button>
      ${res && html`<span class="text-xs ${res.ok ? 'text-green-700' : 'text-red-600'}">${res.ok ? 'OK' : 'ERROR'}</span>`}
    </div>
    <div class="text-xs text-gray-500 mt-1"><code>${act.method} /api/v1${act.path}</code></div>
    ${act.note && html`<div class="text-xs text-amber-700 mt-1">${act.note}</div>`}
    ${res && html`<pre class="text-xs bg-white border rounded p-2 mt-1 overflow-auto" style="max-height:200px">${res.text}</pre>`}
  </div>`;
};


const OpsList = ({ path }) => {
  const [data, setData] = useState(null);
  const [err, setErr] = useState(null);
  const [busy, setBusy] = useState(false);
  const load = async () => {
    setBusy(true); setErr(null);
    try { setData(await OPSAPI.get(path)); } catch (e) { setErr(String((e && e.message) || e)); }
    setBusy(false);
  };
  useEffect(() => { load(); }, []);
  let rows = null;
  if (Array.isArray(data)) rows = data;
  else if (data && typeof data === 'object') {
    const k = Object.keys(data).find(kk => Array.isArray(data[kk]));
    if (k) rows = data[k];
  }
  // kanban t_eee3e79e — ARM A. A payload that COUNTS mail still inside a retry window must say so.
  // GET /admin/email-queue answers {counts, total, retrying, dead_letters, note, rows} and `rows`
  // (the first array-valued key, so the picker above still selects it) is the set the ticker has
  // GIVEN UP on. Table-only, the panel read as "nothing else is waiting" while 5-30 minute retries
  // were in flight (measured: payload retrying=1, panel showed the 18 retired rows and nothing
  // about it). This renders one summary line — and ONLY for a payload that carries the retry
  // shape, so every other panel using OpsList is byte-for-byte unaffected.
  const retry = (data && typeof data === 'object' && !Array.isArray(data)
    && typeof data.retrying === 'number'
    && data.counts && typeof data.counts === 'object' && !Array.isArray(data.counts)) ? data : null;
  let summary = null;
  if (retry) {
    const c = retry.counts || {};
    const byStatus = Object.keys(c).map(k => k + ' ' + c[k]).join(', ') || 'empty';
    summary = html`<div class="text-xs text-amber-800 bg-amber-50 border border-amber-200 rounded px-2 py-1 mb-1">
      <b>${retry.retrying}</b> message(s) in a retry window — still <code>pending</code>, waiting for
      their next attempt, so they are NOT dead letters and are not in the table below. Queue by
      status: ${byStatus}${retry.total != null ? html` (total ${retry.total})` : null}.</div>`;
  }
  let body;
  if (err) body = html`<div class="text-xs text-red-600">${err}</div>`;
  else if (!data) body = html`<div class="text-xs text-gray-400">loading...</div>`;
  else if (rows) {
    const cols = Array.from(rows.slice(0, 5).reduce((a, r) => { if (r && typeof r === 'object') Object.keys(r).forEach(k => a.add(k)); return a; }, new Set())).slice(0, 12);
    body = html`${summary}<div class="text-xs text-gray-500 mb-1">${rows.length} row(s)${retry ? ' — dead letters (failed / retired)' : ''}</div>
      <div class="overflow-auto" style="max-height:260px"><table class="ops-table text-xs w-full border-collapse">
        <thead><tr>${cols.map(c => html`<th class="text-left border-b px-2 py-1 bg-gray-100">${c}</th>`)}</tr></thead>
        <tbody>${rows.slice(0, 50).map(r => html`<tr>${cols.map(c => html`<td class="border-b px-2 py-1 align-top">${r && r[c] != null ? String(typeof r[c] === 'object' ? JSON.stringify(r[c]) : r[c]).slice(0, 80) : ''}</td>`)}</tr>`)}</tbody>
      </table></div>`;
  } else {
    body = html`${summary}<pre class="text-xs bg-white border rounded p-2 overflow-auto" style="max-height:200px">${JSON.stringify(data, null, 1).slice(0, 3000)}</pre>`;
  }
  return html`<div class="ops-list mb-2">
    <div class="flex items-center gap-2 mb-1">
      <code class="text-xs text-gray-500">GET /api/v1${path}</code>
      <button class="px-2 py-0.5 rounded border text-xs" disabled=${busy} onClick=${load}>${busy ? '...' : 'reload'}</button>
    </div>${body}</div>`;
};


const OpsPanel = ({ panel }) => {
  const [open, setOpen] = useState(false);
  return html`<div class="ops-panel bg-white border rounded-xl mb-3">
    <div class="flex items-center justify-between px-4 py-2 cursor-pointer" onClick=${() => setOpen(o => !o)}>
      <span class="font-semibold text-gray-800 text-sm">${panel.title}</span>
      <span class="text-xs text-gray-400">${plural((panel.actions || []).length,'control','controls')} ${open ? '\u2212' : '+'}</span>
    </div>
    ${open && html`<div class="px-4 pb-3 border-t pt-3">
      ${panel.list && !panel.bulk && html`<${OpsList} path=${panel.list} />`}
      ${panel.bulk === 'tenant-delete' && html`<${BulkTenantDelete} />`}
      ${panel.impersonate === 'tenant' && html`<${ImpersonateAccounts} />`}
      ${(panel.actions || []).map(a => html`<${OpsAction} act=${a} />`)}
    </div>`}
  </div>`;
};


const OpsConsole = () => {
  return html`<div class="ops-console space-y-1" data-ops="console">
    <h1 class="text-xl font-bold text-gray-800">Operator Console</h1>
    <p class="text-xs text-gray-500 mb-2">Direct operator controls for admin endpoints that had no UI. Every control calls the existing API with your session token.</p>
    ${OPS_PANELS.map(p => html`<${OpsPanel} panel=${p} />`)}
  </div>`;
};

// ---- IMPERSONATION SESSION: the way out (kanban t_abecd334) --------------------------------------
// POST /api/v1/admin/impersonate hands this console a token minted FOR THE IMPERSONATED ACCOUNT:
// its `role` is the TARGET's own role and the JWT carries the operator's id in the `impersonating`
// claim. The way OUT is POST /api/v1/admin/stop-impersonation, and the caller that needs it is
// exactly that token — the operator gate refuses every /api/v1/admin/* path to it, with ONE
// documented exception for this route, keyed on the claim (security::auth::admin_surface_denied_for).
// So Stop has to present the IMPERSONATION token, not this console's own session token: sending the
// operator's token would prove nothing about the session that exists.
// The keys this session lives under are declared ONCE, above the API block (kanban t_e687199c), so
// the logout and this section can never hold two different lists.

register({
  nav: [
  {
    "order": 0,
    "id": "ops",
    "label": "Operator Console",
    "icon": "\ud83d\udee0",
    "adminOnly": true
  }
],
  views: { 'ops': OpsConsole },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "ops": { title: "Operator Console", desc: "Platform-operator tools for running the service across accounts (operators only).", actions: ["Review platform status", "Open an account"] , guideHref: '/admin-guide.html#ops' }
});

/* Used by another module in the console (one feature per file, explicit contract). */
export { OPSAPI };
