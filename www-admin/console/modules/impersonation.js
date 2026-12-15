/* IncentiveSwift admin console — module `impersonation`.
 *
 * Screens owned here: (none — reached from Portfolio).
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, IMPERSONATION_KEYS, S, html, renderApp, useEffect, useState, register } from '../core.js';
import { OPSAPI } from './ops.js';
import { Plans } from './plans.js';

const RESERVED_OWNER_RE = /@(?:[^@]*\.)?(?:invalid|example|test|local)$|@(?:[^@]*\.)?example\.(?:com|net|org)$/i;

const FLEET_PROBE_OWNER_RE = /@(?:[^@]*\.)?(?:swiftsoftware\.(?:dev|local)|sw\.dev|maxxspace\.com)$|@local\.(?:funnelswift|coreswift|adaswift|incentiveswift|workflowswift|missedcallrespondr|multidirectory)$/i;

function isProbeOwner(addr) {
  const a = String(addr || '');
  return RESERVED_OWNER_RE.test(a) || FLEET_PROBE_OWNER_RE.test(a);
}
// The AUTHORITATIVE arm (kanban t_c13803ad): `accounts.probe_harness` is written at signup by the
// door that minted the account, so a non-empty value names a harness even when the owner address
// looks ordinary. Before this the list could only GUESS from the address, so a harness that signed
// up with an ordinary-looking address rendered as an ordinary customer. The address arms stay as a
// FALLBACK for accounts minted before the column existed — the column simply outranks them.

const probeHarnessOf = (row) => String((row && row.probe_harness) || '').trim();

const probeBadgeAddr = () => html` <span class="badge badge-yellow" title="a reserved or fleet-probe address — a probe, not a customer">probe</span>`;

const probeBadge = probeBadgeAddr;

function probeBadgeFor(row, addr) {
  const harness = probeHarnessOf(row);
  if (harness) return html` <span class="badge badge-yellow" title=${`minted by the "${harness}" test harness — a probe, not a customer`}>probe</span>`;
  return isProbeOwner(addr) ? probeBadgeAddr() : '';
}

// kanban t_9f3d85dc — MASS TENANT CLEANUP.
//
// The Tenants panel listed the accounts but offered no way to act on more than one at a time:
// no select-all, no delete-selected control, and no confirmation step, so removing a batch of
// test tenants meant one 500-ing request per row. This renders ONLY for the panel that declares
// `bulk: "tenant-delete"` (see OpsPanel), so every other panel is byte-for-byte unaffected.
//
// It is the ONLY caller of POST /api/v1/admin/tenants/bulk-delete, which retires each id with the
// same one-transaction path the single-id DELETE uses — including the tenant's child rows, which
// is what the old endpoint failed to do.

const BulkTenantDelete = () => {
  const [rows, setRows] = useState(null);
  const [err, setErr] = useState(null);
  const [sel, setSel] = useState([]);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [result, setResult] = useState(null);
  // The plan picker's vocabulary and its last write (2026-10-19). It reads the SAME catalogue the
  // Plans tab edits (GET /admin/plans), so a plan created there shows up here at the next load and
  // nothing is hard-coded.
  const [plans, setPlans] = useState([]);
  const [assignMsg, setAssignMsg] = useState(null);
  // Plan lifecycle feedback (2026-10-22).
  const [planMsg, setPlanMsg] = useState(null);
  // Show the workspaces the API holds back from this list (cron 2026-10-25). `GET /admin/tenants`
  // hides every row whose `accounts.probe_harness` tag is set — the attribution a test harness writes
  // at signup — and offers `?include_probe=1` to see them. Until now no caller sent it, so those rows
  // were unreachable from this screen: the [probe] badge and "Select probes (n)" could only ever
  // count what the ADDRESS heuristic found on a row the list was willing to show. Measured live
  // 2026-10-25: the same gap on FunnelSwift hid a harness-minted workspace completely.
  const [showProbes, setShowProbes] = useState(false);
  // Portfolio companies are held back by the API unless asked for (David, 2026-11-20): this panel is
  // the CUSTOMER list, and the owner's own businesses have their own screen with an Open button. The
  // toggle asks for them back; every one then carries the "Protected" badge it always had.
  const [showPortfolio, setShowPortfolio] = useState(false);
  const [portfolioHidden, setPortfolioHidden] = useState(0);
  // "only never signed in" (2026-10-27): the column answered the question but could not be asked.
  // It FILTERS WHAT IS DRAWN only — the delete path still acts on the ticked ids, so a filter can
  // never widen a destructive action.
  const [onlyNever, setOnlyNever] = useState(false);

  const load = async () => {
    setErr(null);
    try {
      const qs = [];
      if (showProbes) qs.push('include_probe=1');
      if (showPortfolio) qs.push('include_portfolio=1');
      const d = await OPSAPI.get('/admin/tenants' + (qs.length ? '?' + qs.join('&') : ''));
      setRows((d && d.tenants) || []);
      setPortfolioHidden((d && d.portfolio_hidden) || 0);
    } catch (e) { setRows([]); setErr(String((e && e.message) || e)); }
    try { const p = await OPSAPI.get('/admin/plans'); setPlans((p && p.plans) || []); }
    catch (e) { setPlans([]); }
  };
  useEffect(() => { load(); }, [showProbes, showPortfolio]);

  const list = rows || [];
  // A NULL last_login_at is "nothing recorded", and that is exactly what an operator hunts for after
  // a credentials mail goes out: workspace created, person never seen again.
  const neverSignedIn = (r) => !r.last_login_at;
  const neverCount = list.filter(neverSignedIn).length;
  const shown = onlyNever ? list.filter(neverSignedIn) : list;
  const allSelected = shown.length > 0 && shown.every((r) => sel.indexOf(r.id) >= 0);
  const toggle = (id) => setSel((s) => (s.indexOf(id) >= 0 ? s.filter((x) => x !== id) : s.concat([id])));
  const toggleAll = () => setSel(allSelected ? [] : shown.map((r) => r.id));
  const chosen = list.filter((r) => sel.indexOf(r.id) >= 0);
  // One click selects exactly the probe rows (cron 2026-10-18). Same two arms the badge above uses —
  // the recorded harness OR a reserved/fleet-probe owner address — so the number on the button, the
  // rows it ticks and the [probe] marks on screen cannot disagree. Without this a sweep meant ticking
  // rows by eye, which is how a test-account sweep under-counts. Rows the API protects (portfolio
  // companies, the workspace you are signed in as) are still refused PER ROW by bulk-delete and the
  // reason comes back in the result line, so they are not filtered out here — the operator sees them.
  // LIVE MONITORS ARE NOT CLEANUP CANDIDATES (cron 2026-10-19). The tenancy-canary fixtures
  // (`Tenancy Canary A/B`, `probe-canary-*@swiftsoftware.dev`) are seeded and re-checked by a cron
  // monitor in every app; deleting one only makes the monitor re-seed it. They match the probe
  // predicates above, so the one-click sweep used to tick live infrastructure next to the
  // disposable rows — measured live: the button read "Select probes (6)" when 4 rows were test
  // residue and 2 were the monitors. They keep their [probe] badge and stay in the table; they are
  // simply not offered for mass deletion, and the panel says how many were held back.
  const isMonitorRow = (r) => /^tenancy canary/i.test(String((r && r.name) || ''))
    || /^probe-canary/i.test(String((r && r.email) || ''));
  const monitorRows = list.filter(isMonitorRow);
  const probeRows = list.filter((r) => !isMonitorRow(r) && (!!probeHarnessOf(r) || isProbeOwner(r.email)));

  const run = async () => {
    setConfirming(false);
    setBusy(true);
    setResult(null);
    try {
      const r = await OPSAPI.post('/admin/tenants/bulk-delete', { ids: sel });
      setResult({ ok: true, body: r });
      setSel([]);
      await load();
    } catch (e) {
      setResult({ ok: false, body: { error: String((e && e.message) || e) } });
    }
    setBusy(false);
  };

  // ── CREDENTIALS THAT NEVER ARRIVED (cron 2026-11-05) ──
  // `accounts.password_undelivered` is set by the signup door when it mints a first password and the
  // mail carrying it does not go out (provider refused, or the address is reserved so the sender
  // withholds it). No screen said so and no control could clear it, so a customer who never got that
  // mail read as "cannot sign in, nothing to do from here" while the operator's only remedies were
  // deleting the account (losing its campaigns, leads and credits) or editing the hash in SQL.
  // The badge names the state on the row; this mints a NEW password, mails it through the same
  // credentials template the signup door uses, and shows the value when nothing could be sent so the
  // operator can hand it over.
  const resendCredentials = async (row) => {
    const who = row.name || row.email || row.id;
    // ONE sign-up pattern (David's rule, 2026-12-14): this mints a SINGLE-USE set-password link,
    // never a password — the mail carries the link, and when no mail can leave the operator gets
    // the link to hand over (it works once and expires).
    if (!confirm('Send a single-use "set your password" link to "' + who + '" at ' + (row.email || 'them') + '?')) return;
    setBusy(true);
    setResult(null);
    try {
      const r = await OPSAPI.post('/admin/tenants/' + encodeURIComponent(row.id) + '/resend-credentials', {});
      setResult({ ok: true, body: r.claim_link
        ? Object.assign({}, r, { note: 'No email could be sent, so hand this single-use link to the customer: ' + r.claim_link })
        : Object.assign({}, r, { note: 'Password-set link emailed to ' + (row.email || 'the customer') + '.' }) });
      await load();
    } catch (e) {
      setResult({ ok: false, body: { error: String((e && e.message) || e) } });
    }
    setBusy(false);
  };
  // ── THE PLAN CELL (2026-10-19) ──
  // It was a static `plan_name` string: the operator could SEE that a workspace was on "No Plan"
  // and had no way to put it on one from this screen. `POST /api/v1/admin/plans/assign` has existed
  // the whole time (plans_handler::admin_assign_plan) and its only caller was the raw API explorer
  // in the Operator Console — a backend route with no UI. The select below is that missing half.
  //
  // It writes the CATALOGUE id (`catalog_plan_id`), not `plan_id`: `GET /admin/tenants` publishes
  // the account's TIER id in `plan_id`, and the two id spaces are NOT interchangeable (measured:
  // enterprise tier 0979d19e… vs catalogue f0bbc994…). The assign handler maps plans->plan_tiers by
  // slug, so handing it a tier id would 404 "Plan not found" on every row but free.
  const assignPlan = async (row, planId) => {
    if (!planId) return;
    const p = (plans || []).find(x => x.id === planId);
    const label = p ? p.name : 'that plan';
    if (!confirm('Put "' + (row.name || row.email || row.id) + '" on ' + label + '?')) return;
    setAssignMsg({ ok: true, text: 'Assigning ' + label + '\u2026' });
    try {
      const r = await OPSAPI.post('/admin/plans/assign', { account_id: row.id, plan_id: planId, billing_cycle: 'monthly' });
      const who = row.name || row.email || row.id;
      let text = 'Assigned ' + label + ' to ' + who;
      // The notice is honest now (kanban t_f78ef6dd): when the plan-change mail was WITHHELD, the
      // line must NOT say "emailed" — it says the customer was NOT told, and why.
      if (r && r.notified === false && r.notify_reason === 'withheld') {
        text += ' - the customer was NOT emailed: ' + (r.notify_detail || 'the notice was withheld');
      }
      setAssignMsg({ ok: true, text: text });
    } catch (e) {
      setAssignMsg({ ok: false, text: 'Not assigned: ' + String((e && e.message) || e) });
    }
    await load();
  };
  // PLAN LIFECYCLE (2026-10-22). `DELETE /admin/plans/:id` is a SOFT retire (is_active = false), and
  // until now nothing in this panel could reverse it: the only control was the raw JSON box further
  // up this console — a backend capability with no usable UI. `GET /admin/plans` now returns retired
  // rows too (plans_handler::list_plans), so the strip below can show them and put them back on
  // sale. The assign picker keeps offering only plans that are on sale.
  const togglePlanActive = async (p) => {
    const next = !(p.is_active !== false);
    const label = p.name || 'this plan';
    if (!confirm(next
      ? 'Put "' + label + '" back on sale? Customers will see it on the pricing page again.'
      : 'Retire "' + label + '"? Customers will no longer see it on the pricing page, and it cannot be assigned until you put it back.')) return;
    setPlanMsg({ ok: true, text: (next ? 'Re-activating ' : 'Retiring ') + label + '\u2026' });
    try {
      await OPSAPI.put('/admin/plans/' + p.id, { is_active: next });
      setPlanMsg({ ok: true, text: label + (next ? ' is back on sale' : ' is retired') });
    } catch (e) {
      setPlanMsg({ ok: false, text: 'Not changed: ' + String((e && e.message) || e) });
    }
    await load();
  };
  const planCell = (r) => html`<select class="input plan-pick" data-tenant-plan=${r.id || ''}
      style="min-width:130px;font-size:11px" title="This account's plan. Changing it assigns the plan — the customer's limits and mail follow."
      value=${r.catalog_plan_id || ''}
      onChange=${e => assignPlan(r, e.target.value)}>
      ${!r.catalog_plan_id ? html`<option value="" disabled selected>\u2014 no plan \u00b7 ${r.plan_effective_name || 'Free'} limits</option>` : ''}
      ${(plans || []).filter(p => p.is_active !== false || p.id === r.catalog_plan_id)
        .map(p => html`<option value=${p.id}>${p.name}</option>`)}
    </select>`;
  // What the workspace is actually charged (2026-10-19). `GET /admin/tenants` has published
  // `price_monthly` (cast to float8 in SQL, so it is a number and not the silent NULL a bare
  // NUMERIC decode produces) since the plan picker shipped, and the table threw it away — so a
  // paying workspace and a free one read identically on the screen where plans are assigned.
  const billingCell = (r) => {
    if (!r.catalog_plan_id) return html`<span class="text-gray-400">—</span>`;
    const n = (r.price_monthly == null) ? 0 : Number(r.price_monthly);
    if (isNaN(n)) return html`<span class="text-gray-500">—</span>`;
    if (n === 0) return html`<span class="text-xs px-1 rounded bg-green-100 text-green-700">free</span>`;
    return html`<span style="font-family:monospace">$${n.toFixed(2)}<span class="text-xs text-gray-500">/mo</span></span>`;
  };

  return html`<div class="ops-action border rounded-lg p-2 mb-2 bg-gray-50">
    <div class="flex flex-wrap items-center gap-2 mb-2">
      <span class="text-xs font-semibold text-gray-700">Mass delete (select-all)</span>
      <button class="px-2 py-0.5 rounded border text-xs" disabled=${busy} onClick=${load}>reload</button>
      <label class="inline-flex items-center gap-1 text-xs text-gray-600" data-tenants="show-probes-label"
        title="Probe accounts a test harness minted. Hidden by default because they are not customers; ticking this lists them so Select probes can reach them.">
        <input type="checkbox" data-tenants="show-probes" checked=${showProbes}
          onChange=${(e) => { setSel([]); setShowProbes(!!e.target.checked); }} /> show probe accounts</label>
      <label class="inline-flex items-center gap-1 text-xs text-gray-600" data-tenants="show-portfolio-label"
        title="Your own businesses, mirrored from the portfolio. They are not customers and are held out of this list by default — they have their own Portfolio screen, with an Open button. Ticking this lists them so you can see the whole platform in one table.">
        <input type="checkbox" data-tenants="show-portfolio" checked=${showPortfolio}
          onChange=${(e) => { setSel([]); setShowPortfolio(!!e.target.checked); }} /> include portfolio companies${!showPortfolio && portfolioHidden > 0 ? html` (${portfolioHidden} hidden)` : ''}</label>
      <label class="inline-flex items-center gap-1 text-xs text-gray-600" data-tenants="only-never-label"
        title="Only the accounts where no sign-in has ever been recorded. Recording began 27 Oct 2026, so an older account can appear here even if its owner signed in before that date. This filters the table only; it never ticks a row for deletion.">
        <input type="checkbox" data-tenants="only-never" checked=${onlyNever}
          onChange=${(e) => setOnlyNever(!!e.target.checked)} /> only never signed in (${neverCount})</label>
      <button class="px-2 py-0.5 rounded border text-xs" data-tenants="select-probes"
        disabled=${busy || probeRows.length === 0} onClick=${() => setSel(probeRows.map((r) => r.id))}>
        Select probes (${probeRows.length})</button>
      ${monitorRows.length > 0 && html`<span class="text-xs text-gray-500" data-monitors-excluded=${monitorRows.length}
        title="live tenancy-canary fixtures that a cron monitor seeds and checks — they stay in the list and are never mass-deleted">${monitorRows.length} live monitor(s) excluded</span>`}
      <button class="px-3 py-1 rounded text-sm ${sel.length ? 'btn-red' : 'bg-gray-200 text-gray-500'}"
        disabled=${busy || sel.length === 0} onClick=${() => setConfirming(true)}>
        Delete selected (${sel.length})</button>
      ${result && html`<span class="text-xs ${result.ok ? 'text-green-700' : 'text-red-600'}">${result.ok ? 'done' : 'ERROR'}</span>`}
    </div>
    ${assignMsg && html`<div class="text-xs ${assignMsg.ok ? 'text-green-700' : 'text-red-600'}" data-plan-assign-msg>${assignMsg.text}</div>`}
    ${planMsg && html`<div class="text-xs ${planMsg.ok ? 'text-green-700' : 'text-red-600'}" data-plan-lifecycle-msg>${planMsg.text}</div>`}
    ${(plans && plans.length > 0) && html`<div class="flex flex-wrap items-center gap-2 mb-2" data-plan-catalogue>
      <span class="text-xs font-semibold text-gray-700">Plans</span>
      ${plans.map((p) => html`<span class="inline-flex items-center gap-1 border rounded px-1 py-0.5 text-xs" data-plan-row=${p.id}>
        <span>${p.name}</span>
        <span class="text-gray-500">$${Number(p.price_monthly || 0).toFixed(0)}/mo</span>
        <span class="px-1 rounded ${p.is_active !== false ? 'bg-green-100 text-green-700' : 'bg-red-100 text-red-700'}" data-plan-state=${p.is_active !== false ? 'active' : 'retired'}>${p.is_active !== false ? 'on sale' : 'retired'}</span>
        <button class="px-1 rounded border" disabled=${busy} data-plan-toggle=${p.id} onClick=${() => togglePlanActive(p)}>${p.is_active !== false ? 'Retire' : 'Re-activate'}</button>
      </span>`)}
    </div>`}
    ${err ? html`<div class="text-xs text-red-600">${err}</div>`
      : !rows ? html`<div class="text-xs text-gray-400">loading...</div>`
      : html`<div class="overflow-auto" style="max-height:260px">
        <table class="ops-table text-xs w-full border-collapse">
          <thead><tr>
            <th class="text-left border-b px-2 py-1 bg-gray-100" style="width:34px">
              <input type="checkbox" id="tenant-select-all" checked=${allSelected} onChange=${toggleAll} /></th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">name</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">email</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">plan</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">billing</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">users</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100" title="From the account's last successful sign-in. This app only started recording sign-ins on 27 Oct 2026, so 'not recorded' means nothing is on file - not that the person never signed in.">last signed in</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">id</th>
          </tr></thead>
          <tbody>${shown.map((r) => html`<tr>
            <td class="border-b px-2 py-1"><input type="checkbox" class="tenant-row" data-tenant-id=${r.id}
              disabled=${!!r.protected} title=${r.protected ? 'Protected - ' + (r.protected_reason || '') : ''}
              checked=${sel.indexOf(r.id) >= 0} onChange=${() => toggle(r.id)} /></td>
            <td class="border-b px-2 py-1">${r.name || ''}${r.protected ? html`<span class="px-1 ml-1 rounded bg-yellow-100 text-yellow-800" style="font-size:10px" data-protected=${r.id}
              title="One of your own businesses, mirrored from the portfolio. It cannot be deleted, so its checkbox is disabled.">Protected</span>` : ''}</td>
            <td class="border-b px-2 py-1">${r.email || ''}${probeBadgeFor(r, r.email)}${r.credentials_undelivered ? html`<button class="px-1 ml-1 rounded border border-red-300 bg-red-50 text-red-700" style="font-size:10px"
              data-credentials-undelivered=${r.id} disabled=${busy}
              title="The first password was minted but the email carrying it never went out, so nobody has ever read this customer's password. This mints a new one and emails it."
              onClick=${() => resendCredentials(r)}>no password delivered — issue one</button>` : ''}</td>
            <td class="border-b px-2 py-1">${planCell(r)}</td>
            <td class="border-b px-2 py-1" data-tenant-billing=${r.id || ''}>${billingCell(r)}</td>
            <td class="border-b px-2 py-1">${r.user_count == null ? '' : r.user_count}</td>
            <td class="border-b px-2 py-1" data-tenant-last-login=${r.id || ''}
              title=${r.last_login_at ? new Date(r.last_login_at).toLocaleString() : 'No sign-in recorded since this column began (27 Oct 2026). Sign-ins before then were not tracked, so this is "nothing recorded", not proof that nobody has signed in.'}>${r.last_login_at ? new Date(r.last_login_at).toLocaleString() : 'not recorded'}</td>
            <td class="border-b px-2 py-1" style="font-family:monospace">${r.id}</td>
          </tr>`)}</tbody>
        </table></div>
        <div class="text-xs text-gray-500 mt-1">${shown.length} of ${list.length} account(s) shown${onlyNever ? ' (no sign-in recorded)' : ''} — tick the rows (or the header box for all), then press Delete selected.</div>`}
    ${result && html`<pre class="text-xs bg-white border rounded p-2 mt-1 overflow-auto" style="max-height:180px">${JSON.stringify(result.body, null, 1)}</pre>`}
    ${confirming && html`<div class="modal">
      <div class="modal-content">
        <h3 class="font-bold mb-2">Delete ${sel.length} tenant(s)?</h3>
        <p class="text-sm text-gray-600 mb-2">This removes the account and everything it owns — campaigns,
          entries, loyalty programs, contacts, keys and saved credentials. It cannot be undone.</p>
        <div class="text-xs mb-3" style="font-family:monospace;max-height:160px;overflow:auto">
          ${chosen.map((r) => html`<div>${r.name || r.email} — ${r.email}${(probeHarnessOf(r) || isProbeOwner(r.email)) ? ' [probe]' : ''} — ${r.id}</div>`)}</div>
        <div class="flex gap-2">
          <button class="btn btn-red btn-sm" disabled=${busy} onClick=${run}>Delete ${sel.length} tenant(s)</button>
          <button class="btn btn-outline btn-sm" onClick=${() => setConfirming(false)}>Cancel</button>
        </div>
      </div>
    </div>`}
  </div>`;
};


function impersonationSession() {
  try {
    const token = sessionStorage.getItem('impersonate_token');
    if (!token) return null;
    let company = {};
    try { company = JSON.parse(sessionStorage.getItem('impersonate_company') || '{}') || {}; } catch (e) { company = {}; }
    return { token: token, company: company || {} };
  } catch (e) { return null; }
}

function endImpersonation() {
  const s = impersonationSession();
  if (!s) return;
  const done = () => {
    IMPERSONATION_KEYS.forEach(k => { try { sessionStorage.removeItem(k); } catch (e) {} });
    renderApp();
  };
  fetch(window.location.origin + '/api/v1/admin/stop-impersonation', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + s.token },
    body: '{}',
  }).then(done, done);   // the token is discarded either way — the session ends locally regardless
}

window._endImpersonation = endImpersonation;

function impersonationBanner() {
  const s = impersonationSession();
  if (!s) return '';
  const c = s.company || {};
  const name = c.name || c.email || c.account_id || 'this account';
  return html`<div id="imp-banner" class="card" data-impersonation="active"
    style="display:flex;align-items:center;justify-content:space-between;gap:12px;border-left:4px solid #d97706;background:#fffbeb">
    <span style="font-size:13px;font-weight:600;color:#92400e">\u26A0\uFE0F Viewing as <span id="imp-name">${name}</span> \u2014 you are impersonating this account</span>
    <button id="imp-stop" class="btn btn-sm btn-red" onClick=${() => window._endImpersonation()}>Stop impersonating</button>
  </div>`;
}

// ---- CHOOSING THE ACCOUNT TO IMPERSONATE (kanban t_3f5aab99) -------------------------------------
// `POST /api/v1/admin/impersonate` has always accepted ANY account id and mints a token carrying THAT
// account's own role — but the console's only Impersonate control sat on the Portfolio screen and
// posted the ROW's own account_id. `GET /portfolio-companies` is scoped `WHERE account_id = <caller>`,
// so every row it can render belongs to the operator: the button could only ever start a session as
// the operator themselves (role stayed `admin`), and a support session for a real tenant was
// unreachable from the console. This picker is the missing half — the operator CHOOSES the account.
// It reads the account list from `GET /api/v1/admin/tenants` (the same read the Tenants panel and the
// Provisioning screen already make) and stores the token under the same two sessionStorage keys the
// banner and the Stop control (t_abecd334) read, so the way out is unchanged.

async function startImpersonation(target) {
  const id = (target && (target.id || target.account_id)) || '';
  if (!id) return null;
  const label = (target && (target.name || target.email)) || id;
  if (!confirm('Impersonate ' + label + '?')) return null;
  const r = await API.post('/admin/impersonate', { account_id: id });
  try {
    sessionStorage.setItem('impersonate_token', r.token);
    sessionStorage.setItem('impersonate_company', JSON.stringify({
      id: id, account_id: id,
      name: (target && target.name) || '', email: (target && target.email) || '',
      role: ((r && r.impersonating) || {}).role || '',
    }));
  } catch (e) {}
  renderApp();
  try { window.open('https://incentiveswift.com', '_blank'); } catch (e) {}
  return r;
}

// The picker. Used by BOTH Impersonate entry points — the Portfolio screen's header button and the
// Tenants panel of the Operator Console — so there is exactly one account list and one call shape.
// The operator's OWN account is listed but cannot be picked: a session as yourself is not a support
// session (the token's role stays `admin`, which is what made the old button misleading).

const ImpersonateAccounts = () => {
  const [rows, setRows] = useState(null);
  const [err, setErr] = useState(null);
  const [q, setQ] = useState('');
  const [busy, setBusy] = useState('');
  const [msg, setMsg] = useState(null);
  const load = async () => {
    setErr(null);
    // The picker lists ACCOUNTS, so it asks for the portfolio companies back (David, 2026-11-20):
    // they are real accounts a support session may need to reach, and they are worth a badge here
    // for the same reason as on the Tenants list — they are not customers.
    try { const d = await API.get('/admin/tenants?include_portfolio=1'); setRows((d && d.tenants) || []); }
    catch (e) { setRows([]); setErr(String((e && e.message) || e)); }
  };
  useEffect(() => { load(); }, []);
  const list = rows || [];
  const meId = (S.me && S.me.id) || '';
  const needle = (q || '').trim().toLowerCase();
  const shown = needle
    ? list.filter(r => ((r.name || '') + ' ' + (r.email || '') + ' ' + (r.id || '')).toLowerCase().includes(needle))
    : list;
  const go = async (r) => {
    setBusy(r.id); setMsg(null);
    try { await startImpersonation(r); setMsg({ ok: true, text: 'Session started as ' + ((r.name || r.email) || r.id) }); }
    catch (e) { setMsg({ ok: false, text: 'Impersonation failed: ' + ((e && e.message) || e) }); }
    setBusy('');
  };
  return html`<div class="ops-action border rounded-lg p-2 mb-2 bg-gray-50" data-impersonate-picker="1">
    <div class="flex flex-wrap items-center gap-2 mb-2">
      <span class="text-xs font-semibold text-gray-700">Impersonate an account (support session)</span>
      <input id="imp-picker-search" class="border rounded px-2 py-1 text-sm" style="width:280px"
        placeholder="Search name, email or id..." value=${q} onInput=${e => setQ(e.target.value)} />
      <button class="px-2 py-0.5 rounded border text-xs" disabled=${!!busy} onClick=${load}>reload</button>
      ${msg && html`<span class="text-xs ${msg.ok ? 'text-green-700' : 'text-red-600'}">${msg.text}</span>`}
    </div>
    ${err ? html`<div class="text-xs text-red-600">${err}</div>`
      : !rows ? html`<div class="text-xs text-gray-400">loading...</div>`
      : html`<div class="overflow-auto" style="max-height:260px">
        <table class="ops-table text-xs w-full border-collapse">
          <thead><tr>
            <th class="text-left border-b px-2 py-1 bg-gray-100">name</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">email</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">plan</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">id</th>
            <th class="text-left border-b px-2 py-1 bg-gray-100">session</th>
          </tr></thead>
          <tbody>${shown.slice(0, 100).map(r => html`<tr class="imp-picker-row" data-account-id=${r.id}>
            <td class="border-b px-2 py-1">${r.name || ''}${r.is_portfolio ? html` <span class="px-1 rounded bg-yellow-100 text-yellow-800" style="font-size:10px" data-portfolio-badge=${r.id} title="One of your own businesses, mirrored from the portfolio. Not a customer.">portfolio</span>` : ''}</td>
            <td class="border-b px-2 py-1">${r.email || ''}${probeBadgeFor(r, r.email)}</td>
            <td class="border-b px-2 py-1">${r.plan_effective_name || r.plan_name || ''}</td>
            <td class="border-b px-2 py-1" style="font-family:monospace">${r.id}</td>
            <td class="border-b px-2 py-1">${r.id === meId
              ? html`<span class="text-gray-400" style="font-size:11px">your own account</span>`
              : html`<button class="btn btn-sm btn-blue imp-go" data-account-id=${r.id}
                  disabled=${busy === r.id} onClick=${() => go(r)}>${busy === r.id ? '...' : '🔑 Impersonate'}</button>`}</td>
          </tr>`)}</tbody>
        </table></div>
        <div class="text-xs text-gray-500 mt-1">${shown.length} of ${list.length} account(s) — pick the account you need to support. The banner at the top of the screen names the session; Stop impersonating ends it.</div>`}
  </div>`;
};

// Dedicated nav door for the picker (owner's "Overview & Ops" pillar): the picker also lives
// inside the Operator Console, but a support session must be reachable from the menu directly.
const ImpersonationView = () => html`<div>
  <div style="font-size:12px;color:#94a3b8;margin-bottom:6px">IncentiveSwift › Impersonation</div>
  <h2 class="text-xl font-bold mb-1">Impersonation</h2>
  <p class="text-sm text-gray-500 mb-5">Open a support session as another account. You stay signed in as yourself — the banner at the top of the screen names the session, and Stop impersonating ends it.</p>
  <${ImpersonateAccounts} />
</div>`;

// ---- FEEDBACK (kanban B209, t_2b4e36f9) ----
// The operator's read of what customers told us: idea / bug / complaint, with the account, person,
// app and screen it came from. Admin-only in the nav AND gated server-side (403 for a non-operator),
// so a customer never sees the queue. Reads through the RAW getter so a transient failure does not
// paint the shell's "this screen could not load" banner (the same rule as the other operator reads).
//
// The queue is WORKED, not just read (the write half the row has always been missing): `status`
// defaults to 'open' and the LIST has always returned it, but nothing could change it, so a message
// the team had dealt with looked exactly like a new one. `PATCH /api/v1/feedback/:id` sets it, and
// every row here prints its own state with the button that flips it.

register({
  nav: [
  {
    "order": 0.5,
    "id": "impersonation",
    "label": "Impersonation",
    "icon": "\ud83c\udfad",
    "adminOnly": true
  }
],
  views: { 'impersonation': ImpersonationView },
  banner: impersonationBanner,
});

/* Used by another module in the console (one feature per file, explicit contract). */
export { ImpersonateAccounts, isProbeOwner, startImpersonation };
