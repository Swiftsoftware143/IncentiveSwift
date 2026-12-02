/* IncentiveSwift admin console — module `referral-ladder`.
 *
 * Screens owned here: referral-ladder.
 *
 * THE ENDPOINT FAMILY THIS MODULE OWNS — and nothing else:
 *   GET  /api/v1/campaigns/:slug/referral-ladder
 *   PUT  /api/v1/campaigns/:slug/referral-ladder
 * It also READS two shared answers it never writes: GET /campaigns (the picker every screen uses)
 * and GET /loyalty/check-plan (the tier_features plan state). Ownership means "the only screen that
 * calls the ladder routes", not "the only screen that reads the campaign list".
 *
 * BLAST RADIUS (David's rule, 2026-12-02 — modularity is blast radius). This screen was split out
 * of the `growth` module (kanban t_8339f328). That screen read six endpoints in ONE Promise.all, so
 * one failing read (white-label, standings, badges) emptied the referral ladder with it. Here every
 * read has its OWN catch: a dead ladder endpoint paints an error card inside this screen and leaves
 * every other panel untouched. Deleting this file and its import line in ../app.js removes exactly
 * this screen, its nav line, its guide and its API calls — and nothing else.
 *
 * THE PLAN GATE. The ladder is the Loyalty module's own terms, so the plan state shown here is read
 * from `tier_features` through the EXISTING GET /loyalty/check-plan (feature key
 * module_loyalty_program) — the same answer handlers/loyalty.rs::plan_allows_loyalty enforces on
 * create_program. No new flag, no second gate: a plan that excludes Loyalty cannot create the
 * programme a ladder saves into, and this screen says so instead of letting a save fail blind.
 */

import { API, S, html, plural, renderApp, setViewHash, viewState, register } from '../core.js';

/* A deep link to another screen. `go` is a LOCAL helper (the shell exports setViewHash, not go) —
 * defining it here keeps this module independent of any other module's file. */
const go = (id) => { S.view = id; setViewHash(id); renderApp(); };

const fmtDay = (s) => {
  if (!s) return '—';
  const d = new Date(s);
  return isNaN(d.getTime()) ? '—' : d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
};

const tierLabel = (s) => s ? String(s).replace(/[-_]+/g, ' ').replace(/\b\w/g, c => c.toUpperCase()) : 'current';

