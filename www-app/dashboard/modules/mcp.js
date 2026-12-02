/* IncentiveSwift dashboard — module `mcp.js` (kanban t_3d428153).
 *
 * Owns: the MCP card: endpoint, token and the copy control.
 *
 * Classic script on purpose: this page's inline onclick= handlers call these functions by global
 * name, so each module is loaded in the original order rather than rewritten as an ES module —
 * same order, same globals, same behaviour, one file per feature. Deleting this file and its one
 * <script> line in index.html removes exactly this feature and nothing else.
 */
/* ── MCP card (2026-11-14) ───────────────────────────────────────────────────────────────────────
   The customer's own MCP door. The token block reads the SAME GET /api/v1/api-keys the API keys
   card reads and reveals through the app's own session-only route, so the two screens cannot
   disagree. The tool list is the real set the fleet MCP server exposes for an incentiveswift key
   (each AppSpec key yields <key>_summary and <key>_search; the admin-only <key>_list_tenants is
   never offered here). No audit block: the MCP audit log has no read API. */


function mcpMsg(text, ok) {
  var el = document.getElementById('mcp-msg');
  if (!el) return;
  el.textContent = text || '';
  el.style.color = ok === false ? '#b91c1c' : '#166534';
}

function mcpCopy(v) {
  var done = function (good) {
    mcpMsg(good ? 'Copied.' : 'Could not copy automatically — select the text and press Ctrl+C', good);
  };
  // A clipboard write can be DENIED (permissions policy, an unfocused tab, a hardened browser) even
  // when the API exists — measured 2026-11-14 in headless Chromium, where writeText rejected while
  // execCommand('copy') succeeded. So a rejection falls THROUGH to the legacy path instead of
  // reporting a failure the user can see through.
  var legacy = function () {
    try {
      var t = document.createElement('textarea');
      t.value = v; document.body.appendChild(t); t.select();
      var good = document.execCommand('copy');
      document.body.removeChild(t);
      return good;
    } catch (e) { return false; }
  };
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(v).then(function () { done(true); }, function () { done(legacy()); });
      return;
    }
  } catch (e) {}
  done(legacy());
}

function mcpLoad() {
  // The tool list lives INSIDE the loader: `mcpLoad()` is called from the boot block, which runs
  // before this block's own top-level statements, so a shared `var` would be undefined there
  // (measured live 2026-11-14 — TypeError, empty list, no token block).
  var MCP_TOOLS = [
    ['incentiveswift_summary / _search', 'entries (leads): contact name, email, phone, outcome'],
    ['incentiveswift_contacts_summary / _search', 'contacts: name, email, phone, business name'],
    ['incentiveswift_campaigns_summary / _search', 'campaigns: name, slug, type, status'],
    ['incentiveswift_referrals_summary / _search', 'referrals: code, source, campaign, converted or pending'],
    ['incentiveswift_tags_summary / _search', 'tags: name and colour'],
    ['incentiveswift_tickets_summary / _search', 'support tickets: subject, category, status'],
    ['incentiveswift_inbound_messages_summary / _search', 'inbound messages: from number, direction, campaign'],
    ['incentiveswift_loyalty_programs_summary / _search', 'loyalty programmes: name, description, active state'],
    ['incentiveswift_loyalty_tiers_summary / _search', 'loyalty tiers: name, perks, minimum points'],
    ['incentiveswift_credit_transactions_summary / _search', 'credit transactions: action, description, amount'],
    ['incentiveswift_pending_emails_summary / _search', 'pending emails: template type, recipient, status']
  ];
  var ul = document.getElementById('mcp-tools');
  if (ul) {
    var h = '';
    MCP_TOOLS.forEach(function (t) {
      h += '<li><code style="font-size:12px;color:#4f46e5">' + esc(t[0]) + '</code> &mdash; ' + esc(t[1]) + '</li>';
    });
    ul.innerHTML = h;
  }
  var box = document.getElementById('mcp-token');
  if (!box) return;
  apiCall('/api/v1/api-keys').then(function (d) {
    var keys = (d && d.api_keys) || [];
    var k = keys.filter(function (x) { return x.is_active; })[0];
    if (!k) {
      box.innerHTML = '<span style="color:#64748b">No active key yet &mdash; create one in the <strong>API keys</strong> card below, then come back here.</span>';
      return;
    }
    box.innerHTML = '<strong>' + esc(k.name || 'API key') + '</strong> '
      + '<code style="font-size:12px;color:#4f46e5">' + esc(k.prefix || '') + '&hellip;</code> '
      + '<a href="#" onclick="akReveal(\'' + esc(k.id) + '\',false);return false;" style="color:#2563eb;margin-left:6px;text-decoration:underline">View</a>'
      + ' <a href="#" onclick="akReveal(\'' + esc(k.id) + '\',true);return false;" style="color:#2563eb;margin-left:6px;text-decoration:underline">Copy</a>';
  }).catch(function (e) {
    box.innerHTML = '<span style="color:#b91c1c">' + esc(e.message || 'Could not read your key') + '</span>';
  });
}


