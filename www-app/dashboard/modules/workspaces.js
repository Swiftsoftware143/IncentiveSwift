/* IncentiveSwift dashboard — module `workspaces.js` (kanban t_3d428153).
 *
 * Owns: workspaces card and the top-bar switcher: add, rename, make default, delete.
 *
 * Classic script on purpose: this page's inline onclick= handlers call these functions by global
 * name, so each module is loaded in the original order rather than rewritten as an ES module —
 * same order, same globals, same behaviour, one file per feature. Deleting this file and its one
 * <script> line in index.html removes exactly this feature and nothing else.
 */
/* ── Workspaces (kanban t_101cd6ca) ──────────────────────────────────────────────────────────────
   Five routes, ported from ADASwift/CoreSwift: GET|POST /api/v1/workspaces, PATCH|DELETE
   /api/v1/workspaces/:id, POST /api/v1/workspaces/:id/default. The server owns every rule, so this
   screen shows the server's own sentence and never invents one. */
var WS = { items: [], current: null, busy: false };

function apiCall(path, opts) {
  opts = opts || {};
  opts.headers = Object.assign({ 'Authorization': 'Bearer ' + token }, opts.headers || {});
  opts.cache = 'no-store';
  return fetch(window.location.origin + path, opts).then(function (r) {
    return r.text().then(function (t) {
      var d = null;
      try { d = t ? JSON.parse(t) : null; } catch (e) { d = null; }
      if (!r.ok) {
        var err = new Error((d && (d.error || d.message)) || ('HTTP ' + r.status));
        err.status = r.status;
        throw err;
      }
      return d;
    });
  });
}

function wsNote(text, ok) {
  var el = document.getElementById('wsMsg');
  if (!el) return;
  el.textContent = text || '';
  el.style.color = ok === false ? '#b91c1c' : '#047857';
}

function wsLoad() {
  apiCall('/api/v1/workspaces').then(function (d) {
    WS.items = (d && d.workspaces) || [];
    wsRender();
  }).catch(function (e) {
    var el = document.getElementById('wsList');
    if (el) el.innerHTML = '<div style="color:#b91c1c">' + esc(e.message) + '</div>';
  });
}

function wsRender() {
  var el = document.getElementById('wsList');
  if (!el) return;
  var admin = wsCanManage();
  if (!WS.items.length) {
    el.innerHTML = 'No workspaces yet &mdash; create the first one below.';
    return;
  }
  el.innerHTML = WS.items.map(function (w) {
    var id = String(w.id);
    return '<div style="display:flex;gap:12px;align-items:center;justify-content:space-between;padding:10px 0;border-bottom:1px solid #eef2f7">'
      + '<div><strong>' + esc(w.name) + '</strong>'
      + (w.is_default ? ' <span class="badge" style="font-size:11px">Default</span>' : '')
      + '</div>'
      + '<div style="display:flex;gap:8px">'
      + (admin && !w.is_default ? '<button class="btn btn-sm" style="background:#64748b" onclick="wsDefault(\'' + id + '\')">Make default</button>' : '')
      + (admin ? '<button class="btn btn-sm" style="background:#64748b" onclick="wsRename(\'' + id + '\')">Rename</button>' : '')
      + (admin ? '<button class="btn btn-sm" style="background:#b91c1c" onclick="wsDelete(\'' + id + '\')">Delete</button>' : '')
      + '</div></div>';
  }).join('');
}

function wsCreateSubmit() {
  var input = document.getElementById('wsName');
  var name = ((input || {}).value || '').trim();
  if (!name) { wsNote('Give the workspace a name first.', false); return; }
  var btn = document.getElementById('wsCreate');
  if (btn) btn.disabled = true;
  apiCall('/api/v1/workspaces', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name: name })
  }).then(function () {
    if (input) input.value = '';
    wsNote('Workspace created.', true);
    wsLoad();
  }).catch(function (e) { wsNote(e.message, false); })
    .then(function () { if (btn) btn.disabled = false; });
}

