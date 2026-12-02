/* IncentiveSwift dashboard — module `inbox.js` (kanban t_3d428153).
 *
 * Owns: private email: domains, addresses, DNS records, verify, recent mail and search.
 *
 * Classic script on purpose: this page's inline onclick= handlers call these functions by global
 * name, so each module is loaded in the original order rather than rewritten as an ES module —
 * same order, same globals, same behaviour, one file per feature. Deleting this file and its one
 * <script> line in index.html removes exactly this feature and nothing else.
 */
/* ── Inbox (kanban t_101cd6ca) ───────────────────────────────────────────────────────────────── */
var INBOX = { domains: [], boxes: [], messages: [], q: "" };

function inboxNote(text, ok) {
  var el = document.getElementById('inboxMsg');
  if (!el) return;
  el.textContent = text || '';
  el.style.color = ok === false ? '#b91c1c' : '#047857';
}

function inboxLoad() {
  bindInboxSearch();
  apiCall('/api/v1/private-email/domains').then(function (d) {
    INBOX.domains = (d && d.domains) || [];
    inboxRenderDomains();
    inboxLoadBoxes();
  }).catch(function (e) {
    var el = document.getElementById('inboxDomains');
    if (el) el.innerHTML = '<div style="color:#b91c1c">' + esc(e.message) + '</div>';
  });
  inboxLoadMessages();
}

/* SEARCH (kanban t_843293af). The server's list route has always accepted `q` (subject, sender and
   the opening text, case-insensitive) and this list never sent it. Type-and-pause re-queries 350 ms
   after typing stops, or at once on Enter. BOTH clear buttons are bound by hand: `a || b` binds only
   the first element that exists, which is how the in-place button went dead in the mail client. */
function inboxMessagesUrl() {
  // `INBOX` is hoisted but still undefined while the boot block runs (this card's fetch is issued
  // at boot, before the object literal below is evaluated) — reading through the guard keeps the
  // first load working instead of throwing and aborting the whole boot.
  var q = String((INBOX && INBOX.q) || '').trim();
  return '/api/v1/private-email/messages?limit=20' + (q ? '&q=' + encodeURIComponent(q) : '');
}

function inboxLoadMessages() {
  apiCall(inboxMessagesUrl()).then(function (d) {
    INBOX.messages = (d && d.messages) || [];
    inboxRenderRecent();
  }).catch(function (e) {
    var el = document.getElementById('inboxRecent');
    if (el) el.innerHTML = '<div style="color:#b91c1c">' + esc(e.message) + '</div>';
  });
}

function inboxRunSearch(val) {
  var next = String(val == null ? '' : val).trim();
  if (next === INBOX.q) return;
  INBOX.q = next;
  inboxLoadMessages();
}

function inboxClearSearch() {
  INBOX.q = '';
  var si = document.getElementById('inboxSearch');
  if (si) { si.value = ''; try { si.focus(); } catch (e) {} }
  inboxLoadMessages();
}

function bindInboxSearch() {
  var si = document.getElementById('inboxSearch');
  if (!si) return;
  si.value = (INBOX && INBOX.q) || '';
  var t = null;
  si.oninput = function () {
    var v = this.value;
    clearTimeout(t);
    t = setTimeout(function () { inboxRunSearch(v); }, 350);
  };
  si.onkeydown = function (e) {
    if (e.key === 'Enter') { e.preventDefault(); clearTimeout(t); inboxRunSearch(this.value); }
  };
}

function inboxRenderDomains() {
  var el = document.getElementById('inboxDomains');
  var sel = document.getElementById('boxDomain');
  if (!el) return;
  if (!INBOX.domains.length) {
    el.innerHTML = 'No domain yet. Add the one you own below, then paste the records we print.';
    if (sel) sel.innerHTML = '';
  } else {
    el.innerHTML = INBOX.domains.map(function (d) {
      var state = d.verified ? 'Receiving' : 'Waiting for your records';
      return '<div style="display:flex;gap:12px;align-items:center;justify-content:space-between;padding:10px 0;border-bottom:1px solid #eef2f7">'
        + '<div><strong>' + esc(d.domain) + '</strong> <span style="color:#64748b;margin-left:8px">' + esc(state) + '</span></div>'
        + '<div style="display:flex;gap:8px">'
        + '<button class="btn btn-sm" style="background:#64748b" onclick="inboxRecords(\'' + String(d.id) + '\')">Show records</button>'
        + '<button class="btn btn-sm" style="background:#64748b" onclick="inboxVerify(\'' + String(d.id) + '\')">Check again</button>'
        + '</div></div>';
    }).join('');
    var ready = INBOX.domains.filter(function (d) { return d.verified; });
    var pick = ready.length ? ready : INBOX.domains;
    if (sel) sel.innerHTML = pick.map(function (d) {
      return '<option value="' + esc(String(d.id)) + '">' + esc(d.domain) + '</option>';
    }).join('');
  }
}

