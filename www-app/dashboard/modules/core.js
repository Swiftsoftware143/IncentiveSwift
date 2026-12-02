/* IncentiveSwift dashboard — module `core.js` (kanban t_3d428153).
 *
 * Owns: session hand-off, the ONE api token/fetch wrapper, the refused-session guard, toasts, usage and logout.
 *
 * Classic script on purpose: this page's inline onclick= handlers call these functions by global
 * name, so each module is loaded in the original order rather than rewritten as an ES module —
 * same order, same globals, same behaviour, one file per feature. Deleting this file and its one
 * <script> line in index.html removes exactly this feature and nothing else.
 */
var TOKEN_KEY = 'is_token';
var USER_KEY = 'is_user';
var STORE_KEY = 'ws_fs_token';
// The token this page runs on: the app shell's own sessionStorage pair, or the bearer the hand-off
// put in localStorage ('ws_fs_token') when sessionStorage is empty in a fresh tab.
// ── SESSION HAND-OFF (2026-11-06) ─────────────────────────────────────────────────────────────
// The signup page's "choose your password now" box re-mints the session (POST /auth/initial-password
// answers with a fresh token, because that write bumps session_epoch and kills the signup token) and
// hands it over in the URL FRAGMENT. Without this reader the customer chose the password they will
// use and was then asked to type it on the sign-in form. Fragments never reach a server.
(function () {
  var h = window.location.hash || '';
  if (h.indexOf('token=') < 0) return;
  var t = '';
  h.slice(1).split('&').forEach(function (kv) {
    var i = kv.indexOf('=');
    if (i > 0 && kv.slice(0, i) === 'token') t = decodeURIComponent(kv.slice(i + 1));
  });
  if (!t) return;
  try { sessionStorage.setItem(TOKEN_KEY, t); } catch (e) {}
  try { localStorage.setItem(STORE_KEY, t); } catch (e) {}
  try { history.replaceState(null, '', window.location.pathname + window.location.search); } catch (e) {}
})();
var token = sessionStorage.getItem(TOKEN_KEY) || localStorage.getItem(STORE_KEY);
var user = null;
// Plan-ladder state. Declared HERE, above the boot block: `paintAccount()` (called at boot) writes
// `PB.plan`, so a declaration further down the file would throw and abort the boot.
// `term` is the billing term the customer is looking at: 'month' (the default, and the only term this
// app could sell before 2026-10-24) or 'year'.
var PB = { plans: null, plan: null, busy: false, term: 'month', till: null };
// Declared HERE for the same reason as PB: `paintAccount()` (called at boot) repaints the usage
// card, so a `var USAGE` further down the file would throw `Cannot read properties of undefined`
// and abort the boot before the dashboard painted (measured in Chromium, 2026-10-16).
var USAGE = { data: null, err: false };
// Loyalty card state — declared above the boot block for the same reason as USAGE/PB:
// the boot block calls loyLoad(), and paintAccount() fills LOY.email.
var LOY = { status: null, plans: null, programs: null, err: false, email: '', busy: false,
            // The customer's redemptions. `earned === null` means "not read yet" and
            // `earnedErr` means the read failed, so the panel never shows an empty list as
            // if it were an answer.
            earned: null, earnedErr: false, earnedPending: 0, rwBusy: '',
            editing: null, saving: false, newOpen: false, newName: '', newPpc: '',
            // The owner's STATUS LADDER, per programme id (cron 2026-11-11). `null` means "not read
            // yet", so the panel can say so instead of claiming an empty ladder.
            ladder: {}, ladderErr: {}, ladderSaving: false, ladderNotice: {},
            // The REDEMPTION GUARDRAILS the server actually enforces (2026-11-14): the cap on how
            // much of a bill points may pay, and the smallest redemption. `null` means "not read
            // yet", so the block says so instead of painting an invented 0.
            redeem: null, redeemErr: false, redeemSaving: false };
try { user = JSON.parse(sessionStorage.getItem(USER_KEY) || 'null'); } catch (e) { user = null; }

// ── A REFUSED SESSION ENDS THE SESSION (2026-10-16) ──────────────────────────────────────────────
// The server is the only authority on the session: a request that CARRIED a bearer and came back 401
// means the stored session is dead (its 7 days are up, or it was revoked). Before this guard every
// card on this page failed with an "HTTP 401"-shaped message while the dashboard stayed painted and
// NOTHING offered a way back in (measured in real Chromium on app.incentiveswift.com/dashboard/,
// browser-run/is-session-expiry-proof.js). The hand-off is this page's OWN sign-out path — the same
// keys, the same canonical /login — with one query flag so the sign-in page can say why.
var __rawFetch = window.fetch.bind(window);
window.fetch = function (url, opts) {
  var carried = !!(opts && opts.headers && (opts.headers.Authorization || opts.headers.authorization));
  return __rawFetch(url, opts).then(function (r) {
    if (r.status === 401 && carried && String(url).indexOf('/api/') >= 0) doLogout(true);
    return r;
  });
};

if (!token) {
  window.location.href = '/';
} else {
  paintAccount(user || {});
  fetchAccount();
  ebLoad();
  ebRender();
  akLoad();
  mcpLoad();
  pbLoad();
  pbCheckoutReturn();
  loadStats();
  loadActivity();
  loadUsage();
  loyLoad();
  wsLoad();
  loadWsSwitcher();
  inboxLoad();
  dnmLoad();
}

// Paint from the server's row: name, email, company, the REAL plan name and the picture.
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

function doLogout(ended) {
  // kanban t_f5a8e9cb — Sign Out used to clear only the sessionStorage pair, so it signed nobody
  // out: this app's own login writes the 24h bearer to localStorage 'ws_fs_token', and the app
  // shell at '/' re-adopts that key behind GET /api/v1/auth/me, republishes the session and
  // replaces the location with /dashboard — the tenant landed back on their own dashboard, still
  // authenticated, with the bearer still stored. Retire every key this app's OTHER sign-out
  // control retires (integrations.html's TOKEN_KEYS) from BOTH stores, then hand over to the
  // canonical login URL the vhost serves (location = /login -> login.html).
  ['ws_fs_token', 'is_token', 'token', 'access_token'].forEach(function (k) {
    sessionStorage.removeItem(k);
    localStorage.removeItem(k);
  });
  sessionStorage.removeItem(USER_KEY);
  window.location.href = ended ? '/login?expired=1' : '/login';
}
// ---- Email branding ------------------------------------------------------------------------
// The customer half of the tenant_settings document under key "email_branding". The same two
// endpoints the admin console's Settings screen drives: PUT /api/v1/settings {settings:[{key,value}]}
// for the name + colour (validated server-side), and POST|DELETE /api/v1/settings/branding/logo for
// the logo bytes (the only writer of `logo_url`). A save NEVER sends `logo_url`, so it cannot
// un-reference a logo that is still stored.
// ---- Profile picture --------------------------------------------------------------------------
// The account's own face, driven from the customer's dashboard. POST /api/v1/auth/avatar takes the
// image as multipart/form-data (field `file`) or as the raw body, magic-byte sniffed, 2 MB cap;
// DELETE removes it and /auth/me stops advertising a picture. No URL is stored by this page: the
// response's avatar_url repaints both the card and the header, and a reload re-derives it from
// /auth/me (the single writer of the derived URL).

