/* IncentiveSwift admin console — module `support`.
 *
 * Screens owned here: feedback, support-tickets.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, _get, _patch, feedbackToast, html, renderApp, viewState, register } from '../core.js';
const EmojiBtn = (id) => html`<button type="button" class="btn btn-sm btn-outline" data-emoji-btn=${id} aria-haspopup="dialog" aria-label="Insert emoji" title="Insert emoji" style="padding:2px 8px;line-height:1.4">😀 Emoji</button>`;

import { isProbeOwner } from './impersonation.js';

const SupportTickets = () => {
  // `planMsg` is the answer to "did the workspace actually move?" (cron 2026-10-20). A green
  // "resolved" chip over a workspace still on Free is the dead end this screen now closes.
  const st = viewState('tickets', { list: [], showModal: false, detail: null, form: { subject:'', description:'', priority:'normal', category:'' }, newMsg:'', filter:'all', planState:'all', planMsg: null, loyaltyPlans: [], loyaltyMsg: null });
  const load = async () => { try { const d = await API.get(st.filter==='plan' ? '/support-tickets?plan_only=1' : '/support-tickets'); st.list = Array.isArray(d.tickets) ? d.tickets : []; renderApp(); } catch(e) { console.error(e); } };
  if (!st._loaded) { st._loaded = true; load(); }
  const openNew = () => { st.form = { subject:'', description:'', priority:'normal', category:'' }; st.showModal = true; renderApp(); };
  const create = async () => { if(!st.form.subject) return alert('Subject required'); try { await API.post('/support-tickets', st.form); st.showModal = false; load(); } catch(e){ alert('Error: ' + e.message); } };
  const openDetail = async (id) => { try { const d = await API.get('/support-tickets/' + id); st.detail = d; st.newMsg=''; st.loyaltyMsg = null; renderApp(); if (d && d.ticket && d.ticket.source === 'loyalty_plan_request' && !st.loyaltyPlans.length) loadLoyaltyPlans(); } catch(e){ alert(e.message); } };
  const closeDetail = () => { st.detail = null; load(); renderApp(); };
  // Resolving a plan request MOVES the workspace onto the plan it asked for (cron 2026-10-20).
  // The answer reports whether it moved; when it did not, the reason is shown rather than hidden.
  const updateStatus = async (id, status) => {
    try {
      const d = await API.put('/support-tickets/' + id, { status });
      const note = d && d.plan_note;
      st.planMsg = note
        ? { ok: !!(d && d.plan_applied), text: (d && d.plan_applied)
            ? ('Account switched to ' + note + '.')
            : ('The account was NOT switched: ' + note) }
        : null;
      openDetail(id); load();
    } catch(e){ alert(e.message); }
  };
  // A LOYALTY plan request needs its own control (cron 2026-11-08). The queue's Resolve moves
  // WORKSPACE plans only (`plans`); a loyalty plan lives in `loyalty_plans` with its own status on
  // the account, and the ONLY writer of that status used to be the Stripe webhook — which never
  // fires when no payment provider is stored, exactly the case that files this request. So the
  // request was read, resolved green and switched nothing. This is the missing half.
  const loadLoyaltyPlans = async () => {
    try { const d = await API.get('/loyalty/plans'); st.loyaltyPlans = Array.isArray(d) ? d : ((d && d.plans) || []); }
    catch(e) { st.loyaltyPlans = []; }
    renderApp();
  };
  const activateLoyalty = async () => {
    if (!st.detail) return;
    const sel = document.getElementById('loyalty-plan-pick');
    const slug = sel && sel.value;
    if (!slug) { st.loyaltyMsg = { ok: false, text: 'No loyalty plan is on sale on this installation.' }; renderApp(); return; }
    try {
      const d = await API.post('/admin/loyalty/activate', { ticket_id: st.detail.ticket.id, plan_slug: slug });
      st.loyaltyMsg = { ok: true, text: (d && d.message) || 'The plan is on.' };
    } catch(e) { st.loyaltyMsg = { ok: false, text: e.message || 'The switch failed.' }; }
    renderApp();
  };
  // A reply is either CUSTOMER-VISIBLE or an internal note (2026-10-19).
  // Before this, the one Post button hard-coded `is_internal: true`, so EVERY message an operator
  // wrote was a private note: the customer's dashboard could never show an answer to their request.
  // The customer's own Plan & billing screen now lists their request and the team's reply, and this
  // is the half that lets the team actually send one.
  const sendMsg = async (internal) => { if(!st.newMsg || !st.detail) return; try { await API.post('/support-tickets/' + st.detail.ticket.id + '/messages', { body: st.newMsg, is_internal: !!internal }); st.newMsg=''; openDetail(st.detail.ticket.id); } catch(e){ alert(e.message); } };
  const remove = async (id) => { if(!confirm('Delete this ticket?')) return; await API.del('/support-tickets/' + id); load(); };
  const badge = (s) => s==='open' ? 'badge badge-yellow' : s==='resolved' ? 'badge badge-green' : s==='in_progress' ? 'badge badge-blue' : 'badge badge-red';
  const prio = (p) => ({low:'Low',normal:'Normal',high:'High',urgent:'Urgent'}[p] || p);
  // A PLAN REQUEST is an ordinary support ticket that says where it came from (2026-10-20).
  // The customer's Plan & billing screen files one when they press "Request the <plan> plan",
  // because no payment provider is stored on this install — so this queue is the ONLY place the
  // buying requests appear, and until now nothing on the row told them apart from a question.
  // Two spellings are read: `source` is what the console files today; a legacy row can only be
  // recognised by the shape it was filed with (category 'billing', subject "<Move> request: <Plan> plan").
  // A LOYALTY plan request (`loyalty_plan_request`, filed by the customer dashboard when card
  // payment is not switched on for the install) is a buying request too and belongs in this same
  // queue: it is switched on by hand exactly like a workspace upgrade. It carries no `plan_slug`
  // because loyalty tiers live in `loyalty_plans`, not in `plans`, so resolving it switches no
  // workspace plan — the subject names the tier ("Loyalty plan request: Starter").
  const isLoyaltyPlanRequest = (t) => !!t && t.source === 'loyalty_plan_request';
  const isPlanRequest = (t) => !!t && (t.source === 'plan_request' || isLoyaltyPlanRequest(t)
    || (t.category === 'billing' && / request:.* plan$/i.test(String(t.subject || ''))));
  const planCount = st.list.filter(isPlanRequest).length;
  // THE OPERATOR QUEUE SPEAKS THREE STATES (contract 2026-11-27): open → contacted → closed.
  // The server's plan-only list carries `queue_status`; the detail read returns the STORED value,
  // so `canonStatus` mirrors the server's one-way mapping for the detail's three-state controls.
  const canonStatus = (s) => s==='open' ? 'open' : (s==='in_progress'||s==='pending'||s==='contacted') ? 'contacted' : (s==='resolved'||s==='closed'||s==='done'||s==='solved'||s==='declined'||s==='withdrawn') ? 'closed' : 'open';
  const planLabel = (t) => t.queue_status || canonStatus(t.status);
  const planBadge = (s) => s==='open' ? 'badge badge-yellow' : s==='contacted' ? 'badge badge-blue' : 'badge badge-green';
  // FEEDBACK FROM INSIDE THE PRODUCT (David 2026-11-11, B209). The customer console's Feedback
  // button writes to the `feedback` table through POST /api/v1/feedback — NOT to this ticket table.
  // This view used to offer a "Feedback (N)" chip that filtered `category='feedback'` /
  // `source='in_app_feedback'` tickets: no writer on the box has ever produced such a row (measured
  // 2026-11-20: the only ticket categories live are billing), so the chip read 0 for ever and the
  // operator's real queue was the separate Feedback screen all along. The chip is now a door to that
  // screen instead of a filter over a table nothing fills.
  const filtered = st.list.filter(t => st.filter==='all' ? true
    : st.filter==='plan' ? (st.planState==='all' ? true : planLabel(t)===st.planState) : t.status===st.filter);

  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Support Tickets</h2><p class="text-sm text-gray-500">Track and resolve support requests</p></div>
      <button class="bg-blue-600 text-white px-4 py-2 rounded text-sm" onClick=${openNew}>+ New Ticket</button>
    </div>
    <div class="flex gap-2 mb-4">
      ${st.filter==='plan' ? ['open','contacted','closed'].map(s => html`<button class="px-3 py-1 text-xs rounded-full border ${st.planState===s?'bg-blue-600 text-white':''}" onClick=${() => { st.planState = st.planState===s ? 'all' : s; renderApp(); }}>${s==='open'?'Open':s==='contacted'?'Contacted':'Closed'}</button>`)
        : ['all','open','in_progress','resolved','closed'].map(s => html`<button class="px-3 py-1 text-xs rounded-full border ${st.filter===s?'bg-blue-600 text-white':''}" onClick=${() => { st.filter=s; renderApp(); }}>${s==='in_progress'?'In Progress':s}</button>`)}
      <button data-plan-filter="1" class="px-3 py-1 text-xs rounded-full border font-medium ${st.filter==='plan'?'bg-blue-600 text-white':'text-blue-700 border-blue-300'}" onClick=${() => { st.filter = st.filter==='plan' ? 'all' : 'plan'; st.planState='all'; load(); }}>Plan requests (${planCount})</button>
      <button data-feedback-filter="1" class="px-3 py-1 text-xs rounded-full border font-medium text-indigo-700 border-indigo-300" title="Notes a customer sent from the Feedback button inside their dashboard — an idea, a problem or a complaint, with the screen it came from. They live on the Feedback screen, which also marks each one handled." onClick=${() => { S.view = 'feedback'; renderApp(); }}>Feedback queue →</button>
    </div>
    <div class="card overflow-hidden">
      <table class="table"><thead><tr><th>Subject</th><th>Account</th><th>Status</th><th>Priority</th><th>Category</th><th>Updated</th><th></th></tr></thead>
        <tbody>${filtered.map(t => html`<tr class="cursor-pointer" onClick=${() => openDetail(t.id)}>
          <td class="font-medium text-sm">${t.subject}${isPlanRequest(t) ? html` <span class="badge badge-blue" data-plan-request="1">Plan request</span>` : null}${(t.plan_name || t.plan_slug) ? html` <span class="badge" data-plan-asked=${t.plan_slug || t.plan_name} title=${t.plan_applied_at ? 'the account was moved onto this plan' : 'the account is NOT on this plan yet'}>${t.plan_name || t.plan_slug}${t.plan_applied_at ? ' · switched' : ''}</span>` : null}</td>
          <td class="text-xs text-gray-500" data-ticket-workspace=${t.account_email || ''}>${t.account_email || '—'}${isProbeOwner(t.account_email) ? html` <span class="badge badge-yellow" data-probe-row="1" title="filed by a fleet test harness — a probe, not a customer waiting to buy">probe</span>` : null}</td>
          <td><span class=${st.filter==='plan' ? planBadge(planLabel(t)) : badge(t.status)}>${st.filter==='plan' ? planLabel(t) : t.status}</span></td>
          <td class="text-sm">${prio(t.priority)}</td>
          <td class="text-sm text-gray-500">${t.category||'—'}</td>
          <td class="text-sm text-gray-500">${t.updated_at ? new Date(t.updated_at).toLocaleString() : '—'}</td>
          <td><button class="text-red-600 text-sm mr-2" onClick=${e => { e.stopPropagation(); remove(t.id); }}>Delete</button></td>
        </tr>`)}
        ${!filtered.length ? html`<tr><td colspan="7" class="text-center text-gray-400 py-8">${st.filter==='plan' ? 'No plan requests right now. A customer who presses "Request the plan" on their Plan & billing screen files one here.' : 'No tickets in this view. Open one with + New Ticket, or change the filter above.'}</td></tr>` : null}
        </tbody></table>
    </div>

    ${st.showModal ? html`<div class="fixed inset-0 bg-black bg-opacity-30 flex items-center justify-center z-50" onClick=${() => { st.showModal=false; renderApp(); }}>
      <div class="bg-white rounded-xl p-6 w-[500px] shadow-xl" onClick=${e => e.stopPropagation()}>
        <h3 class="font-bold mb-4">New Support Ticket</h3>
        <div class="space-y-3">
          <div><label class="block text-xs font-medium mb-1">Subject *</label><input class="border rounded px-3 py-2 w-full text-sm" value=${st.form.subject} onInput=${e => { st.form.subject=e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Description</label><textarea class="border rounded px-3 py-2 w-full text-sm" rows="3" value=${st.form.description} onInput=${e => { st.form.description=e.target.value; renderApp(); }}></textarea></div>
          <div class="grid grid-cols-2 gap-3">
            <div><label class="block text-xs font-medium mb-1">Priority</label><select class="border rounded px-3 py-2 w-full text-sm" value=${st.form.priority} onInput=${e => { st.form.priority=e.target.value; renderApp(); }}>${['low','normal','high','urgent'].map(p => html`<option>${p}</option>`)}</select></div>
            <div><label class="block text-xs font-medium mb-1">Category</label><input class="border rounded px-3 py-2 w-full text-sm" placeholder="bug / feature / billing..." value=${st.form.category} onInput=${e => { st.form.category=e.target.value; renderApp(); }} /></div>
          </div>
        </div>
        <div class="flex justify-end gap-2 mt-4">
          <button class="px-4 py-1.5 text-sm rounded border" onClick=${() => { st.showModal=false; renderApp(); }}>Cancel</button>
          <button class="px-4 py-1.5 text-sm rounded bg-blue-600 text-white" onClick=${create}>Create Ticket</button>
        </div>
      </div>
    </div>` : null}

    ${st.detail ? html`<div class="fixed inset-0 bg-black bg-opacity-40 flex items-center justify-center z-50">
      <div class="bg-white rounded-xl p-6 w-[620px] shadow-xl max-h-[85vh] overflow-y-auto">
        <div class="flex items-center justify-between mb-3">
          <h3 class="font-bold text-lg">${st.detail.ticket.subject}</h3>
          <button class="text-gray-500 text-xl" aria-label="Close details" onClick=${closeDetail}>×</button>
        </div>
        <div class="flex gap-3 mb-4">
          <span class=${st.filter==='plan' ? planBadge(planLabel(st.detail.ticket)) : badge(st.detail.ticket.status)}>${st.filter==='plan' ? planLabel(st.detail.ticket) : st.detail.ticket.status}</span>
          <span class="badge badge-blue">${prio(st.detail.ticket.priority)}</span>
          ${st.detail.ticket.category ? html`<span class="badge">${st.detail.ticket.category}</span>` : null}
        </div>
        ${(st.detail.ticket.account_name || st.detail.ticket.account_email) ? html`<div class="mb-4 text-sm" data-requester="1"><span class="text-gray-500">From:</span> <strong>${st.detail.ticket.account_name || 'Unnamed account'}</strong>${st.detail.ticket.account_email ? html` <span class="text-gray-500">(${st.detail.ticket.account_email})</span>` : null}</div>` : null}
        ${(st.detail.ticket.plan_name || st.detail.ticket.plan_slug) ? html`<div class="mb-4 text-sm" data-plan-detail="1"><span class="text-gray-500">Asks for:</span> <strong>${st.detail.ticket.plan_name || st.detail.ticket.plan_slug}</strong>${st.detail.ticket.plan_applied_at ? html` <span class="badge badge-green">switched to this plan</span>` : html` <span class="badge">not switched yet — Resolve does it</span>`}</div>` : null}
        ${st.planMsg ? html`<div class="rounded-lg p-3 text-sm mb-4 ${st.planMsg.ok ? 'bg-green-50 text-green-800' : 'bg-yellow-50 text-yellow-800'}" data-plan-msg=${st.planMsg.ok ? 'applied' : 'not-applied'}>${st.planMsg.text}</div>` : null}
        ${st.detail.ticket.source === 'loyalty_plan_request' ? html`<div class="rounded-lg p-3 mb-4" style="background:#f8fafc;border:1px solid #e2e8f0" data-loyalty-activate="1">
          <div class="text-sm font-semibold mb-1">Switch this loyalty plan on</div>
          <p class="text-xs text-gray-500 mb-2">A loyalty plan is not an account plan, so Resolve above cannot move it. Pick the plan this account asked for — the plan and its credit pool go live on their dashboard straight away.</p>
          <div class="flex gap-2">
            <select id="loyalty-plan-pick" class="border rounded px-3 py-2 text-sm flex-1">${(st.loyaltyPlans||[]).map(p => html`<option value=${p.slug}>${p.name}${p.monthly_price ? ' — $' + p.monthly_price + '/mo' : ''}</option>`)}</select>
            <button class="px-3 py-2 text-sm rounded bg-blue-600 text-white" data-loyalty-activate-btn="1" onClick=${activateLoyalty}>Switch it on</button>
          </div>
          ${st.loyaltyMsg ? html`<div class="rounded p-2 mt-2 text-sm ${st.loyaltyMsg.ok ? 'bg-green-50 text-green-800' : 'bg-yellow-50 text-yellow-800'}" data-loyalty-msg=${st.loyaltyMsg.ok ? 'on' : 'refused'}>${st.loyaltyMsg.text}</div>` : null}
        </div>` : null}
        ${st.detail.ticket.description ? html`<div class="bg-gray-50 rounded-lg p-3 text-sm mb-4">${st.detail.ticket.description}</div>` : null}
        <div class="space-y-2 mb-4">${(st.detail.messages||[]).map(m => html`<div class="rounded-lg p-3 text-sm ${m.is_internal?'bg-blue-50':'bg-gray-50'}"><span class="text-gray-400 text-xs mr-2">${new Date(m.created_at).toLocaleTimeString()}</span>${m.body}${m.is_internal?html` <span class="text-blue-500 text-xs">(internal — the customer never sees this)</span>`:html` <span class="text-green-600 text-xs">(sent to the customer)</span>`}</div>`)}</div>
        <div class="flex gap-2 mb-4 flex-wrap">
          <input id="ticket-msg" class="border rounded px-3 py-2 text-sm flex-1" placeholder="Write a reply to the customer..." value=${st.newMsg} onInput=${e => { st.newMsg=e.target.value; renderApp(); }} />
          ${EmojiBtn('ticket-msg')}
          <button class="px-3 py-2 text-sm rounded bg-blue-600 text-white" data-ticket-reply="customer" onClick=${() => sendMsg(false)}>Reply to customer</button>
          <button class="px-3 py-2 text-sm rounded bg-gray-200" data-ticket-reply="internal" onClick=${() => sendMsg(true)}>Internal note</button>
        </div>
        <div class="flex gap-2">
          ${st.filter==='plan' ? ['open','contacted','closed'].filter(s => s!==planLabel(st.detail.ticket)).map(s => html`<button class="px-3 py-1.5 text-xs rounded border" onClick=${() => updateStatus(st.detail.ticket.id, s)}>Set ${s==='open'?'Open':s==='contacted'?'Contacted':'Closed'}</button>`)
            : ['open','in_progress','resolved','closed'].filter(s => s!==st.detail.ticket.status).map(s => html`<button class="px-3 py-1.5 text-xs rounded border" onClick=${() => updateStatus(st.detail.ticket.id, s)}>Set ${s==='in_progress'?'In Progress':s}</button>`)}
        </div>
      </div>
    </div>` : null}
  </div>`;
};

// ---- REVIEWS & RATINGS ----

const Feedback = () => {
  const st = viewState('feedback', { list: [], err: '', busy: '' });
  const load = async () => {
    try {
      const data = await _get('/feedback');
      st.list = (data && data.feedback) || [];
      st.err = '';
      renderApp();
    } catch (e) {
      st.err = (e && e.message) || 'request failed';
      renderApp();
    }
  };
  if (!st._loaded) { st._loaded = true; load(); }
  const openCount = st.list.filter(f => String(f.status || 'open') !== 'handled').length;
  const setStatus = async (id, status) => {
    st.busy = String(id);
    renderApp();
    try {
      await _patch('/feedback/' + id, { status: status });
      const row = st.list.find(f => String(f.id) === String(id));
      if (row) row.status = status;
      feedbackToast(status === 'handled' ? 'Marked handled' : 'Reopened', false);
    } catch (e) {
      feedbackToast('Could not update: ' + ((e && e.message) || 'please try again'), true);
    } finally {
      st.busy = '';
      renderApp();
    }
  };
  return html`<div>
    <div class="mb-4">
      <h1 class="text-2xl font-bold text-gray-800">Feedback</h1>
      <p class="text-sm text-gray-500">What customers told us — idea, bug or complaint, with the account, person, app and screen it came from.${st.list.length ? html` <strong>${openCount} still open</strong> of ${st.list.length}.` : ''}</p>
    </div>
    ${st.err ? html`<div style="margin-bottom:12px;padding:10px 14px;border:1px solid #fecaca;background:#fef2f2;color:#991b1b;border-radius:10px;font-size:13px">Failed to load feedback: ${st.err}</div>` : ''}
    ${!st.err && !st.list.length ? html`<div class="card" style="text-align:center;padding:40px;color:#64748b">No feedback yet.</div>` : ''}
    ${st.list.map(f => {
      const handled = String(f.status || 'open') === 'handled';
      return html`<div class="card" style="margin-bottom:12px;${handled ? 'opacity:.75;' : ''}">
      <div style="display:flex;justify-content:space-between;gap:12px;margin-bottom:6px;flex-wrap:wrap;align-items:center">
        <strong style="text-transform:capitalize">${f.kind}</strong>
        <span style="display:flex;gap:10px;align-items:center;flex-wrap:wrap">
          <span style="font-size:.72rem;font-weight:600;padding:2px 8px;border-radius:99px;${handled ? 'background:#dcfce7;color:#166534' : 'background:#fef3c7;color:#92400e'}">${handled ? '✅ Handled' : '🕓 Open'}</span>
          <span style="color:#64748b;font-size:.75rem">${f.app} · ${f.screen} · ${f.created_at}</span>
        </span>
      </div>
      <p style="margin:0 0 6px;white-space:pre-wrap">${f.message}</p>
      <div style="display:flex;justify-content:space-between;gap:12px;align-items:center;flex-wrap:wrap">
        <div style="color:#64748b;font-size:.78rem">${[f.name, f.email].filter(Boolean).join(' · ') || 'unknown'}</div>
        <button type="button" class="btn btn-secondary" style="font-size:.75rem;padding:4px 10px" disabled=${st.busy === String(f.id)} onClick=${() => setStatus(f.id, handled ? 'open' : 'handled')}>${st.busy === String(f.id) ? 'Saving…' : (handled ? 'Reopen' : 'Mark handled')}</button>
      </div>
    </div>`;
    })}
  </div>`;
};


register({
  nav: [
  {
    "order": 2,
    "id": "feedback",
    "label": "Feedback",
    "icon": "\ud83d\udcac",
    "adminOnly": true
  },
  {
    "order": 31,
    "id": "support-tickets",
    "label": "Support Tickets",
    "icon": "\ud83c\udfab"
  }
],
  views: { 'feedback': Feedback, 'support-tickets': SupportTickets },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "support-tickets": { title: "Support Tickets", desc: "Support requests \u2014 yours to us, and any opened inside the account. The Plan requests button filters the queue down to customers who asked to buy a plan (a switch your team makes by hand, since no card is taken here), and each of those rows carries a Plan request badge. The Feedback chip beside it shows the notes a customer sent from the Feedback button in their own dashboard - an idea, a problem or a complaint, stamped with the screen it came from - and you answer them like any other ticket.", actions: ["Open a ticket", "Check a reply", "Filter the queue to the notes customers sent from the Feedback button"] , guideHref: '/admin-guide.html#support-tickets' },
  "feedback": { title: "Feedback", desc: "What operators and account holders have sent in through the console's feedback button: the message, the screen it came from and whether it has been handled. Marking one handled records that somebody read it; it does not reply to the sender.", actions: ["Read a message", "Mark it handled once it is dealt with"] , guideHref: '/admin-guide.html#feedback' }
});
