/* IncentiveSwift customer dashboard — module `mcp.js` (kanban t_7c38a2cd)
 *
 * Owns: the MCP card: endpoint, this workspace's token, the tool list and the copy-paste client config
 *
 * API calls made here: GET /api/v1/api-keys, POST /api/v1/api-keys/:id/reveal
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
  mount = document.getElementById('mount-mcp');
  if (mount) {
    html = "\n  \u003cdiv class=\"card\" id=\"mcp-card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">MCP &mdash; connect your AI tools\u003c/h2>\n    \u003c!-- Customer-facing MCP entry (2026-11-14). docs/fleet-mcp-nav-convention.md asks for ONE entry\n         labelled MCP, in the same slot relative to the account/Settings entry, in every app; this\n         console is a page of cards rather than a nav, so the card sits directly above \"Your account\"\n         (anchor rule 2: the account entry). Blocks 1-4 only: endpoint, this workspace's token by\n         prefix with the app's own session-only reveal, the real tool list for an incentiveswift\n         key, and a copy-paste client config. There is no audit block \u2014 the MCP audit log is a file\n         the mcp service owns and no app can read it. -->\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 14px\">Point any MCP client (Claude Code, Cursor, Hermes, or your own agent) at the endpoint below, with this workspace&rsquo;s API key as the Bearer token, and it can read this workspace&rsquo;s IncentiveSwift data. Read-only &mdash; nothing on this page can change your data.\u003c/p>\n\n    \u003cdiv style=\"margin:0 0 14px\">\n      \u003cdiv style=\"font-size:13px;font-weight:600;color:#334155;margin:0 0 6px\">Endpoint\u003c/div>\n      \u003cdiv style=\"display:flex;gap:8px;align-items:center;flex-wrap:wrap\">\n        \u003ccode style=\"background:#f1f5f9;padding:6px 10px;border-radius:6px;font-size:13px\">https://hooks.swiftsoftware.net/mcp\u003c/code>\n        \u003cbutton class=\"btn\" style=\"padding:4px 10px;font-size:12px\" onclick=\"mcpCopy('https://hooks.swiftsoftware.net/mcp')\">Copy\u003c/button>\n        \u003cspan id=\"mcp-msg\" style=\"font-size:12px\">\u003c/span>\n      \u003c/div>\n    \u003c/div>\n\n    \u003cdiv style=\"margin:0 0 14px\">\n      \u003cdiv style=\"font-size:13px;font-weight:600;color:#334155;margin:0 0 6px\">Your token\u003c/div>\n      \u003cdiv id=\"mcp-token\" style=\"font-size:14px;color:#64748b\">Loading your key&hellip;\u003c/div>\n      \u003cdiv style=\"font-size:12px;color:#64748b;margin-top:4px\">This is the same key as the \u003cstrong>API keys\u003c/strong> card below. Viewing it is one click \u2014 no password \u2014 and every view is recorded.\u003c/div>\n    \u003c/div>\n\n    \u003cdiv style=\"margin:0 0 14px\">\n      \u003cdiv style=\"font-size:13px;font-weight:600;color:#334155;margin:0 0 6px\">Tools your key can call\u003c/div>\n      \u003cul id=\"mcp-tools\" style=\"margin:0;padding-left:18px;font-size:13px;color:#475569;line-height:1.7\">\u003c/ul>\n    \u003c/div>\n\n    \u003cdiv>\n      \u003clabel for=\"mcp-config\" style=\"display:block;font-size:13px;font-weight:600;color:#334155;margin:0 0 6px\">Connect\u003c/label>\n      \u003ctextarea id=\"mcp-config\" readonly style=\"width:100%;box-sizing:border-box;height:118px;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-family:ui-monospace,Menlo,monospace;font-size:12px;color:#334155;background:#f8fafc\">{\n  \"mcpServers\": {\n    \"incentiveswift\": {\n      \"url\": \"https://hooks.swiftsoftware.net/mcp\",\n      \"headers\": { \"Authorization\": \"Bearer YOUR_API_KEY\" }\n    }\n  }\n}\u003c/textarea>\n      \u003cbutton class=\"btn\" style=\"padding:4px 10px;font-size:12px;margin-top:6px\" onclick=\"mcpCopy(document.getElementById('mcp-config').value)\">Copy config\u003c/button>\n    \u003c/div>\n  \u003c/div>\n";
    mount.innerHTML = html;
  }
})();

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

/* ── inline guide for the card this module owns (kanban t_d45a9d46) ─────────────────────
   The panel's key is the card's own anchor, so /dashboard opens the page-level entry and
   /dashboard#<card> opens that card's. Content lives here, never in the shell: deleting
   this module removes its card, its nav and its guide together. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {"mcp-card": {"title": "MCP — connect your AI tools", "desc": "Connect an AI client to this workspace over the Model Context Protocol. The card prints the endpoint, the token, the tools the server exposes and the config a client needs. The token acts with this workspace's access, so treat it like a password.", "actions": ["Copy the endpoint address", "Copy the token", "Copy the client config for your tool"], "guideHref": "https://app.incentiveswift.com/guide.html#mcp"}});