function wsRename(id) {
  var current = (WS.items.filter(function (w) { return String(w.id) === id; })[0] || {}).name || '';
  var name = window.prompt('New name for this workspace:', current);
  if (name === null) return;
  apiCall('/api/v1/workspaces/' + id, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name: name })
  }).then(function () { wsNote('Workspace renamed.', true); wsLoad(); })
    .catch(function (e) { wsNote(e.message, false); });
}

function wsDefault(id) {
  apiCall('/api/v1/workspaces/' + id + '/default', { method: 'POST' })
    .then(function () { wsNote('This workspace now opens on sign-in.', true); wsLoad(); })
    .catch(function (e) { wsNote(e.message, false); });
}

function wsDelete(id) {
  if (!window.confirm('Delete this workspace? Your account must keep at least one.')) return;
  apiCall('/api/v1/workspaces/' + id, { method: 'DELETE' })
    .then(function () { wsNote('Workspace deleted.', true); wsLoad(); })
    .catch(function (e) { wsNote(e.message, false); });
}

/* ── Top-bar workspace switcher ──────────────────────────────────────────────────────────────
   Switch / add / rename / delete / make-default, from the header. A member sees Switch + Add;
   the owner/admin also sees Rename / Delete / Make default — the server enforces the same rule. */
function wsCanManage() {
  var r = (user && user.role) || '';
  return r === 'admin' || r === 'super_admin' || r === 'company_admin';
}

function paintWsSwitcher() {
  var el = document.getElementById('wsCurrentName');
  if (el) el.textContent = WS.current ? WS.current.name : 'Workspace';
}

function loadWsSwitcher() {
  apiCall('/api/v1/workspaces').then(function (d) {
    WS.items = (d && d.workspaces) || [];
    var cur = null;
    try { cur = JSON.parse(localStorage.getItem('is_workspace') || 'null'); } catch (e) {}
    var match = null;
    if (cur && cur.id) match = WS.items.filter(function (w) { return w.id === cur.id; })[0];
    if (!match) match = WS.items.filter(function (w) { return w.is_default; })[0] || WS.items[0] || null;
    WS.current = match;
    if (match) { try { localStorage.setItem('is_workspace', JSON.stringify(match)); } catch (e) {} }
    paintWsSwitcher();
  }).catch(function () {});
}

function toggleWsMenu() {
  var m = document.getElementById('wsMenu');
  if (!m) return;
  if (m.style.display !== 'none') { m.style.display = 'none'; return; }
  renderWsMenu();
  m.style.display = 'block';
}

function wsBtn(label, onclick, danger) {
  return '<button onclick="' + onclick + '" style="background:#fff;color:' + (danger ? '#b91c1c' : '#1e293b') + ';border:1px solid ' + (danger ? '#fecaca' : '#e2e8f0') + ';border-radius:8px;padding:3px 8px;font-size:11px;font-weight:600;cursor:pointer">' + label + '</button>';
}

