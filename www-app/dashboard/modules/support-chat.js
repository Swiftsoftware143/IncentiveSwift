/* IncentiveSwift customer dashboard — module `support-chat` (2026-12-25, kanban t_e6fbea44).
 *
 * Screens owned here: none (page chrome). Owns: the in-app CoreSwift support chat bubble.
 *
 * The CoreSwift support chat/ticket belongs INSIDE the signed-in dashboard. This embeds the SAME
 * support widget the CoreSwift help centre uses (`/s/<desk>/widget.js`), addressed to the helpdesk's
 * own default workspace: the desk id is NOT hardcoded — it is read at runtime from the CoreSwift
 * deployment's public help-centre index, so a different deployment resolves its own desk.
 *
 * One bubble per page: the dashboard loads no NewOaks embed, the script tag id makes a second load a
 * no-op, and the bubble sits directly ABOVE the inline guide "?" button (bottom 24 / right 24, 48px)
 * so the two never overlap. The page's own Feedback button lives in the bottom-LEFT corner, so it
 * does not collide and stays where it is.
 *
 * A CLASSIC script on purpose (this page shares one global scope; see upstream modules/README.md).
 * Auth-guarded page: a signed-out visitor is redirected by the shell, and with no token this module
 * does nothing at all.
 */
(function () {
  if (typeof token === 'undefined' || !token) return;

  var CS_BASE = 'https://app.coreswiftcrm.com';
  var SCRIPT_ID = 'incentiveswift-support-chat';
  var STYLE_ID = 'incentiveswift-support-chat-style';
  if (document.getElementById(SCRIPT_ID)) return;

  function ensureStyle() {
    if (document.getElementById(STYLE_ID)) return;
    var st = document.createElement('style');
    st.id = STYLE_ID;
    // The widget sheet puts the bubble at bottom 20 / right 20, where the inline guide "?" lives
    // (48px at bottom 24 / right 24). `!important` beats the widget sheet (appended later): the
    // bubble sits directly above the guide button, no overlap.
    st.textContent = '.csb-fab{bottom:84px !important}';
    document.head.appendChild(st);
  }

  function inject(tid) {
    if (!tid || document.getElementById(SCRIPT_ID)) return;
    ensureStyle();
    var s = document.createElement('script');
    s.id = SCRIPT_ID;
    s.src = CS_BASE + '/s/' + encodeURIComponent(tid) + '/widget.js';
    s.async = true;
    document.body.appendChild(s);
  }

  fetch(CS_BASE + '/api/public/helpdesk/kb/index', { cache: 'no-store' })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (d) {
      var tid = d && d.tenant_id ? String(d.tenant_id) : '';
      if (tid) inject(tid);
    })
    .catch(function () { /* the dashboard works without the bubble */ });
})();
