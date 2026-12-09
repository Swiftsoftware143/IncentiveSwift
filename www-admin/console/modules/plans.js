/* IncentiveSwift admin console — module `plans`.
 *
 * Screens owned here: my-plan, plans, plan-tiers.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, S, html, loadBuyRequests, renderApp, viewState, register } from '../core.js';
import { Campaigns } from './campaigns.js';

const Plans = () => {
  const st = viewState('plans', { list: [], pubById: {}, showModal: false, editItem: null, req: [] });
  // The list must come from the OPERATOR catalogue, GET /api/v1/admin/plans: the old
  // `API.get('/plans')` is the PUBLIC marketing listing, which (a) answers an envelope
  // `{plans:[…]}` that `Array.isArray(data) ? data : []` turned into [], so the table rendered
  // ZERO rows and the per-row Edit arm was unreachable, and (b) carries `monthly_price`, not the
  // `price_monthly` / `price_yearly` this editor round-trips. Measured live, kanban t_8e0ae96e.
  const load = async () => {
    try {
      const data = await API.get('/admin/plans');
      st.list = (data && data.plans) ? data.plans : (Array.isArray(data) ? data : []);
      // The price the public pricing page lists: GET /api/v1/plans maps `plans.price` ->
      // `monthly_price` (dashboard_handler.rs). GET /admin/plans never sends `price`, so it is
      // merged here by plan id. Display only — the editor's write path is untouched.
      st.pubById = {};
      try {
        const pub = await API.get('/plans');
        const rows = (pub && pub.plans) ? pub.plans : (Array.isArray(pub) ? pub : []);
        rows.forEach(r => { if (r && r.id != null && r.monthly_price != null) st.pubById[r.id] = r.monthly_price; });
      } catch (_) { st.pubById = {}; }
      // Purchase requests — upgrade attempts that never became money. `POST /api/v1/checkout/create`
      // records each refused attempt as `checkout_sessions.status = 'provider_missing'` and tells the
      // CUSTOMER "the platform team can activate this plan for your workspace by hand". Until this
      // card nothing in either console read those rows, so the promise had no screen behind it.
      try {
        const rq = await API.get('/admin/checkout-requests?limit=50');
        st.req = (rq && rq.requests) ? rq.requests : [];
      } catch (_) { st.req = []; }
      // CAN BUYERS PAY? (2026-11-17) The panel could show three sellable plans while NONE of them
      // carried a payment page and say nothing about it, so the operator only found out when a
      // buyer complained. GET /admin/plans/payment-readiness answers it in one read (paid plans,
      // how many carry a page, and whether the stored pages still open), so it loads with the
      // screen instead of waiting for a button press.
      try {
        st.ready = await API.get('/admin/plans/payment-readiness');
      } catch (_) { st.ready = null; }
      renderApp();
    } catch(e) { console.error(e); }
  };
  if (!st._loaded) { st._loaded = true; load(); }

  const show = (item) => { st.editItem = item; st.formSeeded = false; st.showModal = true; renderApp(); };
  const hide = () => { st.showModal = false; renderApp(); };
  // Close the loop the request table opens (cron 2026-10-23). The panel has always said "seat the
  // workspace on the plan they asked for" and offered no way to do it: the operator had to leave the
  // screen, find the workspace on Tiers, and guess which plan the row above meant. This posts the
  // app's ONE plan writer (POST /api/v1/admin/plans/assign -> plans_handler::assign_plan), the same
  // call the customer's own plan request closes through, so the tier written, the affiliate credit
  // and the request's own status all move together. The backend closes the pending request, which is
  // why the reload re-reads the list instead of deleting the row here.
  const give = async (q) => {
    if (!q || !q.plan_id || !q.account_id) return;
    st.busyReq = q.id; renderApp();
    try {
      await API.post('/admin/plans/assign', { account_id: q.account_id, plan_id: q.plan_id });
      st.busyReq = null; load();
      // The nav badge counts the same rows the assignment just closed: re-read it, or the operator
      // seats a workspace and still sees the old number.
      loadBuyRequests(true);
    } catch (e) {
      st.busyReq = null; renderApp();
      alert('Could not switch that account: ' + (e && e.message ? e.message : e));
    }
  };
  // The plan CRUD lives on /api/v1/admin/plans (+ /:id). The old `/plans` path answered live 404
  // on PUT and 405 on POST, so this editor's Save could never succeed (kanban t_8e0ae96e).
  //
  // A payment link the server could not VERIFY still SAVES (a Stripe/PayPal page refuses an automated
  // check, so refusing it would block a working link) and comes back as `link_warning`: the operator
  // is told to open it once himself instead of being shown a silent green tick.
  const save = async (data) => {
    try {
      const r = st.editItem ? await API.put('/admin/plans/' + st.editItem.id, data) : await API.post('/admin/plans', data);
      st.showModal = false; load();
      if (r && r.link_warning) alert(r.link_warning);
    } catch(e){ alert(e.message); }
  };

  // RE-OPEN EVERY STORED PAYMENT PAGE (2026-11-13). A plan's payment link is proven once, when it is
  // pasted; nothing looked again, so a page the provider retired left the plan reading sellable while
  // a buyer pressed Upgrade onto a dead page. This asks the question again and prints the verdict per
  // plan. Read-only: it opens the stored URLs and writes nothing, so it is safe to press any time.
  const checkPages = async () => {
    st.payCheckBusy = true; renderApp();
    try {
      const r = await API.post('/admin/plans/payment-pages/check', {});
      st.payCheck = r || null;
    } catch (e) {
      st.payCheck = { checked: 0, ok: 0, dead: 0, plans: [], note: 'Could not run the check: ' + (e && e.message ? e.message : e) };
    }
    st.payCheckBusy = false; renderApp();
  };

  return html`<div>
    <div class="flex items-center justify-between mb-4"><h2 class="text-xl font-bold">Plans</h2><div class="flex gap-2"><button class="btn btn-sm btn-outline" disabled=${st.payCheckBusy === true} onClick=${() => checkPages()}>${st.payCheckBusy === true ? 'Opening pages…' : 'Check payment pages'}</button><button class="btn btn-sm btn-blue" onClick=${() => { show(null); }}>+ Add Plan</button></div></div>
    ${st.payCheck ? html`<div class="card p-3 mb-4" data-pay-check-result="1" style=${'border-left:4px solid ' + ((st.payCheck.dead || 0) > 0 ? '#dc2626' : '#16a34a')}>
      <div class="font-bold text-base">${(st.payCheck.dead || 0) > 0 ? 'At least one payment page is dead' : ((st.payCheck.checked || 0) > 0 ? 'Every stored payment page opened' : 'No plan has a payment page yet')}</div>
      <div class="text-sm text-gray-600 mt-1">${st.payCheck.note || ''}</div>
      <div class="text-xs text-gray-400 mt-1">Checked ${st.payCheck.checked || 0} page(s) — ${st.payCheck.ok || 0} opened, ${st.payCheck.dead || 0} dead.</div>
      ${(st.payCheck.plans || []).length ? html`<table class="table mt-2"><thead><tr><th>Plan</th><th>Page</th><th>Verdict</th><th>HTTP</th></tr></thead><tbody>${(st.payCheck.plans || []).map(p => html`<tr><td class="font-medium">${p.name}</td><td class="text-xs break-all">${p.url}</td><td>${p.status}</td><td>${p.http || '—'}</td></tr>`)}</tbody></table>` : ''}
    </div>` : ''}
    ${st.ready ? html`<div class="card p-3 mb-4" data-pay-readiness=${st.ready.can_sell ? 'yes' : 'no'} style=${'border-left:4px solid ' + (st.ready.can_sell ? '#16a34a' : '#dc2626')}>
      <div class="font-bold text-base">${st.ready.can_sell ? 'Buyers can pay' : 'Buyers cannot pay'}</div>
      <div class="text-sm text-gray-600 mt-1">${st.ready.note || ''}</div>
      <div class="text-xs text-gray-400 mt-1">${st.ready.paid_plans || 0} paid plan(s) on sale, ${st.ready.plans_with_link || 0} with a payment page. Payment providers connected: ${st.ready.payment_providers || 0}.</div>
      ${(st.ready.unpayable_plans || []).length ? html`<div class="text-xs text-red-600 mt-1">No payment page: ${(st.ready.unpayable_plans || []).map(n => { const pl = (st.list || []).find(p => p && (p.slug === n || p.name === n || p.id === n)); return pl ? html`<button class="btn btn-sm btn-outline ml-1" data-unpayable-plan=${n} title="Open this plan and paste the payment link your provider gives you" onClick=${() => { show(pl); }}>${n} — add link</button>` : html`<span class="ml-1">${n}</span>`; })}</div>` : ''}
    </div>` : ''}
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Name</th><th>Monthly</th><th>Yearly</th><th>Payment link</th><th>Actions</th></tr></thead>
        <tbody>${st.list.map(p => html`<tr>
          <td class="font-medium">${p.name}</td>
          <td class="text-gray-500">${((st.pubById || {})[p.id] ?? p.price_monthly) ? '$' + ((st.pubById || {})[p.id] ?? p.price_monthly) : '-'}</td>
          <td class="text-gray-500">${p.price_yearly ? '$' + p.price_yearly : '-'}</td>
          <td class="text-gray-500">${p.purchase_url ? 'Set' : '-'}</td>
          <td><button class="btn btn-sm btn-outline" onClick=${() => { show(p); }}>Edit</button></td>
        </tr>`)}
        ${st.list.length === 0 && html`<tr><td colspan="5" class="text-center ${S.loadError ? 'text-red-500' : 'text-gray-400'} py-8">${S.loadError ? 'Not loaded - the request failed, so this is not a count of your records. The reason is at the top of the screen.' : 'No plans yet.'}</td></tr>`}
      </tbody></table>
      <div class="text-xs text-gray-400 px-3 py-2">Monthly is the price the public pricing page lists for this plan. The tier an account is actually seated on is on the Tiers screen.</div>
    </div>
    ${st.req.length > 0 && html`<div class="card p-0 overflow-hidden mt-4">
      <div class="px-3 pt-3 pb-2">
        <h3 class="font-bold text-base">Upgrade requests</h3>
        <p class="text-xs text-gray-500 mt-1">Accounts that pressed Upgrade while this installation had no payment provider connected. Nothing was charged. Press "Give them …" to seat the account on the plan it asked for — the same writer the Tiers screen and the customer's own plan request use, so the affiliate is credited and the request closes itself. Connect a provider under Payment providers and the next attempt charges normally.</p>
      </div>
      <table class="table"><thead><tr><th>When</th><th>Account</th><th>Plan they asked for</th><th>Amount</th><th>Status</th><th>Action</th></tr></thead>
        <tbody>${st.req.map(q => {
          const when = q.created_at ? new Date(q.created_at).toLocaleString() : '-';
          const label = q.status === 'provider_missing' ? 'No payment provider yet'
                      : (q.status === 'cancelled' ? 'Cancelled at checkout'
                      : (q.status === 'operator_activated' ? 'Switched by our team' : 'Checkout failed'));
          const cls = q.status === 'provider_missing' ? 'badge-yellow'
                    : (q.status === 'operator_activated' ? 'badge-green' : 'badge-red');
          return html`<tr>
            <td class="text-xs text-gray-500 whitespace-nowrap">${when}</td>
            <td>${q.account_name || q.account_email || '—'}</td>
            <td>${q.plan_name ? html`<span class="font-medium">${q.plan_name}</span>` : (q.plan_slug || '—')}</td>
            <td class="text-gray-500">${q.amount ? '$' + Number(q.amount).toFixed(2) : '—'}</td>
            <td><span class="badge ${cls}">${label}</span></td>
            <td>${(q.status === 'provider_missing' && q.plan_id && q.account_id)
              ? html`<button class="btn btn-sm btn-blue" disabled=${st.busyReq === q.id} onClick=${() => give(q)}>${st.busyReq === q.id ? 'Switching…' : 'Give them ' + (q.plan_name || 'this plan')}</button>`
              : html`<span class="text-xs text-gray-400">—</span>`}</td>
          </tr>`;
        })}</tbody></table>
    </div>`}
    ${st.showModal && html`<div class="modal" onClick=${e => e.target === e.currentTarget && (hide())}>
      <div class="modal-content"><h3 class="text-lg font-bold mb-4">${st.editItem ? 'Edit' : 'Add'} Plan</h3>
        ${(() => {
          // purchase_url is the plan's own hosted payment page (2026-10-24): with a link set, a
          // customer's Upgrade press is handed straight to it even when no payment provider is
          // connected here. It is a DRAFT field like the rest, so typing cannot be reverted.
          const pf = viewState('plans_form', { name: '', price_monthly: '', price_yearly: '', purchase_url: '' });
          // Seeded ON OPEN from the row. The draft itself lives in the shared object above, so a
          // re-render while the modal is open can no longer revert it (kanban t_8e0ae96e).
          if (!st.formSeeded) {
            pf.name = st.editItem?.name || '';
            pf.price_monthly = (st.editItem && st.editItem.price_monthly != null) ? String(st.editItem.price_monthly) : '';
            pf.price_yearly = (st.editItem && st.editItem.price_yearly != null) ? String(st.editItem.price_yearly) : '';
            pf.purchase_url = st.editItem?.purchase_url || '';
            st.formSeeded = true;
          }
          const numOrNull = (v) => (v === '' || v === null || v === undefined) ? null : Number(v);
          // The fields are the columns the CRUD route really reads and writes (the old `price` /
          // `interval` pair does not exist in the schema: `price` is read by the PUBLIC listing
          // only, and no migration ever created `interval`).
          return html`<div class="space-y-3">
            <div><label class="text-sm font-medium block mb-1">Name</label><input class="input" value=${pf.name} onInput=${e => { pf.name = e.target.value; }} /></div>
            <div><label class="text-sm font-medium block mb-1">Monthly price ($)</label><input type="number" class="input" value=${pf.price_monthly} onInput=${e => { pf.price_monthly = e.target.value; }} /></div>
            <div><label class="text-sm font-medium block mb-1">Yearly price ($)</label><input type="number" class="input" value=${pf.price_yearly} onInput=${e => { pf.price_yearly = e.target.value; }} /></div>
            <!-- A PLAN CAN CARRY ITS OWN PAYMENT PAGE (2026-10-24). The plans.purchase_url column has
                 existed since the table shipped and had NO box here, so on an install whose payment
                 providers table is EMPTY (this one) every press on Upgrade could only be refused even
                 when the operator already had a working way to be paid. Paste a Stripe Payment Link,
                 a PayPal button or any https payment page and the checkout hands the buyer to it.
                 Clearing the box removes the link (that is how a plan comes off sale-by-link). -->
            <div><label class="text-sm font-medium block mb-1">Payment link (optional)</label><input class="input" value=${pf.purchase_url} onInput=${e => { pf.purchase_url = e.target.value; }} placeholder="https://buy.stripe.com/..." />
              <p class="text-xs text-gray-500 mt-1">A hosted payment page for this plan. With a link set, a customer pressing Upgrade is taken straight to it even when no payment provider is connected here, and the request is still filed for you. Leave empty for no link.</p></div>
            <div class="flex gap-2 justify-end mt-4">
              <button class="btn btn-outline" onClick=${() => { hide(); }}>Cancel</button>
              <button class="btn" onClick=${() => save({name: pf.name, price_monthly: numOrNull(pf.price_monthly), price_yearly: numOrNull(pf.price_yearly), purchase_url: pf.purchase_url || ''})}>${st.editItem ? 'Save' : 'Add'}</button>
            </div>
          </div>`; })()}
      </div>
    </div>`}
  </div>`;
};

// ---- PLAN & PRICING (tenant-visible, read-only) ---- kanban t_c9182c26
// The marketing root promises "Upgrades and pricing are managed inside the platform when your
// program grows" (nginx/www/incentiveswift/index.html), but no TENANT-visible surface showed
// either: GET /api/v1/auth/me has always served the account's own tier (user.plan) and
// GET /api/v1/plans is the live PUBLIC catalogue -- nothing rendered them. This is the read-only
// half: the catalogue WITH prices, plus which one this account is on.
//
// Checkout is deliberately NOT wired here. POST /api/v1/checkout/create exists (src/billing/mod.rs)
// but no shipped surface calls it and no payment provider is configured, and a Buy button that
// cannot complete is exactly the defect this console was just burned by (t_70b96213 retired the
// dead /signup.html?plan=pro anchor for the same reason). Carded separately, kanban t_59a1b420.
// The upgrade path named below is the Support Ticket view, which is real and reachable.

const MyPlan = () => {
  // `term` is the billing term the visitor is shopping on (2026-11-11). The catalogue carries a
  // yearly price per plan and POST /checkout/create has accepted `billing_cycle: "year"` since
  // 2026-10-24 — but this screen could only ever ASK for a month, so the yearly figure was a number
  // nobody could buy.
  const st = viewState('my_plan', { me: null, plans: [], _loaded: false, err: null, term: 'month' });
  if (!st._loaded) { st._loaded = true;
    API.get('/auth/me').then(d => { st.me = (d && d.user) || null; renderApp(); }).catch(e => { st.err = e.message; renderApp(); });
    API.get('/plans').then(d => { st.plans = (d && d.plans) ? d.plans : (Array.isArray(d) ? d : []); renderApp(); }).catch(e => { st.err = e.message; renderApp(); });
  }
  const plan = (st.me && st.me.plan) || {};
  const curSlug = String(plan.slug || '').toLowerCase();
  const pretty = (k) => String(k == null ? '' : k).split('_').join(' ');
  const money = (v) => (v === null || v === undefined || v === '') ? '\u2014' : ('$' + v);
  const catalogue = st.plans || [];
  // The account's OWN price is read from /auth/me user.plan, which serves it from `plan_tiers`
  // (the entitlement/accounting identity) -- the SAME table the plan name/slug/limits come from.
  // It is deliberately NOT read from the public catalogue below: that is a DIFFERENT table
  // (`plans`, marketing/checkout) whose slugs agree with plan_tiers TODAY but are not constrained
  // to, so a slug join could show the tenant a price its tier does not carry
  // (kanban t_1a29087b, measured 2026-10-02: plan_tiers free 0/pro 49/enterprise 199,
  //  plans.price free 0/pro 49/enterprise 199). The catalogue still prices the OTHER plans.
  const ownMonthly = (plan.price_monthly === undefined || plan.price_monthly === null) ? null : plan.price_monthly;
  const ownAnnual = (plan.price_annual === undefined || plan.price_annual === null) ? null : plan.price_annual;
  const isCurrent = (p) => String(p.slug || '').toLowerCase() === curSlug;
  const featKeys = (plan.features && typeof plan.features === 'object') ? Object.keys(plan.features) : [];
  // The current-plan card's "Included:" line reads the SAME canonical labels the catalogue table
  // below shows, not the raw entitlement keys (measured 2026-10-18: this card listed "all
  // mechanics, credits monthly, mechanic spin wheel" while the table two inches below listed
  // "Spin to Win, All Mechanics" — one screen, two vocabularies). The catalogue row for the
  // tenant's OWN slug is the server-derived label list (GET /api/v1/plans); the entitlement key
  // map from /auth/me stays the fallback for a tier the catalogue does not list.
  const ownRow = catalogue.find(p => isCurrent(p));
  const includedBits = (ownRow && Array.isArray(ownRow.features) && ownRow.features.length)
    ? ownRow.features
    : featKeys.map(pretty);
  const limitBits = [];
  if (plan.max_campaigns !== undefined && plan.max_campaigns !== null) limitBits.push(plan.max_campaigns < 0 ? 'Unlimited campaigns' : (plan.max_campaigns + ' campaigns'));
  if (plan.max_entries_per_month !== undefined && plan.max_entries_per_month !== null) limitBits.push(plan.max_entries_per_month < 0 ? 'Unlimited entries per month' : (plan.max_entries_per_month + ' entries per month'));
  // NOTE (measured, kanban t_c9182c26): htm does NOT decode HTML entities in STATIC template text.
  // `&amp;` reached the DOM verbatim ("Plan &amp; Pricing") and the Chromium A/B caught it; write the
  // literal character. Only expressions interpolated as text are affected the same way -- the nav
  // label is a string interpolation and was always fine.

  // ── ONE PRESS ASKS FOR A BIGGER PLAN (2026-11-08) ────────────────────────────────────────────
  // This screen used to answer "ready for a bigger plan?" with a link to a GENERIC support ticket,
  // while the customer PORTAL's plan cards POST /api/v1/checkout/create — the door that, when this
  // installation has no payment provider connected, records a PROPER plan request (`source =
  // plan_request`) in the SAME press (the refusal body carries `request_recorded: true`). So the two
  // surfaces filed different things: a console customer's ask landed in the general ticket queue,
  // never in the operator's plan-request queue, where the plan asked for is known. This calls the
  // portal's own door, so both surfaces write the same row and the operator sees which plan was
  // pressed. A live provider hands back a checkout URL, which is followed exactly as the portal does.
  const askFor = async (p) => {
    if (st.askBusy) return;
    st.askBusy = true; st.askMsg = ''; st.askErr = ''; renderApp();
    try {
      const r = await fetch(window.location.origin + '/api/v1/checkout/create', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', ...(API.token ? { 'Authorization': 'Bearer ' + API.token } : {}) },
        body: JSON.stringify({
          plan_id: p.id,
          billing_cycle: (st.term === 'year' ? 'year' : 'month'),
          description: (p.slug || 'plan') + ' plan (' + (st.term === 'year' ? 'yearly' : 'monthly') + ')',
          success_url: window.location.origin + '/admin/?checkout=success',
          cancel_url: window.location.origin + '/admin/?checkout=cancelled'
        })
      });
      const d = await r.json().catch(() => ({}));
      const url = d && (d.url || d.checkout_url || d.session_url);
      if (r.ok && url) { st.askBusy = false; renderApp(); window.location.href = url; return; }
      if (d && d.request_recorded) {
        st.askMsg = 'Request filed for ' + (p.name || 'this plan') + '. Nothing has been charged — the team switches your account over and arranges billing with you directly.';
      } else if (r.ok) {
        st.askMsg = (d && d.message) || 'The checkout session was created.';
      } else {
        st.askErr = (d && (d.message || d.error)) || 'The upgrade could not be started right now.';
      }
    } catch (e) {
      st.askErr = 'The upgrade could not be started: ' + e.message;
    }
    st.askBusy = false; renderApp();
  };

  return html`<div>
    <div class="mb-4"><h2 class="text-xl font-bold">Plan & Pricing</h2>
      <p class="text-sm text-gray-500">Your plan, and what the other plans cost.</p></div>
    ${st.err && html`<div class="text-red-600 text-sm bg-red-50 p-2 rounded-lg mb-3">${st.err}</div>`}
    <div class="card">
      <div class="text-xs uppercase text-gray-400 font-semibold mb-1">Your current plan</div>
      ${st.me ? html`<div class="flex items-center gap-3 flex-wrap">
        <h3 class="text-lg font-bold">${plan.name || 'Free'}</h3>
        <span class="badge badge-blue">${money(ownMonthly) + ' per month'}</span>
      </div>
      ${st.me && ownAnnual > 0 && html`<div class="text-sm text-gray-600 mt-1">${money(ownAnnual)} per year if billed annually</div>`}
      <div class="text-sm text-gray-600 mt-2">${limitBits.length ? limitBits.join(' \u00b7 ') : 'Limits are set on your plan tier.'}</div>
      <div class="text-sm text-gray-600 mt-1">${includedBits.length ? 'Included: ' + includedBits.join(', ') : ''}</div>` :
      html`<div class="text-sm text-gray-500">Loading your plan\u2026</div>`}
    </div>
    <div class="card p-0 overflow-hidden">
      <div class="px-4 pt-3 pb-1 flex items-center gap-2 flex-wrap" data-term-switch="1">
        <span class="text-xs uppercase text-gray-400 font-semibold">Billing term</span>
        <button class=${'btn btn-sm' + (st.term === 'year' ? ' btn-outline' : '')} data-term="month" onClick=${() => { if (st.term !== 'month') { st.term = 'month'; st.askMsg = ''; st.askErr = ''; renderApp(); } }}>Monthly</button>
        <button class=${'btn btn-sm' + (st.term === 'year' ? '' : ' btn-outline')} data-term="year" onClick=${() => { if (st.term !== 'year') { st.term = 'year'; st.askMsg = ''; st.askErr = ''; renderApp(); } }}>Yearly — 2 months free</button>
        <span class="text-xs text-gray-500" data-term-note="1">${st.term === 'year' ? 'Prices are for a full year. A plan with no yearly price set cannot be chosen on this term.' : 'Prices are per month. Switch to yearly to see what a year costs.'}</span>
      </div>
      <table class="table"><thead><tr><th>Plan</th><th>Monthly</th><th>Yearly</th><th>Included</th><th></th></tr></thead>
        <tbody>${catalogue.map(p => html`<tr data-plan-row=${String(p.slug || '')}>
          <td class="font-medium">${p.name}</td>
          <td class="text-gray-500">${isCurrent(p) && ownMonthly !== null ? money(ownMonthly) : money(p.monthly_price)}</td>
          <td class="text-gray-500">${Number(p.annual_price) > 0
            ? html`<span data-plan-yearly=${String(p.annual_price)}>${money(p.annual_price)}</span><span class="text-xs text-gray-400"> a year${Number(p.monthly_price) > 0 && (Number(p.monthly_price) * 12 - Number(p.annual_price)) > 0 ? html` · save ${money((Number(p.monthly_price) * 12 - Number(p.annual_price)).toFixed(2))}` : ''}</span>`
            : '\u2014'}</td>
          <td class="text-gray-500">${Array.isArray(p.features) ? p.features.map(pretty).join(', ') : '\u2014'}</td>
          <td>${isCurrent(p) ? html`<span class="badge badge-green">Current</span>`
            : (Number(p.monthly_price) > 0
                ? (st.term === 'year' && !(Number(p.annual_price) > 0)
                    ? html`<button class="btn btn-sm" disabled title="This plan has no yearly price set, so it can only be bought monthly.">No yearly price</button>`
                    : html`<button class="btn btn-sm" data-choose-plan=${String(p.slug || '')} disabled=${!!st.askBusy} onClick=${() => askFor(p)}>Choose ${p.name}${st.term === 'year' ? ' \u2014 yearly' : ''}</button>`)
                : '')}</td>
        </tr>`)}
        ${catalogue.length === 0 && html`<tr><td colspan="5" class="text-center text-gray-400 py-8">Loading plans\u2026</td></tr>`}
      </tbody></table>
    </div>
    <div class="card text-sm text-gray-600">
      ${st.askMsg && html`<div class="text-green-700 bg-green-50 p-2 rounded-lg mb-2" data-plan-asked-msg="1">${st.askMsg}</div>`}
      ${st.askErr && html`<div class="text-red-600 bg-red-50 p-2 rounded-lg mb-2" data-plan-ask-err="1">${st.askErr}</div>`}
      Ready for a bigger plan? Press <strong>Choose</strong> on a plan above and we start the upgrade: a connected payment provider takes you to a secure checkout, and when none is connected the press files your request so we can switch your account over — billing is arranged with you directly. You can also <span class="text-blue-600 cursor-pointer font-medium" onClick=${() => { S.view = 'support-tickets'; renderApp(); }}>open a support ticket</span>.
    </div>
  </div>`;
};

// ---- PLAN TIERS (tier_features CRUD) ----

const PlanTiers = () => {
  const st = viewState('plantiers', { tiers: [], selectedId: null, features: [], editTier: null, editModal: false });

  const loadTiers = async () => { try { const d = await API.get('/admin/tiers'); st.tiers = d.tiers || []; renderApp(); } catch(e) { console.error(e); } };
  if (!st._loaded) { st._loaded = true; loadTiers(); }

  const selectTier = (tier) => { st.selectedId = tier.id; st.features = []; renderApp(); loadFeatures(tier.id); };
  const loadFeatures = async (tierId) => { try { const d = await API.get('/admin/tiers/' + tierId + '/features'); st.features = d.features || []; renderApp(); } catch(e) { alert(e.message); } };

  const toggleFeature = async (f, enabled) => {
    try { await API.put('/admin/tiers/' + st.selectedId + '/features/' + f.feature_key, { enabled, limit_value: f.limit_value ?? null }); loadFeatures(st.selectedId); }
    catch(e) { alert(e.message); }
  };
  const setLimit = async (f, val) => {
    const num = (val === '' || val === null || val === undefined) ? null : parseInt(val, 10);
    try { await API.put('/admin/tiers/' + st.selectedId + '/features/' + f.feature_key, { enabled: f.enabled, limit_value: num }); loadFeatures(st.selectedId); }
    catch(e) { alert(e.message); }
  };

  const openEdit = (tier) => { st.editTier = tier ? { ...tier } : null; st.editModal = true; renderApp(); };
  const closeEdit = () => { st.editModal = false; renderApp(); };
  const saveTier = async (data) => { try { await API.put('/admin/tiers/' + st.editTier.id, data); closeEdit(); loadTiers(); } catch(e) { alert(e.message); } };

  // Group features by category.
  const groups = {};
  (st.features || []).forEach(f => { const c = f.category || 'other'; (groups[c] = groups[c] || []).push(f); });
  const CATEGORY_ORDER = ['mechanic','delivery','branding','surface','module','loyalty','limits','billing'];
  const catKeys = Object.keys(groups).sort((a,b) => {
    const ia = CATEGORY_ORDER.indexOf(a), ib = CATEGORY_ORDER.indexOf(b);
    return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib);
  });

  const selected = (st.tiers || []).find(t => t.id === st.selectedId);

  return html`<div>
    <div class="mb-4">
      <h2 class="text-xl font-bold">Plan Tiers</h2>
      <p class="text-sm text-gray-500">Add or subtract features per tier. Changes hit the live runtime gate immediately.</p>
    </div>
    <div class="grid grid-cols-1 lg:grid-cols-4 gap-4">
      <div class="space-y-3">
        ${(st.tiers || []).map(t => html`<div class="card cursor-pointer ${st.selectedId === t.id ? 'ring-2 ring-blue-500' : ''}" onClick=${() => selectTier(t)}>
          <div class="flex items-center justify-between">
            <h3 class="font-bold">${t.name}</h3>
            <span class="badge ${t.is_active ? 'badge-green' : 'badge-red'}">${t.is_active ? 'Active' : 'Off'}</span>
          </div>
          <div class="text-sm text-gray-500">${t.slug}</div>
          <div class="text-sm font-medium mt-1">$${t.price_monthly ?? 0}<span class="text-xs text-gray-400">/mo</span></div>
          <!-- The custom-domain entitlement is a ROW (plan_tiers.custom_domain_allowed), shown here the
               same way the runtime reads it; the operator flips it on the Edit tier dialog. -->
          <div class="text-xs mt-1 ${t.custom_domain_allowed ? 'text-green-600' : 'text-gray-400'}" data-tier-custom-domains=${t.custom_domain_allowed ? 'yes' : 'no'}>Custom domains: ${t.custom_domain_allowed ? 'Yes' : 'No'}</div>
          <div class="mt-2"><button class="btn btn-sm btn-outline" onClick=${(e) => { e.stopPropagation(); openEdit(t); }}>Edit tier</button></div>
        </div>`)}
        ${(st.tiers || []).length === 0 && html`<div class="card text-center text-gray-400 py-8">No tiers found.</div>`}
      </div>
      <div class="lg:col-span-3">
        ${selected ? html`<div>
          <div class="card mb-4">
            <h3 class="font-bold mb-2">${selected.name} — Features</h3>
            <div class="flex flex-wrap gap-4 text-sm text-gray-600">
              <span>Campaigns: <b>${selected.max_campaigns ?? '—'}</b></span>
              <span>Entries/month: <b>${selected.max_entries_per_month ?? '—'}</b></span>
              <span>Annual: <b>$${selected.price_annual ?? 0}</b></span>
              <span>Custom domains: <b>${selected.custom_domain_allowed ? 'Yes' : 'No'}</b></span>
            </div>
          </div>
          ${catKeys.map(cat => html`<div class="card mb-4">
            <h4 class="font-bold text-sm uppercase text-gray-500 mb-3">${cat}</h4>
            <div class="space-y-2">
              ${groups[cat].map(f => html`<div class="flex items-center gap-3 py-1 border-b border-gray-100">
                <input type="checkbox" checked=${f.enabled} onChange=${(e) => toggleFeature(f, e.target.checked)} class="w-4 h-4" />
                <div class="flex-1">
                  <div class="text-sm font-medium">${f.label}</div>
                  <div class="text-xs text-gray-400 font-mono">${f.feature_key}</div>
                </div>
                <input type="number" class="input" style="width:90px" placeholder="limit" value=${f.limit_value ?? ''} onInput=${(e) => { f.limit_value = e.target.value === '' ? null : parseInt(e.target.value, 10); }} onBlur=${(e) => setLimit(f, e.target.value)} />
                <span class="badge ${f.enabled ? 'badge-green' : 'badge-red'}">${f.enabled ? 'ADDED' : 'REMOVED'}</span>
              </div>`)}
            </div>
          </div>`)}
        </div>` : html`<div class="card text-center text-gray-400 py-12">Select a tier to manage its features.</div>`}
      </div>
    </div>
    ${st.editModal && st.editTier ? html`<div class="modal" onClick=${(e) => e.target === e.currentTarget && closeEdit()}>
      <div class="modal-content">
        <h3 class="text-lg font-bold mb-4">Edit Tier</h3>
        ${(() => {
          let t = st.editTier;
          let name = t.name || '', slug = t.slug || '', pm = t.price_monthly ?? '', pa = t.price_annual ?? '', mc = t.max_campaigns ?? '', me = t.max_entries_per_month ?? '', active = t.is_active !== false, cd = t.custom_domain_allowed === true;
          return html`<div class="space-y-3">
            <div><label class="text-sm font-medium block mb-1">Name</label><input class="input" value=${name} onInput=${e => name = e.target.value} /></div>
            <div><label class="text-sm font-medium block mb-1">Slug</label><input class="input" value=${slug} onInput=${e => slug = e.target.value} /></div>
            <div class="grid grid-cols-2 gap-3">
              <div><label class="text-sm font-medium block mb-1">Price Monthly</label><input type="number" class="input" value=${pm} onInput=${e => pm = e.target.value} /></div>
              <div><label class="text-sm font-medium block mb-1">Price Annual</label><input type="number" class="input" value=${pa} onInput=${e => pa = e.target.value} /></div>
            </div>
            <div class="grid grid-cols-2 gap-3">
              <div><label class="text-sm font-medium block mb-1">Max Campaigns (-1 unlimited)</label><input type="number" class="input" value=${mc} onInput=${e => mc = e.target.value} /></div>
              <div><label class="text-sm font-medium block mb-1">Max Entries/Month (-1 unlimited)</label><input type="number" class="input" value=${me} onInput=${e => me = e.target.value} /></div>
            </div>
            <label class="flex items-center gap-2 text-sm"><input type="checkbox" checked=${active} onChange=${e => active = e.target.checked} /> Active</label>
            <div class="border-t border-gray-100 pt-3">
              <label class="flex items-center gap-2 text-sm font-medium"><input type="checkbox" checked=${cd} onChange=${e => cd = e.target.checked} data-field="custom_domain_allowed" /> Custom domains</label>
              <p class="text-xs text-gray-500 mt-1">Customers on this plan can point their own domain (for example offers.yourbusiness.com) at their pages. Off means the Domains screen shows them an upgrade panel instead of a form. Saving takes effect on the next request — no deploy, no restart.</p>
            </div>
            <div class="flex gap-2 justify-end mt-4">
              <button class="btn btn-outline" onClick=${closeEdit}>Cancel</button>
              <button class="btn" onClick=${() => saveTier({ name, slug, price_monthly: pm === '' ? null : parseFloat(pm), price_annual: pa === '' ? null : parseFloat(pa), max_campaigns: mc === '' ? null : parseInt(mc, 10), max_entries_per_month: me === '' ? null : parseInt(me, 10), is_active: active, custom_domain_allowed: cd })}>Save</button>
            </div>
          </div>`;
        })()}
      </div>
    </div>` : null}
  </div>`;
};

// ---- CAMPAIGNS ----

register({
  nav: [
  {
    "order": 25,
    "id": "my-plan",
    "label": "Plan & Pricing",
    "icon": "\ud83d\udcb3"
  },
  {
    "order": 27,
    "id": "plans",
    "label": "Plans",
    "icon": "\ud83d\udcb3",
    "adminOnly": true
  },
  {
    "order": 28,
    "id": "plan-tiers",
    "label": "Plan Tiers",
    "icon": "\ud83e\udd47",
    "adminOnly": true
  }
],
  views: { 'my-plan': MyPlan, 'plans': Plans, 'plan-tiers': PlanTiers },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "my-plan": { title: "Plan & Pricing", desc: "Your plan decides what is available to you. This is where you see it and upgrade.", actions: ["Compare plans", "Upgrade"] , guideHref: '/admin-guide.html#my-plan' },
  "plans": { title: "Plans", desc: "The plan catalogue customers can be on (operators only).", actions: ["Review a plan", "Edit its limits"] , guideHref: '/admin-guide.html#plans' },
  "plan-tiers": { title: "Plan Tiers", desc: "The definitions behind each plan tier (operators only).", actions: ["Review a tier", "Edit it"] , guideHref: '/admin-guide.html#plan-tiers' }
});

/* Used by another module in the console (one feature per file, explicit contract). */
export { Plans };
