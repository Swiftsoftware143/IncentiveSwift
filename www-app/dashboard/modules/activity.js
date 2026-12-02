/* IncentiveSwift customer dashboard — module `activity.js` (kanban t_7c38a2cd)
 *
 * Owns: Your numbers (campaigns, entries, participants, points, rewards), Your usage bars, Recent activity and the first-steps checklist
 *
 * API calls made here: GET /api/v1/dashboard/stats, /api/v1/dashboard/activity, /api/v1/me/usage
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
  mount = document.getElementById('mount-dash-numbers');
  if (mount) {
    html = "  \u003cdiv class=\"card\" id=\"dash-setup\" data-first-steps=\"1\" style=\"display:none\">\u003c/div>\n  \u003cdiv class=\"card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">Your numbers\u003c/h2>\n    \u003c!-- Two routes this app already ships had NO caller on any served page: GET /api/v1/dashboard/stats\n         (total_campaigns / total_entries / total_participants / total_points / total_rewards) and\n         GET /api/v1/dashboard/activity (the newest entries). The customer guide has always told the\n         reader the dashboard shows these at a glance, so the page below now renders the server's own\n         figures. Nothing is invented here and nothing is cached for display: every tile is the\n         endpoint's own answer at load. -->\n    \u003cdiv id=\"dash-stats\" style=\"color:#64748b;font-size:14px\">Loading your numbers&hellip;\u003c/div>\n  \u003c/div>\n  \u003cdiv class=\"card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">Your usage\u003c/h2>\n    \u003c!-- GET /api/v1/me/usage had NO caller on any served page (measured 2026-10-16: the route\n         existed, answered this workspace's own live counts, and rendered nowhere). The allowance\n         beside each figure is the plan's own limit, read from the `plan` object GET /api/v1/auth/me\n         returns - the SAME object the plan ladder at the bottom of this page renders - so the number\n         a customer reads here and the number the gate applies come from one row. No limit and no\n         count is written into this page. -->\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 14px\">What this workspace is using right now, beside the allowance your plan carries. The counts are the server's own, read fresh on every load.\u003c/p>\n    \u003cdiv id=\"usage-out\" style=\"color:#64748b;font-size:14px\">Loading your usage&hellip;\u003c/div>\n  \u003c/div>\n  \u003cdiv class=\"card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">Recent activity\u003c/h2>\n    \u003cdiv id=\"dash-activity\" style=\"color:#64748b;font-size:14px\">Loading recent activity&hellip;\u003c/div>\n  \u003c/div>\n";
    mount.innerHTML = html;
  }
})();

// Declared HERE for the same reason as PB: `paintAccount()` (called at boot) repaints the usage
// card, so a `var USAGE` further down the file would throw `Cannot read properties of undefined`
// and abort the boot before the dashboard painted (measured in Chromium, 2026-10-16).
var USAGE = { data: null, err: false };

function dashNum(v) {
  if (v === null || v === undefined) return '—';
  var n = Number(v);
  return isFinite(n) ? n.toLocaleString('en-US') : String(v);
}
function dashMsg(id, text, kind) {
  var el = document.getElementById(id);
  if (!el) return;
  el.style.color = (kind === 'e') ? '#dc2626' : '#64748b';
  el.textContent = text;
}
// cron 2026-10-27 — a brand-new workspace lands on this page as zeros with no next step: the two
// things a customer MUST do before anyone can take part (build a campaign, and decide what a winner
// redeems) live in the CONSOLE, on another screen this page only links to. This card names them, in
// order, and each button deep-links the console's own screen (`#campaigns` / `#prizes`, both real
// views of that console's hash router).
//   * It paints only from a stats answer that actually carries the counts (`total_campaigns` and
//     `total_entries` numeric), so a failed or partial read can never make a busy workspace look new.
//   * It removes itself as soon as a campaign or an entry exists — never permanent furniture.
//   * It promises only what this app does: a campaign is the page people take part in, a prize pool
//     is what winners redeem.
function paintSetup(d) {
  var el = document.getElementById('dash-setup');
  if (!el) return;
  var c = Number(d && d.total_campaigns), e = Number(d && d.total_entries);
  if (!isFinite(c) || !isFinite(e) || (d.total_campaigns == null) || (d.total_entries == null)) { el.style.display = 'none'; return; }
  if (c > 0 || e > 0) { el.innerHTML = ''; el.style.display = 'none'; return; }
  var steps = [
    ['Create your first campaign', 'A campaign is the page people take part in \u2014 a quiz, a poll, a raffle or a loyalty card. Build it in the console\u2019s Campaigns screen.', '/admin/#campaigns', 'Open Campaigns'],
    ['Set up what a winner redeems', 'A prize pool is the reward a winner claims. Without one a campaign still collects entries, but there is nothing to hand over.', '/admin/#prizes', 'Open Prize Pools']
  ];
  var h = '<h2 style="font-size:16px;font-weight:600;color:#1e293b;margin:0 0 4px">Get set up</h2>'
    + '<p style="color:#64748b;font-size:13px;margin:0 0 10px">Two steps and your first participant can take part. This card goes away once a campaign or an entry exists.</p>';
  for (var i = 0; i < steps.length; i++) {
    h += '<div style="display:flex;gap:12px;align-items:flex-start;padding:10px 0' + (i ? ';border-top:1px solid #e2e8f0' : '') + '">'
      + '<div style="flex:0 0 24px;height:24px;border-radius:50%;background:#eef2ff;color:#4338ca;font-weight:700;font-size:12px;display:flex;align-items:center;justify-content:center">' + (i + 1) + '</div>'
      + '<div style="flex:1"><div style="font-weight:600;font-size:14px">' + esc(steps[i][0]) + '</div>'
      + '<div style="color:#64748b;font-size:12px;margin:2px 0 6px;max-width:60ch">' + esc(steps[i][1]) + '</div>'
      + '<button type="button" class="btn" data-first-step="' + esc(steps[i][2]) + '" onclick="location.href=\'' + steps[i][2] + '\'">' + esc(steps[i][3]) + '</button></div></div>';
  }
  el.innerHTML = h;
  el.style.display = '';
}
function loadStats() {
  fetch(window.location.origin + '/api/v1/dashboard/stats', {
    headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store'
  }).then(function (r) {
    return r.ok ? r.json() : null;
  }).then(function (d) {
    var el = document.getElementById('dash-stats');
    if (!el) return;
    if (!d) { dashMsg('dash-stats', 'Could not load your numbers right now.', 'e'); return; }
    var tiles = [
      ['Total campaigns', d.total_campaigns],
      ['Total entries', d.total_entries],
      ['Participants', d.total_participants],
      ['Points issued', d.total_points],
      ['Rewards given', d.total_rewards]
    ];
    var h = '<div class="stats">';
    for (var i = 0; i < tiles.length; i++) {
      h += '<div class="stat"><div class="v">' + esc(dashNum(tiles[i][1])) + '</div>'
        + '<div class="l">' + esc(tiles[i][0]) + '</div></div>';
    }
    el.innerHTML = h + '</div>';
    paintSetup(d);
  }).catch(function () {
    dashMsg('dash-stats', 'Could not load your numbers right now.', 'e');
  });
}
function loadActivity() {
  fetch(window.location.origin + '/api/v1/dashboard/activity', {
    headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store'
  }).then(function (r) {
    return r.ok ? r.json() : null;
  }).then(function (d) {
    var el = document.getElementById('dash-activity');
    if (!el) return;
    var list = (d && (d.activities || d.data)) || [];
    if (!list.length) {
      el.innerHTML = '<p style="color:#64748b;font-size:14px;margin:0">No entries yet. The newest '
        + 'entries to your campaigns appear here as people take part.</p>';
      return;
    }
    var h = '';
    for (var i = 0; i < list.length && i < 10; i++) {
      var a = list[i] || {};
      var when = localStamp(a.created_at);
      h += '<div class="act"><div><span class="a-c">' + esc(a.campaign || '') + '</span>'
        + ' <span class="a-w">— ' + esc(a.participant || 'Anonymous') + '</span></div>'
        + '<div class="a-w">' + esc(when) + '</div></div>';
    }
    el.innerHTML = h;
  }).catch(function () {
    dashMsg('dash-activity', 'Could not load recent activity right now.', 'e');
  });
}

// ---- Your usage -------------------------------------------------------------------------------
// The workspace's own live counts from GET /api/v1/me/usage, beside the plan's own allowances.
// The allowance for a key comes from the `plan` object on GET /api/v1/auth/me (`max_campaigns`
// top-level, `max_leads` / `max_tags` under `features`) - one source, the same one the plan ladder
// below renders. A plan that has not been read yet shows the count with "no limit set" rather than
// a guess, and the card repaints when the plan arrives (see paintAccount).
function usageLimitFor(usageKey) {
  var p = PB.plan || null;
  if (!p) return undefined; // the plan has not been read yet - never invent a limit
  if (usageKey === 'campaigns') return p.max_campaigns;
  // The paid allowance `plan_tiers.max_entries_per_month` is top-level on the /auth/me plan
  // object (the plan ladder already prints it), so it is read from the same row.
  if (usageKey === 'max_entries_per_month') return p.max_entries_per_month;
  var f = (p.features && typeof p.features === 'object' && !Array.isArray(p.features)) ? p.features : null;
  return f ? f[usageKey] : undefined;
}
function usageLimitLabel(v) {
  if (v === undefined || v === null) return 'no limit set';
  var n = Number(v);
  if (!isFinite(n)) return 'no limit set';
  if (n < 0) return 'unlimited';
  if (n === 0) return 'none on your plan';
  return n.toLocaleString('en-US');
}
function renderUsage() {
  var el = document.getElementById('usage-out');
  if (!el) return;
  if (USAGE.err) { dashMsg('usage-out', 'Could not load your usage right now.', 'e'); return; }
  var d = USAGE.data;
  if (!d) { el.textContent = 'Loading your usage\u2026'; return; }
  var rows = [
    ['Campaigns', d.campaigns, usageLimitFor('campaigns')],
    ['Leads', d.leads, usageLimitFor('max_leads')],
    ['Tags', d.tags, usageLimitFor('max_tags')],
    // GET /api/v1/me/usage now reports the CALENDAR-MONTH entries count, the window the
    // allowance is named for, so the one paid limit that had no figure beside it does.
    ['Entries this month', d.entries_this_month, usageLimitFor('max_entries_per_month')]
  ];
  var h = '<div class="stats">';
  var over = [];
  var atLimit = [];
  for (var i = 0; i < rows.length; i++) {
    var used = rows[i][1];
    var n = (rows[i][2] === undefined || rows[i][2] === null) ? null : Number(rows[i][2]);
    var label = esc(rows[i][0]) + ' \u2014 of ' + esc(usageLimitLabel(rows[i][2]));
    var numUsed = Number(used);
    if (n !== null && isFinite(n) && n > 0 && isFinite(numUsed) && numUsed > n) {
      label += ' \u26a0 over your plan limit';
      over.push(rows[i][0].toLowerCase());
    } else if (n !== null && isFinite(n) && n > 0 && isFinite(numUsed) && numUsed >= n) {
      // REACHED the ceiling, not above it. The server refuses the NEXT create with 402
      // "<resource> limit reached", so a panel that only warns when used > n is silent at
      // exactly the moment the customer needs to know. Worded with the refusal's own facts.
      label += ' \u2014 at your plan limit';
      atLimit.push(rows[i][0].toLowerCase());
    }
    h += '<div class="stat"><div class="v">' + esc(dashNum(used)) + '</div><div class="l">' + label + '</div></div>';
  }
  h += '</div>';
  if (over.length) {
    h += '<p style="color:#b45309;font-size:13px;margin:12px 0 0">This workspace is above its plan\'s '
      + esc(over.join(' and ')) + ' allowance. Nothing already here is removed \u2014 the count is live. '
      + 'The way up is in Plan &amp; billing at the bottom of this page.</p>';
  } else if (atLimit.length) {
    h += '<p style="color:#b45309;font-size:13px;margin:12px 0 0">This workspace has used its whole '
      + esc(atLimit.join(' and ')) + ' allowance, so the next one is refused until the plan changes. '
      + 'Nothing already here is removed. The way up is in Plan &amp; billing at the bottom of this page.</p>';
  }
  el.innerHTML = h;
}
// ---- Loyalty programme -----------------------------------------------------------------------
// The three loyalty reads (plan status, the programme list, the plan catalogue) had no caller on any
// customer page. This card makes them visible to the workspace that owns them: what plan is active,
// how much points credit is left this month, each programme's points-per-check-in and the
// /loyalty-checkin/<slug> link a printed counter QR encodes, and the plans this workspace can buy.
// Nothing here is computed: every number and sentence is the server's own answer.
// (The LOY state object is declared above the boot block, beside USAGE/PB.)
function loadUsage() {
  fetch(window.location.origin + '/api/v1/me/usage', {
    headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store'
  }).then(function (r) {
    return r.ok ? r.json() : null;
  }).then(function (d) {
    USAGE.data = d;
    renderUsage();
  }).catch(function () {
    USAGE.err = true;
    renderUsage();
  });
}

/* ── inline guide for the card this module owns (kanban t_d45a9d46) ─────────────────────
   The panel's key is the card's own anchor, so /dashboard opens the page-level entry and
   /dashboard#<card> opens that card's. Content lives here, never in the shell: deleting
   this module removes its card, its nav and its guide together. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {"/dashboard": {"title": "Your dashboard", "desc": "The page's own summary: your numbers (campaigns, entries, participants, points issued, rewards given), how much of your monthly allowance you have used, the newest activity, and the first-steps checklist. Each card below this one carries its own guide, and the numbers here are the server's answer, never a drawing.", "actions": ["Read your numbers and your usage for this month", "Follow the first-steps checklist when the account is new", "Open the card a number belongs to for the detail behind it"], "guideHref": "https://app.incentiveswift.com/guide.html#dashboard"}});
