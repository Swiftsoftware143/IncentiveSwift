/* IncentiveSwift admin console — module `texting`.
 *
 * Screen owned here: texting.
 *
 * THE ENDPOINT FAMILY THIS MODULE OWNS — and nothing else:
 *   GET /api/v1/sms/credits   (the wallet: mode, this month used, balance, next grant, cap)
 *   PUT /api/v1/sms/mode      (choose "IncentiveSwift credits" or "my own Telnyx account")
 *   GET/PUT /api/v1/admin/sms/credits/portfolio-comp  (operator: the monthly portfolio comp
 *     credit — on/off and how many credits each portfolio company gets on top of its plan grant)
 *
 * BLAST RADIUS (David's rule — modularity is blast radius). Deleting this file and its import line
 * in ../app.js removes exactly this screen, its nav line and its API calls.
 *
 * WHAT THE SCREEN SHOWS (David 2026-12-25): how this workspace pays for text messages — its own
 * Telnyx account (their bill, credits untouched) or IncentiveSwift credits (1 credit = 1 text,
 * charged on the send). The monthly grant is set per plan (data, not code), unused credits roll
 * over but never past 2 months of grant, and an empty wallet refuses the next text with one plain
 * sentence, which this screen prints verbatim so the operator sees exactly what a customer would.
 */

import { API, S, html, plural, renderApp, setViewHash, viewState, register, isOperatorSession } from '../core.js';

const go = (id) => { S.view = id; setViewHash(id); renderApp(); };

const fmtDay = (s) => {
  if (!s) return '—';
  const d = new Date(s);
  return isNaN(d.getTime()) ? '—' : d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
};

const fmtNum = (n) => {
  if (n === null || n === undefined) return '—';
  const v = Number(n);
  if (Number.isInteger(v)) return v.toLocaleString();
  return v.toFixed(2);
};

// +13055551234 -> (305) 555-1234 (best effort; returns the input when it is not a US 11-digit).
const fmtE164 = (n) => {
  if (!n) return '—';
  const d = String(n).replace(/\D/g, '');
  if (d.length === 11 && d[0] === '1') return '(' + d.slice(1, 4) + ') ' + d.slice(4, 7) + '-' + d.slice(7);
  if (d.length === 10) return '(' + d.slice(0, 3) + ') ' + d.slice(3, 6) + '-' + d.slice(6);
  return n;
};

const capSentence = (w) => {
  if (!w || w.monthly_grant <= 0) {
    return 'This plan includes no monthly text-message credits, so there is nothing to roll over.';
  }
  if (w.portfolio_comp > 0) {
    return 'Unused credits carry forward each month, but your balance never grows past 2 months of your monthly credits (' +
      fmtNum(w.rollover_cap) + ' credits = 2 x ' + fmtNum(w.monthly_grant) + ' plan grant + ' +
      fmtNum(w.portfolio_comp) + ' portfolio credit). Anything above that cap is not kept.';
  }
  return 'Unused credits carry forward each month, but your balance never grows past 2 months of your grant (' +
    fmtNum(w.rollover_cap) + ' credits). Anything above that cap is not kept.';
};

