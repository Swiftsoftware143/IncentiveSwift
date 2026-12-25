/* IncentiveSwift admin console — module `texting`.
 *
 * Screen owned here: texting.
 *
 * THE ENDPOINT FAMILY THIS MODULE OWNS — and nothing else:
 *   GET /api/v1/sms/credits   (the wallet: mode, this month used, balance, next grant, cap)
 *   PUT /api/v1/sms/mode      (choose "IncentiveSwift credits" or "my own Telnyx account")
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
  return 'Unused credits carry forward each month, but your balance never grows past 2 months of your grant (' +
    fmtNum(w.rollover_cap) + ' credits). Anything above that cap is not kept.';
};

const TextingView = () => {
  const st = viewState('texting', { data: null, packs: null, busy: false, msg: '', err: '' });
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

    ${D && html`<div class="card mb-4" data-texting-wallet>
      <div class="grid grid-cols-2 md:grid-cols-4 gap-3">
        <div><div class="text-xs uppercase text-gray-500">Balance</div><div class="text-xl font-semibold" data-texting-balance>${fmtNum(D.balance)}</div></div>
        <div><div class="text-xs uppercase text-gray-500">Monthly grant</div><div class="text-xl font-semibold" data-texting-grant>${D.unlimited ? 'Unlimited' : fmtNum(D.monthly_grant)}</div></div>
        <div><div class="text-xs uppercase text-gray-500">Used this month</div><div class="text-xl font-semibold" data-texting-used>${fmtNum(D.this_month_used)}</div></div>
        <div><div class="text-xs uppercase text-gray-500">Rollover cap</div><div class="text-xl font-semibold" data-texting-cap>${fmtNum(D.rollover_cap)}</div></div>
      </div>
      ${D.my_number ? html`<p class="text-sm text-gray-700 mt-3" data-texting-my-number>
        My number: <strong>${fmtE164(D.my_number.number)}</strong> &mdash; supplied by SwiftSoftware
      </p>` : ''}
      <p class="text-sm text-gray-600 mt-3" data-texting-cap-sentence>${capSentence(D)}</p>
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
    desc: "How this workspace pays for text messages. Text with your own Telnyx account (their bill, credits untouched) or with IncentiveSwift credits — 1 credit per text, charged on the send. Each plan's monthly grant is set per plan, unused credits roll over but never past 2 months of grant, and an empty wallet refuses the next text with one plain sentence.",
    actions: [
      "See the current texting mode, balance and this month's usage",
      "Switch between IncentiveSwift credits and your own Telnyx account",
      "See the next monthly grant date and the rollover cap"
    ],
    guideHref: '/admin-guide.html#texting',
  }
});
