/* IncentiveSwift admin console — module `quizvers`.
 *
 * Screens owned here: the versioned quiz definition for a campaign — load the working draft, publish
 * it as an immutable version, and read the version history.
 *
 * WHY it exists (ARCHITECTURE.md D1+D2, kanban t_3a94edb4): a quiz edited in place rewrites history.
 * Publishing freezes the document a visitor actually saw, so a disputed score stays reproducible.
 * Deleting this file and its import line in ../app.js removes exactly this screen and its calls.
 */
import { API, html, renderApp, viewState, register } from '../core.js';

const QuizVersionsView = () => {
  const st = viewState('quizvers', { campaigns: [], slug: '', versions: [], draft: null, msg: null, loaded: false });

  const load = async () => {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = (d && (d.campaigns || d)) || [];
      const q = st.campaigns.filter(c => (c.type || '') === 'quiz');
      if (!st.slug && q.length) st.slug = q[0].slug;
      st.loaded = true;
      if (st.slug) await loadOne(); else renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const loadOne = async () => {
    try {
      const [d, v] = await Promise.all([
        API.get('/campaigns/' + encodeURIComponent(st.slug) + '/quiz-draft'),
        API.get('/campaigns/' + encodeURIComponent(st.slug) + '/quiz-versions').catch(() => ({ versions: [] })),
      ]);
      st.draft = d.draft || null; st.versions = (v && v.versions) || [];
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const publish = async () => {
    try {
      const r = await API.post('/campaigns/' + encodeURIComponent(st.slug) + '/quiz-publish', {});
      st.msg = { kind: 'ok', text: 'Published version ' + r.version_no + '. It can never be edited — further changes become version ' + (r.version_no + 1) + '.' };
      await loadOne();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const steps = st.draft && st.draft.steps ? Object.keys(st.draft.steps).length : 0;

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div>
        <h2 class="text-xl font-bold">Quiz versions</h2>
        <p class="text-sm text-gray-500">Publish a quiz as an immutable version. Every answer is stored against the version the visitor saw, so editing later never rewrites a past score.</p>
      </div>
      <select class="border rounded px-3 py-1.5 text-sm" value=${st.slug} onChange=${e => { st.slug = e.target.value; loadOne(); }}>
        ${(st.campaigns || []).filter(c => (c.type || '') === 'quiz').map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>
    ${st.msg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${st.msg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${st.msg.text}</div>` : null}
    <div class="card p-4 mb-4">
      <div class="text-sm mb-2">Working draft: <b>${steps}</b> step(s)</div>
      <button class="btn btn-sm btn-blue" onClick=${publish} disabled=${!st.slug || steps === 0}>Publish this draft</button>
      ${steps === 0 ? html`<span class="text-xs text-gray-500 ml-3">Design the quiz first — a draft with no steps cannot be published.</span>` : null}
    </div>
    <div class="card overflow-hidden">
      <table class="table w-full">
        <thead><tr><th>Version</th><th>Published</th><th>Id</th></tr></thead>
        <tbody>
          ${(st.versions || []).map(v => html`<tr>
            <td class="text-sm font-medium">v${v.version_no}</td>
            <td class="text-sm text-gray-500">${new Date(v.published_at).toLocaleString()}</td>
            <td class="text-xs text-gray-400">${v.version_id}</td>
          </tr>`)}
        </tbody>
      </table>
      ${!(st.versions || []).length ? html`<div class="text-center text-gray-400 py-6 text-sm">Nothing published yet — design the quiz, then press Publish.</div>` : null}
    </div>
  </div>`;
};

register({
  nav: [{ id: 'quizvers', label: 'Quiz versions', icon: '🧩', order: 28 }],
  views: { quizvers: QuizVersionsView },
});

export { QuizVersionsView };
