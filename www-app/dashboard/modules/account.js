/* IncentiveSwift customer dashboard — module `account.js` (kanban t_7c38a2cd)
 *
 * Owns: Your account (name, company, username, password, email change, sign-out everywhere), profile picture, Download my data (JSON + CSV), Close my account
 *
 * API calls made here: GET /api/v1/auth/me, PATCH /api/v1/auth/profile, POST /api/v1/auth/password, POST /api/v1/auth/email-change, POST /api/v1/auth/close-account, POST /api/v1/auth/logout-all, GET /api/v1/auth/avatar, POST|DELETE /api/v1/auth/avatar, GET /api/v1/account/export, GET /api/v1/analytics/export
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
  mount = document.getElementById('mount-your-data');
  if (mount) {
    html = "  \u003cdiv class=\"card\" id=\"your-data-card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">Your data\u003c/h2>\n    \u003c!-- GET /api/v1/analytics/export (types campaigns|contacts|entries|wins, src/handlers/analytics_handler.rs)\n         shipped with NO screen in the customer console: the only reader was the operator's. A customer\n         asked for their own records had to ask us. Buttons below drive that same route with the\n         tenant's own session, so there is one export path, not two. -->\n    \u003cp style=\"font-size:13px;color:#64748b;margin:0 0 10px\">Download a spreadsheet of your own records. These are your rows only \u2014 nothing from any other workspace.\u003c/p>\n    \u003cdiv style=\"display:flex;gap:8px;flex-wrap:wrap\">\n      \u003cbutton class=\"btn\" id=\"dl-contacts\" onclick=\"downloadMyCsv('contacts', this)\">Contacts (CSV)\u003c/button>\n      \u003cbutton class=\"btn\" id=\"dl-campaigns\" onclick=\"downloadMyCsv('campaigns', this)\">Campaigns (CSV)\u003c/button>\n      \u003cbutton class=\"btn\" id=\"dl-entries\" onclick=\"downloadMyCsv('entries', this)\">Loyalty entries (CSV)\u003c/button>\n      \u003c!-- The tile above counts \"Rewards given\"; until 2026-11-09 there was no file behind it.\n           Prizes won lists each award with its redemption code and whether it was collected, so a\n           business can hand prizes out without reading the console screen by screen. -->\n      \u003cbutton class=\"btn\" id=\"dl-wins\" onclick=\"downloadMyCsv('wins', this)\">Prizes won (CSV)\u003c/button>\n    \u003c/div>\n    \u003cdiv id=\"your-data-msg\" role=\"status\" style=\"font-size:13px;margin-top:8px\">\u003c/div>\n  \u003c/div>\n\n";
    mount.innerHTML = html;
  }
  mount = document.getElementById('mount-account');
  if (mount) {
    html = "  \u003cdiv class=\"card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">Your account\u003c/h2>\n    \u003c!-- kanban t_4fcbe895 \u2014 this panel used to be `JSON.stringify(user)` (a raw dump of whatever the\n         sign-in page had cached). It is now the account's real row, read from /api/v1/auth/me, with\n         the REAL plan name and the inline editor for name, company, username and password. -->\n    \u003cdiv id=\"account\" style=\"color:#64748b;font-size:14px\">Loading your account\u2026\u003c/div>\n  \u003c/div>\n  \u003cdiv class=\"card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">Profile picture\u003c/h2>\n    \u003c!-- The account's own face, on the customer's OWN dashboard. The other five apps let a tenant set\n         their picture from their dashboard; here the upload lived only on the Profile screen inside\n         the admin console, so a customer had to leave their dashboard to change it. This drives the\n         SAME two endpoints that screen drives - POST|DELETE /api/v1/auth/avatar - so there is one\n         store (`user_avatars`) and one writer, never two. -->\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 14px\">The picture that appears beside your name on this dashboard and in the console. PNG, JPEG, GIF or WebP, up to 2&nbsp;MB. Leave it unset and your initial is shown instead.\u003c/p>\n    \u003cdiv id=\"pp-msg\" style=\"font-size:13px;margin:0 0 10px;color:#64748b\">\u003c/div>\n    \u003cdiv style=\"display:flex;gap:18px;flex-wrap:wrap;align-items:flex-start\">\n      \u003cdiv style=\"min-width:200px\">\n        \u003cdiv style=\"font-size:12px;color:#64748b;margin-bottom:6px\">Current picture\u003c/div>\n        \u003cimg id=\"pp-prev\" alt=\"Your current profile picture\" style=\"width:56px;height:56px;border-radius:50%;object-fit:cover;display:none;border:1px solid #e2e8f0;background:#fff\">\n        \u003cspan id=\"pp-ph\" class=\"uav-ph\" style=\"width:56px;height:56px;font-size:22px\">?\u003c/span>\n        \u003c!-- The visible \"Current picture\" text above is a heading, not a label, so the file control\n             had no accessible name (measured 2026-10-22 in this page's accessibility census). -->\n        \u003cinput id=\"pp-file\" type=\"file\" aria-label=\"Profile picture file\" accept=\"image/png,image/jpeg,image/gif,image/webp\" onchange=\"ppUpload()\" style=\"font-size:13px;display:block;margin-top:12px\">\n      \u003c/div>\n    \u003c/div>\n    \u003cdiv style=\"display:flex;gap:8px;margin-top:14px;flex-wrap:wrap\">\n      \u003cbutton class=\"btn\" id=\"pp-up\" onclick=\"ppUpload()\">Upload picture\u003c/button>\n      \u003cbutton class=\"btn\" id=\"pp-rm\" style=\"background:#64748b;display:none\" onclick=\"ppRemove()\">Remove picture\u003c/button>\n    \u003c/div>\n  \u003c/div>\n";
    mount.innerHTML = html;
  }
})();

function paintAccount(u) {
  // This module paints the header first and seeds state the plan and loyalty cards own. Each write
  // is looked up before it is made, so account.js stands alone when those modules are absent; when
  // they are present the writes, values and order are exactly the monolith's.
  if (typeof PB !== 'undefined') PB.plan = u.plan || null;
  // The loyalty card's Subscribe button needs the workspace's own address; read it from the row.
  if (typeof LOY !== 'undefined') LOY.email = u.email || LOY.email;
  // `plan_assigned` is the SERVER's own distinction (fleet rule, same pair FunnelSwift / ADASwift /
  // missedcall / WorkflowSwift publish): false means this workspace holds no plan tier at all, so it
  // must never be told it is on a tier called "Free". `plan_effective_name` names the tier the app's
  // own gates actually bound it with, so the screens can say what happens instead of inventing a level.
  if (typeof PB !== 'undefined') {
    PB.assigned = (u.plan_assigned !== false);
    PB.effectiveName = u.plan_effective_name || '';
    if (PB.plans && typeof pbRender === 'function') pbRender();
  }
  // The usage card shows a count beside the plan's allowance, so it repaints once the plan is read.
  if (typeof USAGE !== 'undefined' && USAGE.data && typeof renderUsage === 'function') renderUsage();
  var nm = u.name || u.email || 'Your account';
  // No invention: if the plan was not read, name none (the badge renders empty, not 'Free'); a
  // workspace with NO plan says exactly that rather than borrowing the name of a tier it is not on.
  var plan = (u.plan_assigned === false) ? 'No plan chosen yet'
    : (u.plan_name || (u.plan && u.plan.name) || '');
  var nameEl = document.getElementById('userName');
  var planEl = document.getElementById('userPlan');
  var av = document.getElementById('uav');
  var ph = document.getElementById('uavph');
  if (nameEl) nameEl.textContent = nm;
  if (planEl) planEl.textContent = plan;
  if (u.avatar_url) { av.src = u.avatar_url; av.style.display = 'block'; ph.style.display = 'none'; }
  else {
    av.style.display = 'none';
    ph.style.display = 'flex';
    ph.textContent = (String(nm) + '?').charAt(0).toUpperCase();
  }
  // The Profile picture card shows the same face; paint it from this one answer.
  ppSet(u.avatar_url || '', (String(nm) + '?').charAt(0).toUpperCase());
  var rows = [
    ['Name', u.name || '—'],
    ['Email', u.email || '—'],
    ['Company', u.company || '—'],
    ['Plan', '<span class="badge">' + esc(plan || '\u2014') + '</span>']
  ];
  var h = '';
  for (var i = 0; i < rows.length; i++) {
    h += '<div class="row"><span class="k">' + rows[i][0] + '</span><span class="v">' + (i === 3 ? rows[i][1] : esc(rows[i][1])) + '</span></div>';
  }
  h += '<div style="margin-top:16px;padding-top:14px;border-top:1px solid #e2e8f0">'
     + '<div style="font-size:13px;font-weight:600;color:#334155;margin:0 0 6px">Your details</div>'
     + '<div id="acctMsg" style="font-size:12.5px;color:#64748b;margin:0 0 8px"></div>'
     + '<label for="acctName" style="display:block;font-size:12px;color:#64748b;margin:0 0 3px">Name</label>'
     + '<input id="acctName" maxlength="120" style="width:100%;max-width:380px;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font-size:14px;box-sizing:border-box">'
     + '<label for="acctCompany" style="display:block;font-size:12px;color:#64748b;margin:10px 0 3px">Company</label>'
     + '<input id="acctCompany" maxlength="255" style="width:100%;max-width:380px;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font-size:14px;box-sizing:border-box">'
     + '<label for="acctUsername" style="display:block;font-size:12px;color:#64748b;margin:10px 0 3px">Username</label>'
     + '<input id="acctUsername" maxlength="100" style="width:100%;max-width:380px;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font-size:14px;box-sizing:border-box">'
     + '<div style="margin-top:12px"><button class="btn btn-sm" onclick="acctSave()">Save details</button></div>'
     + '</div>'
     + '<div style="margin-top:16px;padding-top:14px;border-top:1px solid #e2e8f0">'
     + '<div style="font-size:13px;font-weight:600;color:#334155;margin:0 0 6px">Password</div>'
     + '<div id="pwMsg" style="font-size:12.5px;color:#64748b;margin:0 0 8px"></div>'
     + '<label for="pwCur" style="display:block;font-size:12px;color:#64748b;margin:0 0 3px">Current password</label>'
     + '<input id="pwCur" type="password" autocomplete="current-password" style="width:100%;max-width:380px;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font-size:14px;box-sizing:border-box">'
     + '<label for="pwNew" style="display:block;font-size:12px;color:#64748b;margin:10px 0 3px">New password (at least 8 characters)</label>'
     + '<input id="pwNew" type="password" autocomplete="new-password" style="width:100%;max-width:380px;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font-size:14px;box-sizing:border-box">'
     + '<label for="pwConfirm" style="display:block;font-size:12px;color:#64748b;margin:10px 0 3px">Confirm new password</label>'
     + '<input id="pwConfirm" type="password" autocomplete="new-password" style="width:100%;max-width:380px;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font-size:14px;box-sizing:border-box">'
     + '<div style="margin-top:12px"><button class="btn btn-sm" onclick="pwSave()">Change password</button>'
     + ' <a href="/admin/#profile" style="font-size:12.5px;color:#2563eb;text-decoration:none;margin-left:10px">Open the console</a></div>'
     + '</div>'
     // ── SIGN-IN EMAIL (kanban t_6b2702e3) ───────────────────────────────────────────────────────
     // The address above used to be read-only here. Moving it is a TWO-ARM flow on purpose: this form
     // only ASKS (POST /api/v1/auth/email-change), which writes a pending row and mails a link to the
     // NEW address; nothing moves until the person who controls that mailbox opens the link. That is
     // what stops a typo from locking a customer out of their own account.
     + '<div style="margin-top:16px;padding-top:14px;border-top:1px solid #e2e8f0">'
     + '<div style="font-size:13px;font-weight:600;color:#334155;margin:0 0 6px">Sign-in email</div>'
     + '<div style="font-size:12.5px;color:#64748b;margin:0 0 8px;line-height:1.5">Your sign-in address is '
     + '<strong id="ecCurrent" style="color:#334155">—</strong>. To move it, enter the new address and we will email a '
     + 'confirmation link to it. Your current address keeps working until you open that link.</div>'
     + '<div id="ecMsg" role="status" aria-live="polite" style="font-size:12.5px;color:#64748b;margin:0 0 8px"></div>'
     + '<label for="ecNew" style="display:block;font-size:12px;color:#64748b;margin:0 0 3px">New email address</label>'
     + '<input id="ecNew" type="email" maxlength="254" autocomplete="email" placeholder="you@yourcompany.com" style="width:100%;max-width:380px;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font-size:14px;box-sizing:border-box">'
     + '<div style="margin-top:12px"><button class="btn btn-sm" id="ecSendBtn" onclick="ecSend()">Send confirmation link</button></div>'
     + '</div>'
     // ── SIGN-IN SECURITY: end the OTHER devices (2026-11-01) ────────────────────────────────────
     // The backend verb shipped (POST /api/v1/auth/logout-all) and nothing on any screen could reach
     // it, so a customer whose old phone was still signed in had exactly one remedy: change the
     // password they already knew. This is the control. Deliberate TWO STEP: arming the button only
     // reveals the confirm row, because the action signs out every other device and a single
     // misclick would look like the app had randomly logged people out.
     + '<div style="margin-top:16px;padding-top:14px;border-top:1px solid #e2e8f0" id="loCard">'
     + '<div style="font-size:13px;font-weight:600;color:#334155;margin:0 0 6px">Signed-in devices</div>'
     + '<div style="font-size:12.5px;color:#64748b;margin:0 0 8px;line-height:1.5">'
     + 'If a phone, tablet or old computer is still signed in to this account, this ends it. '
     + 'This browser stays signed in; every other device has to sign in again.</div>'
     + '<div id="loMsg" role="status" aria-live="polite" style="font-size:12.5px;color:#64748b;margin:0 0 8px"></div>'
     + '<div id="loArmRow"><button class="btn btn-sm" id="loArmBtn" onclick="loArm()">Sign out of every other device</button></div>'
     + '<div id="loConfirmRow" style="display:none;padding:10px;border:1px solid #fca5a5;border-radius:8px;background:#fef2f2;max-width:420px">'
     + '<div style="font-size:12.5px;color:#991b1b;margin:0 0 8px;line-height:1.5">End every other session on this account? '
     + 'Anyone signed in on another device will have to sign in again.</div>'
     + '<button class="btn btn-sm" id="loDoBtn" onclick="loDo()">Yes, sign the other devices out</button>'
     + ' <button class="btn btn-sm" id="loCancelBtn" onclick="loCancel()" style="background:#fff;color:#334155;border:1px solid #cbd5e1">Cancel</button>'
     + '</div>'
     + '</div>'
     // ── DOWNLOAD YOUR DATA (2026-11-16) ────────────────────────────────────────────────────
     // GET /api/v1/account/export answers a DOCUMENT (a JSON file the browser saves), and until now
     // only the operator console had a press that reached it — so a business leaving had no way to
     // take its own records from the console it signs in to. The server takes the workspace from the
     // session, so the file can only ever be this account's own copy; nothing is written.
     + '<div style="margin-top:16px;padding-top:14px;border-top:1px solid #e2e8f0" id="dlCard">'
     + '<div style="font-size:13px;font-weight:600;color:#334155;margin:0 0 6px">Download your data</div>'
     + '<div style="font-size:12.5px;color:#64748b;margin:0 0 8px;line-height:1.5">'
     + 'One file with everything this workspace holds \u2014 your loyalty programme, campaigns, members, '
     + 'the points they earned and spent, tags, offers, reviews, support tickets and settings \u2014 saved '
     + 'to your computer as JSON. It is built when you press the button, and it is only ever your own data.</div>'
     + '<div id="dlMsg" role="status" aria-live="polite" style="font-size:12.5px;color:#64748b;margin:0 0 8px"></div>'
     + '<div><button class="btn btn-sm" id="dlBtn" onclick="dlData()">Download my data</button></div>'
     + '</div>'
     // ── CLOSING THE ACCOUNT (2026-11-11) ────────────────────────────────────────────────────────
     // Every other card here changes something; this one ends the relationship, so it is a THREE
     // step control: arm, then type CLOSE and the password, then the server decides. The wording is
     // deliberately exact about what does NOT disappear: the workspace, its campaigns and its
     // loyalty ledger stay put (that is a business's records and its invoices), only the way IN to
     // them closes.
     + '<div style="margin-top:16px;padding-top:14px;border-top:1px solid #e2e8f0" id="caCard">'
     + '<div style="font-size:13px;font-weight:600;color:#334155;margin:0 0 6px">Close this account</div>'
     + '<div style="font-size:12.5px;color:#64748b;margin:0 0 8px;line-height:1.5">'
     + 'Closing stops you signing in and signs out every device. Your workspace, campaigns and loyalty '
     + 'records stay where they are, so your history and invoices are kept \u2014 ask support if you want '
     + 'the account reopened.</div>'
     + '<div id="caMsg" role="status" aria-live="polite" style="font-size:12.5px;color:#64748b;margin:0 0 8px"></div>'
     + '<div id="caArmRow"><button class="btn btn-sm" id="caArmBtn" onclick="caArm()" style="background:#fff;color:#b91c1c;border:1px solid #fca5a5">Close my account</button></div>'
     + '<div id="caConfirmRow" style="display:none;padding:10px;border:1px solid #fca5a5;border-radius:8px;background:#fef2f2;max-width:420px">'
     + '<div style="font-size:12.5px;color:#991b1b;margin:0 0 8px;line-height:1.5">This cannot be undone from this screen. '
     + 'Type <strong>CLOSE</strong> and your password to confirm.</div>'
     + '<label for="caWord" style="display:block;font-size:12px;color:#64748b;margin:0 0 3px">Type CLOSE</label>'
     + '<input id="caWord" autocomplete="off" style="width:100%;max-width:360px;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font-size:14px;box-sizing:border-box">'
     + '<label for="caPw" style="display:block;font-size:12px;color:#64748b;margin:10px 0 3px">Your password</label>'
     + '<input id="caPw" type="password" autocomplete="current-password" style="width:100%;max-width:360px;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font-size:14px;box-sizing:border-box">'
     + '<div style="margin-top:12px"><button class="btn btn-sm" id="caDoBtn" onclick="caDo()" style="background:#b91c1c;color:#fff">Close my account permanently</button>'
     + ' <button class="btn btn-sm" id="caCancelBtn" onclick="caCancel()" style="background:#fff;color:#334155;border:1px solid #cbd5e1">Cancel</button></div>'
     + '</div>'
     + '</div>';
  document.getElementById('account').innerHTML = h;
  acctFill(u);
  // The sign-in-email block quotes the address the SERVER holds (this row), so the customer always
  // sees which address a confirmation link would MOVE, not just the one they are typing.
  var ecCur = document.getElementById('ecCurrent');
  if (ecCur) ecCur.textContent = u.email || '—';
}

// ── INLINE PROFILE EDITOR ────────────────────────────────────────────────────────────────────────
// The dashboard used to hand the customer a LINK into the admin console to change their own name,
// company or password. These two forms drive the same two routes that console drives
// (PUT /auth/profile, PUT /auth/password) from the page the customer is already on.
// ── CLOSING THE ACCOUNT (2026-11-11) ──────────────────────────────────────────────────────────────
// POST /api/v1/auth/close-account. The server re-verifies the password and bumps the account's
// session counter, so the token in this tab dies with every other one — there is deliberately no
// "you are still signed in" path here: the page sends the person to the sign-in screen and says
// what happened first, so the redirect cannot look like a random logout.
var CA_BUSY = false;
function caArm() {
  var a = document.getElementById('caArmRow'), c = document.getElementById('caConfirmRow');
  acctNote('caMsg', '', 'i');
  if (a) a.style.display = 'none';
  if (c) c.style.display = 'block';
}
function caCancel() {
  var a = document.getElementById('caArmRow'), c = document.getElementById('caConfirmRow');
  if (c) c.style.display = 'none';
  if (a) a.style.display = 'block';
  acctNote('caMsg', '', 'i');
}
function caDo() {
  if (CA_BUSY) return;
  var btn = document.getElementById('caDoBtn');
  var word = (document.getElementById('caWord') || {}).value || '';
  var pw = (document.getElementById('caPw') || {}).value || '';
  if (word.trim().toUpperCase() !== 'CLOSE') {
    acctNote('caMsg', 'Type CLOSE in the box to confirm.', 'e');
    return;
  }
  if (!pw) {
    acctNote('caMsg', 'Enter your password.', 'e');
    return;
  }
  CA_BUSY = true;
  if (btn) btn.disabled = true;
  acctNote('caMsg', 'Closing the account…', 'i');
  __rawFetch(window.location.origin + '/api/v1/auth/close-account', {
    method: 'POST',
    headers: Object.assign({ 'Content-Type': 'application/json' }, ebAuth()),
    body: JSON.stringify({ password: pw, confirm: word.trim().toUpperCase() })
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = {}; try { d = JSON.parse(t); } catch (e) {}
      if (!r.ok) throw new Error(d.message || d.error || ('HTTP ' + r.status));
      return d;
    });
  }).then(function (d) {
    if (!d || d.status !== 'account_closed') {
      throw new Error('The server did not confirm the closure.');
    }
    acctNote('caMsg', 'Your account is closed. Taking you to the sign-in page…', 's');
    try { sessionStorage.removeItem(TOKEN_KEY); } catch (e) {}
    try { localStorage.removeItem(STORE_KEY); } catch (e) {}
    setTimeout(function () { window.location.replace('/login.html'); }, 1200);
  }).catch(function (e) {
    CA_BUSY = false;
    if (btn) btn.disabled = false;
    acctNote('caMsg', e && e.message ? e.message : 'Could not close the account.', 'e');
  });
}

var ACCT_FILLED = false;
function acctSet(id, v) { var el = document.getElementById(id); if (el) el.value = (v == null ? '' : String(v)); }
function acctNote(id, t, kind) {
  var el = document.getElementById(id); if (!el) return;
  el.textContent = t;
  el.style.color = kind === 'e' ? '#b91c1c' : (kind === 'ok' ? '#15803d' : '#64748b');
}
function acctFill(u) {
  if (ACCT_FILLED || !u) return;
  acctSet('acctName', u.name); acctSet('acctCompany', u.company); acctSet('acctUsername', u.username);
  ACCT_FILLED = true;
}
function acctSave() {
  var name = (document.getElementById('acctName').value || '').trim();
  var company = (document.getElementById('acctCompany').value || '').trim();
  var username = (document.getElementById('acctUsername').value || '').trim();
  if (!name) { acctNote('acctMsg', 'Your name cannot be blank.', 'e'); return; }
  acctNote('acctMsg', 'Saving…', 'i');
  fetch(window.location.origin + '/api/v1/auth/profile', {
    method: 'PUT',
    headers: Object.assign({ 'Content-Type': 'application/json' }, ebAuth()),
    body: JSON.stringify({ name: name, company: company, username: username })
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = {}; try { d = JSON.parse(t); } catch (e) {}
      if (!r.ok) throw new Error(d.message || d.error || ('HTTP ' + r.status));
      // The PUT answers {status, user}; re-read the account instead of trusting the write's echo,
      // so the header, the rows and the form all repaint from what the SERVER now holds.
      ACCT_FILLED = false;
      fetch(window.location.origin + '/api/v1/auth/me', {
        headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store'
      }).then(function (rr) { return rr.ok ? rr.json() : null; }).then(function (me) {
        var u2 = me && me.user;
        if (u2) {
          user = u2;
          try { sessionStorage.setItem(USER_KEY, JSON.stringify(u2)); } catch (e) {}
          paintAccount(u2);
        }
        acctNote('acctMsg', 'Saved.', 'ok');
      }).catch(function () { acctNote('acctMsg', 'Saved.', 'ok'); });
    });
  }).catch(function (e) { acctNote('acctMsg', e.message || 'Could not save your details', 'e'); });
}
function pwSave() {
  var cur = document.getElementById('pwCur').value || '';
  var nw = document.getElementById('pwNew').value || '';
  var cf = document.getElementById('pwConfirm').value || '';
  if (nw !== cf) { acctNote('pwMsg', 'The new passwords do not match.', 'e'); return; }
  if (nw.length < 8) { acctNote('pwMsg', 'New password must be at least 8 characters.', 'e'); return; }
  acctNote('pwMsg', 'Saving…', 'i');
  // __rawFetch, not fetch: this page installs a wrapper that signs the user OUT on ANY 401 that
  // carried a bearer — and a mistyped current password answers 401 by contract. Going through the
  // wrapper would turn a typo into a sign-out and lose what they typed; the raw call lets the
  // server's own sentence ("Current password is incorrect") sit beside the field.
  __rawFetch(window.location.origin + '/api/v1/auth/password', {
    method: 'PUT',
    headers: Object.assign({ 'Content-Type': 'application/json' }, ebAuth()),
    body: JSON.stringify({ current_password: cur, new_password: nw })
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = {}; try { d = JSON.parse(t); } catch (e) {}
      if (!r.ok) throw new Error(d.message || d.error || ('HTTP ' + r.status));
      document.getElementById('pwCur').value = '';
      document.getElementById('pwNew').value = '';
      document.getElementById('pwConfirm').value = '';
      // The server bumps `accounts.session_epoch`, so the bearer this tab was holding is refused
      // from the next request on — measured live 2026-11-16: PUT /api/v1/auth/password answers 200
      // with a FRESH `token`, the old bearer 401s, the new one 200s. Ignoring that token left the
      // customer on a dead session: "Password updated." on screen while every panel behind it
      // answered 401 and the page's own wrapper signed them out — the exact trap the server-side
      // re-mint was written to close. Adopt it the same way loDo() adopts the logout-all token, and
      // only show the success sentence once /auth/me has answered with the new bearer, so "still
      // signed in" is measured rather than hoped.
      if (!d.token) {
        acctNote('pwMsg', 'Password updated. This tab\'s session ended — sign in again with the new password.', 'ok');
        return;
      }
      token = d.token;
      try { sessionStorage.setItem(TOKEN_KEY, d.token); } catch (e) {}
      try { localStorage.setItem(STORE_KEY, d.token); } catch (e) {}
      return __rawFetch(window.location.origin + '/api/v1/auth/me', {
        headers: { 'Authorization': 'Bearer ' + d.token }, cache: 'no-store'
      }).then(function (rr) {
        if (!rr.ok) {
          acctNote('pwMsg', 'Password updated, but this tab could not confirm its new session. Reload the page and sign in again.', 'e');
          return;
        }
        acctNote('pwMsg', 'Password updated. Every other device is signed out; this one stays signed in.', 'ok');
      });
    });
  }).catch(function (e) { acctNote('pwMsg', e.message || 'Could not change the password', 'e'); });
}

// ── SIGN-IN SECURITY: end the OTHER devices (2026-11-01) ────────────────────────────────────────
// POST /api/v1/auth/logout-all moves the same `accounts.sessions_valid_from` line a password change
// moves, so every JWT minted before it is refused at its next request. It also re-mints THIS tab's
// token, because the caller's own old bearer is dead too — a 200 that silently signed the person out
// of the tab they were looking at would be a trap. So the fresh token is adopted into both stores
// before anything else, and the result is confirmed by re-reading /auth/me with that new token
// rather than by trusting the write's echo.
// ── DOWNLOAD YOUR DATA (2026-11-16) ─────────────────────────────────────────────────────────────
// The route answers a FILE, not a value this page renders, so it is fetched directly instead of
// through the JSON helper. The filename comes from the server's Content-Disposition when it sends
// one; every refusal is printed in the card rather than swallowed.
function dlData() {
  var btn = document.getElementById('dlBtn');
  var msg = document.getElementById('dlMsg');
  function say(t, ok) { msg.textContent = t; msg.style.color = ok ? '#047857' : '#b91c1c'; }
  var refusal = function (body, status) {
    var m = 'Could not build your copy (error ' + status + ').';
    try { var d = JSON.parse(body); m = d.message || d.error || m; } catch (e) { /* not JSON */ }
    return m;
  };
  say('', true);
  btn.disabled = true;
  btn.textContent = 'Building your file…';
  fetch('/api/v1/account/export', { headers: token ? { 'Authorization': 'Bearer ' + token } : {}, cache: 'no-store' })
    .then(function (r) {
      if (!r.ok) return r.text().then(function (t) { throw new Error(refusal(t, r.status)); });
      var name = 'incentiveswift-account-' + new Date().toISOString().slice(0, 10) + '.json';
      var cd = r.headers.get('content-disposition') || '';
      var m = /filename="?([^";]+)"?/i.exec(cd);
      if (m && m[1]) name = m[1];
      return r.blob().then(function (bl) {
        var a = document.createElement('a');
        a.href = URL.createObjectURL(bl);
        a.download = name;
        document.body.appendChild(a);
        a.click();
        setTimeout(function () { try { URL.revokeObjectURL(a.href); } catch (e) { /* revoked */ } a.remove(); }, 1500);
        say('Your copy has been downloaded.', true);
      });
    })
    .catch(function (e) { say((e && e.message) || 'Could not build your copy', false); })
    .then(function () { btn.disabled = false; btn.textContent = 'Download my data'; });
}

