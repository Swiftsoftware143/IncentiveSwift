/* IncentiveSwift admin console — module `award`.
 *
 * ONE door for giving a bank reward to one person by hand (kanban t_3d47ac22): the reward bank
 * could only ever pay a spin-wheel win (and a points tier pointing at a reward). A contest winner
 * or someone the operator picks could not be paid at all.
 *
 * Screens owned here: reward-award ("Give a Reward") — pick a bank reward, type the person's email
 * address (and optionally the campaign the reward is for), press Give. The Judged-contests tally
 * (modules/gallery.js) imports AwardSelect from here so a winner is paid from the very row that
 * ranks them. Every control posts to the ONE server door, POST /rewards/:id/award, which writes
 * the SAME reward_deliveries row every win uses — this file has no send path of its own.
 *
 * Deleting this file + its import line in ../app.js removes this screen and the tally's award
 * control (gallery.js falls back to a one-line note).
 */
import { API, html, renderApp, viewState, register } from '../core.js';

/** POST /rewards/:id/award — the ONE award door. `body`: {email} or {entry_id} or {contact_id}. */
export const awardReward = (rewardId, body) =>
  API.post('/rewards/' + encodeURIComponent(rewardId) + '/award', body || {});

/** Active rewards of this account's bank, as a picker needs them. */
export const activeRewards = (d) =>
  ((d && (d.rewards || d)) || []).filter(r => r && r.is_active !== false);

/** The reward picker the tally renders beside each entry. */
export const AwardSelect = ({ rewards, value, onChange, disabled }) => html`<select
    class="input" style="min-width:170px" disabled=${disabled} value=${value || ''}
    onChange=${e => onChange(e.target.value)} data-award-pick>
    <option value="">Pick a reward…</option>
    ${(rewards || []).map(r => html`<option value=${r.id}>${r.name}${r.value_cents ? ' (' + (r.value_label || '') + ')' : ''}</option>`)}
  </select>`;

const AwardView = () => {
  const st = viewState('reward-award', {
    rewards: [], campaigns: [], rewardId: '', email: '', campaignId: '', msg: null, busy: false, loaded: false,
  });

  const load = async () => {
    try {
      const [rw, c] = await Promise.all([
        API.get('/rewards'),
        API.get('/campaigns').catch(() => ({ campaigns: [] })),
      ]);
      st.rewards = activeRewards(rw);
      st.campaigns = (c && (c.campaigns || c)) || [];
      if (!st.rewardId && st.rewards[0]) st.rewardId = st.rewards[0].id;
      st.loaded = true;
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; st.loaded = true; renderApp(); }
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const give = async () => {
    if (st.busy) return;
    if (!st.rewardId) { st.msg = { kind: 'err', text: 'Pick the reward you want to give.' }; renderApp(); return; }
    const email = (st.email || '').trim();
    if (!email || !email.includes('@')) { st.msg = { kind: 'err', text: 'Type the person’s email address — that is who the reward is sent to.' }; renderApp(); return; }
    st.busy = true;
    try {
      const body = { email: email };
      if (st.campaignId) body.campaign_id = st.campaignId;
      const d = await awardReward(st.rewardId, body);
      st.msg = { kind: 'ok', text: (d && d.sentence) || 'The reward was handed to the delivery queue.' };
      st.email = '';
    } catch (e) { st.msg = { kind: 'err', text: e.message }; }
    st.busy = false;
    renderApp();
  };

  return html`<div class="card">
    <div class="mb-4">
      <h2 class="text-lg font-bold text-gray-800">Give a reward</h2>
      <p class="text-sm text-gray-500 mt-1">Hand one reward from your Reward Bank to a person you choose — a contest winner, a helper, anyone. It goes through the same delivery queue, the same stock count and the same approval rule as a prize won in a campaign.</p>
    </div>

    ${st.msg && html`<div class="${st.msg.kind === 'err' ? 'text-red-600 bg-red-50' : 'text-emerald-700 bg-emerald-50'} text-sm p-2 rounded-lg mb-3" data-award-msg>${st.msg.text}</div>`}

    ${!st.rewards.length && st.loaded && html`<p class="text-sm text-gray-500">Your Reward Bank is empty — add a reward on the Reward Bank screen first.</p>`}

    ${st.rewards.length > 0 && html`<div class="grid gap-3" style="grid-template-columns:repeat(auto-fit,minmax(220px,1fr))">
      <div>
        <label class="text-xs font-medium text-gray-600 block mb-1">Reward</label>
        <select class="input" value=${st.rewardId} onChange=${e => { st.rewardId = e.target.value; renderApp(); }} data-award-reward>
          ${st.rewards.map(r => html`<option value=${r.id}>${r.name}</option>`)}
        </select>
      </div>
      <div>
        <label class="text-xs font-medium text-gray-600 block mb-1">Their email address</label>
        <input class="input" type="email" placeholder="winner@example.com" value=${st.email}
          onInput=${e => { st.email = e.target.value; }} data-award-email />
      </div>
      <div>
        <label class="text-xs font-medium text-gray-600 block mb-1">Campaign (optional)</label>
        <select class="input" value=${st.campaignId} onChange=${e => { st.campaignId = e.target.value; }} data-award-campaign>
          <option value="">Not tied to a campaign</option>
          ${st.campaigns.map(c => html`<option value=${c.id}>${c.name}</option>`)}
        </select>
      </div>
    </div>
    <div class="mt-3">
      <button class="btn btn-primary" disabled=${st.busy} onClick=${give} data-award-give>${st.busy ? 'Giving…' : 'Give this reward'}</button>
    </div>
    <p class="text-xs text-gray-500 mt-3">If the reward is worth more than your approval limit (or is set to always ask first), it waits on the Reward Bank screen under “Waiting for your approval” and nothing is sent until you approve it. The code and delivery status appear in “Recent deliveries”.</p>
    `}</div>`;
};

register({
  nav: [{ order: 10.6, id: 'reward-award', label: 'Give a Reward', icon: '🎁' }],
  views: { 'reward-award': AwardView },
});

Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "reward-award": {
    title: "Give a Reward",
    desc: "Hand one reward from your Reward Bank to a person you choose — a contest winner, a helper, anyone. The reward goes through the same delivery queue, the same stock count and the same approval rule as a prize won in a campaign, so there is only one place a reward is ever sent from.",
    actions: ["Pick the reward", "Type the person's email address", "Optionally tie it to a campaign", "Press Give this reward and read the code"],
    guideHref: '/admin-guide.html#reward-bank'
  }
});
