/* IncentiveSwift dashboard — module `compliance.js` (kanban t_3d428153).
 *
 * Owns: your do-not-mail list: add, release one entry, csv export, webhook.
 *
 * Classic script on purpose: this page's inline onclick= handlers call these functions by global
 * name, so each module is loaded in the original order rather than rewritten as an ES module —
 * same order, same globals, same behaviour, one file per feature. Deleting this file and its one
 * <script> line in index.html removes exactly this feature and nothing else.
 */
var DNM = { rows: null, err: false };
function dnmAuth() { return { 'Authorization': 'Bearer ' + token }; }
function dnmMsg(t, kind) {
  var m = document.getElementById('dnm-msg');
  if (!m) return;
  m.style.color = (kind === 'e') ? '#dc2626' : (kind === 's' ? '#16a34a' : '#64748b');
  m.textContent = t;
}
function dnmAdmin() {
  var u = user || {};
  return u.role === 'admin' || u.role === 'super_admin';
}
function dnmWhen(s) {
  if (!s) return '';
  try { var d = new Date(s); return isNaN(d.getTime()) ? '' : d.toLocaleDateString(); } catch (e) { return ''; }
}
function dnmClassLabel(c) {
  return c === 'all' ? 'Everything, including marketing' : 'Notices about their workspace';
}
function dnmLoad() {
  var box = document.getElementById('dnm-list');
  if (!box) return;
  // `DNM` is created on first use: the boot block reaches this loader before the declaration in this
  // script block has run (measured in real Chromium: `Cannot set properties of undefined`, which left
  // the card on "Loading the list…" for ever). A screen that throws on its own state object never
  // paints an answer, so the object is made self-initialising rather than moved.
  if (typeof DNM === 'undefined') window.DNM = { rows: null, err: false };
  var add = document.getElementById('dnm-add');
  if (add) add.style.display = dnmAdmin() ? 'block' : 'none';
  DNM.err = false;
  fetch(window.location.origin + '/api/compliance/suppressions', { headers: dnmAuth(), cache: 'no-store' })
    .then(function (r) {
      return r.text().then(function (t) {
        var d = null; try { d = JSON.parse(t); } catch (e) {}
        if (!r.ok) throw new Error((d && (d.error || d.message)) || ('Error ' + r.status));
        return d || {};
      });
    })
    .then(function (d) {
      DNM.rows = Array.isArray(d.suppressions) ? d.suppressions : [];
      dnmRender();
    })
    .catch(function (e) {
      // A FAILED read must never paint as an empty list: "nobody has opted out" is a statement
      // about the customer's list, and a failed call is not that statement.
      DNM.err = true;
      box.innerHTML = '<div style="color:#b91c1c;font-size:14px">The list could not be loaded' +
        (e && e.message ? ' \u2014 ' + esc(e.message) : '') + '. Try again in a moment.</div>';
    });
  dnmWebhook();
}
function dnmRender() {
  var box = document.getElementById('dnm-list');
  if (!box) return;
  var rows = DNM.rows || [];
  if (!rows.length) {
    box.innerHTML = '<div style="color:#64748b;font-size:14px">Nobody has asked this account to stop mailing them. A hard bounce, a spam complaint or an unsubscribe link will add an address here by itself.</div>';
    return;
  }
  var h = '<div style="overflow-x:auto"><table style="width:100%;border-collapse:collapse;font-size:13px">' +
    '<thead><tr style="text-align:left;color:#64748b;font-size:12px">' +
    '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">Address</th>' +
    '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">What is stopped</th>' +
    '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">Why</th>' +
    '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">Added</th>' +
    '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0"></th></tr></thead><tbody>';
  rows.forEach(function (r) {
    var id = String(r.id || '');
    h += '<tr data-dnm-row="' + esc(r.address || '') + '">' +
      '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9;font-weight:600;color:#1e293b">' + esc(r.address || '') + '</td>' +
      '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9;color:#334155">' + esc(dnmClassLabel(r.mail_class)) + '</td>' +
      '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9;color:#475569">' + esc(r.reason || '') + '</td>' +
      '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9;color:#64748b">' + esc(dnmWhen(r.created_at)) + '</td>' +
      '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' +
      '<button class="btn btn-sm" style="background:#e2e8f0;color:#334155" data-dnm-allow="' + esc(id) + '" data-dnm-addr="' + esc(r.address || '') + '">Allow again</button></td></tr>';
  });
  h += '</tbody></table></div>';
  box.innerHTML = h;
  box.querySelectorAll('[data-dnm-allow]').forEach(function (b) {
    b.onclick = function () { dnmRelease(b.getAttribute('data-dnm-allow'), b.getAttribute('data-dnm-addr')); };
  });
}
function dnmAdd() {
  var addrEl = document.getElementById('dnm-address');
  var addr = (addrEl && addrEl.value || '').trim();
  var cls = (document.getElementById('dnm-class') || {}).value || 'notification';
  var reason = ((document.getElementById('dnm-reason') || {}).value || '').trim();
  if (addr.indexOf('@') < 1 || addr.length < 5) {
    dnmMsg('Type a full email address, for example person@company.com.', 'e');
    return;
  }
  var btn = document.getElementById('dnm-add-btn');
  if (btn) btn.disabled = true;
  dnmMsg('Adding\u2026', 'i');
  fetch(window.location.origin + '/api/compliance/suppressions', {
    method: 'POST',
    headers: (function () { var h = dnmAuth(); h['Content-Type'] = 'application/json'; return h; })(),
    body: JSON.stringify({ address: addr, mail_class: cls, reason: reason })
  })
    .then(function (r) {
      return r.text().then(function (t) {
        var d = null; try { d = JSON.parse(t); } catch (e) {}
        if (!r.ok) throw new Error((d && (d.error || d.message)) || ('Error ' + r.status));
        return d || {};
      });
    })
    .then(function () {
      if (addrEl) addrEl.value = '';
      var re = document.getElementById('dnm-reason'); if (re) re.value = '';
      dnmMsg(addr + ' is on the list \u2014 this account will not mail it again.', 's');
      dnmLoad();
    })
    .catch(function (e) { dnmMsg((e && e.message) || 'That address could not be added.', 'e'); })
    .then(function () { if (btn) btn.disabled = false; });
}
function dnmRelease(id, addr) {
  if (!id) { dnmMsg('That entry has no id, so it cannot be released.', 'e'); return; }
  if (!confirm('Allow mail to ' + (addr || 'this address') + ' again?')) return;
  dnmMsg('Releasing\u2026', 'i');
  fetch(window.location.origin + '/api/compliance/suppressions/' + encodeURIComponent(id), {
    method: 'DELETE', headers: dnmAuth()
  })
    .then(function (r) {
      if (r.status === 204 || r.ok) return null;
      return r.text().then(function (t) {
        var d = null; try { d = JSON.parse(t); } catch (e) {}
        throw new Error((d && (d.error || d.message)) || ('Error ' + r.status));
      });
    })
    .then(function () {
      dnmMsg((addr || 'The address') + ' can receive mail again.', 's');
      dnmLoad();
    })
    .catch(function (e) { dnmMsg((e && e.message) || 'The entry could not be released.', 'e'); });
}
function dnmCsv() {
  dnmMsg('Preparing the file\u2026', 'i');
  fetch(window.location.origin + '/api/compliance/suppressions.csv', { headers: dnmAuth(), cache: 'no-store' })
    .then(function (r) {
      if (!r.ok) throw new Error('Error ' + r.status);
      return r.blob();
    })
    .then(function (b) {
      var url = URL.createObjectURL(b);
      var a = document.createElement('a');
      a.href = url; a.download = 'do-not-mail.csv';
      document.body.appendChild(a); a.click(); a.remove();
      setTimeout(function () { URL.revokeObjectURL(url); }, 5000);
      dnmMsg('The file is downloading.', 's');
    })
    .catch(function (e) { dnmMsg('The list could not be downloaded: ' + ((e && e.message) || 'unknown error'), 'e'); });
}
// The provider's delivery-events address, for the operator only (the server answers 403 in a
// sentence to anyone else, and this line then simply stays empty). It is the address the mail
// service posts a hard bounce, a spam complaint and an unsubscribe to, and it is what puts the
// addresses on this list without anybody typing them.
function dnmWebhook() {
  var el = document.getElementById('dnm-webhook');
  if (!el || !dnmAdmin()) return;
  fetch(window.location.origin + '/api/v1/settings/do-not-mail/webhook', { headers: dnmAuth(), cache: 'no-store' })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (d) {
      if (!d || !d.url) return;
      var last = d.last_event_at ? (' Last report: ' + dnmWhen(d.last_event_at) + '.') : ' No report has arrived yet.';
      el.innerHTML = 'Delivery events for the mail service: <code style="font-size:12px">' + esc(d.url) + '</code>.' + esc(last);
    })
    .catch(function () { /* the list itself is the important half; leave this line empty */ });
}

