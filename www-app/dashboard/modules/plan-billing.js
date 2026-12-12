/* IncentiveSwift customer dashboard — module `plan-billing.js` (kanban t_7c38a2cd)
 *
 * Owns: plan & billing: what the plan includes, the billing term, the plan-request state, payment history, and the upgrade/downgrade checkout return
 *
 * API calls made here: GET /api/v1/plans, GET /api/v1/support-tickets, POST /api/v1/checkout/create, GET /api/v1/checkout/status, GET /api/v1/checkout/sessions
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
  mount = document.getElementById('mount-plan-billing');
  if (mount) {
    html = "  \u003cdiv class=\"card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">Plan &amp; billing\u003c/h2>\n    \u003c!-- The plan ladder, read from the server (GET /api/v1/plans \u2014 the very catalogue the marketing\n         pricing page serves, so the console can never quote a price the site does not), with the plan\n         this workspace is ON taken from GET /api/v1/auth/me. Upgrading POSTs /api/v1/checkout/create\n         and shows the SERVER's own answer: a session URL when a payment provider is live, and\n         otherwise its refusal sentence verbatim. A price or a promise is never written in this page. -->\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 14px\">What this workspace is on, what each plan includes, and the way up. Prices are the ones your plan records carry.\u003c/p>\n    \u003cdiv id=\"pb-msg\" style=\"font-size:13px;margin:0 0 10px;color:#64748b\">\u003c/div>\n    \u003c!-- THE RETURN FROM A CHECKOUT (2026-10-29): the banner a customer sees after a payment\n         page hands them back. Filled by pbCheckoutReturn(), hidden until then. -->\n    \u003cdiv id=\"pb-return\" style=\"display:none;font-size:13.5px;line-height:1.5;margin:0 0 12px;padding:10px 12px;border-radius:8px\">\u003c/div>\n    \u003cdiv id=\"pb-current\" style=\"font-size:13.5px;color:#334155;margin:0 0 14px\">Loading your plan&hellip;\u003c/div>\n    \u003c!-- HOW TO PAY (2026-11-16). On an installation with no card provider a plan request IS the\n         buying path, so this box carries the operator's own payment words (\"Pay by bank transfer\n         to ..., reference your workspace\") from GET /api/v1/checkout/status. Hidden while it is\n         empty, so an install that has set nothing looks exactly as it did. -->\n    \u003cdiv id=\"pb-how-to-pay\" data-pb-how-to-pay=\"1\" style=\"display:none;margin:0 0 14px\">\u003c/div>\n    \u003c!-- BILLING TERM (2026-10-24). Checkout can sell either term; until this switch existed this\n         screen only ever quoted the monthly rate, so the yearly price these plan records carry could\n         not be bought from the one place a customer buys. The saving on each card is computed from\n         the two figures in the same row, never written here. -->\n    \u003cdiv id=\"pb-term\" style=\"display:flex;gap:8px;align-items:center;flex-wrap:wrap;margin:0 0 14px\">\u003c/div>\n    \u003cdiv id=\"pb-plans\" style=\"display:grid;grid-template-columns:repeat(auto-fill,minmax(210px,1fr));gap:12px\">\u003c/div>\n    \u003c!-- The customer's OWN plan requests and the team's answer (2026-10-19).\n         Until now this page could only SEND a request (POST /api/v1/support-tickets) and never read it\n         back: the customer was told \"confirm here\" and no such list existed, so the loop ended\n         silently. FunnelSwift, MissedCall and ADASwift all show the customer their request and its\n         live state; this is the same read over the app's own scoped routes\n         (GET /api/v1/support-tickets + GET /api/v1/support-tickets/:id), never a second store. -->\n    \u003cdiv id=\"pb-requests\" style=\"margin-top:16px\">\u003c/div>\n    \u003c!-- PAYMENT HISTORY (2026-11-18). What this workspace has TRIED to buy, read from the app's own\n         scoped route GET /api/v1/checkout/sessions -- the date, the amount, the currency and the\n         state are the server's own columns, never written into this page. An installation with no\n         card provider answers an empty list, and the card then says plainly that nothing has been\n         charged instead of showing a dead table. -->\n    \u003cdiv id=\"pb-billing\" style=\"margin-top:16px\">\u003c/div>\n  \u003c/div>\n";
    mount.innerHTML = html;
  }
})();

// Plan-ladder state. Declared HERE, above the boot block: `paintAccount()` (called at boot) writes
// `PB.plan`, so a declaration further down the file would throw and abort the boot.
// `term` is the billing term the customer is looking at: 'month' (the default, and the only term this
// app could sell before 2026-10-24) or 'year'.
var PB = { plans: null, plan: null, busy: false, term: 'month', till: null };

function pbAuth() { return { 'Authorization': 'Bearer ' + token }; }
function pbMsg(t, kind) {
  var m = document.getElementById('pb-msg');
  if (!m) return;
  m.style.color = (kind === 'e') ? '#dc2626' : (kind === 's' ? '#16a34a' : '#64748b');
  m.textContent = t;
}
function pbPrice(n) { return '$' + (Math.round(Number(n) * 100) / 100); }
function pbLimit(v) {
  if (v === null || v === undefined) return '\u2014';
  var n = Number(v);
  if (!isFinite(n)) return String(v);
  // A NEGATIVE limit is the plan API's own "no limit" sentinel. `GET /auth/me` hands this page
  // max_campaigns: -1, max_entries_per_month: -1 and features.max_leads/max_tags: -1 for a top tier,
  // and this line used to read those numbers out literally: the customer's own plan summary said
  // "Enterprise -- -1 campaigns - -1 entries/month - -1 leads - -1 tags" right beside a usage card that
  // said "of unlimited" (measured in Chromium on app.incentiveswift.com/dashboard/, 2026-10-28).
  // The usage card and the plan tiles already read -1 as unlimited; this is the one place that did not.
  if (n < 0) return 'Unlimited';
  return (n === 0) ? 'None' : (n >= 1000000 ? 'Unlimited' : String(n));
}
function pbPlanLimits(p) {
  if (!p) return '';
  var bits = [];
  // Counts are read as sentences ("1 campaign", not "1 campaigns") - the Free tier showed the
  // plural on a limit of one, which reads like a template that was never finished.
  function pbCt(n, one, many) { return pbLimit(n) + ' ' + (Number(n) === 1 ? one : many); }
  if (p.max_campaigns !== undefined) bits.push(pbCt(p.max_campaigns, 'campaign', 'campaigns'));
  if (p.max_entries_per_month !== undefined) bits.push(pbCt(p.max_entries_per_month, 'entry/month', 'entries/month'));
  if (p.features && typeof p.features === 'object') {
    if (p.features.max_leads !== undefined) bits.push(pbCt(p.features.max_leads, 'lead', 'leads'));
    if (p.features.max_tags !== undefined) bits.push(pbCt(p.features.max_tags, 'tag', 'tags'));
  }
  return bits.join(' \u00b7 ');
}
function pbFeatureLabel(k) {
  var m = { basic_leads: 'Basic leads', unlimited_leads: 'Unlimited leads', basic_tags: 'Basic tags',
            advanced_tags: 'Advanced tags', dual_routing: 'Dual routing', multi_tenant: 'Multi-tenant',
            white_label: 'White label', priority_support: 'Priority support' };
  return m[k] || String(k).replace(/_/g, ' ').replace(/^./, function (c) { return c.toUpperCase(); });
}
// The customer's OWN plan requests and the team's answer (2026-10-19).
// Reads the app's own SCOPED ticket routes: GET /api/v1/support-tickets answers only rows whose
// tenant (or creator) is this workspace, and GET /:id carries the message thread. Messages flagged
// is_internal are the team's private notes and are never rendered.
function pbLoadRequests() {
  var el = document.getElementById('pb-requests');
  if (!el) return;
  fetch(window.location.origin + '/api/v1/support-tickets', { headers: pbAuth(), cache: 'no-store' })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (d) {
      var list = ((d && d.tickets) || []).filter(function (t) {
        var cat = String((t && t.category) || '').toLowerCase();
        var sub = String((t && t.subject) || '').toLowerCase();
        return cat === 'billing' || sub.indexOf('plan') !== -1;
      });
      if (!list.length) { el.innerHTML = ''; return; }
      list.sort(function (a, b) { return String(b.updated_at || '').localeCompare(String(a.updated_at || '')); });
      list = list.slice(0, 5);
      var h = '<h3 style="font-size:14px;font-weight:600;color:#1e293b;margin:0 0 8px">Your plan requests</h3>'
        + '<p style="color:#64748b;font-size:12.5px;margin:0 0 10px">Our team completes these by hand. The state below is the live one, and we email you when it changes.</p>';
      for (var i = 0; i < list.length; i++) {
        (function (t) {
          h += '<div data-plan-request="' + esc(t.id) + '" style="border:1px solid #e2e8f0;border-radius:10px;padding:12px;margin-bottom:8px;background:#fff">'
            + '<div style="display:flex;justify-content:space-between;gap:10px;align-items:center">'
            + '<span style="font-size:13.5px;color:#1e293b">' + esc(t.subject || 'Plan request') + '</span>'
            + '<span style="display:flex;align-items:center;gap:8px;white-space:nowrap">'
            + '<span class="badge" data-request-state="' + esc(t.status || 'open') + '">' + esc(String(t.status || 'open').replace(/_/g, ' ')) + '</span>'
            // Withdraw (cron 2026-10-27): a plan request this workspace filed can be taken back
            // while it is still open. Shown only while it can succeed -- an applied switch or a
            // closed request keeps its record, and an ordinary ticket is never erasable here.
            + ((t.plan_slug && !t.plan_applied_at
                && String(t.status || 'open').toLowerCase() !== 'resolved'
                && String(t.status || 'open').toLowerCase() !== 'closed')
                ? '<button class="btn btn-sm" data-withdraw="' + esc(t.id) + '"'
                  + ' data-withdraw-name="' + esc(t.plan_name || pbPlanName(t.plan_slug) || t.plan_slug) + '"'
                  + ' onclick="pbWithdrawRequest(this)">Withdraw</button>'
                : '')
            + '</span>'
            + '</div>'
            + ((t.plan_slug || t.plan_name)
                ? '<div data-request-plan="' + esc(t.plan_slug || '') + '" style="font-size:12px;color:#475569;margin-top:6px">Plan asked for: <strong>'
                    + esc(t.plan_name || pbPlanName(t.plan_slug) || t.plan_slug) + '</strong>'
                    + (t.plan_applied_at ? ' <span style="color:#047857">\u2014 this workspace is on it now</span>' : '')
                  + '</div>'
                : '')
            + '<div data-request-reply="' + esc(t.id) + '" style="font-size:12.5px;color:#334155;margin-top:6px;display:none"></div>'
            + '</div>';
          fetch(window.location.origin + '/api/v1/support-tickets/' + encodeURIComponent(t.id), { headers: pbAuth(), cache: 'no-store' })
            .then(function (r) { return r.ok ? r.json() : null; })
            .then(function (td) {
              var msgs = (td && td.messages) || [];
              var last = null;
              for (var m = 0; m < msgs.length; m++) {
                if (!msgs[m] || msgs[m].is_internal) continue;   // private notes stay private
                last = msgs[m];
              }
              var box = document.querySelector('[data-request-reply="' + t.id + '"]');
              if (box && last && last.body) {
                box.style.display = 'block';
                box.innerHTML = '<div style="background:#f8fafc;border-left:3px solid #6366f1;padding:8px 10px;border-radius:0 6px 6px 0;white-space:pre-wrap">'
                  + esc(String(last.body)) + '</div>';
              }
            }).catch(function () {});
        })(list[i]);
      }
      el.innerHTML = h;
    }).catch(function () { el.innerHTML = ''; });
}
// ── PAYMENT HISTORY (2026-11-18) ────────────────────────────────────────────────────────────
// Every other buying surface in this app tells the customer what they asked for (pbLoadRequests)
// but nothing told them what they had TRIED to pay for. `GET /api/v1/checkout/sessions` is the
// app's own scoped read of those attempts (account-scoped on the server, so this can only ever
// show our own rows). ADASwift has shown this card for weeks; this is the same read on this app.
// Nothing is computed here: the amount, its currency, the provider and the state are the row's
// own values, and an unknown state is printed rather than guessed at.
function pbBillingState(v) {
  var s = String(v || '').trim().toLowerCase();
  var map = { paid: 'Paid', completed: 'Paid', succeeded: 'Paid',
              payment_link: 'Payment page opened', pending: 'Waiting for payment',
              created: 'Waiting for payment', open: 'Waiting for payment',
              failed: 'Did not go through', cancelled: 'Cancelled', canceled: 'Cancelled',
              expired: 'Expired', refunded: 'Refunded' };
  if (map[s]) return map[s];
  return s ? s.replace(/_/g, ' ') : '\u2014';
}
function pbBillingThrough(v, railLabel) {
  // THE PROVIDER IS INVISIBLE (David, 2026-12-11): the customer reads the RAIL they chose — "Credit
  // card" or "PayPal" — never the gateway's brand, on the receipt as much as at the till.
  if (railLabel) return railLabel;
  var s = String(v || '').trim().toLowerCase();
  if (!s) return '\u2014';
  if (s === 'payment_link') return 'Your own payment page';
  if (s === 'paypal') return 'PayPal';
  // A refused attempt names no gateway (`none`): it reached no till choice, so it must not be
  // dressed up as a card sale in the history.
  if (s === 'none') return '\u2014';
  if (s === 'stripe' || s === 'nmi' || s === 'epi' || s === 'edi') return 'Credit card';
  return s.replace(/_/g, ' ');
}
function pbBillingWhen(v) {
  var s = String(v || '').trim();
  if (!s) return '\u2014';
  var d = new Date(s);
  if (isNaN(d.getTime())) return s;
  return d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
}
function pbLoadBilling() {
  var el = document.getElementById('pb-billing');
  if (!el) return;
  fetch(window.location.origin + '/api/v1/checkout/sessions', { headers: pbAuth(), cache: 'no-store' })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (d) {
      var rows = (d && (d.items || d.sessions)) || [];
      var h = '<h3 style="font-size:14px;font-weight:600;color:#1e293b;margin:0 0 8px">Payment history</h3>';
      if (!rows.length) {
        el.innerHTML = h + '<p style="color:#64748b;font-size:12.5px;margin:0">Nothing has been charged on this workspace yet. When a plan is bought or a payment is attempted, it appears here with its date, amount and outcome.</p>';
        return;
      }
      h += '<p style="color:#64748b;font-size:12.5px;margin:0 0 10px">Newest first. The amount and the outcome are the ones the payment record carries.</p>'
        + '<div style="overflow-x:auto"><table style="width:100%;border-collapse:collapse;font-size:13px">'
        + '<thead><tr>'
        + '<th style="text-align:left;padding:6px 8px;border-bottom:1px solid #e2e8f0;color:#475569;font-weight:600">Date</th>'
        + '<th style="text-align:left;padding:6px 8px;border-bottom:1px solid #e2e8f0;color:#475569;font-weight:600">What for</th>'
        + '<th style="text-align:left;padding:6px 8px;border-bottom:1px solid #e2e8f0;color:#475569;font-weight:600">Amount</th>'
        + '<th style="text-align:left;padding:6px 8px;border-bottom:1px solid #e2e8f0;color:#475569;font-weight:600">How you paid</th>'
        + '<th style="text-align:left;padding:6px 8px;border-bottom:1px solid #e2e8f0;color:#475569;font-weight:600">What happened</th>'
        + '</tr></thead><tbody>';
      for (var i = 0; i < rows.length; i++) {
        var s2 = rows[i] || {};
        var cur = String(s2.price_currency || s2.currency || '').toUpperCase();
        var amt = (s2.price_amount !== undefined && s2.price_amount !== null) ? s2.price_amount : s2.amount;
        var money = (amt === undefined || amt === null || amt === '') ? '\u2014'
          : ((cur === 'USD' || !cur) ? pbPrice(amt) : String(amt) + ' ' + cur);
        var amtLine = esc(money);
        // THE DISCOUNT THE BUYER GOT, beside the amount. The row carries the exact cents; this is
        // the "what did the PayPal customer pay and why" answer on the customer's own screen.
        if (s2.discount_cents && s2.list_amount_cents) {
          amtLine += '<div style="font-size:11.5px;color:#16a34a">list ' + pbPrice(Number(s2.list_amount_cents) / 100)
            + ' \u2014 ' + pbPrice(Number(s2.discount_cents) / 100) + ' off</div>';
        }
        h += '<tr data-billing-row="' + esc(s2.id || '') + '">'
          + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' + esc(pbBillingWhen(s2.created_at)) + '</td>'
          + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' + esc(s2.description || s2.purchasable_type || 'Plan') + '</td>'
          + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' + amtLine + '</td>'
          + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' + esc(pbBillingThrough(s2.payment_provider || s2.provider_type, s2.rail_label)) + '</td>'
          + '<td style="padding:6px 8px;border-bottom:1px solid #f1f5f9">' + esc(pbBillingState(s2.status)) + '</td>'
          + '</tr>';
      }
      el.innerHTML = h + '</tbody></table></div>';
    })
    .catch(function () { el.innerHTML = ''; });
}
// Withdraw a plan request this workspace filed (cron 2026-10-27). The server permits it only on
// our OWN request while it is still open, and it answers a sentence when it refuses; the row leaves
// the team's queue, nothing was charged, and the customer can ask again.
function pbWithdrawRequest(btn) {
  var id = btn && btn.getAttribute('data-withdraw');
  if (!id) return;
  var name = String(btn.getAttribute('data-withdraw-name') || '').trim();
  if (!window.confirm('Withdraw the request' + (name ? ' for ' + name : '') + '? Nothing has been charged, and you can ask again later.')) return;
  btn.disabled = true;
  fetch(window.location.origin + '/api/v1/support-tickets/' + encodeURIComponent(id), {
    method: 'DELETE', headers: pbAuth(), cache: 'no-store'
  }).then(function (r) {
    return r.json().catch(function () { return {}; }).then(function (d) { return { ok: r.ok, d: d || {} }; });
  }).then(function (res) {
    if (!res.ok) {
      btn.disabled = false;
      pbMsg(res.d.error || 'We could not withdraw that request.', 'e');
      return;
    }
    pbMsg('That request is withdrawn. Nothing was charged, and you can ask again any time.', 's');
    pbLoadRequests();
  }).catch(function () {
    btn.disabled = false;
    pbMsg('We could not reach the server. Try again in a moment.', 'e');
  });
}
// ── THE RETURN FROM A CHECKOUT (2026-10-29) ──────────────────────────────────────────────
// `pbUpgrade` hands the customer to a payment page and this page is where they come back:
// `success_url`/`cancel_url` both point at /dashboard/ with a `checkout=` flag. Until now NOTHING
// read that flag, so a customer who had just paid saw the same old plan and not one word about it —
// indistinguishable from a payment that failed, which invites a second payment. It also never said
// anything on the way OUT: the payment-link arm redirects instantly, so a customer sent to a hosted
// page is not told that this installation switches the plan by hand and cannot see the payment.
// Two arms, both read from what the code itself wrote (the query flag, or the hand-off marker set
// just before the redirect) — never guessed.
function pbCheckoutReturn() {
  var box = document.getElementById('pb-return');
  if (!box) return;
  var flag = null;
  try { flag = new URLSearchParams(window.location.search).get('checkout'); } catch (e) { flag = null; }
  var handoff = null;
  try { handoff = sessionStorage.getItem('is_checkout_handoff'); } catch (e) { handoff = null; }
  var note = null, fg = '#065f46', bg = '#ecfdf5', bd = '#a7f3d0';
  if (flag === 'success') {
    note = 'Payment received \u2014 thank you. The payment page took the payment; the plan on this '
         + 'workspace is switched by the team that runs this installation, and you will get an email '
         + 'when it is on. Nothing else is needed from you, so please do not pay twice.';
  } else if (flag === 'cancelled') {
    note = 'Checkout cancelled \u2014 nothing was charged. You can pick a plan again at any time.';
    fg = '#92400e'; bg = '#fffbeb'; bd = '#fcd34d';
  } else if (handoff) {
    note = 'You were sent to our payment page for the ' + handoff + ' plan. If you completed the '
         + 'payment, the team switches this workspace onto it by hand and you will get an email when '
         + 'it is on \u2014 the plan below will NOT change by itself, so do not pay twice.';
    fg = '#1e40af'; bg = '#eff6ff'; bd = '#bfdbfe';
  }
  if (handoff) { try { sessionStorage.removeItem('is_checkout_handoff'); } catch (e) {} }
  if (!note) return;
  box.style.display = 'block';
  box.style.color = fg; box.style.background = bg; box.style.border = '1px solid ' + bd;
  box.textContent = note;
  var see = document.createElement('button');
  see.type = 'button'; see.textContent = 'See my plan requests';
  see.style.cssText = 'margin-left:10px;font-size:12px;padding:3px 8px;border:1px solid #cbd5e1;background:#fff;border-radius:6px;cursor:pointer';
  see.onclick = function () { var r = document.getElementById('pb-requests'); if (r) r.scrollIntoView({ behavior: 'smooth', block: 'start' }); };
  box.appendChild(see);
  var no = document.createElement('button');
  no.type = 'button'; no.textContent = 'Dismiss';
  no.style.cssText = 'margin-left:8px;font-size:12px;padding:3px 8px;border:0;background:transparent;color:#64748b;cursor:pointer;text-decoration:underline';
  no.onclick = function () { box.style.display = 'none'; };
  box.appendChild(no);
  // Clear the flag from the address bar so a reload (or a bookmark of this URL) never repeats a
  // message about a payment the customer has already read.
  try {
    var u = new URL(window.location.href);
    u.searchParams.delete('checkout');
    window.history.replaceState({}, '', u.pathname + (u.search || '') + (u.hash || ''));
  } catch (e) {}
}
function pbLoad() {
  // THE PRE-FLIGHT ANSWER (2026-11-07): ask the till whether this installation can take money
  // at all BEFORE any plan card offers a purchase. `upgrade_path` decides what the button SAYS
  // and which path a press takes. A failed probe leaves PB.till null and every card as it was,
  // so a network blip can never hide the ladder.
  fetch(window.location.origin + '/api/v1/checkout/status', { headers: pbAuth(), cache: 'no-store' })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (s) { PB.till = s || null; if (PB.plans) pbRender(); if (typeof loyRender === 'function' && LOY.plans) loyRender(); })
    .catch(function () { PB.till = null; });
  fetch(window.location.origin + '/api/v1/plans', { cache: 'no-store' })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (d) {
      var list = (d && (d.plans || d.data)) || [];
      list = list.filter(function (p) { return p && p.is_active !== false; });
      list.sort(function (a, b) { return Number(a.monthly_price || 0) - Number(b.monthly_price || 0); });
      PB.plans = list;
      pbRender();
      pbLoadRequests();
      pbLoadBilling();
    })
    .catch(function () { pbMsg('Could not load the plan list right now.', 'e'); });
}
// ── BILLING TERM (2026-10-24) ────────────────────────────────────────────────────────────────
// `POST /api/v1/checkout/create` takes an optional `billing_cycle` ("month" default, "year" for the
// yearly price each plan record carries), and `GET /api/v1/plans` now publishes `annual_price` from
// the same precedence checkout charges. This switch is the only place a customer chooses it: before
// it existed the screen quoted the monthly rate only, so the yearly offer in the plan records could
// not be bought from the surface where a customer actually buys.
function pbTermBtn(v, label) {
  var on = (PB.term === v);
  return '<button type="button" class="btn btn-sm" data-pb-term="' + v + '" style="' +
    (on ? 'font-weight:600;' : 'background:#fff;color:#475569;border:1px solid #e2e8f0;') + '">' +
    label + '</button>';
}
function pbSetTerm(v) {
  if (v === PB.term) return;
  PB.term = v;
  pbRender();
}
function pbTermBar() {
  var el = document.getElementById('pb-term');
  if (!el) return;
  el.innerHTML = '<span style="font-size:13px;color:#64748b">Billing term:</span>'
    + pbTermBtn('month', 'Monthly')
    + pbTermBtn('year', 'Yearly');
  var bs = el.querySelectorAll('[data-pb-term]');
  for (var i = 0; i < bs.length; i++) {
    bs[i].addEventListener('click', function () { pbSetTerm(this.getAttribute('data-pb-term')); });
  }
}

function pbRender() {
  var cur = PB.plan || {};
  var curSlug = cur.slug || '';
  // ── HOW TO PAY (2026-11-16) ─────────────────────────────────────────────────────────────────
  // The operator's own payment words, as published by GET /api/v1/checkout/status. Painted only
  // when he has written some: an empty field leaves the box hidden and the screen exactly as it
  // was. This is the last step of the buying path on an install with no card provider.
  var payEl = document.getElementById('pb-how-to-pay');
  if (payEl) {
    var pay = String((PB.till && PB.till.payment_instructions) || '').trim();
    if (!pay) {
      payEl.style.display = 'none';
      payEl.innerHTML = '';
    } else {
      payEl.style.display = 'block';
      payEl.innerHTML = '<div style="border:1px solid #bfdbfe;background:#eff6ff;border-radius:10px;padding:12px 14px">'
        + '<div style="font-weight:600;color:#1e3a8a;margin:0 0 6px">How to pay now</div>'
        + '<div style="white-space:pre-wrap;font-size:13.5px;line-height:1.5;color:#1e293b" data-pb-pay-text="1">' + esc(pay) + '</div>'
        + '<div style="font-size:12.5px;color:#475569;margin-top:8px">Ask for a plan above and the same words are emailed to you. Nothing is charged until a person on the team confirms your payment.</div>'
        + '</div>';
    }
  }
  var curEl = document.getElementById('pb-current');
  if (curEl) {
    if (PB.assigned === false) {
      // The workspace holds no plan tier: say so, and name the tier its limits come from (the app's
      // own gates bound it with that one) instead of printing a level it is not on.
      curEl.innerHTML = 'Your plan: <span class="badge" style="background:#fef3c7;color:#92400e">No plan chosen yet</span>'
        + (PB.effectiveName ? ' <span style="color:#64748b">\u2014 this workspace runs on ' + esc(PB.effectiveName) + ' until a plan is chosen</span>' : '');
    } else {
      // No invention: an unread plan shows a dash, never the word Free.
      curEl.innerHTML = 'Your plan: <span class="badge">' + esc(cur.name || curSlug || '\u2014') + '</span>'
        + (pbPlanLimits(cur) ? ' <span style="color:#64748b">\u2014 ' + esc(pbPlanLimits(cur)) + '</span>' : '');
    }
  }
  pbTermBar();
  var wrap = document.getElementById('pb-plans');
  if (!wrap) return;
  // What a press will ACTUALLY do, decided before it is pressed (2026-11-07). 'checkout' keeps
  // the familiar verb; a plan carrying a hosted page says so; an installation that can take no
  // money at all offers the plan REQUEST instead of a purchase it would refuse.
  var tillPath = (PB.till && PB.till.upgrade_path) || 'checkout';
  var plans = PB.plans || [];
  if (!plans.length) { wrap.innerHTML = '<div style="color:#64748b;font-size:13px">No plans are published yet.</div>'; return; }
  var curPrice = null;
  for (var ci = 0; ci < plans.length; ci++) {
    if ((plans[ci].slug || '') === curSlug) { curPrice = Number(plans[ci].monthly_price || 0); break; }
  }
  var h = '';
  for (var i = 0; i < plans.length; i++) {
    var p = plans[i];
    var isCur = (p.slug || '') === curSlug;
    var price = Number(p.monthly_price || 0);
    var annual = Number(p.annual_price === null || p.annual_price === undefined ? 0 : p.annual_price);
    // The yearly card is shown only for a tier that HAS a yearly price. A $0 tier has no term at all.
    var yearlyHere = (PB.term === 'year' && price > 0 && annual > 0);
    var amount = yearlyHere ? annual : price;
    var feats = (p.features && p.features.length) ? p.features : [];
    var fh = '';
    for (var j = 0; j < feats.length && j < 6; j++) { fh += '<li style="padding:2px 0">' + esc(pbFeatureLabel(feats[j])) + '</li>'; }
    // A card that silently stopped at six items read as if the higher tier added almost
    // nothing (Pro carries 17 features, Enterprise more), so the leftover count is stated.
    if (feats.length > 6) { fh += '<li style="padding:2px 0;color:#64748b">+ ' + (feats.length - 6) + ' more in this plan</li>'; }
    // The move is named by DIRECTION, never by "has a price": a customer on Enterprise was
    // reading "Upgrade to Pro" for a cheaper plan (a downgrade), and pressing it filed an
    // "Upgrade request" ticket. curPrice is the catalogue row of the plan they are ON.
    var dir = (curPrice === null || price === curPrice) ? 'switch' : (price > curPrice ? 'up' : 'down');
    var verb = (dir === 'up') ? 'Upgrade to ' : (dir === 'down' ? 'Downgrade to ' : 'Switch to ');
    var btnStyle = (dir === 'up') ? '' : 'background:#64748b';
    // THE TWO RAILS, as the server priced them (ARCHITECTURE 4.17, 2026-12-12). `pricing.monthly|yearly`
    // carries list_cents / card_cents / paypal_cents / discount_cents — exact integer cents derived
    // once in `billing::rails`. This page prints the numbers it was given and does no money
    // arithmetic of its own, so a button and the charge behind it can never differ. A rail is
    // offered only when the server says it can take money.
    var rails = (PB.till && PB.till.rails) || {};
    var cardRail = !!(rails.card && rails.card.available);
    var paypalRail = !!(rails.paypal && rails.paypal.available);
    var discCopy = (PB.till && PB.till.discount_copy) || '5% off when you pay by card';
    var railPricing = (p.pricing && (yearlyHere ? p.pricing.yearly : p.pricing.monthly)) || null;
    var cardCents = railPricing ? Number(railPricing.card_cents) : Math.round(amount * 100);
    var listCents = (railPricing && railPricing.list_cents !== null && railPricing.list_cents !== undefined) ? Number(railPricing.list_cents) : null;
    var discCents = (railPricing && railPricing.discount_cents) ? Number(railPricing.discount_cents) : 0;
    var paypalCents = (railPricing && railPricing.paypal_cents !== null && railPricing.paypal_cents !== undefined) ? Number(railPricing.paypal_cents) : listCents;
    var pressVerb = verb;
    var pressPath = 'checkout';
    if (tillPath === 'request') { pressVerb = 'Request '; pressPath = 'request'; }
    else if (tillPath === 'payment_link') {
      // PER PLAN, not per installation (2026-11-13). The till's `upgrade_path` is decided once for
      // the whole install (any sellable plan flips it to `payment_link`), so a plan carrying NO
      // hosted page was labelled "Open payment page for X" too — and pressing it filed a request
      // instead. The catalogue now publishes each plan's own `purchase_url`, so the promise on the
      // button matches what the press will do.
      if (p.purchase_url) { pressVerb = 'Open payment page for '; pressPath = 'payment_link'; }
      else { pressVerb = 'Request '; pressPath = 'request'; }
    }
    var action;
    if (isCur) {
      action = '<div style="margin-top:10px;font-size:12.5px;color:#047857;font-weight:600">This is your plan</div>';
    } else if (price <= 0) {
      // A $0 plan is not purchasable: checkout refuses it by name ("That plan costs nothing").
      action = '<div data-pb-free-plan="' + esc(p.slug || '') + '" style="margin-top:10px;font-size:12.5px;color:#475569;font-weight:600">Free plan \u2014 nothing to pay</div>';
    } else if (PB.term === 'year' && annual <= 0) {
      // A yearly ask on a tier with no yearly price is refused by the server BY NAME; the button is
      // never offered, so nobody can be sold a term this tier does not have.
      action = '<div data-pb-no-yearly="' + esc(p.slug || '') + '" style="margin-top:10px;font-size:12.5px;color:#475569">Yearly price not set for this tier \u2014 choose <strong>Monthly</strong>.</div>';
    } else if (pressPath === 'checkout' && (cardRail || paypalRail)) {
      // ONE BUTTON PER RAIL THAT CAN TAKE MONEY. The amount on each is the server's number for that
      // rail, and the rail travels with the press — never a cookie, never a default.
      var slugAttr = esc(p.slug || '');
      var base = ' data-pb-upgrade="' + slugAttr + '" data-pb-term="' + (yearlyHere ? 'year' : 'month') + '"'
        + ' data-pb-id="' + esc(p.id || '') + '" data-pb-name="' + esc(p.name || p.slug) + '"'
        + ' data-pb-dir="' + dir + '" data-pb-path="checkout"';
      var btnsHtml = '';
      // Label from the server's own rail copy ("Credit card" / "PayPal") — never a gateway name.
      var cardLabel = esc((rails.card && rails.card.label) || 'Credit card');
      var paypalLabel = esc((rails.paypal && rails.paypal.label) || 'PayPal');
      if (cardRail) {
        btnsHtml += '<button class="btn btn-sm" style="margin-top:10px" data-pb-rail="card" data-pb-price="'
          + (cardCents / 100) + '"' + base + '>' + esc(pressVerb) + esc(p.name || p.slug)
          + ' \u2014 ' + cardLabel + ' ' + pbPrice(cardCents / 100) + '</button>';
      }
      if (paypalRail) {
        btnsHtml += '<button class="btn btn-sm" style="margin-top:6px;background:#64748b" data-pb-rail="paypal" data-pb-price="'
          + (paypalCents / 100) + '"' + base + '>'
          + esc(pressVerb) + esc(p.name || p.slug)
          + ' \u2014 ' + paypalLabel + ' ' + pbPrice(paypalCents / 100) + '</button>';
      }
      action = btnsHtml;
    } else {
      action = '<button class="btn btn-sm" style="margin-top:10px;' + btnStyle + '" data-pb-upgrade="' + esc(p.slug || '') + '" data-pb-price="' + amount + '" data-pb-term="' + (yearlyHere ? 'year' : 'month') + '" data-pb-id="' + esc(p.id || '') + '" data-pb-name="' + esc(p.name || p.slug) + '" data-pb-dir="' + dir + '" data-pb-path="' + pressPath + '">' + pressVerb + esc(p.name || p.slug) + '</button>';
    }
    // The price block, from the rail numbers declared above (ARCHITECTURE 4.17, 2026-12-12). One
    // declaration per rail per card: the same figures price the buttons and the headline, so the
    // number pressed is always the number printed.
    var per = yearlyHere ? '/year' : '/mo';
    var headlineCents = (cardRail || !paypalRail) ? cardCents : paypalCents;
    var priceHtml = '<div style="font-size:22px;font-weight:700;color:#1e293b;margin:6px 0">'
      + pbPrice(headlineCents / 100)
      + '<span style="font-size:12px;font-weight:400;color:#64748b">' + per + '</span></div>';
    if (discCents > 0 && listCents !== null) {
      // The two numbers side by side: what PayPal pays, and the discount the card buyer gets off it.
      priceHtml += '<div style="margin:-2px 0 8px;font-size:12px;color:#16a34a;font-weight:600">'
        + esc(discCopy) + ' \u2014 list ' + pbPrice(listCents / 100) + '</div>';
    }
    if (paypalRail && paypalCents !== null) {
      priceHtml += '<div style="margin:-4px 0 8px;font-size:12px;color:#475569">'
        + esc((rails.paypal && rails.paypal.label) || 'PayPal') + ' '
        + pbPrice(paypalCents / 100) + per + '</div>';
    }
    if (yearlyHere) {
      var yearCents = Math.round(amount * 100);
      var freeMonths = Math.round(((cardCents * 12) - yearCents) / cardCents);
      var saving = (freeMonths >= 1)
        ? (freeMonths + ' month' + (freeMonths === 1 ? '' : 's') + ' free')
        : (pbPrice(((cardCents * 12) - yearCents) / 100) + ' off a year');
      priceHtml += '<div style="margin:-4px 0 8px;font-size:12px;color:#16a34a;font-weight:600">'
        + pbPrice(yearCents / 1200) + '/mo \u2014 ' + esc(saving) + '</div>';
    } else if (PB.term === 'year' && price > 0) {
      priceHtml += '<div style="margin:-4px 0 8px;font-size:12px;color:#64748b">Monthly only \u2014 this tier has no yearly price</div>';
    }
    h += '<div style="border:1px solid #e2e8f0;border-radius:10px;padding:14px;background:#fff">'
      + '<div style="font-weight:600;color:#1e293b">' + esc(p.name || p.slug) + '</div>'
      + priceHtml
      + '<ul style="list-style:none;padding:0;margin:0;font-size:13px;color:#475569">' + fh + '</ul>'
      + action + '</div>';
  }
  if (tillPath === 'request') {
    h = '<div data-till="request" style="border:1px solid #fde68a;background:#fffbeb;color:#92400e;'
      + 'border-radius:10px;padding:10px 12px;font-size:13px;line-height:1.5;margin:0 0 12px">'
      + 'Upgrades are not open on this installation yet, so nothing here can charge you. Pressing a '
      + 'plan records your request, and the team switches your workspace onto it.'
      + '</div>' + h;
  }
  wrap.innerHTML = h;
  var btns = wrap.querySelectorAll('[data-pb-upgrade]');
  for (var k = 0; k < btns.length; k++) {
    btns[k].addEventListener('click', function () {
      var dir = this.getAttribute('data-pb-dir');
      var name = this.getAttribute('data-pb-name') || this.getAttribute('data-pb-upgrade');
      // On an installation that cannot take money a press is the plan REQUEST (2026-11-07):
      // the ticket route the operator's queue resolves, with no refusal in the customer's way.
      if (this.getAttribute('data-pb-path') === 'request') {
        pbRequest(this.getAttribute('data-pb-upgrade'), Number(this.getAttribute('data-pb-price')), this, null, this.getAttribute('data-pb-term'));
        return;
      }
      if (dir === 'down' && !window.confirm('Move this workspace down to the ' + name + ' plan? You keep access until the change is made, then the lower plan applies.')) return;
      pbUpgrade(this.getAttribute('data-pb-upgrade'), Number(this.getAttribute('data-pb-price')), this.getAttribute('data-pb-id'), name, this.getAttribute('data-pb-term'), this.getAttribute('data-pb-rail'));
    });
  }
}
function pbPlanName(slug) {
  var list = PB.plans || [];
  for (var i = 0; i < list.length; i++) { if ((list[i].slug || '') === slug) return list[i].name || slug; }
  return slug || 'this';
}
// The upgrade request path (added 2026-10-18): a support ticket, the same path the admin console's
// own Plan screen names. Nothing here promises a price change; the operator performs the switch.
function pbAsk(slug, price, detail) {
  var m = document.getElementById('pb-msg');
  if (!m) return;
  var name = pbPlanName(slug);
  m.style.color = '#334155';
  m.innerHTML = 'Checkout is not open for this workspace yet, so our team completes the switch for you.'
    + ' <button class="btn btn-sm" id="pb-ask-btn" style="margin-left:6px">Request the '
    + esc(name) + ' plan</button>';
  var btn = document.getElementById('pb-ask-btn');
  if (btn) btn.addEventListener('click', function () { pbRequest(slug, price, btn, null, PB.term); });
}
function pbRequest(slug, price, btn, onFail, term) {
  if (PB.busy) return;
  PB.busy = true;
  var name = pbPlanName(slug);
  // The term travels with the ask: a request for a YEARLY plan must read as one in the operator's
  // queue, or the invoice gets raised at the monthly rate. `term` defaults to the switch's own state.
  var t = (term === 'year') ? 'year' : 'month';
  if (btn) { btn.disabled = true; btn.textContent = 'Sending\u2026'; }
  fetch(window.location.origin + '/api/v1/support-tickets', {
    method: 'POST',
    headers: Object.assign({ 'Content-Type': 'application/json' }, pbAuth()),
    body: JSON.stringify({
      subject: pbMoveWord(slug) + ' request: ' + name + ' plan' + (t === 'year' ? ' (yearly)' : ''),
      description: 'This workspace asked to move to the ' + name + ' plan ($' + price + '/' + t + ') from'
        + ' the dashboard. Self-serve checkout is not open yet, so the switch has to be made by the team.',
      priority: 'normal',
      category: 'billing',
      // WHERE this ticket came from (2026-10-20). On this install no payment provider is stored, so
      // this row IS the buying path: the operator's Plan requests view reads exactly this value, and
      // without it a request to hand over money sat in the support queue indistinguishable from a
      // question. The server stores it as `source` alongside the ordinary text fields.
      source: 'plan_request',
      // WHICH plan, as a catalogue slug (cron 2026-10-20). Before this the plan existed only as
      // words inside the subject, so the operator's Resolve closed the request and told the
      // customer it was handled while the workspace stayed on Free. The server validates this
      // against its own plan catalogue (an unknown or free plan is refused with a sentence) and
      // switches the workspace onto it when the request is resolved.
      plan_slug: slug
    })
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = null; try { d = JSON.parse(t); } catch (e) {}
      PB.busy = false;
      if (r.ok) {
        // The receipt is best-effort on the server, so the promise is only made when the server
        // says it actually queued one (`acknowledged`, cron 2026-10-20). Before this the customer
        // was never told any copy was coming, because none was ever sent.
        // A press that lands on an OPEN request for the same plan is answered with that request, not
        // a twin (the server refuses the duplicate, cron 2026-10-21). Saying "Request sent" again
        // would read as if the earlier press had been lost, so the sentence names the open request.
        pbMsg((d && d.already_open)
          ? 'You already have an open request for the ' + name + ' plan \u2014 our team is on it, and its live status is listed below.'
          : 'Request sent \u2014 our team will switch this workspace to ' + name + ' and confirm here.'
            + ((d && d.acknowledged) ? ' We have emailed you a copy of this request.' : ''), 's');
        pbLoadRequests();   // the new request must appear (and its live state) without a reload
        return;
      }
      if (btn) { btn.disabled = false; btn.textContent = 'Request the ' + name + ' plan'; }
      if (onFail) { onFail(); return; }
      pbMsg('The request could not be sent' + ((d && d.message) ? ': ' + d.message : ' (error ' + r.status + ')') + '. Please try again.', 'e');
    });
  }).catch(function (e) {
    PB.busy = false;
    if (btn) { btn.disabled = false; btn.textContent = 'Request the ' + name + ' plan'; }
    if (onFail) { onFail(); return; }
    pbMsg((e && e.message) || 'The request could not be sent.', 'e');
  });
}
// 'Upgrade' / 'Downgrade' / 'Plan change' — decided from the catalogue, so the ticket the
// customer files says what they actually asked for.
function pbMoveWord(slug) {
  var list = PB.plans || [];
  var curSlug = (PB.plan && PB.plan.slug) || '';
  var curP = null, wantP = null;
  for (var i = 0; i < list.length; i++) {
    if ((list[i].slug || '') === curSlug) curP = Number(list[i].monthly_price || 0);
    if ((list[i].slug || '') === slug) wantP = Number(list[i].monthly_price || 0);
  }
  if (curP === null || wantP === null || wantP === curP) return 'Plan change';
  return wantP > curP ? 'Upgrade' : 'Downgrade';
}
function pbUpgrade(slug, price, planId, name, term, rail) {
  if (PB.busy) return;
  // The amount and the term come from the card the customer is looking at (both read from the plan
  // record), so the confirmation can never disagree with the price on screen. `term` is what the
  // server is asked to sell: "month" or "year". `rail` is the button that was pressed — "card" or
  // "paypal" — and it travels with the request: the till never remembers it and never defaults it.
  var t = (term === 'year') ? 'year' : 'month';
  var railChosen = (rail === 'paypal') ? 'paypal' : (rail === 'card' ? 'card' : null);
  var planName = name || pbPlanName(slug);
  var shown = '$' + (Math.round(Number(price) * 100) / 100) + '/' + t;
  // The term as a WORD for the sentence this page prints after a recorded request. The
  // response-parsing callback below shadows `t` with the response TEXT, so it cannot use `t`.
  var termWord = (t === 'year') ? 'yearly' : 'monthly';
  var how = railChosen === 'paypal' ? ' with PayPal' : (railChosen === 'card' ? ' by card' : '');
  if (!window.confirm('Move this workspace to ' + planName + ' \u2014 ' + shown + how + '?\n\nNothing is charged until the payment provider confirms the payment.')) return;
  PB.busy = true;
  pbMsg('Starting checkout\u2026', 'i');
  fetch(window.location.origin + '/api/v1/checkout/create', {
    method: 'POST',
    headers: Object.assign({ 'Content-Type': 'application/json' }, pbAuth()),
    body: JSON.stringify({
      price_amount: price,
      price_currency: 'usd',
      description: (slug || 'plan') + ' plan (' + (t === 'year' ? 'yearly' : 'monthly') + ')',
      plan_id: planId || null,
      // WHICH TERM (2026-10-24). Absent used to be the ONLY option the server had: a monthly
      // session. The field is optional there, so this is additive.
      billing_cycle: t,
      // WHICH RAIL (2026-12-12): the button the customer pressed. Required by the server the moment
      // a press would reach a processor; null on an installation that can take no money.
      payment_rail: railChosen,
      success_url: window.location.origin + '/dashboard/?checkout=success',
      cancel_url: window.location.origin + '/dashboard/?checkout=cancelled'
    })
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = null; try { d = JSON.parse(t); } catch (e) {}
      PB.busy = false;
      if (r.ok) {
        var u = d && (d.url || d.checkout_url || d.session_url);
        // Remember which plan the customer was sent to pay for: the hosted page cannot tell
        // this installation anything, so on the way back the dashboard has to say that by itself.
        if (u) { try { sessionStorage.setItem('is_checkout_handoff', planName); } catch (e) {}
          pbMsg('Opening secure checkout\u2026', 's'); window.location.href = u; return; }
        pbMsg((d && d.message) || 'The checkout session was created.', 's');
        return;
      }
      // The server explains its own refusal (which provider, what is missing). That sentence is
      // written for whoever configures the provider, so it is shown verbatim AND prefixed with one
      // customer-facing line — the customer is not the person who adds keys, and a raw operator
      // instruction on their screen reads like something they broke.
      var detail = (d && d.message) ? (' ' + d.message) : '';
      var code = (d && d.error) || '';
      if (code === 'payment_provider_not_configured' || code === 'checkout_not_implemented') {
        // NO SELF-SERVE CHECKOUT IS OPEN (measured live 2026-10-18: `payment_providers` holds 0
        // rows, so every press answered 503 payment_provider_not_configured). The console's own
        // Plan screen sends upgrades to a Support Ticket ("we will switch you over"), so this page
        // files the SAME request.
        //
        // ONE PRESS FILES IT (cron 2026-10-20). Measured live in Chromium: pressing "Upgrade to Pro"
        // answered 503 and only PAINTED a second "Request the plan" button, so a single click filed
        // NOTHING — the customer had to press twice before a request existed, while the sibling apps
        // file on the first press. The button is kept for the retry case, when filing itself fails.
        //
        // THE REFUSAL ALREADY FILED IT (measured live 2026-10-29 on this install). The 503 body
        // carries `request_recorded: true` and `plan_request.already_open: false`: the SERVER records
        // the request in the same press that refuses the checkout — the contract ADASwift's
        // dashboard has read since 2026-10-24. This page ignored it, posted /support-tickets a
        // SECOND time (the server deduped it to the row it had just written) and then printed the
        // dedupe sentence — "You already have an open request for the Pro plan" — on the customer's
        // FIRST press, as if they had asked before. Read the server's flag: confirm what actually
        // happened, and only file through /support-tickets when the server did NOT record it.
        var rec = !!(d && d.request_recorded === true);
        var pr = (d && d.plan_request) || {};
        if (rec) {
          pbMsg((pr.already_open === true)
            ? 'You already have an open request for the ' + planName + ' plan \u2014 our team is on it, and its live status is listed below.'
            : 'Request recorded \u2014 nothing was charged. Our team will switch this workspace to '
              + planName + ' (' + termWord + ') and email you when it is on; its live status is listed below.', 's');
          pbLoadRequests();
          return;
        }
        pbRequest(slug, price, null, function () { pbAsk(slug, price, detail); }, t);
        return;
      }
      pbMsg('Upgrades are not open on this workspace yet.' + detail, 'e');
    });
  }).catch(function (e) { PB.busy = false; pbMsg((e && e.message) || 'Checkout could not start.', 'e'); });
}

/* ── inline guide for the card this module owns (kanban t_d45a9d46) ─────────────────────
   The panel's key is the card's own anchor, so /dashboard opens the page-level entry and
   /dashboard#<card> opens that card's. Content lives here, never in the shell: deleting
   this module removes its card, its nav and its guide together. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {"plan-billing": {"title": "Plan & billing", "desc": "What your plan includes and what it costs, a billing-term switch (Monthly, or Yearly at the annual price the plan records carry), the plan-request state, and your payment history. A payment page hands you back here, and the card says so at the top when it does — a paid plan is switched on by hand, so the plan does not change by itself.", "actions": ["Read what your plan includes", "Switch between Monthly and Yearly pricing", "Ask to move to another plan", "Read a request's state and your past payments"], "guideHref": "https://app.incentiveswift.com/guide.html#plans-billing"}});
