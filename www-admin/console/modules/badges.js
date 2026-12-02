/* IncentiveSwift admin console — module `badges`.
 *
 * Screens owned here: badges.
 *
 * THE ENDPOINT FAMILY THIS MODULE OWNS — and nothing else:
 *   GET    /api/v1/campaigns/:slug/badges
 *   POST   /api/v1/campaigns/:slug/badges
 *   DELETE /api/v1/campaigns/:slug/badges/:id
 * It also READS one shared answer it never writes: GET /campaigns (the picker every screen uses).
 *
 * BLAST RADIUS (David's rule, 2026-12-02 — modularity is blast radius). Badge rules used to be read
 * inside the `growth` screen's single Promise.all, so a dead badges route emptied standings, VIP
 * levels and the white-label card with it — and the badge card itself was never even rendered. Here
 * the only reads are the picker and the badges, each with its own catch: a dead badges route paints
 * an error card inside THIS screen and leaves every other panel untouched.
 *
 * NO MANUAL TAGGING. A badge is a RULE (points, lifetime points, joined friends, check-ins, streak)
 * evaluated by `referral_engine::evaluate_badges` against a member's real totals at the moment a
 * reward lands. This screen never writes `member_badges`; it only defines the rule and shows who the
 * engine awarded it to. Deleting retires the definition — awards already held stay on the record,
 * because a badge is history, not a permission.
 */

import { API, S, html, plural, renderApp, setViewHash, viewState, register } from '../core.js';

/* A deep link to another screen. `go` is a LOCAL helper (the shell exports setViewHash, not go). */
const go = (id) => { S.view = id; setViewHash(id); renderApp(); };

const fmtWhen = (s) => {
  if (!s) return '—';
  const d = new Date(s);
  return isNaN(d.getTime()) ? '—' : d.toLocaleString(undefined, {
    year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit'
  });
};

const RULE_TEXT = {
  points: 'Points balance reaches',
  lifetime_points: 'Lifetime points reach',
  referrals: 'Joined friends reach',
  checkins: 'Check-ins reach',
  streak: 'Check-in streak reaches'
};

const ruleSentence = (b) =>
  (RULE_TEXT[b.rule_kind] || b.rule_kind) + ' ' + b.threshold +
  (b.rule_kind === 'streak' ? ' in a row' : '');

const BLANK = () => ({ key: '', name: '', description: '', rule_kind: 'points', threshold: 10, color: '#4f46e5' });