const TextingView = () => {
  const st = viewState('texting', { data: null, packs: null, busy: false, msg: '', err: '', thrMsg: '', thrErr: '', whMsg: '', whErr: '', adminList: null, adminErr: '', addMsg: '', addErr: '', comp: null, compMsg: '', compErr: '' });
  if (!st._loaded) { st._loaded = true; load(); }

  async function load() {
    st.err = '';
    try {
      st.data = await API.get('/sms/credits');
    } catch (e) {
      st.data = null;
      st.err = 'Could not load your texting status: ' + ((e && e.message) || e);
    }
    try {
      st.packs = await API.get('/sms/credits/packs');
    } catch (e) { /* packs are best-effort; the wallet still renders */ }
    if (isOperatorSession()) {
      try { st.adminList = await API.get('/admin/sms/credits'); } catch (e) { /* best-effort */ }
      try { st.comp = await API.get('/admin/sms/credits/portfolio-comp'); } catch (e) { /* best-effort */ }
    }
    renderApp();
  }

  async function buyPack(packId) {
    if (st.busy) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    try {
      const r = await API.post('/sms/credits/packs/checkout', { pack_id: packId });
      if (r && r.checkout_url) {
        window.location.href = r.checkout_url;
        return;
      }
      st.err = (r && r.error) || 'Could not start the purchase.';
    } catch (e) {
      st.err = 'Could not start the purchase: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  async function setMode(mode) {
    if (st.busy) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    try {
      await API.put('/sms/mode', { mode });
      st.msg = 'Saved. Your texts now go through ' +
        (mode === 'own_key' ? 'your own Telnyx account.' : 'IncentiveSwift credits.');
      await load();
    } catch (e) {
      st.err = 'Could not switch the texting mode: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  // Operator-only: apply this month's plan grant to every workspace now. It also runs by itself the
  // first time a workspace opens this screen or sends a text (the grant catches up), so this is a
  // convenience — the button is the screen that reaches POST /api/v1/admin/sms/credits/run-grants.
  async function runGrants() {
    if (st.busy) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    try {
      const r = await API.post('/admin/sms/credits/run-grants');
      st.msg = 'Monthly grant for ' + r.period + ' applied: ' + fmtNum(r.credits_added) + ' ' +
        plural(r.credits_added, 'credit', 'credits') + ' added across ' +
        plural(r.accounts_with_a_grant, 'workspace', 'workspaces') + '.';
      await load();
    } catch (e) {
      st.err = 'Could not run the monthly grant: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  // Operator-only: the portfolio COMP credit setting (kanban t_90368bb5). DATA in
  // admin_settings.sms_portfolio_comp — who is comped (portfolio_companies.account_id), how much
  // each month, on top of the plan grant. This is the screen that reaches
  // GET/PUT /api/v1/admin/sms/credits/portfolio-comp.
  async function savePortfolioComp() {
    if (st.busy) return;
    st.busy = true; st.compMsg = ''; st.compErr = ''; renderApp();
    const enEl = document.querySelector('[data-texting-comp-enabled]');
    const amEl = document.querySelector('[data-texting-comp-amount]');
    const enabled = !!(enEl && enEl.checked);
    const amount = Number(amEl ? amEl.value.trim() : '');
    if (!Number.isInteger(amount) || amount < 0) {
      st.compErr = 'Enter a whole number of credits a month (0 or more).';
      st.busy = false; renderApp();
      return;
    }
    try {
      st.comp = await API.put('/admin/sms/credits/portfolio-comp', { enabled, credits_per_month: amount });
      st.compMsg = enabled
        ? 'Saved. Each portfolio company gets ' + fmtNum(amount) + ' extra ' + plural(amount, 'credit', 'credits') + ' a month on top of its plan grant (counted in the rollover cap).'
        : 'Saved. The portfolio credit is switched off — no extra credits are granted.';
      await load();
    } catch (e) {
      st.compErr = 'Could not save the portfolio credit setting: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  // The owner's own low-balance alert level. An empty input clears it back to the default.
  async function saveThreshold() {
    if (st.busy) return;
    st.busy = true; st.thrMsg = ''; st.thrErr = ''; renderApp();
    const el = document.querySelector('[data-texting-threshold-input]');
    const raw = el ? el.value.trim() : '';
    const val = raw === '' ? null : Number(raw);
    if (val !== null && (!Number.isInteger(val) || val < 0)) {
      st.thrErr = 'Enter a whole number of credits (0 or more), or clear the box for the default.';
      st.busy = false; renderApp();
      return;
    }
    try {
      await API.put('/sms/credits/threshold', { threshold: val });
      st.thrMsg = val === null ? 'Alert threshold reset to the default.' : 'Low-balance alert set to ' + fmtNum(val) + ' credits.';
      await load();
    } catch (e) {
      st.thrErr = 'Could not save the alert threshold: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  async function resetThreshold() {
    if (st.busy) return;
    st.busy = true; st.thrMsg = ''; st.thrErr = ''; renderApp();
    try {
      await API.put('/sms/credits/threshold', { threshold: null });
      st.thrMsg = 'Alert threshold reset to the default.';
      await load();
    } catch (e) {
      st.thrErr = 'Could not reset the alert threshold: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  // BYO-Telnyx-key inbound (kanban t_09bcb6fd): save (or clear) the workspace's own Telnyx account
  // public key — the webhook signing key Telnyx signs that account's inbound deliveries with.
  async function saveWebhookKey() {
    if (st.busy) return;
    st.busy = true; st.whMsg = ''; st.whErr = ''; renderApp();
    const el = document.querySelector('[data-texting-webhook-input]');
    const raw = el ? el.value.trim() : '';
    try {
      await API.put('/sms/webhook-key', { public_key: raw === '' ? null : raw });
      st.whMsg = raw === ''
        ? 'Signing key cleared. Replies sent to your Telnyx number will be refused until a key is saved.'
        : 'Signing key saved. Replies signed with your Telnyx account key are accepted and routed to this workspace.';
      await load();
    } catch (e) {
      st.whErr = 'Could not save the signing key: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  async function fetchWebhookKey() {
    if (st.busy) return;
    st.busy = true; st.whMsg = ''; st.whErr = ''; renderApp();
    try {
      await API.post('/sms/webhook-key/fetch', {});
      st.whMsg = 'Read your Telnyx account public key from Telnyx and saved it.';
      await load();
    } catch (e) {
      st.whErr = 'Could not fetch the key from Telnyx: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  async function loadAdminBalances() {
    try {
      st.adminList = await API.get('/admin/sms/credits');
      st.adminErr = '';
    } catch (e) {
      st.adminErr = 'Could not load workspace balances: ' + ((e && e.message) || e);
    }
    renderApp();
  }

  // Operator: add credits to any workspace by hand (admin grant). Recorded under its own ledger
  // action, separate from the monthly grant and never subject to the rollover cap.
  async function addCredits() {
    if (st.busy) return;
    st.busy = true; st.addMsg = ''; st.addErr = ''; renderApp();
    const acctEl = document.querySelector('[data-texting-add-account]');
    const amtEl = document.querySelector('[data-texting-add-amount]');
    const noteEl = document.querySelector('[data-texting-add-note]');
    const accountId = acctEl ? acctEl.value : '';
    const amount = Number(amtEl ? amtEl.value.trim() : '');
    const note = noteEl ? noteEl.value.trim() : '';
    if (!accountId) {
      st.addErr = 'Pick a workspace to credit.';
      st.busy = false; renderApp(); return;
    }
    if (!Number.isInteger(amount) || amount <= 0) {
      st.addErr = 'Enter a whole number of credits greater than zero.';
      st.busy = false; renderApp(); return;
    }
    try {
      const r = await API.post('/admin/sms/credits/add', { account_id: accountId, amount, note: note || null });
      st.addMsg = 'Added ' + fmtNum(r.amount) + ' ' + (r.amount === 1 ? 'credit' : 'credits') +
        ' — the balance is now ' + fmtNum(r.balance_after) + '.';
      if (amtEl) amtEl.value = '';
      if (noteEl) noteEl.value = '';
      await loadAdminBalances();
    } catch (e) {
      st.addErr = 'Could not add credits: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  const D = st.data;
  const mode = D ? D.mode : 'credits';
  const rows = D ? (D.recent || []) : [];

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-3">
      <div>
        <h1 class="text-2xl font-bold">Texting</h1>
        <p class="text-xs text-gray-500">How this workspace pays for text messages — and whether it can send one right now.</p>
      </div>
    </div>

    ${st.err && html`<div class="card mb-4" data-texting-err style="border-left:4px solid #dc2626">${st.err}</div>`}
    ${st.msg && html`<div class="card mb-4" data-texting-msg style="border-left:4px solid #16a34a">${st.msg}</div>`}

    ${D && html`<div class="card mb-4" data-texting-mode data-mode=${mode}>
      <h2 class="text-lg font-semibold">How texts are paid for</h2>
      <p class="text-sm text-gray-600 mb-3">Current mode: <strong>${D.mode_label}</strong>.</p>
      <div class="grid grid-cols-1 md:grid-cols-2 gap-3" data-texting-options>
        <div class="card" style=${'border-left:4px solid ' + (mode === 'credits' ? '#16a34a' : '#e5e7eb')}>
          <div class="font-semibold">IncentiveSwift credits</div>
          <div class="text-sm text-gray-600 mb-2">1 credit = 1 text message, charged on the send. Sent through our Telnyx account.</div>
          ${mode === 'credits'
            ? html`<span class="badge badge-green" data-texting-mode-current>In use</span>`
            : html`<button class="btn btn-sm btn-outline" disabled=${st.busy}
                     data-texting-set-credits onClick=${() => setMode('credits')}>Use credits</button>`}
        </div>
        <div class="card" style=${'border-left:4px solid ' + (mode === 'own_key' ? '#16a34a' : '#e5e7eb')}>
          <div class="font-semibold">My own Telnyx account</div>
          <div class="text-sm text-gray-600 mb-2">Your Telnyx bill pays; IncentiveSwift credits are untouched.</div>
          ${mode === 'own_key'
            ? html`<span class="badge badge-green" data-texting-mode-current>In use</span>`
            : (D.own_key_connected
                ? html`<button class="btn btn-sm btn-outline" disabled=${st.busy}
                       data-texting-set-ownkey onClick=${() => setMode('own_key')}>Use my key</button>`
                : html`<span class="text-xs text-gray-500">Connect your Telnyx key in <a class="underline" href="/integrations.html" data-texting-connect-key>Integrations</a> first.</span>`)}
        </div>
      </div>
    </div>`}

    ${D && (D.own_key_connected || mode === 'own_key') && html`<div class="card mb-4" data-texting-webhook>
      <h2 class="text-lg font-semibold">Webhook signing key — inbound replies</h2>
      <p class="text-sm text-gray-600 mt-1">Replies sent to your own Telnyx number come back to IncentiveSwift signed with <strong>your</strong> Telnyx account key. Paste that account's public key here so they can be verified and routed to this workspace. In Telnyx Mission Control open <em>Account → Keys</em> and copy the account's Ed25519 public key (base64, 32 bytes). Your outgoing texts are not affected.</p>
      ${D.webhook_public_key_saved
        ? html`<p class="text-sm text-green-700 mt-2" data-texting-webhook-state="saved">Saved — replies signed with your key are accepted and routed to this workspace. Key: <strong data-texting-webhook-masked>${D.webhook_public_key_masked || ''}</strong></p>`
        : html`<p class="text-sm text-amber-700 mt-2" data-texting-webhook-state="missing">Not saved — replies sent to your Telnyx number cannot be verified and will be refused until you paste your Telnyx account public key here.</p>`}
      <div class="flex flex-wrap gap-2 items-end mt-2">
        <label class="text-xs text-gray-600 flex flex-col">
          <span>Telnyx account public key</span>
          <input type="text" class="border rounded px-2 py-1 text-sm" style="min-width:22rem"
                 placeholder="paste the base64 public key from Telnyx Mission Control → Account → Keys"
                 autocomplete="off" data-texting-webhook-input />
        </label>
        <button class="btn btn-sm btn-outline" disabled=${st.busy} data-texting-webhook-save onClick=${saveWebhookKey}>Save signing key</button>
        <button class="btn btn-sm btn-outline" disabled=${st.busy} data-texting-webhook-fetch onClick=${fetchWebhookKey}>Fetch from Telnyx</button>
      </div>
      ${st.whMsg && html`<div class="text-sm text-green-700 mt-1" data-texting-webhook-msg>${st.whMsg}</div>`}
      ${st.whErr && html`<div class="text-sm text-red-600 mt-1" data-texting-webhook-err>${st.whErr}</div>`}
    </div>`}

    ${D && D.low_balance_banner && html`<div class="card mb-4" data-texting-low-balance style="border-left:4px solid #f59e0b">
      <div class="text-base font-semibold" data-texting-low-balance-sentence>${D.low_balance_banner}</div>
    </div>`}

    ${D && D.cap_hit_banner && html`<div class="card mb-4" data-texting-cap-hit style="border-left:4px solid #f59e0b">
      <div class="text-base font-semibold" data-texting-cap-hit-sentence>${D.cap_hit_banner}</div>
    </div>`}

    ${D && mode === 'credits' && html`<div class="card mb-4" data-texting-threshold>
      <h2 class="text-lg font-semibold">Low-balance alert</h2>
      <p class="text-sm text-gray-600 mt-1">Warn when the balance reaches <strong>${fmtNum(D.alert_threshold)}</strong> ${plural(D.alert_threshold, 'credit', 'credits')}${D.alert_threshold_override != null ? ' (your setting)' : ' (default: 20% of the monthly grant, or 10 credits with no grant)'}. You get the banner above and at most one email a month.</p>
      <div class="flex flex-wrap gap-2 items-end mt-2">
        <label class="text-xs text-gray-600 flex flex-col">
          <span>Alert me at (credits)</span>
          <input type="number" min="0" step="1" class="border rounded px-2 py-1 text-sm" style="max-width:10rem"
                 value=${D.alert_threshold_override != null ? D.alert_threshold_override : D.alert_threshold}
                 data-texting-threshold-input />
        </label>
        <button class="btn btn-sm btn-outline" disabled=${st.busy} data-texting-threshold-save onClick=${saveThreshold}>Save threshold</button>
        ${D.alert_threshold_override != null
          ? html`<button class="btn btn-sm btn-outline" disabled=${st.busy} data-texting-threshold-reset onClick=${resetThreshold}>Use default</button>`
          : ''}
      </div>
      ${st.thrMsg && html`<div class="text-sm text-green-700 mt-1" data-texting-thr-msg>${st.thrMsg}</div>`}
      ${st.thrErr && html`<div class="text-sm text-red-600 mt-1" data-texting-thr-err>${st.thrErr}</div>`}
    </div>`}

    ${D && html`<div class="card mb-4" data-texting-wallet>
      <div class="grid grid-cols-2 md:grid-cols-4 gap-3">
        <div><div class="text-xs uppercase text-gray-500">Balance</div><div class="text-xl font-semibold" data-texting-balance>${fmtNum(D.balance)}</div></div>
        <div><div class="text-xs uppercase text-gray-500">Monthly grant</div><div class="text-xl font-semibold" data-texting-grant>${D.unlimited ? 'Unlimited' : fmtNum(D.monthly_grant)}</div></div>
        ${D.portfolio_comp > 0 && html`<div><div class="text-xs uppercase text-gray-500">Portfolio credit</div><div class="text-xl font-semibold" data-texting-portfolio-comp>+${fmtNum(D.portfolio_comp)}</div></div>`}
        <div><div class="text-xs uppercase text-gray-500">Used this month</div><div class="text-xl font-semibold" data-texting-used>${fmtNum(D.this_month_used)}</div></div>
        <div><div class="text-xs uppercase text-gray-500">Rollover cap</div><div class="text-xl font-semibold" data-texting-cap>${fmtNum(D.rollover_cap)}</div></div>
      </div>
      ${D.my_number ? html`<p class="text-sm text-gray-700 mt-3" data-texting-my-number>
        My number: <strong>${fmtE164(D.my_number.number)}</strong> — supplied by SwiftSoftware
      </p>` : ''}
      <p class="text-sm text-gray-600 mt-3" data-texting-cap-sentence>${capSentence(D)}</p>
      ${D.portfolio_comp > 0 && html`<p class="text-sm text-gray-600 mt-1" data-texting-portfolio-comp-note>
        You also get <strong>${fmtNum(D.portfolio_comp)}</strong> portfolio ${plural(D.portfolio_comp, 'credit', 'credits')} a month at no charge, on top of your plan grant${D.comp_granted_this_month ? ' — ' + fmtNum(D.comp_granted_this_month) + ' added this month' : ''}.
      </p>`}
      <p class="text-sm text-gray-600 mt-1" data-texting-next-grant>
        Next grant: <strong>${fmtDay(D.next_grant_at)}</strong>${D.next_grant_amount > 0 ? ' (adds up to ' + fmtNum(D.next_grant_amount) + ' credits)' : ''}.
      </p>
    </div>`}

    ${D && html`<div class="card mb-4" data-texting-buy>
      <h2 class="text-lg font-semibold">Buy credits</h2>
      ${(st.packs && st.packs.packs && st.packs.packs.length > 0)
        ? html`<div class="grid grid-cols-1 md:grid-cols-3 gap-3 mt-2">
            ${st.packs.packs.map(p => html`<div class="card" data-texting-pack>
              <div class="font-semibold">${p.label}</div>
              <div class="text-sm text-gray-600">$${(p.price_cents / 100).toFixed(2)}</div>
              <button class="btn btn-sm btn-primary mt-2" disabled=${st.busy}
                data-texting-buy-pack onClick=${() => buyPack(p.id)}>Buy</button>
            </div>`)}
          </div>
          ${!st.packs.payment_ready
            ? html`<p class="text-sm text-gray-500 mt-2" data-texting-no-payment>No payment provider is configured yet, so a purchase cannot be taken. Please contact support.</p>`
            : ''}`
        : html`<div class="text-sm text-gray-500">No credit packs are configured yet.</div>`}
    </div>`}

    ${D && !D.can_text && html`<div class="card mb-4" data-texting-refusal style="border-left:4px solid #dc2626">
      <div class="text-sm text-gray-600">This workspace cannot send a text right now. The customer would be told:</div>
      <div class="text-base font-semibold mt-1" data-texting-refusal-sentence>${D.refusal || ''}</div>
    </div>`}

    ${D && isOperatorSession() && html`<div class="card mb-4" data-texting-operator>
      <h2 class="text-lg font-semibold">Operator — monthly grant</h2>
      <p class="text-sm text-gray-600 mt-1">Apply this month's plan grant to every workspace now. Each plan's grant amount is set on
        <button class="underline" onClick=${() => go('plan-tiers')} data-texting-open-plan-tiers>Plan tiers</button> under
        “Monthly Credits” — the grant also runs by itself the first time a workspace opens this screen or sends a text.</p>
      <div class="mt-2">
        <button class="btn btn-sm btn-outline" disabled=${st.busy} data-texting-run-grants onClick=${runGrants}>Run monthly grant now</button>
      </div>
    </div>`}

    ${D && isOperatorSession() && html`<div class="card mb-4" data-texting-operator-comp>
      <h2 class="text-lg font-semibold">Operator — portfolio credit (comp)</h2>
      <p class="text-sm text-gray-600 mt-1">The portfolio companies (the businesses listed in <strong>portfolio_companies</strong>) get this many extra text credits every month at no charge, on top of their plan grant. SwiftSoftware funds it — the company is not billed. It counts toward the rollover cap (2 x plan grant + comp), and every other workspace is unaffected. The setting is stored as data, so changing the number or switching it off takes effect on the next wallet read.</p>
      <div class="flex flex-wrap gap-3 items-end mt-3">
        <label class="text-xs text-gray-600 flex items-center gap-2">
          <input type="checkbox" checked=${!!(st.comp && st.comp.enabled)} data-texting-comp-enabled />
          <span>Give the portfolio companies this monthly credit</span>
        </label>
        <label class="text-xs text-gray-600 flex flex-col">
          <span>Credits a month, per portfolio company</span>
          <input type="number" min="0" step="1" class="border rounded px-2 py-1 text-sm" style="max-width:10rem"
                 value=${st.comp ? st.comp.credits_per_month : 0} data-texting-comp-amount />
        </label>
        <button class="btn btn-sm btn-primary" disabled=${st.busy} data-texting-comp-save onClick=${savePortfolioComp}>Save portfolio credit</button>
      </div>
      ${st.compMsg && html`<div class="text-sm text-green-700 mt-2" data-texting-comp-msg>${st.compMsg}</div>`}
      ${st.compErr && html`<div class="text-sm text-red-600 mt-2" data-texting-comp-err>${st.compErr}</div>`}
      ${st.comp && st.comp.eligible_accounts && st.comp.eligible_accounts.length > 0 ? html`
        <table class="table w-full text-sm mt-3">
          <thead><tr><th>Portfolio company</th><th>Balance</th><th>Portfolio credit this month</th></tr></thead>
          <tbody>${st.comp.eligible_accounts.map(a => html`<tr data-texting-comp-account>
            <td>${a.name || '(unnamed)'}<div class="text-xs text-gray-500">${a.email}</div></td>
            <td data-texting-comp-balance>${fmtNum(a.credits_balance)}</td>
            <td data-texting-comp-this-period>${fmtNum(a.comp_this_period)}</td>
          </tr>`)}</tbody>
        </table>
        <div class="text-xs text-gray-500 mt-2" data-texting-comp-count>${st.comp.eligible_count} portfolio ${plural(st.comp.eligible_count, 'company', 'companies')} — ${st.comp.enabled ? 'switched on at ' + fmtNum(st.comp.credits_per_month) + ' credits a month' : 'switched off'}.</div>
      ` : html`<div class="text-sm text-gray-500 mt-2" data-texting-comp-none>No portfolio company is on record yet, so the portfolio credit reaches nobody.</div>`}
    </div>`}

    ${D && isOperatorSession() && html`<div class="card mb-4" data-texting-operator-balances>
      <h2 class="text-lg font-semibold">Operator — workspaces below their alert threshold</h2>
      <p class="text-sm text-gray-600 mt-1">Every workspace in credits mode with a balance at or below its own alert threshold, live from the server.</p>
      <div class="mt-2">
        <button class="btn btn-sm btn-outline" disabled=${st.busy} data-texting-load-balances onClick=${loadAdminBalances}>Refresh</button>
      </div>
      ${st.adminErr && html`<div class="text-sm text-red-600 mt-2" data-texting-admin-err>${st.adminErr}</div>`}
      ${st.adminList ? html`
        ${st.adminList.accounts.filter(a => a.below_threshold).length === 0
          ? html`<div class="text-sm text-gray-500 mt-2" data-texting-admin-none>No workspace is below its alert threshold right now.</div>`
          : html`<table class="table w-full text-sm mt-3">
              <thead><tr><th>Workspace</th><th>Plan</th><th>Mode</th><th>Balance</th><th>Threshold</th></tr></thead>
              <tbody>${st.adminList.accounts.filter(a => a.below_threshold).map(a => html`<tr data-texting-admin-low>
                <td>${a.name || '(unnamed)'}<div class="text-xs text-gray-500">${a.email}</div></td>
                <td>${a.plan_name}</td>
                <td>${a.sms_mode}</td>
                <td data-texting-admin-balance>${fmtNum(a.credits_balance)}</td>
                <td>${fmtNum(a.alert_threshold)}</td>
              </tr>`)}</tbody>
            </table>`}
        <div class="text-xs text-gray-500 mt-2" data-texting-admin-count>${fmtNum(st.adminList.accounts_below_threshold)} of ${fmtNum(st.adminList.total_accounts)} workspace(s) below threshold.</div>
      ` : ''}
    </div>`}

    ${D && isOperatorSession() && html`<div class="card mb-4" data-texting-operator-add>
      <h2 class="text-lg font-semibold">Operator — add credits to an account</h2>
      <p class="text-sm text-gray-600 mt-1">Add text credits to any workspace by hand. Recorded as an admin grant — separate from the monthly grant and never subject to the rollover cap.</p>
      <div class="flex flex-wrap gap-2 items-end mt-2">
        <label class="text-xs text-gray-600 flex flex-col">
          <span>Workspace</span>
          <select class="border rounded px-2 py-1 text-sm" style="max-width:24rem" data-texting-add-account>
            <option value="">Choose a workspace…</option>
            ${st.adminList && st.adminList.accounts ? st.adminList.accounts.map(a => html`<option value=${a.id}>${a.name || '(unnamed)'} — ${a.email} (${fmtNum(a.credits_balance)} credits)</option>`) : ''}
          </select>
        </label>
        <label class="text-xs text-gray-600 flex flex-col">
          <span>Credits to add</span>
          <input type="number" min="1" step="1" class="border rounded px-2 py-1 text-sm" style="max-width:8rem" data-texting-add-amount />
        </label>
        <label class="text-xs text-gray-600 flex flex-col">
          <span>Note (why)</span>
          <input type="text" class="border rounded px-2 py-1 text-sm" style="min-width:16rem" placeholder="e.g. support refund" autocomplete="off" data-texting-add-note />
        </label>
        <button class="btn btn-sm btn-primary" disabled=${st.busy} data-texting-add-credits onClick=${addCredits}>Add credits</button>
      </div>
      ${st.addMsg && html`<div class="text-sm text-green-700 mt-2" data-texting-add-msg>${st.addMsg}</div>`}
      ${st.addErr && html`<div class="text-sm text-red-600 mt-2" data-texting-add-err>${st.addErr}</div>`}
    </div>`}

    ${D && html`<div class="card" data-texting-recent>
      <h2 class="text-lg font-semibold mb-2">Recent credit activity</h2>
      ${rows.length === 0
        ? html`<div class="text-sm text-gray-500">No text-message credit activity yet. The first send (or the first monthly grant) appears here.</div>`
        : html`<table class="table w-full text-sm">
            <thead><tr><th>When</th><th>What</th><th>Amount</th><th>Balance after</th></tr></thead>
            <tbody>${rows.map(r => html`<tr data-texting-ledger data-texting-action=${r.action}>
              <td class="text-xs">${fmtDay(r.created_at)}</td>
              <td>${r.description || r.action}</td>
              <td data-texting-amount>${r.amount > 0 ? '+' + r.amount : r.amount}</td>
              <td>${r.balance_after}</td>
            </tr>`)}</tbody>
          </table>`}
    </div>`}
  </div>`;
};

register({
  nav: [{ order: 19, id: 'texting', label: 'Texting', icon: '💬' }],
  views: { 'texting': TextingView },
});

Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "texting": {
    title: "Texting",
    desc: "How this workspace pays for text messages. Text with your own Telnyx account (their bill, credits untouched) or with IncentiveSwift credits — 1 credit per text, charged on the send. Each plan's monthly grant is set per plan, unused credits roll over but never past 2 months of grant (a portfolio company's extra no-charge credit counts toward that cap too), and an empty wallet refuses the next text with one plain sentence. A low-balance alert warns you (banner plus one email a month) when your credits reach a threshold you can set. When you text with your own Telnyx account, paste that account's public key under Webhook signing key so replies to your number can be verified and routed to your workspace.",
    actions: [
      "See the current texting mode, balance and this month's usage",
      "Switch between IncentiveSwift credits and your own Telnyx account",
      "When texting with your own Telnyx account: save (or fetch from Telnyx) your account public key — the webhook signing key — and see whether it is saved",
      "Set the low-balance alert threshold (or keep the default)",
      "See the next monthly grant date, the rollover cap and any portfolio credit this workspace gets at no charge",
      "Operator: run the monthly grant, see every workspace below its alert threshold, and set the monthly portfolio credit (comp) amount or switch it off"
    ],
    guideHref: '/admin-guide.html#texting',
  }
});
