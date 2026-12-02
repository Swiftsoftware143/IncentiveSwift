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
  const st = viewState('domains', { list: [], loaded: false, status: '', bad: false, newDomain: '', adding: false, busy: '' });
  const load = async () => {
    try { const d = await API.get('/admin/domains'); st.list = (d && d.domains) || []; }
    catch (e) { st.list = []; st.status = 'Could not load your domains: ' + e.message; st.bad = true; }
    st.loaded = true; renderApp();
  };
  if (!st.loaded) load();
  const say = (msg, bad) => { st.status = msg; st.bad = !!bad; renderApp(); };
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
    <div class="card">
      <label class="block text-xs font-medium text-gray-600 mb-1">Add a domain you own</label>
      <div class="flex gap-2">
        <input class="input" placeholder="offers.example.com" value=${st.newDomain} onInput=${e => { st.newDomain = e.target.value; renderApp(); }} />
        <button class="bg-blue-600 text-white px-4 py-2 rounded text-sm" disabled=${st.adding} onClick=${add}>${st.adding ? 'Adding…' : 'Add'}</button>
      </div>
      <p class="text-xs text-gray-400 mt-2">Paste the bare host (or a full address — we keep the host). After adding it, put the TXT record below in your DNS, wait for it to go live, then press Verify.</p>
    </div>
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
      ${!st.list.length ? html`<div class="card text-center text-gray-400 py-8 text-sm">No custom domains yet. Add one above and it will appear here.</div>` : null}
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
  "domains": { title: "Domains", desc: "Your own hostnames, pointed at this account: add a domain you own, put the TXT record it gives you into your DNS, then press Verify until it reads Verified. A verified host serves your campaigns, loyalty pages and embeds instead of ours; Remove frees the host again for any account to register.", actions: ["Add a domain you own", "Copy the TXT record and press Verify", "Remove a host you no longer use"], guideHref: '/admin-guide.html#domains' },
  "surfaces": { title: "Surfaces", desc: "The named places your experiences are embedded — a kiosk screen, a counter tablet, a widget. Create one per place, rename it when the place changes, and remove it when the device is gone. The surface's configuration document is read and written through the MCP tools, so it is not edited on this screen.", actions: ["Create a surface for each place you run", "Rename a surface whose place changed", "Remove a surface for a device that is gone"], guideHref: '/admin-guide.html#surfaces' }
});
