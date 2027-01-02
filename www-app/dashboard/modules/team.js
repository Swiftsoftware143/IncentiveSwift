/* IncentiveSwift customer dashboard — module `team.js` (David, 2027-01-02)
 *
 * Owns: the Team seats card — invite someone by email with a ROLE and per-member LIMITS, change
 * their role/limits, press RESEND LOGIN for a fresh sign-in link, or Remove the seat.
 *
 * API calls made here: GET /api/v1/team, POST /api/v1/team/invite, PUT /api/v1/team/:id,
 * POST /api/v1/team/:id/resend, DELETE /api/v1/team/:id
 *
 * A CLASSIC script on purpose (same shape as every module on this page). The card markup is
 * injected into its mount point, so deleting this file and its one <script> line in index.html
 * removes exactly this feature.
 *
 * The SERVER owns every rule: the seat count comes from the plan's `team_seats` limit, the role
 * names come from the API (`roles`), and a refusal is shown as the server's own sentence.
 */
(function () {
  var mount = document.getElementById('mount-team');
  if (!mount) return;
  mount.innerHTML = '<div class="card">'
    + '<h2 style="font-size:16px;font-weight:600;color:#1e293b;margin:0 0 6px">Team seats</h2>'
    + '<p style="color:#64748b;font-size:13px;margin:0 0 12px">Invite people into this workspace with a role and their own limits. They sign in with their email — no password is ever set for them; the invitation carries a one-time link.</p>'
    + '<div id="tm-msg" style="font-size:13px;color:#64748b;margin-bottom:10px"></div>'
    + '<div id="tm-body" style="color:#64748b;font-size:13px">Loading…</div>'
    + '</div>';
})();

var TM = { data: null, busy: false };

function tmMsg(text, ok) {
  var el = document.getElementById('tm-msg');
  if (!el) return;
  el.textContent = text || '';
  el.style.color = ok === false ? '#b91c1c' : '#64748b';
}

function tmEsc(s) {
  return (typeof esc === 'function') ? esc(s) : String(s == null ? '' : s).replace(/[&<>"]/g, function (c) {
    return ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c];
  });
}

function tmRoleLabel(r) {
  return r === 'admin' ? 'Admin — full access' : (r === 'editor' ? 'Editor — builds campaigns' : 'Viewer — read only');
}

function tmLoad() {
  var box = document.getElementById('tm-body');
  if (!box) return;
  apiCall('/api/v1/team').then(function (d) {
    TM.data = d || { members: [], seats: { limit: 0, used: 0, remaining: 0 }, roles: ['admin', 'editor', 'viewer'] };
    tmRender();
  }).catch(function (e) {
    box.innerHTML = '<div style="color:#b91c1c">' + tmEsc(e.message || 'Could not read the team') + '</div>';
  });
}

function tmOrder(m) { return (TM.data && TM.data.members || []).filter(function (x) { return x.id === m.id; })[0]; }

function tmRender() {
  var box = document.getElementById('tm-body');
  if (!box || !TM.data) return;
  var d = TM.data, s = d.seats || { limit: 0, used: 0, remaining: 0 };
  var roles = d.roles || ['admin', 'editor', 'viewer'];
  var h = '';
  h += '<div style="font-size:13px;color:#475569;margin-bottom:10px"><strong>' + (s.used || 0) + ' of ' + (s.limit || 0) + '</strong> seat(s) used on this plan'
    + (d.enabled ? '' : ' — <span style="color:#b45309">this plan does not include team seats. Move to a plan with team seats to invite people.</span>') + '</div>';

  (d.members || []).forEach(function (m) {
    var lim = m.limits || {};
    var opts = roles.map(function (r) {
      return '<option value="' + r + '"' + (r === m.role ? ' selected' : '') + '>' + tmEsc(tmRoleLabel(r)) + '</option>';
    }).join('');
    h += '<div style="border:1px solid #e2e8f0;border-radius:10px;padding:12px;margin-bottom:10px" data-team-member="' + tmEsc(m.id) + '">'
      + '<div style="display:flex;justify-content:space-between;gap:8px;flex-wrap:wrap;align-items:center">'
      + '  <div><strong>' + tmEsc(m.email) + '</strong> '
      + '  <span style="font-size:11px;background:' + (m.status === 'active' ? '#dcfce7' : '#fef3c7') + ';color:' + (m.status === 'active' ? '#166534' : '#92400e') + ';border-radius:6px;padding:1px 7px">'
      + (m.status === 'active' ? 'signed in' : 'invited') + '</span></div>'
      + '  <div style="display:flex;gap:6px">'
      + '    <button class="btn btn-sm" data-tm-save="' + tmEsc(m.id) + '">Save</button>'
      + '    <button class="btn btn-sm" style="background:0 0;border:1px solid #cbd5e1;color:#475569" data-tm-resend="' + tmEsc(m.id) + '">Resend login</button>'
      + '    <button class="btn btn-sm" style="background:0 0;border:1px solid #fecaca;color:#b91c1c" data-tm-remove="' + tmEsc(m.id) + '">Remove</button>'
      + '  </div>'
      + '</div>'
      + '<div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:8px;margin-top:10px">'
      + '  <label style="font-size:12px;color:#64748b">Role<select class="input" data-tm-role="' + tmEsc(m.id) + '" style="width:100%">' + opts + '</select></label>'
      + '  <label style="font-size:12px;color:#64748b">Max campaigns (blank = no cap)<input class="input" type="number" min="0" data-tm-maxc="' + tmEsc(m.id) + '" value="' + (lim.max_campaigns != null ? lim.max_campaigns : '') + '" style="width:100%" /></label>'
      + '  <label style="font-size:12px;color:#64748b">Monthly SMS credits (blank = no cap)<input class="input" type="number" min="0" data-tm-cred="' + tmEsc(m.id) + '" value="' + (lim.monthly_credits != null ? lim.monthly_credits : '') + '" style="width:100%" /></label>'
      + '</div>'
      + '</div>';
  });

  if (!(d.members || []).length && d.enabled) {
    h += '<div style="color:#64748b">No team members yet — invite someone below.</div>';
  }

  if (d.enabled && (s.remaining || 0) > 0) {
    var invOpts = roles.map(function (r) { return '<option value="' + r + '"' + (r === 'editor' ? ' selected' : '') + '>' + tmEsc(tmRoleLabel(r)) + '</option>'; }).join('');
    h += '<div style="border:1px solid #e2e8f0;border-radius:10px;padding:12px;margin-top:14px" data-team-invite="1">'
      + '<div style="font-weight:600;margin-bottom:8px">Invite someone</div>'
      + '<div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:8px">'
      + '  <label style="font-size:12px;color:#64748b">Email<input class="input" type="email" id="tm-inv-email" placeholder="name@company.com" style="width:100%" /></label>'
      + '  <label style="font-size:12px;color:#64748b">Role<select class="input" id="tm-inv-role" style="width:100%">' + invOpts + '</select></label>'
      + '  <label style="font-size:12px;color:#64748b">Max campaigns<input class="input" type="number" min="0" id="tm-inv-maxc" style="width:100%" /></label>'
      + '  <label style="font-size:12px;color:#64748b">Monthly SMS credits<input class="input" type="number" min="0" id="tm-inv-cred" style="width:100%" /></label>'
      + '</div>'
      + '<button class="btn btn-sm" style="margin-top:10px" data-tm-invite="1">Send invitation</button>'
      + '</div>';
  } else if (d.enabled && (s.remaining || 0) <= 0) {
    h += '<div style="color:#64748b;margin-top:12px">All seats on this plan are in use — remove a member or move to a plan with more seats.</div>';
  }

  box.innerHTML = h;
  box.querySelectorAll('[data-tm-save]').forEach(function (b) {
    b.onclick = function () { tmSave(b.getAttribute('data-tm-save')); };
  });
  box.querySelectorAll('[data-tm-resend]').forEach(function (b) {
    b.onclick = function () { tmResend(b.getAttribute('data-tm-resend')); };
  });
  box.querySelectorAll('[data-tm-remove]').forEach(function (b) {
    b.onclick = function () { tmRemove(b.getAttribute('data-tm-remove')); };
  });
  var inv = box.querySelector('[data-tm-invite]');
  if (inv) inv.onclick = tmInvite;
}

