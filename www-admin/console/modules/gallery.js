/* IncentiveSwift admin console — module `gallery`.
 *
 * Screens owned here: gallery (judged contests — open voting, votes per person, ranked tally).
 * Deleting this file and its import line in ../app.js removes exactly this screen and its calls.
 */
import { API, S, html, renderApp, viewState, register } from '../core.js';

const GalleryView = () => {
  const st = viewState('gallery', { campaigns: [], slug: '', enabled: false, per: 1, results: [], msg: null, loaded: false });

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
      const [g, r] = await Promise.all([
        API.get('/campaigns/' + encodeURIComponent(st.slug) + '/gallery'),
        API.get('/campaigns/' + encodeURIComponent(st.slug) + '/gallery/results').catch(() => ({ results: [] })),
      ]);
      st.enabled = !!g.enabled; st.per = g.votes_per_voter ?? 1; st.results = (r && r.results) || [];
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const save = async () => {
    try {
      await API.put('/campaigns/' + encodeURIComponent(st.slug) + '/gallery', { enabled: st.enabled, votes_per_voter: Number(st.per) || 0 });
      st.msg = { kind: 'ok', text: st.enabled ? 'Voting is open — the public gallery is live.' : 'Voting closed.' };
      await loadOne();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div>
        <h2 class="text-xl font-bold">Judged contests</h2>
        <p class="text-sm text-gray-500">Open a gallery so people vote on the entries, then read the ranked tally. The entrant page is /gallery/&lt;campaign&gt;.</p>
      </div>
      <select class="border rounded px-3 py-1.5 text-sm" value=${st.slug} onChange=${e => { st.slug = e.target.value; loadOne(); }}>
        ${(st.campaigns || []).map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>
    ${st.msg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${st.msg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${st.msg.text}</div>` : null}
    <div class="card p-4 mb-4">
      <label class="text-sm flex items-center gap-2 mb-2"><input type="checkbox" checked=${st.enabled} onChange=${e => st.enabled = e.target.checked} /> Voting open</label>
      <label class="text-xs text-gray-500">Votes per person (0 = unlimited)
        <input type="number" class="border rounded px-2 py-1.5 text-sm block w-28 mt-1" value=${st.per} onInput=${e => st.per = e.target.value} />
      </label>
      <button class="btn btn-sm mt-3" onClick=${save}>Save</button>
      ${st.slug ? html`<a class="text-xs underline ml-3" href=${'https://app.incentiveswift.com/gallery/' + st.slug} target="_blank" rel="noopener">Open the public gallery</a>` : null}
    </div>
    <div class="card overflow-hidden">
      <table class="table w-full">
        <thead><tr><th>#</th><th>Entrant</th><th>Outcome</th><th>Votes</th></tr></thead>
        <tbody>
          ${(st.results || []).map((r, i) => html`<tr>
            <td class="text-sm">${i + 1}</td>
            <td class="text-sm font-medium">${r.name}</td>
            <td class="text-sm text-gray-500">${r.outcome || '—'}</td>
            <td class="text-sm">${r.votes}</td>
          </tr>`)}
        </tbody>
      </table>
      ${!(st.results || []).length ? html`<div class="text-center text-gray-400 py-6 text-sm">No entries in this campaign yet — entries appear here as people take part.</div>` : null}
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
    title: 'Judged contests',
    desc: 'Open a gallery so people vote on the entries, then read the results here. A judged contest is a campaign whose winner is chosen by votes rather than by the wheel: pick the campaign, publish the gallery, and the entry with the most votes is the one to award.',
    actions: ['Pick the campaign to judge', 'Publish its gallery so people can vote', 'Read the results and award the winner'],
    guideHref: '/admin-guide.html#gallery',
  },
});

export { GalleryView };
