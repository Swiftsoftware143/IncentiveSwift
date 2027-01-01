/* IncentiveSwift admin console — SHELL ONLY.
 *
 * The shell owns: the Preact/htm runtime, the session (API + stored token), the screen registry and
 * hash router, the nav frame, the theme boot and the toasts / feedback modal. It owns NO screen.
 *
 * Every screen lives in ./modules/<area>.js and registers itself with register(). A feature is
 * therefore one file plus one import line in ./app.js: deleting both removes exactly that feature.
 *
 * The split moved code; it changed no behaviour. Every component body below came out of the old
 * single <script type="module"> verbatim. (They had been declared INSIDE App's body, so each render
 * re-created and remounted every screen; hoisting them to module scope is the one intended change.)
 */
import { h, render } from '../vendor/preact.js';
// Hooks are NOT exported from preact's root module — they live in /hooks. Importing useEffect from
// the root threw "does not provide an export named 'useEffect'", which killed the whole module and
// left the admin dashboard rendering nothing in production.
import { useState, useEffect } from '../vendor/hooks.js';
import htm from '../vendor/htm.js';

export { h, render, useState, useEffect };
export const html = htm.bind(h);

/* kanban t_2ec2fdf9 — the Admin Guide door lives in the SERVED SHELL, not only in JS.
   index.html carries #console-nav-footer > a#admin-guide-link href="/admin-guide.html" as real bytes,
   so publish-admin-consoles.sh's marker guard finds a door instead of a comment ("Inline guide
   content … /admin-guide.html" used to be the only match) and the served admin index proves the
   operator's guide is reachable. This module DETACHES that node at boot — it must never paint on the
   sign-in screen, which has no sidebar — keeps the reference, and adoptGuideFooter() re-appends it
   into the sidebar slot after every render, so exactly ONE link exists and it is the same node the
   page bytes carry. */
const GUIDE_FOOTER_NODE = document.getElementById('console-nav-footer');
if (GUIDE_FOOTER_NODE && GUIDE_FOOTER_NODE.parentNode) GUIDE_FOOTER_NODE.parentNode.removeChild(GUIDE_FOOTER_NODE);

const showUpgradePrompt = (msg) => {
  const div = document.createElement('div');
  div.className = 'upgrade-overlay';
  div.innerHTML = '<div class="upgrade-box"><h2>🚀 Upgrade Required</h2><p>' + (msg || 'This feature requires a higher plan.') + '</p><button class="btn-upgrade" onclick="window._goMyPlan();this.closest(\'.upgrade-overlay\').remove()">See plans</button><button class="btn-upgrade" style="background:#64748b;margin-left:8px" onclick="this.closest(\'.upgrade-overlay\').remove()">Got it</button></div>';
  document.body.appendChild(div);
  div.addEventListener('click', (e) => { if (e.target === div) div.remove(); });
};


// kanban t_e6fbea44 — the CoreSwift support chat module (./modules/support-chat.js) is imported at
// runtime so deleting or breaking that one file removes the bubble and nothing else; the console
// keeps booting. Once it arrives, sync it to the session that is live right now.
let _supportChat = null;
import('./modules/support-chat.js')
  .then(function (m) { _supportChat = m; if (_supportChat) _supportChat.supportChatSync(!!API.token); })
  .catch(function (e) { console.error('[console] support-chat module failed to load', e); });

// ---- the support session's two storage keys, declared ONCE (kanban t_e687199c) -------------------
// `impersonate_token` / `impersonate_company` are what "a support session is open" means to this
// console: the picker writes them (startImpersonation), the banner and the Stop control read them
// (impersonationSession). The list sits above the API because the console's logout has to drop them
// too, and a second copy of the key names is exactly how those two would drift apart.

const IMPERSONATION_KEYS = ['impersonate_token', 'impersonate_company'];


const API = (() => {
  const base = window.location.origin + '/api/v1';
  let token = sessionStorage.getItem('is_token');
  let user = JSON.parse(sessionStorage.getItem('is_user') || 'null');

  const headers = () => ({ 'Content-Type': 'application/json', ...(token ? { 'Authorization': 'Bearer ' + token } : {}) });
  const handle = async (r) => { const d = await r.json(); if (!r.ok) throw new Error(d.error || d.message || 'Request failed'); return d; };
  const login = (e, p) => fetch(base + '/auth/login', { method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({email:e,password:p}) }).then(handle);
  const get = (p) => fetch(base + p, {headers:headers()}).then(handle).catch(e => { console.error(e); throw e; });
  // kanban t_10206d81 — `b` is optional on purpose: a route whose handler takes NO body must not be
  // sent one. A body nobody reads is not free: it puts the request inside the app's body-read
  // deadline's scope for a body no handler ever polls, and the Arm then reads its own "not arrived"
  // bit as a stalled sender. `API.post(p)` with no second argument sends no body at all.
  const post = (p, b) => fetch(base + p, {method:'POST', headers:headers(), ...(b === undefined ? {} : {body:JSON.stringify(b)})}).then(handle);
  const put = (p, b) => fetch(base + p, {method:'PUT', headers:headers(), body:JSON.stringify(b)}).then(handle);
  const del = (p) => fetch(base + p, {method:'DELETE', headers:headers()}).then(handle);
  // kanban B203 — renaming a workspace is `PATCH /workspaces/:id`; the helper had no patch
  // verb, so the only manage route the backend lacked a caller for was a body edit.
  const patch = (p, b) => fetch(base + p, {method:'PATCH', headers:headers(), body:JSON.stringify(b)}).then(handle);
  // A `multipart/form-data` route must NOT be handed a Content-Type: the browser has to set the
  // multipart boundary itself. Same auth header and same error handling as `post`.
  const postForm = (p, fd) => fetch(base + p, {method:'POST', headers: token ? { 'Authorization': 'Bearer ' + token } : {}, body: fd}).then(handle);
  return {
    login, get, post, put, patch, del, postForm,
    get token(){ return token; },
    get user(){ return user; },
    setAuth(t, u){ token = t; user = u; sessionStorage.setItem('is_token', t); sessionStorage.setItem('is_user', JSON.stringify(u)); },
    // kanban t_8a6160c9 — when this console runs on the customer app host (app.incentiveswift.com/admin/,
    // an nginx alias of this same file) it adopts localStorage 'ws_fs_token' — see the block at the end
    // of this file — so signing out has to retire that key as well, or the next load silently re-adopts it.
    //
    // kanban t_e687199c — a logout ends EVERY session this console holds, not just the operator's own.
    // It used to leave the SUPPORT session the impersonate picker opened in sessionStorage
    // (IMPERSONATION_KEYS), measured live in real Chromium on admin.incentiveswift.com: after clicking
    // the real Logout control the 349 B `impersonate_token` was still in storage, GET /api/v1/auth/me
    // with it answered 200 as the impersonated account (role business_user, `impersonating` = the
    // operator), and the banner with its Stop control was back on the next sign-in. The support session
    // is a stateless JWT whose documented way out is the caller dropping the token, so dropping the key
    // here IS ending it — no server call is owed.
    logout(){ token = null; user = null; sessionStorage.removeItem('is_token'); sessionStorage.removeItem('is_user');
              IMPERSONATION_KEYS.forEach(k => { try { sessionStorage.removeItem(k); } catch (e) {} });
              try { localStorage.removeItem('ws_fs_token'); } catch (e) {} }
  };
})();

