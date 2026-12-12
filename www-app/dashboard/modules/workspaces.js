/* IncentiveSwift customer dashboard — module `workspaces.js` (kanban t_7c38a2cd)
 *
 * Owns: the Workspaces card and the top-bar switcher: add, rename, make default, delete
 *
 * API calls made here: GET|POST /api/v1/workspaces, PATCH|DELETE /api/v1/workspaces/:id, POST /api/v1/workspaces/:id/default
 *
 * A CLASSIC script on purpose. This page carries ~200 inline onclick= handlers that call functions
 * by global name, so each module is loaded from index.html in page order rather than rewritten as
 * an ES module — same order, same globals, same behaviour, one file per feature.
 *
 * The card markup is injected into its mount point below, so this file owns its SCREEN as well as
 * its state and its API calls: deleting it and its one <script> line in index.html removes exactly
 * this feature — card, state, calls — and nothing else.
 */
(function () {
  var mount, html;
  mount = document.getElementById('mount-workspaces');
  if (mount) {
    html = "  \u003c!-- \u2500\u2500 Workspaces (kanban t_101cd6ca) \u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\n       The workspace model the fleet runs, on this app: one business account can hold several\n       workspaces, exactly one of them the default a fresh session opens. Backed by\n       GET|POST /api/v1/workspaces and PATCH|DELETE /api/v1/workspaces/:id. The server owns every\n       rule (a plan ceiling answers 402 with its own sentence, a duplicate name 409, \"keep at least\n       one\" 400), so this screen shows the server's sentence and never invents one. -->\n  \u003cdiv class=\"card\" id=\"workspaces-card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">\ud83d\uddc2\ufe0f Workspaces\u003c/h2>\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 14px\">A workspace is a separate drawer inside this business account. Your plan says how many you may have, and the first one is always the default a new sign-in opens.\u003c/p>\n    \u003cdiv id=\"wsList\" style=\"color:#64748b;font-size:14px\">Loading your workspaces&hellip;\u003c/div>\n    \u003cdiv style=\"display:flex;gap:10px;flex-wrap:wrap;margin-top:16px;align-items:flex-end\">\n      \u003cdiv style=\"flex:1;min-width:200px\">\n        \u003clabel style=\"display:block;font-size:13px;font-weight:600;color:#334155;margin-bottom:6px\" for=\"wsName\">Workspace name\u003c/label>\n        \u003cinput type=\"text\" id=\"wsName\" maxlength=\"120\" placeholder=\"e.g. Miami office\"\n               style=\"width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px\">\n      \u003c/div>\n      \u003cdiv style=\"flex:1;min-width:200px\">\n        \u003clabel style=\"display:block;font-size:13px;font-weight:600;color:#334155;margin-bottom:6px\" for=\"wsRedirect\">Redirect URL\u003c/label>\n        \u003cinput type=\"url\" id=\"wsRedirect\" maxlength=\"500\" placeholder=\"https://example.com\"\n               style=\"width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px\">\n      \u003c/div>\n      \u003cbutton class=\"btn\" id=\"wsCreate\" onclick=\"wsCreateSubmit()\">Create workspace\u003c/button>\n    \u003c/div>\n    \u003cdiv id=\"wsMsg\" role=\"status\" style=\"font-size:13px;margin-top:10px\">\u003c/div>\n  \u003c/div>\n";
    mount.innerHTML = html;
  }
})();

/* ── Workspaces (kanban t_101cd6ca) ──────────────────────────────────────────────────────────────
   Five routes, ported from ADASwift/CoreSwift: GET|POST /api/v1/workspaces, PATCH|DELETE
   /api/v1/workspaces/:id, POST /api/v1/workspaces/:id/default. The server owns every rule, so this
   screen shows the server's own sentence and never invents one. */