const BadgesView = () => {
  const st = viewState('badges', {
    campaigns: [], slug: '', data: null, form: BLANK(),
    pickerErr: '', err: '', msg: '', busy: '', deleting: ''
  });
  if (!st._loaded) { st._loaded = true; loadCampaigns(); }

  const route = () => '/campaigns/' + encodeURIComponent(st.slug) + '/badges';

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
    if (st.slug) loadBadges();
  }

  async function loadBadges() {
    if (!st.slug) return;
    try {
      st.data = await API.get(route());
      st.err = '';
    } catch (e) {
      st.data = null;
      st.err = 'Could not load this campaign’s badges: ' + ((e && e.message) || e);
    }
    renderApp();
  }

  function pick(slug) {
    st.slug = slug; st.data = null; st.form = BLANK();
    st.msg = ''; st.err = ''; st.deleting = '';
    renderApp(); loadBadges();
  }

  /* Text fields are stored WITHOUT a re-render: rebuilding an input per keystroke drops the caret. */
  const set = (k, v) => { st.form[k] = v; };

  async function createBadge() {
    const f = st.form;
    if (!f.key.trim() || !f.name.trim()) {
      st.err = 'A badge needs a key and a name before it can be saved.';
      renderApp();
      return;
    }
    st.busy = 'create'; st.err = ''; st.msg = '';
    renderApp();
    try {
      const body = {
        key: f.key.trim(), name: f.name.trim(), description: f.description.trim(),
        rule_kind: f.rule_kind, threshold: Number(f.threshold) || 0, color: f.color
      };
      const r = await API.post(route(), body);
      st.msg = r.message || 'Badge created. It is awarded by its rule from now on.';
      st.form = BLANK();
      await loadBadges();
    } catch (e) {
      st.err = 'Could not create that badge: ' + ((e && e.message) || e);
    }
    st.busy = '';
    renderApp();
  }

  async function deleteBadge(b) {
    if (!confirm('Retire the “' + b.name + '” rule? Members who already earned it keep it; no new award is given.')) return;
    st.busy = b.id; st.err = ''; st.msg = '';
    renderApp();
    try {
      const r = await API.del(route() + '/' + b.id);
      st.msg = r.message || 'Badge retired. Members who already earned it keep it.';
      st.deleting = '';
      await loadBadges();
    } catch (e) {
      st.err = 'Could not retire that badge: ' + ((e && e.message) || e);
    }
    st.busy = '';
    renderApp();
  }

  const D = st.data;
  const badges = (D && D.badges) || [];
  const awards = (D && D.recent_awards) || [];
  const kinds = (D && D.rule_kinds) || Object.keys(RULE_TEXT);
  const held = badges.reduce((n, b) => n + (b.awarded || 0), 0);

  const holderLine = (b) => {
    const hs = b.holders || [];
    if (hs.length === 0) {
      return html`<span class="text-gray-400" data-badge-holders=${b.id}>Nobody yet — the first member whose real total satisfies the rule is awarded it automatically.</span>`;
    }
    const shown = hs.slice(0, 6).join(', ');
    const more = hs.length > 6 ? ' +' + (hs.length - 6) + ' more' : '';
    return html`<span data-badge-holders=${b.id} data-badge-holder-count=${hs.length} title=${hs.join(', ')}>${shown}${more}</span>`;
  };

  const badgeRow = (b) => html`<tr data-badge-row=${b.id} data-badge-key=${b.key}>
      <td>
        <div class="font-medium">
          <span style=${'display:inline-block;width:10px;height:10px;border-radius:50%;background:' + (b.color || '#4f46e5') + ';margin-right:6px'}></span>${b.name}
        </div>
        <div class="text-xs text-gray-500 font-mono">${b.key}</div>
      </td>
      <td class="text-sm" data-badge-rule>${ruleSentence(b)}</td>
      <td class="text-xs text-gray-600">${b.description || '—'}</td>
      <td>
        <div class="text-sm font-semibold" data-badge-awarded=${b.id}>${plural(b.awarded || 0, 'holder', 'holders')}</div>
        <div class="text-xs text-gray-500">${holderLine(b)}</div>
      </td>
      <td>
        ${st.deleting === b.id
          ? html`<div class="flex items-center gap-2">
              <button class="btn btn-sm btn-red" data-badges-confirm-delete=${b.id}
                      disabled=${st.busy === b.id}
                      onClick=${() => deleteBadge(b)}>${st.busy === b.id ? 'Retiring…' : 'Retire rule'}</button>
              <button class="btn btn-sm btn-outline" data-badges-cancel-delete=${b.id}
                      onClick=${() => { st.deleting = ''; renderApp(); }}>Cancel</button>
            </div>`
          : html`<button class="btn btn-sm btn-outline" data-badges-delete=${b.id}
                     onClick=${() => { st.deleting = b.id; st.err = ''; st.msg = ''; renderApp(); }}>Delete…</button>`}
      </td>
    </tr>`;

  const awardRow = (a) => html`<tr data-badge-award=${a.key}>
      <td class="text-xs whitespace-nowrap">${fmtWhen(a.at)}</td>
      <td class="text-sm font-medium" data-badge-award-member>${a.member || 'Member'}</td>
      <td class="text-sm">${a.badge}</td>
      <td class="text-xs text-gray-500">${a.reason || '—'}</td>
    </tr>`;

  const f = st.form;

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-3">
      <div>
        <h1 class="text-2xl font-bold">Badges</h1>
        <p class="text-xs text-gray-500">A badge is a rule the engine awards from a member’s real totals — there is no manual tag anywhere on this screen.</p>
      </div>
      <select class="input" value=${st.slug} onChange=${e => pick(e.target.value)} data-badges-campaign>
        ${st.campaigns.map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>

    ${st.pickerErr && html`<div class="card mb-4" data-badges-picker-err style="border-left:4px solid #dc2626">${st.pickerErr}</div>`}
    ${st.err && html`<div class="card mb-4" data-badges-err style="border-left:4px solid #dc2626">${st.err}</div>`}
    ${st.msg && html`<div class="card mb-4" data-badges-msg style="border-left:4px solid #16a34a">${st.msg}</div>`}

    ${!st.slug && !st.pickerErr && html`<div class="card text-sm text-gray-600">No campaign yet. A badge belongs to a campaign — create one on the <strong>Campaigns</strong> screen first.</div>`}

    ${D && html`<div class="card mb-4" data-badges>
      <div class="flex items-center justify-between flex-wrap gap-2 mb-2">
        <h2 class="text-lg font-semibold">Badge rules on this campaign</h2>
        <span class="badge badge-blue" data-badges-count>${plural(badges.length, 'rule', 'rules')} · ${plural(held, 'award', 'awards')}</span>
      </div>
      <p class="text-sm text-gray-600 mb-2" data-badges-guide>${D.guide}</p>
      <p class="text-xs text-gray-500 mb-4" data-badges-inline-guide>Write the rule (what earns it) and the engine awards the badge the moment a member’s real totals satisfy it — this screen only defines rules and shows the holders the engine recorded, so nobody can be tagged by hand. Retiring a rule stops future awards; members who already hold the badge keep it.</p>

      ${badges.length > 0
        ? html`<div class="overflow-x-auto"><table class="table w-full text-sm">
            <thead><tr><th>Badge</th><th>Rule — what earns it</th><th>Description</th><th>Holders</th><th></th></tr></thead>
            <tbody>${badges.map(badgeRow)}</tbody>
          </table></div>`
        : html`<div class="text-sm text-gray-500 mb-4" data-badges-none>No badge rule on this campaign yet. Add one below — the defaults usually seed on first read, so an empty list means every rule has been retired.</div>`}

      <div class="mt-6" data-badges-create>
        <h3 class="text-md font-semibold mb-2">Add a badge rule</h3>
        <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
          <div>
            <label class="text-sm font-medium block mb-1" for="badge-key">Key</label>
            <input id="badge-key" class="input w-full font-mono" placeholder="vip_250" value=${f.key}
                   data-badges-input-key onInput=${e => set('key', e.target.value)} />
            <div class="text-xs text-gray-500 mt-1">Lowercase letters, digits and underscores — the badge’s stable name.</div>
          </div>
          <div>
            <label class="text-sm font-medium block mb-1" for="badge-name">Name</label>
            <input id="badge-name" class="input w-full" placeholder="VIP 250" value=${f.name}
                   data-badges-input-name onInput=${e => set('name', e.target.value)} />
          </div>
          <div>
            <label class="text-sm font-medium block mb-1" for="badge-rule">What earns it</label>
            <select id="badge-rule" class="input w-full" value=${f.rule_kind}
                    data-badges-input-rule onInput=${e => set('rule_kind', e.target.value)}>
              ${kinds.map(k => html`<option value=${k}>${RULE_TEXT[k] || k}</option>`)}
            </select>
          </div>
          <div>
            <label class="text-sm font-medium block mb-1" for="badge-threshold">Threshold</label>
            <input id="badge-threshold" class="input w-full" type="number" min="1" value=${f.threshold}
                   data-badges-input-threshold onInput=${e => set('threshold', e.target.value)} />
            <div class="text-xs text-gray-500 mt-1">${ruleSentence({ rule_kind: f.rule_kind, threshold: Number(f.threshold) || 0 })}</div>
          </div>
          <div>
            <label class="text-sm font-medium block mb-1" for="badge-desc">Description (optional)</label>
            <input id="badge-desc" class="input w-full" placeholder="Shown on the member’s record" value=${f.description}
                   data-badges-input-desc onInput=${e => set('description', e.target.value)} />
          </div>
          <div>
            <label class="text-sm font-medium block mb-1" for="badge-color">Colour</label>
            <input id="badge-color" class="input w-full" type="color" value=${f.color}
                   data-badges-input-color onInput=${e => set('color', e.target.value)} />
          </div>
        </div>
        <div class="flex items-center gap-2 mt-3">
          <button class="btn btn-green" data-badges-create-btn disabled=${st.busy === 'create'}
                  onClick=${createBadge}>${st.busy === 'create' ? 'Creating…' : 'Add badge rule'}</button>
          <span class="text-xs text-gray-500">The rule is evaluated on real totals — points balance, lifetime points, joined friends, check-ins or streak.</span>
        </div>
      </div>

      <div class="mt-6" data-badges-awards>
        <h3 class="text-md font-semibold mb-2">Awarded by the engine (${awards.length} most recent)</h3>
        ${awards.length > 0
          ? html`<div class="overflow-x-auto"><table class="table w-full text-sm">
              <thead><tr><th>Awarded at</th><th>Member</th><th>Badge</th><th>Why (rule snapshot)</th></tr></thead>
              <tbody>${awards.map(awardRow)}</tbody>
            </table></div>`
          : html`<div class="text-sm text-gray-500" data-badges-no-awards>Nobody holds a badge on this campaign yet. Awards appear here the moment the engine sees a member’s real total satisfy a rule — including the first point, once points land.</div>`}
      </div>

      <div class="flex items-center justify-between flex-wrap gap-2 mt-4">
        <span class="text-xs text-gray-500">Standings and VIP levels are their own screens; this one owns the badge rules and their holders.</span>
        <div class="flex items-center gap-2 flex-wrap">
          <button class="btn btn-sm btn-outline" data-badges-open-growth onClick=${() => go('growth')}>Open Growth</button>
          <button class="btn btn-sm btn-outline" data-badges-open-ladder onClick=${() => go('referral-ladder')}>Open Referral ladder</button>
        </div>
      </div>
    </div>`}
  </div>`;
};

register({
  // 16.6 keeps the four referral/growth screens adjacent without renumbering the nav below them
  // (the shell sorts numerically, so a fractional order is legal — same trick as referral-fraud).
  nav: [{ order: 16.6, id: 'badges', label: 'Badges', icon: '🏅' }],
  views: { badges: BadgesView },
});

/* The inline guide for the screen this module owns. Kept here so the screen, its nav line and its
 * guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "badges": {
    title: "Badges",
    desc: "Badge rules per campaign: what earns a badge (points, lifetime points, joined friends, check-ins or a streak), who the engine awarded it to, and a retire that stops future awards without untagging anyone. There is no manual tag — the referral and loyalty engine evaluates each rule against a member's real totals whenever a reward lands, so a badge on a member's record is evidence of something the member actually did.",
    actions: [
      "Add a badge rule and its threshold",
      "See who holds each badge and why the engine awarded it",
      "Delete a rule — members who already earned it keep it",
      "Read the engine's recent awards with their rule snapshots"
    ],
    guideHref: '/admin-guide.html#badges'
  }
});
