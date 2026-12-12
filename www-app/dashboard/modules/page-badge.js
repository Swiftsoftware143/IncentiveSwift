/* IncentiveSwift customer dashboard — module `page-badge.js` (kanban t_27f5adeb)
 *
 * Owns: the "Your public pages" card — a live preview of the powered-by badge every public page
 *       carries, and the plan-gated switch that turns it off.
 *
 * API calls made here: GET|PUT /api/v1/settings/public-page/badge
 *
 * A CLASSIC script on purpose, like every other module on this page: index.html loads one file per
 * feature, in page order, and this one injects its own card into #mount-page-badge. Deleting this
 * file and its one <script> line removes exactly this feature.
 *
 * NOTHING IN THIS FILE DECIDES ANYTHING. Whether the badge shows, whether this plan may switch it
 * off, and the sentence a refusal is worded with all come from the server: the renderer asks the
 * plan on every public page render (fleet rule ARCHITECTURE 4.18), and this card only shows the
 * answer. There is no client-side hide that could outlive a downgrade — the switch you see is the
 * same write the server refuses with a 402 when the plan does not include it.
 */
(function () {
  var mount = document.getElementById('mount-page-badge');
  if (!mount) return;
  mount.innerHTML = '' +
    '<div class="card">' +
    '  <h2 style="font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px">Your public pages</h2>' +
    '  <p style="color:#64748b;font-size:14px;margin:0 0 14px">Every campaign page you publish ends with these two lines. ' +
    '     It is the only place our name appears on your page &mdash; there is no logo in your header and your ' +
    '     own favicon is used whenever you have one.</p>' +
    '' +
    '  <div style="border:1px solid #e2e8f0;border-radius:10px;padding:14px;background:#f8fafc;margin:0 0 14px">' +
    '    <div style="font-size:12px;color:#64748b;margin:0 0 8px">How it looks at the bottom of your page</div>' +
    '    <div style="text-align:center">' +
    '      <a id="pbadge-preview" href="https://incentiveswift.com/signup.html" rel="noopener" ' +
    '         style="display:inline-block;text-decoration:none;padding:10px 16px;border:1px solid #e2e8f0;border-radius:12px;background:#fff;color:#334155">' +
    '        <span id="pbadge-line1" style="display:block;font-weight:600;color:#1e293b">Powered by IncentiveSwift</span>' +
    '        <span id="pbadge-line2" style="display:block;color:#475569">Claim your free campaign</span>' +
    '      </a>' +
    '    </div>' +
    '  </div>' +
    '' +
    '  <div id="pbadge-msg" style="font-size:13px;color:#64748b;margin:0 0 10px"></div>' +
    '  <div id="pbadge-control"></div>' +
    '</div>';

  // Guides live with the card they describe (kanban t_d45a9d46).
  Object.assign(window.appGuidePages = window.appGuidePages || {}, {
    "page-badge": {
      "title": "Your public pages",
      "desc": "The two-line badge at the bottom of every page you publish: \"Powered by IncentiveSwift\" and \"Claim your free <what the page is>\". It is the only place our name appears on your page. Switching it off is included in a higher plan; until this workspace is on one of those plans the badge stays, because it is part of the page.",
      "actions": ["Read the badge as a visitor sees it", "Switch it off (only offered when your plan includes it)"],
      "guideHref": "https://app.incentiveswift.com/guide.html#settings"
    }
  });
})();

function pbadgeMsg(t, kind) {
  var m = document.getElementById('pbadge-msg');
  if (!m) return;
  m.style.color = (kind === 'e') ? '#dc2626' : (kind === 's' ? '#16a34a' : '#64748b');
  m.textContent = t || '';
}

// GET the server's own answer: what the badge says, whether it is showing, and whether this
// workspace's plan includes switching it off.
function pbadgeLoad() {
  fetch(window.location.origin + '/api/v1/settings/public-page/badge', {
    headers: { 'Authorization': 'Bearer ' + token },
    cache: 'no-store'
  })
    .then(function (r) { return r.json().then(function (j) { return { ok: r.ok, j: j }; }); })
    .then(function (x) {
      if (!x.ok) { pbadgeMsg((x.j && x.j.error) || 'Could not read your badge setting', 'e'); return; }
      pbadgePaint(x.j);
    })
    .catch(function () { pbadgeMsg('Could not read your badge setting', 'e'); });
}

// Paint exactly what the server said. The preview text is the server's strings, never a copy.
function pbadgePaint(d) {
  var l1 = document.getElementById('pbadge-line1');
  var l2 = document.getElementById('pbadge-line2');
  var a = document.getElementById('pbadge-preview');
  if (l1) l1.textContent = d.powered_by || '';
  if (l2) l2.textContent = d.claim_line || '';
  if (a && d.claim_url) a.href = d.claim_url;

  var box = document.getElementById('pbadge-control');
  if (!box) return;

  if (d.removable) {
    box.innerHTML = '' +
      '<label for="pbadge-toggle" style="display:flex;align-items:center;gap:8px;font-size:14px;color:#334155;cursor:pointer">' +
      '  <input id="pbadge-toggle" type="checkbox" onchange="pbadgeSet(this.checked)"' + (d.hidden ? ' checked' : '') + '>' +
      '  <span>Hide the badge from my public pages</span>' +
      '</label>' +
      '<div style="font-size:12px;color:#64748b;margin-top:6px">Your plan includes this. Saved on the server and applied to every page on the next visit.</div>';
    pbadgeMsg(d.visible ? 'The badge is showing on your public pages.' : 'The badge is switched off on your public pages.', 'i');
  } else {
    box.innerHTML = '' +
      '<div style="font-size:13px;color:#334155;line-height:1.55;background:#fffbeb;border:1px solid #fde68a;border-radius:10px;padding:10px 12px">' +
      pbadgeEsc(d.sentence || '') +
      '</div>';
    pbadgeMsg('The badge is showing on your public pages.', 'i');
  }
}

// The ONLY write: ask the server to hide or show it. A plan without the entitlement answers 402
// with a sentence, which is shown as-is — the switch never pretends it worked.
function pbadgeSet(hidden) {
  pbadgeMsg(hidden ? 'Saving\u2026' : 'Saving\u2026', 'i');
  fetch(window.location.origin + '/api/v1/settings/public-page/badge', {
    method: 'PUT',
    headers: { 'Authorization': 'Bearer ' + token, 'Content-Type': 'application/json' },
    body: JSON.stringify({ hidden: !!hidden })
  })
    .then(function (r) { return r.json().then(function (j) { return { ok: r.ok, j: j }; }); })
    .then(function (x) {
      if (!x.ok) {
        pbadgeMsg((x.j && x.j.error) || 'That change was refused', 'e');
        pbadgeLoad(); // re-read: the server's answer is the truth
        return;
      }
      pbadgePaint(x.j);
      pbadgeMsg(x.j.visible ? 'The badge is showing on your public pages.' : 'The badge is switched off on your public pages.', 's');
    })
    .catch(function () { pbadgeMsg('Could not save that change', 'e'); });
}

function pbadgeEsc(s) {
  return String(s || '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}