function loArm() {
  var a = document.getElementById('loArmRow'), c = document.getElementById('loConfirmRow');
  acctNote('loMsg', '', 'i');
  if (a) a.style.display = 'none';
  if (c) c.style.display = 'block';
}
function loCancel() {
  var a = document.getElementById('loArmRow'), c = document.getElementById('loConfirmRow');
  if (c) c.style.display = 'none';
  if (a) a.style.display = 'block';
}
function loDo() {
  var btn = document.getElementById('loDoBtn');
  if (btn) btn.disabled = true;
  acctNote('loMsg', 'Signing the other devices out…', 'i');
  __rawFetch(window.location.origin + '/api/v1/auth/logout-all', {
    method: 'POST',
    headers: Object.assign({ 'Content-Type': 'application/json' }, ebAuth()),
    body: '{}'
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = {}; try { d = JSON.parse(t); } catch (e) {}
      if (!r.ok) throw new Error(d.message || d.error || ('HTTP ' + r.status));
      return d;
    });
  }).then(function (d) {
    if (!d || !d.token) throw new Error('The server did not return a session for this device.');
    token = d.token;
    try { sessionStorage.setItem(TOKEN_KEY, d.token); } catch (e) {}
    try { localStorage.setItem(STORE_KEY, d.token); } catch (e) {}
    loCancel();
    // Non-vacuous: the new bearer is exercised before the success sentence is shown, so "stays
    // signed in" is a fact about this tab and not a hope.
    return __rawFetch(window.location.origin + '/api/v1/auth/me', {
      headers: { 'Authorization': 'Bearer ' + d.token }, cache: 'no-store'
    }).then(function (rr) {
      if (!rr.ok) throw new Error('The other devices are signed out, but this tab could not confirm its new session. Reload the page.');
      acctNote('loMsg', d.message || 'Every other device has been signed out. This one stays signed in.', 'ok');
    });
  }).catch(function (e) {
    loCancel();
    acctNote('loMsg', e.message || 'Could not sign the other devices out', 'e');
  }).then(function () {
    var b = document.getElementById('loDoBtn');
    if (b) b.disabled = false;
  });
}

