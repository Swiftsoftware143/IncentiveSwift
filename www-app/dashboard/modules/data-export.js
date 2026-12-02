/* IncentiveSwift dashboard — module `data-export.js` (kanban t_3d428153).
 *
 * Owns: download my data (GET /api/v1/analytics/export).
 *
 * Classic script on purpose: this page's inline onclick= handlers call these functions by global
 * name, so each module is loaded in the original order rather than rewritten as an ES module —
 * same order, same globals, same behaviour, one file per feature. Deleting this file and its one
 * <script> line in index.html removes exactly this feature and nothing else.
 */
// ── Your data: the customer-facing face of GET /api/v1/analytics/export ─────────────────────────
// The route existed with no screen in this console (an operator-only reader), so a customer who
// wanted their own records had to ask. One path, one auth header (ppAuth), four honest outcomes:
// session expired, nothing yet, downloaded N rows, or the server's own refusal sentence.
function downloadMyCsv(type, btn) {
  var msg = document.getElementById('your-data-msg');
  function say(t, c) { if (msg) { msg.textContent = t; msg.style.color = c || '#2563eb'; } }
  if (btn) btn.disabled = true;
  say('Preparing your file\u2026');
  fetch('/api/v1/analytics/export?type=' + encodeURIComponent(type), { headers: ppAuth(), cache: 'no-store' })
    .then(function (r) {
      if (r.status === 401) { say('Your session expired \u2014 sign in again and the download will work.', '#dc2626'); if (btn) btn.disabled = false; return null; }
      if (!r.ok) throw new Error('The export could not be prepared (' + r.status + '). Try again in a moment.');
      return r.text();
    })
    .then(function (csv) {
      if (csv === null) return;
      var lines = String(csv || '').replace(/\r/g, '').trim().split('\n').filter(function (l) { return l.length; });
      if (lines.length < 2) {
        say('There is nothing to download yet \u2014 this file fills up as you use the app.', '#64748b');
        if (btn) btn.disabled = false;
        return;
      }
      var blob = new Blob([csv], { type: 'text/csv;charset=utf-8' });
      var a = document.createElement('a');
      var d = new Date();
      var stamp = d.getFullYear() + '-' + String(d.getMonth() + 1).padStart(2, '0') + '-' + String(d.getDate()).padStart(2, '0');
      a.href = URL.createObjectURL(blob);
      a.download = 'incentiveswift-' + type + '-' + stamp + '.csv';
      document.body.appendChild(a);
      a.click();
      setTimeout(function () { URL.revokeObjectURL(a.href); if (a.parentNode) a.parentNode.removeChild(a); }, 1500);
      say('Downloaded ' + (lines.length - 1) + ' row' + (lines.length === 2 ? '' : 's') + '.', '#047857');
      if (btn) btn.disabled = false;
    })
    .catch(function (e) { say(e.message || 'The export could not be prepared.', '#dc2626'); if (btn) btn.disabled = false; });
}