// ── A REFUSED SESSION ENDS THE SESSION (2026-10-16) ──────────────────────────────────────────────
// The server is the only authority on the session: a request that CARRIED a bearer and came back 401
// means the stored session is dead (its 7 days are up, or it was revoked). Before this guard every
// panel on this console failed with the API's own sentence while the signed-in shell stayed painted
// and NOTHING offered a way back in (measured in real Chromium on admin.incentiveswift.com,
// browser-run/is-session-expiry-proof.js). It is ONE funnel, so it also covers the panels that call
// the API with their own fetch (the credential TEST button, the analytics export, the avatar pair).
// API.logout() retires the operator token AND any open support session, and the App renders its
// LoginView whenever there is no token. A sign-in request carries no bearer, so a wrong password
// still reaches the user as the API's own sentence.

const __rawFetch = window.fetch.bind(window);

window.fetch = function (url, opts) {
  const carried = !!(opts && opts.headers && (opts.headers.Authorization || opts.headers.authorization));
  return __rawFetch(url, opts).then(function (r) {
    if (r.status === 401 && carried && String(url).indexOf('/api/') >= 0) {
      API.logout();
      S.sessionEnded = true; S.error = null;
      renderApp();
    }
    return r;
  });
};


const S = { view: 'dashboard', mode: null, avatarOpen: false, openGroups: {}, loading: false, error: null, sessionEnded: false, views: {}, loadError: null };
// Wrap API to catch 402 upgrade prompts

const _get = API.get, _post = API.post, _put = API.put, _del = API.del;
// The operator console's own role rule, in ONE place and the same list the server applies
// (`security::auth::is_platform_admin` — admin|super_admin). Operator-only READS go through this
// gate and the RAW `_get`, because the wrapped `API.get` below paints the shell's "This screen
// could not load" banner on ANY failed read — measured 2026-11-07 in Chromium on a `company_admin`
// session, where an operator-only badge read put that banner on a customer's own dashboard.

const isOperatorSession = () => {
  const r = String((S.me && S.me.role) || (API.user && API.user.role) || '');
  return r === 'admin' || r === 'super_admin';
};
// A FAILED READ MUST NEVER READ AS AN EMPTY SCREEN (2026-10-29). Thirteen list loaders here catch a
// failed GET with `console.error(e)` only, so an API failure left the operator reading "No plans yet."
// — a statement about their DATA that was really a statement about the REQUEST. The shell prints the
// failure above the view until the screen loads again.
API.get = async (p) => _get(p)
  .then(d => { if (S.loadError) { S.loadError = null; } return d; })
  .catch(e => {
    if (e.message && e.message.includes('Upgrade')) showUpgradePrompt(e.message);
    if (e && e.message && !/session ended/i.test(e.message)) {
      S.loadError = e.message;
      try { renderApp(); } catch (_) { /* first paint: renderApp arrives below */ }
    }
    throw e;
  });
API.post = async (p, b) => _post(p, b).catch(e => { if (e.message && e.message.includes('Upgrade')) showUpgradePrompt(e.message); throw e; });
API.put = async (p, b) => _put(p, b).catch(e => { if (e.message && e.message.includes('Upgrade')) showUpgradePrompt(e.message); throw e; });

const _patch = API.patch;
API.patch = async (p, b) => _patch(p, b).catch(e => { if (e.message && e.message.includes('Upgrade')) showUpgradePrompt(e.message); throw e; });
API.del = async (p) => _del(p).catch(e => { if (e.message && e.message.includes('Upgrade')) showUpgradePrompt(e.message); throw e; });


const viewState = (name, defaults = {}) => { if (!S.views[name]) S.views[name] = Object.assign({}, defaults); return S.views[name]; };
// A count of 1 must not render the plural noun (the class fixed in CoreSwift's usage readout, the
// missedcall tenant dashboard and the ADASwift operator console). A loyalty tier needing exactly one
// point used to read "1 points required".

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

// kanban t_4fcbe895 — a deep link to ONE screen (`/admin/#profile`), so the app dashboard's
// "Profile & password" button lands on the Profile screen instead of the dashboard. Read once at
// boot and kept in step by the sidebar; an unknown name falls back to the dashboard (see `views`).
// kanban cron-2310 — the screens were a ONE-WAY door: nav wrote the hash with replaceState (so no
// history entry was added) and nothing listened for a traversal, so the browser's Back left the whole
// console instead of returning to the previous screen, and following a `#screen` link changed the URL
// without repainting. Push one entry per screen and follow the browser's own Back/Forward; an unknown
// name still falls back to the dashboard (`views[S.view] || Dashboard`).