function tmNum(v) {
  var t = String(v == null ? '' : v).trim();
  if (!t) return null;
  var n = parseInt(t, 10);
  return isNaN(n) ? null : n;
}

function tmSave(id) {
  var roleEl = document.querySelector('[data-tm-role="' + id + '"]');
  var mcEl = document.querySelector('[data-tm-maxc="' + id + '"]');
  var crEl = document.querySelector('[data-tm-cred="' + id + '"]');
  var limits = {};
  var mc = tmNum(mcEl && mcEl.value), cr = tmNum(crEl && crEl.value);
  if (mc != null) limits.max_campaigns = mc;
  if (cr != null) limits.monthly_credits = cr;
  tmMsg('Saving…');
  apiCall('/api/v1/team/' + encodeURIComponent(id), {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ role: roleEl ? roleEl.value : undefined, limits: limits }),
  }).then(function (r) {
    tmMsg((r && r.message) || 'Saved.', true);
    tmLoad();
  }).catch(function (e) { tmMsg(e.message || 'Not saved', false); });
}

function tmResend(id) {
  tmMsg('Sending a fresh sign-in link…');
  apiCall('/api/v1/team/' + encodeURIComponent(id) + '/resend', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: '{}',
  }).then(function (r) { tmMsg((r && r.message) || 'Sent.', true); })
    .catch(function (e) { tmMsg(e.message || 'Could not send the link', false); });
}

function tmRemove(id) {
  if (!confirm('Remove this team seat? That login stops working immediately.')) return;
  tmMsg('Removing…');
  apiCall('/api/v1/team/' + encodeURIComponent(id), { method: 'DELETE' })
    .then(function (r) { tmMsg((r && r.message) || 'Removed.', true); tmLoad(); })
    .catch(function (e) { tmMsg(e.message || 'Could not remove the seat', false); });
}

function tmInvite() {
  var em = document.getElementById('tm-inv-email');
  var ro = document.getElementById('tm-inv-role');
  var mc = document.getElementById('tm-inv-maxc');
  var cr = document.getElementById('tm-inv-cred');
  var email = (em && em.value || '').trim();
  if (!email) { tmMsg('Type the email address to invite.', false); return; }
  var limits = {};
  var mcv = tmNum(mc && mc.value), crv = tmNum(cr && cr.value);
  if (mcv != null) limits.max_campaigns = mcv;
  if (crv != null) limits.monthly_credits = crv;
  tmMsg('Sending the invitation…');
  apiCall('/api/v1/team/invite', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email: email, role: ro ? ro.value : 'editor', limits: limits }),
  }).then(function (r) {
    tmMsg((r && r.message) || 'Invitation sent.', true);
    tmLoad();
  }).catch(function (e) { tmMsg(e.message || 'Could not send the invitation', false); });
}

if (typeof document !== 'undefined' && document.getElementById('mount-team')) {
  // Load only when a session exists (the page's own `token` global is set before modules load).
  if (typeof token !== 'undefined' && token) tmLoad();
  else document.getElementById('tm-body').innerHTML = '<div style="color:#64748b">Sign in to manage team seats.</div>';
}
