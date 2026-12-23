/* IncentiveSwift admin console — module `gallery`.
 *
 * Screens owned here: gallery (judged PHOTO contests — open voting, votes per person, the photo
 * moderation queue with approve / reject + reason, and the ranked tally). Deleting this file and
 * its import line in ../app.js removes exactly this screen and its calls.
 */
import { API, S, html, renderApp, viewState, register } from '../core.js';
import { AwardSelect, awardReward, activeRewards } from './award.js';

const PHOTO_LIMIT = 'JPEG, PNG, GIF or WebP, up to 2 MB.';

/* The sentence beside a tally row for an automatic participation reward (kanban t_5952bfee). */
const partLabel = (r) => {
  const s = r.participation_status;
  const code = r.participation_code ? ' — ' + r.participation_code : '';
  if (s === 'out_of_stock') return 'Participation reward: out of stock — not sent';
  if (s === 'awaiting_approval') return 'Participation reward: awaiting approval' + code;
  if (s === 'sent' || s === 'queued' || s === 'sending') return 'Participation reward: sent' + code;
  return 'Participation reward: ' + s + code;
};

const GalleryView = () => {
  const st = viewState('gallery', { campaigns: [], slug: '', enabled: false, per: 1, part: {}, partSummary: null, results: [], pending: [], rejected: [], rewards: [], pick: {}, msg: null, loaded: false, reason: {}, busy: '' });
  st.reason = st.reason || {};
  st.pick = st.pick || {};
  st.part = st.part || {};

  const load = async () => {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = (d && (d.campaigns || d)) || [];
      if (!st.slug && st.campaigns[0]) st.slug = st.campaigns[0].slug;
      st.loaded = true;
      if (st.slug) await loadOne();
      else renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const loadOne = async () => {
    try {
      const [g, r, rw] = await Promise.all([
        API.get('/campaigns/' + encodeURIComponent(st.slug) + '/gallery'),
        API.get('/campaigns/' + encodeURIComponent(st.slug) + '/gallery/results').catch(() => ({ results: [], pending: [], rejected: [] })),
        API.get('/rewards').catch(() => ({ rewards: [] })),
      ]);
      st.enabled = !!g.enabled; st.per = g.votes_per_voter ?? 1;
      const p = (g && g.participation_reward) || {};
      st.part = {
        enabled: !!p.enabled,
        reward_id: p.reward_id || '',
        reward_name: p.reward_name || '',
        cap: (p.cap === null || p.cap === undefined) ? '' : String(p.cap),
        default_reward_id: p.default_reward_id || '',
        default_reward_name: p.default_reward_name || '',
      };
      st.partSummary = (r && r.participation) || null;
      st.results = (r && r.results) || [];
      st.pending = (r && r.pending) || [];
      st.rejected = (r && r.rejected) || [];
      st.rewards = activeRewards(rw);
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const save = async () => {
    try {
      const capRaw = String(st.part.cap ?? '').trim();
      const cap = capRaw === '' ? null : Number(capRaw);
      await API.put('/campaigns/' + encodeURIComponent(st.slug) + '/gallery', {
        enabled: st.enabled,
        votes_per_voter: Number(st.per) || 0,
        participation_reward_enabled: !!st.part.enabled,
        participation_reward_id: st.part.reward_id || null,
        participation_reward_cap: (cap === null || Number.isNaN(cap)) ? null : cap,
      });
      st.msg = { kind: 'ok', text: st.enabled ? 'The contest is open — the public gallery is live.' : 'The contest is closed.' };
      await loadOne();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  /* Approve or reject one photo entry. A rejection needs a reason — it is stored with the entry. */
  const moderate = async (entryId, decision) => {
    const reason = (st.reason[entryId] || '').trim();
    if (decision === 'reject' && !reason) {
      st.msg = { kind: 'err', text: 'Say why the photo is being rejected — type the reason beside the photo first.' };
      renderApp();
      return;
    }
    if (st.busy) return;
    st.busy = decision + '-' + entryId;
    try {
      await API.post('/campaigns/' + encodeURIComponent(st.slug) + '/gallery/entries/' + encodeURIComponent(entryId) + '/moderate', { decision: decision, reason: decision === 'reject' ? reason : null });
      st.msg = { kind: 'ok', text: decision === 'reject' ? 'Photo rejected — it is hidden from the gallery and voters.' : 'Photo approved — it is in the gallery now and can be voted on.' };
      st.reason[entryId] = '';
      st.busy = '';
      await loadOne();
    } catch (e) {
      st.busy = '';
      st.msg = { kind: 'err', text: e.message };
      renderApp();
    }
  };

  /* Pay a contest winner from the Reward Bank (kanban t_3d47ac22). ONE door: the server's
   * POST /rewards/:id/award writes the same reward_deliveries row a campaign win writes. */
  const award = async (r) => {
    const rewardId = st.pick[r.entry_id];
    if (!rewardId) { st.msg = { kind: 'err', text: 'Pick the reward to give this entrant first.' }; renderApp(); return; }
    if (st.busy) return;
    st.busy = 'award-' + r.entry_id;
    try {
      const d = await awardReward(rewardId, { entry_id: r.entry_id, contact_id: r.contact_id });
      st.msg = { kind: 'ok', text: (d && d.sentence) || 'The reward was handed to the delivery queue.' };
      st.busy = '';
      await loadOne();
    } catch (e) {
      st.busy = '';
      st.msg = { kind: 'err', text: e.message };
      renderApp();
    }
  };

  const card = (r, mode) => html`<div class="border rounded-lg p-3 flex gap-3 items-start" style="background:#fff">
    ${r.photo_url
      ? html`<img src=${r.photo_url} alt=${r.caption || r.name} class="rounded" style="width:96px;height:96px;object-fit:cover;flex:none;background:#e2e8f0" />`
      : html`<div class="rounded flex items-center justify-center text-xs text-gray-400" style="width:96px;height:96px;flex:none;background:#e2e8f0">no photo</div>`}
    <div class="flex-1 min-w-0">
      <div class="font-medium text-sm">${r.name}</div>
      ${r.caption ? html`<div class="text-sm text-gray-600">${r.caption}</div>` : null}
      <div class="text-xs text-gray-500 mt-1">${r.votes} vote(s)${r.outcome ? ' · ' + r.outcome : ''}</div>
      ${mode === 'pending' ? html`<div class="mt-2 flex flex-wrap items-center gap-2">
        <button class="btn btn-sm" disabled=${st.busy === 'approve-' + r.entry_id} onClick=${() => moderate(r.entry_id, 'approve')}>Approve</button>
        <input class="border rounded px-2 py-1 text-sm" placeholder="Reason for rejecting (required)" value=${st.reason[r.entry_id] || ''} onInput=${e => st.reason[r.entry_id] = e.target.value} />
        <button class="btn btn-sm" disabled=${st.busy === 'reject-' + r.entry_id} onClick=${() => moderate(r.entry_id, 'reject')}>Reject</button>
      </div>` : null}
      ${mode === 'rejected' ? html`<div class="text-xs text-red-700 mt-1">Rejected: ${r.moderation_reason || '—'}</div>
      <div class="mt-2"><button class="btn btn-sm" disabled=${st.busy === 'approve-' + r.entry_id} onClick=${() => moderate(r.entry_id, 'approve')}>Approve instead</button></div>` : null}
    </div>
  </div>`;

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div>
        <h2 class="text-xl font-bold">Judged photo contests</h2>
        <p class="text-sm text-gray-500">People enter with a photo, you approve or reject each photo, then the gallery opens for votes and the tally ranks them. The entrant page is /gallery/&lt;campaign&gt;.</p>
      </div>
      <select class="border rounded px-3 py-1.5 text-sm" value=${st.slug} onChange=${e => { st.slug = e.target.value; loadOne(); }}>
        ${(st.campaigns || []).map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>
    ${st.msg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${st.msg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${st.msg.text}</div>` : null}
    <div class="card p-4 mb-4">
      <label class="text-sm flex items-center gap-2 mb-2"><input type="checkbox" checked=${st.enabled} onChange=${e => st.enabled = e.target.checked} /> Contest open — anyone with the gallery link can enter with a photo and vote</label>
      <label class="text-xs text-gray-500">Votes per person (0 = unlimited)
        <input type="number" class="border rounded px-2 py-1.5 text-sm block w-28 mt-1" value=${st.per} onInput=${e => st.per = e.target.value} />
      </label>
      <div class="mt-4 pt-3 border-t">
        <label class="text-sm flex items-center gap-2 mb-2"><input type="checkbox" checked=${!!st.part.enabled} onChange=${e => st.part.enabled = e.target.checked} data-participation-toggle /> Automatic participation reward — every entrant who gives a photo, name and email gets the reward below, once per contest</label>
        <div class="flex flex-wrap gap-3 items-end">
          <label class="text-xs text-gray-500">Reward each participant gets
            <select class="border rounded px-2 py-1.5 text-sm block mt-1" value=${st.part.reward_id || ''} onChange=${e => st.part.reward_id = e.target.value} data-participation-reward>
              <option value="">Default — ${st.part.default_reward_name || 'none available'}</option>
              ${(st.rewards || []).map(x => html`<option value=${x.id}>${x.name}${x.value_label ? ' (' + x.value_label + ')' : ''}</option>`)}
              ${st.part.reward_id && !(st.rewards || []).some(x => x.id === st.part.reward_id)
                ? html`<option value=${st.part.reward_id}>${st.part.reward_name || 'Saved reward'} — no longer active in your Reward Bank</option>` : null}
            </select>
          </label>
          <label class="text-xs text-gray-500">How many participants can be paid (blank = no limit, 0 = pause)
            <input type="number" min="0" class="border rounded px-2 py-1.5 text-sm block w-36 mt-1" value=${st.part.cap ?? ''} placeholder="no limit" onInput=${e => st.part.cap = e.target.value} data-participation-cap />
          </label>
        </div>
        <p class="text-xs text-gray-500 mt-2">A participant is paid automatically when they enter with a photo and give a name and email — once per participant per contest. ${st.part.default_reward_name ? 'With no reward picked, the default is ' + st.part.default_reward_name + ' (the lowest-value active reward in your Reward Bank).' : ''} A submission without an email still counts; it just pays nothing automatically. When the reward's stock or this contest's limit is used up, the attempt is recorded as “out of stock” and shown on the tally below — never dropped. The grand prize is still given by hand from the ranked tally.</p>
      </div>
      <button class="btn btn-sm mt-3" onClick=${save}>Save</button>
      ${st.slug ? html`<a class="text-xs underline ml-3" href=${'https://app.incentiveswift.com/gallery/' + st.slug} target="_blank" rel="noopener">Open the public gallery</a>` : null}
      <p class="text-xs text-gray-500 mt-3">Who can upload: anyone the gallery link is shared with — they need no account. Limits: one photo per entry, ${PHOTO_LIMIT} A caption is optional (up to 140 characters) and is used as the photo's alt text. Photos are stored in cloud storage (Cloudflare R2) under this account's own folder, never on the server. New photos stay hidden and cannot be voted on until you approve them.</p>
    </div>

    <div class="card p-4 mb-4">
      <h3 class="font-semibold text-sm mb-1">Awaiting approval (${(st.pending || []).length})</h3>
      <p class="text-xs text-gray-500 mb-3">A photo entry is invisible to the public until approved. Rejecting needs a reason, which is kept with the entry.</p>
      <div class="grid gap-3">
        ${(st.pending || []).map(r => card(r, 'pending'))}
      </div>
      ${!(st.pending || []).length ? html`<div class="text-center text-gray-400 py-4 text-sm">Nothing waiting — new photo entries land here for approval.</div>` : null}
    </div>

    ${(st.rejected || []).length ? html`<div class="card p-4 mb-4">
      <h3 class="font-semibold text-sm mb-3">Rejected (${(st.rejected || []).length})</h3>
      <div class="grid gap-3">
        ${(st.rejected || []).map(r => card(r, 'rejected'))}
      </div>
    </div>` : null}

    <div class="card overflow-hidden">
      <div class="p-4 pb-2">
        <h3 class="font-semibold text-sm">Ranked tally (approved entries)</h3>
        ${st.partSummary && html`<p class="text-xs text-gray-500 mt-1" data-participation-summary>Automatic participation reward: ${st.partSummary.enabled ? 'ON' : 'OFF'} · reward: ${st.partSummary.reward_name_in_use || '—'} · paid ${st.partSummary.paid}${st.partSummary.cap === null || st.partSummary.cap === undefined ? ' (no limit)' : ' of ' + st.partSummary.cap} · <span class=${st.partSummary.out_of_stock ? 'text-red-700 font-medium' : ''}>out of stock ${st.partSummary.out_of_stock}</span></p>`}
      </div>
      <table class="table w-full">
        <thead><tr><th>#</th><th>Photo</th><th>Entrant</th><th>Caption</th><th>Outcome</th><th>Votes</th><th>Reward</th></tr></thead>
        <tbody>
          ${(st.results || []).map((r, i) => html`<tr>
            <td class="text-sm">${i + 1}</td>
            <td>${r.photo_url
              ? html`<img src=${r.photo_url} alt=${r.caption || r.name} class="rounded" style="width:44px;height:44px;object-fit:cover;background:#e2e8f0" />`
              : html`<span class="text-xs text-gray-400">—</span>`}</td>
            <td class="text-sm font-medium">${r.name}</td>
            <td class="text-sm text-gray-500">${r.caption || '—'}</td>
            <td class="text-sm text-gray-500">${r.outcome || '—'}</td>
            <td class="text-sm">${r.votes}</td>
            <td class="text-sm">
              ${r.participation_status ? html`<div class="mb-1"><span class="text-xs font-medium ${r.participation_status === 'out_of_stock' ? 'text-red-700' : r.participation_status === 'awaiting_approval' ? 'text-amber-700' : 'text-emerald-700'}" data-participation=${r.participation_status}>${partLabel(r)}</span></div>` : null}
              ${r.awarded_code
                ? html`<span class="text-emerald-700 text-xs font-medium" data-award-paid=${r.entry_id}>Paid — ${r.awarded_code}</span>`
                : html`<div class="flex items-center gap-1 flex-wrap">
                    <${AwardSelect} rewards=${st.rewards} value=${st.pick[r.entry_id] || ''}
                      disabled=${st.busy === 'award-' + r.entry_id}
                      onChange=${v => { st.pick[r.entry_id] = v; renderApp(); }} />
                    <button class="btn btn-sm" disabled=${st.busy === 'award-' + r.entry_id} onClick=${() => award(r)} data-award-btn=${r.entry_id}>Give</button>
                  </div>`}
            </td>
          </tr>`)}
        </tbody>
      </table>
      ${!(st.results || []).length ? html`<div class="text-center text-gray-400 py-6 text-sm">No approved entries in this campaign yet — entries appear here as people take part.</div>` : null}
    </div>
  </div>`;
};

register({
  nav: [{ id: 'gallery', label: 'Judged contests', icon: '🏆', order: 27 }],
  views: { gallery: GalleryView },
});


/* kanban t_0c713ce1 (UI audit 2026-12-05) — this screen had no inline guide entry, so the
   widget had nothing to open on it (2 of 36 screens). Same shape as every other module. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  'gallery': {
    title: 'Judged photo contests',
    desc: 'A photo contest: people open the gallery link and enter with a photo, you approve or reject each photo before it is public, then visitors vote and the ranked tally decides the winner. Open the contest so the page accepts entries and votes; a new photo stays hidden until you approve it, and a rejection keeps the reason you typed. Turn on “Automatic participation reward” to give every entrant who supplies a photo, name and email the reward you pick — once per contest — and use the tally’s Give button for the grand prize.',
    actions: ['Pick the campaign', 'Open the contest so people can enter with a photo and vote', 'Approve or reject each photo in “Awaiting approval”', 'Read the ranked tally, pick a Reward in the winner’s row and press Give to pay them from your Reward Bank'],
    guideHref: '/admin-guide.html#gallery',
  },
});

export { GalleryView };