const viewFromHash = () => { try { return (window.location.hash || '').replace(/^#\/?/, ''); } catch (e) { return ''; } };

const setViewHash = (id) => { try { history.pushState({ view: id }, '', '#' + id); } catch (e) {} };

window.addEventListener('popstate', () => { const v = viewFromHash(); if (!v || v === S.view) return; S.view = v; renderApp(); });

const VIEW_FROM_HASH = viewFromHash();
if (VIEW_FROM_HASH) S.view = VIEW_FROM_HASH;

// ---- LOGIN ----

const LoginView = () => {
  // kanban t_02ef49ca — the login draft lives in the SHARED view object (S.views['login_form']),
  // never a per-render local: the Sign In handler itself calls renderApp() (S.loading / S.error),
  // so the old `let email = '', pw = ''` blanked BOTH fields on every attempt.
  const f = viewState('login_form', { email: '', pw: '' });
  const submit = async (e) => { e.preventDefault(); S.loading = true; S.error = null; renderApp();
    try { const r = await API.login(f.email, f.pw); API.setAuth(r.token, r.user); S.sessionEnded = false; f.email = ''; f.pw = ''; S.view = 'dashboard';
      // The login payload carries only email/id/role, so the sidebar's `S.me` stayed null
      // until the next page load and painted a bare "Account" with an em-dash plan. Read the
      // account once HERE, the same refresh the boot block does, so the name and the REAL
      // tier appear the moment the operator signs in (kanban t_20261026-console-identity).
      try { const d = await API.get('/auth/me'); if (d && d.user) { S.me = d.user; API.setAuth(API.token, Object.assign({}, API.user || {}, d.user)); } } catch (e) {}
      // A fresh sign-in never reloads the page, so the boot-time waiting-purchase read has not run
      // yet: fire it here too, or an operator sees the badge only after a manual refresh.
      loadBuyRequests();
    } catch(err) { S.error = err.message; }
    S.loading = false; renderApp();
  };
  return html`<div class="flex items-center justify-center min-h-screen w-full">
    <div class="card w-full max-w-sm mx-4">
      <div class="text-center mb-6">
        <div class="text-3xl mb-2">🎯</div>
        <h1 class="text-xl font-bold text-gray-800">IncentiveSwift</h1>
        <p class="text-sm text-gray-500 mt-1">Incentive & Loyalty Platform</p>
      </div>
      <form onSubmit=${submit} class="space-y-4">
        <div><label class="text-sm font-medium text-gray-600 block mb-1">Email</label><input type="email" class="input" value=${f.email} onInput=${e => f.email = e.target.value} placeholder="admin@company.com" required /></div>
        <div><label class="text-sm font-medium text-gray-600 block mb-1">Password</label><input type="password" class="input" value=${f.pw} onInput=${e => f.pw = e.target.value} placeholder="......" required /></div>
        ${S.sessionEnded && html`<div class="text-amber-800 text-sm bg-amber-50 p-2 rounded-lg">Your session ended, so you were signed out. Sign in again to carry on.</div>`}
        ${S.error && html`<div class="text-red-600 text-sm bg-red-50 p-2 rounded-lg">${S.error}</div>`}
        <button type="submit" class="btn w-full">Sign In</button>
      </form>
      <div class="text-center text-sm pt-4"><a href="https://app.incentiveswift.com/forgot-password.html" class="text-indigo-600 hover:underline">Forgot password?</a></div>
    </div>
  </div>`;
};

// ---- DASHBOARD ----

/* ── registry ──────────────────────────────────────────────────────────────────────────────────
   A module calls register({ nav, views, banner }) once at import. `order` preserves the console's
   original nav order exactly while the nav line itself lives in the module that owns the screen. */
const REG = { nav: [], views: {}, banner: null, sidebar: null };
export const register = (m) => {
  (m.nav || []).forEach(n => REG.nav.push(n));
  Object.assign(REG.views, m.views || {});
  if (m.banner) REG.banner = m.banner;
  if (m.sidebar) REG.sidebar = m.sidebar;
};
const registeredNav = () => REG.nav.slice().sort((a, b) => (a.order || 0) - (b.order || 0));

/* ── Navigation structure (owner's mode-switcher + accordion layout) ────────────────────────────
   The sidebar has TWO modes:
     • "My Workspace" — 13 user screens in three labelled sections (subtle headers, no accordion).
       Regular users live here and never see the mode switcher.
     • "Admin" — an accordion of six pillars for operators. Admins toggle between the two modes.
   Every id below is a REGISTERED nav id. `profile` is deliberately ABSENT from both maps: it moved
   to the top-right avatar menu (owner's rule), so AVATAR_ONLY documents that it is intentionally
   unlisted rather than forgotten. An id in neither map and not in AVATAR_ONLY is caught by
   assertNavIntegrity(), so a new screen cannot silently fall off the menu. */

const AVATAR_ONLY = ['profile'];

const USER_SECTIONS = [
  { id: 'overview', label: 'Overview', items: ['dashboard', 'inbox', 'texting', 'activity', 'loyalty-summary'] },
  { id: 'workspace-brand', label: 'Workspace & Brand', items: ['workspaces', 'address', 'branding', 'page-badge'] },
  { id: 'developer-account', label: 'Developer & Account', items: ['my-plan', 'api-keys', 'mcp', 'compliance', 'support-tickets'] },
  // 4th section (kanban t_86868d36, David 2026-12-15): anything typed more than once lives in an
  // account-level bank and is PICKED, not retyped. Legal sits here too — its presentation rule is
  // unchanged (portfolio/admin -> link to the one shared page; everyone else -> pop-up at use).
  { id: 'libraries', label: 'Library', items: ['library-legal', 'library-media', 'library-messages', 'library-questions', 'library-destinations', 'sender-identity'] },
];

const ADMIN_GROUPS = [
  { id: 'overview-ops', label: 'Overview & Ops', items: [
    { id: 'dashboard' }, { id: 'analytics' }, { id: 'provisioning' }, { id: 'impersonation' }, { id: 'ops' },
  ]},
  { id: 'campaigns-engagement', label: 'Campaigns & Engagement', items: [
    { id: 'campaigns' }, { id: 'iqs' }, { id: 'quizbuilder' }, { id: 'quizvers' }, { id: 'rules' }, { id: 'gallery' }, { id: 'kiosk' },
  ]},
  { id: 'loyalty-rewards', label: 'Loyalty & Rewards', items: [
    { sub: 'Rewards' }, { id: 'viral' }, { id: 'promo-codes' }, { id: 'loyalty-secret-codes' }, { id: 'reward-bank' }, { id: 'reward-award' }, { id: 'reward-terms' }, { id: 'prizes' }, { id: 'wins' }, { id: 'entries' }, { id: 'offers' },
    { id: 'loyalty' }, { id: 'vip-tiers' }, { id: 'points-and-rewards' },
    { sub: 'Referrals' }, { id: 'growth' }, { id: 'badges' }, { id: 'referral-ladder' }, { id: 'referral-credits' }, { id: 'referral-fraud' },
  ]},
  { id: 'audience-comms', label: 'Audience & Comms', items: [
    { id: 'leads' }, { id: 'contacts' }, { id: 'tags' }, { id: 'reviews' }, { id: 'calendar' }, { id: 'call-logs' }, { id: 'deals' }, { id: 'email-templates' }, { id: 'mail-compliance' }, { id: 'consent' }, { id: 'texting' }, { id: 'knowledge-base' },
  ]},
  // Pillar added right after Audience & Comms (kanban t_86868d36, David 2026-12-15): the account
  // libraries — the legal text, media, messages, questions and destination presets a campaign,
  // reward or quiz PICKS from, plus the sender identity every email and certificate carries.
  { id: 'libraries-content', label: 'Library & Content', items: [
    { id: 'library-legal' }, { id: 'library-media' }, { id: 'library-messages' }, { id: 'library-questions' }, { id: 'library-destinations' }, { id: 'sender-identity' },
  ]},
  { id: 'tenants-billing', label: 'Tenants & Billing', items: [
    { id: 'portfolio' }, { id: 'workspaces' }, { id: 'my-plan' }, { id: 'plans' }, { id: 'plan-tiers' }, { id: 'domains' }, { id: 'surfaces' },
  ]},
  { id: 'system-support', label: 'System & Support', items: [
    { id: 'integration' }, { id: 'sms-numbers' }, { id: 'marketing-boost' }, { id: 'payment-providers' }, { id: 'email-provider' }, { id: 'api-keys' }, { id: 'mcp' }, { id: 'site-config' }, { id: 'settings' }, { id: 'feedback' }, { id: 'support-tickets' },
  ]},
];

// The user-mode items that have no admin-console view — they are the USER DASHBOARD's own cards,
// so the sidebar links out to them instead of painting a dead screen. The anchor targets match the
// card sections in www-app/dashboard/index.html.
const USER_EXTERNAL = {
  inbox: '/dashboard/#inbox-card',
  activity: '/dashboard/#activity-card',
  'loyalty-summary': '/dashboard/#loyalty-card',
  address: '/dashboard/#address-card',
  branding: '/dashboard/#branding-card',
  'page-badge': '/dashboard/#page-badge-card',
  compliance: '/dashboard/#compliance-card',
};

// Label + icon for the user-mode items that are NOT registered console views (the seven external
// user-dashboard cards). Registered views read their label/icon from the registry instead.
const USER_ITEM_META = {
  inbox: { label: 'Inbox', icon: '📬' },
  activity: { label: 'Activity', icon: '🕐' },
  'loyalty-summary': { label: 'Loyalty summary', icon: '⭐' },
  address: { label: 'Address', icon: '📍' },
  branding: { label: 'Branding', icon: '🎨' },
  'page-badge': { label: 'Page badge', icon: '🏷️' },
  compliance: { label: 'Compliance', icon: '🛡️' },
};

const navById = () => { const m = {}; REG.nav.forEach(n => { m[n.id] = n; }); return m; };

// Boot assertion (owner's "no duplicate menu entries"): nav ids must be unique, and every
// registered id must sit in exactly one menu map (or be deliberately avatar-only). A duplicate id
// or an unmapped screen logs an error at boot instead of silently double-rendering or vanishing.
const assertNavIntegrity = () => {
  const seen = {};
  const dupes = [];
  REG.nav.forEach(n => {
    if (!n.id) return;
    if (seen[n.id]) dupes.push(n.id); else seen[n.id] = 1;
  });
  if (dupes.length) console.error('[console] DUPLICATE NAV ID(s): ' + dupes.join(', '));
  const mapped = new Set(AVATAR_ONLY);
  USER_SECTIONS.forEach(s => s.items.forEach(i => mapped.add(i)));
  ADMIN_GROUPS.forEach(g => g.items.forEach(i => { if (i.id) mapped.add(i.id); }));
  const unmapped = REG.nav.filter(n => n.id && !mapped.has(n.id)).map(n => n.id);
  if (unmapped.length) console.error('[console] NAV IDS NOT IN ANY MENU GROUP: ' + unmapped.join(', '));
};


const App = () => {
  // kanban t_0b60f14d — NO SESSION MEANS THE SIGN-IN DOOR, NOT THE SHELL.
  // LoginView was defined and its own comment promised it "whenever there is no token", but App
  // rendered the sidebar + the current screen unconditionally, so a visitor with no session got the
  // operator shell — sidebar header "Account —" over a dashboard whose every read answered 401 —
  // and NO way in (measured in real Chromium on admin.incentiveswift.com/: hasLoginForm=false,
  // sidebar=1; the head auth guard returns early on the root path and /login.html is a 301 there).
  // The console is the right door for BOTH of its mounts, so this is the branch rather than a
  // redirect: its session lives in sessionStorage 'is_token' on THIS origin, and a hop to the app's
  // sign-in page would mint the session on the OTHER origin, bounce back signed out and loop. The
  // login endpoint is /api/v1/auth/login on both origins — the same door the app uses — so the
  // role the token carries still decides what this console then shows (isAdmin below).
  // It also completes the 401 funnel above: that handler drops the token and calls renderApp, which
  // now lands on this form with the "session ended" sentence instead of a shell of failing reads.
  if (!API.token) return html`<${LoginView} />`;

  // The registry is filled by the modules ./app.js imports before this first render.
  // Operator-only nav lines (`adminOnly`) are hidden for a tenant session. `isAdmin` was the
  // monolith's own local; in the shell it is derived from the ONE role rule above.
  const isAdmin = isOperatorSession();
  // Operators see a mode switcher and may flip to "My Workspace" (their own user-facing screens);
  // a regular user never sees the toggle and always gets the accordion, with operator-only items
  // hidden. (The 13 "My Workspace" items are the user dashboard's own cards — a tenant already
  // lives there at /dashboard/, so the accordion is the menu that carries their campaign tools.)
  const mode = isAdmin ? (S.mode || 'admin') : 'admin';
  const byId = navById();

  // A non-operator must never SEE an admin screen, even via a deep link: if the hash named one,
  // fall back to the dashboard. The server still refuses the admin routes themselves (403), so this
  // client guard only keeps the shell from painting a screen full of refusals.
  const isAdminView = !!(byId[S.view] && byId[S.view].adminOnly);
  const effectiveView = (!isAdmin && isAdminView) ? 'dashboard' : S.view;
  const views = REG.views;
  const CurrentView = views[effectiveView] || views['dashboard'] || (() => null);

  const go = (id) => { S.view = id; S.avatarOpen = false; setViewHash(id); renderApp(); };

  const modeSwitchStyle = (on) => 'flex:1;padding:6px 10px;border-radius:8px;font-size:12px;font-weight:600;border:none;cursor:pointer;' + (on ? 'background:#fff;color:#1e293b;box-shadow:0 1px 2px rgba(0,0,0,.08)' : 'background:0 0;color:#64748b');

  const plansBadge = (n) => (n.id === 'plans' && (S.buyRequestsWaiting || 0) > 0)
    ? html`<span class="badge badge-yellow" data-buy-requests=${S.buyRequestsWaiting} style="margin-left:auto" title=${plural(S.buyRequestsWaiting, 'customer is', 'customers are') + ' waiting for a plan to be activated'}>${S.buyRequestsWaiting}</span>`
    : null;

  const navButton = (n) => n.href
    ? html`<a class="nav-item ${effectiveView === n.id ? 'active' : ''}" href=${n.href} aria-label=${n.label} title=${n.title || n.label} data-nav-item=${n.id} style="text-decoration:none">
        <span>${n.icon}</span><span class="nav-text">${n.label}</span>
        ${plansBadge(n)}
      </a>`
    : html`<button type="button" class="nav-item ${effectiveView === n.id ? 'active' : ''}" onClick=${() => go(n.id)} aria-label=${n.label} data-nav-item=${n.id}>
    <span>${n.icon}</span><span class="nav-text">${n.label}</span>
    ${plansBadge(n)}
  </button>`;

  const userItem = (id) => {
    const n = byId[id];
    if (n && n.adminOnly && !isAdmin) return null;
    const meta = n ? { id: id, label: n.label, icon: n.icon } : { id: id, label: (USER_ITEM_META[id] || {}).label || id, icon: (USER_ITEM_META[id] || {}).icon || '' };
    if (USER_EXTERNAL[id]) {
      return html`<a class="nav-item ${effectiveView === id ? 'active' : ''}" href=${USER_EXTERNAL[id]} data-nav-item=${id} style="text-decoration:none"><span>${meta.icon}</span><span class="nav-text">${meta.label}</span></a>`;
    }
    return navButton(meta);
  };

  const userNav = USER_SECTIONS.map(sec => {
    const items = sec.items.map(userItem).filter(Boolean);
    if (!items.length) return null;
    return html`<div data-section=${sec.label} style="margin-bottom:14px">
      <div class="nav-sub" style="font-size:10px;letter-spacing:.08em;color:#94a3b8;font-weight:700;padding:4px 10px;text-transform:uppercase">${sec.label}</div>
      ${items}
    </div>`;
  });

  const groupOpen = (g) => S.openGroups[g.id] !== undefined ? S.openGroups[g.id] : g.items.some(it => it.id && it.id === effectiveView);
  const toggleGroup = (g) => { S.openGroups[g.id] = !groupOpen(g); renderApp(); };

  const adminItem = (it) => {
    if (it.sub) return html`<div class="nav-sub" style="font-size:10px;letter-spacing:.08em;color:#94a3b8;font-weight:700;padding:8px 10px 2px;text-transform:uppercase">${it.sub}</div>`;
    const n = byId[it.id];
    if (!n) return null;
    if (n.adminOnly && !isAdmin) return null;
    return navButton(n);
  };

  const adminNav = ADMIN_GROUPS.map(g => {
    const visible = g.items.filter(it => it.sub || (byId[it.id] && (!byId[it.id].adminOnly || isAdmin)));
    if (!visible.length) return null;
    const open = groupOpen(g);
    return html`<div class="nav-group" data-group=${g.id} style="margin-bottom:4px">
      <button type="button" class="nav-item nav-group-head" onClick=${() => toggleGroup(g)} aria-expanded=${open ? 'true' : 'false'} style="width:100%;justify-content:flex-start;font-weight:600">
        <span style="font-size:10px;color:#94a3b8;width:14px;display:inline-block">${open ? '▾' : '▸'}</span>
        <span class="nav-text">${g.label}</span>
      </button>
      ${open ? html`<div class="nav-group-items">${visible.map(adminItem)}</div>` : null}
    </div>`;
  });

  // kanban t_4fcbe895 — the account's own face and TIER, where the FunnelSwift console shows them.
  // `S.me` is the ONE source: the boot refresh below and the Profile screen both fill it from
  // GET /api/v1/auth/me, so the name, the picture and the tier can never disagree with the row.
  // The tier painted here is the REAL plan name — never the raw role word ("User"), which is the
  // stray label this card removes — and an account with no tier reads an em dash, NEVER an
  // invented "Free" (fleet rule, same as adaswift / incentiveswift's own app console / workflowswift):
  // telling a paid workspace it is on Free because a tier read failed is a false statement about what
  // they bought. `plan` is a plan OBJECT on some endpoints, so it is read by `.name`, never
  // interpolated directly (that printed "[object Object]" in the sibling app).
  const me = S.me || {};
  const meName = me.name || me.email || 'Account';
  const meInitial = (meName + '?').charAt(0).toUpperCase();
  const mePlanRaw = me.plan_name != null ? me.plan_name
    : (typeof me.plan === 'string' ? me.plan : (me.plan && me.plan.name));
  const mePlan = mePlanRaw == null ? '' : String(mePlanRaw).trim();

  return html`<div class="flex w-full min-h-screen">
    <div class="sidebar w-56 bg-white border-r border-gray-200 min-h-screen p-3 flex flex-col" style="flex-shrink:0">
      <div class="flex items-center gap-2 px-3 py-4 mb-2">
        <span class="text-2xl">🎯</span>
        <span class="nav-text font-bold text-gray-800">IncentiveSwift</span>
      </div>
      ${isAdmin ? html`<div class="mode-switch" data-mode-switch="1" style="display:flex;gap:4px;padding:4px;background:#f1f5f9;border-radius:10px;margin:0 4px 12px">
        <button type="button" data-mode="workspace" style=${modeSwitchStyle(mode === 'workspace')} onClick=${() => { S.mode = 'workspace'; S.view = 'dashboard'; S.avatarOpen = false; setViewHash('dashboard'); renderApp(); }}>My Workspace</button>
        <button type="button" data-mode="admin" style=${modeSwitchStyle(mode === 'admin')} onClick=${() => { S.mode = 'admin'; S.view = 'dashboard'; S.avatarOpen = false; setViewHash('dashboard'); renderApp(); }}>Admin</button>
      </div>` : null}
      ${REG.sidebar ? REG.sidebar() : null}
      <div class="flex-1 space-y-1" style="overflow-y:auto">
        ${mode === 'admin' ? adminNav : userNav}
      </div>
      ${/* Admin Guide entry point (kanban t_15f0bf7d, fleet standard t_c504d969, t_2ec2fdf9): the admin
            guide is served on THIS console's own origin at /admin-guide.html and the operator needs a
            door from the nav, not a URL to type. Offered on the same condition as the admin-only nav
            entries, because it is the operator reference.
            The link NODE comes from the served shell (#console-nav-footer in index.html) so the page
            bytes carry the same door the nav paints; this is the slot adoptGuideFooter() appends it
            into after each render. If an older served index.html without the node is ever served
            against this module, the inline anchor below keeps the door present rather than dropping
            it — one link either way, never two. NOTE htm/preact: these MUST be html`` children, not
            bare strings - a string child renders as TEXT and the anchor shows up as markup. */
        isAdmin && GUIDE_FOOTER_NODE ? html`<div id="console-nav-slot"></div>` : ''}
      ${isAdmin && !GUIDE_FOOTER_NODE ? html`<a class="nav-item" id="admin-guide-link" href="/admin-guide.html" target="_blank" rel="noopener" style="text-decoration:none" title="IncentiveSwift Admin Guide - running the software: accounts, campaigns, loyalty programs, tags, leads, API keys and settings">📖 <span class="nav-text">Admin Guide</span></a>` : ''}
      ${/* Updates + Roadmap footer links (kanban B209, t_2b4e36f9): the ONE canonical URL fleet-wide.
            Shown to every signed-in user, not only operators — a customer sees where the product is going. */
        html`<div style="margin-top:8px;border-top:1px solid #f1f5f9;padding-top:6px;display:flex;flex-direction:column;gap:2px">
        <a class="nav-item" href="https://swiftsoftware.net/updates" target="_blank" rel="noopener" style="text-decoration:none" title="SwiftSoftware Updates">🆕 <span class="nav-text">Updates</span></a>
        <a class="nav-item" href="https://swiftsoftware.net/incentiveswift-roadmap" target="_blank" rel="noopener" style="text-decoration:none" title="SwiftSoftware Roadmap">🗺 <span class="nav-text">Roadmap</span></a>
        <a class="nav-item" href="https://swiftsoftware.net/incentiveswift-feedback" target="_blank" rel="noopener" style="text-decoration:none" title="SwiftSoftware Feedback">💬 <span class="nav-text">Feedback</span></a>
      </div>`}
    </div>
    <div class="flex-1 flex flex-col min-w-0">
      <div class="flex items-center justify-end gap-3" style="padding:10px 24px;border-bottom:1px solid #e2e8f0;flex-shrink:0">
        <div style="position:relative">
          <button type="button" class="avatar-menu-btn" aria-label="Account menu" aria-haspopup="true" onClick=${() => { S.avatarOpen = !S.avatarOpen; renderApp(); }} style="display:flex;align-items:center;gap:10px;background:0 0;border:none;cursor:pointer;padding:4px 8px;border-radius:8px">
            ${me.avatar_url
              ? html`<img class="uav" src=${me.avatar_url} alt="" />`
              : html`<span class="uav-ph">${meInitial}</span>`}
            <span class="nav-text" style="font-size:13px;font-weight:600;color:#1e293b">${meName}</span>
            ${mePlan ? html`<span class="badge badge-blue">${mePlan}</span>` : null}
            <span style="font-size:11px;color:#94a3b8">▾</span>
          </button>
          ${S.avatarOpen ? html`<div class="avatar-menu" data-avatar-menu="1" style="position:absolute;right:0;top:calc(100% + 6px);min-width:180px;background:#fff;border:1px solid #e2e8f0;border-radius:10px;box-shadow:0 8px 24px rgba(0,0,0,.12);padding:6px;z-index:50">
            <button type="button" style="display:block;width:100%;text-align:left;background:0 0;border:none;cursor:pointer;padding:8px 10px;border-radius:8px;font-size:13px" onClick=${() => go('profile')}>👤 <span class="nav-text">Profile</span></button>
            <button type="button" style="display:block;width:100%;text-align:left;background:0 0;border:none;cursor:pointer;padding:8px 10px;border-radius:8px;font-size:13px;color:#dc2626" onClick=${() => { API.logout(); S.view = 'dashboard'; S.avatarOpen = false; renderApp(); }}>🚪 <span class="nav-text">Logout</span></button>
          </div>` : null}
        </div>
      </div>
      <div class="main flex-1 p-6 overflow-auto">
        ${S.loadError && html`<div data-load-error="1" style="margin-bottom:12px;padding:10px 14px;border:1px solid #fecaca;background:#fef2f2;color:#991b1b;border-radius:10px;font-size:13px;display:flex;gap:10px;align-items:flex-start">
          <span style="flex:1"><strong>This screen could not load.</strong> The panel was not told what is on it, so any empty list below may be empty because the request failed, not because you have no records. (${S.loadError})</span>
          <button type="button" style="background:#fff;border:1px solid #fecaca;border-radius:8px;padding:2px 10px;color:#991b1b;cursor:pointer" onClick=${() => { S.loadError = null; renderApp(); }}>Dismiss</button>
        </div>`}
        ${REG.banner ? REG.banner() : null}
        <${CurrentView} />
      </div>
    </div>
  </div>`;
};

/* A customer asking to BUY must be visible BEFORE an operator opens Plans (2026-11-07).
   `POST /api/v1/checkout/create` records every refused upgrade as
   `checkout_sessions.status = 'provider_missing'` and tells the CUSTOMER "the platform team can
   activate this plan for your workspace by hand". Plans reads those rows, but nothing outside that
   screen said one existed — so the ask waited until somebody thought to open it, exactly the defect
   the plan-request and support-request queues were badge-fixed for elsewhere in the fleet.
   One read at boot (operator only; a tenant's 403 is swallowed, so a customer console shows no
   badge and no false zero) and every assignment re-reads it. */
let buyReqLoaded = false;
async function loadBuyRequests(force) {
  if (!API.token || (buyReqLoaded && !force)) return;
  // A tenant has no operator queue: asking answers 403, and the wrapped getter turns that refusal
  // into a false data-error banner on the customer's own console (measured 2026-11-07). Gate first,
  // then read through the RAW getter, so neither a tenant's refusal nor an operator's transient
  // failure can claim that the screen failed to load.
  if (!isOperatorSession()) return;
  buyReqLoaded = true;
  try {
    const r = await _get('/admin/checkout-requests?limit=500');
    const rows = (r && r.requests) || [];
    const waiting = rows.filter(q => q && q.status === 'provider_missing').length;
    if (waiting !== S.buyRequestsWaiting) { S.buyRequestsWaiting = waiting; renderApp(); }
  } catch (e) { /* not a platform operator, or the queue is unreadable: no badge, never a false zero */ }
}

/* kanban t_2ec2fdf9 — hand the served shell's Admin Guide node to the sidebar after each render.
   The slot only exists for an operator session (the nav renders it under the same `isAdmin`
   condition), so a signed-out page and a tenant console leave the node detached and paint no door.
   appendChild MOVES an attached node, so re-running this can never produce a second copy. */
const adoptGuideFooter = () => {
  const slot = document.getElementById('console-nav-slot');
  if (!slot || !GUIDE_FOOTER_NODE) return;          // signed out / tenant, or an older served shell
  if (GUIDE_FOOTER_NODE.parentNode === slot) return; // already adopted by this same slot
  GUIDE_FOOTER_NODE.hidden = false;
  slot.appendChild(GUIDE_FOOTER_NODE);
};

let lastNavKey = null;
const renderApp = () => {
  render(html`<${App} />`, document.getElementById('app'));
  adoptGuideFooter();
  // Owner's rule: a tab change lands at the TOP of the content, never mid-panel or at the bottom.
  // The `.main` element keeps its scroll position across re-renders (Preact reuses the node), so
  // reset it exactly when the screen or the mode changes — not on every re-render, which would yank
  // the operator mid-panel on an in-screen refresh.
  const navKey = (S.view || '') + '|' + (S.mode || '');
  if (navKey !== lastNavKey) {
    lastNavKey = navKey;
    const mainEl = document.querySelector('#app .main');
    if (mainEl) mainEl.scrollTop = 0;
  }
  // kanban t_e6fbea44 — the in-app CoreSwift support chat is session chrome too: mounted only while
  // a session is live, removed the moment it ends so the sign-in screen never shows the bubble.
  // Imported at runtime (below) so a missing module costs the bubble, not the whole console.
  if (_supportChat) _supportChat.supportChatSync(!!API.token);
  // kanban t_0b60f14d — the Feedback bubble is console chrome and it is dead before sign-in
  // (openFeedbackModal refuses with "Sign in to send feedback"). It is created once at module eval
  // and lives in document.body, outside #app, so the sign-in branch in App cannot remove it: drive
  // its visibility from the one render loop instead, or it floats over the login card.
  // One bubble per page (kanban t_e6fbea44): it stands down while the support chat holds the corner
  // (both sit at right 20 / bottom 20); the Feedback screen stays in the sidebar.
  const fab = document.getElementById('feedbackFab');
  if (fab) fab.style.display = (API.token && !(_supportChat && _supportChat.supportChatActive())) ? 'flex' : 'none';
  // Keep the inline guide on the screen the operator/tenant is looking at (the widget cannot follow a
  // preact SPA by path/hash). Only when signed in, so the sign-in form shows no screen's guide —
  // and the sign-out path (this card's logout, the 401 funnel, or the sidebar's own Logout) tells
  // the widget to close, because the panel it opened over the dashboard would otherwise stay
  // floating over the next person's sign-in on a shared machine (owner's rule: inline help only
  // once a session exists).
  if (API.token && S.view && window.inlineGuidePage) window.inlineGuidePage(S.view);
  else if (!API.token && window.inlineGuideHide) window.inlineGuideHide();
};
// kanban t_c9182c26 -- the 402 upgrade overlay is built with an inline onclick, which a module
// shell evaluates in GLOBAL scope and cannot see S/renderApp from. One window helper is the fix
// this console already uses elsewhere (see the nav-audience note on inline module bindings).
window._goMyPlan = () => { S.view = 'my-plan'; renderApp(); };
// One usage figure with the allowance its plan carries: a number reads "of N", -1 (and a key the
// tier does not configure) reads "unlimited", 0 reads "not included" \u2014 the same words the write
// gates use, so the strip and a refusal cannot drift (kanban cron 2026-11-22).
window._usageFig = (used, limit) => {
  if (limit === undefined || limit === null) return used;
  const n = Number(limit);
  if (!isFinite(n) || n < 0) return used + ' / unlimited';
  if (n === 0) return used + ' / not included';
  return used + ' of ' + n;
};

/* ── kanban t_8a6160c9 — one console, two origins ───────────────────────────────────────────────
   This file is ALSO served on the customer app host now (app.incentiveswift.com/admin/, an nginx
   `alias` of this very file — one file on disk, so no second copy can drift), because the tenant
   console used to live only on admin.incentiveswift.com: a different origin, whose localStorage and
   sessionStorage the session handed over by the marketing signup cannot reach, so every customer
   was asked to log in a second time.

   On that origin the app's session lives in localStorage 'ws_fs_token' (written by app
   /login.html and by the shell's own hand-off block, t_c7ba0473) while this console keeps ITS
   session in sessionStorage 'is_token'/'is_user'. The auth guard at the top of this file already
   REQUIRES 'ws_fs_token' on any non-root path, so a tenant arriving at /admin/ in a fresh tab was
   shown this console's login form with a perfectly good token sitting unused beside it.

   So: adopt that token ONCE, behind a real GET /api/v1/auth/me, and drop it when it does not
   verify — a stale credential can never fake a session. On admin.incentiveswift.com nothing writes
   'ws_fs_token', so this block is a no-op there. Hide the shell while it runs so the tenant does not
   see a login form flash (same trick as the app shell's hand-off). */
const wsStoredToken = () => { try { return localStorage.getItem('ws_fs_token'); } catch (e) { return null; } };
const wsAdopting = !API.token && !!wsStoredToken();
if (wsAdopting) { try { document.documentElement.style.visibility = 'hidden'; } catch (e) {} }

/* The console starts here: one render, then the identity read and the cross-origin
   session hand-off that used to run at module evaluation. Called once by app.js, after
   every module has registered its screens. */
export function boot() {
assertNavIntegrity();
renderApp();
/* kanban t_4fcbe895 — ONE refresh behind GET /api/v1/auth/me on every boot.
   The console used to paint the sidebar from the sessionStorage copy of the user captured at
   sign-in, so a name, a picture or a TIER changed after that pointed at a stale row — and this app
   had no tier to paint at all, which is how the raw role word ("User") ended up under a customer's
   name. This re-reads the account once per load and republishes it (sidebar header + the Profile
   screen's drafts + the stored session), so every signed-in surface shows the server's row. */
if (API.token) {
  API.get('/auth/me').then(function (d) {
    var u = d && d.user ? d.user : null;
    if (!u) return;
    S.me = u;
    API.setAuth(API.token, Object.assign({}, API.user || {}, u));
    var pf = S.views['profile'];
    if (pf) { pf.me = u; pf.nameDraft = u.name || ''; pf.companyDraft = u.company || ''; pf.usernameDraft = u.username || ''; }
    renderApp();
  }).catch(function () {});
}
// The waiting-purchase count rides the same boot as the identity read: an operator who is signed in
// sees a customer asking to buy without opening Plans.
if (API.token) loadBuyRequests();
if (wsAdopting) (async () => {
  const show = () => { try { document.documentElement.style.visibility = ''; } catch (e) {} };
  const settle = setTimeout(show, 10000);
  try {
    const r = await fetch(window.location.origin + '/api/v1/auth/me', { headers: { 'Authorization': 'Bearer ' + wsStoredToken() }, cache: 'no-store' });
    if (!r.ok) throw new Error('HTTP ' + r.status);
    const d = await r.json();
    clearTimeout(settle); show();
    API.setAuth(wsStoredToken(), (d && d.user) || d || {});
    S.me = (d && d.user) || null;
    S.view = VIEW_FROM_HASH || 'dashboard';
    renderApp();
    loadBuyRequests();
  } catch (e) {
    clearTimeout(settle);
    try { localStorage.removeItem('ws_fs_token'); } catch (x) {}
    show();
  }
})();
}


// ── Submit Feedback (kanban B209, t_2b4e36f9) ─────────────────────────────────────────────
// A "Submit Feedback" button visible on every screen. It captures WHO (the signed-in session),
// WHICH ACCOUNT (the session's account), WHICH APP (IncentiveSwift, recorded server-side) and WHICH
// SCREEN (S.view) — so nothing arrives anonymous or untraceable. The team reads it on the
// operator-only Feedback screen. Linked Updates + Roadmap open the one canonical URL fleet-wide.
(function () {
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.id = 'feedbackFab';
  btn.setAttribute('aria-label', 'Submit feedback');
  btn.style.cssText = 'position:fixed;right:20px;bottom:20px;z-index:9000;display:flex;align-items:center;gap:8px;background:#2563eb;color:#fff;border:none;border-radius:28px;padding:12px 18px;font-size:.9rem;font-weight:600;cursor:pointer;box-shadow:0 4px 16px rgba(0,0,0,.25);font-family:inherit';
  btn.innerHTML = '💬 Feedback';
  btn.onclick = openFeedbackModal;
  document.body.appendChild(btn);
})();

function feedbackEscape(s) {
  return String(s == null ? '' : s).replace(/[&<>"']/g, function (c) {
    return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c];
  });
}

function feedbackToast(msg, isError) {
  const el = document.createElement('div');
  el.style.cssText = 'position:fixed;bottom:84px;right:20px;z-index:10001;background:' + (isError ? '#dc2626' : '#059669') + ';color:#fff;padding:10px 16px;border-radius:10px;font-size:.85rem;font-weight:500;box-shadow:0 4px 16px rgba(0,0,0,.25);font-family:inherit;max-width:320px';
  el.textContent = msg;
  document.body.appendChild(el);
  setTimeout(function () { if (el.parentNode) el.parentNode.removeChild(el); }, 3500);
}

function openFeedbackModal() {
  if (!API.token) { feedbackToast('Sign in to send feedback', true); return; }
  const old = document.getElementById('feedbackModal');
  if (old) old.remove();
  const screen = String(S.view || '');

  const overlay = document.createElement('div');
  overlay.id = 'feedbackModal';
  overlay.className = 'modal';
  overlay.style.zIndex = '10000';

  const content = document.createElement('div');
  content.className = 'modal-content';
  content.style.maxWidth = '520px';
  content.innerHTML = '<h3 style="margin:0 0 4px;font-size:1.05rem;font-weight:700">Submit Feedback</h3>'
    + '<p style="color:#64748b;font-size:.85rem;margin:0 0 12px">Tell us what is on your mind — an idea, a bug, or a complaint. It is sent with your account and the screen you are on, so we can follow up.</p>'
    + '<div id="feedbackKinds" style="display:flex;gap:8px;margin-bottom:12px;flex-wrap:wrap"></div>'
    + '<div style="font-size:.75rem;color:#94a3b8;margin-bottom:6px">Screen: ' + feedbackEscape(screen) + '</div>'
    + '<textarea id="feedbackMsg" rows="5" placeholder="What happened, or what should we build?" style="width:100%;box-sizing:border-box;padding:10px;border:1px solid #cbd5e1;border-radius:8px;background:#fff;color:#0f172a;font-family:inherit;font-size:14px"></textarea>'
    + '<div style="display:flex;justify-content:flex-end;gap:8px;margin-top:14px">'
    + '<button type="button" class="btn btn-outline" id="feedbackCancelBtn">Cancel</button>'
    + '<button type="button" class="btn" id="feedbackSendBtn">Send feedback</button>'
    + '</div>';
  overlay.appendChild(content);
  overlay.addEventListener('click', function (e) { if (e.target === overlay) feedbackCloseModal(); });

  // Kind buttons are wired programmatically: an inline onclick would evaluate in GLOBAL scope and
  // cannot see this module's functions (the same rule as the 402 overlay's window._goMyPlan).
  const kinds = content.querySelector('#feedbackKinds');
  [['idea', '💡 Idea'], ['bug', '🐞 Bug'], ['complaint', '⚠️ Complaint']].forEach(function (pair) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'btn btn-sm';
    b.textContent = pair[1];
    b.setAttribute('data-kind', pair[0]);
    b.onclick = function () { feedbackSelectKind(pair[0], b); };
    kinds.appendChild(b);
  });
  content.querySelector('#feedbackCancelBtn').onclick = feedbackCloseModal;
  content.querySelector('#feedbackSendBtn').onclick = submitFeedback;

  document.body.appendChild(overlay);
  window.__feedbackKind = 'idea';
}

function feedbackCloseModal() {
  const m = document.getElementById('feedbackModal');
  if (m) m.remove();
}

function feedbackSelectKind(kind, el) {
  window.__feedbackKind = kind;
  const modal = document.getElementById('feedbackModal');
  if (!modal) return;
  modal.querySelectorAll('[data-kind]').forEach(function (b) {
    b.style.background = (b === el) ? '#1d4ed8' : '';
    b.style.color = (b === el) ? '#fff' : '';
  });
}

async function submitFeedback() {
  const msg = document.getElementById('feedbackMsg');
  const btn = document.getElementById('feedbackSendBtn');
  if (!msg || !msg.value.trim()) { feedbackToast('Please write a message', true); return; }
  const kind = window.__feedbackKind || 'idea';
  if (btn) btn.disabled = true;
  try {
    await API.post('/feedback', { kind: kind, screen: String(S.view || ''), message: msg.value.trim() });
    feedbackCloseModal();
    feedbackToast('Thanks — your feedback was sent', false);
  } catch (e) {
    if (btn) btn.disabled = false;
    feedbackToast('Could not send: ' + (e.message || 'please try again'), true);
  }
}

/* ── what a module may use ────────────────────────────────────────────────────────────────────
   The split moved each screen into its own file, so the shell's session, registry and helpers are
   the module contract. Exporting them HERE (not re-declaring per module) keeps ONE API object and
   ONE S state: a second copy would give each module its own token and its own view state. */
export {
  API, S, _get, _patch, viewState, renderApp, setViewHash, plural,
  loadBuyRequests, feedbackToast, isOperatorSession, IMPERSONATION_KEYS
};
