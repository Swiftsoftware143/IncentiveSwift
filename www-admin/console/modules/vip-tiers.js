/* IncentiveSwift admin console — module `vip-tiers`.
 *
 * Screens owned here: vip-tiers (navigable as “VIP levels”).
 *
 * THE ENDPOINT FAMILY THIS MODULE OWNS — and nothing else:
 *   GET /api/v1/campaigns/:slug/vip-tiers
 * It also READS one shared answer it never writes: GET /campaigns (the picker every screen uses).
 *
 * BLAST RADIUS (David's rule, 2026-12-02 — modularity is blast radius). The VIP read used to sit
 * inside the `growth` screen's single Promise.all, so a dead vip-tiers route emptied standings and
 * the white-label card with it. Here the only reads are the picker and the tiers, each with its own
 * catch: a dead route paints an error card inside THIS screen and leaves every other panel alone.
 *
 * READ-ONLY BY DESIGN. A member's level is not a field an operator sets: it is the ENGINE's answer
 * (mechanics::loyalty_checkin::resolve_tier — highest rung whose min_points <= the member's own
 * balance) and the engine writes it to loyalty_members.tier_id after every award. This screen shows
 * that stored rung beside the rung the balance resolves to, so the view and the engine's arithmetic
 * can be checked as one number, and it never writes a member's tier. Levels, perks and multipliers
 * are edited on the Loyalty Programs screen, which is where the write belongs.
 */

import { API, S, html, plural, renderApp, setViewHash, viewState, register } from '../core.js';

/* A deep link to another screen. `go` is a LOCAL helper (the shell exports setViewHash, not go). */
const go = (id) => { S.view = id; setViewHash(id); renderApp(); };

const fmtPoints = (n) => Number(n || 0).toLocaleString();

const perksOf = (t) => {
  const p = t && t.perks;
  if (Array.isArray(p)) return p.filter(x => typeof x === 'string' && x.trim());
  return [];
};

