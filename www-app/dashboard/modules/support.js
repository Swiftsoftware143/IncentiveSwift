/* IncentiveSwift customer dashboard — module `support.js` (kanban t_7c38a2cd)
 *
 * Owns: support: the in-app feedback button and modal (one ticket in the team's queue, carrying the screen it was sent from) and the fleet feedback widget
 *
 * API calls made here: POST /api/v1/support-tickets, POST /api/v1/feedback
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
  mount = document.getElementById('mount-support');
  if (mount) {
    html = "\u003c!-- \u2500\u2500 FEEDBACK IN THE PRODUCT (David 2026-11-11, backlog B209) \u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\n     A customer can tell us an idea, a problem or a complaint without leaving the screen they are on.\n     It files the SAME support ticket the Support screen files (POST /api/v1/support-tickets) with\n     category \"feedback\" and source \"in_app_feedback\", so there is no second store and the note lands\n     in the queue the team already reads; the app replies to it on the Support screen the customer\n     already has. Every note carries the screen it was sent from and the app it came from, so nothing\n     arrives anonymous. The button is hidden until a session exists, and nothing is sent until Send\n     is pressed. -->\n\u003cbutton id=\"fb-open\" type=\"button\" aria-haspopup=\"dialog\"\n        style=\"position:fixed;left:18px;bottom:18px;z-index:60;border:none;border-radius:999px;padding:10px 16px;background:#4f46e5;color:#fff;font-size:13.5px;font-weight:600;cursor:pointer;box-shadow:0 6px 18px rgba(79,70,229,.35)\">Feedback\u003c/button>\n\u003cdiv id=\"fb-modal\" role=\"dialog\" aria-modal=\"true\" aria-labelledby=\"fb-title\"\n     style=\"position:fixed;inset:0;z-index:61;background:rgba(15,23,42,.45);display:none;align-items:center;justify-content:center;padding:18px\">\n  \u003cdiv style=\"background:#fff;border-radius:14px;max-width:460px;width:100%;padding:20px;box-shadow:0 18px 50px rgba(15,23,42,.3)\">\n    \u003ch2 id=\"fb-title\" style=\"margin:0 0 4px;font-size:18px;color:#0f172a\">Tell us what you think\u003c/h2>\n    \u003cp style=\"margin:0 0 12px;font-size:13.5px;color:#475569;line-height:1.5\">An idea, a problem, a complaint \u2014 the team reads every note, and if they need to reply it reaches you by email.\u003c/p>\n    \u003cdiv id=\"fb-kinds\" style=\"display:flex;gap:8px;margin:0 0 12px\">\n      \u003cbutton type=\"button\" class=\"fb-kind\" data-kind=\"idea\">Idea\u003c/button>\n      \u003cbutton type=\"button\" class=\"fb-kind\" data-kind=\"problem\">Problem\u003c/button>\n      \u003cbutton type=\"button\" class=\"fb-kind\" data-kind=\"complaint\">Complaint\u003c/button>\n    \u003c/div>\n    \u003ctextarea id=\"fb-text\" rows=\"5\" maxlength=\"4000\" aria-label=\"Your feedback\" placeholder=\"What happened, or what would make this better?\"\n      style=\"width:100%;box-sizing:border-box;border:1px solid #cbd5e1;border-radius:10px;padding:10px;font-size:14px;resize:vertical\">\u003c/textarea>\n    \u003cdiv id=\"fb-where\" style=\"font-size:12px;color:#64748b;margin:8px 0 0\">\u003c/div>\n    \u003cdiv id=\"fb-msg\" style=\"font-size:13px;margin:8px 0 0;color:#64748b\">\u003c/div>\n    \u003cdiv style=\"display:flex;gap:14px;align-items:center;font-size:12px;margin-top:12px\">\n      \u003ca id=\"fb-whats-new\" href=\"https://swiftsoftware.net/updates\" target=\"_blank\" rel=\"noopener\" style=\"color:#4f46e5;text-decoration:none\">What&#39;s new\u003c/a>\n      \u003ca id=\"fb-roadmap\" href=\"https://swiftsoftware.net/roadmap\" target=\"_blank\" rel=\"noopener\" style=\"color:#4f46e5;text-decoration:none\">Roadmap\u003c/a>\n    \u003c/div>\n    \u003cdiv style=\"display:flex;gap:8px;justify-content:flex-end;margin-top:14px\">\n      \u003cbutton type=\"button\" id=\"fb-cancel\" style=\"border:1px solid #cbd5e1;background:#fff;border-radius:8px;padding:8px 14px;font-size:13.5px;cursor:pointer\">Cancel\u003c/button>\n      \u003cbutton type=\"button\" id=\"fb-send\" style=\"border:none;background:#4f46e5;color:#fff;border-radius:8px;padding:8px 16px;font-size:13.5px;font-weight:600;cursor:pointer\">Send\u003c/button>\n    \u003c/div>\n  \u003c/div>\n\u003c/div>\n";
    mount.innerHTML = html;
  }
})();

(function () {
  if (!token) return;
  var KIND_LABEL = { idea: 'Idea', problem: 'Problem', complaint: 'Complaint' };
  var kind = 'idea', busy = false;
  var modal = document.getElementById('fb-modal');
  var text = document.getElementById('fb-text');
  var msg = document.getElementById('fb-msg');
  var where = document.getElementById('fb-where');
  var sendBtn = document.getElementById('fb-send');
  var kindBtns = [].slice.call(document.querySelectorAll('.fb-kind'));

  // The screen the note came from: the last card heading above the fold, so the operator reads
  // "Plan & billing", not an anonymous "somewhere in the app". Falls back to the page itself.
  function screenLabel() {
    var hs = document.querySelectorAll('h2'), best = '', y = window.scrollY + 140;
    for (var i = 0; i < hs.length; i++) {
      if (modal && modal.contains(hs[i])) continue;
      if (hs[i].getBoundingClientRect().top + window.scrollY <= y) best = (hs[i].textContent || '').trim();
    }
    if (!best && hs.length) best = (hs[0].textContent || '').trim();
    best = best.replace(/\s+/g, ' ');
    if (best.length > 70) best = best.slice(0, 70);
    return best || 'Dashboard';
  }
  function paintKinds() {
    kindBtns.forEach(function (b) {
      var on = b.getAttribute('data-kind') === kind;
      b.style.cssText = 'border-radius:999px;padding:6px 14px;font-size:13px;cursor:pointer;' +
        (on ? 'border:1px solid #4f46e5;background:#eef2ff;color:#3730a3;font-weight:600'
            : 'border:1px solid #cbd5e1;background:#fff;color:#334155');
      b.setAttribute('aria-pressed', on ? 'true' : 'false');
    });
  }
  function show() {
    kind = 'idea'; paintKinds();
    text.value = ''; msg.textContent = '';
    msg.style.color = '#64748b';
    sendBtn.disabled = false; busy = false;
    where.textContent = 'We will attach this screen: ' + screenLabel();
    modal.style.display = 'flex';
    text.focus();
  }
  function hide() { modal.style.display = 'none'; }
  kindBtns.forEach(function (b) { b.addEventListener('click', function () { kind = b.getAttribute('data-kind'); paintKinds(); }); });
  document.getElementById('fb-open').addEventListener('click', show);
  document.getElementById('fb-cancel').addEventListener('click', hide);
  modal.addEventListener('click', function (e) { if (e.target === modal) hide(); });
  document.addEventListener('keydown', function (e) { if (e.key === 'Escape' && modal.style.display === 'flex') hide(); });

  sendBtn.addEventListener('click', function () {
    if (busy) return;
    var body = (text.value || '').trim();
    if (body.length < 3) { msg.style.color = '#dc2626'; msg.textContent = 'Please write a sentence or two first.'; return; }
    var screen = screenLabel();
    busy = true; sendBtn.disabled = true;
    msg.style.color = '#64748b'; msg.textContent = 'Sending…';
    fetch('/api/v1/support-tickets', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token },
      body: JSON.stringify({
        subject: '[Feedback] ' + KIND_LABEL[kind] + ' — ' + screen,
        description: body + '\n\n— Sent from the "' + screen + '" screen (' + window.location.pathname + ') in IncentiveSwift',
        category: 'feedback',
        source: 'in_app_feedback',
        priority: 'normal'
      })
    }).then(function (r) {
      return r.json().catch(function () { return {}; }).then(function (d) {
        if (!r.ok) throw new Error(d.message || d.error || ('The note could not be sent (' + r.status + ').'));
        msg.style.color = '#047857';
        msg.textContent = 'Thank you — your note is with the team. If they need to reply, their answer reaches you by email.';
        setTimeout(hide, 2200);
      });
    }).catch(function (e) {
      msg.style.color = '#dc2626';
      msg.textContent = e.message || 'The note could not be sent. Please try again.';
    }).then(function () { busy = false; sendBtn.disabled = false; });
  });
})();
/* Feedback from inside the CUSTOMER app (kanban B209).
 *
 * The operator console has had a feedback button since 2026-11-11, but the console a real
 * customer uses (app.<domain>) had none — so a customer could only write to us by finding a
 * support address. This widget posts to the same audited endpoint the console uses
 * (`POST /api/v1/feedback`), which records the account, the person, the app and the screen,
 * so nothing arrives anonymous.
 *
 * Self-contained on purpose: it touches nothing the app defines (its own markup, styles and
 * fetch), so it cannot collide with the app's modal/router and can be dropped into every app.
 */
