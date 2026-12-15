/* IncentiveSwift admin console — module `quizbuilder`.
 *
 * The visual quiz builder (card t_3a94edb4, Stage 3) and its CRM connection tab (card t_de9af479,
 * Stage 4). Three columns instead of a JSON box:
 *   left   the steps, in the order a visitor walks them (add, reorder, delete — UUIDs never change)
 *   middle the selected step: question text, type, and every option with points, tags and where it goes
 *   right  where each answer leads, plus Publish and the version history
 *
 * It calls the endpoints that already exist (`quiz-draft`, `quiz-publish`, `quiz-versions`,
 * `quiz-integration`, `quiz-integration/test`) — it never invents a second write path, and it never
 * shows the scoring key on the public side because the public read is the server's projection.
 *
 * Deleting this file and its import line in ../app.js removes exactly this screen and its calls.
 */
import { API, html, renderApp, viewState, register } from '../core.js';

const uid = () => (window.crypto && crypto.randomUUID
  ? crypto.randomUUID()
  : 'xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx'.replace(/[xy]/g, c => {
      const r = (Math.random() * 16) | 0; const v = c === 'x' ? r : (r & 0x3) | 0x8; return v.toString(16);
    }));

const blankDoc = () => ({ start: '', steps: {} });
const slugish = (t) => String(t || '').toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 40) || 'result';

/* Every place an answer can go, in words. */
const nextLabel = (doc, next) => {
  if (!next) return 'Ask for contact details (default)';
  if (next === 'optin') return 'Ask for contact details';
  if (next.startsWith('result:')) return 'Result page: ' + next.slice(7);
  const st = doc.steps[next];
  return st ? 'Question: ' + (st.text || '(untitled)') : 'Missing question ' + next.slice(0, 8);
};

