/* IncentiveSwift admin console — module `quizvers`.
 *
 * Screens owned here: the versioned quiz definition for a campaign — edit the working draft as JSON,
 * publish it as an immutable version, read the version history, and inspect the exact frozen JSON of a
 * published version (with its checksum recomputed, so "unchanged" is a fact on the screen and not a
 * promise). Also the one-way backfill of the legacy per-question rows into a v1 definition.
 *
 * WHY it exists (ARCHITECTURE.md D1+D2, kanban t_3a94edb4): a quiz edited in place rewrites history.
 * Publishing freezes the document a visitor actually saw, so a disputed score stays reproducible.
 * Deleting this file and its import line in ../app.js removes exactly this screen and its calls.
 */
import { API, html, renderApp, viewState, register } from '../core.js';

const sample = () => ({
  start: "00000000-0000-4000-8000-000000000001",
  steps: {
    "00000000-0000-4000-8000-000000000001": {
      type: "single",
      text: "What is your goal?",
      options: [
        { id: "00000000-0000-4000-8000-000000000011", label: "Lose weight", next: "00000000-0000-4000-8000-000000000002", points: 10, tags: ["goal:weight_loss"] },
        { id: "00000000-0000-4000-8000-000000000012", label: "Get fit", next: "00000000-0000-4000-8000-000000000002", points: 5, tags: ["goal:fitness"] }
      ]
    },
    "00000000-0000-4000-8000-000000000002": {
      type: "single",
      text: "How often do you train?",
      options: [
        { id: "00000000-0000-4000-8000-000000000021", label: "Every day", next: "result:committed", points: 3, tags: ["habit:daily"] },
        { id: "00000000-0000-4000-8000-000000000022", label: "Once a week", next: "optin", points: 0, tags: ["habit:weekly"] }
      ]
    }
  }
});