function renderWsMenu() {
  var m = document.getElementById('wsMenu');
  if (!m) return;
  var admin = wsCanManage();
  var h = '<div style="padding:8px 14px 4px;font-size:11px;color:#64748b;text-transform:uppercase;letter-spacing:.4px">Workspaces</div>';
  if (!WS.items.length) h += '<div style="padding:6px 14px;font-size:13px;color:#64748b">No workspaces yet.</div>';
  WS.items.forEach(function (w, i) {
    var cur = WS.current && WS.current.id === w.id;
    h += '<div style="display:flex;align-items:center;gap:6px;padding:6px 14px 2px">'
      + '<span style="flex:1;font-weight:' + (cur ? '600' : '400') + ';overflow:hidden;text-overflow:ellipsis;white-space:nowrap">' + esc(w.name) + '</span>'
      + (w.is_default ? '<span style="font-size:10px;color:#64748b">default</span>' : '')
      + (cur ? '<span style="font-size:12px">&#10003;</span>' : '') + '</div>';
    h += '<div style="display:flex;gap:4px;padding:2px 14px 8px;border-bottom:1px solid #eef2f7">'
      + (cur ? '' : wsBtn('Switch', 'wsSwitch(' + i + ')'))
      + (admin ? wsBtn('Rename', 'wsRenameIdx(' + i + ')') : '')
      + (admin && !w.is_default ? wsBtn('Make default', 'wsMakeDefaultIdx(' + i + ')') : '')
      + (admin ? wsBtn('Delete', 'wsDeleteIdx(' + i + ')', true) : '')
      + '</div>';
  });
  h += '<div style="border-top:1px solid #eef2f7;margin:4px 0 0"></div>';
  h += '<button onclick="wsAdd()" style="width:100%;text-align:left;background:none;border:none;padding:8px 14px;font-size:13px;font-weight:600;color:#1e293b;cursor:pointer">➕ Add workspace</button>';
  m.innerHTML = h;
}

async function wsSwitch(idx) {
  var w = WS.items[idx];
  if (!w || WS.busy) return;
  WS.busy = true;
  try {
    var d = await apiCall('/api/v1/workspaces/' + w.id + '/switch', { method: 'POST' });
    var tok = d.token;
    if (!tok) throw new Error('No token returned');
    token = tok;
    try { sessionStorage.setItem(TOKEN_KEY, tok); } catch (e) {}
    try { localStorage.setItem(STORE_KEY, tok); } catch (e) {}
    try { localStorage.setItem('is_workspace', JSON.stringify(d.workspace || w)); } catch (e) {}
    window.location.reload();
  } catch (e) {
    alert((e && e.message) ? e.message : 'Could not switch workspace');
  } finally { WS.busy = false; }
}

async function wsAdd() {
  if (WS.busy) return;
  var name = (window.prompt('Name for the new workspace') || '').trim();
  if (!name) return;
  WS.busy = true;
  try {
    await apiCall('/api/v1/workspaces', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name: name }) });
    await loadWsSwitcher();
    wsLoad();
    renderWsMenu();
  } catch (e) {
    alert((e && e.message) ? e.message : 'Could not add workspace');
  } finally { WS.busy = false; }
}

async function wsRenameIdx(idx) {
  var w = WS.items[idx];
  if (!w || WS.busy) return;
  var name = (window.prompt('New name for this workspace:', w.name) || '').trim();
  if (!name || name === w.name) return;
  WS.busy = true;
  try {
    await apiCall('/api/v1/workspaces/' + w.id, { method: 'PATCH', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name: name }) });
    await loadWsSwitcher();
    wsLoad();
    renderWsMenu();
  } catch (e) {
    alert((e && e.message) ? e.message : 'Could not rename workspace');
  } finally { WS.busy = false; }
}

async function wsMakeDefaultIdx(idx) {
  var w = WS.items[idx];
  if (!w || WS.busy) return;
  WS.busy = true;
  try {
    await apiCall('/api/v1/workspaces/' + w.id + '/default', { method: 'POST' });
    await loadWsSwitcher();
    wsLoad();
    renderWsMenu();
  } catch (e) {
    alert((e && e.message) ? e.message : 'Could not change the default workspace');
  } finally { WS.busy = false; }
}

async function wsDeleteIdx(idx) {
  var w = WS.items[idx];
  if (!w || WS.busy) return;
  if (!window.confirm('Delete "' + w.name + '"? Your account must keep at least one workspace.')) return;
  WS.busy = true;
  try {
    await apiCall('/api/v1/workspaces/' + w.id, { method: 'DELETE' });
    await loadWsSwitcher();
    wsLoad();
    renderWsMenu();
  } catch (e) {
    alert((e && e.message) ? e.message : 'Could not delete workspace');
  } finally { WS.busy = false; }
}


