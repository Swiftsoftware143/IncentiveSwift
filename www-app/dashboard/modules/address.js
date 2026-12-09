/* IncentiveSwift customer dashboard — module `address.js` (kanban t_a3b25c31).
 *
 * Owns: YOUR ADDRESS — the customer's own `<word>.incentiveswift.com` host, the link every quiz,
 * campaign, gallery and rules page is served on.
 *
 * API calls made here:
 *   GET /api/v1/account/subdomain          — what they have, the suggestion, the live URL, and
 *                                            whether their PLAN ROW allows a custom domain
 *   GET /api/v1/subdomain-available?name=  — public, one boolean about one label, as they type
 *   PUT /api/v1/account/subdomain          — save/change it (the server validates and owns the words)
 *
 * A CLASSIC script on purpose, like every other module on this page: the shell is loaded in page
 * order and its inline handlers call functions by global name. Deleting this file and its one
 * <script> line in index.html removes exactly this feature — card, state and calls — and nothing else.
 *
 * WHY IT SITS AT THE TOP: David's decision (2026-12-08) is a HARD BLOCK — no campaign or quiz can be
 * created before an address is saved. Until one exists this card paints a red banner and scrolls
 * itself into view, so a new signup lands on the setup step instead of a console full of refusals.
 */
(function () {
  var mount = document.getElementById('mount-address');
  if (!mount) return;

  var ST = { info: null, draft: '', timer: null, free: null, status: '', bad: false, saving: false, started: false };

  mount.innerHTML =
    '<div class="card" id="address-card">' +
    '  <h2 style="font-size:16px;font-weight:600;color:#1e293b;margin:0 0 8px">Your address</h2>' +
    '  <div id="address-blocked" style="display:none;background:#fef2f2;border:1px solid #fecaca;color:#991b1b;border-radius:10px;padding:10px 12px;font-size:13.5px;font-weight:600;margin:0 0 12px">' +
    '    Choose your address first \u2014 every quiz and campaign lives on your own link.' +
    '  </div>' +
    '  <p style="color:#64748b;font-size:13.5px;margin:0 0 12px">This is the link you hand out: your quizzes, campaigns, gallery and rules pages all live on it. Pick the word in front of the platform domain \u2014 you can change it later, but links already printed or shared will stop working.</p>' +
    '  <div id="address-current" style="font-size:13.5px;color:#334155;margin:0 0 10px">Loading\u2026</div>' +
    '  <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:flex-end">' +
    '    <div style="flex:1;min-width:220px">' +
    '      <label for="address-input" style="display:block;font-size:13px;font-weight:600;color:#334155;margin-bottom:6px">The word in your link</label>' +
    '      <input type="text" id="address-input" maxlength="30" autocomplete="off" spellcheck="false" placeholder="your-business" style="width:100%;box-sizing:border-box;padding:10px;border:1px solid #e2e8f0;border-radius:8px;font-size:14px">' +
    '    </div>' +
    '    <button class="btn" id="address-save">Save address</button>' +
    '  </div>' +
    '  <div id="address-status" role="status" style="font-size:13px;margin-top:8px;min-height:18px"></div>' +
    '  <div style="font-size:14px;color:#334155;margin-top:8px">Your link will be <b id="address-preview">\u2014</b></div>' +
    '  <div id="address-warning" style="display:none;font-size:12.5px;color:#b45309;margin-top:6px">Changing this stops every link built on the old address.</div>' +
    '  <div id="address-plan" style="font-size:12.5px;color:#64748b;margin-top:10px"></div>' +
    '</div>';

  var el = function (id) { return document.getElementById(id); };
  var input = el('address-input');
  var saveBtn = el('address-save');

  function paintStatus() {
    var s = el('address-status');
    if (!s) return;
    s.textContent = ST.status || '';
    s.style.color = ST.bad ? '#b91c1c' : '#047857';
  }

  function paintPreview() {
    var p = el('address-preview');
    if (!p) return;
    var base = (ST.info && ST.info.base_domain) || 'incentiveswift.com';
    var word = String(ST.draft || '').trim().toLowerCase();
    p.textContent = word ? ('https://' + word + '.' + base) : '\u2014';
  }

  function paint(d) {
    var base = (d && d.base_domain) || 'incentiveswift.com';
    ST.info = d || null;
    var current = el('address-current');
    var blocked = el('address-blocked');
    var warn = el('address-warning');
    var plan = el('address-plan');
    if (!d) {
      if (current) current.innerHTML = '<span style="color:#b91c1c">Could not read your address. Reload the page and try again.</span>';
      return;
    }
    if (current) {
      if (d.url) {
        current.innerHTML = 'Currently: <a href="' + esc(d.url) + '" target="_blank" rel="noopener" style="color:#2563eb">' + esc(d.url) + '</a>';
      } else {
        current.innerHTML = '<span style="color:#b45309">No address yet \u2014 nothing can be created until you save one.</span>';
      }
    }
    if (blocked) blocked.style.display = d.subdomain ? 'none' : 'block';
    if (warn) warn.style.display = d.subdomain ? 'block' : 'none';
    if (plan) {
      plan.innerHTML = d.custom_domains_allowed
        ? 'Your plan also lets you point a domain you already own at these pages \u2014 open <b>Admin Console \u2192 Domains</b> to add it.'
        : 'Custom domains come with a paid plan. Until then, your address above is the link to share.';
    }
    if (!ST.draft) ST.draft = d.subdomain || d.suggestion || '';
    if (input) input.value = ST.draft;
    el('address-preview') && paintPreview();
    if (!d.subdomain) {
      try { mount.scrollIntoView({ behavior: 'smooth', block: 'start' }); } catch (e) {}
    }
  }

  function check(raw) {
    ST.draft = raw;
    paintPreview();
    if (ST.timer) clearTimeout(ST.timer);
    ST.timer = setTimeout(function () {
      var name = String(raw || '').trim();
      if (!name) { ST.free = null; ST.status = ''; ST.bad = false; paintStatus(); return; }
      ST.status = 'Checking\u2026'; ST.bad = false; paintStatus();
      apiCall('/api/v1/subdomain-available?name=' + encodeURIComponent(name)).then(function (r) {
        ST.free = !!(r && r.available);
        ST.bad = !ST.free;
        ST.status = ST.free ? 'That address is free.' : ((r && r.reason) || 'That address is not available.');
        paintStatus();
      }).catch(function () {
        ST.free = null; ST.status = ''; ST.bad = false; paintStatus();
      });
    }, 350);
  }

  function save() {
    var label = String(ST.draft || '').trim();
    if (!label) { ST.status = 'Type the address you want first.'; ST.bad = true; paintStatus(); return; }
    ST.saving = true;
    if (saveBtn) { saveBtn.disabled = true; saveBtn.textContent = 'Saving\u2026'; }
    ST.status = ''; ST.bad = false; paintStatus();
    apiCall('/api/v1/account/subdomain', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ subdomain: label })
    }).then(function (r) {
      ST.saving = false;
      if (saveBtn) { saveBtn.disabled = false; saveBtn.textContent = 'Save address'; }
      ST.draft = (r && r.subdomain) || label;
      ST.status = 'Saved. Your pages now live at ' + ((r && r.url) || '');
      ST.bad = false;
      paintStatus();
      addrLoad();
    }).catch(function (e) {
      ST.saving = false;
      if (saveBtn) { saveBtn.disabled = false; saveBtn.textContent = 'Save address'; }
      ST.status = e && e.message ? e.message : 'Could not save that address.';
      ST.bad = true;
      paintStatus();
    });
  }

  window.addrLoad = function () {
    if (!ST.started) {
      ST.started = true;
      if (input) input.addEventListener('input', function () { check(this.value); });
      if (saveBtn) saveBtn.addEventListener('click', save);
    }
    apiCall('/api/v1/account/subdomain').then(paint).catch(function () { paint(null); });
  };
})();
