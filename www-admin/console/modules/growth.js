/* IncentiveSwift admin console — module `growth` (Points & rewards).
 *
 * Screens owned here: points-and-rewards.
 *
 * THE ENDPOINT FAMILY THIS MODULE OWNS — and nothing else (kanban t_570d3193, adopted gaps 1-5):
 *   GET/POST          /api/v1/campaigns/:slug/actions
 *   PATCH/DELETE      /api/v1/campaigns/:slug/actions/:id
 *   GET/POST          /api/v1/campaigns/:slug/reward-tiers
 *   POST              /api/v1/campaigns/:slug/reward-tiers/:id/coupons
 *   GET               /api/v1/campaigns/:slug/reward-claims
 *   GET               /api/v1/campaigns/:slug/abuse-events
 *   POST              /api/v1/campaigns/:slug/abuse-events/:id/resolve
 *   GET               /api/v1/campaigns/:slug/embed-snippet
 * It also READS one shared answer it never writes: GET /campaigns (the picker every screen uses).
 *
 * WHY THIS SCREEN EXISTS: every one of those routes shipped with a working handler and no door a
 * customer could walk through — an action could be created only with curl, a coupon pool could not
 * be pasted in at all, a held self-referral could never be approved, and the embed snippet was a
 * JSON answer nobody could see. This is the front door for all five adopted gaps.
 *
 * BLAST RADIUS: every read has its own try/catch, so a dead route paints one error card and leaves
 * the other panels alone. Deleting this file and its import line in ../app.js removes exactly this
 * screen, its nav line, its guide and its API calls.
 */

import { API, S, html, renderApp, setViewHash, viewState, register } from '../core.js';

const go = (id) => { S.view = id; setViewHash(id); renderApp(); };

const fmtWhen = (s) => {
  if (!s) return '—';
  const d = new Date(s);
  return isNaN(d.getTime()) ? '—' : d.toLocaleString(undefined, {
    year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit'
  });
};

/* The five action kinds v1 ships with. `hint` is what the operator reads under the dropdown so the
 * choice is made on a sentence, not on an enum name. Growing the list is a server change first. */
const ACTION_TYPES = [
  { id: 'verified_purchase', label: 'Verified purchase', hint: 'A purchase we can confirm — the participant proves it with an order id or a signature.' },
  { id: 'quiz_completion', label: 'Quiz completion', hint: 'Finishing a quiz. Keep one action per quiz you want to pay for.' },
  { id: 'page_visit', label: 'Signed page visit', hint: 'They land on a link we signed, so the visit is the proof — no self-reporting.' },
  { id: 'webhook_event', label: 'Webhook event', hint: 'Your system tells us it happened (an order shipped, a booking kept).' },
  { id: 'daily_streak', label: 'Daily / streak', hint: 'Coming back on separate days. Use the cooldown to define a day.' }
];

const typeLabel = (id) => {
  const t = ACTION_TYPES.find(x => x.id === id);
  return t ? t.label : (id || '—');
};

const blankAction = () => ({
  action_type: 'verified_purchase', label: '', description: '', points: 50,
  cooldown_seconds: 0, max_completions: 1, is_active: true
});
const blankTier = () => ({ name: '', reward_label: '', threshold_points: 100, delivery: 'coupon_pool', fallback_code: '' });