var WS = { items: [], current: null, busy: false };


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
      + (admin ? '<button class="btn btn-sm" style="background:#64748b" onclick="wsEdit(\'' + id + '\')">Edit</button>' : '')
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
  var redirectEl = document.getElementById('wsRedirect');
  var redirect = ((redirectEl || {}).value || '').trim();
  if (btn) btn.disabled = true;
  apiCall('/api/v1/workspaces', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name: name, redirect_url: redirect })
  }).then(function () {
    if (input) input.value = '';
    if (redirectEl) redirectEl.value = '';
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

/* ── Workspace settings: name + Redirect URL on ONE save (kanban t_a3b25c31) ───────────────
   David's decision: the Redirect URL is offered when the workspace is created AND when it is
   edited. Same field, same validation (the server owns the words), no helper paragraph on the
   form — the guide explains it. */
function wsEdit(id) {
  var w = (WS.items.filter(function (x) { return String(x.id) === id; })[0] || {});
  var old = document.getElementById('wsEditOverlay');
  if (old) old.parentNode.removeChild(old);
  var overlay = document.createElement('div');
  overlay.id = 'wsEditOverlay';
  overlay.style.cssText = 'position:fixed;inset:0;z-index:10000;background:rgba(0,0,0,.45);display:flex;align-items:center;justify-content:center;padding:16px';
  overlay.innerHTML = '<div style="background:#fff;border-radius:12px;max-width:480px;width:100%;padding:20px;box-shadow:0 18px 48px rgba(0,0,0,.3)">'
    + '<h3 style="margin:0 0 14px;font-size:16px;color:#1e293b">Edit workspace</h3>'
    + '<label for="wsEditName" style="display:block;font-size:13px;font-weight:600;color:#334155;margin-bottom:6px">Workspace name</label>'
    + '<input type="text" id="wsEditName" maxlength="120" style="width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px">'
    + '<label for="wsEditHome" style="display:block;font-size:13px;font-weight:600;color:#334155;margin:14px 0 6px">Home page</label>'
    + '<select id="wsEditHome" onchange="wsHomePreview()" style="width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px;background:#fff">'
    + '<option value="">Marketing page (default)</option></select>'
    + '<div id="wsEditHomePreview" role="status" style="font-size:13px;color:#475569;margin-top:6px;min-height:18px"></div>'
    + '<label for="wsEditRedirect" style="display:block;font-size:13px;font-weight:600;color:#334155;margin:14px 0 6px">Redirect URL (where a dead or expired campaign link goes)</label>'
    + '<input type="url" id="wsEditRedirect" maxlength="500" placeholder="https://example.com" style="width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px">'
    + '<div id="wsEditMsg" role="status" style="font-size:13px;min-height:18px;margin-top:8px"></div>'
    + '<div style="display:flex;gap:8px;justify-content:flex-end;margin-top:6px">'
    + '<button class="btn" style="background:#64748b" onclick="wsEditClose()">Cancel</button>'
    + '<button class="btn" id="wsEditSave" onclick="wsEditSubmit(\'' + id + '\')">Save</button>'
    + '</div></div>';
  document.body.appendChild(overlay);
  document.getElementById('wsEditName').value = w.name || '';
  document.getElementById('wsEditRedirect').value = w.redirect_url || '';
  wsHomeOpen = w;
  wsHomeFill(w);
  overlay.addEventListener('click', function (e) { if (e.target === overlay) wsEditClose(); });
  document.getElementById('wsEditName').focus();
}

/* The Home page picker (kanban t_eb21abda, David 2026-12-12): the bare workspace address shows an
   ACTIVE campaign of this workspace, or the marketing page. Separate from the Redirect URL, which
   answers dead links only — one field, one meaning. The live sentence below the picker is what the
   customer actually checks before saving. */
var wsHomeOpen = null, wsHomeList = [];

function wsHomeFill(w) {
  var sel = document.getElementById('wsEditHome');
  if (!sel) return;
  var keep = (w && w.home_campaign_id) ? String(w.home_campaign_id) : '';
  sel.innerHTML = '<option value="">Marketing page (default)</option>';
  var wsId = (w && w.id) ? String(w.id) : '';
  apiCall('/api/v1/workspaces/' + encodeURIComponent(wsId) + '/campaigns').then(function (d) {
    var list = (d && d.campaigns) || [];
    // Active campaigns are the only ones that can SERVE; the current pick stays listed even while
    // paused so the field never silently shows a different campaign than the one stored.
    wsHomeList = list.filter(function (c) {
      return c.status === 'active' || String(c.id) === keep;
    });
    wsHomeList.forEach(function (c) {
      var opt = document.createElement('option');
      opt.value = String(c.id);
      opt.textContent = c.name + (c.status === 'active' ? '' : ' (paused)');
      sel.appendChild(opt);
    });
    sel.value = keep;
    wsHomePreview();
  }).catch(function () { wsHomePreview(); });
}

function wsHomePreview() {
  var sel = document.getElementById('wsEditHome');
  var out = document.getElementById('wsEditHomePreview');
  if (!sel || !out) return;
  var id = sel.value;
  var address = (wsHomeOpen && wsHomeOpen.url) ? wsHomeOpen.url.replace(/^https?:\/\//, '').replace(/\/$/, '') : 'this address';
  if (!id) {
    out.textContent = 'Visitors to ' + address + ' will land on the IncentiveSwift marketing page.';
    return;
  }
  var c = wsHomeList.filter(function (x) { return String(x.id) === id; })[0];
  out.textContent = 'Visitors to ' + address + ' will land on ' + (c ? c.name : 'the selected campaign')
    + (c && c.status !== 'active' ? ' — paused, so they see the marketing page until it is resumed.' : '.');
}

function wsEditClose() {
  var el = document.getElementById('wsEditOverlay');
  if (el && el.parentNode) el.parentNode.removeChild(el);
  wsHomeOpen = null;
}

function wsEditSubmit(id) {
  var name = (document.getElementById('wsEditName').value || '').trim();
  var redirect = (document.getElementById('wsEditRedirect').value || '').trim();
  var homeEl = document.getElementById('wsEditHome');
  var home = ((homeEl || {}).value || '').trim();
  var msg = document.getElementById('wsEditMsg');
  if (!name) { msg.style.color = '#b91c1c'; msg.textContent = 'Give the workspace a name first.'; return; }
  var btn = document.getElementById('wsEditSave');
  if (btn) btn.disabled = true;
  apiCall('/api/v1/workspaces/' + id, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name: name, redirect_url: redirect, home_campaign_id: home })
  }).then(function () {
    wsEditClose();
    wsNote('Workspace saved.', true);
    wsLoad();
    if (typeof loadWsSwitcher === 'function') loadWsSwitcher();
  }).catch(function (e) {
    msg.style.color = '#b91c1c';
    msg.textContent = e && e.message ? e.message : 'Could not save this workspace.';
  }).then(function () { if (btn) btn.disabled = false; });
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

/* ── inline guide for the card this module owns (kanban t_d45a9d46) ─────────────────────
   The panel's key is the card's own anchor, so /dashboard opens the page-level entry and
   /dashboard#<card> opens that card's. Content lives here, never in the shell: deleting
   this module removes its card, its nav and its guide together. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {"workspaces-card": {"title": "Workspaces", "desc": "The separate businesses under this account, each with its own campaigns, contacts and loyalty ledger. One is the default — the one a new sign-in opens on. The top-bar menu switches between them and adds, renames, deletes or makes one the default; the server refuses to delete the last one, or the one you are signed into. Each workspace also answers two different questions. Home page = what visitors see at the bare workspace address (an active campaign, or the marketing page). Redirect URL = where broken or expired campaign links go.", "actions": ["Switch the workspace you are working in", "Add a workspace and name it, with a Redirect URL for dead links", "Edit a workspace's name or Redirect URL at any time", "Rename one, or make one the default", "Delete a workspace you no longer need"], "guideHref": "https://app.incentiveswift.com/guide.html#workspaces-inbox"}});