(function () {
  'use strict';

  var TOKEN_KEYS = ['ws_fs_token', 'mc_token', 'crm_token', 'access_token', 'token'];
  var KINDS = [
    { id: 'idea', label: '💡 Idea' },
    { id: 'bug', label: '🐞 Bug' },
    { id: 'complaint', label: '⚠️ Complaint' }
  ];
  var kind = 'idea';

  // Every app in the fleet keeps its session token under a different localStorage key
  // (ws_fs_token, crm_token, access_token, token). Read the preferred names first and then
  // fall back to ANY token-shaped key holding a JWT, so the same widget drops into every app
  // without a per-app constant. Keys that are NOT the live session are skipped by name:
  // an impersonation stash (`*_original_token`) must never be used to post as someone else.
  function jwtish(v) { return typeof v === 'string' && v.split('.').length === 3; }

  // Apps disagree on the STORE as well as the key: FunnelSwift/ADASwift/WorkflowSwift keep the
  // session in localStorage, MissedCall keeps `mc_token` in sessionStorage. Look in both, so the
  // same widget works everywhere without a per-app constant.
  var STORES = ['localStorage', 'sessionStorage'];

  function read(store, key) {
    try { return window[store].getItem(key); } catch (e) { return null; }
  }

  function token() {
    var s, i, v;
    for (s = 0; s < STORES.length; s++) {
      for (i = 0; i < TOKEN_KEYS.length; i++) {
        v = read(STORES[s], TOKEN_KEYS[i]);
        if (jwtish(v)) return v;
      }
    }
    for (s = 0; s < STORES.length; s++) {
      try {
        var st = window[STORES[s]];
        for (i = 0; i < st.length; i++) {
          var k = st.key(i) || '';
          if (!/token/i.test(k) || /original|reset|verify|csrf|refresh|impersonat/i.test(k)) continue;
          v = st.getItem(k);
          if (jwtish(v)) return v;
        }
      } catch (e) {}
    }
    for (s = 0; s < STORES.length; s++) {
      for (i = 0; i < TOKEN_KEYS.length; i++) {
        v = read(STORES[s], TOKEN_KEYS[i]);
        if (v) return v;
      }
    }
    return '';
  }

  function screenName() {
    var s = String(location.pathname || '/');
    if (location.hash) s += String(location.hash);
    return s.slice(0, 120);
  }

  function el(tag, css, text) {
    var n = document.createElement(tag);
    if (css) n.style.cssText = css;
    if (text) n.textContent = text;
    return n;
  }

  var fab = el('button',
    'position:fixed;right:20px;bottom:80px;z-index:1000;display:none;align-items:center;gap:8px;' +
    'background:#6366f1;color:#fff;border:none;border-radius:24px;padding:11px 16px;font-size:13px;' +
    'font-weight:600;cursor:pointer;box-shadow:0 4px 16px rgba(99,102,241,.4);font-family:inherit');
  fab.id = 'fbFab';
  fab.type = 'button';
  fab.setAttribute('aria-label', 'Send feedback');
  fab.innerHTML = '💬 Feedback';

  var overlay = el('div',
    'position:fixed;inset:0;z-index:10000;background:rgba(0,0,0,.5);display:none;' +
    'align-items:center;justify-content:center;padding:16px');
  overlay.id = 'fbOverlay';

  var panel = el('div',
    'background:#fff;color:#111827;border-radius:12px;max-width:520px;width:100%;' +
    'box-shadow:0 18px 48px rgba(0,0,0,.35);font-family:inherit;overflow:hidden');
  panel.setAttribute('role', 'dialog');
  panel.setAttribute('aria-modal', 'true');
  panel.setAttribute('aria-labelledby', 'fbTitle');

  var head = el('div',
    'display:flex;align-items:center;justify-content:space-between;padding:16px 20px;' +
    'border-bottom:1px solid #e5e7eb');
  var title = el('h3', 'margin:0;font-size:16px;font-weight:700', 'Send feedback');
  title.id = 'fbTitle';
  var closeBtn = el('button',
    'background:none;border:none;font-size:18px;line-height:1;cursor:pointer;color:#6b7280', '✕');
  closeBtn.type = 'button';
  closeBtn.setAttribute('aria-label', 'Close feedback');
  head.appendChild(title);
  head.appendChild(closeBtn);

  var body = el('div', 'padding:16px 20px');

  var intro = el('p', 'margin:0 0 12px;color:#6b7280;font-size:13px',
    'Tell us what is on your mind — an idea, a bug, or a complaint. It is sent with your ' +
    'account and the screen you are on, so we can follow up.');

  var kindRow = el('div', 'display:flex;gap:8px;flex-wrap:wrap;margin-bottom:12px');
  var kindBtns = KINDS.map(function (k) {
    var b = el('button',
      'border:1px solid #d1d5db;background:#fff;color:#374151;border-radius:8px;padding:8px 12px;' +
      'font-size:13px;font-weight:600;cursor:pointer;font-family:inherit', k.label);
    b.type = 'button';
    b.setAttribute('data-fb-kind', k.id);
    b.addEventListener('click', function () { pick(k.id); });
    kindRow.appendChild(b);
    return b;
  });

  var screenLine = el('div', 'font-size:12px;color:#6b7280;margin-bottom:6px',
    'Screen: ' + screenName());

  var ta = el('textarea',
    'width:100%;box-sizing:border-box;min-height:110px;resize:vertical;padding:10px 12px;' +
    'border:1px solid #d1d5db;border-radius:8px;font-family:inherit;font-size:14px');
  ta.id = 'fbMessage';
  ta.maxLength = 4000;
  ta.placeholder = 'What happened, or what should we build?';

  var msg = el('div', 'font-size:13px;margin-top:8px;min-height:18px');

  body.appendChild(intro);
  body.appendChild(kindRow);
  body.appendChild(screenLine);
  body.appendChild(ta);
  body.appendChild(msg);

  var foot = el('div',
    'display:flex;align-items:center;justify-content:space-between;gap:8px;padding:14px 20px;' +
    'border-top:1px solid #e5e7eb;flex-wrap:wrap');
  var links = el('div', 'font-size:12px');
  var up = el('a', 'color:#6366f1;text-decoration:none;margin-right:14px', "What's new");
  up.href = 'https://swiftsoftware.net/updates';
  up.target = '_blank';
  up.rel = 'noopener';
  var rm = el('a', 'color:#6366f1;text-decoration:none', 'Roadmap');
  rm.href = 'https://swiftsoftware.net/roadmap';
  rm.target = '_blank';
  rm.rel = 'noopener';
  links.appendChild(up);
  links.appendChild(rm);

  var actions = el('div', 'display:flex;gap:8px');
  var cancel = el('button',
    'background:#fff;border:1px solid #d1d5db;border-radius:8px;padding:9px 14px;' +
    'font-size:13px;font-weight:600;cursor:pointer;color:#374151;font-family:inherit', 'Cancel');
  cancel.type = 'button';
  var send = el('button',
    'background:#6366f1;border:1px solid #6366f1;border-radius:8px;padding:9px 14px;' +
    'font-size:13px;font-weight:600;cursor:pointer;color:#fff;font-family:inherit', 'Send feedback');
  send.type = 'button';
  send.id = 'fbSend';
  actions.appendChild(cancel);
  actions.appendChild(send);
  foot.appendChild(links);
  foot.appendChild(actions);

  panel.appendChild(head);
  panel.appendChild(body);
  panel.appendChild(foot);
  overlay.appendChild(panel);

  function paint() {
    kindBtns.forEach(function (b) {
      var on = b.getAttribute('data-fb-kind') === kind;
      b.style.background = on ? '#6366f1' : '#fff';
      b.style.color = on ? '#fff' : '#374151';
      b.style.borderColor = on ? '#6366f1' : '#d1d5db';
    });
  }

  function pick(k) { kind = k; paint(); }

  function say(text, ok) {
    msg.textContent = text;
    msg.style.color = ok ? '#047857' : '#b91c1c';
  }

  function open() {
    if (!token()) return;
    ensureMounted();
    kind = 'idea';
    paint();
    ta.value = '';
    send.disabled = false;
    send.style.opacity = '1';
    say('', true);
    screenLine.textContent = 'Screen: ' + screenName();
    overlay.style.display = 'flex';
    try { ta.focus(); } catch (e) {}
  }

  function close() { overlay.style.display = 'none'; }

  function submit() {
    var text = (ta.value || '').trim();
    if (!text) { say('Please write a message.', false); return; }
    var t = token();
    if (!t) { say('Please sign in again to send feedback.', false); return; }
    send.disabled = true;
    send.style.opacity = '.6';
    say('Sending…', true);
    fetch('/api/v1/feedback', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + t },
      body: JSON.stringify({ kind: kind, screen: screenName(), message: text })
    }).then(function (r) {
      return r.text().then(function (raw) {
        var data = null;
        try { data = raw ? JSON.parse(raw) : null; } catch (e) {}
        if (!r.ok) {
          var why = (data && (data.message || data.error)) || ('Could not send (error ' + r.status + ').');
          throw new Error(String(why));
        }
        return data || {};
      });
    }).then(function () {
      say('Thanks — your feedback was sent.', true);
      setTimeout(close, 1200);
    }).catch(function (e) {
      send.disabled = false;
      send.style.opacity = '1';
      say(e && e.message ? e.message : 'Could not send. Please try again.', false);
    });
  }

  function syncVisibility() {
    ensureMounted();
    // The inline guide panel (#ig-panel) docks in the SAME corner (bottom:80px right:24px), so
    // while it is open it sits over this button — measured on app.incentiveswift.com/dashboard/,
    // elementFromPoint at the FAB's centre returned the guide's body element. The button stands
    // down while the guide is open and comes back the moment it closes.
    var guideOpen = document.querySelector('#ig-panel.open');
    fab.style.display = (token() && !guideOpen) ? 'flex' : 'none';
  }

  // Every console in this fleet re-renders `document.body` at boot (the SPA paints its shell
  // after login), which silently REMOVES a node appended before that paint. Measured on
  // app.adaswift.com/dashboard/: the button mounted and was then discarded with the old body,
  // so nothing showed and nothing errored. Re-attach whenever the node is no longer in the
  // document — appending an already-present node is a no-op, so this is safe to poll.
  function ensureMounted() {
    if (!document.body) return;
    if (!document.body.contains(fab)) document.body.appendChild(fab);
    if (!document.body.contains(overlay)) document.body.appendChild(overlay);
  }

  fab.addEventListener('click', open);
  closeBtn.addEventListener('click', close);
  cancel.addEventListener('click', close);
  send.addEventListener('click', submit);
  overlay.addEventListener('click', function (e) { if (e.target === overlay) close(); });
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape' && overlay.style.display === 'flex') close();
  });

  function mount() {
    document.body.appendChild(fab);
    document.body.appendChild(overlay);
    paint();
    syncVisibility();
    setInterval(syncVisibility, 2000);
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', mount);
  } else {
    mount();
  }
})();

/* ── inline guide for the card this module owns (kanban t_d45a9d46) ─────────────────────
   The panel's key is the card's own anchor, so /dashboard opens the page-level entry and
   /dashboard#<card> opens that card's. Content lives here, never in the shell: deleting
   this module removes its card, its nav and its guide together. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {"feedback": {"title": "Feedback", "desc": "A Feedback button sits at the bottom-right of every screen. Choose Idea, Problem or Complaint, write your note and press Send: it reaches our team with your account and the screen you were on, and their answer arrives by email. The same box links What's new and Roadmap.", "actions": ["Send an idea, a problem or a complaint", "Read What's new and the Roadmap from the same box", "Reply to the answer when it arrives by email"], "guideHref": "https://app.incentiveswift.com/guide.html#feedback"}});
