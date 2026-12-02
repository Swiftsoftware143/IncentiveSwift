/* IncentiveSwift admin console — module `referral-fraud`.
 *
 * Screens owned here: referral-fraud.
 *
 * THE ENDPOINT FAMILY THIS MODULE OWNS — and nothing else:
 *   GET  /api/v1/campaigns/:slug/referral-fraud
 *   POST /api/v1/campaigns/:slug/referral-fraud/:id/clear
 * It also READS one shared answer it never writes: GET /campaigns (the picker every screen uses).
 * Ownership means "the only screen that calls the fraud routes", not "the only screen that reads
 * the campaign list".
 *
 * BLAST RADIUS (David's rule, 2026-12-02 — modularity is blast radius). This screen used to live
 * inside the `growth` module (kanban t_585dced4), where the fraud read shared ONE Promise.all with
 * standings, badges, VIP levels and white-label: one failing read emptied all five cards. Here the
 * only reads are the picker and the flags, each with its own catch, so a dead fraud route paints an
 * error card inside this screen and leaves every other panel untouched. Deleting this file and its
 * import line in ../app.js removes exactly this screen, its nav line, its guide and its API calls.
 *
 * NO NEW FLAG. The rows are written by the existing anti_fraud rules in `referral_engine::credit`
 * (self-referral, same IP, hourly velocity). This screen never invents a rule and never pays a
 * refused reward: clearing only records who looked and why.
 */

import { API, S, html, plural, renderApp, setViewHash, viewState, register } from '../core.js';

/* A deep link to another screen. `go` is a LOCAL helper (the shell exports setViewHash, not go) —
 * defining it here keeps this module independent of any other module's file. */
const go = (id) => { S.view = id; setViewHash(id); renderApp(); };

const fmtWhen = (s) => {
  if (!s) return '—';
  const d = new Date(s);
  return isNaN(d.getTime()) ? '—' : d.toLocaleString(undefined, {
    year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit'
  });
};

const statusBadge = (s) => s === 'open'
  ? html`<span class="badge badge-yellow" data-fraud-status="open">Open</span>`
  : html`<span class="badge badge-green" data-fraud-status="cleared">Cleared</span>`;