const ReferralLadderView = () => {
  const st = viewState('referral-ladder', {
    campaigns: [], slug: '', data: null, draft: null, gate: null,
    busy: false, msg: '', err: '', pickerErr: ''
  });
  if (!st._loaded) { st._loaded = true; loadCampaigns(); loadGate(); }

  const route = () => '/campaigns/' + encodeURIComponent(st.slug) + '/referral-ladder';

  /* Each read below has its own try/catch ON PURPOSE — see the blast-radius note at the top. */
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
    if (st.slug) loadLadder();
  }

  async function loadGate() {
    try { st.gate = await API.get('/loyalty/check-plan'); }
    catch (e) { st.gate = null; }   // an unreachable check is NOT "your plan excludes this"
    renderApp();
  }

  async function loadLadder() {
    if (!st.slug) return;
    st.err = '';
    try {
      const d = await API.get(route());
      st.data = d;
      st.draft = Object.assign({}, d.ladder || {});
    } catch (e) {
      st.data = null;
      st.draft = null;
      st.err = 'Could not load the referral ladder for this campaign: ' + ((e && e.message) || e);
    }
    renderApp();
  }

  function pick(slug) {
    st.slug = slug; st.data = null; st.draft = null; st.msg = ''; st.err = '';
    renderApp(); loadLadder();
  }

  const setF = (k, v) => {
    st.draft = Object.assign({}, st.draft, { [k]: v });
    st.msg = ''; renderApp();
  };

  async function save() {
    if (!st.draft) return;
    st.busy = true; st.msg = ''; st.err = ''; renderApp();
    // Send exactly the six fields the route reads, coerced to numbers — a text input left empty
    // must not reach the server as "" (the route answers 400 for a non-integer).
    const n = (v) => { const p = parseInt(v, 10); return isNaN(p) ? 0 : p; };
    const body = {
      referrer_points: n(st.draft.referrer_points),
      referee_points: n(st.draft.referee_points),
      milestone_count: n(st.draft.milestone_count),
      milestone_bonus: n(st.draft.milestone_bonus),
      velocity_per_hour: n(st.draft.velocity_per_hour) || 30,
      block_same_ip: st.draft.block_same_ip !== false
    };
    try {
      const r = await API.put(route(), body);
      // Answer with what the SERVER now holds (the route re-reads the row), never with the draft.
      st.data = r;
      st.draft = Object.assign({}, r.ladder || {});
      const L = r.ladder || {};
      st.msg = 'Saved. A referral now pays ' + L.referrer_points + ' to the sharer and ' +
        L.referee_points + ' to the friend' +
        (L.milestone_count > 0 ? ', plus a ' + L.milestone_bonus + '-point bonus every ' +
          plural(L.milestone_count, 'joined friend', 'joined friends') : '') + '.';
    } catch (e) {
      st.msg = '';
      st.err = 'Could not save the ladder: ' + ((e && e.message) || e);
    }
    st.busy = false; renderApp();
  }

  const D = st.data;
  const L = st.draft || {};
  const gateOff = !!(st.gate && st.gate.loyalty_enabled === false);
  const linked = !!(D && D.linked);
  const num = (k, label, hint, min) => html`<label class="block text-sm mb-3">
      <span class="font-medium">${label}</span>
      <span class="block text-xs text-gray-500 mb-1">${hint}</span>
      <input type="number" class="input w-full" min=${min == null ? 0 : min} data-ladder-field=${k}
             value=${L[k] == null ? 0 : L[k]} onChange=${e => setF(k, parseInt(e.target.value, 10) || 0)} />
    </label>`;

  /* ── the ladder, drawn ──────────────────────────────────────────────────────────────────────
     The steps the engine actually follows: a friend joins (both sides paid), that repeats for
     every friend, and every N friends the milestone bonus lands. Drawn from the DRAFT, so editing
     a number redraws the ladder before anything is saved. */
  const mc = Math.max(0, parseInt(L.milestone_count, 10) || 0);
  const mb = Math.max(0, parseInt(L.milestone_bonus, 10) || 0);
  const milestones = (mc > 0 && mb > 0) ? [1, 2, 3].map(k => ({ at: mc * k, bonus: mb })) : [];
  const rp = L.referrer_points == null ? 0 : L.referrer_points;
  const fp = L.referee_points == null ? 0 : L.referee_points;

  const stepCard = (key, title, body) => html`<div class="card" data-ladder-step=${key} style="padding:14px">
      <div class="text-xs uppercase text-gray-500 mb-1">${title}</div>
      ${body}
    </div>`;

  const R = (D && D.referrals) || { total: 0, converted: 0, flagged: 0 };
  const P = (D && D.paid) || { referrer_points: 0, referee_points: 0, milestone_points: 0 };

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-3">
      <div>
        <h1 class="text-2xl font-bold">Referral ladder</h1>
        <p class="text-xs text-gray-500">What one referral pays, per campaign — the terms the referral engine reads.</p>
      </div>
      <select class="input" value=${st.slug} onChange=${e => pick(e.target.value)} data-ladder-campaign>
        ${st.campaigns.map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>

    ${st.pickerErr && html`<div class="card mb-4" data-ladder-picker-err style="border-left:4px solid #dc2626">${st.pickerErr}</div>`}
    ${st.err && html`<div class="card mb-4" data-referral-ladder-err style="border-left:4px solid #dc2626">${st.err}</div>`}
    ${st.msg && html`<div class="card mb-4" data-referral-ladder-msg style="border-left:4px solid #16a34a">${st.msg}</div>`}

    ${gateOff && html`<div class="card mb-4" data-ladder-plan-gate="disabled" style="border-left:4px solid #f59e0b;background:#fffbeb">
      <div class="flex items-center justify-between flex-wrap gap-3">
        <div>
          <div class="font-bold">Loyalty is not part of your ${tierLabel(st.gate.plan_tier)} plan</div>
          <div class="text-sm text-gray-600">${st.gate.message || 'The referral ladder is the Loyalty module’s own terms.'} A programme you already have keeps working — this app only gates <em>creating</em> one — but without a plan that includes Loyalty there is no new programme for a ladder to save into.</div>
        </div>
        <button class="btn btn-sm btn-green" data-ladder-upgrade onClick=${() => go('my-plan')}>See plans</button>
      </div>
    </div>`}

    ${!st.slug && !st.pickerErr && html`<div class="card text-sm text-gray-600">No campaign yet. A referral ladder belongs to a campaign — create one on the <strong>Campaigns</strong> screen first.</div>`}

    ${D && html`<div class="card mb-4" data-referral-ladder>
      <h2 class="text-lg font-semibold">The ladder, step by step</h2>
      <p class="text-sm text-gray-600 mb-3" data-referral-ladder-guide>${D.guide}</p>

      <div class="grid grid-cols-1 md:grid-cols-3 gap-3 mb-4" data-ladder-steps>
        ${stepCard('join', 'Step 1 — a friend joins',
          html`<div class="font-semibold" data-ladder-step-referrer>${rp} points to the sharer</div>
                <div class="text-sm text-gray-600" data-ladder-step-referee>${fp} points to the friend</div>`)}
        ${stepCard('repeat', 'Step 2 — every joined friend',
          html`<div class="font-semibold">Repeats step 1</div>
                <div class="text-sm text-gray-600">${plural(R.total, 'referral', 'referrals')} recorded, ${R.converted} joined</div>`)}
        ${stepCard('milestone', 'Step 3 — milestone bonus',
          mc > 0 && mb > 0
            ? html`<div class="font-semibold" data-ladder-milestone-on>+${mb} points every ${plural(mc, 'joined friend', 'joined friends')}</div>
                   <div class="text-sm text-gray-600">${milestones.map(m => 'at ' + m.at).join(', ')}</div>`
            : html`<div class="font-semibold text-gray-500" data-ladder-milestone-off>Off</div>
                   <div class="text-sm text-gray-600">Set a milestone count and a bonus to switch it on.</div>`)}
      </div>

      ${milestones.length > 0 && html`<div class="flex flex-wrap gap-2 mb-4">
        ${milestones.map(m => html`<span class="badge badge-blue" data-ladder-milestone-at=${m.at}>${m.at} friends → +${m.bonus}</span>`)}
      </div>`}

      ${!linked && html`<div class="card mb-4" data-ladder-unlinked style="border-left:4px solid #f59e0b;background:#fffbeb">
        <div class="font-bold">This campaign has no loyalty programme linked</div>
        <div class="text-sm text-gray-600">The numbers below are the campaign’s legacy config. A referral pays into a member’s points balance, so saving needs a programme — and the save route refuses with the same sentence. Add or link one on <strong>Loyalty Programs</strong> first.</div>
        <button class="btn btn-sm btn-outline mt-2" data-ladder-open-loyalty onClick=${() => go('loyalty')}>Open Loyalty Programs</button>
      </div>`}

      <h3 class="text-md font-semibold mb-2">Edit what one referral pays</h3>
      <div class="grid grid-cols-1 md:grid-cols-2 gap-x-6">
        ${num('referrer_points', 'Points to the sharer', 'Paid when a friend joins through this member’s link.')}
        ${num('referee_points', 'Points to the friend', 'The other half of the double-sided reward. 0 pays the friend nothing.')}
        ${num('milestone_count', 'Milestone after N joined friends', 'Every time a member reaches this many joined friends the bonus below lands. 0 turns the milestone off.')}
        ${num('milestone_bonus', 'Milestone bonus points', 'Paid on top of the per-friend reward at each milestone.')}
        ${num('velocity_per_hour', 'Abuse ceiling: joined friends per hour', 'More joined friends than this from one code in an hour is refused and flagged. 0 turns the ceiling off.', 1)}
      </div>
      <label class="flex items-center gap-2 text-sm mb-3">
        <input type="checkbox" data-ladder-field="block_same_ip"
               checked=${L.block_same_ip !== false} onChange=${e => setF('block_same_ip', e.target.checked)} />
        Refuse a reward when the friend joins from the same IP address as the sharer
      </label>
      <div class="flex items-center gap-3 flex-wrap">
        <button class="btn btn-green" data-referral-ladder-save disabled=${st.busy || !linked}
                title=${linked ? '' : 'Link a loyalty programme first — a referral pays into a points balance.'}
                onClick=${() => save()}>Save referral ladder</button>
        ${st.busy && html`<span class="text-xs text-gray-500">Saving…</span>`}
        <span class="text-xs text-gray-500">Paid so far: ${P.referrer_points} to sharers, ${P.referee_points} to friends, ${P.milestone_points} in milestone bonuses.</span>
      </div>
    </div>`}

    ${D && html`<div class="card mb-4" data-ladder-history>
      <h2 class="text-lg font-semibold">What this ladder has actually paid</h2>
      <p class="text-sm text-gray-600 mb-3">Read from this campaign’s own referral ledger. A zero under “to friends” means no friend-side reward has landed yet — the referral credit that existed before the ladder paid the sharer only, and historical rows are left as they were.</p>
      <div class="grid grid-cols-1 md:grid-cols-3 gap-3 mb-4">
        <div><div class="text-xs uppercase text-gray-500">To sharers</div><div class="text-xl font-semibold" data-ladder-paid-referrer>${P.referrer_points}</div></div>
        <div><div class="text-xs uppercase text-gray-500">To friends</div><div class="text-xl font-semibold" data-ladder-paid-referee>${P.referee_points}</div></div>
        <div><div class="text-xs uppercase text-gray-500">Milestone bonuses</div><div class="text-xl font-semibold" data-ladder-paid-milestone>${P.milestone_points}</div></div>
      </div>
      <p class="text-sm text-gray-600 mb-2" data-ladder-counts>${plural(R.total, 'referral', 'referrals')} recorded on this campaign, ${R.converted} converted, ${R.flagged} refused by the abuse rules.</p>
      ${(D.recent_rewards || []).length > 0 && html`<table class="table w-full text-sm">
        <thead><tr><th>When</th><th>Side</th><th>Points</th><th>Detail</th></tr></thead>
        <tbody>${(D.recent_rewards || []).map(r => html`<tr data-ladder-reward>
          <td>${fmtDay(r.at)}</td><td>${r.side}</td><td>${r.points}</td><td class="text-xs">${r.detail}</td>
        </tr>`)}</tbody>
      </table>`}
      ${(D.recent_rewards || []).length === 0 && html`<div class="text-sm text-gray-500">No referral reward has been logged on this campaign yet. The first one appears here the moment a member’s link brings a friend in.</div>`}
    </div>`}
  </div>`;
};

register({
  nav: [{ order: 15, id: 'referral-ladder', label: 'Referral ladder', icon: '🪜' }],
  views: { 'referral-ladder': ReferralLadderView },
});

/* The inline guide for the screen this module owns. Kept here so the screen, its nav line and its
 * guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "referral-ladder": {
    title: "Referral ladder",
    desc: "What one referral pays, per campaign: points to the member who shared the link, points to the friend who joined, the milestone bonus every N joined friends, and the abuse rules that refuse a reward from the same person or the same address. The screen also reads back what this ladder has actually paid, by side.",
    actions: ["Set what a referral pays the sharer and the friend", "Turn the milestone bonus on or off", "Read what the ladder has paid so far"],
    guideHref: '/admin-guide.html#referral-ladder'
  }
});
