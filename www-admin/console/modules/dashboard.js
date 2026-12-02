/* IncentiveSwift admin console — module `dashboard`.
 *
 * Screens owned here: provisioning, dashboard, analytics, portfolio.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, S, _get, html, isOperatorSession, renderApp, setViewHash, viewState, register } from '../core.js';
import { Tags } from './accounts.js';
import { Campaigns } from './campaigns.js';
import { ImpersonateAccounts, startImpersonation } from './impersonation.js';

const Dashboard = () => {
  const st = viewState('dashboard', {});
  if (!st._loaded) { st._loaded = true;
    API.get('/dashboard/stats').then(s => { Object.assign(st, s); renderApp(); }).catch(() => {});
  }
  // GET /api/v1/dashboard/activity had no caller on any served screen (route census, 2026-11-04):
  // an account-scoped feed of the last 20 entries across this workspace's own campaigns. Loaded
  // once alongside the counts; a failed load renders no panel rather than a false "nothing yet".
  if (!st._actLoaded) { st._actLoaded = true;
    API.get('/dashboard/activity').then(r => { st.activities = (r && Array.isArray(r.activities)) ? r.activities : []; renderApp(); }).catch(() => { st.activities = null; renderApp(); });
  }
  // MONEY READINESS (2026-11-07): whether THIS installation can actually take money -- the one
  // question an operator has no answer to on the dashboard, while every refused Upgrade is only a
  // 503 in a server log. Two reads, both already served to an operator session: the install's
  // payment-provider rows (`api_key_set` is what tells "a row exists" apart from "a row carries a
  // usable key") and the plan list (`purchase_url` is the hosted payment page an operator can paste
  // INSTEAD of keys, so a plan carrying one is sellable with no API key at all).
  // OPERATOR ONLY — measured 2026-11-07 in Chromium on a `company_admin` session: `/admin/plans`
  // answers 403 for a tenant (which the wrapped `API.get` turned into the shell's "This screen could
  // not load" banner), while `/payment-providers` IS tenant-readable — so this card rendered on a
  // CUSTOMER's dashboard telling them to "Press Provider Keys to connect Stripe" and that "none of
  // the 0 paid plans" carried a link, where 0 was the failed read and not the catalogue. The gate is
  // the server's own role rule, and the reads are the RAW getter, so a refusal cannot reach the banner.
  if (!st._moneyLoaded && isOperatorSession()) { st._moneyLoaded = true;
    Promise.all([
      _get('/payment-providers').catch(() => null),
      _get('/admin/plans').catch(() => null),
      // Whether the operator has written HOW a customer pays them. A failed read leaves null, so
      // the banner never claims the words are missing when it simply could not check (2026-11-18).
      _get('/admin/billing-settings').catch(() => null)
    ]).then(([pv, pl, paySet]) => {
      st._paySet = paySet ? !!(paySet.payment_instructions_set) : null;
      const items = pv && Array.isArray(pv.items) ? pv.items : null;
      if (!items) { st.money = null; renderApp(); return; }
      const usable = items.filter(p => p.api_key_set && p.is_active !== false);
      const plans = pl && Array.isArray(pl.plans) ? pl.plans : (Array.isArray(pl) ? pl : []);
      const paid = plans.filter(p => p.is_active !== false && (Number(p.price_monthly || 0) + Number(p.price_yearly || 0)) > 0);
      const linked = paid.filter(p => p.purchase_url && String(p.purchase_url).trim() !== '');
      st.money = {
        on: usable.length > 0,
        provider: usable[0] ? String(usable[0].provider_type || '') : '',
        paid: paid.length,
        linked: linked.length,
        linkedNames: linked.map(p => p.name).slice(0, 4)
      };
      renderApp();
    });
  }
  // GET SET UP (2026-10-27): a workspace that had never run anything saw five zeros and
  // nothing to press — the same "wall of zeros" the customer dashboard no longer shows
  // (bf4c1c83). Painted ONLY from a payload that actually CARRIES the count this account
  // owns (`total_campaigns` present and zero), so a failed or in-flight load can never
  // render it, and it disappears by itself the moment the first campaign exists.
  // WHAT THIS WORKSPACE IS USING (2026-11-07): the operator's own console showed aggregate
  // activity (campaigns / participants / entries) but never the three allowance-bearing counts
  // GET /api/v1/me/usage already answers for this account (leads, tags, entries this month).
  // Raw getter so a refusal renders no card instead of the shell's error banner.
  if (!st._useLoaded) { st._useLoaded = true;
    _get('/me/usage').then(u => { st.usage = (u && typeof u === 'object' && !Array.isArray(u)) ? u : null; renderApp(); }).catch(() => { st.usage = null; renderApp(); });
  }
  const hasCount = st.total_campaigns !== undefined && st.total_campaigns !== null && isFinite(Number(st.total_campaigns));
  const empty = hasCount && Number(st.total_campaigns) === 0;
  const go = (id) => { S.view = id; setViewHash(id); renderApp(); };
  return html`<div>
    <h2 class="text-xl font-bold mb-4">Dashboard</h2>
    ${st.money && html`<div class="card mb-4" data-console="money-readiness" data-money-state=${st.money.on ? 'open' : (st.money.linked ? 'links' : 'closed')}>
      ${st.money.on
        ? html`<p class="text-sm text-gray-700">✅ <strong>Upgrades are open.</strong> Pressing Upgrade sends a buyer to ${st.money.provider ? st.money.provider.charAt(0).toUpperCase() + st.money.provider.slice(1) : 'the connected provider'} to pay, and the provider tells this installation when the money arrived.</p>`
        : (st.money.linked
          ? html`<p class="text-sm text-gray-700">✅ <strong>Upgrades work on ${st.money.linked} paid plan${st.money.linked === 1 ? '' : 's'}.</strong> ${st.money.linkedNames.join(', ')} carr${st.money.linked === 1 ? 'ies' : 'y'} a payment link, so pressing Upgrade there opens that page and you switch the plan on once you confirm the payment. ${Math.max(0, st.money.paid - st.money.linked) === 0 ? 'Every paid plan can be bought.' : 'The other ' + Math.max(0, st.money.paid - st.money.linked) + ' paid plan' + (Math.max(0, st.money.paid - st.money.linked) === 1 ? '' : 's') + ' can only ask the team.'}</p>`
          : html`<p class="text-sm text-gray-700">⚠️ <strong>This installation cannot take money yet.</strong> No payment provider is connected and none of the ${st.money.paid} paid plan${st.money.paid === 1 ? '' : 's'} carries a payment link, so every press on Upgrade can only ask the team. Press <strong>Provider Keys</strong> to connect Stripe, or paste a payment link on a paid plan in <strong>Plans</strong>. ${st._paySet === false ? 'Neither of those needs an account today: the option that needs nothing at all is writing how you take payment \u2014 bank transfer, invoice, anything \u2014 in <strong>Billing</strong>. Those words appear on the customer\u2019s Upgrade screen and on the public pricing page, so a buyer who asks to buy always has something to act on.' : ''}</p>`)}
    </div>`}
    ${Array.isArray(st.plan_mix) && st.plan_mix.length > 0 && html`<div class="card mb-4" data-console="revenue-at-list">
      <h3 class="text-base font-bold text-gray-800">Revenue at list price</h3>
      <p class="text-xs text-gray-500 mb-3">What the ${Number(st.workspaces_total) || 0} account${(Number(st.workspaces_total) || 0) === 1 ? ' is' : 's are'} held to, priced at each plan\u2019s own rate. This is list price, not money collected \u2014 a purchase only counts once its payment completed.</p>
      <div class="grid grid-cols-2 md:grid-cols-3 gap-4">
        <div class="stat-card"><div class="stat-value" data-revenue="workspaces">${Number(st.workspaces_total) || 0}</div><div class="stat-label">Accounts</div></div>
        <div class="stat-card"><div class="stat-value" data-revenue="monthly">${'$' + (Number(st.plan_value_monthly) || 0).toFixed(2)}</div><div class="stat-label">Plan Value / mo</div></div>
        <div class="stat-card"><div class="stat-value" data-revenue="yearly">${'$' + (Number(st.plan_value_yearly) || 0).toFixed(2)}</div><div class="stat-label">Plan Value / yr</div></div>
      </div>
      <div class="flex flex-wrap gap-2 mt-3">${st.plan_mix.map(m => html`<span class="text-xs px-2 py-1 rounded" style="background:#f3f4f6" data-plan-bucket=${m.plan_slug}>${m.plan_name} \u00b7 ${Number(m.accounts) || 0}</span>`)}</div>
      ${Number(st.checkouts_refused) > 0
        ? html`<p class="text-sm mt-3" style="color:#b45309" data-revenue="refused">\u26a0\ufe0f ${Number(st.checkouts_refused)} purchase${Number(st.checkouts_refused) === 1 ? '' : 's'} could not be taken \u2014 the buyer pressed Upgrade and no payment provider was there to charge. They are listed in <strong>Accounts</strong>, where you can switch the plan on by hand.</p>`
        : html`<p class="text-sm mt-3" style="color:#047857" data-revenue="refused">\u2705 No refused purchases \u2014 nobody has pressed Upgrade and been turned away.</p>`}
    </div>`}
    ${empty && html`<div class="card mb-4" data-console="get-set-up">
      <div class="flex items-start gap-3">
        <div class="text-2xl">🚀</div>
        <div>
          <h3 class="text-base font-bold text-gray-800">Get set up</h3>
          <p class="text-sm text-gray-600 mt-1">This account has no campaigns yet. A campaign is the page people take part in \u2014 a quiz, a poll, a raffle or a loyalty card. Create one and its prize pool, points and entries all start filling in here.</p>
          <div class="flex flex-wrap gap-2 mt-3">
            <button type="button" class="btn" data-step="campaigns" onClick=${() => go('campaigns')}>Create your first campaign</button>
            <button type="button" class="btn" data-step="prizes" onClick=${() => go('prizes')}>Set up a prize pool</button>
            <button type="button" class="btn" data-step="loyalty" onClick=${() => go('loyalty')}>See how loyalty works</button>
          </div>
        </div>
      </div>
    </div>`}
    <div class="grid grid-cols-2 md:grid-cols-3 gap-4">
      <div class="stat-card"><div class="stat-value">${st.total_campaigns ?? '...'}</div><div class="stat-label">Campaigns</div></div>
      <div class="stat-card"><div class="stat-value">${st.total_participants ?? '...'}</div><div class="stat-label">Participants</div></div>
      <div class="stat-card"><div class="stat-value">${st.total_entries ?? '...'}</div><div class="stat-label">Entries</div></div>
      <div class="stat-card"><div class="stat-value">${st.total_points ?? '...'}</div><div class="stat-label">Points Awarded</div></div>
      <div class="stat-card"><div class="stat-value">${st.total_rewards ?? '...'}</div><div class="stat-label">Rewards</div></div>
    </div>
    ${st.usage && html`<div class="card mt-4" data-console="plan-usage" data-plan-slug=${st.usage.plan ? st.usage.plan.slug : ''}>
      <h3 class="text-base font-bold text-gray-800">What this account is using</h3>
      <p class="text-xs text-gray-500 mb-2" data-usage-plan>${st.usage.plan
        ? (st.usage.plan.assigned === false
            ? 'No plan assigned yet \u2014 the ' + st.usage.plan.name + ' limits apply until you choose one.'
            : 'Your plan: ' + st.usage.plan.name + (Number(st.usage.plan.price_monthly) > 0 ? ' \u00b7 $' + Number(st.usage.plan.price_monthly).toFixed(2) + '/mo' : '') + '. Every figure below is shown against what your plan carries.')
        : 'Live counts from the server, beside the allowance your plan carries.'}</p>
      <div class="grid grid-cols-2 md:grid-cols-4 gap-3">
        <div class="stat-card" data-usage="leads"><div class="stat-value">${window._usageFig(st.usage.leads ?? '...', st.usage.plan && st.usage.plan.max_leads)}</div><div class="stat-label">Leads</div></div>
        <div class="stat-card" data-usage="tags"><div class="stat-value">${window._usageFig(st.usage.tags ?? '...', st.usage.plan && st.usage.plan.max_tags)}</div><div class="stat-label">Tags</div></div>
        <div class="stat-card" data-usage="entries"><div class="stat-value">${window._usageFig(st.usage.entries_this_month ?? '...', st.usage.plan && st.usage.plan.max_entries_per_month)}</div><div class="stat-label">Entries this month</div></div>
        <div class="stat-card" data-usage="campaigns"><div class="stat-value">${window._usageFig(st.usage.campaigns ?? '...', st.usage.plan && st.usage.plan.max_campaigns)}</div><div class="stat-label">Campaigns</div></div>
      </div>
      <button type="button" class="btn mt-3" data-step="my-plan" onClick=${() => go('my-plan')}>See your plan and its limits</button>
    </div>`}
    <p class="text-xs text-gray-500 mt-4">Every figure is this account's own activity.</p>
    <div class="card mt-4" data-console="recent-activity">
      <h3 class="text-base font-bold text-gray-800">Recent activity</h3>
      <p class="text-xs text-gray-500 mb-2">The newest entries across your campaigns, latest first.</p>
      ${Array.isArray(st.activities) && st.activities.length === 0 && html`<p class="text-sm text-gray-500" data-activity-empty="1">No entries yet. When someone takes part in one of your campaigns, it appears here.</p>`}
      ${Array.isArray(st.activities) && st.activities.length > 0 && html`<ul class="text-sm divide-y">${st.activities.slice(0, 10).map(a => html`<li class="py-2 flex items-start justify-between gap-3" data-activity-row="1"><span><span class="font-medium text-gray-800">${a.participant}</span> · ${a.action}</span><span class="text-xs text-gray-400 whitespace-nowrap">${a.created_at ? new Date(a.created_at).toLocaleString() : ''}</span></li>`)}</ul>`}
    </div>
  </div>`;
};

// ---- PORTFOLIO ----

const Portfolio = () => {
  const st = viewState('portfolio', { list: [], showModal: false, editItem: null, search: '', picker: false });
  const load = async () => { try { const data = await API.get('/portfolio-companies'); st.list = (data && data.companies) ? data.companies : (Array.isArray(data) ? data : []); renderApp(); } catch(e) { try { const data2 = await API.get('/portfolio-companies'); st.list = (data2 && data2.companies) ? data2.companies : (Array.isArray(data2) ? data2 : []); renderApp(); } catch(e2) { console.error(e2); } } };
  if (!st._loaded) { st._loaded = true; load(); }

  // DRAFT-IN-LOCALS (kanban t_8e0ae96e): this modal used to initialise its fields from
  // `st.editItem` in per-render locals inside the template IIFE, so EVERY renderApp() re-seeded
  // them from the stored row and erased whatever the operator had typed (the view's own Search
  // box, the list load() after a save, a poll) — Save then wrote the row's old values back. The
  // draft now lives in the SHARED viewState object and is seeded ON OPEN only: the shape the Tags
  // modal (t_286aead1) and the Campaigns form (t_f4aefe45) already use.
  const show = (item) => { st.editItem = item; st.formSeeded = false; st.showModal = true; renderApp(); };
  const hide = () => { st.showModal = false; renderApp(); };
  const save = async (data) => {
    try { if(st.editItem) await API.put('/portfolio-companies/' + st.editItem.id, data); else await API.post('/portfolio-companies', data); st.showModal = false; load(); } catch(e){ alert(e.message); }
  };
  const remove = async (id) => { if(!confirm('Delete this portfolio company?')) return; await API.del('/portfolio-companies/' + id); load(); };
  // OPENING A COMPANY FROM HERE (David, 2026-11-20) — the per-row way in the screen never had.
  // It impersonates the company's OWN account (`own_account_id`, resolved by the server from the
  // accounts row behind it). NOT `account_id` blindly: a company added by hand through this screen
  // carries the OPERATOR's shared account there, so posting that starts a session as yourself —
  // the dead button t_3f5aab99 removed. The server publishes `null` for exactly those rows, and
  // this screen then says "No account" instead of offering a control that cannot work.
  const openCompany = async (c) => {
    if (!c.own_account_id) return;
    await startImpersonation({ id: c.own_account_id, name: c.account_name || c.name, email: c.account_email || c.email || '' });
  };
  // kanban t_3f5aab99 — the per-row "🔑 Impersonate" button that used to live here is GONE, and this
  // is why: it posted `company.account_id || company.id`, and `GET /portfolio-companies` selects
  // `WHERE account_id = <caller>`, so every row it could ever show belongs to the OPERATOR. The button
  // could only start a session as the operator themselves (JWT role stayed `admin`) — a support
  // session for a real tenant was unreachable from the console. The screen's Impersonate control is
  // now the header button below, which opens the account picker (`ImpersonateAccounts`).

  const filtered = st.list.filter(c => !st.search || (c.name||'').toLowerCase().includes(st.search.toLowerCase()) || (c.slug||'').toLowerCase().includes(st.search.toLowerCase()) || (c.domain||'').toLowerCase().includes(st.search.toLowerCase()));

  return html`<div>
    <div class="flex items-center justify-between mb-4"><h2 class="text-xl font-bold">Portfolio Companies</h2><div class="flex gap-2 items-center"><input class="input" style="width:240px" placeholder="Search..." value=${st.search || ''} onInput=${e => { st.search = e.target.value; renderApp(); }} /><button id="pf-impersonate" class="btn btn-sm btn-blue" title="Start a support session as another account" onClick=${() => { st.picker = !st.picker; renderApp(); }}>🔑 Impersonate an account</button><button class="btn btn-sm btn-green" onClick=${() => { show(null); }}>+ Add Company</button></div></div>
    <p class="text-sm text-gray-500 mb-3">Your own businesses. They are not customers and do not appear in the Tenants list. <strong>Open</strong> enters that company's own account.</p>
    ${st.picker && html`<${ImpersonateAccounts} />`}
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Company</th><th>Slug</th><th>Its own account</th><th>Actions</th></tr></thead>
        <tbody>${filtered.map(c => html`<tr data-portfolio-row=${c.id}>
          <td class="font-medium">${c.name}</td><td class="text-gray-500">${c.slug || c.domain || '-'}</td>
          <td class="text-gray-500">${c.own_account_id ? html`${c.account_name || c.account_email || 'account'} <span class="text-xs text-gray-400">${c.account_email || ''}</span>` : html`<span class="badge" style="background:#f3f4f6;color:#6b7280">No account</span>`}</td>
          <td>${c.own_account_id
            ? html`<button class="btn btn-sm btn-blue" data-portfolio-open=${c.id} onClick=${() => openCompany(c)}>Open</button>`
            : html`<button class="btn btn-sm btn-outline" disabled=${true} data-portfolio-no-account=${c.id} title="This company has no account of its own yet, so there is nothing to open.">No account</button>`}<button class="btn btn-sm btn-outline" onClick=${() => { show(c); }}>Edit</button><button class="btn btn-sm btn-red" onClick=${() => remove(c.id)}>Delete</button></td>
        </tr>`)}
        ${filtered.length === 0 && html`<tr><td colspan="4" class="text-center ${S.loadError ? 'text-red-500' : 'text-gray-400'} py-8">${S.loadError ? 'Not loaded - the request failed, so this is not a count of your records. The reason is at the top of the screen.' : 'No portfolio companies yet.'}</td></tr>`}
      </tbody></table>
    </div>
    ${st.showModal && html`<div class="modal" onClick=${e => e.target === e.currentTarget && (hide())}>
      <div class="modal-content"><h3 class="text-lg font-bold mb-4">${st.editItem ? 'Edit' : 'Add'} Portfolio Company</h3>
        ${(() => {
          const pf = viewState('portfolio_form', { name: '', slug: '' });
          if (!st.formSeeded) {
            pf.name = st.editItem?.name || '';
            pf.slug = st.editItem?.slug || '';
            st.formSeeded = true;
          }
          return html`<div class="space-y-3">
            <div><label class="text-sm font-medium block mb-1">Company Name</label><input class="input" value=${pf.name} onInput=${e => { pf.name = e.target.value; }} /></div>
            <div><label class="text-sm font-medium block mb-1">Slug</label><input class="input" value=${pf.slug} onInput=${e => { pf.slug = e.target.value; }} /></div>
            <div class="flex gap-2 justify-end mt-4">
              <button class="btn btn-outline" onClick=${() => { hide(); }}>Cancel</button>
              <button class="btn" onClick=${() => save({name: pf.name, slug: pf.slug})}>${st.editItem ? 'Save' : 'Add'}</button>
            </div>
          </div>`; })()}
      </div>
    </div>`}
  </div>`;
};

// ---- PLANS ----

const AnalyticsView = () => {
  const st = viewState('analytics', { loaded: false, busy: false, err: '', ov: null, co: null, ca: null, lo: null, detail: null, detailFor: '', detailErr: '', detailBusy: false });
  const load = async () => {
    st.busy = true; st.err = '';
    const one = async (p) => { try { return await API.get(p); } catch (e) { return null; } };
    const ov = await one('/analytics/overview');
    const co = await one('/analytics/contacts');
    const ca = await one('/analytics/campaigns');
    const lo = await one('/analytics/loyalty');
    st.ov = ov; st.co = co; st.ca = ca; st.lo = lo;
    st.busy = false; st.loaded = true;
    if (!ov && !co && !ca && !lo) st.err = 'The analytics routes did not answer, so nothing is shown here. Reload to try again.';
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const num = v => (typeof v === 'number' && isFinite(v)) ? String(v) : '—';
  const pct = v => (typeof v === 'number' && isFinite(v)) ? (v + '%') : '—';
  // Per-campaign drill-down. GET /analytics/campaigns/:slug has returned the entries timeline,
  // the source split, the prize distribution, the redemption rate and the loyalty bridge since the
  // route shipped, and nothing in this console ever read it — the Analytics panel could only show
  // account totals, so a customer could not answer "which campaign is working". A failed read says
  // what failed; it never paints a fabricated 0.
  const openDetail = async (c) => {
    if (!c || !c.slug) return;
    st.detailFor = c.slug; st.detail = null; st.detailErr = ''; st.detailBusy = true; renderApp();
    try {
      st.detail = await API.get('/analytics/campaigns/' + encodeURIComponent(c.slug));
      st.detailErr = '';
    } catch (e) {
      st.detail = null;
      st.detailErr = e.message || 'the campaign analytics route did not answer';
    }
    st.detailBusy = false; renderApp();
  };
  const closeDetail = () => { st.detailFor = ''; st.detail = null; st.detailErr = ''; renderApp(); };
  const ov = st.ov || {}, co = st.co || {}, lo = st.lo || {};
  const campaigns = (st.ca && st.ca.campaigns) || [];
  const programs = (lo.programs) || [];
  const tiles = [
    ['Campaigns', num(ov.total_campaigns)],
    ['Active campaigns', num(ov.active_campaigns)],
    ['Contacts', num(ov.total_contacts)],
    ['Entries', num(ov.total_entries)],
    ['Wins', num(ov.total_wins)],
    ['Win rate', pct(ov.win_rate_percent)],
    ['Loyalty members', num(ov.total_loyalty_members)],
    ['Points issued', num(ov.total_points_issued)],
  ];
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Analytics</h2><p class="text-sm text-gray-500">Live counts from this account's own analytics routes — overview, contacts, campaigns and loyalty. Every figure below is an answer from one of them.</p></div>
      <button class="border rounded px-3 py-1.5 text-sm" onClick=${load}>${st.busy ? 'Refreshing...' : 'Refresh'}</button>
    </div>
    ${st.err ? html`<div class="mb-3 text-sm text-red-600 bg-red-50 border rounded px-3 py-2">${st.err}</div>` : null}
    <div class="grid grid-cols-2 md:grid-cols-4 gap-3 mb-5">
      ${tiles.map(t => html`<div class="card p-4"><div class="text-xs text-gray-500">${t[0]}</div><div class="text-2xl font-bold">${t[1]}</div></div>`)}
    </div>
    <div class="card overflow-hidden mb-5">
      <div class="px-4 py-3 border-b text-sm font-medium">Campaign performance <span class="text-gray-400">(${(st.ca && st.ca.total != null ? st.ca.total : campaigns.length)})</span></div>
      <table class="table w-full">
        <thead><tr><th>Campaign</th><th>Type</th><th>Status</th><th>Entries</th><th>Unique</th><th>Wins</th><th>Win rate</th></tr></thead>
        <tbody>
          ${campaigns.map(c => html`<tr>
            <td class="font-medium text-sm"><button class="text-blue-600 underline" onClick=${() => openDetail(c)}>${c.name || c.slug || '—'}</button></td>
            <td class="text-sm">${String(c.type || '—').replace(/_/g, ' ')}</td>
            <td class="text-sm">${c.status || '—'}</td>
            <td class="text-sm">${num(c.total_entries)}</td>
            <td class="text-sm">${num(c.unique_contacts)}</td>
            <td class="text-sm">${num(c.total_wins)}</td>
            <td class="text-sm">${pct(c.win_rate)}</td>
          </tr>`)}
        </tbody>
      </table>
      ${!campaigns.length ? html`<div class="text-center text-gray-400 py-8">${st.loaded ? 'No campaigns yet' : 'Loading...'}</div>` : null}
    </div>
    ${st.detailFor ? html`<div class="card p-4 mb-5">
      <div class="flex items-center justify-between mb-2">
        <div class="text-sm font-medium">Campaign detail — ${(st.detail && st.detail.campaign && st.detail.campaign.name) || st.detailFor}</div>
        <button class="border rounded px-2 py-1 text-xs" onClick=${closeDetail}>Close</button>
      </div>
      ${st.detailBusy ? html`<div class="text-sm text-gray-400">Loading…</div>` : null}
      ${st.detailErr ? html`<div class="text-sm text-red-600">${st.detailErr}</div>` : null}
      ${(st.detail && !st.detailBusy) ? html`<div>
        <div class="grid grid-cols-2 md:grid-cols-5 gap-3 mb-3">
          ${(() => {
            const p = st.detail.performance || {}, b = st.detail.loyalty_bridge || {};
            const tl = st.detail.entries_over_time || [];
            const total = tl.reduce((a, r) => a + (Number(r.count) || 0), 0);
            return [
              ['Entries', num(total)],
              ['Redemptions', num(p.total_redemptions)],
              ['Redemption rate', pct(p.redemption_rate)],
              ['Avg score', num(p.avg_score)],
              ['Loyalty members', num(b.members_gained)],
            ].map(t => html`<div class="border rounded p-2"><div class="text-xs text-gray-500">${t[0]}</div><div class="text-lg font-bold">${t[1]}</div></div>`);
          })()}
        </div>
        <div class="grid md:grid-cols-3 gap-4 text-sm">
          <div><div class="font-medium mb-1">Top sources</div>
            ${(st.detail.source_breakdown || []).slice(0, 5).map(s => html`<div class="text-gray-600">${s.source}: <b>${s.count}</b> (${pct(s.percent)})</div>`)}
            ${!(st.detail.source_breakdown || []).length ? html`<div class="text-gray-400">no entries yet</div>` : null}</div>
          <div><div class="font-medium mb-1">Prizes won</div>
            ${(st.detail.win_rate_by_prize || []).slice(0, 5).map(p => html`<div class="text-gray-600">${p.prize_label}: <b>${p.total}</b></div>`)}
            ${!(st.detail.win_rate_by_prize || []).length ? html`<div class="text-gray-400">no wins yet</div>` : null}</div>
          <div><div class="font-medium mb-1">Loyalty bridge</div>
            <div class="text-gray-600">Auto-enrol: <b>${(st.detail.loyalty_bridge && st.detail.loyalty_bridge.auto_enroll) ? 'on' : 'off'}</b></div>
            <div class="text-gray-600">Points per play: <b>${num((st.detail.loyalty_bridge || {}).points_per_play)}</b></div>
            <div class="text-gray-600">Points awarded: <b>${num((st.detail.loyalty_bridge || {}).points_awarded)}</b></div></div>
        </div>
      </div>` : null}
    </div>` : null}
    <div class="grid md:grid-cols-2 gap-4">
      <div class="card p-4">
        <div class="text-sm font-medium mb-2">Contacts</div>
        <div class="text-sm text-gray-600">New in 30 days: <b>${num(co.new_contacts_30d)}</b></div>
        <div class="text-sm text-gray-600">Repeat entrants: <b>${num(co.repeat_entriers)}</b> (${pct(co.repeat_entry_rate)} of entrants)</div>
        <div class="text-sm text-gray-600">Entry growth: <b>${pct(ov.entry_growth_percent)}</b></div>
        ${(co.top_contacts || []).length ? html`<div class="mt-2 text-sm text-gray-500">Top: ${(co.top_contacts || []).map(t => (t.name || t.email || '—')).join(', ')}</div>` : null}
      </div>
      <div class="card p-4">
        <div class="text-sm font-medium mb-2">Loyalty <span class="text-gray-400">(${num(lo.total_programs)} program(s))</span></div>
        <div class="text-sm text-gray-600">Members: <b>${num(lo.total_members)}</b> · active in 30 days: <b>${num(lo.active_members_30d)}</b></div>
        <div class="text-sm text-gray-600">Points issued: <b>${num(lo.total_points_issued)}</b> · redeemed: <b>${num(ov.total_redemptions)}</b></div>
        ${programs.length ? html`<div class="mt-2 text-sm text-gray-500">${programs.map(p => (p.name || p.slug || '—')).join(', ')}</div>` : null}
      </div>
    </div>
  </div>`;
};

// ---- API KEYS ----

const ProvisioningView = () => {
  const st = viewState('provisioning', { data: null, error: null, saving: false, saved: false, loaded: false });
  const load = async () => {
    try { st.data = await API.get('/admin/provisioning-config'); st.error = null; }
    catch (e) { st.data = null; st.error = e.message || 'Could not load the provisioning settings'; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const save = async (patch_body) => {
    st.saving = true; st.saved = false; st.error = null; renderApp();
    try { st.data = await API.put('/admin/provisioning-config', patch_body); st.saved = true; }
    catch (e) { st.error = e.message || 'Could not save the provisioning settings'; }
    st.saving = false; renderApp();
  };
  const d = st.data;
  const keys = (d && d.setting_keys) || {};
  const hdr = html`<div class="mb-4">
      <h2 class="text-xl font-bold">Provisioning</h2>
      <p class="text-sm text-gray-500">Free accounts minted here when a FunnelSwift tag names this app</p>
    </div>`;
  if (st.error) return html`<div>${hdr}
    <div class="card"><p class="text-red-600 text-sm">${st.error}</p>
      <button class="btn btn-outline btn-sm mt-3" onClick=${load}>Retry</button></div></div>`;
  if (!d) return html`<div>${hdr}<div class="card text-sm text-gray-500">Loading…</div></div>`;
  const plans = Array.isArray(d.free_plans) ? d.free_plans : [];
  const badge = d.enabled
    ? html`<span class="badge badge-green">● ON — a tagged lead gets an account</span>`
    : html`<span class="badge badge-yellow">● OFF — the account door refuses with 403</span>`;
  return html`<div>${hdr}
    <div class="card">
      <div class="flex items-center justify-between mb-3">
        <div class="text-sm font-medium">Free accounts from tags</div>${badge}
      </div>
      <label class="flex items-center gap-2 text-sm mb-4">
        <input type="checkbox" checked=${!!d.enabled} disabled=${st.saving}
          onChange=${e => save({ enabled: e.target.checked })} class="w-4 h-4" />
        Mint a free account when a FunnelSwift tag names this app
      </label>
      <div class="mb-4">
        <label class="block text-xs font-medium mb-1">Entry tier for a minted account</label>
        <select class="input" disabled=${st.saving}
          onChange=${e => save({ entry_plan_slug: e.target.value })}>
          ${plans.length
            ? plans.map(p => html`<option value=${p.slug} selected=${p.slug === d.entry_plan_slug}>${p.name} (${p.slug})</option>`)
            : html`<option value=${d.entry_plan_slug || 'free'} selected>${d.entry_plan_slug || 'free'}</option>`}
        </select>
        <p class="text-xs text-gray-500 mt-1">Only this app's own free, active tiers are listed — a priced tier can never be seated on a tag-provisioned account.</p>
        ${d.entry_plan_resolves === false ? html`<p class="text-xs text-red-600 mt-1">The saved entry tier no longer resolves to a free, active tier here — pick one above and save.</p>` : null}
      </div>
      <p class="text-xs text-gray-500">Stored in <code>admin_settings</code> as <code>${keys.enabled || 'provision_from_tags_enabled'}</code> and <code>${keys.entry_plan_slug || 'provision_entry_plan_slug'}</code>. FunnelSwift sends the tagged lead's name and email here when a tag names this app.</p>
      ${st.saved ? html`<p class="text-xs mt-2" style="color:#065f46">Saved — the door reads this state now.</p>` : null}
    </div>
  </div>`;
};


register({
  nav: [
  {
    "order": 1,
    "id": "provisioning",
    "label": "Provisioning",
    "icon": "\ud83c\udff7",
    "adminOnly": true
  },
  {
    "order": 4,
    "id": "dashboard",
    "label": "Dashboard",
    "icon": "\ud83d\udcca"
  },
  {
    "order": 5,
    "id": "analytics",
    "label": "Analytics",
    "icon": "\ud83d\udcc8"
  },
  {
    "order": 26,
    "id": "portfolio",
    "label": "Portfolio",
    "icon": "\ud83c\udfe2",
    "adminOnly": true
  }
],
  views: { 'provisioning': ProvisioningView, 'dashboard': Dashboard, 'analytics': AnalyticsView, 'portfolio': Portfolio },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "dashboard": { title: "Dashboard", desc: "Your numbers at a glance \u2014 campaigns, participants and activity in one place.", actions: ["Scan recent activity", "Jump into a campaign"] , guideHref: '/admin-guide.html#dashboard' },
  "provisioning": { title: "Provisioning", desc: "Where a system tag can create a free account in another app. The switch controls whether tags auto-provision here.", actions: ["Turn automatic provisioning on or off", "Choose which free plan is given"] , guideHref: '/admin-guide.html#provisioning' },
  "portfolio": { title: "Portfolio", desc: "An operator view across the accounts you manage.", actions: ["Open an account", "Compare activity"] , guideHref: '/admin-guide.html#portfolio' },
  "analytics": { title: "Analytics", desc: "How your account is performing: campaigns, entries, wins, the win rate, redemptions, loyalty members and points issued. Below the totals, click a campaign's name to open that campaign's own numbers \u2014 its entries, redemptions and redemption rate, average score, the loyalty members it brought in, where the entries came from, which prizes were won and whether automatic loyalty enrolment is on. A campaign with no play yet says so rather than showing a zero, and a failed read names the reason.", actions: ["Read the account totals", "Click a campaign's name to open its own numbers", "Close the detail card when you are done"] , guideHref: '/admin-guide.html#analytics' }
});