// Ask for a change of sign-in address (kanban t_6b2702e3). Posts the NEW address; the API writes a
// pending row and mails a confirmation link TO IT, and `accounts.email` does not move until that link
// is opened. A refusal (not an address, already your address, address taken, mail could not be sent)
// lands beside the field instead of signing the customer out, so this uses __rawFetch for the same
// reason pwSave does. A reserved test address answers `delivered:false` — the server withheld the
// send — and the sentence it returns says so plainly.
function ecSend() {
  var inp = document.getElementById('ecNew');
  var v = ((inp || {}).value || '').trim();
  var btn = document.getElementById('ecSendBtn');
  if (!v) { acctNote('ecMsg', 'Enter the new email address.', 'e'); return; }
  if (v.indexOf('@') < 1 || v.indexOf('.') < 0) { acctNote('ecMsg', 'That does not look like an email address.', 'e'); return; }
  acctNote('ecMsg', 'Sending…', 'i');
  if (btn) btn.disabled = true;
  __rawFetch(window.location.origin + '/api/v1/auth/email-change', {
    method: 'POST',
    headers: Object.assign({ 'Content-Type': 'application/json' }, ebAuth()),
    body: JSON.stringify({ new_email: v })
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = {}; try { d = JSON.parse(t); } catch (e) {}
      if (!r.ok) throw new Error(d.message || d.error || ('HTTP ' + r.status));
      return d;
    });
  }).then(function (d) {
    if (inp) inp.value = '';
    if (d && d.delivered === false) {
      acctNote('ecMsg', d.message || 'That address cannot receive mail, so nothing was sent.', 'e');
      return;
    }
    acctNote('ecMsg', (d && d.message) || 'Check the new address for the confirmation link.', 'ok');
  }).catch(function (e) {
    acctNote('ecMsg', e.message || 'Could not start the change.', 'e');
  }).then(function () { if (btn) btn.disabled = false; });
}