const PointsRewardsView = () => {
  const st = viewState('points-and-rewards', {
    campaigns: [], slug: '',
    actions: null, tiers: null, claims: null, abuse: null, embed: null,
    pickerErr: '', err: '', msg: '', busy: '',
    form: blankAction(), editing: '', tierForm: blankTier(), coupons: {}, notes: {}, showForm: false, showTier: false
  });
  if (!st._loaded) { st._loaded = true; loadCampaigns(); }

  const base = () => '/campaigns/' + encodeURIComponent(st.slug);

  async function loadCampaigns() {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = Array.isArray(d) ? d : (d.campaigns || []);
      st.pickerErr = '';
      if (!st.slug && st.campaigns[0]) st.slug = st.campaigns[0].slug;
    } catch (e) {
      st.campaigns = [];
      st.pickerErr = 'Could not list your campaigns: ' + ((e && e.message) || e);
    }
    renderApp();
    if (st.slug) loadAll();
  }

  async function one(path, label, setter) {
    try {
      setter(await API.get(base() + path));
    } catch (e) {
      setter(null);
      st.err = 'Could not load ' + label + ' for this campaign: ' + ((e && e.message) || e);
    }
  }

  async function loadAll() {
    if (!st.slug) return;
    st.err = '';
    await one('/actions', 'the points actions', (d) => { st.actions = d; });
    await one('/reward-tiers', 'the reward tiers', (d) => { st.tiers = d; });
    await one('/reward-claims', 'the claims', (d) => { st.claims = d; });
    await one('/abuse-events', 'the held reviews', (d) => { st.abuse = d; });
    await one('/embed-snippet', 'the embed snippet', (d) => { st.embed = d; });
    renderApp();
  }

  function pick(slug) {
    st.slug = slug; st.actions = null; st.tiers = null; st.claims = null;
    st.abuse = null; st.embed = null; st.err = ''; st.msg = ''; st.showForm = false; st.showTier = false;
    st.editing = ''; st.form = blankAction(); st.tierForm = blankTier();
    renderApp();
    loadAll();
  }

  async function saveAction() {
    const f = st.form;
    if (!f.label.trim()) { st.err = 'Give the action a name your customers will understand.'; renderApp(); return; }
    const body = {
      action_type: f.action_type, label: f.label.trim(), description: f.description || '',
      points: Number(f.points) || 0, cooldown_seconds: Number(f.cooldown_seconds) || 0,
      max_completions: Number(f.max_completions) || 1, config: {}, is_active: !!f.is_active
    };
    st.busy = 'action'; st.err = '';
    try {
      if (st.editing) { await API.patch(base() + '/actions/' + encodeURIComponent(st.editing), body); st.msg = 'Action updated.'; }
      else { await API.post(base() + '/actions', body); st.msg = 'Action added — it is live on the campaign page now.'; }
      st.showForm = false; st.editing = ''; st.form = blankAction();
      await one('/actions', 'the points actions', (d) => { st.actions = d; });
    } catch (e) {
      st.err = ((e && e.message) || String(e));
    }
    st.busy = '';
    renderApp();
  }

  function editAction(a) {
    st.editing = a.id; st.showForm = true;
    st.form = {
      action_type: a.action_type, label: a.label, description: a.description || '',
      points: a.points, cooldown_seconds: a.cooldown_seconds,
      max_completions: a.max_completions, is_active: a.is_active
    };
    renderApp();
  }

  async function removeAction(a) {
    if (!window.confirm('Remove "' + a.label + '"? Points already earned stay in the ledger; nobody can complete this action again.')) return;
    st.busy = 'action'; st.err = '';
    try {
      await API.del(base() + '/actions/' + encodeURIComponent(a.id));
      st.msg = 'Action removed.';
      await one('/actions', 'the points actions', (d) => { st.actions = d; });
    } catch (e) { st.err = ((e && e.message) || String(e)); }
    st.busy = '';
    renderApp();
  }

  async function toggleAction(a) {
    st.busy = 'action-' + a.id; st.err = '';
    try {
      await API.patch(base() + '/actions/' + encodeURIComponent(a.id), {
        action_type: a.action_type, label: a.label, description: a.description || '',
        points: a.points, cooldown_seconds: a.cooldown_seconds,
        max_completions: a.max_completions, config: a.config || {}, is_active: !a.is_active
      });
      st.msg = a.is_active ? 'Action paused — the play page hides it.' : 'Action is back on the play page.';
      await one('/actions', 'the points actions', (d) => { st.actions = d; });
    } catch (e) { st.err = ((e && e.message) || String(e)); }
    st.busy = '';
    renderApp();
  }

  async function saveTier() {
    const f = st.tierForm;
    if (!f.name.trim()) { st.err = 'Give the reward tier a name.'; renderApp(); return; }
    if (!(Number(f.threshold_points) > 0)) { st.err = 'The points threshold must be greater than zero.'; renderApp(); return; }
    if (f.delivery === 'static_code' && !String(f.fallback_code || '').trim()) {
      st.err = 'A fixed-code reward needs the code itself.'; renderApp(); return;
    }
    st.busy = 'tier'; st.err = '';
    try {
      await API.post(base() + '/reward-tiers', {
        name: f.name.trim(), reward_label: f.reward_label || '', threshold_points: Number(f.threshold_points),
        delivery: f.delivery, fallback_code: f.fallback_code || null, is_active: true
      });
      st.msg = 'Reward tier added. Paste its coupon batch below.';
      st.showTier = false; st.tierForm = blankTier();
      await one('/reward-tiers', 'the reward tiers', (d) => { st.tiers = d; });
    } catch (e) { st.err = ((e && e.message) || String(e)); }
    st.busy = '';
    renderApp();
  }

  async function addCoupons(t) {
    const text = st.coupons[t.id] || '';
    if (!text.trim()) { st.err = 'Paste at least one code for "' + t.name + '".'; renderApp(); return; }
    st.busy = 'coupons-' + t.id; st.err = '';
    try {
      const d = await API.post(base() + '/reward-tiers/' + encodeURIComponent(t.id) + '/coupons', { text });
      st.msg = 'Added ' + (d.added || 0) + ' code(s); ' + (d.duplicates_skipped || 0) + ' were already in the pool.';
      st.coupons[t.id] = '';
      await one('/reward-tiers', 'the reward tiers', (x) => { st.tiers = x; });
    } catch (e) { st.err = ((e && e.message) || String(e)); }
    st.busy = '';
    renderApp();
  }

  async function resolve(ev, decision) {
    if (decision === 'reject' && !window.confirm('Reject this completion? The points are not paid and the participant is told nothing more.')) return;
    st.busy = 'review-' + ev.id; st.err = '';
    try {
      const d = await API.post(base() + '/abuse-events/' + encodeURIComponent(ev.id) + '/resolve', { decision });
      st.msg = decision === 'approve'
        ? 'Approved — ' + (d.points_awarded || 0) + ' points paid; balance is now ' + (d.new_balance || 0) + '.'
        : 'Rejected — no points were paid.';
      await one('/abuse-events', 'the held reviews', (x) => { st.abuse = x; });
      await one('/reward-claims', 'the claims', (x) => { st.claims = x; });
    } catch (e) { st.err = ((e && e.message) || String(e)); }
    st.busy = '';
    renderApp();
  }

  function copyEmbed() {
    const code = st.embed && st.embed.iframe;
    if (!code) return;
    try { navigator.clipboard.writeText(code); st.msg = 'Embed code copied — paste it into your site where the campaign should appear.'; }
    catch (e) { st.msg = 'Select the code below and copy it.'; }
    renderApp();
  }

  const actions = (st.actions && st.actions.actions) || [];
  const tiers = (st.tiers && st.tiers.tiers) || [];
  const claims = (st.claims && st.claims.claims) || [];
  const events = (st.abuse && st.abuse.events) || [];
  const held = events.filter(e => e.detail && e.detail.completion_id);

  return html`<div class="card">
    <div class="flex items-center justify-between flex-wrap gap-2 mb-4">
      <div>
        <h2 class="text-lg font-bold text-gray-800">Points &amp; rewards</h2>
        <p class="text-sm text-gray-500 mt-1">What participants can do for points, the rewards those points unlock, the codes actually handed out, and the completions waiting for your decision.</p>
      </div>
      <button class="btn btn-sm btn-outline" onClick=${() => go('campaigns')}>Open campaigns</button>
    </div>

    ${st.pickerErr && html`<div class="text-red-600 text-sm bg-red-50 p-2 rounded-lg mb-3">${st.pickerErr}</div>`}
    ${st.err && html`<div class="text-red-600 text-sm bg-red-50 p-2 rounded-lg mb-3" data-pr-err>${st.err}</div>`}
    ${st.msg && html`<div class="text-emerald-700 text-sm bg-emerald-50 p-2 rounded-lg mb-3" data-pr-msg>${st.msg}</div>`}

    <label class="text-sm font-medium text-gray-600 block mb-1">Campaign</label>
    <select class="input mb-4" value=${st.slug} onChange=${e => pick(e.target.value)} data-pr-campaign>
      ${st.campaigns.map(c => html`<option value=${c.slug}>${c.name}${c.status ? ' — ' + c.status : ''}</option>`)}
    </select>

    ${!st.campaigns.length && !st.pickerErr && html`<p class="text-sm text-gray-500">You have no campaigns yet — create one first.</p>`}

    ${st.slug && html`<div>
      <!-- ── 1. ACTIONS ─────────────────────────────────────────────────────────────────── -->
      <div class="flex items-center justify-between mb-2">
        <h3 class="font-semibold text-gray-700">Ways to earn points <span class="text-xs text-gray-400">(${actions.length})</span></h3>
        <button class="btn btn-sm" data-pr-add-action onClick=${() => { st.showForm = !st.showForm; st.editing = ''; st.form = blankAction(); renderApp(); }}>${st.showForm ? 'Close' : 'Add an action'}</button>
      </div>

      ${st.showForm && html`<div class="bg-gray-50 rounded-lg p-3 mb-3" data-pr-action-form>
        <div class="grid gap-2" style="grid-template-columns:repeat(auto-fit,minmax(200px,1fr))">
          <div>
            <label class="text-xs font-medium text-gray-600 block mb-1">Kind of action</label>
            <select class="input" value=${st.form.action_type} onChange=${e => { st.form.action_type = e.target.value; renderApp(); }} data-pr-action-type>
              ${ACTION_TYPES.map(t => html`<option value=${t.id}>${t.label}</option>`)}
            </select>
            <p class="text-xs text-gray-500 mt-1">${(ACTION_TYPES.find(t => t.id === st.form.action_type) || {}).hint || ''}</p>
          </div>
          <div>
            <label class="text-xs font-medium text-gray-600 block mb-1">Name shown to participants</label>
            <input class="input" value=${st.form.label} onInput=${e => { st.form.label = e.target.value; }} placeholder="e.g. Share with a friend" data-pr-action-label />
          </div>
          <div>
            <label class="text-xs font-medium text-gray-600 block mb-1">Points</label>
            <input class="input" type="number" min="0" value=${st.form.points} onInput=${e => { st.form.points = e.target.value; }} data-pr-action-points />
          </div>
          <div>
            <label class="text-xs font-medium text-gray-600 block mb-1">Times each person may do it</label>
            <input class="input" type="number" min="1" value=${st.form.max_completions} onInput=${e => { st.form.max_completions = e.target.value; }} />
          </div>
          <div>
            <label class="text-xs font-medium text-gray-600 block mb-1">Wait between times (seconds)</label>
            <input class="input" type="number" min="0" value=${st.form.cooldown_seconds} onInput=${e => { st.form.cooldown_seconds = e.target.value; }} />
            <p class="text-xs text-gray-500 mt-1">86400 = once a day.</p>
          </div>
        </div>
        <label class="text-xs font-medium text-gray-600 block mt-2 mb-1">One line of help (optional)</label>
        <input class="input" value=${st.form.description} onInput=${e => { st.form.description = e.target.value; }} placeholder="What the participant has to do" />
        <div class="flex items-center gap-2 mt-3">
          <button class="btn btn-sm" onClick=${saveAction} disabled=${st.busy === 'action'} data-pr-action-save>${st.editing ? 'Save changes' : 'Add action'}</button>
          <span class="text-xs text-gray-500">One completion per person is enforced by the database, so a retry can never pay twice.</span>
        </div>
      </div>`}

      ${!actions.length && html`<p class="text-sm text-gray-500 mb-3">No points actions yet. A campaign with actions lets people earn points (and unlock rewards) beyond playing once.</p>`}
      ${actions.map(a => html`<div class="boardrow" style="align-items:center;gap:10px;border-bottom:1px solid #f1f5f9;padding:8px 0" data-pr-action=${a.id}>
        <span style="flex:1">
          <strong>${a.label}</strong>${a.is_active ? '' : html` <span class="badge badge-gray">paused</span>`}
          <div class="text-xs text-gray-500">${typeLabel(a.action_type)} · ${a.points} pts · ${a.max_completions === 1 ? 'once per person' : 'up to ' + a.max_completions + ' times'}${a.cooldown_seconds ? ' · ' + a.cooldown_seconds + 's apart' : ''}</div>
        </span>
        <span class="text-xs text-gray-600">${a.completions || 0} done${a.pending_review ? ' · ' + a.pending_review + ' held' : ''}</span>
        <button class="btn btn-sm btn-outline" onClick=${() => editAction(a)}>Edit</button>
        <button class="btn btn-sm btn-outline" onClick=${() => toggleAction(a)} disabled=${st.busy === 'action-' + a.id}>${a.is_active ? 'Pause' : 'Resume'}</button>
        <button class="btn btn-sm btn-outline" onClick=${() => removeAction(a)}>Remove</button>
      </div>`)}

      <!-- ── 2. REWARD TIERS + COUPON POOLS ────────────────────────────────────────────── -->
      <div class="flex items-center justify-between mb-2 mt-6">
        <h3 class="font-semibold text-gray-700">Points unlock rewards <span class="text-xs text-gray-400">(${tiers.length})</span></h3>
        <button class="btn btn-sm" data-pr-add-tier onClick=${() => { st.showTier = !st.showTier; renderApp(); }}>${st.showTier ? 'Close' : 'Add a reward tier'}</button>
      </div>

      ${st.showTier && html`<div class="bg-gray-50 rounded-lg p-3 mb-3" data-pr-tier-form>
        <div class="grid gap-2" style="grid-template-columns:repeat(auto-fit,minmax(180px,1fr))">
          <div><label class="text-xs font-medium text-gray-600 block mb-1">Tier name</label>
            <input class="input" value=${st.tierForm.name} onInput=${e => { st.tierForm.name = e.target.value; }} placeholder="e.g. Gold" /></div>
          <div><label class="text-xs font-medium text-gray-600 block mb-1">Points needed</label>
            <input class="input" type="number" min="1" value=${st.tierForm.threshold_points} onInput=${e => { st.tierForm.threshold_points = e.target.value; }} /></div>
          <div><label class="text-xs font-medium text-gray-600 block mb-1">Reward shown to the winner</label>
            <input class="input" value=${st.tierForm.reward_label} onInput=${e => { st.tierForm.reward_label = e.target.value; }} placeholder="e.g. $10 coffee card" /></div>
          <div><label class="text-xs font-medium text-gray-600 block mb-1">How it is delivered</label>
            <select class="input" value=${st.tierForm.delivery} onChange=${e => { st.tierForm.delivery = e.target.value; renderApp(); }}>
              <option value="coupon_pool">A code from a pool I paste in</option>
              <option value="static_code">One fixed code everyone gets</option>
              <option value="manual">I fulfil it by hand</option>
            </select></div>
          ${st.tierForm.delivery === 'static_code' && html`<div><label class="text-xs font-medium text-gray-600 block mb-1">The code</label>
            <input class="input" value=${st.tierForm.fallback_code} onInput=${e => { st.tierForm.fallback_code = e.target.value; }} /></div>`}
        </div>
        <button class="btn btn-sm mt-3" onClick=${saveTier} disabled=${st.busy === 'tier'} data-pr-tier-save>Add reward tier</button>
      </div>`}

      ${tiers.map(t => html`<div class="boardrow" style="align-items:center;gap:10px;border-bottom:1px solid #f1f5f9;padding:8px 0" data-pr-tier=${t.id}>
        <span style="flex:1">
          <strong>${t.name}</strong> — ${t.threshold_points} pts → ${t.reward_label || 'reward'}
          <div class="text-xs text-gray-500">${t.reward_id
            ? "paid by " + (t.reward_name || 'a reward from the reward bank') + " — the reward's own delivery"
            : (t.delivery === 'coupon_pool'
              ? t.pool_total + ' codes in the pool · ' + t.pool_free + ' still free'
              : (t.delivery === 'static_code' ? 'fixed code' : 'fulfilled by hand'))} · ${t.claims || 0} claimed${t.pending_manual ? ' · ' + t.pending_manual + ' need you' : ''}</div>
        </span>
        ${!t.reward_id && t.delivery === 'coupon_pool' && html`<span style="min-width:260px">
          <input class="input" placeholder="Paste codes, one per line" value=${st.coupons[t.id] || ''} onInput=${e => { st.coupons[t.id] = e.target.value; }} data-pr-coupon-text=${t.id} />
        </span>
        <button class="btn btn-sm btn-outline" onClick=${() => addCoupons(t)} disabled=${st.busy === 'coupons-' + t.id} data-pr-coupon-add=${t.id}>Add codes</button>`}
      </div>`)}

      <!-- ── 3. CLAIMS ─────────────────────────────────────────────────────────────────── -->
      <h3 class="font-semibold text-gray-700 mt-6 mb-2">Codes handed out <span class="text-xs text-gray-400">(${claims.length})</span></h3>
      ${!claims.length && html`<p class="text-sm text-gray-500">Nobody has claimed a reward yet. A claim is written the moment a tier is reached — a pool code popped, or a reward's own delivery issued — so two winners can never receive the same code.</p>`}
      ${claims.length > 0 && html`<div class="overflow-x-auto"><table class="w-full text-sm">
        <thead><tr class="text-left text-gray-500"><th class="py-1">When</th><th>Participant</th><th>Reward tier</th><th>Status</th><th>Code</th></tr></thead>
        <tbody>${claims.map(c => html`<tr class="border-t border-gray-100">
          <td class="py-1">${fmtWhen(c.created_at)}</td>
          <td>${c.contact_email || '—'}</td>
          <td>${c.tier}</td>
          <td>${c.status}</td>
          <td>${c.code || '—'}${c.note ? html`<div class="text-xs text-gray-500">${c.note}</div>` : ''}</td>
        </tr>`)}</tbody></table></div>`}

      <!-- ── 4. HELD REVIEWS (abuse) ────────────────────────────────────────────────────── -->
      <h3 class="font-semibold text-gray-700 mt-6 mb-2">Waiting for your decision <span class="text-xs text-gray-400">(${held.length})</span></h3>
      <p class="text-xs text-gray-500 mb-2">A completion lands here when the same person, connection or email domain looks like a duplicate or self-referral. Nothing is paid until you decide. The address itself is never stored — only a short hash used for counting.</p>
      ${!held.length && html`<p class="text-sm text-gray-500">Nothing is waiting. Held completions appear here with the reason they were held.</p>`}
      ${held.map(ev => html`<div class="boardrow" style="align-items:center;gap:10px;border-bottom:1px solid #f1f5f9;padding:8px 0" data-pr-review=${ev.id}>
        <span style="flex:1">
          <strong>${ev.kind.replace(/_/g, ' ')}</strong> — ${ev.contact_email || 'unknown participant'}
          <div class="text-xs text-gray-500">${fmtWhen(ev.created_at)}${ev.email_domain ? ' · ' + ev.email_domain : ''}${ev.ip_hint ? ' · connection ' + ev.ip_hint : ''}${ev.detail && ev.detail.reason ? ' · ' + ev.detail.reason : ''}</div>
        </span>
        <button class="btn btn-sm" onClick=${() => resolve(ev, 'approve')} disabled=${st.busy === 'review-' + ev.id} data-pr-approve=${ev.id}>Approve &amp; pay</button>
        <button class="btn btn-sm btn-outline" onClick=${() => resolve(ev, 'reject')} disabled=${st.busy === 'review-' + ev.id} data-pr-reject=${ev.id}>Reject</button>
      </div>`)}

      <!-- ── 5. EMBED ON YOUR OWN SITE ─────────────────────────────────────────────────── -->
      <h3 class="font-semibold text-gray-700 mt-6 mb-2">Put this campaign on your own site</h3>
      ${!st.embed && html`<p class="text-sm text-gray-500">The embed snippet needs the workspace address first (Settings → Address). Give the workspace an address and this panel fills in.</p>`}
      ${st.embed && html`<div data-pr-embed>
        <p class="text-sm text-gray-600 mb-2">Paste this where the campaign should appear. It is an iframe: the campaign keeps its own styling, and the link is signed and expires in ${Math.round((st.embed.expires_in_seconds || 0) / 86400)} days — copy a fresh one before it lapses.</p>
        <textarea class="input" rows="4" readonly style="font-family:monospace;font-size:12px" data-pr-embed-code>${st.embed.iframe}</textarea>
        <div class="flex gap-2 mt-2">
          <button class="btn btn-sm" onClick=${copyEmbed}>Copy embed code</button>
          <a class="btn btn-sm btn-outline" href=${st.embed.url} target="_blank" rel="noopener">Open the embedded page</a>
        </div>
        <p class="text-xs text-gray-500 mt-2">${st.embed.note || ''}</p>
      </div>`}
    </div>`}
  </div>`;
};

register({
  nav: [{ order: 7.5, id: 'points-and-rewards', label: 'Points & rewards', icon: '✨' }],
  views: { 'points-and-rewards': PointsRewardsView },
});

Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "points-and-rewards": {
    title: "Points & rewards",
    desc: "The five ways a customer earns something beyond one play: the actions that pay points (a verified purchase, a quiz, a signed page visit, a webhook from your own system, a daily streak), the reward tiers those points unlock, the coupon pool behind each tier, the codes actually handed out, and the completions held for your review before any points are paid. A completion is paid once and only once — the database refuses the retry, so a double-click or a repeated webhook cannot pay twice. A coupon code leaves the pool exactly once, so two winners can never be handed the same one.",
    actions: ["Add an action participants can complete for points", "Set how many points it pays and how often one person may do it", "Add a reward tier and the points it needs", "Paste a batch of coupon codes and see how many are left", "Approve or reject a completion that was held as a duplicate or self-referral", "Copy the iframe snippet to put the campaign on your own website"],
    guideHref: '/admin-guide.html#points-and-rewards'
  }
});