function inboxLoadBoxes() {
  apiCall('/api/v1/private-email/boxes').then(function (d) {
    INBOX.boxes = (d && d.boxes) || [];
    var el = document.getElementById('inboxBoxes');
    if (!el) return;
    if (!INBOX.boxes.length) {
      el.innerHTML = 'No address yet &mdash; create the first one below.';
    } else {
      el.innerHTML = INBOX.boxes.map(function (b) {
        return '<div style="display:flex;gap:12px;align-items:center;justify-content:space-between;padding:10px 0;border-bottom:1px solid #eef2f7">'
          + '<div><strong>' + esc(b.email_address) + '</strong> <span style="color:#64748b;margin-left:8px">' + esc(b.status || '') + '</span></div>'
          + '</div>';
      }).join('');
    }
  }).catch(function (e) {
    var el = document.getElementById('inboxBoxes');
    if (el) el.innerHTML = '<div style="color:#b91c1c">' + esc(e.message) + '</div>';
  });
}

function inboxRenderRecent() {
  var el = document.getElementById('inboxRecent');
  if (!el) return;
  var sc = document.getElementById('inboxSearchClear');
  if (sc) { sc.style.display = INBOX.q ? '' : 'none'; sc.onclick = inboxClearSearch; }
  if (!INBOX.messages.length) {
    el.innerHTML = INBOX.q
      ? 'No mail matches &ldquo;' + esc(INBOX.q) + '&rdquo;. The search looks at the subject, the sender and the opening text of every message in this view. <button class="btn" id="inboxSearchClear2">Clear the search</button>'
      : 'Nothing has arrived yet. Mail to any address above appears here.';
    var sc2 = document.getElementById('inboxSearchClear2');
    if (sc2) sc2.onclick = inboxClearSearch;
    return;
  }
  el.innerHTML = INBOX.messages.map(function (m) {
    var when = m.received_at ? new Date(m.received_at).toLocaleString() : '';
    return '<div style="padding:10px 0;border-bottom:1px solid #eef2f7">'
      + '<div style="display:flex;gap:10px;justify-content:space-between">'
      + '<strong>' + esc(m.subject || '(no subject)') + '</strong>'
      + '<span style="color:#64748b">' + esc(when) + '</span></div>'
      + '<div style="color:#64748b">' + esc(m.from_address || '') + ' &rarr; ' + esc(m.address || '') + '</div>'
      + '<div style="color:#64748b;margin-top:4px">' + esc(m.snippet || '') + '</div>'
      + '</div>';
  }).join('');
}

function inboxAddDomain() {
  var name = ((document.getElementById('domName') || {}).value || '').trim();
  var key = ((document.getElementById('domKey') || {}).value || '').trim();
  if (!name) { inboxNote('Type the domain you own first.', false); return; }
  var btn = document.getElementById('domAdd');
  if (btn) btn.disabled = true;
  apiCall('/api/v1/private-email/domains', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ domain: name, mailgun_api_key: key })
  }).then(function () {
    document.getElementById('domName').value = '';
    document.getElementById('domKey').value = '';
    inboxNote('Domain added. Paste the records it prints, then press Check again.', true);
    inboxLoad();
  }).catch(function (e) { inboxNote(e.message, false); })
    .then(function () { if (btn) btn.disabled = false; });
}

function inboxAddBox() {
  var domainId = (document.getElementById('boxDomain') || {}).value;
  var local = ((document.getElementById('boxLocal') || {}).value || '').trim();
  if (!domainId) { inboxNote('Add a domain first.', false); return; }
  if (!local) { inboxNote('Type the address you want, e.g. info.', false); return; }
  var btn = document.getElementById('boxAdd');
  if (btn) btn.disabled = true;
  apiCall('/api/v1/private-email/boxes', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ domain_id: domainId, local_part: local })
  }).then(function () {
    document.getElementById('boxLocal').value = '';
    inboxNote('Address created. Mail to it now lands in the inbox.', true);
    inboxLoad();
  }).catch(function (e) { inboxNote(e.message, false); })
    .then(function () { if (btn) btn.disabled = false; });
}

function inboxVerify(id) {
  apiCall('/api/v1/private-email/domains/' + id + '/verify', { method: 'POST' })
    .then(function (d) {
      var ok = !!(d && d.verified);
      inboxNote(ok ? 'Your records are live — this domain receives mail now.' : 'Not verified yet: the records are not visible in DNS.', ok);
      inboxLoad();
    }).catch(function (e) { inboxNote(e.message, false); });
}

function inboxRecords(id) {
  apiCall('/api/v1/private-email/domains/' + id + '/records').then(function (d) {
    var rows = (d && d.records) || [];
    if (!rows.length) { inboxNote('No records to show yet.', true); return; }
    window.alert('Paste these at your DNS provider:\n\n' + rows.map(function (r) {
      return [r.type, r.name, r.value].filter(Boolean).join('  ');
    }).join('\n'));
    inboxNote('Records shown — ' + rows.length + ' line(s).', true);
  }).catch(function (e) { inboxNote(e.message, false); });
}

// ---- Do not mail (cron 2026-11-23) -------------------------------------------------------------
// The account's OWN do-not-mail list. GET|POST /api/compliance/suppressions, DELETE .../:id, the
// CSV twin and GET /api/v1/settings/do-not-mail/webhook have been served since 2026-11-20/22 with
// NO screen on this console, so a customer could not see who asked to stop, block an address that
// asked by phone, or hand the operator the provider's delivery-events address. A backend route with
// no UI is a defect. Reading and releasing are scoped to the caller's own workspace; ADDING an
// address is an operator act (the server answers 403 in a sentence for anyone else), so the form
// appears for a platform admin only.

