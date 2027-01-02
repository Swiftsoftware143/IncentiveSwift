/* IncentiveSwift admin console — module `hosting`.
 *
 * Screens owned here: domains, surfaces.
 *
 * API calls made here:
 *   GET    /api/v1/admin/domains              — the account's custom domains
 *   POST   /api/v1/admin/domains              — register one
 *   POST   /api/v1/admin/domains/:id/verify   — re-run the DNS check
 *   DELETE /api/v1/admin/domains/:id          — remove one
 *   GET    /api/v1/surfaces                   — the account's named embedding surfaces
 *   POST   /api/v1/surfaces                   — create one
 *   PUT    /api/v1/surfaces/:id               — rename one
 *   DELETE /api/v1/surfaces/:id               — remove one
 *
 * WHY THESE TWO LIVE HERE (kanban t_a08c2926). Both resources are OWNED BY THE CALLER'S ACCOUNT:
 * `surface_handler::list_domains` resolves the row owner with `resolve_owner_account_id` and filters
 * `custom_domains` by it, and `surfaces_handler` scopes every statement `WHERE account_id = $1`. So
 * neither is an operator/pool resource and neither may sit on an operator-only screen: `site-config`
 * is `adminOnly` (platform admins only), which would have left the paying tenant — whose plan is
 * what sells "custom domains and white label" — with no way to reach their own rows. This console IS
 * the tenant's management console (the customer dashboard's own "Admin Console — Campaigns, Loyalty,
 * Leads" button lands here), so both screens are reachable by the account that owns the data, and an
 * operator reaches a tenant's rows the way they reach everything else: through a support session.
 *
 * Deleting this file and its one import line in ../app.js removes exactly these two screens.
 */
import { API, html, renderApp, viewState, register } from '../core.js';

