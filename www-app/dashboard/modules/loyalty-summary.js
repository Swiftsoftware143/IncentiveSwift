/* IncentiveSwift customer dashboard — module `loyalty-summary.js` (kanban t_7c38a2cd)
 *
 * Owns: the loyalty programme: status, programmes, rewards, plan requests, redemption guardrails, the status ladder and members
 *
 * API calls made here: GET|POST /api/v1/loyalty/*, GET /api/v1/loyalty/member/:id/qr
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
  mount = document.getElementById('mount-loyalty');
  if (mount) {
    html = "  \u003cdiv class=\"card\" id=\"loyalty-card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">Loyalty programme\u003c/h2>\n    \u003c!-- GET /api/v1/loyalty/plan/status, /api/v1/loyalty/plans and /api/v1/loyalty/programs shipped\n         with NO screen on any CUSTOMER surface (measured 2026-11-07: the only reader was the admin\n         console). A workspace could buy a loyalty plan through POST /api/v1/loyalty/subscribe and\n         then had nowhere to read what it bought - the plan, this month's remaining points credit, or\n         the check-in link its printed counter QR encodes (/loyalty-checkin/\u003cslug>). Every figure\n         below is the server's own answer at load; nothing is computed or invented here. -->\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 14px\">The loyalty programme your customers check in to. All of it is read from your own workspace: the plan you are on, the points credit left this month, and each programme's printable check-in link.\u003c/p>\n    \u003cdiv id=\"loy-status\" style=\"font-size:14px;color:#64748b\">Loading your loyalty plan&hellip;\u003c/div>\n    \u003cdiv id=\"loy-programs\" style=\"margin-top:14px\">\u003c/div>\n    \u003c!-- The CUSTOMER REWARDS the owner settles (2026-11-15). GET /api/v1/loyalty/rewards/earned and\n         POST /api/v1/loyalty/rewards/:id/{approve,deny} are owner-scoped (the account that owns the\n         programme owns the redemption; a stranger gets 404), and until now their only caller was the\n         OPERATOR's admin console -- which a business owner cannot open. A programme with\n         `requires_approval` on a tier therefore had no one able to approve anything from the console\n         the owner actually has. Every figure below is the server's own answer at load. -->\n    \u003cdiv id=\"loy-rewards\" style=\"margin-top:14px\">\u003c/div>\n    \u003cdiv id=\"loy-plans\" style=\"margin-top:14px\">\u003c/div>\n    \u003cdiv id=\"loy-msg\" role=\"status\" style=\"font-size:13px;margin-top:10px\">\u003c/div>\n  \u003c/div>\n";
    mount.innerHTML = html;
  }
})();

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

function loyMoney(n) { var v = Number(n); return isFinite(v) ? '$' + v.toFixed(0) : ''; }
function loySay(text, bad) {
  var el = document.getElementById('loy-msg');
  if (!el) return;
  el.textContent = text || '';
  el.style.color = bad ? '#b91c1c' : '#0f766e';
}
function loyLoad() {
  var h = { 'Authorization': 'Bearer ' + token };
  function get(path, key) {
    return fetch(window.location.origin + path, { headers: h, cache: 'no-store' })
      .then(function (r) { if (!r.ok) throw new Error('HTTP ' + r.status); return r.json(); })
      .then(function (d) { LOY[key] = d; loyRender(); })
      .catch(function () { LOY.err = true; loyRender(); });
  }
  get('/api/v1/loyalty/plan/status', 'status');
  get('/api/v1/loyalty/programs', 'programs');
  get('/api/v1/loyalty/plans', 'plans');
  loyLoadEarned();
}
// ---- The customer rewards the owner settles ------------------------------------------------
// Its own loader rather than `get()` above: `get()` folds every failure into LOY.err, and a rewards
// list that FAILED to read must not be painted as "nothing waiting". 200 + [] is the real empty
// answer; a refusal or a network error is a different sentence.
function loyLoadEarned() {
  fetch(window.location.origin + '/api/v1/loyalty/rewards/earned',
        { headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store' })
    .then(function (r) { if (!r.ok) throw new Error('HTTP ' + r.status); return r.json(); })
    .then(function (d) {
      LOY.earned = (d && Array.isArray(d.earned)) ? d.earned : [];
      LOY.earnedPending = (d && typeof d.pending === 'number') ? d.pending : 0;
      LOY.earnedErr = false;
      loyRender();
    })
    .catch(function () { LOY.earnedErr = true; loyRender(); });
}
function loyRewardAct(id, action) {
  if (LOY.rwBusy) return;
  LOY.rwBusy = id;
  loyRender();
  fetch(window.location.origin + '/api/v1/loyalty/rewards/' + encodeURIComponent(id) + '/' + action,
        { method: 'POST',
          headers: { 'Authorization': 'Bearer ' + token, 'Content-Type': 'application/json' },
          body: '{}' })
    .then(function (r) { return r.json().then(function (d) { return { ok: r.ok, d: d }; }); })
    .then(function (res) {
      LOY.rwBusy = '';
      if (!res.ok) {
        var why = (res.d && (res.d.message || res.d.error)) || ('Could not ' + action + ' that reward.');
        loySay(why, true);
        loyRender();
        return;
      }
      loySay(action === 'approve' ? 'Reward approved.' : 'Reward declined.', false);
      loyLoadEarned();
    })
    .catch(function () {
      LOY.rwBusy = '';
      loySay('Could not reach the server \u2014 nothing was changed.', true);
      loyRender();
    });
}
function loyCheckinUrl(slug) { return window.location.origin + '/loyalty-checkin/' + slug; }
function loyCopy(slug) {
  var url = loyCheckinUrl(slug);
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(url).then(function () { loySay('Check-in link copied.', false); },
        function () { loySay(url, false); });
      return;
    }
  } catch (e) {}
  loySay(url, false);
}
// ---- Creating a programme from the console the owner actually has -------------------------------
// MEASURED 2026-11-10: a brand-new workspace's Loyalty card said "No programme yet. Create one in the
// admin console" and linked /admin/ -- the FLEET OPERATOR console, served on this host only through an
// nginx alias. `POST /api/v1/loyalty/programs` has always been the caller's OWN account's route (it
// takes no id: the workspace comes from the session), so a customer could create a programme with a
// request the dashboard never sent. The only way into the product's core loop was a console built for
// somebody else. This is the missing control: name it, and the server's own answer -- a programme row
// with its check-in link -- appears below. The plan gate stays the SERVER's (`plan_allows_loyalty`
// answers UpgradeRequired with its own sentence, shown verbatim); nothing here decides what a tier
// includes. The slug is the server's too (`slugify_program_name`), never invented here.
function loyCreateForm() {
  return '<div style="border:1px solid #e2e8f0;border-radius:10px;padding:10px 12px;margin-top:8px">'
    + '<div style="font-size:13px;font-weight:600;color:#334155;margin-bottom:6px">New programme</div>'
    + '<div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center">'
    + '<input id="loy-new-name" aria-label="Programme name" placeholder="Programme name (what customers see)" value="' + esc(LOY.newName || '') + '"'
    + ' oninput="LOY.newName=this.value" style="padding:7px 9px;border:1px solid #cbd5e1;border-radius:8px;font-size:13px;min-width:240px">'
    + '<input id="loy-new-ppc" type="number" min="1" step="1" aria-label="Points per check-in" placeholder="Points per check-in" value="' + esc(LOY.newPpc || '') + '"'
    + ' oninput="LOY.newPpc=this.value" style="padding:7px 9px;border:1px solid #cbd5e1;border-radius:8px;font-size:13px;width:170px">'
    + '<button class="btn btn-sm" onclick="loyCreate(this)">Create programme</button>'
    + '</div>'
    + '<div style="color:#64748b;font-size:12px;margin-top:6px">Leave points empty and the programme starts at the server default. The check-in link appears here the moment it exists, and every rule can be changed afterwards under \u201cEdit programme settings\u201d.</div>'
    + '</div>';
}
function loyNewToggle() { LOY.newOpen = !LOY.newOpen; loyRender(); }
function loyCreate(btn) {
  if (LOY.busy) return;
  var nameEl = document.getElementById('loy-new-name');
  var ppcEl = document.getElementById('loy-new-ppc');
  var name = ((nameEl && nameEl.value) || LOY.newName || '').trim();
  if (!name) { loySay('Give the programme a name first \u2014 it is what your customers see on their card.', true); return; }
  var body = { name: name };
  var ppc = parseInt((ppcEl && ppcEl.value) || LOY.newPpc || '', 10);
  if (isFinite(ppc) && ppc > 0) body.points_per_checkin = ppc;
  LOY.busy = true;
  if (btn) { btn.disabled = true; btn.textContent = 'Creating\u2026'; }
  fetch(window.location.origin + '/api/v1/loyalty/programs', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token },
    body: JSON.stringify(body)
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = null; try { d = JSON.parse(t); } catch (e) {}
      return { ok: r.ok, status: r.status, d: d || {} };
    });
  }).then(function (x) {
    LOY.busy = false;
    if (x.ok) {
      LOY.newName = ''; LOY.newPpc = ''; LOY.newOpen = false;
      loySay('Programme created \u2014 its check-in link is below.', false);
      loyLoad();
      return;
    }
    if (btn) { btn.disabled = false; btn.textContent = 'Create programme'; }
    loySay((x.d && (x.d.message || x.d.error)) || ('Could not create the programme (HTTP ' + x.status + ').'), true);
  }).catch(function (e) {
    LOY.busy = false;
    if (btn) { btn.disabled = false; btn.textContent = 'Create programme'; }
    loySay('Could not create the programme: ' + e.message, true);
  });
}
function loySubscribe(slug) {
  if (LOY.busy) return;
  var email = LOY.email || ((user && user.email) || '');
  if (!email) { loySay('Your account email has not been read yet — reload the page and try again.', true); return; }
  LOY.busy = true;
  loySay('Starting checkout\u2026', false);
  fetch(window.location.origin + '/api/v1/loyalty/subscribe', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token },
    body: JSON.stringify({
      plan_slug: slug, email: email,
      success_url: window.location.origin + '/dashboard/',
      cancel_url: window.location.origin + '/dashboard/'
    })
  }).then(function (r) {
    return r.json().then(function (j) { return { ok: r.ok, j: j }; }, function () { return { ok: r.ok, j: {} }; });
  }).then(function (x) {
    LOY.busy = false;
    if (x.ok && x.j && x.j.checkout_url) { window.location.href = x.j.checkout_url; return; }
    // The server's own sentence (a missing payment provider, a plan that is gone) - never invented.
    // It is ALSO the point where the buying path used to end: no charge was made, nothing was
    // recorded, and the customer was told to go and contact support somewhere else. The request
    // button below turns that into a recorded ask the operator can act on.
    loyAskPlan(slug, (x.j && (x.j.error || x.j.message)) || 'Checkout could not be started.');
  }).catch(function (e) { LOY.busy = false; loyAskPlan(slug, 'Checkout could not be started: ' + e.message); });
}

// ---- A refused loyalty checkout becomes a recorded request ------------------------------------
// Card payment is not switched on for every installation (no payment provider is stored), and on
// those, "Choose <plan>" could only ever answer with a sentence telling the customer to contact
// support — so the interest was recorded NOWHERE and the operator never learned a workspace wanted
// to buy. That is the same dead end the workspace-plan Upgrade button already solved by filing a
// support ticket; this gives the loyalty catalogue the same path.
//
// The plan CATALOGUE is different: loyalty tiers live in `loyalty_plans`, while the ticket
// handler validates `plan_slug` against the workspace `plans` table and refuses an unknown slug.
// So the loyalty tier is named in the subject and the description instead of travelling as
// `plan_slug`, and the ORIGIN is tagged `loyalty_plan_request` so the operator can tell a loyalty
// purchase from a workspace upgrade in the queue. Nothing here switches a plan on by itself.
function loyPlanList() {
  return (LOY.plans && LOY.plans.plans) ? LOY.plans.plans : (Array.isArray(LOY.plans) ? LOY.plans : []);
}
function loyPlanName(slug) {
  var list = loyPlanList();
  for (var i = 0; i < list.length; i++) { if ((list[i].slug || '') === slug) return list[i].name || slug; }
  return slug;
}
function loyPlanPrice(slug) {
  var list = loyPlanList();
  for (var i = 0; i < list.length; i++) { if ((list[i].slug || '') === slug) return Number(list[i].monthly_price || 0); }
  return 0;
}
function loyAskPlan(slug, why) {
  var el = document.getElementById('loy-msg');
  if (!el) return;
  var name = loyPlanName(slug);
  el.innerHTML = '<span style="color:#b91c1c">' + esc(why || 'Checkout could not be started.') + '</span>'
    + '<div style="margin-top:8px"><button class="btn btn-sm" id="loy-ask-btn">Request the ' + esc(name) + ' plan</button></div>';
  var b = document.getElementById('loy-ask-btn');
  if (b) b.addEventListener('click', function () { loyFileRequest(slug, b); });
}
function loyFileRequest(slug, btn) {
  if (LOY.busy) return;
  LOY.busy = true;
  var name = loyPlanName(slug), price = loyPlanPrice(slug);
  var label = 'Request the ' + name + ' plan';
  if (btn) { btn.disabled = true; btn.textContent = 'Sending\u2026'; }
  fetch(window.location.origin + '/api/v1/support-tickets', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token },
    body: JSON.stringify({
      subject: 'Loyalty plan request: ' + name,
      // THE PLAN THIS REQUEST IS ABOUT (2026-11-11). Without the slug the row stored
      // `plan_slug = NULL`: the operator's Plan requests view showed a blank plan, resolving the
      // ticket could NOT move the workspace (that arm skips an empty slug), and a second press was
      // never recognised as the same request. Measured live: five loyalty requests in one day, every
      // one with a NULL slug. The API validates the slug (unknown / retired / free are 400s) and
      // stores the plan the team has to switch on.
      plan_slug: slug,
      description: 'This workspace asked for the ' + name + ' loyalty plan (' + loyMoney(price)
        + ' a month) from the dashboard. Card payment is not switched on for this installation, '
        + 'so the team has to switch this plan on for this workspace by hand. No charge was made.',
      priority: 'normal',
      category: 'billing',
      source: 'loyalty_plan_request'
    })
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = null; try { d = JSON.parse(t); } catch (e) {}
      LOY.busy = false;
      if (r.ok) {
        // A request already with the team answers `already_open` (the API returns the EXISTING
        // row instead of minting a twin). Say so plainly and settle the button, so a customer who
        // presses twice is never left wondering whether the first press registered.
        if (d && d.already_open) {
          loySay('Your ' + name + ' request is already with our team \u2014 nothing more to send. '
            + 'We will let you know when it is live on this workspace.', false);
        } else {
          loySay('Request sent \u2014 our team will switch the ' + name
            + ' plan on for this workspace and let you know when it is live.', false);
        }
        if (btn) { btn.disabled = true; btn.textContent = 'Requested'; }
        return;
      }
      if (btn) { btn.disabled = false; btn.textContent = label; }
      var why = (d && (d.message || d.error)) ? ': ' + (d.message || d.error) : ' (error ' + r.status + ')';
      loySay('The request could not be sent' + why + '. Please try again.', true);
    });
  }).catch(function (e) {
    LOY.busy = false;
    if (btn) { btn.disabled = false; btn.textContent = label; }
    loySay((e && e.message) || 'The request could not be sent.', true);
  });
}

// ---- Programme settings — the owner configures their OWN programme ----------------------------
// PUT /api/v1/loyalty/programs/{id} has always existed and is ownership-gated (src/handlers/
// loyalty.rs::update_program resolves the row through the caller's account, so a foreign id
// answers the same 404 an absent one does). Until now NO customer surface called it: the earning
// rules the owner actually cares about — points per check-in, per recorded visit, per share, when
// a balance expires, what the points are CALLED, and the tiers/milestones/streak switches — could
// only be changed from the operator's admin console, while this card merely displayed them. The
// panel below writes them and then re-reads the server's own row, so what the card shows after a
// save is what the database holds, not what the form hoped.
function loyEdit(id) {
  LOY.editing = (LOY.editing === id) ? null : id;
  loyRender();
  // Read the ladder when the panel opens, so the editor never shows an assumed state (cron
  // 2026-11-11). A failed read leaves LOY.ladder[id] null and the block says it could not read.
  if (LOY.editing === id) { loyLadderLoad(id); loyRedeemLoad(); }
}

// ── THE REDEMPTION GUARDRAILS (2026-11-14) ───────────────────────────────────────────────────────
// GET /api/v1/loyalty/redeem-settings answers what the redemption WRITER enforces for this account
// (`accounts.redemption_cap_pct` / `min_redemption_credits`). Until this screen existed neither
// number had a writer anywhere in the product, so every programme quoted the same 10 % and an owner
// could not change it. Read on panel open so the inputs show the enforced values, never defaults.
function loyRedeemLoad() {
  LOY.redeem = null; LOY.redeemErr = false;
  fetch(window.location.origin + '/api/v1/loyalty/redeem-settings',
        { headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store' })
    .then(function (r) { return r.json().then(function (j) { return { ok: r.ok, j: j }; }); })
    .then(function (x) {
      if (!x.ok || !x.j || x.j.redemption_cap_pct == null) { LOY.redeemErr = true; }
      else { LOY.redeem = x.j; }
      loyRender();
    })
    .catch(function () { LOY.redeemErr = true; loyRender(); });
}
function loySaveRedeem() {
  if (LOY.redeemSaving) return;
  var cap = loyReadNum('loy-p-cap'), min = loyReadNum('loy-p-min');
  if (cap > 100) { loySay('The cap is a percentage of the bill, so it cannot be more than 100.', true); return; }
  LOY.redeemSaving = true;
  loySay('Saving redemption limits\u2026', false);
  fetch(window.location.origin + '/api/v1/loyalty/redeem-settings', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token },
    body: JSON.stringify({ redemption_cap_pct: cap, min_redemption_credits: min })
  }).then(function (r) {
    return r.json().then(function (j) { return { ok: r.ok, j: j }; });
  }).then(function (x) {
    LOY.redeemSaving = false;
    if (!x.ok || !x.j || x.j.redemption_cap_pct == null) {
      loySay(loySayServer(x, 'The server refused those limits.'), true); return;
    }
    LOY.redeem = x.j;
    loySay('Saved \u2014 redemptions now follow ' + x.j.redemption_cap_pct + '% of the bill, minimum '
           + x.j.min_redemption_credits + ' points.', false);
    loyRender();
  }).catch(function (e) {
    LOY.redeemSaving = false;
    loySay('Could not save the redemption limits: ' + e.message, true);
  });
}
// Renders the two enforced guardrails. THREE states, because "could not read" must never look like
// "set to 0": unread -> a loading line, failed -> says so honestly, read -> the real inputs.
function loyRedeemBlock() {
  if (LOY.redeemErr) {
    return '<div style="margin-top:10px;padding-top:8px;border-top:1px dashed #cbd5e1;font-size:12px;color:#b91c1c">'
      + 'Redemption limits could not be read right now \u2014 reload the page to try again. '
      + 'Nothing here is shown as a default, because the real numbers are unknown.</div>';
  }
  if (!LOY.redeem) {
    return '<div style="margin-top:10px;padding-top:8px;border-top:1px dashed #cbd5e1;font-size:12px;color:#64748b">'
      + 'Redemption limits \u2014 reading\u2026</div>';
  }
  var r = LOY.redeem;
  return '<div style="margin-top:10px;padding-top:8px;border-top:1px dashed #cbd5e1">'
    + '<div style="font-size:12px;font-weight:600;color:#0f172a;margin-bottom:6px">Redemption limits'
    + ' <span style="font-weight:400;color:#64748b">(applies to your whole account)</span></div>'
    + '<div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:0 12px">'
    + loyNumField('Most of a bill points can pay (%)', 'loy-p-cap', r.redemption_cap_pct,
        'The rest of the bill must be paid in money. 0 stops point redemption without stopping earning.')
    + loyNumField('Smallest redemption (points)', 'loy-p-min', r.min_redemption_credits,
        'A member cannot redeem fewer points than this.')
    + '</div>'
    + '<div style="margin-top:6px"><button class="btn btn-sm" onclick="loySaveRedeem()">Save redemption limits</button></div>'
    + '</div>';
}
function loyNumField(label, id, v, hint) {
  return '<label style="display:block;font-size:12px;color:#475569;margin:0 0 8px">' + esc(label)
    + '<input type="number" min="0" step="1" id="' + id + '" value="' + esc(String(v == null ? 0 : v)) + '"'
    + ' style="display:block;width:100%;margin-top:3px;padding:6px 8px;border:1px solid #cbd5e1;border-radius:6px;font-size:13px">'
    + (hint ? '<span style="display:block;color:#64748b;margin-top:2px">' + esc(hint) + '</span>' : '') + '</label>';
}
function loyCheck(label, id, on) {
  return '<label style="display:block;font-size:12px;color:#475569;margin:0 0 8px">'
    + '<input type="checkbox" id="' + id + '"' + (on ? ' checked' : '') + ' style="margin-right:6px">' + esc(label) + '</label>';
}
function loyPanel(p) {
  var sid = esc(String(p.id));
  return '<div style="margin-top:10px;padding:10px;border:1px dashed #cbd5e1;border-radius:8px;background:#f8fafc">'
    + '<div style="font-size:13px;font-weight:600;color:#0f172a;margin-bottom:8px">Programme settings</div>'
    + '<label style="display:block;font-size:12px;color:#475569;margin:0 0 8px">Programme name'
    + '<input type="text" id="loy-p-name" value="' + esc(p.name || '') + '" style="display:block;width:100%;margin-top:3px;padding:6px 8px;border:1px solid #cbd5e1;border-radius:6px;font-size:13px"></label>'
    + '<div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:0 12px">'
    + loyNumField('Points per check-in', 'loy-p-ppc', p.points_per_checkin)
    + loyNumField('Most check-ins a day', 'loy-p-max', p.max_checkins_per_day, '0 means no daily cap')
    + loyNumField('Points for a recorded visit', 'loy-p-ppv', p.points_per_visit)
    + loyNumField('Points for a social share', 'loy-p-ssp', p.social_share_points)
    + loyNumField('Points expire after (days)', 'loy-p-exp', p.points_expire_days, '0 means they never expire')
    + '</div>'
    + '<label style="display:block;font-size:12px;color:#475569;margin:0 0 8px">What you call the points'
    + '<input type="text" id="loy-p-cur" value="' + esc(p.currency_name || 'points') + '" style="display:block;width:100%;margin-top:3px;padding:6px 8px;border:1px solid #cbd5e1;border-radius:6px;font-size:13px"></label>'
    + '<div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:0 12px">'
    + loyNumField('Streak bonus', 'loy-p-sb', p.streak_bonus)
    + loyNumField('Streak length (days)', 'loy-p-sd', p.streak_days)
    + loyNumField('Referral bonus', 'loy-p-rb', p.referral_bonus)
    + loyNumField('Birthday bonus', 'loy-p-bb', p.birthday_bonus)
    + '</div>'
    // What each bonus is actually paid ON (2026-11-10). The birthday bonus had NO explanation and no
    // award path at all before this date: an owner could type a number here and no member could ever
    // earn it. The date it pays on is captured on the public check-in page.
    + '<p style="font-size:12px;color:#64748b;margin:-2px 0 8px">The streak bonus pays once when a member checks in on consecutive days for the streak length above. The referral bonus pays when someone joins on a member referral link. The birthday bonus pays once a year, on the check-in a member makes on their own birthday - the date is asked for on the public check-in page, and a member who never gives it never gets this bonus.</p>'
    + loyCheck('Streaks on', 'loy-p-streak', p.streak_enabled)
    + loyCheck('Status tiers on', 'loy-p-tiers', p.tiers_enabled)
    + loyCheck('Milestones on', 'loy-p-mile', p.milestones_enabled)
    + loyCheck('Programme running (un-tick to pause)', 'loy-p-active', p.is_active !== false)
    // THE REDEMPTION GUARDRAILS (2026-11-14). These two numbers are the ones the redemption path
    // REALLY applies — they live on the account, not the programme, so they cover every programme
    // this workspace runs and the block says so. Both had NO writer anywhere: the columns carried
    // their defaults (10 % / 100) so every quote answered 10 %, and an owner had no control over the
    // one setting that decides how much of a bill points can pay.
    + loyRedeemBlock()
    // THE STATUS LADDER (cron 2026-11-11). "Status tiers on" above switches the tier multiplier on,
    // and until now nothing on this console could say WHAT the tiers are: the ladder writer existed
    // (PUT /loyalty/programs/:id/status-tiers, owner-scoped) but only the operator's admin console
    // called it, so an owner who ticked the box got tiers enabled with an empty ladder — a switch
    // that did nothing and a member page with nothing to show.
    + loyLadderBlock(p)
    + '<div style="margin-top:8px"><button class="btn btn-sm" onclick="loySaveProgramme(\'' + sid + '\')">Save programme</button>'
    + ' <button class="btn btn-sm" onclick="loyEdit(\'' + sid + '\')">Cancel</button></div>'
    + '</div>';
}
function loyReadNum(id) {
  var el = document.getElementById(id);
  var v = el ? parseInt(el.value, 10) : 0;
  return (isFinite(v) && v >= 0) ? v : 0;
}
function loyReadBool(id) { var el = document.getElementById(id); return !!(el && el.checked); }

// ── THE OWNER'S STATUS LADDER (cron 2026-11-11) ───────────────────────────────────────────────────
// Rungs a member climbs by balance: name + threshold + colour + award multiplier. The server is the
// single writer (PUT /api/v1/loyalty/programs/:id/status-tiers replaces the whole ladder in one
// transaction and re-resolves every member's rung afterwards), so this editor never patches rows
// one at a time — it sends the ladder it shows and then re-reads the server's answer, exactly like
// the programme form above. Ownership is the server's job: a foreign programme id answers 404.
function loyLadderOf(id) {
  var v = LOY.ladder[id];
  // undefined = never read; an ARRAY (even empty) = the server's answer. Keeping the difference is
  // what stops an empty ladder from rendering as "still loading" for ever.
  return (v === undefined) ? null : v;
}
function loyLadderBlock(p) {
  var id = String(p.id);
  var rows = loyLadderOf(id);
  var err = LOY.ladderErr[id] || '';
  var head = '<div style="margin-top:12px;padding-top:10px;border-top:1px dashed #cbd5e1">'
    + '<div style="font-size:13px;font-weight:600;color:#0f172a;margin-bottom:4px">Status ladder</div>'
    + '<p style="font-size:12px;color:#64748b;margin:0 0 8px">The rungs a member climbs by balance. '
    + 'A rung pays its multiplier on every award while the member holds it. Leave the ladder empty and '
    + 'the &ldquo;Status tiers on&rdquo; switch above has nothing to switch on.</p>';
  if (rows === null) {
    return head
      + '<p id="loy-ladder-status" style="font-size:12px;color:' + (err ? '#b91c1c' : '#64748b') + ';margin:0 0 8px">'
      + esc(err || 'Reading the ladder\u2026') + '</p>'
      + '<div id="loy-ladder-rows"></div>'
      + '<div style="margin-top:8px"><button class="btn btn-sm" onclick="loyLadderAdd(\'' + esc(id) + '\')">Add a rung</button>'
      + ' <button class="btn btn-sm" onclick="loyLadderSave(\'' + esc(id) + '\')">Save ladder</button>'
      + ' <button class="btn btn-sm" onclick="loyLadderLoad(\'' + esc(id) + '\')">Reload</button></div></div>';
  }
  var h = head;
  if (!rows.length) {
    h += '<p style="font-size:12px;color:#b45309;margin:0 0 8px">No rungs yet — add one (for example Bronze at 0 points, Silver at 250, Gold at 1000).</p>';
  }
  h += '<div id="loy-ladder-rows">';
  for (var i = 0; i < rows.length; i++) {
    var r = rows[i] || {};
    var col = /^#[0-9a-fA-F]{6}$/.test(r.color || '') ? r.color : '#94a3b8';
    h += '<div class="loy-ladder-row" data-idx="' + i + '" style="display:grid;grid-template-columns:1.2fr 0.8fr 0.6fr 0.7fr auto;gap:6px;align-items:end;margin:0 0 6px">'
      + '<label style="font-size:11px;color:#64748b">Rung name<input class="loy-lr-name" value="' + esc(r.name || '') + '" maxlength="40" placeholder="Bronze" style="display:block;width:100%;margin-top:2px;padding:5px 7px;border:1px solid #cbd5e1;border-radius:6px;font-size:12px"></label>'
      + '<label style="font-size:11px;color:#64748b">From points<input class="loy-lr-min" type="number" min="0" step="1" value="' + esc(String(r.min_points == null ? 0 : r.min_points)) + '" style="display:block;width:100%;margin-top:2px;padding:5px 7px;border:1px solid #cbd5e1;border-radius:6px;font-size:12px"></label>'
      + '<label style="font-size:11px;color:#64748b">Colour<input class="loy-lr-color" type="color" value="' + esc(col) + '" style="display:block;width:100%;height:30px;margin-top:2px;padding:1px;border:1px solid #cbd5e1;border-radius:6px;background:#fff"></label>'
      + '<label style="font-size:11px;color:#64748b">Multiplier<input class="loy-lr-mult" type="number" min="1" max="10" step="0.1" value="' + esc(String(r.multiplier == null ? 1 : r.multiplier)) + '" style="display:block;width:100%;margin-top:2px;padding:5px 7px;border:1px solid #cbd5e1;border-radius:6px;font-size:12px"></label>'
      + '<button class="btn btn-sm" onclick="loyLadderDel(\'' + esc(id) + '\',' + i + ')" title="Remove this rung">Remove</button>'
      + '</div>';
  }
  h += '</div>';
  h += '<p id="loy-ladder-status" style="font-size:12px;color:#64748b;margin:4px 0 8px">' + esc(err) + '</p>';
  // A notice that must SURVIVE the re-read: the save handler reloads the ladder from the server,
  // which re-renders this block, so a toast written into a status node would be wiped a moment later
  // (measured: the "switch is off" sentence vanished before it could be read).
  var notice = LOY.ladderNotice[id] || '';
  if (notice) h += '<p style="font-size:12px;color:#b45309;background:#fffbeb;border:1px solid #fde68a;border-radius:6px;padding:6px 8px;margin:0 0 8px">' + esc(notice) + '</p>';
  h += '<div><button class="btn btn-sm" onclick="loyLadderAdd(\'' + esc(id) + '\')">Add a rung</button>'
    + ' <button class="btn btn-sm" onclick="loyLadderSave(\'' + esc(id) + '\')">Save ladder</button>'
    + ' <button class="btn btn-sm" onclick="loyLadderLoad(\'' + esc(id) + '\')">Reload</button></div></div>';
  return h;
}
function loyLadderReadDom(id) {
  var host = document.getElementById('loy-ladder-rows');
  if (!host) return LOY.ladderOf(id) || [];
  var out = [];
  var nodes = host.querySelectorAll('.loy-ladder-row');
  for (var i = 0; i < nodes.length; i++) {
    var n = nodes[i];
    var name = n.querySelector('.loy-lr-name');
    var min = n.querySelector('.loy-lr-min');
    var color = n.querySelector('.loy-lr-color');
    var mult = n.querySelector('.loy-lr-mult');
    out.push({
      name: name ? String(name.value || '').trim() : '',
      min_points: min ? (parseInt(min.value, 10) || 0) : 0,
      color: color ? String(color.value || '') : '',
      multiplier: mult ? (parseFloat(mult.value) || 1) : 1
    });
  }
  return out;
}
function loyLadderLoad(id) {
  LOY.ladder[id] = null;
  LOY.ladderErr[id] = '';
  fetch(window.location.origin + '/api/v1/loyalty/programs/' + encodeURIComponent(id) + '/status-tiers',
        { headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store' })
    .then(function (r) { return r.json().then(function (j) { return { ok: r.ok, j: j }; }, function () { return { ok: r.ok, j: {} }; }); })
    .then(function (x) {
      if (!x.ok) { LOY.ladderErr[id] = loySayServer(x, 'The ladder could not be read.'); }
      else { LOY.ladder[id] = (x.j && Array.isArray(x.j.tiers)) ? x.j.tiers : []; }
      loyRender();
    })
    .catch(function () { LOY.ladderErr[id] = 'The ladder could not be read — check your connection.'; loyRender(); });
}
function loyLadderAdd(id) {
  var rows = loyLadderReadDom(id);
  if (rows.length >= 8) { LOY.ladderErr[id] = 'A ladder can hold at most 8 rungs.'; LOY.ladder[id] = rows; loyRender(); return; }
  var last = rows.length ? rows[rows.length - 1] : null;
  rows.push({ name: '', min_points: last ? (Number(last.min_points || 0) + 250) : 0, color: '#94a3b8', multiplier: 1 });
  LOY.ladder[id] = rows;
  LOY.ladderErr[id] = '';
  loyRender();
}
function loyLadderDel(id, idx) {
  var rows = loyLadderReadDom(id);
  rows.splice(idx, 1);
  LOY.ladder[id] = rows;
  LOY.ladderErr[id] = '';
  loyRender();
}
function loyLadderSave(id) {
  if (LOY.ladderSaving) return;
  var rows = loyLadderReadDom(id);
  for (var i = 0; i < rows.length; i++) {
    if (!rows[i].name) { LOY.ladderErr[id] = 'Every rung needs a name — name rung ' + (i + 1) + ' or remove it.'; LOY.ladder[id] = rows; loyRender(); return; }
  }
  LOY.ladderSaving = true;
  LOY.ladderErr[id] = '';
  fetch(window.location.origin + '/api/v1/loyalty/programs/' + encodeURIComponent(id) + '/status-tiers', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token },
    body: JSON.stringify({ tiers: rows })
  }).then(function (r) {
    return r.json().then(function (j) { return { ok: r.ok, status: r.status, j: j }; }, function () { return { ok: r.ok, status: r.status, j: {} }; });
  }).then(function (x) {
    LOY.ladderSaving = false;
    if (!x.ok) {
      LOY.ladderErr[id] = loySayServer(x, 'The server refused that ladder.');
      LOY.ladder[id] = rows;
      loyRender();
      return;
    }
    LOY.ladderErr[id] = '';
    var switchedOn = loyReadBool('loy-p-tiers');
    if (rows.length && !switchedOn) {
      LOY.ladderNotice[id] = 'Ladder saved. The “Status tiers on” box above is unticked, so no member is on the ladder yet — tick it and press “Save programme”.';
    } else {
      LOY.ladderNotice[id] = rows.length ? '' : 'Ladder cleared — no member holds a status tier now.';
    }
    loyLadderLoad(id);
  }).catch(function (e) {
    LOY.ladderSaving = false;
    LOY.ladderErr[id] = 'Could not save the ladder: ' + ((e && e.message) || 'connection failed');
    loyRender();
  });
}
function loySayServer(x, fallback) {
  var j = x && x.j;
  if (j && typeof j.message === 'string' && j.message) return j.message;
  if (j && typeof j.error === 'string' && j.error) return j.error;
  return fallback;
}
function loySaveProgramme(id) {
  if (LOY.saving) return;
  var nm = document.getElementById('loy-p-name');
  var name = nm ? String(nm.value || '').trim() : '';
  if (!name) { loySay('A programme needs a name — put one in the name box.', true); return; }
  var cur = document.getElementById('loy-p-cur');
  var body = {
    name: name,
    points_per_checkin: loyReadNum('loy-p-ppc'),
    max_checkins_per_day: loyReadNum('loy-p-max'),
    points_per_visit: loyReadNum('loy-p-ppv'),
    social_share_points: loyReadNum('loy-p-ssp'),
    points_expire_days: loyReadNum('loy-p-exp'),
    streak_bonus: loyReadNum('loy-p-sb'),
    streak_days: loyReadNum('loy-p-sd'),
    referral_bonus: loyReadNum('loy-p-rb'),
    birthday_bonus: loyReadNum('loy-p-bb'),
    tiers_enabled: loyReadBool('loy-p-tiers'),
    milestones_enabled: loyReadBool('loy-p-mile'),
    streak_enabled: loyReadBool('loy-p-streak'),
    is_active: loyReadBool('loy-p-active'),
    currency_name: cur ? String(cur.value || '').trim() : 'points'
  };
  LOY.saving = true;
  loySay('Saving\u2026', false);
  fetch(window.location.origin + '/api/v1/loyalty/programs/' + encodeURIComponent(id), {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token },
    body: JSON.stringify(body)
  }).then(function (r) {
    return r.json().then(function (j) { return { ok: r.ok, j: j }; }, function () { return { ok: r.ok, j: {} }; });
  }).then(function (x) {
    LOY.saving = false;
    if (!x.ok) { loySay(loySayServer(x, 'The server refused that change.'), true); return; }
    LOY.editing = null;
    loySay('Saved — the programme runs with these numbers from the next check-in.', false);
    fetch(window.location.origin + '/api/v1/loyalty/programs',
          { headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store' })
      .then(function (r) { return r.json(); })
      .then(function (d) { LOY.programs = d; loyRender(); })
      .catch(function () { loyRender(); });
  }).catch(function (e) { LOY.saving = false; loySay('Could not save: ' + e.message, true); });
}
// MEMBERS — GET /api/v1/loyalty/members?program_id=… and GET /api/v1/loyalty/member/:id/qr.
// Both reads shipped with NO screen on any customer surface (measured 2026-11-10: the only reader
// was the operator's console), so a workspace running a loyalty programme could print a check-in QR
// and then had no way to see who joined, what they hold, or hand a member their scannable card.
// Every figure below is the server's own answer for the caller's own programme; nothing is computed
// or invented here. Ownership is enforced server-side: another account's programme is a 404.
function loyWhen(iso) {
  if (!iso) return 'never';
  try {
    var d = new Date(iso);
    if (isNaN(d.getTime())) return String(iso);
    return d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
  } catch (e) { return String(iso); }
}
function loyMembers(pid) {
  LOY.memberProgram = (LOY.memberProgram === pid) ? null : pid;
  LOY.members = LOY.members || {};
  if (!LOY.memberProgram) { loyRender(); return; }
  LOY.members[pid] = null; loyRender();
  fetch(window.location.origin + '/api/v1/loyalty/members?program_id=' + encodeURIComponent(pid), {
    headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store'
  }).then(function (r) {
    if (!r.ok) throw new Error('http ' + r.status);
    return r.json();
  }).then(function (d) { LOY.members[pid] = d; loyRender(); })
    .catch(function () { LOY.members[pid] = { failed: true, members: [], total: 0 }; loyRender(); });
}
function loyMembersPanel() {
  var pid = LOY.memberProgram;
  var box = (LOY.members || {})[pid];
  if (box === null || box === undefined) {
    return '<div style="margin-top:10px;color:#64748b;font-size:13px">Loading members\u2026</div>';
  }
  if (box.failed) {
    return '<div style="margin-top:10px;color:#b91c1c;font-size:13px">Could not load your members right now.</div>';
  }
  var rows = box.members || [];
  if (!rows.length) {
    return '<div style="margin-top:10px;color:#64748b;font-size:13px">No members yet \u2014 anyone who checks in on this programme\'s link lands here automatically.</div>';
  }
  var h = '<div style="margin-top:10px"><div style="font-size:13px;font-weight:600;color:#334155;margin-bottom:6px">Members (' + esc(dashNum(box.total || rows.length)) + ')</div>'
    + '<div style="overflow-x:auto"><table style="width:100%;border-collapse:collapse;font-size:13px">'
    + '<thead><tr style="text-align:left;color:#64748b">'
    + '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">Member</th>'
    + '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">Points</th>'
    + '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">Lifetime</th>'
    + '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">Tier</th>'
    + '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">Last check-in</th>'
    + '<th style="padding:6px 8px;border-bottom:1px solid #e2e8f0">Card</th>'
    + '</tr></thead><tbody>';
  for (var i = 0; i < rows.length; i++) {
    var m = rows[i];
    var sub = m.email || m.phone || '';
    h += '<tr>'
      + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9"><div style="color:#0f172a;font-weight:600">' + esc(m.name || 'Member') + '</div>'
      + (sub ? '<div style="color:#64748b;font-size:12px">' + esc(sub) + '</div>' : '') + '</td>'
      + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' + esc(dashNum(m.points_balance)) + '</td>'
      + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' + esc(dashNum(m.lifetime_points)) + '</td>'
      + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' + esc(m.tier_name || '\u2014') + '</td>'
      + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' + esc(loyWhen(m.last_checkin_at)) + '</td>'
      + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9"><button class="btn btn-sm" onclick="loyCard(\'' + esc(String(m.id)) + '\')">' + (LOY.cardMember === m.id ? 'Hide QR' : 'Show QR') + '</button></td>'
      + '</tr>';
    if (LOY.cardMember === m.id) {
      h += '<tr><td colspan="6" style="padding:10px;background:#f8fafc">' + loyCardBody(m.id) + '</td></tr>';
    }
  }
  h += '</tbody></table></div></div>';
  return h;
}
function loyCard(mid) {
  LOY.cardMember = (LOY.cardMember === mid) ? null : mid;
  LOY.cards = LOY.cards || {};
  if (!LOY.cardMember || LOY.cards[mid]) { loyRender(); return; }
  LOY.cards[mid] = null; loyRender();
  fetch(window.location.origin + '/api/v1/loyalty/member/' + encodeURIComponent(mid) + '/qr', {
    headers: { 'Authorization': 'Bearer ' + token }, cache: 'no-store'
  }).then(function (r) {
    if (!r.ok) throw new Error('http ' + r.status);
    return r.json();
  }).then(function (d) { LOY.cards[mid] = d; loyRender(); })
    .catch(function () { LOY.cards[mid] = { failed: true }; loyRender(); });
}
function loyCardBody(mid) {
  var c = (LOY.cards || {})[mid];
  if (c === null || c === undefined) return '<span style="color:#64748b;font-size:13px">Loading the member card\u2026</span>';
  if (c.failed) return '<span style="color:#b91c1c;font-size:13px">Could not load this member\'s card.</span>';
  if (!c.qr_svg) return '<span style="color:#64748b;font-size:13px">This member has no scannable card yet.</span>';
  return '<div style="display:flex;gap:14px;align-items:center;flex-wrap:wrap">'
    + '<div style="width:180px;height:180px;background:#fff;padding:6px;border:1px solid #e2e8f0;border-radius:8px">' + c.qr_svg + '</div>'
    + '<div style="font-size:13px;color:#475569">Show this to the member at the counter so they can be scanned.'
    + '<div style="margin-top:6px;color:#64748b;word-break:break-all">' + esc(c.qr_data || '') + '</div></div></div>';
}
function loyRender() {
  var st = document.getElementById('loy-status');
  if (st) {
    if (!LOY.status && LOY.err) { st.textContent = 'Could not load your loyalty plan right now.'; }
    else if (!LOY.status) { st.textContent = 'Loading your loyalty plan\u2026'; }
    else {
      var s = LOY.status;
      if (s.enrolled && s.plan) {
        var total = Number(s.zc_pool_total || 0), left = Number(s.zc_pool_remaining || 0);
        st.innerHTML = '<div style="font-weight:600;color:#0f172a">' + esc(s.plan) + ' plan \u2014 ' + esc(s.status || 'active') + '</div>'
          + '<div style="margin-top:4px">' + esc(dashNum(left)) + ' of ' + esc(dashNum(total)) + ' points credits left this month'
          + (s.pool_reset_date ? (', resets ' + esc(s.pool_reset_date)) : '') + '.</div>';
      } else {
        st.innerHTML = '<div style="font-weight:600;color:#0f172a">No loyalty plan is active on this workspace</div>'
          + '<div style="margin-top:4px">Pick one below and you get a monthly points credit pool to spend on customers\u2019 check-ins.</div>';
      }
    }
  }
  var pr = document.getElementById('loy-programs');
  if (pr) {
    var list = LOY.programs;
    if (list === null) {
      pr.innerHTML = LOY.err ? '' : '<div style="color:#64748b;font-size:14px">Loading your programmes\u2026</div>';
    } else {
      var items = (list && list.programs) ? list.programs : (Array.isArray(list) ? list : []);
      var h = '<div style="font-size:13px;font-weight:600;color:#334155;margin-bottom:8px">Your programmes' + ' <a href="/rules.html" target="_blank" rel="noopener" style="font-weight:500;font-size:12px;color:#7c3aed;margin-left:6px">Programme rules</a></div>';
      if (!items.length) {
        h += '<div style="color:#64748b;font-size:14px;margin-bottom:8px">No programme yet. Name one below and it appears here with its check-in link \u2014 no other console needed.</div>'
          + loyCreateForm();
      } else {
        for (var i = 0; i < items.length; i++) {
          var p = items[i];
          var url = loyCheckinUrl(p.slug || '');
          h += '<div style="border:1px solid #e2e8f0;border-radius:10px;padding:10px 12px;margin-bottom:8px">'
            + '<div style="font-weight:600;color:#0f172a">' + esc(p.name || 'Programme') + (p.is_active === false ? ' <span class="badge" style="background:#fee2e2;color:#991b1b">paused</span>' : '') + '</div>'
            + '<div style="color:#64748b;font-size:13px;margin-top:3px">' + esc(dashNum(p.points_per_checkin)) + ' ' + esc(p.currency_name || 'points') + ' per check-in'
            + (p.max_checkins_per_day ? (' \u00b7 up to ' + esc(dashNum(p.max_checkins_per_day)) + ' a day') : '') + '</div>'
            + '<div style="margin-top:6px;font-size:12px;color:#475569;word-break:break-all">' + esc(url) + '</div>'
            + '<div style="margin-top:6px"><button class="btn btn-sm" onclick="loyCopy(\'' + esc(p.slug || '') + '\')">Copy check-in link</button>'
            + ' <button class="btn btn-sm" onclick="loyMembers(\'' + esc(String(p.id)) + '\')">' + (LOY.memberProgram === p.id ? 'Hide members' : 'Members') + '</button>'
            + ' <button class="btn btn-sm" onclick="loyEdit(\'' + esc(String(p.id)) + '\')">' + (LOY.editing === p.id ? 'Close settings' : 'Edit programme settings') + '</button></div>'
            + (LOY.editing === p.id ? loyPanel(p) : '')
            + (LOY.memberProgram === p.id ? loyMembersPanel() : '')
            + '</div>';
        }
        h += '<div style="margin-top:10px"><button class="btn btn-sm" onclick="loyNewToggle()">'
          + (LOY.newOpen ? 'Cancel' : 'New programme') + '</button>'
          + (LOY.newOpen ? loyCreateForm() : '') + '</div>';
      }
      pr.innerHTML = h;
    }
  }
  var rw = document.getElementById('loy-rewards');
  if (rw) {
    if (LOY.earned === null && LOY.earnedErr) {
      rw.innerHTML = '<div style="color:#b91c1c;font-size:13px">Your customers\u2019 rewards could not be read right now \u2014 reload the page to try again.</div>';
    } else if (LOY.earned === null) {
      rw.innerHTML = '<div style="color:#64748b;font-size:14px">Loading customer rewards\u2026</div>';
    } else {
      var earns = LOY.earned;
      var hr = '<div style="font-size:13px;font-weight:600;color:#334155;margin-bottom:8px">Customer rewards'
        + (LOY.earnedPending ? ' <span class="badge" style="background:#fef3c7;color:#92400e">' + esc(dashNum(LOY.earnedPending)) + ' waiting for you</span>' : '')
        + '</div>';
      if (!earns.length) {
        hr += '<div style="color:#64748b;font-size:14px">No customer has claimed a reward yet. When one does, it appears here with Approve and Decline.</div>';
      } else {
        for (var k = 0; k < earns.length; k++) {
          var er = earns[k];
          var st2 = er.status || 'pending';
          var pend = st2 === 'pending';
          var who = er.member_name || er.member_email || 'A customer';
          hr += '<div style="border:1px solid #e2e8f0;border-radius:10px;padding:10px 12px;margin-bottom:8px;display:flex;justify-content:space-between;gap:12px;align-items:center;flex-wrap:wrap">'
            + '<div><div style="font-weight:600;color:#0f172a">' + esc(who) + ' \u2014 ' + esc(er.tier_name || 'reward') + '</div>'
            + '<div style="color:#64748b;font-size:13px">' + esc(er.program_name || '') + ' \u00b7 ' + esc(dashNum(er.points)) + ' points'
            + (er.earned_at ? (' \u00b7 ' + esc(String(er.earned_at).slice(0, 10))) : '')
            + ' \u00b7 ' + esc(pend ? 'waiting for you' : (st2 === 'approved' ? 'approved' : (st2 === 'denied' ? 'declined' : st2))) + '</div></div>'
            + (pend
                ? '<div><button class="btn btn-sm" onclick="loyRewardAct(\'' + esc(String(er.id)) + '\',\'approve\')"'
                  + (LOY.rwBusy === er.id ? ' disabled' : '') + '>Approve</button> '
                  + '<button class="btn btn-sm" onclick="loyRewardAct(\'' + esc(String(er.id)) + '\',\'deny\')"'
                  + (LOY.rwBusy === er.id ? ' disabled' : '') + '>Decline</button></div>'
                : '')
            + '</div>';
        }
      }
      rw.innerHTML = hr;
    }
  }
  var pl = document.getElementById('loy-plans');
  if (pl) {
    var plans = (LOY.plans && LOY.plans.plans) ? LOY.plans.plans : (Array.isArray(LOY.plans) ? LOY.plans : null);
    if (plans === null) { if (!LOY.err) pl.innerHTML = ''; }
    else if (!plans.length) { pl.innerHTML = ''; }
    else {
      var h2 = '<div style="font-size:13px;font-weight:600;color:#334155;margin:14px 0 8px">Loyalty plans</div>';
      // ASK THE TILL BEFORE INVITING A PURCHASE (2026-11-08). This catalogue shipped its own buy
      // button that never consulted `GET /api/v1/checkout/status`, while the workspace plan ladder
      // further down this same page already does. Measured live on this installation: three presses
      // produced three `loyalty/subscribe REFUSED: no active payment provider` lines, so the customer
      // learned the till is closed only by pressing a button that could not work. When the status
      // read says the install cannot charge, each plan offers the request path that already exists
      // (`loyFileRequest`, tagged loyalty_plan_request) instead of a purchase that must fail. A null
      // `PB.till` (failed probe) keeps the old button: a slow status call must never hide a working
      // purchase.
      var tillClosed = !!(PB.till && PB.till.upgrade_path !== 'checkout');
      if (tillClosed) {
        h2 += '<div style="color:#b45309;font-size:13px;margin:0 0 8px">Card payment is not switched '
          + 'on for this installation yet, so a loyalty plan cannot be bought from here and nothing '
          + 'will be charged. Press a plan to ask our team to switch it on for your workspace.</div>';
      }
      for (var j = 0; j < plans.length; j++) {
        var q = plans[j];
        var qslug = esc(q.slug || '');
        var act = tillClosed
          ? '<button class="btn btn-sm" data-loy-ask="' + qslug + '" onclick="loyFileRequest(\'' + qslug + '\', this)">Ask for ' + esc(q.name || q.slug) + '</button>'
          : '<button class="btn btn-sm" data-loy-buy="' + qslug + '" onclick="loySubscribe(\'' + qslug + '\')">Choose ' + esc(q.name || q.slug) + '</button>';
        h2 += '<div style="border:1px solid #e2e8f0;border-radius:10px;padding:10px 12px;margin-bottom:8px;display:flex;justify-content:space-between;gap:12px;align-items:center;flex-wrap:wrap">'
          + '<div><div style="font-weight:600;color:#0f172a">' + esc(q.name || q.slug) + '</div>'
          + '<div style="color:#64748b;font-size:13px">' + esc(loyMoney(q.monthly_price)) + ' a month \u00b7 ' + esc(dashNum(q.monthly_zc_pool || 0)) + ' points credits a month</div></div>'
          + act
          + '</div>';
      }
      pl.innerHTML = h2;
    }
  }
}

/* ── inline guide for the card this module owns (kanban t_d45a9d46) ─────────────────────
   The panel's key is the card's own anchor, so /dashboard opens the page-level entry and
   /dashboard#<card> opens that card's. Content lives here, never in the shell: deleting
   this module removes its card, its nav and its guide together. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {"loyalty-summary": {"title": "Loyalty programme", "desc": "The loyalty programme under this workspace: its status, its programmes, the rewards you offer, plan requests, the guardrails, the status ladder and your members with their points. A payout for a payment that is still pending is refused, and the refusal names the payment.", "actions": ["Create a programme and set the points a check-in earns", "Read your members and their points", "Set the status ladder and the guardrails", "Ask for the loyalty plan when this workspace's plan excludes it"], "guideHref": "https://app.incentiveswift.com/guide.html#loyalty-overview"}});