const QuizVersionsView = () => {
  const st = viewState('quizvers', {
    campaigns: [], slug: '', versions: [], draft: null, editor: '', msg: null,
    loaded: false, legacy: 0, latest: null, view: null,
  });

  const fail = (e) => { st.msg = { kind: 'err', text: e.message }; renderApp(); };

  const load = async () => {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = (d && (d.campaigns || d)) || [];
      if (!st.slug && st.campaigns.length) st.slug = st.campaigns[0].slug;
      st.loaded = true;
      if (st.slug) await loadOne(); else renderApp();
    } catch (e) { fail(e); }
  };

  const loadOne = async () => {
    try {
      const [d, v] = await Promise.all([
        API.get('/campaigns/' + encodeURIComponent(st.slug) + '/quiz-draft'),
        API.get('/campaigns/' + encodeURIComponent(st.slug) + '/quiz-versions').catch(() => ({ versions: [] })),
      ]);
      st.draft = d.draft || null;
      st.editor = JSON.stringify(d.draft || {}, null, 2);
      st.versions = (v && v.versions) || [];
      st.legacy = d.legacy_questions || 0;
      st.latest = d.latest_version_no || null;
      st.view = null;
      renderApp();
    } catch (e) { fail(e); }
  };

  if (!st.loaded) { st.loaded = true; load(); }

  const save = async () => {
    let doc;
    try { doc = JSON.parse(st.editor); } catch (e) {
      st.msg = { kind: 'err', text: 'That is not valid JSON: ' + e.message }; renderApp(); return;
    }
    try {
      const r = await API.put('/campaigns/' + encodeURIComponent(st.slug) + '/quiz-draft', { draft: doc });
      st.msg = { kind: 'ok', text: 'Draft saved — ' + r.steps + ' step(s).' };
      await loadOne();
    } catch (e) { fail(e); }
  };

  const publish = async () => {
    try {
      const r = await API.post('/campaigns/' + encodeURIComponent(st.slug) + '/quiz-publish');
      st.msg = { kind: 'ok', text: 'Published version ' + r.version_no + '. It can never be edited — further changes become version ' + (r.version_no + 1) + '.' };
      await loadOne();
    } catch (e) { fail(e); }
  };

  const backfill = async () => {
    try {
      const r = await API.post('/campaigns/' + encodeURIComponent(st.slug) + '/quiz-backfill');
      st.msg = r.backfilled
        ? { kind: 'ok', text: 'Backfilled ' + r.steps + ' legacy question(s) into version 1.' }
        : { kind: 'ok', text: r.reason };
      await loadOne();
    } catch (e) { fail(e); }
  };

  const inspect = async (v) => {
    try {
      const r = await API.get('/campaigns/' + encodeURIComponent(st.slug) + '/quiz-versions/' + v.version_id);
      st.view = r;
      renderApp();
    } catch (e) { fail(e); }
  };

  const steps = st.draft && st.draft.steps ? Object.keys(st.draft.steps).length : 0;

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div>
        <h2 class="text-xl font-bold">Quiz versions</h2>
        <p class="text-sm text-gray-500">Publish a quiz as an immutable version. Every answer is stored against the version the visitor saw, so editing later never rewrites a past score.</p>
      </div>
      <select aria-label="Campaign" class="border rounded px-3 py-1.5 text-sm" value=${st.slug} onChange=${e => { st.slug = e.target.value; loadOne(); }}>
        ${(st.campaigns || []).map(c => html`<option value=${c.slug}>${c.name} (${c.type})</option>`)}
      </select>
    </div>
    ${st.msg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${st.msg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${st.msg.text}</div>` : null}

    <div class="card p-4 mb-4">
      <div class="flex items-center justify-between flex-wrap gap-2 mb-2">
        <div class="text-sm">
          Working draft: <b>${steps}</b> step(s)
          ${st.latest ? html`<span class="text-gray-500"> · published up to v${st.latest}</span>` : html`<span class="text-gray-500"> · nothing published yet</span>`}
          ${st.legacy ? html`<span class="text-gray-500"> · ${st.legacy} legacy question(s) to backfill</span>` : null}
        </div>
        <div class="flex gap-2">
          <button class="btn btn-sm" onClick=${() => { st.editor = JSON.stringify(st.draft || sample(), null, 2); renderApp(); }}>Insert an example</button>
          <button class="btn btn-sm" onClick=${save} disabled=${!st.slug}>Save draft</button>
          <button class="btn btn-sm btn-blue" onClick=${publish} disabled=${!st.slug || steps === 0}>Publish this draft</button>
        </div>
      </div>
      <label class="text-xs text-gray-500 block mb-1" for="quiz-json">Definition JSON — every step and every answer option carries its own UUID, so re-ordering or re-wording never breaks a logic link.</label>
      <textarea id="quiz-json" spellcheck="false" rows="12" class="w-full border rounded p-2 text-xs font-mono"
        value=${st.editor} onInput=${e => { st.editor = e.target.value; }}></textarea>
      <div class="text-xs text-gray-500 mt-1">Option fields: <code>next</code> (a step UUID, <code>result:&lt;id&gt;</code>, or <code>optin</code>), <code>points</code>, <code>tags</code> (e.g. <code>goal:weight_loss</code>). Steps: <code>single</code>, <code>multi</code>, <code>text</code>.</div>
      ${st.legacy ? html`<button class="btn btn-sm mt-3" onClick=${backfill} disabled=${st.latest}>Backfill the ${st.legacy} legacy question(s) as version 1</button>` : null}
    </div>

    <div class="card overflow-hidden">
      <table class="table w-full">
        <thead><tr><th>Version</th><th>Published</th><th>Checksum</th><th></th></tr></thead>
        <tbody>
          ${(st.versions || []).map(v => html`<tr>
            <td class="text-sm font-medium">v${v.version_no}</td>
            <td class="text-sm text-gray-500">${new Date(v.published_at).toLocaleString()}</td>
            <td class="text-xs text-gray-400 font-mono">${(v.checksum || '').slice(0, 12)}…</td>
            <td class="text-right"><button class="btn btn-sm" onClick=${() => inspect(v)}>View frozen JSON</button></td>
          </tr>`)}
        </tbody>
      </table>
      ${!(st.versions || []).length ? html`<div class="text-center text-gray-400 py-6 text-sm">Nothing published yet — design the quiz, then press Publish.</div>` : null}
    </div>

    ${st.view ? html`<div class="card p-4 mt-4">
      <div class="text-sm mb-2">
        Version ${st.view.version_no} — published ${new Date(st.view.published_at).toLocaleString()}.
        ${st.view.unchanged
          ? html`<span class="text-green-700">The stored document still hashes to its published checksum, so this is exactly what was served.</span>`
          : html`<span class="text-red-700">Checksum mismatch — stored ${st.view.checksum}, recomputed ${st.view.checksum_now}.</span>`}
      </div>
      <pre class="text-xs bg-gray-50 rounded p-3 overflow-auto">${JSON.stringify(st.view.document, null, 2)}</pre>
    </div>` : null}
  </div>`;
};

register({
  nav: [{ id: 'quizvers', label: 'Quiz versions', icon: '🧩', order: 28 }],
  views: { quizvers: QuizVersionsView },
});

export { QuizVersionsView };
