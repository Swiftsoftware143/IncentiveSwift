/* IncentiveSwift customer dashboard — module `inbox.js` (kanban t_7c38a2cd)
 *
 * Owns: the private inbox: domains and their mail-provider key, DNS records, addresses, recent mail and mail search
 *
 * API calls made here: GET|POST /api/v1/private-email/domains, POST /api/v1/private-email/domains/:id/verify, GET /api/v1/private-email/domains/:id/records, GET|POST /api/v1/private-email/boxes, GET /api/v1/private-email/messages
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
  mount = document.getElementById('mount-inbox');
  if (mount) {
    html = "\n  \u003c!-- \u2500\u2500 Inbox (kanban t_101cd6ca) \u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\n       The multi-address inbox the fleet runs: the customer's own domain, their own mail provider\n       credential, and every address they create. Reading and answering happens on the mail client\n       (inbox.incentiveswift.com), which is this same account and this same data. -->\n  \u003cdiv class=\"card\" id=\"inbox-card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">\ud83d\udcec Your inbox\u003c/h2>\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 14px\">Your own addresses on your own domain. Open the mail client to read and answer &mdash; it is the same account, so there is nothing to sign in to twice.\u003c/p>\n    \u003cdiv style=\"margin:0 0 6px\">\u003ca class=\"btn\" id=\"mail-client-link\" href=\"https://inbox.incentiveswift.com\" target=\"_blank\" rel=\"noopener\" style=\"text-decoration:none;display:inline-block\">Open the mail client\u003c/a>\u003c/div>\n    \u003cdiv id=\"inboxMsg\" role=\"status\" style=\"font-size:13px;margin-top:10px\">\u003c/div>\n    \u003ch3 style=\"font-size:15px;font-weight:600;color:#1e293b;margin:18px 0 8px\">Your domains\u003c/h3>\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 10px\">Add the domain you already own. We print the exact records to paste at your DNS provider, and until they verify the addresses below cannot receive mail.\u003c/p>\n    \u003cdiv id=\"inboxDomains\" style=\"color:#64748b;font-size:14px\">Loading domains&hellip;\u003c/div>\n    \u003cdiv style=\"display:flex;gap:10px;flex-wrap:wrap;margin-top:14px;align-items:flex-end\">\n      \u003cdiv style=\"flex:1;min-width:200px\">\n        \u003clabel style=\"display:block;font-size:13px;font-weight:600;color:#334155;margin-bottom:6px\" for=\"domName\">Your domain\u003c/label>\n        \u003cinput type=\"text\" id=\"domName\" maxlength=\"255\" placeholder=\"yourbusiness.com\"\n               style=\"width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px\">\n      \u003c/div>\n      \u003cdiv style=\"flex:1;min-width:220px\">\n        \u003clabel style=\"display:block;font-size:13px;font-weight:600;color:#334155;margin-bottom:6px\" for=\"domKey\">Mailgun API key\u003c/label>\n        \u003cinput type=\"password\" id=\"domKey\" maxlength=\"200\" placeholder=\"key-&hellip; (stored encrypted)\"\n               style=\"width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px\">\n      \u003c/div>\n      \u003cbutton class=\"btn\" id=\"domAdd\" onclick=\"inboxAddDomain()\">Add domain\u003c/button>\n    \u003c/div>\n    \u003ch3 style=\"font-size:15px;font-weight:600;color:#1e293b;margin:18px 0 8px\">Your addresses\u003c/h3>\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 10px\">Every address the inbox receives on. A plan limit is enforced by the server, and its refusal is the sentence shown here &mdash; never a dead button.\u003c/p>\n    \u003cdiv id=\"inboxBoxes\" style=\"color:#64748b;font-size:14px\">Loading addresses&hellip;\u003c/div>\n    \u003cdiv style=\"display:flex;gap:10px;flex-wrap:wrap;margin-top:14px;align-items:flex-end\">\n      \u003cdiv style=\"flex:1;min-width:180px\">\n        \u003clabel style=\"display:block;font-size:13px;font-weight:600;color:#334155;margin-bottom:6px\" for=\"boxDomain\">On domain\u003c/label>\n        \u003cselect id=\"boxDomain\" style=\"width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px\">\u003c/select>\n      \u003c/div>\n      \u003cdiv style=\"flex:1;min-width:140px\">\n        \u003clabel style=\"display:block;font-size:13px;font-weight:600;color:#334155;margin-bottom:6px\" for=\"boxLocal\">Address\u003c/label>\n        \u003cinput type=\"text\" id=\"boxLocal\" maxlength=\"64\" placeholder=\"info\"\n               style=\"width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px\">\n      \u003c/div>\n      \u003cbutton class=\"btn\" id=\"boxAdd\" onclick=\"inboxAddBox()\">Create address\u003c/button>\n    \u003c/div>\n    \u003ch3 style=\"font-size:15px;font-weight:600;color:#1e293b;margin:18px 0 8px\">Recent mail\u003c/h3>\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 10px\">The newest messages that arrived at any of your addresses, whichever address they came to. Reading the whole thread happens in the mail client.\u003c/p>\n    \u003c!-- The Clear button sits on its OWN line, left-aligned: the inline-guide panel is fixed over the\n         right-hand column of this page (measured 2026-11-13: #ig-panel x 976-1336, z 99999), which\n         covered a right-aligned button and made it unclickable until the guide was closed. -->\n    \u003cdiv style=\"display:flex;gap:8px;flex-wrap:wrap;margin:0 0 10px;align-items:center\">\n      \u003cinput type=\"search\" id=\"inboxSearch\" placeholder=\"Search subject, sender or text\" aria-label=\"Search mail\" autocomplete=\"off\" style=\"flex:1 1 100%;min-width:200px;box-sizing:border-box;padding:9px 10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px\">\n      \u003cbutton class=\"btn\" id=\"inboxSearchClear\" style=\"display:none\">Clear search\u003c/button>\n    \u003c/div>\n    \u003cdiv id=\"inboxRecent\" style=\"color:#64748b;font-size:14px\">Loading messages&hellip;\u003c/div>\n  \u003c/div>\n";
    mount.innerHTML = html;
  }
})();

/* Lifted out of this card's own markup: innerHTML does not execute a <script>,
   so it runs here, immediately after the mount above. Same code, same moment. */

    /* SESSION HANDOFF TO THE MAIL CLIENT (2026-11-20). The sentence above promises "nothing to sign
       in to twice", and the door dropped the customer on a login form on another host with a password
       they only ever saw once, in the welcome email. The console now hands the SAME session over the
       way the marketing signup already does: in the URL FRAGMENT (#token=...), which a browser never
       sends to the server, so it cannot reach an nginx access log or a Referer header. The mail client
       stores it as its own session and strips the fragment before its first render. */
    (function () {
      var a = document.getElementById('mail-client-link');
      if (!a) return;
      a.addEventListener('click', function () {
        var t = '';
        try { t = sessionStorage.getItem('is_token') || localStorage.getItem('ws_fs_token') || ''; } catch (e) {}
        if (t) this.href = 'https://inbox.incentiveswift.com/#token=' + encodeURIComponent(t);
      });
    })();
    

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
          + '<button class="btn btn-sm" style="background:#64748b" onclick="inboxRemoveBox(\'' + String(b.id) + '\',\'' + esc(b.email_address).replace(/'/g, "\\'") + '\')">Remove</button>'
          + '</div>';
      }).join('');
    }
  }).catch(function (e) {
    var el = document.getElementById('inboxBoxes');
    if (el) el.innerHTML = '<div style="color:#b91c1c">' + esc(e.message) + '</div>';
  });
}