// ── Custom domains ──────────────────────────────────────────────────────────────────────────────
// `GET /api/v1/admin/domains` answers `{domains:[{id,domain,target_type,verification_token,
// verified_at,ssl_provisioned_at,is_active,created_at,updated_at}]}`. The route carries an /admin/
// prefix for historical reasons but is tenant-scoped (see the header): the rows below are the
// caller's own.
const DomainsView = () => {
  const st = viewState('domains', { list: [], loaded: false, status: '', bad: false, newDomain: '', adding: false, busy: '',
    // The tenant's own platform address (kanban t_a3b25c31): `GET /api/v1/account/subdomain` answers
    // {subdomain, suggestion, available, url, base_domain, custom_domains_allowed, plan_name}. The
    // SAME payload decides whether the custom-domain form below is a form or an upgrade panel, so the
    // gate is one row read, never a plan slug comparison in this file.
    addr: null, addrDraft: '', addrStatus: '', addrBad: false, addrSaving: false, addrFree: null, addrChecking: false });
  const load = async () => {
    try { const d = await API.get('/admin/domains'); st.list = (d && d.domains) || []; }
    catch (e) { st.list = []; st.status = 'Could not load your domains: ' + e.message; st.bad = true; }
    try { st.addr = await API.get('/account/subdomain'); }
    catch (e) { st.addr = null; }
    if (st.addr && st.addrDraft === '') st.addrDraft = st.addr.subdomain || st.addr.suggestion || '';
    st.loaded = true; renderApp();
  };
  if (!st.loaded) load();
  const say = (msg, bad) => { st.status = msg; st.bad = !!bad; renderApp(); };
  // Availability is checked as the customer types, with the public route (it answers one boolean
  // about one label — never whose it is). 350 ms debounce so a typed word is one request.
  const addrCheck = (v) => {
    st.addrDraft = v;
    if (st._t) clearTimeout(st._t);
    st._t = setTimeout(async () => {
      const name = (v || '').trim();
      if (!name) { st.addrFree = null; st.addrChecking = false; renderApp(); return; }
      st.addrChecking = true; renderApp();
      try {
        const d = await API.get('/subdomain-available?name=' + encodeURIComponent(name));
        st.addrFree = !!(d && d.available); st.addrStatus = (d && d.reason) || ''; st.addrChecking = false; renderApp();
      } catch (e) { st.addrFree = null; st.addrChecking = false; renderApp(); }
    }, 350);
  };
  const addrSave = async () => {
    const label = (st.addrDraft || '').trim();
    if (!label) { st.addrStatus = 'Type the address you want first.'; st.addrBad = true; renderApp(); return; }
    st.addrSaving = true; renderApp();
    try {
      const r = await API.put('/account/subdomain', { subdomain: label });
      st.addrSaving = false; st.addrDraft = ''; st.addrStatus = 'Saved. Your pages now live at ' + ((r && r.url) || label) + '.'; st.addrBad = false;
      load();
    } catch (e) { st.addrSaving = false; st.addrStatus = e.message; st.addrBad = true; renderApp(); }
  };
  // POST /api/v1/admin/domains — the server normalises what is pasted (a full URL is salvaged down to
  // its host) and refuses what can never be verified; its sentence is shown as-is.
  const add = async () => {
    const host = (st.newDomain || '').trim();
    if (!host) { say('Type the domain you want to use, for example offers.example.com.', true); return; }
    st.adding = true; renderApp();
    try {
      const r = await API.post('/admin/domains', { domain: host });
      st.newDomain = '';
      say('Added ' + ((r && r.domain && r.domain.domain) || host) + '. ' + ((r && r.verification_instructions) || ''), false);
      st.adding = false; load();
    } catch (e) { st.adding = false; say('Could not add that domain: ' + e.message, true); }
  };
  // POST /api/v1/admin/domains/:id/verify — no body (core.js API.post sends none when b is undefined).
  // The route answers 200 in EVERY outcome: `verified`, `pending` (the TXT record was not found) and
  // `already_verified`. So the response STATUS is read, never the HTTP code, and the list is reloaded
  // because the proof of a verification is the row's own `verified_at`.
  const verify = async (row) => {
    st.busy = row.id; renderApp();
    try {
      const r = await API.post('/admin/domains/' + row.id + '/verify');
      if (r && r.status === 'verified') say(row.domain + ' is verified — it can serve your pages now.', false);
      else if (r && r.status === 'already_verified') say(row.domain + ' was already verified.', false);
      else say((r && r.message) || ('Verification is still pending for ' + row.domain + '.'), true);
      st.busy = ''; load();
    } catch (e) { st.busy = ''; say('Could not run the check: ' + e.message, true); }
  };
  const remove = async (row) => {
    if (!confirm('Remove ' + row.domain + '? Anything already served on it stops working, and the host is freed for any account to register.')) return;
    st.busy = row.id; renderApp();
    try { await API.del('/admin/domains/' + row.id); st.busy = ''; say('Removed ' + row.domain + '.', false); load(); }
    catch (e) { st.busy = ''; say('Could not remove it: ' + e.message, true); }
  };
  const state = (row) => row.verified_at ? 'Verified' : 'Waiting for the DNS record';
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Domains</h2><p class="text-sm text-gray-500">Serve your campaigns, loyalty pages and embeds on your own host instead of ours.</p></div>
    </div>
    ${st.status ? html`<div class="text-sm mb-3 ${st.bad ? 'text-red-600' : 'text-green-600'}">${st.status}</div>` : null}
    <!-- YOUR ADDRESS (kanban t_a3b25c31). Every campaign, quiz, gallery and rules page is served on
         this own host, so the customer always knows the link they hand out. The suggestion comes from
         their business name; they confirm or edit it, availability is checked as they type, and the
         preview updates live. -->
    <div class="card" id="domains-address-card">
      <label class="block text-xs font-medium text-gray-600 mb-1">Your address</label>
      <p class="text-xs text-gray-400 mb-2">Your quizzes, campaigns and pages live on your own link. Pick the word in front of <code class="font-mono">.${(st.addr && st.addr.base_domain) || 'incentiveswift.com'}</code>.</p>
      ${st.addr ? html`<div>
        <div class="text-sm mb-2">Currently: ${st.addr.url ? html`<a class="text-blue-600 break-all" href=${st.addr.url} target="_blank" rel="noopener">${st.addr.url}</a>` : html`<span class="text-amber-600">not chosen yet</span>`}</div>
        <div class="flex gap-2">
          <input class="input" id="addrInput" aria-label="Your address" maxlength="30" value=${st.addrDraft} onInput=${e => addrCheck(e.target.value)} />
          <button class="bg-blue-600 text-white px-4 py-2 rounded text-sm" id="addrSave" disabled=${st.addrSaving} onClick=${addrSave}>${st.addrSaving ? 'Saving…' : 'Save'}</button>
        </div>
        <p class="text-xs mt-1 ${st.addrBad ? 'text-red-600' : (st.addrFree === false ? 'text-amber-600' : 'text-green-600')}" role="status">
          ${st.addrChecking ? 'Checking…' : (st.addrBad && st.addrStatus ? st.addrStatus : st.addrFree === false ? 'That address is already taken. Try another one.' : st.addrFree === true ? 'That address is free.' : '')}
        </p>
        <p class="text-sm mt-2">Preview: <b id="addrPreview">https://${(st.addrDraft || '').toLowerCase()}.${st.addr.base_domain}</b></p>
        ${st.addr.subdomain ? html`<p class="text-xs text-amber-600 mt-1">Changing this stops every link built on the old address. Anything already printed or shared will stop working.</p>` : null}
      </div>` : html`<div class="text-sm text-gray-400">Could not read your address. Reload the page and try again.</div>`}
    </div>
    ${st.addr && st.addr.custom_domains_allowed === false
      ? html`<div class="card" id="domains-upgrade-panel">
          <h3 class="font-bold text-sm mb-1">Custom domains</h3>
          <p class="text-sm text-gray-600">Your plan${st.addr.plan_name ? html` (<b>${st.addr.plan_name}</b>)` : ''} does not include custom domains. Upgrade to add your own.</p>
          <p class="text-xs text-gray-400 mt-1">With a paid plan you point a domain you already own (for example offers.yourbusiness.com) at these same pages. Until then your address above is the link to share.</p>
          <div class="mt-3"><button class="btn btn-sm" onClick=${() => { if (window._goMyPlan) window._goMyPlan(); }}>See plans</button></div>
        </div>`
      : html`<div class="card">
      <label class="block text-xs font-medium text-gray-600 mb-1">Add a domain you own</label>
      <div class="flex gap-2">
        <input class="input" placeholder="offers.example.com" value=${st.newDomain} onInput=${e => { st.newDomain = e.target.value; renderApp(); }} />
        <button class="bg-blue-600 text-white px-4 py-2 rounded text-sm" disabled=${st.adding} onClick=${add}>${st.adding ? 'Adding…' : 'Add'}</button>
      </div>
      <p class="text-xs text-gray-400 mt-2">Paste the bare host (or a full address — we keep the host). After adding it, put the TXT record below in your DNS, wait for it to go live, then press Verify.</p>
    </div>`}
    <div class="space-y-3">
      ${st.list.map(row => html`<div class="card p-3" data-domain-id=${row.id} data-domain-name=${row.domain} data-domain-verified=${row.verified_at ? '1' : '0'}>
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <div class="font-medium text-sm">${row.domain}</div>
            <div class="text-xs ${row.verified_at ? 'text-green-600' : 'text-amber-600'}">${state(row)}${row.verified_at && row.ssl_provisioned_at ? ' · certificate ready' : ''} · serves ${row.target_type || 'this app'}</div>
            ${!row.verified_at && row.verification_token ? html`<div class="text-xs text-gray-500 mt-1 break-all">TXT record: <code class="font-mono">_swift-verify.${row.domain}</code> = <code class="font-mono">${row.verification_token}</code></div>` : null}
          </div>
          <div class="flex gap-3 shrink-0">
            ${row.verified_at ? null : html`<button class="text-blue-600 text-sm" disabled=${st.busy === row.id} onClick=${() => verify(row)}>${st.busy === row.id ? 'Checking…' : 'Verify'}</button>`}
            <button class="text-red-600 text-sm" disabled=${st.busy === row.id} onClick=${() => remove(row)}>Remove</button>
          </div>
        </div>
      </div>`)}
      ${!st.list.length ? html`<div class="card text-center text-gray-400 py-8 text-sm" id="domains-empty">${st.addr && st.addr.custom_domains_allowed === false ? 'No custom domains yet. Your plan does not include custom domains.' : 'No custom domains yet. Add one above and it will appear here.'}</div>` : null}
    </div>
  </div>`;
};

// ── Surfaces ────────────────────────────────────────────────────────────────────────────────────
// A surface is a NAMED place this account's experiences are embedded (a kiosk screen, a tablet at the
// counter). `GET /api/v1/surfaces` answers `{items:[...]}` — under a named key, so reading it as a
// bare array would paint "none yet" with rows present. This REST arm carries the NAME only: a
// surface's `config` document is read and written by the MCP tools (`incentiveswift_list_surfaces` /
// `_create_surface` / `_update_surface`), so this screen manages identity — create, rename, remove —
// and says so rather than pretending to edit a document it cannot send.
const SurfacesView = () => {
  const st = viewState('surfaces', { list: [], loaded: false, status: '', bad: false, newName: '', adding: false, editingId: null, editName: '', busy: '' });
  const load = async () => {
    try { const d = await API.get('/surfaces'); st.list = (d && d.items) || []; }
    catch (e) { st.list = []; st.status = 'Could not load your surfaces: ' + e.message; st.bad = true; }
    st.loaded = true; renderApp();
  };
  if (!st.loaded) load();
  const say = (msg, bad) => { st.status = msg; st.bad = !!bad; renderApp(); };
  const create = async () => {
    const name = (st.newName || '').trim();
    if (!name) { say('Give the surface a name — the place it runs, for example Front counter tablet.', true); return; }
    st.adding = true; renderApp();
    try { const r = await API.post('/surfaces', { name }); st.newName = '';
      st.adding = false; say('Created ' + ((r && r.item && r.item.name) || name) + '.', false); load(); }
    catch (e) { st.adding = false; say('Could not create it: ' + e.message, true); }
  };
  const save = async (row) => {
    const name = (st.editName || '').trim();
    if (!name) { say('A surface needs a name.', true); return; }
    try { await API.put('/surfaces/' + row.id, { name }); st.editingId = null; say('Renamed to ' + name + '.', false); load(); }
    catch (e) { say('Could not rename it: ' + e.message, true); }
  };
  const remove = async (row) => {
    if (!confirm('Remove the surface "' + row.name + '"? Anything embedded with it stops being able to identify itself.')) return;
    st.busy = row.id; renderApp();
    try { await API.del('/surfaces/' + row.id); st.busy = ''; say('Removed ' + row.name + '.', false); load(); }
    catch (e) { st.busy = ''; say('Could not remove it: ' + e.message, true); }
  };
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Surfaces</h2><p class="text-sm text-gray-500">The named places your experiences are embedded — a kiosk screen, a counter tablet, a pop-up widget. Each surface identifies itself when it runs.</p></div>
    </div>
    ${st.status ? html`<div class="text-sm mb-3 ${st.bad ? 'text-red-600' : 'text-green-600'}">${st.status}</div>` : null}
    <div class="card">
      <label class="block text-xs font-medium text-gray-600 mb-1">New surface</label>
      <div class="flex gap-2">
        <input class="input" placeholder="Front counter tablet" value=${st.newName} onInput=${e => { st.newName = e.target.value; renderApp(); }} />
        <button class="bg-blue-600 text-white px-4 py-2 rounded text-sm" disabled=${st.adding} onClick=${create}>${st.adding ? 'Creating…' : 'Create'}</button>
      </div>
      <p class="text-xs text-gray-400 mt-2">This screen manages a surface's name. The rest of a surface's configuration document is read and written through the MCP tools, so it is not edited here.</p>
    </div>
    <div class="space-y-3">
      ${st.list.map(row => html`<div class="card p-3 flex items-center justify-between gap-3" data-surface-id=${row.id} data-surface-name=${row.name}>
        <div class="min-w-0">
          ${st.editingId === row.id
            ? html`<div class="flex items-center gap-2">
                <input class="input" aria-label=${'New name for ' + row.name} value=${st.editName} onInput=${e => { st.editName = e.target.value; renderApp(); }} />
                <button class="text-blue-600 text-sm" onClick=${() => save(row)}>Save</button>
                <button class="text-gray-500 text-sm" onClick=${() => { st.editingId = null; renderApp(); }}>Cancel</button>
              </div>`
            : html`<div class="font-medium text-sm">${row.name}</div>`}
          <div class="text-xs text-gray-400">Created ${row.created_at ? new Date(row.created_at).toLocaleDateString() : '—'}</div>
        </div>
        <div class="flex gap-3 shrink-0">
          ${st.editingId === row.id ? null : html`<button class="text-blue-600 text-sm" onClick=${() => { st.editingId = row.id; st.editName = row.name; renderApp(); }}>Rename</button>`}
          <button class="text-red-600 text-sm" disabled=${st.busy === row.id} onClick=${() => remove(row)}>Remove</button>
        </div>
      </div>`)}
      ${!st.list.length ? html`<div class="card text-center text-gray-400 py-8 text-sm">No surfaces yet. Create one above for each place your experiences run.</div>` : null}
    </div>
  </div>`;
};

