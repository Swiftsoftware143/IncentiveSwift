/* IncentiveSwift admin console — module `support-chat` (2026-12-25, kanban t_e6fbea44).
 *
 * Screens owned here: none (console chrome). Owns: the in-app CoreSwift support chat bubble.
 *
 * The CoreSwift support chat/ticket belongs INSIDE the signed-in console. A signed-in person
 * already had the Support Tickets screen (the workspace's own queue); what they could not do was
 * reach the SwiftSoftware helpdesk — the desk the public CoreSwift help centre offers — without
 * leaving the app. This embeds the SAME support widget the help centre uses (`/s/<desk>/widget.js`),
 * addressed to the helpdesk's own default workspace. That desk id is NOT hardcoded: it is read at
 * runtime from the CoreSwift deployment's public help-centre index (the very value the help centre
 * itself embeds), so a different deployment resolves its own desk.
 *
 * One bubble per page: the console loads no NewOaks embed, the script tag id makes a second load a
 * no-op, the floating Feedback button stands down while the chat holds the corner (the Feedback and
 * Support Tickets screens stay in the sidebar), and the bubble sits directly ABOVE the console guide
 * "?" button (bottom 24 / right 24, 48px) so the two never overlap.
 *
 * Loaded while a session is live only; signing out removes the script, the panel and the bubble so
 * the sign-in screen never shows it. Deleting this file (and its import lines) removes exactly this
 * feature — the console works without the bubble.
 */

/* The sibling CoreSwift deployment that serves /s/<desk>/widget.js and answers the public helpdesk
 * reads. A deployment address, not a desk id: nothing about the desk is hardcoded here. */
export const CS_SUPPORT_BASE = 'https://app.coreswiftcrm.com';

let deskId = null;
let wanted = false;
let loading = false;

/** True while the support chat holds the corner (script tag present on the page). */
export function supportChatActive() {
  return !!document.getElementById('incentiveswift-support-chat');
}

function ensureStyle() {
  if (document.getElementById('incentiveswift-support-chat-style')) return;
  var st = document.createElement('style');
  st.id = 'incentiveswift-support-chat-style';
  // The widget's own sheet puts the bubble at bottom 20 / right 20, where the console's inline
  // guide "?" lives (48px at bottom 24 / right 24). `!important` wins over the widget sheet, which
  // is appended later; the bubble then sits directly above the guide button, no overlap.
  st.textContent = '.csb-fab{bottom:84px !important}';
  document.head.appendChild(st);
}

function inject(tid) {
  if (!wanted || !tid || document.getElementById('incentiveswift-support-chat')) return;
  ensureStyle();
  var s = document.createElement('script');
  s.id = 'incentiveswift-support-chat';
  s.src = CS_SUPPORT_BASE + '/s/' + encodeURIComponent(tid) + '/widget.js';
  s.async = true;
  document.body.appendChild(s);
  // One bubble per page: the floating Feedback button occupies the same corner, so it stands down
  // while the chat is mounted (Send feedback stays in the console's own Feedback screen).
  var fab = document.getElementById('feedbackFab');
  if (fab) fab.style.display = 'none';
}

/** Sync the bubble to the session: mounted while signed in, removed the moment the session ends. */
export function supportChatSync(signedIn) {
  if (!signedIn) { supportChatUnload(); return; }
  wanted = true;
  if (document.getElementById('incentiveswift-support-chat')) return;
  if (deskId) { inject(deskId); return; }
  if (loading) return;
  loading = true;
  fetch(CS_SUPPORT_BASE + '/api/public/helpdesk/kb/index', { cache: 'no-store' })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (d) {
      loading = false;
      var tid = d && d.tenant_id ? String(d.tenant_id) : '';
      if (!tid) return;
      deskId = tid;
      inject(tid);
    })
    .catch(function () { loading = false; /* the console works without the bubble */ });
}

/** Remove the widget, its style and every node it appended (script tag, bubble, panel). */
export function supportChatUnload() {
  wanted = false;
  var s = document.getElementById('incentiveswift-support-chat');
  if (s) s.remove();
  var st = document.getElementById('incentiveswift-support-chat-style');
  if (st) st.remove();
  var leftovers = document.querySelectorAll('.csb-fab, #crm-support-root');
  for (var i = 0; i < leftovers.length; i++) leftovers[i].remove();
}
