/* IncentiveSwift admin console — module `workspaces`.
 *
 * Screens owned here: workspaces.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, S, html, renderApp, setViewHash, viewState, register } from '../core.js';

const wsTokenId = () => {
  try {
    const t = API.token || '';
    const part = t.split('.')[1];
    if (!part) return '';
    const json = atob(part.replace(/-/g, '+').replace(/_/g, '/'));
    const claims = JSON.parse(json);
    return claims && claims.wsid ? String(claims.wsid) : '';
  } catch (e) { return ''; }
};

// Switch the whole console to another workspace: the server re-mints the session with the new
// `wsid`, so the token is replaced and every screen's cached read is dropped — the data a customer
// sees must never be the previous workspace's.

const wsSwitch = async (id) => {
  try {
    const d = await API.post('/workspaces/' + id + '/switch');
    if (d && d.token) API.setAuth(d.token, API.user);
    S.views = {};
    try { const me = await API.get('/auth/me'); if (me && me.user) S.me = me.user; } catch (e) {}
    renderApp();
  } catch (e) { alert('Could not switch workspace: ' + e.message); }
};


const WorkspaceSwitcher = () => {
  const st = viewState('ws_switcher', { list: [], loaded: false });
  if (!st.loaded) {
    st.loaded = true;
    API.get('/workspaces')
      .then(d => { st.list = Array.isArray(d.workspaces) ? d.workspaces : []; renderApp(); })
      .catch(e => { st.err = e.message; renderApp(); });
  }
  const current = wsTokenId() || ((st.list.find(w => w.is_default) || {}).id || '');
  const active = st.list.find(w => String(w.id) === String(current)) || st.list[0] || null;
  if (!st.list.length) return null;
  return html`<div class="nav-text" style="margin-bottom:10px" data-workspace-switcher="1">
    <label for="ws-pick" style="font-size:11px;text-transform:uppercase;letter-spacing:.4px;color:#94a3b8">Workspace</label>
    <select id="ws-pick" class="input" style="margin-top:4px;padding:6px 8px;font-size:13px" value=${active ? active.id : ''}
      onChange=${(e) => { const v = e.target.value; if (v && String(v) !== String(current)) wsSwitch(v); }}
      title="Switch the console to another workspace">
      ${st.list.map(w => html`<option value=${w.id} selected=${active && String(w.id) === String(active.id)}>${w.name}${w.is_default ? ' (default)' : ''}</option>`)}
    </select>
    <button type="button" class="btn btn-sm btn-outline" style="margin-top:6px;width:100%" data-open-workspaces="1"
      onClick=${() => { S.view = 'workspaces'; setViewHash && setViewHash('workspaces'); renderApp(); }}>Manage workspaces</button>
  </div>`;
};

// Any mutation makes the switcher's cached list stale; drop it so the next render re-reads.

const wsInvalidate = () => { const s = S.views && S.views['ws_switcher']; if (s) { s.loaded = false; s.list = []; } };


const Workspaces = () => {
  const st = viewState('workspaces', { list: [], loaded: false, name: '', err: '', msg: '', editing: null, editName: '', busy: false });
  const load = async () => {
    try {
      const d = await API.get('/workspaces');
      st.list = Array.isArray(d.workspaces) ? d.workspaces : [];
      st.err = '';
    } catch (e) { st.err = e.message; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const current = wsTokenId();
  const canManage = ['company_admin', 'admin', 'super_admin'].indexOf(String((S.me && S.me.role) || (API.user && API.user.role) || '')) >= 0;

  const add = async () => {
    const name = String(st.name || '').trim();
    if (!name) { st.err = 'Give the workspace a name.'; renderApp(); return; }
    st.busy = true; st.err = '';
    try {
      await API.post('/workspaces', { name: name });
      wsInvalidate();
      st.name = ''; st.msg = 'Workspace added.';
      st.loaded = false; load();
    } catch (e) { st.err = e.message; }
    st.busy = false; renderApp();
  };
  const rename = async (id) => {
    const name = String(st.editName || '').trim();
    if (!name) { st.err = 'Give the workspace a name.'; renderApp(); return; }
    st.busy = true; st.err = '';
    try {
      await API.patch('/workspaces/' + id, { name: name });
      wsInvalidate();
      st.editing = null; st.editName = ''; st.msg = 'Workspace renamed.';
      st.loaded = false; load();
    } catch (e) { st.err = e.message; }
    st.busy = false; renderApp();
  };
  const makeDefault = async (id) => {
    st.busy = true; st.err = '';
    try {
      await API.post('/workspaces/' + id + '/default');
      wsInvalidate();
      st.msg = 'Default workspace changed.';
      st.loaded = false; load();
    } catch (e) { st.err = e.message; }
    st.busy = false; renderApp();
  };
  const remove = async (w) => {
    if (!confirm('Delete the workspace "' + w.name + '"? This cannot be undone.')) return;
    st.busy = true; st.err = '';
    try {
      await API.del('/workspaces/' + w.id);
      wsInvalidate();
      st.msg = 'Workspace deleted.';
      st.loaded = false; load();
    } catch (e) { st.err = e.message; }
    st.busy = false; renderApp();
  };

  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div>
        <h2 class="text-xl font-bold">Workspaces</h2>
        <p class="text-sm text-gray-500">Each workspace keeps its own campaigns, leads and programmes. Switch between them from the sidebar.</p>
      </div>
    </div>
    ${st.err ? html`<div data-ws-error="1" style="margin-bottom:12px;padding:10px 14px;border:1px solid #fecaca;background:#fef2f2;color:#991b1b;border-radius:10px;font-size:13px">${st.err}</div>` : null}
    ${st.msg ? html`<div data-ws-msg="1" style="margin-bottom:12px;padding:10px 14px;border:1px solid #bbf7d0;background:#f0fdf4;color:#065f46;border-radius:10px;font-size:13px">${st.msg}</div>` : null}
    <div class="card">
      <h3 class="font-semibold mb-3" style="font-size:15px">Your workspaces</h3>
      <table class="table w-full" data-workspaces-table="1">
        <thead><tr><th>Name</th><th>Default</th><th>Active</th><th style="text-align:right">Actions</th></tr></thead>
        <tbody>
          ${st.list.map(w => html`<tr data-workspace-row=${w.id}>
            <td>${st.editing === w.id
              ? html`<input class="input" style="max-width:260px" value=${st.editName} onInput=${e => { st.editName = e.target.value; }} onKeyDown=${e => { if (e.key === 'Enter') rename(w.id); }} />`
              : html`<span style="font-weight:500">${w.name}</span>`}</td>
            <td>${w.is_default ? html`<span class="badge badge-blue">Default</span>` : html`<span style="color:#94a3b8">—</span>`}</td>
            <td>${String(w.id) === String(current) ? html`<span class="badge badge-green">Active</span>` : html`<span style="color:#94a3b8">—</span>`}</td>
            <td style="text-align:right;white-space:nowrap">
              ${st.editing === w.id
                ? html`<button class="btn btn-sm" disabled=${st.busy} onClick=${() => rename(w.id)}>Save</button>
                       <button class="btn btn-sm btn-outline" onClick=${() => { st.editing = null; st.editName = ''; renderApp(); }}>Cancel</button>`
                : html`${String(w.id) !== String(current) ? html`<button class="btn btn-sm btn-outline" onClick=${() => wsSwitch(w.id)}>Switch to</button>` : null}
                       ${canManage ? html`<button class="btn btn-sm btn-outline" style="margin-left:6px" onClick=${() => { st.editing = w.id; st.editName = w.name; renderApp(); }}>Rename</button>` : null}
                       ${canManage && !w.is_default ? html`<button class="btn btn-sm btn-outline" style="margin-left:6px" onClick=${() => makeDefault(w.id)}>Make default</button>` : null}
                       ${canManage && st.list.length > 1 ? html`<button class="btn btn-sm btn-red" style="margin-left:6px" onClick=${() => remove(w)}>Delete</button>` : null}`}
            </td>
          </tr>`)}
          ${!st.list.length ? html`<tr><td colspan="4" style="text-align:center;color:#94a3b8;padding:18px">No workspaces yet.</td></tr>` : null}
        </tbody>
      </table>
      <p class="text-xs text-gray-500" style="margin-top:10px">An account always keeps at least one workspace, and the workspace you are signed into cannot be deleted — switch away first. Portfolio businesses always keep their workspaces.</p>
    </div>
    <div class="card">
      <h3 class="font-semibold mb-3" style="font-size:15px">Add a workspace</h3>
      <div style="display:flex;gap:8px;align-items:flex-end;flex-wrap:wrap">
        <div style="flex:1;min-width:240px">
          <label class="block text-xs font-medium mb-1" for="ws-new-name">Name</label>
          <input id="ws-new-name" class="input" placeholder="e.g. Downtown store" value=${st.name}
            onInput=${e => { st.name = e.target.value; }} onKeyDown=${e => { if (e.key === 'Enter') add(); }} />
        </div>
        <button class="btn" disabled=${st.busy} onClick=${add}>Add workspace</button>
      </div>
      <p class="text-xs text-gray-500" style="margin-top:8px">If your plan includes a set number of workspaces, adding past it tells you to upgrade — the ceiling is read from your plan, not from this screen.</p>
    </div>
  </div>`;
};

// ---- LEADS ----

register({
  nav: [
  {
    "order": 3,
    "id": "workspaces",
    "label": "Workspaces",
    "icon": "\ud83c\udfe2"
  }
],
  views: { 'workspaces': Workspaces },
  // The switcher lives in the shell's sidebar but is THIS module's feature: it reads
  // GET /workspaces and switches the whole session. Registered as a slot so the shell owns no
  // workspaces code and deleting this file removes the switcher with the screen.
  sidebar: WorkspaceSwitcher,
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "workspaces": { title: "Workspaces", desc: "The separate businesses under this account, each with its own campaigns, contacts and loyalty ledger. One workspace is the default \u2014 the one a new session opens on. Renaming a workspace changes only its label; deleting one removes that workspace and everything in it, so the screen asks before it goes.", actions: ["Add a workspace and name it", "Rename one", "Choose which workspace a new session opens on", "Delete a workspace you no longer need"] , guideHref: '/admin-guide.html#workspaces' }
});