register({
  nav: [
    { "order": 39, "id": "domains", "label": "Domains", "icon": "\ud83c\udf10" },
    { "order": 40, "id": "surfaces", "label": "Surfaces", "icon": "\ud83d\udcf1" }
  ],
  views: { 'domains': DomainsView, 'surfaces': SurfacesView },
});

/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "domains": { title: "Domains", desc: "Your address is the link every quiz, campaign and page lives on — a folder on the one shared host, go.incentiveswift.com/<your-username>. Pick the word, confirm it, and it is live immediately — changing it later moves the address and the old links redirect to the new one. Below it are your own hostnames: pasting a domain you own and pressing Verify is what makes it serve these pages. Whether that second box is a form or an upgrade notice comes from your plan row, so an operator can include custom domains on any plan from Plan Tiers without a deploy.", actions: ["Choose or change your own address", "Add a domain you own", "Copy the TXT record and press Verify", "Remove a host you no longer use"], guideHref: '/admin-guide.html#domains' },
  "surfaces": { title: "Surfaces", desc: "The named places your experiences are embedded — a kiosk screen, a counter tablet, a widget. Create one per place, rename it when the place changes, and remove it when the device is gone. The surface's configuration document is read and written through the MCP tools, so it is not edited on this screen.", actions: ["Create a surface for each place you run", "Rename a surface whose place changed", "Remove a surface for a device that is gone"], guideHref: '/admin-guide.html#surfaces' }
});
