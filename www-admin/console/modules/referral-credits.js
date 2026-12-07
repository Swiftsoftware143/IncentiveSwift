/* IncentiveSwift admin console — module `referral-credits`.
 *
 * Screens owned here: referral-credits.
 *
 * THE ENDPOINT FAMILY THIS MODULE OWNS — and nothing else:
 *   GET  /api/v1/campaigns/:slug/referral-credits             (list + the two-mode picker)
 *   PUT  /api/v1/campaigns/:slug/referral-credits/settings     (choose when credit vests)
 *   POST /api/v1/campaigns/:slug/referral-credits/manual-sale  (record an off-platform sale)
 *   POST /api/v1/campaigns/:slug/referral-credits/reverse      (a refund takes the credit back)
 * It also READS GET /campaigns (the picker every screen uses) and never writes it.
 *
 * BLAST RADIUS (David's rule — modularity is blast radius). Deleting this file and its import line
 * in ../app.js removes exactly this screen, its nav line, its guide and its API calls.
 *
 * WHAT THE SCREEN SAYS (David, 2026-12-07): a referral signup alone earns ZERO. Each row explains
 * itself in plain words — "Waiting for a verified purchase since <date>" — and the two-mode picker
 * lets the creator choose "Credit after a verified purchase (recommended)" or "Credit as soon as
 * they sign up (faster, riskier)". The mode a credit vested under is stored on the credit row, so
 * changing the picker later never rewrites history.
 */

import { API, S, html, plural, renderApp, setViewHash, viewState, register } from '../core.js';

const go = (id) => { S.view = id; setViewHash(id); renderApp(); };

const fmtDay = (s) => {
  if (!s) return '—';
  const d = new Date(s);
  return isNaN(d.getTime()) ? '—' : d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
};

const money = (cents, currency) => {
  if (cents === null || cents === undefined) return '—';
  const n = (cents / 100).toFixed(2);
  return (currency ? currency.toUpperCase() + ' ' : '') + n;
};

const badgeFor = (status) => {
  if (status === 'vested') return 'badge badge-green';
  if (status === 'reversed') return 'badge badge-red';
  return 'badge badge-blue';
};

