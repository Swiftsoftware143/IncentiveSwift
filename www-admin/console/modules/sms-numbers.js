/* IncentiveSwift admin console — module `sms-numbers`.
 *
 * Screen owned here: sms-numbers.
 *
 * THE ENDPOINT FAMILY THIS MODULE OWNS — and nothing else:
 *   GET    /api/v1/admin/sms/numbers         (list)
 *   POST   /api/v1/admin/sms/numbers         (assign)
 *   PUT    /api/v1/admin/sms/numbers/:id     (reassign / relabel / toggle)
 *   DELETE /api/v1/admin/sms/numbers/:id     (release)
 *
 * BLAST RADIUS (David's rule). Deleting this file and its import line in ../app.js removes exactly
 * this screen, its nav line and its API calls.
 *
 * WHAT IT DOES (David 2026-12-25): the operator buys numbers on the fleet Telnyx account and
 * assigns one to a workspace. The number is the workspace's sender identity in credits mode, and
 * inbound replies route to the account that owns the receiving number. Numbers are passed at cost
 * — this screen carries no price field on purpose.
 */

import { API, S, html, renderApp, viewState, setViewHash, register } from '../core.js';

const go = (id) => { S.view = id; setViewHash(id); renderApp(); };

const fmtDay = (s) => {
  if (!s) return '—';
  const d = new Date(s);
  return isNaN(d.getTime()) ? '—' : d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
};

const SmsNumbersView = () => {
  const st = viewState('sms-numbers', { data: null, busy: false, msg: '', err: '' });
  if (!st._loaded) { st._loaded = true; load(); }

  async function load() {
    st.err = '';
    try {
      st.data = await API.get('/admin/sms/numbers');
    } catch (e) {
      st.data = null;
      st.err = 'Could not load numbers: ' + ((e && e.message) || e);
    }
    renderApp();
  }

  async function assign(ev) {
    ev.preventDefault();
    if (st.busy) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    const f = ev.target;
    const body = {
      account_id: f.account_id.value.trim(),
      number: f.number.value.trim(),
      label: (f.label.value || '').trim() || null,
      messaging_profile_id: (f.messaging_profile_id.value || '').trim() || null,
    };
    try {
      await API.post('/admin/sms/numbers', body);
      st.msg = 'Number assigned.';
      f.reset();
      await load();
    } catch (e) {
      st.err = 'Could not assign the number: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  async function release(id) {
    if (st.busy) return;
    if (!confirm('Release this number? It frees it for reassignment.')) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    try {
      await API.del('/admin/sms/numbers/' + id);
      st.msg = 'Number released.';
      await load();
    } catch (e) {
      st.err = 'Could not release the number: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  async function reassign(id, currentAccount) {
    if (st.busy) return;
    const accountId = prompt('Reassign this number to an account id:', currentAccount || '');
    if (accountId === null || !accountId.trim()) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    try {
      await API.put('/admin/sms/numbers/' + id, { account_id: accountId.trim() });
      st.msg = 'Number reassigned.';
      await load();
    } catch (e) {
      st.err = 'Could not reassign the number: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  async function toggle(id, active) {
    if (st.busy) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    try {
      await API.put('/admin/sms/numbers/' + id, { active: !active });
      st.msg = 'Number ' + (active ? 'deactivated' : 'activated') + '.';
      await load();
    } catch (e) {
      st.err = 'Could not update the number: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  const rows = (st.data && st.data.numbers) || [];

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-3">
      <div>
        <h1 class="text-2xl font-bold">Phone numbers</h1>
        <p class="text-xs text-gray-500">Assign a number you bought on the fleet Telnyx account to a workspace. Numbers are passed at cost — there is no pricing here.</p>
      </div>
    </div>

    ${st.err && html`<div class="card mb-4" style="border-left:4px solid #dc2626">${st.err}</div>`}
    ${st.msg && html`<div class="card mb-4" style="border-left:4px solid #16a34a">${st.msg}</div>`}

    <div class="card mb-4">
      <h2 class="text-lg font-semibold mb-3">Assign a number</h2>
      <form onSubmit=${assign} class="grid grid-cols-1 md:grid-cols-4 gap-2" data-sms-number-form>
        <input class="input" name="account_id" placeholder="Account id (UUID)" required />
        <input class="input" name="number" placeholder="Number (E.164, e.g. +13055550100)" required />
        <input class="input" name="label" placeholder="Label (optional)" />
        <input class="input" name="messaging_profile_id" placeholder="Messaging profile / 10DLC (optional)" />
        <div class="md:col-span-4">
          <button class="btn btn-primary" disabled=${st.busy} data-sms-number-assign>Assign</button>
        </div>
      </form>
    </div>

    <div class="card">
      <h2 class="text-lg font-semibold mb-2">Assigned numbers</h2>
      ${rows.length === 0
        ? html`<div class="text-sm text-gray-500">No numbers assigned yet.</div>`
        : html`<table class="table w-full text-sm">
            <thead><tr><th>Number</th><th>Workspace</th><th>Label</th><th>Active</th><th>Assigned</th><th></th></tr></thead>
            <tbody>${rows.map(r => html`<tr data-sms-number-row>
              <td data-sms-number>${r.number}</td>
              <td><div>${r.account_email || r.account_name || r.account_id}</div><div class="text-xs text-gray-500">${r.account_id}</div></td>
              <td>${r.label || '—'}</td>
              <td>${r.active ? 'Yes' : 'No'}</td>
              <td class="text-xs">${fmtDay(r.assigned_at)}</td>
              <td class="text-right">
                <button class="btn btn-sm btn-outline" disabled=${st.busy} data-sms-number-reassign onClick=${() => reassign(r.id, r.account_id)}>Reassign</button>
                <button class="btn btn-sm btn-outline" disabled=${st.busy} onClick=${() => toggle(r.id, r.active)}>${r.active ? 'Deactivate' : 'Activate'}</button>
                <button class="btn btn-sm btn-danger" disabled=${st.busy} data-sms-number-release onClick=${() => release(r.id)}>Release</button>
              </td>
            </tr>`)}</tbody>
          </table>`}
    </div>
  </div>`;
};

register({
  nav: [{ order: 18, id: 'sms-numbers', label: 'Phone numbers', icon: '📞' }],
  views: { 'sms-numbers': SmsNumbersView },
});

Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "sms-numbers": {
    title: "Phone numbers",
    desc: "Assign a phone number you bought on the fleet Telnyx account to a workspace. The number is the workspace's sender identity when it texts with IncentiveSwift credits, and inbound replies route to the account that owns the receiving number. Numbers are passed at cost.",
    actions: [
      "Assign a number to a workspace",
      "Reassign, deactivate or release a number",
      "See which workspace owns each number"
    ]
  }
});