const BuilderView = () => {
  const qb = viewState('quizbuilder', {
    campaigns: [], slug: '', draft: blankDoc(), baseline: '', versions: [], latest: null,
    sel: null, tab: 'design', msg: null, loaded: false, view: null, busy: false,
    cfg: null, sources: [], deliveries: [], fields: [], test: null,
    keyInput: '', secretInput: '', mapping: {}, cfgMsg: null,
    // Account-level question bank (kanban t_86868d36): questions + their scoring saved once and
    // picked into any quiz. `bankPick` is the bank item the screen is holding.
    bank: [], bankPick: '',
    // Raw text a control is holding while the visitor types (kanban t_6a859a59). Points and tags are
    // DERIVED from what is typed; re-rendering them from the parsed value alone rewrote the field
    // under the caret ("12," -> "12"), so the untouched-typing text lives here and the parsed value
    // goes into the draft. Cleared on every load so a saved draft always shows server truth.
    raw: {},
  });

  const fail = (e) => { qb.msg = { kind: 'err', text: e.message || String(e) }; renderApp(); };
  const ok = (text) => { qb.msg = { kind: 'ok', text }; renderApp(); };

  const steps = () => (qb.draft && qb.draft.steps) || {};
  const order = () => Object.keys(steps());
  const dirty = () => JSON.stringify(qb.draft) !== qb.baseline;

  // ── one control, one concern (kanban t_6a859a59) ─────────────────────────────────────────────
  // Every editor control writes the draft AND repaints. Before this, the fields below mutated state
  // only: the DOM held the typed text but the question card on the left, the answer mapping on the
  // right and the "unsaved changes" badge never moved, so the editor looked like it took no text at
  // all. The repaint is per-keystroke and the CARET SURVIVES it — measured in Chromium on this
  // console's own re-rendering search box (typed "abcdef", inserted "X" at offset 2 -> "abXcdef").
  const rawValue = (key, fallback) => (qb.raw && qb.raw[key] != null ? qb.raw[key] : fallback);
  const setRaw = (key, value) => { qb.raw = qb.raw || {}; qb.raw[key] = value; };
  const focusSoon = (id) => {
    const focus = () => { const el = document.getElementById(id); if (el && el.focus) el.focus(); };
    if (typeof requestAnimationFrame === 'function') requestAnimationFrame(focus); else setTimeout(focus, 0);
  };

  const loadOne = async () => {
    if (!qb.slug) { renderApp(); return; }
    try {
      const s = encodeURIComponent(qb.slug);
      const [d, v, integ] = await Promise.all([
        API.get('/campaigns/' + s + '/quiz-draft'),
        API.get('/campaigns/' + s + '/quiz-versions').catch(() => ({ versions: [] })),
        API.get('/campaigns/' + s + '/quiz-integration').catch(() => null),
      ]);
      qb.draft = d.draft && d.draft.steps ? d.draft : blankDoc();
      if (!qb.draft.start && Object.keys(qb.draft.steps).length) qb.draft.start = Object.keys(qb.draft.steps)[0];
      qb.baseline = JSON.stringify(qb.draft);
      qb.raw = {};
      qb.versions = (v && v.versions) || [];
      qb.latest = d.latest_version_no || null;
      qb.sel = qb.draft.start || Object.keys(qb.draft.steps)[0] || null;
      qb.view = null; qb.msg = null;
      if (integ) {
        qb.cfg = integ.integration;
        qb.sources = integ.question_sources || [];
        qb.deliveries = integ.deliveries || [];
        qb.mapping = Object.assign({}, (integ.integration && integ.integration.crm_mapping) || {});
        qb.defaultWebhook = integ.default_webhook;
      }
      renderApp();
    } catch (e) { fail(e); }
  };

  if (!qb.loaded) {
    qb.loaded = true;
    (async () => {
      try {
        const d = await API.get('/campaigns');
        qb.campaigns = (d && (d.campaigns || d)) || [];
        if (qb.campaigns.length) qb.slug = qb.campaigns[0].slug;
        try { const b = await API.get('/library/questions'); qb.bank = (b && b.items) || []; } catch (e) { qb.bank = []; }
        await loadOne();
      } catch (e) { fail(e); }
    })();
  }

  // ── editing the draft ─────────────────────────────────────────────────────────────────────────
  const addStep = () => {
    const id = uid();
    steps()[id] = {
      type: 'single', text: '',
      options: [{ id: uid(), label: '', next: 'optin', points: 0, tags: [] }],
    };
    if (!qb.draft.start) qb.draft.start = id;
    qb.sel = id;
    renderApp();
    // A new card is useless until its question is written: put the caret in the question box, so
    // "press Add" is followed by typing rather than by hunting for the field.
    focusSoon('qb-text');
  };

  // ── question bank (kanban t_86868d36): PICK a saved question instead of retyping it ────────────
  const pickFromBank = () => {
    const it = (qb.bank || []).find(q => String(q.id) === String(qb.bankPick));
    if (!it) { fail(new Error('Pick a question from your question bank first.')); return; }
    const id = uid();
    const step = { type: it.question_type || 'single', text: it.question_text || '' };
    if (step.type === 'text') {
      step.next = 'optin';
    } else {
      step.options = ((it.options || []).length ? it.options : [{ label: '', points: 0, tags: [] }])
        .map(o => ({ id: uid(), label: o.label || '', next: 'optin', points: Number(o.points) || 0, tags: (o.tags || []).slice() }));
    }
    steps()[id] = step;
    if (!qb.draft.start) qb.draft.start = id;
    qb.sel = id;
    ok('Question picked from your library — its answers and points came with it. Set where each answer goes.');
  };

  // Save the question being edited into the account bank so the next quiz picks it.
  const saveToBank = async () => {
    const s = selStep();
    if (!s) return;
    if (!String(s.text || '').trim()) { fail(new Error('Write the question text first.')); return; }
    try {
      await API.post('/library/questions', {
        label: String(s.text || '').trim().slice(0, 80),
        question_text: s.text,
        question_type: s.type || 'single',
        options: (s.options || []).map(o => ({ label: o.label || '', points: Number(o.points) || 0, tags: (o.tags || []).slice() })),
      });
      try { const b = await API.get('/library/questions'); qb.bank = (b && b.items) || []; } catch (e) { /* keep the old list */ }
      ok('Question saved to your question library — pick it in any quiz.');
    } catch (e) { fail(e); }
  };

  const deleteStep = (id) => {
    const st = steps();
    delete st[id];
    Object.values(st).forEach(s => (s.options || []).forEach(o => { if (o.next === id) o.next = 'optin'; }));
    if (qb.draft.start === id) qb.draft.start = Object.keys(st)[0] || '';
    if (qb.sel === id) qb.sel = qb.draft.start || null;
    renderApp();
  };

  const move = (id, dir) => {
    const ids = order();
    const i = ids.indexOf(id); const j = i + dir;
    if (i < 0 || j < 0 || j >= ids.length) return;
    [ids[i], ids[j]] = [ids[j], ids[i]];
    const rebuilt = {};
    ids.forEach(k => { rebuilt[k] = steps()[k]; });
    qb.draft.steps = rebuilt;
    renderApp();
  };

  const setType = (type) => {
    const s = steps()[qb.sel];
    if (!s) return;
    s.type = type;
    if (type === 'text') { delete s.options; }
    else if (!Array.isArray(s.options)) {
      s.options = [{ id: uid(), label: '', next: 'optin', points: 0, tags: [] }];
    }
    renderApp();
  };

  const addOption = () => {
    const s = steps()[qb.sel];
    if (!s) return;
    s.options = s.options || [];
    if (s.options.length >= 12) { fail(new Error('A question can hold at most 12 answers.')); return; }
    s.options.push({ id: uid(), label: '', next: 'optin', points: 0, tags: [] });
    renderApp();
  };

  const dropOption = (i) => {
    const s = steps()[qb.sel];
    if (!s || !s.options) return;
    s.options.splice(i, 1);
    renderApp();
  };

  const setNext = (target, value) => {
    // "new" asks for a result name, so the visual builder can create a branch without a JSON box.
    if (value === '__new_result__') {
      const name = window.prompt('Name the result page (letters, digits, underscores):', 'winner');
      if (!name) { renderApp(); return; }
      value = 'result:' + slugish(name);
    }
    target.next = value || 'optin';
    renderApp();
  };

  // WHY THE SAVE REPORTED NOTHING (kanban t_6a859a59): "＋ Add" seeds a question with ONE blank
  // answer, and the save endpoint refuses a blank question or a blank answer label. Those refusals
  // name a raw UUID ("Option 7aaa0f1d-… needs a label."), which tells the operator nothing and made
  // Save look like it silently did nothing. Name the position in words first, open that question and
  // put the caret there, and only then let the server's own rules answer for anything left.
  const incomplete = () => {
    const ids = order();
    if (!ids.length) return { text: 'Add a question first — a quiz needs at least one question.' };
    for (let i = 0; i < ids.length; i++) {
      const id = ids[i];
      const s = steps()[id];
      const where = 'Question ' + (i + 1);
      if (!String(s.text || '').trim()) {
        return { text: where + ' has no question text yet — type the question the visitor reads.', stepId: id, focus: 'qb-text' };
      }
      if (s.type === 'text') continue;
      const opts = s.options || [];
      if (!opts.length) {
        return { text: where + ' has no answers yet — press “＋ Add answer” under the question.', stepId: id };
      }
      for (let j = 0; j < opts.length; j++) {
        if (!String(opts[j].label || '').trim()) {
          return {
            text: where + ', answer ' + (j + 1) + ' has no wording yet — type what the visitor should see on that answer.',
            stepId: id,
            focus: 'qb-opt-label-' + j,
          };
        }
      }
    }
    return null;
  };

  const saveDraft = async (thenPublish) => {
    if (qb.busy) return;
    const problem = incomplete();
    if (problem) {
      if (problem.stepId) qb.sel = problem.stepId;
      qb.msg = { kind: 'err', text: problem.text };
      renderApp();
      if (problem.focus) focusSoon(problem.focus);
      return;
    }
    qb.busy = true;
    try {
      const r = await API.put('/campaigns/' + encodeURIComponent(qb.slug) + '/quiz-draft', { draft: qb.draft });
      qb.baseline = JSON.stringify(qb.draft);
      qb.msg = { kind: 'ok', text: 'Saved — ' + r.steps + ' question(s).' };
      if (thenPublish) {
        const p = await API.post('/campaigns/' + encodeURIComponent(qb.slug) + '/quiz-publish');
        qb.msg = { kind: 'ok', text: 'Published version ' + p.version_no + '. Visitors now get this version; changing it again creates version ' + (p.version_no + 1) + '.' };
      }
      qb.busy = false;
      await loadOne();
    } catch (e) { qb.busy = false; fail(e); }
  };

  const lookInside = async (v) => {
    try {
      qb.view = await API.get('/campaigns/' + encodeURIComponent(qb.slug) + '/quiz-versions/' + v.version_id);
      renderApp();
    } catch (e) { fail(e); }
  };

  // ── the CRM tab ───────────────────────────────────────────────────────────────────────────────
  const saveConfig = async (extra) => {
    if (!qb.cfg) qb.cfg = { destination: 'off' };
    const body = Object.assign({
      destination: qb.cfg.destination || 'off',
      destination_url: qb.cfg.destination_url || '',
      core_crm_url: qb.cfg.core_crm_url || '',
      crm_mapping: qb.mapping,
    }, extra || {});
    if (qb.keyInput) body.core_crm_api_key = qb.keyInput;
    if (qb.secretInput) body.webhook_secret = qb.secretInput;
    const r = await API.put('/campaigns/' + encodeURIComponent(qb.slug) + '/quiz-integration', body);
    qb.keyInput = ''; qb.secretInput = '';
    qb.cfgMsg = { kind: 'ok', text: 'Saved. ' + (r.mapped_fields || 0) + ' field(s) mapped.' };
    if (extra && extra.core_crm_api_key) qb.cfg.has_core_crm_key = true;
    if (extra && extra.webhook_secret) qb.cfg.has_secret = true;
    renderApp();
    return r;
  };

  const saveAll = async () => {
    try { qb.cfgMsg = null; await saveAllInner(); } catch (e) { qb.cfgMsg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const saveAllInner = async () => {
    const extra = {};
    if (qb.keyInput) extra.core_crm_api_key = qb.keyInput;
    if (qb.secretInput) extra.webhook_secret = qb.secretInput;
    await saveConfig(extra);
    const d = await API.get('/campaigns/' + encodeURIComponent(qb.slug) + '/quiz-integration');
    qb.deliveries = d.deliveries || [];
    qb.cfg = d.integration;
    qb.cfgMsg = { kind: 'ok', text: 'Saved. Sending is ' + (qb.cfg.destination === 'off' ? 'off.' : 'on — new completions queue a delivery.') };
    renderApp();
  };

  const testConnection = async () => {
    try {
      qb.cfgMsg = { kind: 'ok', text: 'Testing…' }; renderApp();
      const body = {};
      if (qb.keyInput) body.core_crm_api_key = qb.keyInput;
      if (qb.cfg.destination_url) body.destination_url = qb.cfg.destination_url;
      if (qb.cfg.core_crm_url) body.core_crm_url = qb.cfg.core_crm_url;
      const r = await API.post('/campaigns/' + encodeURIComponent(qb.slug) + '/quiz-integration/test', body);
      qb.cfgMsg = { kind: r.ok ? 'ok' : 'err', text: r.message };
      if (r.fields && r.fields.length) qb.fields = r.fields;
      renderApp();
    } catch (e) { qb.cfgMsg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const retry = async (id) => {
    try {
      await API.post('/campaigns/' + encodeURIComponent(qb.slug) + '/quiz-deliveries/' + id + '/retry');
      const d = await API.get('/campaigns/' + encodeURIComponent(qb.slug) + '/quiz-integration');
      qb.deliveries = d.deliveries || [];
      renderApp();
    } catch (e) { qb.cfgMsg = { kind: 'err', text: e.message }; renderApp(); }
  };

  // ── render helpers ────────────────────────────────────────────────────────────────────────────
  const selStep = () => (qb.sel && steps()[qb.sel]) || null;
  const nextOptions = (currentId) => {
    const out = [{ value: 'optin', label: 'Ask for contact details' }];
    order().forEach(id => { if (id !== currentId) out.push({ value: id, label: 'Question: ' + (steps()[id].text || '(untitled)') }); });
    const results = new Set();
    Object.values(steps()).forEach(s => (s.options || []).forEach(o => {
      if (o.next && o.next.startsWith('result:')) results.add(o.next);
    }));
    results.forEach(v => out.push({ value: v, label: 'Result page: ' + v.slice(7) }));
    out.push({ value: '__new_result__', label: '＋ a new result page…' });
    return out;
  };

  const stepList = () => html`<div class="card p-3 h-full">
    <div class="flex items-center justify-between mb-2">
      <div class="text-xs font-semibold text-gray-500 uppercase">Questions</div>
      <button class="btn btn-sm" onClick=${addStep} title="Add a question">＋ Add</button>
    </div>
    <div class="mb-2">
      <select class="border rounded px-2 py-1 text-xs w-full mb-1" value=${qb.bankPick} aria-label="Pick a question from your question library"
        onChange=${e => { qb.bankPick = e.target.value; renderApp(); }}>
        <option value="">Pick from question library…</option>
        ${(qb.bank || []).map(q => html`<option value=${q.id}>${q.label || q.question_text}</option>`)}
      </select>
      <button class="btn btn-sm w-full" disabled=${!qb.bankPick} onClick=${pickFromBank}>Use this question</button>
    </div>
    ${order().length === 0 ? html`<div class="text-sm text-gray-400 py-6 text-center">No questions yet. Press Add to start.</div>` : null}
    <div class="flex flex-col gap-1">
      ${order().map((id, i) => {
        const s = steps()[id];
        return html`<div class="rounded border px-2 py-1.5 cursor-pointer ${qb.sel === id ? 'border-blue-400 bg-blue-50' : 'border-gray-200'}"
             onClick=${() => { qb.sel = id; renderApp(); }}>
          <div class="flex items-center gap-1">
            <span class="text-xs text-gray-400">${i + 1}.</span>
            ${qb.draft.start === id ? html`<span class="text-xs px-1 rounded bg-amber-100 text-amber-700" title="The first question a visitor sees">start</span>` : null}
            <span class="text-xs text-gray-400 ml-auto">${s.type}</span>
          </div>
          <div class="text-sm truncate" title=${s.text || ''}>${s.text || html`<i class="text-gray-400">(no question text)</i>`}</div>
          <div class="flex gap-1 mt-1">
            <button class="text-xs text-gray-500 hover:text-gray-800" onClick=${(e) => { e.stopPropagation(); qb.draft.start = id; renderApp(); }} title="Make this the first question">start</button>
            <button class="text-xs text-gray-500 hover:text-gray-800" onClick=${(e) => { e.stopPropagation(); move(id, -1); }} title="Move up">↑</button>
            <button class="text-xs text-gray-500 hover:text-gray-800" onClick=${(e) => { e.stopPropagation(); move(id, 1); }} title="Move down">↓</button>
            <button class="text-xs text-red-500 hover:text-red-700 ml-auto" onClick=${(e) => { e.stopPropagation(); if (window.confirm('Delete this question? Answers that pointed here will go to the contact step.')) deleteStep(id); }} title="Delete">✕</button>
          </div>
        </div>`;
      })}
    </div>
  </div>`;

  const stepEditor = () => {
    const s = selStep();
    if (!s) return html`<div class="card p-6 text-center text-sm text-gray-400 h-full flex items-center justify-center">Pick a question on the left, or add one.</div>`;
    return html`<div class="card p-4 h-full">
      <div class="flex items-center gap-2 mb-3">
        <span class="text-xs text-gray-400 uppercase">Question</span>
        <select class="border rounded px-2 py-1 text-xs" value=${s.type} onChange=${e => setType(e.target.value)} aria-label="Question type">
          <option value="single">One answer</option>
          <option value="multi">Several answers</option>
          <option value="text">Free text</option>
        </select>
      </div>
      <label class="text-xs text-gray-500 block mb-1" for="qb-text">Question text</label>
      <textarea id="qb-text" rows="2" class="w-full border rounded p-2 text-sm mb-3" value=${s.text || ''}
        placeholder="What is your main goal right now?"
        onInput=${e => { s.text = e.target.value; renderApp(); }}></textarea>

      <div class="flex justify-end mb-2">
        <button class="btn btn-sm btn-outline" onClick=${saveToBank} title="Save this question and its scoring to your account question library">Save to question library</button>
      </div>
      ${s.type === 'text' ? html`<div>
        <label class="text-xs text-gray-500 block mb-1" for="qb-next">After the answer, go to</label>
        <select id="qb-next" class="w-full border rounded px-2 py-1.5 text-sm" value=${s.next || 'optin'} onChange=${e => setNext(s, e.target.value)}>
          ${nextOptions(qb.sel).map(o => html`<option value=${o.value}>${o.label}</option>`)}
        </select>
      </div>` : html`<div>
        <div class="flex items-center justify-between mb-1">
          <div class="text-xs font-semibold text-gray-500 uppercase">Answers</div>
          <button class="btn btn-sm" onClick=${addOption}>＋ Add answer</button>
        </div>
        ${(s.options || []).map((o, i) => html`<div class="border rounded p-2 mb-2 bg-gray-50">
          <div class="flex gap-2 items-center mb-1">
            <input id=${'qb-opt-label-' + i} class="flex-1 border rounded px-2 py-1 text-sm" value=${o.label || ''} placeholder="Answer the visitor picks"
              aria-label=${'Answer ' + (i + 1) + ' label'}
              onInput=${e => { o.label = e.target.value; renderApp(); }} />
            <button class="text-xs text-red-500" title="Remove this answer" onClick=${() => dropOption(i)}>✕</button>
          </div>
          <div class="grid grid-cols-2 gap-2">
            <label class="text-xs text-gray-500">Points
              <input type="number" min="0" max="1000" class="w-full border rounded px-2 py-1 text-sm"
                value=${rawValue('points:' + o.id, o.points == null ? '0' : String(o.points))}
                onInput=${e => { setRaw('points:' + o.id, e.target.value); o.points = Number(e.target.value) || 0; renderApp(); }} />
            </label>
            <label class="text-xs text-gray-500">Tags (comma separated)
              <input class="w-full border rounded px-2 py-1 text-xs font-mono"
                value=${rawValue('tags:' + o.id, (o.tags || []).join(', '))}
                placeholder="goal:weight_loss"
                onInput=${e => { setRaw('tags:' + o.id, e.target.value); o.tags = e.target.value.split(',').map(t => t.trim()).filter(Boolean); renderApp(); }} />
            </label>
          </div>
          <label class="text-xs text-gray-500 block mt-2">Where this answer goes
            <select class="w-full border rounded px-2 py-1 text-sm" value=${o.next || 'optin'}
              onChange=${e => setNext(o, e.target.value)}>
              ${nextOptions(qb.sel).map(n => html`<option value=${n.value}>${n.label}</option>`)}
            </select>
          </label>
        </div>`)}
        ${!(s.options || []).length ? html`<div class="text-sm text-gray-400 py-3">No answers yet — add one.</div>` : null}
      </div>`}
    </div>`;
  };

  const branchMap = () => html`<div class="card p-3 mb-3">
    <div class="text-xs font-semibold text-gray-500 uppercase mb-2">Where each answer goes</div>
    ${order().length === 0 ? html`<div class="text-sm text-gray-400">Nothing to map yet.</div>` : html`<div class="flex flex-col gap-2 max-h-72 overflow-auto pr-1">
      ${order().map((id, i) => {
        const s = steps()[id];
        return html`<div>
          <div class="text-xs font-medium ${qb.draft.start === id ? 'text-amber-700' : 'text-gray-700'}">${i + 1}. ${s.text || '(untitled)'}</div>
          ${s.type === 'text'
            ? html`<div class="text-xs text-gray-500 pl-3">→ ${nextLabel(qb.draft, s.next || 'optin')}</div>`
            : (s.options || []).map(o => html`<div class="text-xs text-gray-500 pl-3">“${o.label || '(no label)'}” → ${nextLabel(qb.draft, o.next || 'optin')}</div>`)}
        </div>`;
      })}
    </div>`}
  </div>`;

  const publishPanel = () => html`<div class="card p-3">
    <div class="flex items-center justify-between mb-2">
      <div>
        <div class="text-sm font-semibold">Publish</div>
        <div class="text-xs text-gray-500">${qb.latest ? 'Live: version ' + qb.latest : 'Nothing is live yet.'}</div>
      </div>
      ${dirty() ? html`<span class="text-xs px-2 py-0.5 rounded bg-amber-100 text-amber-800">unsaved changes</span>` : html`<span class="text-xs px-2 py-0.5 rounded bg-green-100 text-green-700">saved</span>`}
    </div>
    <div class="flex gap-2">
      <button class="btn btn-sm" disabled=${!qb.slug || qb.busy} onClick=${() => saveDraft(false)}>Save draft</button>
      <button class="btn btn-sm btn-blue" disabled=${!qb.slug || qb.busy || order().length === 0} onClick=${() => saveDraft(true)}>Publish</button>
    </div>
    <div class="text-xs text-gray-500 mt-2">Publishing freezes a copy. If you change the quiz later, visitors keep the score they were given.</div>
    <div class="mt-3">
      <div class="text-xs font-semibold text-gray-500 uppercase mb-1">History</div>
      ${(qb.versions || []).length === 0 ? html`<div class="text-xs text-gray-400">No versions yet.</div>` : html`<div class="flex flex-col gap-1">
        ${qb.versions.map(v => html`<div class="flex items-center justify-between text-xs">
          <span>v${v.version_no} · ${new Date(v.published_at).toLocaleDateString()}</span>
          <button class="text-blue-600" onClick=${() => lookInside(v)}>look inside</button>
        </div>`)}
      </div>`}
    </div>
  </div>`;

  const frozenView = () => !qb.view ? null : html`<div class="card p-3 mt-3">
    <div class="flex items-center justify-between mb-1">
      <div class="text-sm font-medium">Version ${qb.view.version_no} — exactly what visitors get</div>
      <button class="text-xs text-gray-500" onClick=${() => { qb.view = null; renderApp(); }}>close</button>
    </div>
    <div class="text-xs ${qb.view.unchanged ? 'text-green-700' : 'text-red-700'} mb-2">
      ${qb.view.unchanged ? 'The stored copy still matches the fingerprint taken when it was published.' : 'This copy does not match its fingerprint — tell the engineer.'}
    </div>
    <pre class="text-xs bg-gray-50 rounded p-2 max-h-64 overflow-auto">${JSON.stringify(qb.view.document, null, 2)}</pre>
  </div>`;

  const integrationTab = () => {
    const c = qb.cfg || {};
    const fieldList = (qb.fields.length ? qb.fields : [
      { key: 'email', label: 'Email' }, { key: 'first_name', label: 'First name' },
      { key: 'last_name', label: 'Last name' }, { key: 'phone', label: 'Phone' },
      { key: 'company', label: 'Company' },
    ]);
    return html`<div>
      ${qb.cfgMsg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${qb.cfgMsg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${qb.cfgMsg.text}</div>` : null}
      <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <div class="card p-4">
          <div class="text-sm font-semibold mb-2">Where finished quizzes go</div>
          <label class="text-xs text-gray-500 block mb-1" for="qb-dest">Destination</label>
          <select id="qb-dest" class="w-full border rounded px-2 py-1.5 text-sm mb-3" value=${c.destination || 'off'}
            onChange=${e => { c.destination = e.target.value; renderApp(); }}>
            <option value="off">Off — keep the leads here only</option>
            <option value="n8n">The fleet's automation (n8n webhook)</option>
            <option value="webhook">My own webhook (Zapier, Make, anything)</option>
            <option value="core_crm">CoreSwift CRM</option>
          </select>
          ${c.destination === 'n8n' ? html`<div>
            <label class="text-xs text-gray-500 block mb-1" for="qb-url">Address (leave blank for the fleet default)</label>
            <input id="qb-url" class="w-full border rounded px-2 py-1.5 text-xs font-mono mb-2" value=${c.destination_url || ''}
              placeholder=${qb.defaultWebhook || ''} onInput=${e => { c.destination_url = e.target.value; }} />
          </div>` : null}
          ${c.destination === 'webhook' ? html`<div>
            <label class="text-xs text-gray-500 block mb-1" for="qb-url2">Webhook address</label>
            <input id="qb-url2" class="w-full border rounded px-2 py-1.5 text-xs font-mono mb-2" value=${c.destination_url || ''}
              placeholder="https://hooks.zapier.com/…" onInput=${e => { c.destination_url = e.target.value; }} />
            <label class="text-xs text-gray-500 block mb-1" for="qb-secret">Signing secret (optional)</label>
            <input id="qb-secret" type="password" class="w-full border rounded px-2 py-1.5 text-xs mb-2" value=${qb.secretInput}
              placeholder=${c.has_secret ? '•••• stored — type to replace' : 'used to sign each message'}
              onInput=${e => { qb.secretInput = e.target.value; }} />
          </div>` : null}
          ${c.destination === 'core_crm' ? html`<div>
            <label class="text-xs text-gray-500 block mb-1" for="qb-crm">CoreSwift address</label>
            <input id="qb-crm" class="w-full border rounded px-2 py-1.5 text-xs font-mono mb-2" value=${c.core_crm_url || ''}
              placeholder="https://coreswiftcrm.com" onInput=${e => { c.core_crm_url = e.target.value; }} />
            <label class="text-xs text-gray-500 block mb-1" for="qb-key">This workspace's API key</label>
            <input id="qb-key" type="password" class="w-full border rounded px-2 py-1.5 text-xs mb-2"
              value=${qb.keyInput} placeholder=${c.has_core_crm_key ? '•••• stored — type to replace' : 'paste the key from CoreSwift'}
              onInput=${e => { qb.keyInput = e.target.value; }} />
          </div>` : null}
          <div class="flex gap-2 mt-2">
            <button class="btn btn-sm" onClick=${saveAll}>Save</button>
            <button class="btn btn-sm btn-blue" disabled=${c.destination === 'off'} onClick=${testConnection}>Test connection</button>
          </div>
          <div class="text-xs text-gray-500 mt-2">A finished quiz is saved first and sent in the background — a slow CRM never makes a visitor wait.</div>
        </div>

        <div class="card p-4">
          <div class="text-sm font-semibold mb-2">Which answer goes in which field</div>
          <datalist id="qb-field-list">
            ${fieldList.map(f => html`<option value=${f.key}>${f.label || f.key}</option>`)}
          </datalist>
          <div class="flex flex-col gap-1 max-h-80 overflow-auto pr-1">
            ${(qb.sources || []).map(src => html`<div class="flex items-center gap-2">
              <div class="text-xs flex-1 truncate" title=${src.hint || ''}>${src.label}</div>
              <input class="w-40 border rounded px-2 py-1 text-xs font-mono" list="qb-field-list"
                value=${qb.mapping[src.key] || ''} placeholder="CRM field"
                aria-label=${'CRM field for ' + src.label}
                onInput=${e => { if (e.target.value.trim()) qb.mapping[src.key] = e.target.value.trim(); else delete qb.mapping[src.key]; }} />
            </div>`)}
          </div>
          <div class="text-xs text-gray-500 mt-2">Type a field name if the CRM list is not available — matching is by name, so a new field appears in CoreSwift on the first lead.</div>
        </div>
      </div>

      <div class="card p-4 mt-4">
        <div class="text-sm font-semibold mb-2">Recent sends</div>
        ${(qb.deliveries || []).length === 0 ? html`<div class="text-sm text-gray-400 py-3">Nothing sent yet. Finish a quiz and it will appear here.</div>` : html`<table class="table w-full text-sm">
          <thead><tr><th>When</th><th>Lead</th><th>Goes to</th><th>State</th><th>Tries</th><th>Last problem</th><th></th></tr></thead>
          <tbody>${qb.deliveries.map(j => html`<tr>
            <td class="text-xs text-gray-500">${new Date(j.created_at).toLocaleString()}</td>
            <td class="text-xs">${j.lead_email || '(no email)'}</td>
            <td class="text-xs">${j.kind}</td>
            <td class="text-xs">${j.status}</td>
            <td class="text-xs">${j.attempts}</td>
            <td class="text-xs text-red-600 max-w-xs truncate" title=${j.last_error || ''}>${j.last_error || ''}</td>
            <td class="text-right">${j.status === 'dead' ? html`<button class="text-xs text-blue-600" onClick=${() => retry(j.id)}>try again</button>` : null}</td>
          </tr>`)}</tbody>
        </table>`}
      </div>
    </div>`;
  };

  // ── the public player link (kanban t_b898f07f) ────────────────────────────────────────────────
  // The quiz a visitor opens is the app-rendered page at /q/<slug> (nginx proxies /q/ to the app).
  // Until this control existed the builder could publish a quiz that nobody could hand out: the
  // address was never shown anywhere in either console (gallery and rules both show theirs). The
  // host is derived — the console is served from admin.<domain>, the player from app.<domain>.
  const publicUrl = () => {
    const h = (window.location.host || '').replace(/^admin\./, 'app.');
    return (window.location.protocol || 'https:') + '//' + h + '/q/' + encodeURIComponent(qb.slug || '');
  };
  const copyPublicUrl = () => {
    const url = publicUrl();
    const done = () => { qb.msg = { kind: 'ok', text: 'Link copied: ' + url }; renderApp(); };
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(url).then(done).catch(() => { window.prompt('Copy this link', url); });
    } else { window.prompt('Copy this link', url); }
  };

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div>
        <h2 class="text-xl font-bold">Quiz builder</h2>
        <p class="text-sm text-gray-500">Build the quiz by pointing and clicking, then publish it. Each published copy is kept, so a past score can always be explained.</p>
      </div>
      <div class="flex items-center gap-2">
        <select aria-label="Campaign" class="border rounded px-3 py-1.5 text-sm" value=${qb.slug}
          onChange=${e => { qb.slug = e.target.value; loadOne(); }}>
          ${(qb.campaigns || []).map(c => html`<option value=${c.slug}>${c.name} (${c.type})</option>`)}
        </select>
        <button class="btn btn-sm" onClick=${loadOne} title="Reload from the server">↻</button>
      </div>
    </div>

    ${qb.slug ? html`<div class="card p-3 mb-3 flex items-center gap-2 flex-wrap">
      <span class="text-xs font-semibold text-gray-500 uppercase">Public quiz link</span>
      <a id="qb-public-link" class="text-xs font-mono text-blue-600 underline" href=${publicUrl()}
         target="_blank" rel="noopener" title="Open the page a visitor sees">${publicUrl()}</a>
      <button id="qb-copy-link" class="btn btn-sm" onClick=${copyPublicUrl}
        title="Copy this address so you can paste it in an email, a post or a QR code">Copy</button>
      <span class="text-xs text-gray-500">This is the address you give visitors. It always shows the published version — a draft nobody can reach.</span>
    </div>` : null}

    <div class="flex gap-2 mb-3">
      <button class="btn btn-sm ${qb.tab === 'design' ? 'btn-blue' : ''}" onClick=${() => { qb.tab = 'design'; renderApp(); }}>Design</button>
      <button class="btn btn-sm ${qb.tab === 'crm' ? 'btn-blue' : ''}" onClick=${() => { qb.tab = 'crm'; renderApp(); }}>Send to CRM</button>
    </div>

    ${qb.msg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${qb.msg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${qb.msg.text}</div>` : null}

    ${qb.tab === 'design' ? html`<div class="grid grid-cols-1 xl:grid-cols-[220px_minmax(0,1fr)_340px] gap-3 items-start">
      <div class="min-w-0">${stepList()}</div>
      <div class="min-w-0">${stepEditor()}</div>
      <div class="min-w-0">${branchMap()}${publishPanel()}</div>
    </div>${frozenView()}` : integrationTab()}
  </div>`;
};

/* Inline guide (fleet standard): the help panel that follows this screen. */
if (typeof window !== 'undefined') {
  window.appGuidePages = window.appGuidePages || {};
  window.appGuidePages['quizbuilder'] = {
    title: 'Quiz builder',
    desc: 'Design a quiz without typing JSON. The left column is the order of the questions, the middle is the question you are editing, and the right shows where each answer leads and the Publish button. Publishing keeps a frozen copy — a later edit becomes a new version, so nobody\'s past score can change.',
    actions: [
      'Press Add on the left to create a question, then write its text.',
      'Click an answer to set how many points it is worth and which question or result comes next.',
      'Press Save draft to keep the working copy; press Publish to make it live for visitors.',
      'The Public quiz link box shows the address visitors open — press Copy and paste it in an email, a social post or a QR code.',
      'Open Send to CRM to choose where finished quizzes go and which answer lands in which field.',
      'Every send is listed with its state and last problem, so a lead is never silently lost.',
    ],
  };
}

register({
  nav: [{ id: 'quizbuilder', label: 'Quiz builder', icon: '🎛️', order: 28 }],
  views: { quizbuilder: BuilderView },
});

export { BuilderView };