function fetchAccount() {
  fetch(window.location.origin + '/api/v1/auth/me', {
    headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store'
  }).then(function (r) {
    if (!r.ok) throw new Error('HTTP ' + r.status);
    return r.json();
  }).then(function (d) {
    var u = (d && d.user) || null;
    if (!u) return;
    try { sessionStorage.setItem(USER_KEY, JSON.stringify(u)); } catch (e) {}
    paintAccount(u);
  }).catch(function () {
    // The cached paint stays on screen; a failed refresh must not blank the panel.
    var el = document.getElementById('account');
    if (el && el.textContent.indexOf('Loading') === 0) el.textContent = 'Could not load your account right now.';
  });
}

// ---- Your numbers + recent activity ----------------------------------------------------------
// Both cards are fed by routes the app already ships (GET /api/v1/dashboard/stats and
// GET /api/v1/dashboard/activity). Every figure and every row is the server's own answer — no
// client-side arithmetic, no placeholder copy. An unreachable endpoint says so instead of showing
// a zero, and an account with no entries reads the empty state in words.
function ppMsg(t, kind) {
  var m = document.getElementById('pp-msg');
  if (!m) return;
  m.style.color = (kind === 'e') ? '#dc2626' : (kind === 's' ? '#16a34a' : '#64748b');
  m.textContent = t;
}
function ppAuth() { return { 'Authorization': 'Bearer ' + token }; }
function ppUrl(u) {
  if (!u) return '';
  return (u.indexOf('http://') === 0 || u.indexOf('https://') === 0) ? u : window.location.origin + u;
}
function initialOf() {
  var u = null;
  try { u = JSON.parse(sessionStorage.getItem(USER_KEY) || 'null'); } catch (e) {}
  var nm = (u && (u.name || u.email)) || '?';
  return (String(nm) + '?').charAt(0).toUpperCase();
}
function ppSet(u, initial) {
  var im = document.getElementById('pp-prev');
  var ph = document.getElementById('pp-ph');
  var rm = document.getElementById('pp-rm');
  if (im) { if (u) { im.src = ppUrl(u); im.style.display = 'block'; } else { im.style.display = 'none'; im.removeAttribute('src'); } }
  if (ph) { ph.style.display = u ? 'none' : 'flex'; if (!u && initial) ph.textContent = initial; }
  if (rm) rm.style.display = u ? '' : 'none';
  // The header badge carries the same picture: repaint it from this one answer, never a second call.
  var av = document.getElementById('uav'), hp = document.getElementById('uavph');
  if (av && hp) {
    if (u) { av.src = ppUrl(u); av.style.display = 'block'; hp.style.display = 'none'; }
    else { av.style.display = 'none'; hp.style.display = 'flex'; if (initial) hp.textContent = initial; }
  }
}
var ppBusy = false;
function ppUpload() {
  // ONE pick = ONE upload, like the other five apps' dashboards (ADASwift / MissedCall upload on the
  // file input's change). The button below stays as an explicit fallback; the guard stops the two
  // entry points from firing two POSTs for the same file.
  if (ppBusy) return;
  var f = document.getElementById('pp-file');
  var file = (f && f.files) ? f.files[0] : null;
  if (!file) { ppMsg('Choose an image first', 'i'); return; }
  if (file.size > 2031616) { ppMsg('That image is too large - 2 MB maximum', 'e'); return; }
  var fd = new FormData(); fd.append('file', file, file.name || 'picture');
  ppBusy = true;
  var upBtn = document.getElementById('pp-up'); if (upBtn) upBtn.disabled = true;
  ppMsg('Uploading\u2026', 'i');
  fetch(window.location.origin + '/api/v1/auth/avatar', { method: 'POST', headers: ppAuth(), body: fd })
    .then(function (r) {
      return r.text().then(function (t) {
        var d = null; try { d = JSON.parse(t); } catch (e) {}
        if (!r.ok) throw new Error((d && (d.message || d.error)) || ('Error ' + r.status));
        return d || {};
      });
    })
    .then(function (d) { ppSet(d.avatar_url || '', initialOf()); if (f) f.value = ''; ppMsg('Picture updated', 's'); })
    .catch(function (e) { ppMsg((e && e.message) || 'Upload failed', 'e'); })
    .then(function () { ppBusy = false; if (upBtn) upBtn.disabled = false; });
}
function ppRemove() {
  if (!confirm('Remove your profile picture?')) return;
  ppMsg('Removing\u2026', 'i');
  fetch(window.location.origin + '/api/v1/auth/avatar', { method: 'DELETE', headers: ppAuth() })
    .then(function (r) {
      return r.text().then(function (t) {
        var d = null; try { d = JSON.parse(t); } catch (e) {}
        if (!r.ok) throw new Error((d && (d.message || d.error)) || ('Error ' + r.status));
        return d || {};
      });
    })
    .then(function () { ppSet('', initialOf()); ppMsg('Picture removed', 's'); })
    .catch(function (e) { ppMsg((e && e.message) || 'Could not remove the picture', 'e'); });
}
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

/* ── inline guide for the card this module owns (kanban t_d45a9d46) ─────────────────────
   The panel's key is the card's own anchor, so /dashboard opens the page-level entry and
   /dashboard#<card> opens that card's. Content lives here, never in the shell: deleting
   this module removes its card, its nav and its guide together. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {"account": {"title": "Your account", "desc": "Your name, company, username and the password you sign in with, plus your profile picture and the exports. Saving writes the account's row and the panel re-reads it. The picture is uploaded on its own and a new upload replaces the old one.", "actions": ["Save your name, company and username", "Change the password you sign in with", "Upload or remove your profile picture", "Download your records as CSV, or the whole workspace as one JSON file"], "guideHref": "https://app.incentiveswift.com/guide.html#your-data-and-account"}});