const ReferralFraudView = () => {
  const st = viewState('referral-fraud', {
    campaigns: [], slug: '', data: null,
    notes: {}, clearing: '', busy: '',
    pickerErr: '', err: '', msg: ''
  });
  if (!st._loaded) { st._loaded = true; loadCampaigns(); }

  const route = () => '/campaigns/' + encodeURIComponent(st.slug) + '/referral-fraud';

  /* Each read has its own try/catch ON PURPOSE — see the blast-radius note at the top. */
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
    if (st.slug) loadFlags();
  }

  async function loadFlags() {
    if (!st.slug) return;
    st.err = '';
    try {
      st.data = await API.get(route());
    } catch (e) {
      st.data = null;
      st.err = 'Could not load the refused referral rewards for this campaign: ' + ((e && e.message) || e);
    }
    renderApp();
  }

  function pick(slug) {
    st.slug = slug; st.data = null; st.notes = {}; st.clearing = ''; st.msg = ''; st.err = '';
    renderApp(); loadFlags();
  }

  /* The note is stored WITHOUT a re-render on purpose: re-rendering per keystroke would rebuild the
   * input and drop the caret mid-sentence. The input keeps its own value; the button reads st.notes. */
  const typeNote = (id, v) => { st.notes[id] = v; };

  async function clearFlag(id) {
    const note = (st.notes[id] || '').trim();
    if (note.length < 3) {
      st.err = 'Write a short audit note first — it is saved with your name on the flag.';
      renderApp();
      return;
    }
    st.busy = id; st.err = ''; st.msg = '';
    renderApp();
    try {
      const r = await API.post(route() + '/' + id + '/clear', { note });
      st.msg = r.message || 'Flag cleared.';
      st.notes[id] = '';
      st.clearing = '';
      await loadFlags();
    } catch (e) {
      st.err = 'Could not clear that flag: ' + ((e && e.message) || e);
    }
    st.busy = '';
    renderApp();
  }

  const D = st.data;
  const flags = (D && D.flags) || [];
  const open = flags.filter(f => f.status === 'open');
  const cleared = flags.filter(f => f.status !== 'open');

  const ruleCell = (f) => html`<div>
      <div class="font-medium" data-fraud-reason-label>${f.reason_label || f.reason}</div>
      <div class="text-xs text-gray-500" data-fraud-reason-detail>${f.detail || ''}</div>
    </div>`;

  const openRow = (f) => html`<tr data-fraud-row=${f.id} data-fraud-row-status="open">
      <td class="text-xs whitespace-nowrap">${fmtWhen(f.created_at)}</td>
      <td>${ruleCell(f)}</td>
      <td class="font-mono text-xs">${f.ip || '—'}</td>
      <td class="text-xs">${f.referee_email || '—'}</td>
      <td>${statusBadge(f.status)}</td>
      <td style="min-width:260px">
        ${st.clearing === f.id
          ? html`<div>
              <input class="input w-full text-xs mb-1" placeholder="Why are you clearing it? (saved with your name)"
                     data-fraud-note-input=${f.id} onInput=${e => typeNote(f.id, e.target.value)} />
              <div class="flex items-center gap-2">
                <button class="btn btn-sm btn-green" data-fraud-confirm=${f.id}
                        disabled=${st.busy === f.id}
                        onClick=${() => clearFlag(f.id)}>${st.busy === f.id ? 'Clearing…' : 'Record clear'}</button>
                <button class="btn btn-sm btn-outline" data-fraud-cancel=${f.id}
                        onClick=${() => { st.clearing = ''; st.err = ''; renderApp(); }}>Cancel</button>
              </div>
            </div>`
          : html`<button class="btn btn-sm btn-outline" data-fraud-clear=${f.id}
                     onClick=${() => { st.clearing = f.id; st.err = ''; st.msg = ''; renderApp(); }}>Clear flag…</button>`}
      </td>
    </tr>`;

  const clearedRow = (f) => html`<tr data-fraud-row=${f.id} data-fraud-row-status="cleared">
      <td class="text-xs whitespace-nowrap">${fmtWhen(f.created_at)}</td>
      <td>${ruleCell(f)}</td>
      <td class="text-xs">${f.referee_email || '—'}</td>
      <td>${statusBadge(f.status)}</td>
      <td class="text-xs">${f.clear_note || '—'}</td>
      <td class="text-xs">${f.cleared_by || '—'}${f.cleared_via ? html`<div class="text-gray-500">${f.cleared_via}</div>` : ''}</td>
      <td class="text-xs whitespace-nowrap">${fmtWhen(f.cleared_at)}</td>
    </tr>`;

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-3">
      <div>
        <h1 class="text-2xl font-bold">Referral fraud</h1>
        <p class="text-xs text-gray-500">Every referral reward the abuse rules refused — with the rule that fired, and a clear that records who looked and why.</p>
      </div>
      <select class="input" value=${st.slug} onChange=${e => pick(e.target.value)} data-fraud-campaign>
        ${st.campaigns.map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>

    ${st.pickerErr && html`<div class="card mb-4" data-fraud-picker-err style="border-left:4px solid #dc2626">${st.pickerErr}</div>`}
    ${st.err && html`<div class="card mb-4" data-fraud-err style="border-left:4px solid #dc2626">${st.err}</div>`}
    ${st.msg && html`<div class="card mb-4" data-fraud-msg style="border-left:4px solid #16a34a">${st.msg}</div>`}

    ${!st.slug && !st.pickerErr && html`<div class="card text-sm text-gray-600">No campaign yet. A refused referral belongs to a campaign — create one on the <strong>Campaigns</strong> screen first.</div>`}

    ${D && html`<div class="card mb-4" data-referral-fraud>
      <div class="flex items-center justify-between flex-wrap gap-2 mb-2">
        <h2 class="text-lg font-semibold">Refused referral rewards</h2>
        <span class="badge badge-blue" data-fraud-open-count>${plural(D.open || 0, 'open flag', 'open flags')}</span>
      </div>
      <p class="text-sm text-gray-600 mb-3" data-referral-fraud-guide>${D.guide}</p>
      <p class="text-xs text-gray-500 mb-4" data-fraud-inline-guide>A flag is written the moment a reward is refused — never later by hand — and clearing it only records your review: the points stay unpaid. The rules themselves are the referral ladder's abuse settings, so this screen shows what fired and links to where the ceiling is set.</p>

      <h3 class="text-md font-semibold mb-2">Waiting for a decision (${open.length})</h3>
      ${open.length > 0
        ? html`<div class="overflow-x-auto"><table class="table w-full text-sm">
            <thead><tr><th>Refused at</th><th>Why it fired</th><th>IP</th><th>Friend</th><th>Status</th><th>Decision</th></tr></thead>
            <tbody>${open.map(openRow)}</tbody>
          </table></div>`
        : html`<div class="text-sm text-gray-500 mb-4" data-fraud-none-open>Nothing is waiting. Every referral that arrived on this campaign was paid, or its flag has already been reviewed.</div>`}

      ${cleared.length > 0 && html`<div class="mt-6">
        <h3 class="text-md font-semibold mb-2">Reviewed and cleared (${cleared.length})</h3>
        <div class="overflow-x-auto"><table class="table w-full text-sm">
          <thead><tr><th>Refused at</th><th>Why it fired</th><th>Friend</th><th>Status</th><th>Why it was cleared</th><th>Cleared by</th><th>Cleared at</th></tr></thead>
          <tbody>${cleared.map(clearedRow)}</tbody>
        </table></div>
      </div>`}

      <div class="flex items-center justify-between flex-wrap gap-2 mt-4">
        <span class="text-xs text-gray-500">The abuse ceiling, the same-IP refusal and the milestone bonus are set on the Referral ladder.</span>
        <button class="btn btn-sm btn-outline" data-fraud-open-ladder onClick=${() => go('referral-ladder')}>Open Referral ladder</button>
      </div>
    </div>`}
  </div>`;
};

register({
  // 16 is the Growth screen; 16.5 keeps the two referral screens adjacent without renumbering
  // every nav line below them (the shell sorts numerically, so a fractional order is legal).
  nav: [{ order: 16.5, id: 'referral-fraud', label: 'Referral fraud', icon: '🚩' }],
  views: { 'referral-fraud': ReferralFraudView },
});

/* The inline guide for the screen this module owns. Kept here so the screen, its nav line and its
 * guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "referral-fraud": {
    title: "Referral fraud",
    desc: "Every referral reward the abuse rules refused, per campaign, with the rule that fired (same person, same IP address, or too many joined referrals from one code in an hour). Clearing a flag records who reviewed it and why; it never pays the refused points. The rules are the referral ladder's own abuse settings, so there is no second fraud switch to keep in step.",
    actions: ["Read why a referral reward was refused", "Clear a flag with an audit note after review", "See who cleared a flag and why", "Open the Referral ladder to change the abuse ceiling"],
    guideHref: '/admin-guide.html#referral-fraud'
  }
});