const VipTiersView = () => {
  const st = viewState('vip-tiers', {
    campaigns: [], slug: '', data: null, pickerErr: '', err: ''
  });
  if (!st._loaded) { st._loaded = true; loadCampaigns(); }

  const route = () => '/campaigns/' + encodeURIComponent(st.slug) + '/vip-tiers';

  /* Each read has its own try/catch ON PURPOSE — see the blast-radius note at the top. */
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
    if (st.slug) loadTiers();
  }

  async function loadTiers() {
    if (!st.slug) return;
    try {
      st.data = await API.get(route());
      st.err = '';
    } catch (e) {
      st.data = null;
      st.err = 'Could not load this campaign’s VIP levels: ' + ((e && e.message) || e);
    }
    renderApp();
  }

  function pick(slug) {
    st.slug = slug; st.data = null; st.err = '';
    renderApp(); loadTiers();
  }

  const D = st.data;
  const tiers = (D && D.tiers) || [];
  const members = (D && D.members) || [];
  const onLevel = members.filter(m => m.stored_tier || m.engine_tier).length;
  const disagree = members.filter(m => m.matches_engine === false).length;

  const perkChips = (t) => {
    const ps = perksOf(t);
    if (ps.length === 0) {
      return html`<span class="text-xs text-gray-400" data-vip-tier-perks=${t.id}>No perk listed — add them on Loyalty Programs.</span>`;
    }
    return html`<span data-vip-tier-perks=${t.id} data-vip-tier-perk-count=${ps.length}>
      ${ps.map(p => html`<span class="badge badge-blue" style="margin:1px 3px 1px 0">${p}</span>`)}
    </span>`;
  };

  const tierRow = (t) => html`<tr data-vip-tier-row=${t.id} data-vip-tier-name=${t.name}>
      <td>
        <span style=${'display:inline-block;width:10px;height:10px;border-radius:50%;background:' + (t.color || '#6B7280') + ';margin-right:6px'}></span>
        <span class="font-medium">${t.name}</span>
      </td>
      <td class="text-sm" data-vip-tier-min=${t.min_points}>${fmtPoints(t.min_points)}</td>
      <td class="text-sm font-semibold" data-vip-tier-multiplier=${t.multiplier}>${t.multiplier}×</td>
      <td>${perkChips(t)}</td>
      <td class="text-sm" data-vip-tier-members=${t.members || 0}>${plural(t.members || 0, 'member', 'members')}</td>
    </tr>`;

  const memberRow = (m) => {
    const match = m.matches_engine;
    const cell = (v) => v ? html`<span class="font-medium">${v}</span>` : html`<span class="text-gray-400">—</span>`;
    return html`<tr data-vip-member-id=${m.id} data-vip-member-name=${m.member}
                   data-vip-stored=${m.stored_tier || ''} data-vip-engine=${m.engine_tier || ''}
                   data-vip-match=${String(!!match)}>
      <td class="text-sm">
        <div class="font-medium">${m.member}</div>
        <div class="text-xs text-gray-500">${m.email || ''}</div>
      </td>
      <td class="text-sm" data-vip-member-points=${m.points_balance}>${fmtPoints(m.points_balance)}</td>
      <td class="text-sm" data-vip-engine-cell>${cell(m.engine_tier)}
        ${m.engine_multiplier != null && m.engine_tier ? html`<span class="text-xs text-gray-500"> · ${m.engine_multiplier}×</span>` : ''}</td>
      <td class="text-sm" data-vip-stored-cell>${cell(m.stored_tier)}
        ${m.stored_multiplier != null && m.stored_tier ? html`<span class="text-xs text-gray-500"> · ${m.stored_multiplier}×</span>` : ''}</td>
      <td data-vip-match-cell>
        ${match
          ? html`<span class="badge badge-green">matches the engine</span>`
          : html`<span class="badge badge-yellow" title="The level on the member's record is not the level their balance resolves to — the engine rewrites it on the member's next award.">engine has not rewritten this yet</span>`}
      </td>
    </tr>`;
  };

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-3">
      <div>
        <h1 class="text-2xl font-bold">VIP levels</h1>
        <p class="text-xs text-gray-500">The ladder the check-in engine actually uses — each rung's multiplier and what it unlocks, and the rung every member stands on right now.</p>
      </div>
      <select class="input" value=${st.slug} onChange=${e => pick(e.target.value)} data-vip-campaign>
        ${st.campaigns.map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>

    ${st.pickerErr && html`<div class="card mb-4" data-vip-picker-err style="border-left:4px solid #dc2626">${st.pickerErr}</div>`}
    ${st.err && html`<div class="card mb-4" data-vip-err style="border-left:4px solid #dc2626">${st.err}</div>`}

    ${!st.slug && !st.pickerErr && html`<div class="card text-sm text-gray-600">No campaign yet. A VIP ladder belongs to a campaign — create one on the <strong>Campaigns</strong> screen first.</div>`}

    ${D && html`<div class="card mb-4" data-vip-tiers>
      <div class="flex items-center justify-between flex-wrap gap-2 mb-2">
        <h2 class="text-lg font-semibold">Levels on this campaign</h2>
        <span class="badge ${D.enabled ? 'badge-green' : 'badge-yellow'}" data-vip-enabled>${D.enabled ? 'Multipliers on' : 'Multipliers off'}</span>
      </div>
      <p class="text-sm text-gray-600 mb-2" data-vip-guide>${D.guide}</p>
      <p class="text-xs text-gray-500 mb-4" data-vip-inline-guide>Read-only: the engine resolves a member’s level from their own point balance (highest rung whose threshold they have reached) and writes it to their record after every award, so nobody’s level is set by hand — edit the rungs, their perks and multipliers on <strong>Loyalty Programs</strong>, and the next award moves every member the change reaches.</p>

      ${!D.enabled && D.note && html`<div class="text-sm text-gray-600 mb-3" data-vip-off-note>${D.note}</div>`}
      ${D.enabled === false && !D.note && html`<div class="text-sm text-gray-600 mb-3" data-vip-off-note>A VIP level multiplies every point a member earns. This campaign has no loyalty programme linked, so no member stands on a level.</div>`}

      ${tiers.length > 0
        ? html`<div class="overflow-x-auto"><table class="table w-full text-sm">
            <thead><tr><th>Level</th><th>From points</th><th>Multiplier</th><th>What it unlocks</th><th>Members on it</th></tr></thead>
            <tbody>${tiers.map(tierRow)}</tbody>
          </table></div>`
        : html`<div class="text-sm text-gray-500 mb-4" data-vip-no-tiers>No level is defined on this campaign’s programme yet. Add the rungs, their perks and multipliers on the <strong>Loyalty Programs</strong> screen — the check-in engine reads them from there.</div>`}

      <div class="mt-6" data-vip-members>
        <div class="flex items-center justify-between flex-wrap gap-2 mb-2">
          <h3 class="text-md font-semibold">Each member’s current level</h3>
          <span class="badge badge-blue" data-vip-member-count>${plural(members.length, 'member', 'members')} · ${plural(onLevel, 'on a level', 'on a level')}${disagree > 0 ? ' · ' + disagree + ' awaiting the engine' : ''}</span>
        </div>
        ${members.length > 0
          ? html`<div class="overflow-x-auto"><table class="table w-full text-sm">
              <thead><tr><th>Member</th><th>Points</th><th>Level their balance resolves to</th><th>Level on their record</th><th></th></tr></thead>
              <tbody>${members.map(memberRow)}</tbody>
            </table></div>
            <p class="text-xs text-gray-500 mt-2">Both columns are the same rule: the right-hand one is what the engine wrote to the member’s record at their last award, the left-hand one is that rule re-run against their balance today. A yellow chip means the engine has not rewritten the record since the balance moved — it does so on the member’s next award.</p>`
          : html`<div class="text-sm text-gray-500" data-vip-no-members>Nobody has joined this campaign’s loyalty programme yet. A member appears here the moment their first check-in lands, with the level the engine resolved for them.</div>`}
      </div>

      <div class="flex items-center justify-between flex-wrap gap-2 mt-4">
        <span class="text-xs text-gray-500">Standings and badge rules are their own screens; this one owns the VIP ladder and each member's rung.</span>
        <div class="flex items-center gap-2 flex-wrap">
          <button class="btn btn-sm btn-outline" data-vip-open-loyalty onClick=${() => go('loyalty')}>Open Loyalty Programs</button>
          <button class="btn btn-sm btn-outline" data-vip-open-growth onClick=${() => go('growth')}>Open Growth</button>
        </div>
      </div>
    </div>`}
  </div>`;
};

register({
  // 16.7 keeps the referral/growth screens adjacent without renumbering the nav below them
  // (the shell sorts numerically, so a fractional order is legal — same trick as badges).
  nav: [{ order: 16.7, id: 'vip-tiers', label: 'VIP levels', icon: '👑' }],
  views: { 'vip-tiers': VipTiersView },
});

/* The inline guide for the screen this module owns. Kept here so the screen, its nav line and its
 * guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "vip-tiers": {
    title: "VIP levels",
    desc: "The VIP ladder per campaign: every rung with the points it starts at, the multiplier it applies to each point earned, what it unlocks (perks), how many members stand on it, and each member's current rung. The rung is the engine's answer, not a field an operator sets: the check-in engine resolves the highest rung whose threshold the member's own balance has reached and writes it to their record after every award. The screen shows that stored rung beside the rung their balance resolves to today, so the view and the engine's arithmetic can be checked as one number.",
    actions: [
      "Read every level, its multiplier and what it unlocks",
      "See how many members stand on each level",
      "See each member's current level and whether it matches the engine",
      "Open Loyalty Programs to edit the rungs, perks and multipliers"
    ],
    guideHref: '/admin-guide.html#vip-levels'
  }
});