// DELETE /api/v1/private-email/boxes/:id — retire one address. Mail already received stays in the
// inbox (messages carry their own rows); this removes the ADDRESS so nothing new lands on it.
function inboxRemoveBox(id, addr) {
  if (!id) return;
  if (!confirm('Stop receiving on ' + (addr || 'this address') + '? Mail already received stays in the inbox.')) return;
  apiCall('/api/v1/private-email/boxes/' + encodeURIComponent(id), { method: 'DELETE' })
    .then(function () { inboxLoadBoxes(); })
    .catch(function (e) {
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

/* ── inline guide for the card this module owns (kanban t_d45a9d46) ─────────────────────
   The panel's key is the card's own anchor, so /dashboard opens the page-level entry and
   /dashboard#<card> opens that card's. Content lives here, never in the shell: deleting
   this module removes its card, its nav and its guide together. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {"inbox-card": {"title": "Inbox", "desc": "Your own mail domain on this workspace. The card adds the domain, prints the exact DNS records to paste at your provider, checks them, creates the addresses mail arrives on, shows the newest mail and opens the mail client. Nothing here is a drawing: every figure is the server's answer.", "actions": ["Add your domain and its mail-provider key", "Paste the records it prints, then press Check again", "Create the addresses you want", "Search the newest mail"], "guideHref": "https://app.incentiveswift.com/guide.html#workspaces-inbox"}});