const ReferralCreditsView = () => {
  const st = viewState('referral-credits', {
    campaigns: [], slug: '', data: null,
    busy: false, msg: '', err: '', pickerErr: '',
    saleEmail: '', saleAmount: '', salePurchase: ''
  });
  if (!st._loaded) { st._loaded = true; loadCampaigns(); }

  const route = () => '/campaigns/' + encodeURIComponent(st.slug) + '/referral-credits';

  async function loadCampaigns() {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = Array.isArray(d) ? d : (d.campaigns || []);
      st.pickerErr = '';
      if (!st.slug && st.campaigns[0]) st.slug = st.campaigns[0].slug;
    } catch (e) {
      st.campaigns = [];
      st.pickerErr = 'Could not list your campaigns: ' + ((e && e.message) || e);
    }
    renderApp();
    if (st.slug) loadCredits();
  }

  async function loadCredits() {
    if (!st.slug) return;
    st.err = '';
    try {
      st.data = await API.get(route());
    } catch (e) {
      st.data = null;
      st.err = 'Could not load this campaign’s referral credits: ' + ((e && e.message) || e);
    }
    renderApp();
  }

  function pick(slug) {
    st.slug = slug; st.data = null; st.msg = ''; st.err = '';
    renderApp(); loadCredits();
  }

  async function setTrigger(value) {
    if (!st.slug || st.busy) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    try {
      const r = await API.put(route() + '/settings', { trigger: value });
      st.msg = 'Saved. ' + (r.trigger_label || '') + ' is now the mode for this campaign.';
      await loadCredits();
    } catch (e) {
      st.err = 'Could not save the mode: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  async function recordSale() {
    if (!st.slug || st.busy) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    const amount = st.saleAmount === '' ? null : parseInt(st.saleAmount, 10);
    try {
      const r = await API.post(route() + '/manual-sale', {
        buyer_email: st.saleEmail,
        amount_cents: isNaN(amount) ? null : amount,
        purchase_id: st.salePurchase || null
      });
      const res = (r && r.result) || {};
      st.msg = res.vested
        ? 'Sale recorded — ' + plural(res.vested, 'referral was', 'referrals were') + ' credited.'
        : 'Sale recorded. ' + (res.reason || 'No referral was waiting on that buyer.');
      st.saleEmail = ''; st.saleAmount = ''; st.salePurchase = '';
      await loadCredits();
    } catch (e) {
      st.err = 'Could not record the sale: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  async function reverseCredit(id) {
    if (!st.slug || st.busy) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    try {
      const r = await API.post(route() + '/reverse', { credit_id: id });
      const res = (r && r.result) || {};
      st.msg = res.reversed
        ? 'Reversed — a debit row now records the money taken back.'
        : 'Nothing was reversed. ' + (res.reason || '');
      await loadCredits();
    } catch (e) {
      st.err = 'Could not reverse the credit: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  const D = st.data;
  const C = (D && D.counts) || { pending: 0, vested: 0, reversed: 0, total: 0 };
  const mode = (D && D.trigger) || 'verified_purchase';
  const options = (D && D.trigger_options) || [];
  const rows = (D && D.credits) || [];

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-3">
      <div>
        <h1 class="text-2xl font-bold">Referral credits</h1>
        <p class="text-xs text-gray-500">Who has earned a referral credit — and what each one is still waiting for.</p>
      </div>
      <select class="input" value=${st.slug} onChange=${e => pick(e.target.value)} data-credits-campaign>
        ${st.campaigns.map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>

    ${st.pickerErr && html`<div class="card mb-4" data-credits-picker-err style="border-left:4px solid #dc2626">${st.pickerErr}</div>`}
    ${st.err && html`<div class="card mb-4" data-credits-err style="border-left:4px solid #dc2626">${st.err}</div>`}
    ${st.msg && html`<div class="card mb-4" data-credits-msg style="border-left:4px solid #16a34a">${st.msg}</div>`}

    ${!st.slug && !st.pickerErr && html`<div class="card text-sm text-gray-600">No campaign yet. A referral credit belongs to a campaign — create one on the <strong>Campaigns</strong> screen first.</div>`}

    ${D && html`<div class="card mb-4" data-credits-mode data-mode=${mode}>
      <h2 class="text-lg font-semibold">When does a referral earn its credit?</h2>
      <p class="text-sm text-gray-600 mb-3">${D.trigger_label}. The mode is saved per campaign, and every credit remembers the mode it vested under — changing this never rewrites history.</p>
      <div class="grid grid-cols-1 md:grid-cols-2 gap-3" data-credits-options>
        ${options.map(o => html`<div class="card" data-credits-option=${o.value}
             style=${'border-left:4px solid ' + (o.value === mode ? '#16a34a' : '#e5e7eb')}>
          <div class="font-semibold">${o.label}</div>
          <div class="text-sm text-gray-600 mb-2">${o.detail}</div>
          ${o.value === mode
            ? html`<span class="badge badge-green" data-credits-mode-current>In force</span>`
            : html`<button class="btn btn-sm btn-outline" disabled=${st.busy}
                     data-credits-set-mode=${o.value} onClick=${() => setTrigger(o.value)}>Use this mode</button>`}
        </div>`)}
      </div>
    </div>`}

    ${D && html`<div class="card mb-4" data-credits-counts>
      <div class="grid grid-cols-2 md:grid-cols-4 gap-3">
        <div><div class="text-xs uppercase text-gray-500">Waiting</div><div class="text-xl font-semibold" data-credits-pending>${C.pending}</div></div>
        <div><div class="text-xs uppercase text-gray-500">Credited</div><div class="text-xl font-semibold" data-credits-vested>${C.vested}</div></div>
        <div><div class="text-xs uppercase text-gray-500">Reversed</div><div class="text-xl font-semibold" data-credits-reversed>${C.reversed}</div></div>
        <div><div class="text-xs uppercase text-gray-500">Rows</div><div class="text-xl font-semibold" data-credits-total>${C.total}</div></div>
      </div>
      <p class="text-sm text-gray-600 mt-3" data-credits-guide>${D.guide}</p>
    </div>`}

    ${D && html`<div class="card mb-4" data-credits-manual>
      <h2 class="text-lg font-semibold">Record a sale that happened elsewhere</h2>
      <p class="text-sm text-gray-600 mb-2">Only a real payment credits a referral. A sale you took off-platform belongs here — the same event the payment webhook writes.</p>
      <div class="flex flex-wrap gap-2 items-end">
        <label class="text-sm">Buyer email
          <input class="input" type="email" data-credits-manual-email value=${st.saleEmail}
                 placeholder="friend@example.com"
                 onInput=${e => { st.saleEmail = e.target.value; }} />
        </label>
        <label class="text-sm">Amount (cents)
          <input class="input" type="number" min="0" data-credits-manual-amount value=${st.saleAmount}
                 placeholder="4900"
                 onInput=${e => { st.saleAmount = e.target.value; }} />
        </label>
        <label class="text-sm">Your reference (optional)
          <input class="input" data-credits-manual-purchase value=${st.salePurchase}
                 placeholder="invoice-1042"
                 onInput=${e => { st.salePurchase = e.target.value; }} />
        </label>
        <button class="btn btn-sm btn-blue" disabled=${st.busy || !st.saleEmail}
                data-credits-manual-submit onClick=${recordSale}>Record the sale</button>
      </div>
    </div>`}

    ${D && html`<div class="card" data-credits-list>
      ${rows.length === 0
        ? html`<div class="text-sm text-gray-500">No referral has been recorded on this campaign yet. The first friend who arrives through a referral link appears here, waiting for a verified purchase.</div>`
        : html`<table class="table w-full text-sm">
            <thead><tr><th>Friend</th><th>What this row means</th><th>Points</th><th>Payment</th><th></th></tr></thead>
            <tbody>${rows.map(r => html`<tr data-credits-row data-credits-status=${r.status}>
              <td>
                <div class="font-semibold">${r.friend}</div>
                <div class="text-xs text-gray-500">${r.email || 'no address on file'}</div>
              </td>
              <td data-credits-sentence>${r.sentence}</td>
              <td>${r.points}${r.referee_points ? html`<div class="text-xs text-gray-500">+${r.referee_points} to the friend</div>` : ''}</td>
              <td class="text-xs">${r.purchase_id || '—'}${r.amount_cents !== null ? html`<div>${money(r.amount_cents, r.currency)}</div>` : ''}</td>
              <td class="text-right">
                <span class=${badgeFor(r.status)}>${r.status}</span>
                ${r.status === 'vested' && r.kind === 'credit' ? html`<button class="btn btn-sm btn-outline ml-2" disabled=${st.busy}
                    data-credits-reverse=${r.id} onClick=${() => reverseCredit(r.id)}>Refunded</button>` : ''}
              </td>
            </tr>`)}</tbody>
          </table>`}
    </div>`}

    ${D && html`<div class="mt-4">
      <button class="btn btn-sm btn-outline" onClick=${() => go('referral-ladder')}>Open the referral ladder</button>
    </div>`}
  </div>`;
};

register({
  nav: [{ order: 16, id: 'referral-credits', label: 'Referral credits', icon: '💳' }],
  views: { 'referral-credits': ReferralCreditsView },
});

Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "referral-credits": {
    title: "Referral credits",
    desc: "When a referral is really paid. A signup on its own earns nothing: the credit lands when a verified purchase is recorded for the friend — a signed payment from your processor, or a sale you record here. Each row says what it is waiting for and since when, and a refund takes the credit back with a visible reversal.",
    actions: [
      "Choose whether credit vests on a verified purchase or on signup",
      "Record a sale that happened off-platform",
      "See why each referral is still waiting, and since when",
      "Reverse a credit when its payment is refunded"
    ],
    // The referral-credits backend family is NOT live yet (measured 2026-12-07: the served binary
    // answers 404 for /api/v1/campaigns/:slug/referral-credits and carries no such route), so the
    // admin guide has no section for this screen and must not pretend to. Until the backend ships,
    // "Read the full guide" lands on the section that DOES describe referral credit behaviour live:
    // S16 Growth, whose Referral ladder sets what a referral pays and reads back what it paid.
    // When the vesting backend ships, add an id="referral-credits" section and point this back.
    guideHref: '/admin-guide.html#growth'
  }
});
