/* IncentiveSwift admin console — module `libraries`.
 *
 * The account-level LIBRARY BANKS (kanban t_86868d36, David 2026-12-15): anything typed more than
 * once lives here and is PICKED, not retyped. Five banks + the sender identity every email carries:
 *
 *   library-legal         the account's legal text, one per doc kind (campaign rules, privacy,
 *                         reward terms, acknowledgement line)
 *   library-media         reward art, logos, banners — image stored in Cloudflare R2, swap in one place
 *   library-messages      reward messages, email subjects, SMS wording
 *   library-questions     reusable quiz questions WITH their scoring (points + tags per answer)
 *   library-destinations  named destination URLs
 *   sender-identity       company name / colour / logo for every email + certificate (the SAME
 *                         email_branding document the Settings screen edits)
 *
 * Every call goes to `/api/v1/library/...` (same server functions the MCP door calls). Deleting
 * this file and its line in ../app.js removes exactly these screens and their API calls.
 */
import { API, html, renderApp, viewState, register } from '../core.js';
const EmojiBtn = (id) => html`<button type="button" class="btn btn-sm btn-outline" data-emoji-btn=${id} aria-haspopup="dialog" aria-label="Insert emoji" title="Insert emoji" style="padding:2px 8px;line-height:1.4">😀 Emoji</button>`;


const fmtBytes = (n) => {
  const b = Number(n) || 0;
  if (b < 1024) return b + ' B';
  if (b < 1024 * 1024) return (b / 1024).toFixed(0) + ' KB';
  return (b / (1024 * 1024)).toFixed(1) + ' MB';
};

const Msg = (m) => m ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${m.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${m.text}</div>` : null;

const readImage = (file) => new Promise((resolve, reject) => {
  const fr = new FileReader();
  fr.onload = () => {
    const s = String(fr.result || '');
    const i = s.indexOf(',');
    resolve({ type: file.type || 'image/png', base64: i >= 0 ? s.slice(i + 1) : s });
  };
  fr.onerror = () => reject(new Error('Could not read that file'));
  fr.readAsDataURL(file);
});

const errText = async (r) => {
  const d = await r.json().catch(() => ({}));
  return (d && (d.error || d.message)) || ('Request failed (' + r.status + ')');
};

/* ── QUESTIONS ─────────────────────────────────────────────────────────────────────────────── */
const QuestionsView = () => {
  const st = viewState('library-questions', { items: [], loaded: false, msg: null, edit: null, busy: false });
  const blank = () => ({ id: '', label: '', question_text: '', question_type: 'single', options: [{ label: '', points: 0, tags: '' }] });
  const load = async () => {
    try { const d = await API.get('/library/questions'); st.items = d.items || []; st.loaded = true; }
    catch (e) { st.msg = { kind: 'err', text: e.message }; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const edit = (it) => {
    st.edit = it ? {
      id: it.id, label: it.label || '', question_text: it.question_text || '', question_type: it.question_type || 'single',
      options: (it.options && it.options.length ? it.options : [{ label: '', points: 0, tags: [] }]).map(o => ({ label: o.label || '', points: o.points || 0, tags: (o.tags || []).join(', ') })),
    } : blank();
    st.msg = null; renderApp();
  };
  const save = async () => {
    const e = st.edit; if (!e) return;
    st.busy = true; st.msg = null; renderApp();
    try {
      const body = {
        id: e.id || undefined, label: e.label, question_text: e.question_text, question_type: e.question_type,
        options: e.question_type === 'text' ? [] : e.options.map(o => ({ label: o.label, points: Number(o.points) || 0, tags: String(o.tags || '').split(',').map(t => t.trim()).filter(Boolean) })),
      };
      await API.post('/library/questions', body);
      st.edit = null; st.msg = { kind: 'ok', text: 'Question saved to your library.' };
      await load();
    } catch (err) { st.msg = { kind: 'err', text: err.message }; }
    st.busy = false; renderApp();
  };
  const del = async (it) => {
    try { await API.del('/library/questions/' + it.id); st.msg = { kind: 'ok', text: 'Question removed from the library.' }; await load(); }
    catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div><h2 class="text-xl font-bold">Questions library</h2>
        <p class="text-sm text-gray-500">Quiz questions with their scoring — saved once on the account and picked into any quiz.</p></div>
      <button class="btn btn-primary" onClick=${() => edit(null)}>＋ New question</button>
    </div>
    ${Msg(st.msg)}
    ${st.edit ? html`<div class="card p-4 mb-4">
      <div class="text-sm font-semibold mb-2">${st.edit.id ? 'Edit question' : 'New question'}</div>
      <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
        <label class="text-xs text-gray-500">Label (short name)<input class="input w-full" value=${st.edit.label} placeholder="Goal question"
          onInput=${ev => { st.edit.label = ev.target.value; renderApp(); }} /></label>
        <label class="text-xs text-gray-500">Type
          <select class="border rounded px-2 py-1.5 text-sm w-full" value=${st.edit.question_type}
            onChange=${ev => { st.edit.question_type = ev.target.value; renderApp(); }}>
            <option value="single">One answer</option><option value="multi">Several answers</option><option value="text">Free text</option>
          </select></label>
      </div>
      <label class="text-xs text-gray-500 block mt-3">Question text
        <textarea rows="2" class="w-full border rounded p-2 text-sm" value=${st.edit.question_text}
          onInput=${ev => { st.edit.question_text = ev.target.value; renderApp(); }}></textarea></label>
      ${st.edit.question_type === 'text' ? null : html`<div class="mt-3">
        <div class="flex items-center justify-between mb-1">
          <div class="text-xs font-semibold text-gray-500 uppercase">Answers & scoring</div>
          <button class="btn btn-sm" onClick=${() => { st.edit.options.push({ label: '', points: 0, tags: '' }); renderApp(); }}>＋ Add answer</button>
        </div>
        ${st.edit.options.map((o, i) => html`<div class="grid grid-cols-12 gap-2 mb-2 items-end">
          <label class="text-xs text-gray-500 col-span-5">Answer<input class="border rounded px-2 py-1 text-sm w-full" value=${o.label}
            onInput=${ev => { o.label = ev.target.value; renderApp(); }} /></label>
          <label class="text-xs text-gray-500 col-span-2">Points<input type="number" min="0" max="1000" class="border rounded px-2 py-1 text-sm w-full" value=${String(o.points)}
            onInput=${ev => { o.points = ev.target.value; renderApp(); }} /></label>
          <label class="text-xs text-gray-500 col-span-4">Tags (comma separated)<input class="border rounded px-2 py-1 text-xs font-mono w-full" value=${o.tags}
            placeholder="goal:weight_loss" onInput=${ev => { o.tags = ev.target.value; renderApp(); }} /></label>
          <button class="text-xs text-red-500 col-span-1 pb-1" title="Remove answer"
            onClick=${() => { st.edit.options.splice(i, 1); renderApp(); }}>✕</button>
        </div>`)}
      </div>`}
      <div class="flex gap-2 mt-3">
        <button class="btn btn-primary" disabled=${st.busy} onClick=${save}>${st.busy ? 'Saving…' : 'Save question'}</button>
        <button class="btn" onClick=${() => { st.edit = null; renderApp(); }}>Cancel</button>
      </div>
    </div>` : null}
    <div class="card p-4">
      ${(st.items || []).length === 0 ? html`<div class="text-sm text-gray-400">No questions in your library yet. Save one here, then pick it in any quiz.</div>` : html`<table class="w-full text-sm">
        <thead><tr class="text-left text-xs text-gray-500 uppercase"><th class="py-1">Label</th><th>Question</th><th>Type</th><th>Answers</th><th></th></tr></thead>
        <tbody>${st.items.map(it => html`<tr class="border-t">
          <td class="py-2 pr-2 font-medium">${it.label || '—'}</td>
          <td class="py-2 pr-2">${it.question_text}</td>
          <td class="py-2 pr-2 text-xs">${it.question_type}</td>
          <td class="py-2 pr-2 text-xs">${(it.options || []).length}</td>
          <td class="py-2 text-right whitespace-nowrap"><button class="btn btn-sm" onClick=${() => edit(it)}>Edit</button>
            <button class="text-xs text-red-500 ml-2" onClick=${() => del(it)}>Delete</button></td>
        </tr>`)}</tbody></table>`}
    </div>
  </div>`;
};

/* ── MEDIA ─────────────────────────────────────────────────────────────────────────────────── */
const MediaView = () => {
  const st = viewState('library-media', { items: [], loaded: false, msg: null, f: { name: '', kind: 'reward_art', alt_text: '' }, busy: false });
  const load = async () => {
    try { const d = await API.get('/library/media'); st.items = d.items || []; st.loaded = true; }
    catch (e) { st.msg = { kind: 'err', text: e.message }; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const upload = async (file) => {
    if (!file) return;
    if (!String(st.f.name || '').trim()) { st.msg = { kind: 'err', text: 'Give the image a name first (e.g. "Hotel card art").' }; renderApp(); return; }
    st.busy = true; st.msg = null; renderApp();
    try {
      const q = new URLSearchParams({ name: st.f.name, kind: st.f.kind, alt_text: st.f.alt_text || '' });
      const r = await fetch(window.location.origin + '/api/v1/library/media-upload?' + q.toString(), {
        method: 'POST',
        headers: { 'Authorization': 'Bearer ' + API.token, 'Content-Type': file.type || 'image/png' },
        body: file,
      });
      if (!r.ok) throw new Error(await errText(r));
      st.f = { name: '', kind: st.f.kind, alt_text: '' };
      st.msg = { kind: 'ok', text: 'Image saved to your media bank.' };
      await load();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; }
    st.busy = false; renderApp();
  };
  const swap = async (it, file) => {
    if (!file) return;
    st.busy = true; st.msg = null; renderApp();
    try {
      const r = await fetch(window.location.origin + '/api/v1/library/media/' + it.id + '/image', {
        method: 'PUT',
        headers: { 'Authorization': 'Bearer ' + API.token, 'Content-Type': file.type || 'image/png' },
        body: file,
      });
      if (!r.ok) throw new Error(await errText(r));
      st.msg = { kind: 'ok', text: 'Image swapped — every place that shows this image now shows the new one.' };
      await load();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; }
    st.busy = false; renderApp();
  };
  const del = async (it) => {
    try { await API.del('/library/media/' + it.id); st.msg = { kind: 'ok', text: 'Image removed.' }; await load(); }
    catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  // Mint the account-scoped link for this one image (GET /library/media/:id/url). The server
  // refuses any id outside the caller's own account, so this is the only way to obtain the link.
  const link = async (it) => {
    try {
      const d = await API.get('/library/media/' + it.id + '/url');
      const abs = window.location.origin + d.url;
      try { await navigator.clipboard.writeText(abs); } catch (_) {}
      st.msg = { kind: 'ok', text: 'Image link ready (copied): ' + abs };
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  return html`<div>
    <div class="mb-4"><h2 class="text-xl font-bold">Media library</h2>
      <p class="text-sm text-gray-500">Reward art, logos and banners stored once on the account — swap the image in one place and every reward, email and page that shows it updates.</p></div>
    ${Msg(st.msg)}
    <div class="card p-4 mb-4">
      <div class="text-sm font-semibold mb-2">Add an image</div>
      <div class="grid grid-cols-1 md:grid-cols-3 gap-3">
        <label class="text-xs text-gray-500">Name<input class="input w-full" placeholder="Hotel savings card art" value=${st.f.name}
          onInput=${ev => { st.f.name = ev.target.value; renderApp(); }} /></label>
        <label class="text-xs text-gray-500">Kind
          <select class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.kind} onChange=${ev => { st.f.kind = ev.target.value; renderApp(); }}>
            <option value="reward_art">Reward art</option><option value="logo">Logo</option><option value="banner">Banner</option><option value="general">General</option>
          </select></label>
        <label class="text-xs text-gray-500">Alt text (for accessibility)<input class="input w-full" placeholder="Gold hotel card" value=${st.f.alt_text}
          onInput=${ev => { st.f.alt_text = ev.target.value; renderApp(); }} /></label>
      </div>
      <div class="mt-3"><label class="text-xs text-gray-500">Image file (PNG, JPEG, GIF or WebP, up to 2 MB)
        <input type="file" accept="image/png,image/jpeg,image/gif,image/webp" disabled=${st.busy}
          onChange=${ev => { upload(ev.target.files && ev.target.files[0]); ev.target.value = ''; }} /></label></div>
    </div>
    <div class="card p-4">
      ${(st.items || []).length === 0 ? html`<div class="text-sm text-gray-400">No images in your media bank yet.</div>` : html`<div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-3">
        ${st.items.map(it => html`<div class="border rounded p-3">
          <div class="mb-2 bg-gray-50 rounded flex items-center justify-center" style="height:120px;overflow:hidden">
            ${it.byte_size > 0 ? html`<img src=${it.url} alt=${it.alt_text || it.name} style="max-width:100%;max-height:120px"/>` : html`<span class="text-xs text-gray-400">no image yet</span>`}
          </div>
          <div class="font-medium text-sm">${it.name}</div>
          <div class="text-xs text-gray-500 mb-2">${it.kind} · ${fmtBytes(it.byte_size)}</div>
          <div class="flex items-center gap-2 flex-wrap">
            <label class="btn btn-sm">Swap image<input type="file" accept="image/png,image/jpeg,image/gif,image/webp" class="hidden"
              onChange=${ev => { swap(it, ev.target.files && ev.target.files[0]); ev.target.value = ''; }} /></label>
            ${it.r2_key ? html`<button class="btn btn-sm" onClick=${() => link(it)}>Copy link</button>` : ''}
            <button class="text-xs text-red-500" onClick=${() => del(it)}>Delete</button>
          </div>
        </div>`)}
      </div>`}
    </div>
  </div>`;
};

/* ── MESSAGES ──────────────────────────────────────────────────────────────────────────────── */
const MessagesView = () => {
  const st = viewState('library-messages', { items: [], loaded: false, msg: null, edit: null, busy: false });
  const blank = () => ({ id: '', name: '', kind: 'reward_message', subject: '', body: '' });
  const load = async () => {
    try { const d = await API.get('/library/messages'); st.items = d.items || []; st.loaded = true; }
    catch (e) { st.msg = { kind: 'err', text: e.message }; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const edit = (it) => { st.edit = it ? { id: it.id, name: it.name || '', kind: it.kind || 'general', subject: it.subject || '', body: it.body || '' } : blank(); st.msg = null; renderApp(); };
  const save = async () => {
    const e = st.edit; if (!e) return;
    st.busy = true; st.msg = null; renderApp();
    try {
      await API.post('/library/messages', { id: e.id || undefined, name: e.name, kind: e.kind, subject: e.subject, body: e.body });
      st.edit = null; st.msg = { kind: 'ok', text: 'Message saved to your library.' };
      await load();
    } catch (err) { st.msg = { kind: 'err', text: err.message }; }
    st.busy = false; renderApp();
  };
  const del = async (it) => {
    try { await API.del('/library/messages/' + it.id); st.msg = { kind: 'ok', text: 'Message removed.' }; await load(); }
    catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  // SMS wording is counted in the encoding it will actually be sent in: an emoji or an accented
  // letter leaves the 7-bit alphabet (70 characters per text instead of 160), so the count moves
  // the moment one is typed and the warning is seen BEFORE the message goes out.
  const smsInfo = st.edit && st.edit.kind === 'sms' && window.ISEmoji && window.ISEmoji.segmentInfo
    ? window.ISEmoji.segmentInfo(st.edit.body || '')
    : null;
  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div><h2 class="text-xl font-bold">Message library</h2>
        <p class="text-sm text-gray-500">Reward messages, email subjects and SMS wording — saved once on the account and picked wherever a message is sent.</p></div>
      <button class="btn btn-primary" onClick=${() => edit(null)}>＋ New message</button>
    </div>
    ${Msg(st.msg)}
    ${st.edit ? html`<div class="card p-4 mb-4">
      <div class="text-sm font-semibold mb-2">${st.edit.id ? 'Edit message' : 'New message'}</div>
      <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
        <label class="text-xs text-gray-500">Name<input class="input w-full" placeholder="Reward delivered" value=${st.edit.name}
          onInput=${ev => { st.edit.name = ev.target.value; renderApp(); }} /></label>
        <label class="text-xs text-gray-500">Kind
          <select class="border rounded px-2 py-1.5 text-sm w-full" value=${st.edit.kind} onChange=${ev => { st.edit.kind = ev.target.value; renderApp(); }}>
            <option value="reward_message">Reward message</option><option value="email_subject">Email subject</option>
            <option value="email_body">Email body</option><option value="sms">SMS wording</option><option value="general">General</option>
          </select></label>
      </div>
      <label class="text-xs text-gray-500 block mt-3">Subject (email kinds)<input class="input w-full" value=${st.edit.subject}
        onInput=${ev => { st.edit.subject = ev.target.value; renderApp(); }} /></label>
      <div class="text-xs text-gray-500 block mt-3">Message
        <textarea id="lib-body" rows="5" class="w-full border rounded p-2 text-sm" value=${st.edit.body}
          onInput=${ev => { st.edit.body = ev.target.value; renderApp(); }}></textarea>
        <div class="mt-1 flex items-center gap-2 flex-wrap">${EmojiBtn('lib-body')}
          ${smsInfo ? html`<span data-sms-counter class="text-xs ${smsInfo.segments > 1 ? 'text-amber-700 font-medium' : 'text-gray-500'}">
            ${smsInfo.segments === 0 ? '0 characters \u2014 1 text' : `${smsInfo.encoding} \u00b7 ${smsInfo.length} characters \u00b7 ${smsInfo.segments} text${smsInfo.segments === 1 ? '' : 's'} (${smsInfo.remaining} left in this text)`}
            ${smsInfo.segments > 1 ? html`<span class="block" data-sms-warning>An emoji or accented letter leaves the 7-bit alphabet, so each text carries 70 characters instead of 160.</span>` : null}
          </span>` : null}
        </div></div>
      <div class="flex gap-2 mt-3">
        <button class="btn btn-primary" disabled=${st.busy} onClick=${save}>${st.busy ? 'Saving…' : 'Save message'}</button>
        <button class="btn" onClick=${() => { st.edit = null; renderApp(); }}>Cancel</button>
      </div>
    </div>` : null}
    <div class="card p-4">
      ${(st.items || []).length === 0 ? html`<div class="text-sm text-gray-400">No saved messages yet.</div>` : html`<table class="w-full text-sm">
        <thead><tr class="text-left text-xs text-gray-500 uppercase"><th class="py-1">Name</th><th>Kind</th><th>Subject</th><th>Message</th><th></th></tr></thead>
        <tbody>${st.items.map(it => html`<tr class="border-t">
          <td class="py-2 pr-2 font-medium">${it.name}</td><td class="py-2 pr-2 text-xs">${it.kind}</td>
          <td class="py-2 pr-2">${it.subject || '—'}</td>
          <td class="py-2 pr-2 text-xs text-gray-600" style="max-width:28rem;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${it.body || '—'}</td>
          <td class="py-2 text-right whitespace-nowrap"><button class="btn btn-sm" onClick=${() => edit(it)}>Edit</button>
            <button class="text-xs text-red-500 ml-2" onClick=${() => del(it)}>Delete</button></td>
        </tr>`)}</tbody></table>`}
    </div>
  </div>`;
};

/* ── DESTINATIONS ──────────────────────────────────────────────────────────────────────────── */
const DestinationsView = () => {
  const st = viewState('library-destinations', { items: [], loaded: false, msg: null, edit: null, busy: false });
  const blank = () => ({ id: '', name: '', kind: 'url', url: '', notes: '' });
  const load = async () => {
    try { const d = await API.get('/library/destinations'); st.items = d.items || []; st.loaded = true; }
    catch (e) { st.msg = { kind: 'err', text: e.message }; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const edit = (it) => { st.edit = it ? { id: it.id, name: it.name || '', kind: it.kind || 'url', url: it.url || '', notes: it.notes || '' } : blank(); st.msg = null; renderApp(); };
  const save = async () => {
    const e = st.edit; if (!e) return;
    st.busy = true; st.msg = null; renderApp();
    try {
      await API.post('/library/destinations', { id: e.id || undefined, name: e.name, kind: e.kind, url: e.url, notes: e.notes });
      st.edit = null; st.msg = { kind: 'ok', text: 'Destination saved.' };
      await load();
    } catch (err) { st.msg = { kind: 'err', text: err.message }; }
    st.busy = false; renderApp();
  };
  const del = async (it) => {
    try { await API.del('/library/destinations/' + it.id); st.msg = { kind: 'ok', text: 'Destination removed.' }; await load(); }
    catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div><h2 class="text-xl font-bold">Destination presets</h2>
        <p class="text-sm text-gray-500">Named URLs (redirect, claim, review, booking) saved once on the account and picked instead of retyped.</p></div>
      <button class="btn btn-primary" onClick=${() => edit(null)}>＋ New destination</button>
    </div>
    ${Msg(st.msg)}
    ${st.edit ? html`<div class="card p-4 mb-4">
      <div class="text-sm font-semibold mb-2">${st.edit.id ? 'Edit destination' : 'New destination'}</div>
      <div class="grid grid-cols-1 md:grid-cols-3 gap-3">
        <label class="text-xs text-gray-500">Name<input class="input w-full" placeholder="Review page" value=${st.edit.name}
          onInput=${ev => { st.edit.name = ev.target.value; renderApp(); }} /></label>
        <label class="text-xs text-gray-500">Kind
          <select class="border rounded px-2 py-1.5 text-sm w-full" value=${st.edit.kind} onChange=${ev => { st.edit.kind = ev.target.value; renderApp(); }}>
            <option value="url">URL</option><option value="redirect">Redirect</option><option value="claim">Claim link</option>
            <option value="review">Review</option><option value="booking">Booking</option>
          </select></label>
        <label class="text-xs text-gray-500">URL<input class="input w-full" placeholder="https://example.com/review" value=${st.edit.url}
          onInput=${ev => { st.edit.url = ev.target.value; renderApp(); }} /></label>
      </div>
      <label class="text-xs text-gray-500 block mt-3">Notes<input class="input w-full" value=${st.edit.notes}
        onInput=${ev => { st.edit.notes = ev.target.value; renderApp(); }} /></label>
      <div class="flex gap-2 mt-3">
        <button class="btn btn-primary" disabled=${st.busy} onClick=${save}>${st.busy ? 'Saving…' : 'Save destination'}</button>
        <button class="btn" onClick=${() => { st.edit = null; renderApp(); }}>Cancel</button>
      </div>
    </div>` : null}
    <div class="card p-4">
      ${(st.items || []).length === 0 ? html`<div class="text-sm text-gray-400">No destination presets yet.</div>` : html`<table class="w-full text-sm">
        <thead><tr class="text-left text-xs text-gray-500 uppercase"><th class="py-1">Name</th><th>Kind</th><th>URL</th><th>Notes</th><th></th></tr></thead>
        <tbody>${st.items.map(it => html`<tr class="border-t">
          <td class="py-2 pr-2 font-medium">${it.name}</td><td class="py-2 pr-2 text-xs">${it.kind}</td>
          <td class="py-2 pr-2 text-xs font-mono" style="max-width:26rem;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${it.url}</td>
          <td class="py-2 pr-2 text-xs text-gray-500">${it.notes || '—'}</td>
          <td class="py-2 text-right whitespace-nowrap"><button class="btn btn-sm" onClick=${() => edit(it)}>Edit</button>
            <button class="text-xs text-red-500 ml-2" onClick=${() => del(it)}>Delete</button></td>
        </tr>`)}</tbody></table>`}
    </div>
  </div>`;
};

/* ── LEGAL ─────────────────────────────────────────────────────────────────────────────────── */
// The legal library IS the account-default level of the one resolver (`legal_defaults`, is69):
// one document per reward type (vacation incentive, dining voucher, hotel savings card) that the
// result page, the reward email and /legal all read. Portfolio/admin accounts link to the one
// shared page /legal; every other account opens the same text as a pop-up at the point of use.
const LegalView = () => {
  const st = viewState('library-legal', { items: [], loaded: false, msg: null, busy: '', drafts: {} });
  const load = async () => {
    try {
      const d = await API.get('/library/legal');
      st.items = d.items || []; st.loaded = true;
      const dr = {};
      (st.items || []).forEach(it => {
        // ONE banner per reward type: the terms text and the FAQ Q&A list live in the same document.
        dr[it.doc_key] = Object.assign({ doc_key: it.doc_key }, it.terms || {}, { faqs: (it.faqs || []).map(f => ({ question: f.question || '', answer: f.answer || '' })) });
      });
      st.drafts = dr;
    } catch (e) { st.msg = { kind: 'err', text: e.message }; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const TITLES = { vacation_incentive: 'Vacation incentive terms', dining_voucher: 'Dining voucher terms', hotel_savings_card: 'Hotel savings card terms' };
  const setField = (k, field, value) => {
    const d = Object.assign({}, st.drafts[k] || { doc_key: k }); d[field] = value;
    st.drafts = Object.assign({}, st.drafts, { [k]: d }); renderApp();
  };
  const setFaq = (k, i, field, value) => {
    const d = Object.assign({}, st.drafts[k] || { doc_key: k });
    const list = (d.faqs || []).map((f, n) => n === i ? Object.assign({}, f, { [field]: value }) : f);
    d.faqs = list; st.drafts = Object.assign({}, st.drafts, { [k]: d }); renderApp();
  };
  const addFaq = (k) => {
    const d = Object.assign({}, st.drafts[k] || { doc_key: k });
    d.faqs = (d.faqs || []).concat([{ question: '', answer: '' }]);
    st.drafts = Object.assign({}, st.drafts, { [k]: d }); renderApp();
  };
  const removeFaq = (k, i) => {
    const d = Object.assign({}, st.drafts[k] || { doc_key: k });
    d.faqs = (d.faqs || []).filter((_, n) => n !== i);
    st.drafts = Object.assign({}, st.drafts, { [k]: d }); renderApp();
  };
  const save = async (k) => {
    const d = st.drafts[k] || { doc_key: k };
    st.busy = k; st.msg = null; renderApp();
    try {
      await API.post('/library/legal', Object.assign({}, d, { doc_key: k }));
      st.msg = { kind: 'ok', text: 'Saved. Every point of use (result page, reward email, the legal page) now shows this text.' };
      await load();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; st.busy = ''; renderApp(); }
  };
  return html`<div>
    <div class="mb-4"><h2 class="text-xl font-bold">Legal &amp; FAQ library</h2>
      <p class="text-sm text-gray-500">Your legal text and its FAQ stored ONCE per reward type (one banner each) for the account. Portfolio and admin accounts link to the one shared legal page (<a class="underline" href="/legal" target="_blank" rel="noopener">/legal</a>); every other account opens the text as a pop-up at the point of use. Edit here and every surface that carries the <code>{{terms}}</code> / <code>{{legal}}</code> merge field follows at render time — no redeploy, no page per campaign or reward.</p></div>
    ${Msg(st.msg)}
    ${(st.items || []).map(it => {
      const k = it.doc_key; const d = st.drafts[k] || {};
      return html`<div class="card p-4 mb-3">
        <div class="flex items-center justify-between mb-2">
          <div class="font-semibold">${TITLES[k] || k}</div>
          <span class="text-xs ${it.source === 'account' ? 'text-green-700' : 'text-gray-400'}">${it.source === 'account' ? 'your account default' : 'pre-filled sample'}</span>
        </div>
        <label class="text-xs text-gray-500 block">Title<input class="input w-full mb-2" value=${d.title || ''} onInput=${ev => setField(k, 'title', ev.target.value)} /></label>
        <div class="grid grid-cols-1 md:grid-cols-2 gap-2 mb-2">
          <label class="text-xs text-gray-500">Fee rule (in words — the exact fee number lives on each reward)<input class="input w-full" value=${d.fee_line || ''} onInput=${ev => setField(k, 'fee_line', ev.target.value)} /></label>
          <label class="text-xs text-gray-500">Short block<input class="input w-full" value=${d.short_block || ''} onInput=${ev => setField(k, 'short_block', ev.target.value)} /></label>
        </div>
        <label class="text-xs text-gray-500 block">Full terms
          <textarea rows="5" class="w-full border rounded p-2 text-sm mb-2" value=${d.full_terms || ''} onInput=${ev => setField(k, 'full_terms', ev.target.value)}></textarea></label>
        <label class="text-xs text-gray-500 block">Acknowledgement line (shown beside the tick-box at claim)
          <input class="input w-full mb-2" value=${d.acknowledgement || ''} onInput=${ev => setField(k, 'acknowledgement', ev.target.value)} /></label>
        <label class="flex items-center gap-2 text-xs text-gray-600 mb-2"><input type="checkbox" checked=${!!d.requires_acknowledgement}
          onChange=${ev => setField(k, 'requires_acknowledgement', ev.target.checked)} /> require the tick-box before claiming</label>
        <div class="border-t mt-3 pt-3">
          <div class="text-xs font-semibold text-gray-600 mb-1">FAQ — inside this same banner</div>
          ${(d.faqs || []).map((f, i) => html`<div class="grid grid-cols-1 md:grid-cols-2 gap-2 mb-1">
            <input class="input w-full" placeholder="Question" value=${f.question || ''} onInput=${ev => setFaq(k, i, 'question', ev.target.value)} />
            <div class="flex gap-1"><textarea rows="2" class="w-full border rounded p-1 text-sm" placeholder="Answer" value=${f.answer || ''} onInput=${ev => setFaq(k, i, 'answer', ev.target.value)}></textarea>
              <button type="button" class="btn btn-sm" title="Remove this question" onClick=${() => removeFaq(k, i)}>✕</button></div>
          </div>`)}
          <button type="button" class="btn btn-sm mb-2" onClick=${() => addFaq(k)}>+ Add question</button>
        </div>
        <button class="btn btn-primary btn-sm" disabled=${st.busy === k} onClick=${() => save(k)}>${st.busy === k ? 'Saving…' : 'Save banner'}</button>
      </div>`;
    })}
    ${(st.items || []).length === 0 ? html`<div class="text-sm text-gray-400">No legal documents yet.</div>` : null}
  </div>`;
};

/* ── SENDER IDENTITY ───────────────────────────────────────────────────────────────────────── */
const SenderIdentityView = () => {
  const st = viewState('sender-identity', { brand_name: '', brand_color: '', logo_absolute_url: '', has_logo: false, media: [], loaded: false, msg: null, busy: false, pick: '' });
  const load = async () => {
    try {
      const d = await API.get('/library/sender-identity');
      st.brand_name = d.brand_name || ''; st.brand_color = d.brand_color || '';
      st.logo_absolute_url = d.logo_absolute_url || ''; st.has_logo = !!d.has_logo;
      try { const m = await API.get('/library/media'); st.media = (m.items || []).filter(x => x.byte_size > 0); } catch (e) { st.media = []; }
      st.loaded = true;
    } catch (e) { st.msg = { kind: 'err', text: e.message }; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const save = async () => {
    st.busy = true; st.msg = null; renderApp();
    try {
      const d = await API.put('/library/sender-identity', { brand_name: st.brand_name, brand_color: st.brand_color });
      st.brand_name = d.brand_name || ''; st.brand_color = d.brand_color || '';
      st.msg = { kind: 'ok', text: 'Sender identity saved. Every email and certificate now carries this name.' };
    } catch (e) { st.msg = { kind: 'err', text: e.message }; }
    st.busy = false; renderApp();
  };
  const uploadLogo = async (file) => {
    if (!file) return;
    st.busy = true; st.msg = null; renderApp();
    try {
      const fd = new FormData(); fd.append('file', file, file.name);
      const r = await fetch(window.location.origin + '/api/v1/settings/branding/logo', {
        method: 'POST', headers: { 'Authorization': 'Bearer ' + API.token }, body: fd,
      });
      if (!r.ok) throw new Error(await errText(r));
      st.msg = { kind: 'ok', text: 'Logo saved.' };
      await load();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; }
    st.busy = false; renderApp();
  };
  const pickLogo = async () => {
    const it = (st.media || []).find(m => m.id === st.pick);
    if (!it) { st.msg = { kind: 'err', text: 'Pick an image from your media bank first.' }; renderApp(); return; }
    st.busy = true; st.msg = null; renderApp();
    try {
      const r = await fetch(window.location.origin + it.url);
      if (!r.ok) throw new Error('Could not read that media image');
      const blob = await r.blob();
      await uploadLogo(new File([blob], (it.name || 'logo') + '.png', { type: blob.type || 'image/png' }));
    } catch (e) { st.msg = { kind: 'err', text: e.message }; st.busy = false; renderApp(); }
  };
  const removeLogo = async () => {
    st.busy = true; st.msg = null; renderApp();
    try { await API.del('/settings/branding/logo'); st.msg = { kind: 'ok', text: 'Logo removed.' }; await load(); }
    catch (e) { st.msg = { kind: 'err', text: e.message }; }
    st.busy = false; renderApp();
  };
  return html`<div>
    <div class="mb-4"><h2 class="text-xl font-bold">Sender identity</h2>
      <p class="text-sm text-gray-500">The company name, colour and logo every email and certificate carries. This is the same email-branding the Settings screen edits — one identity, not two.</p></div>
    ${Msg(st.msg)}
    <div class="card p-4 mb-4">
      <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
        <label class="text-xs text-gray-500">Company name<input class="input w-full" placeholder="Your company" value=${st.brand_name}
          onInput=${ev => { st.brand_name = ev.target.value; renderApp(); }} /></label>
        <label class="text-xs text-gray-500">Colour (hex, optional)<input class="input w-full" placeholder="#4f46e5" value=${st.brand_color}
          onInput=${ev => { st.brand_color = ev.target.value; renderApp(); }} /></label>
      </div>
      <button class="btn btn-primary mt-3" disabled=${st.busy} onClick=${save}>${st.busy ? 'Saving…' : 'Save sender identity'}</button>
    </div>
    <div class="card p-4">
      <div class="text-sm font-semibold mb-2">Logo</div>
      ${st.has_logo && st.logo_absolute_url ? html`<div class="mb-3"><img src=${st.logo_absolute_url} alt=${st.brand_name || 'Your logo'} style="max-height:80px"/></div>` : html`<div class="text-xs text-gray-400 mb-3">No logo yet — the header carries the IncentiveSwift wordmark.</div>`}
      <div class="flex flex-wrap gap-3 items-end">
        <label class="text-xs text-gray-500">Upload a logo (PNG, JPEG, GIF or WebP, up to 2 MB)
          <input type="file" accept="image/png,image/jpeg,image/gif,image/webp" disabled=${st.busy}
            onChange=${ev => { uploadLogo(ev.target.files && ev.target.files[0]); ev.target.value = ''; }} /></label>
        <label class="text-xs text-gray-500">…or pick from your media bank
          <select class="border rounded px-2 py-1.5 text-sm" value=${st.pick} onChange=${ev => { st.pick = ev.target.value; renderApp(); }}>
            <option value="">Choose an image…</option>
            ${(st.media || []).map(m => html`<option value=${m.id}>${m.name} (${m.kind})</option>`)}
          </select></label>
        <button class="btn btn-sm" disabled=${st.busy || !st.pick} onClick=${pickLogo}>Use this image</button>
        ${st.has_logo ? html`<button class="text-xs text-red-500" onClick=${removeLogo}>Remove logo</button>` : null}
      </div>
    </div>
  </div>`;
};

register({
  nav: [
    { id: 'library-legal', label: 'Legal', icon: '⚖️', order: 90 },
    { id: 'library-media', label: 'Media', icon: '🖼️', order: 91 },
    { id: 'library-messages', label: 'Messages', icon: '💬', order: 92 },
    { id: 'library-questions', label: 'Questions', icon: '❓', order: 93 },
    { id: 'library-destinations', label: 'Destinations', icon: '🔗', order: 94 },
    { id: 'sender-identity', label: 'Sender identity', icon: '✉️', order: 95 },
  ],
  views: {
    'library-legal': LegalView,
    'library-media': MediaView,
    'library-messages': MessagesView,
    'library-questions': QuestionsView,
    'library-destinations': DestinationsView,
    'sender-identity': SenderIdentityView,
  },
});

Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  'library-legal': {
    title: 'Legal library',
    desc: 'Your legal text — campaign rules, privacy policy, reward terms and the acknowledgement line — is stored once for the whole account. Portfolio and admin accounts link to the one shared legal page; every other account opens the text as a pop-up at the point of use, so no page is ever created per campaign or reward.',
    actions: ['Fill in each document once', 'Save — every campaign and reward uses this text', 'Change it here and every non-overridden item updates'],
    guideHref: '/admin-guide.html#libraries',
  },
  'library-media': {
    title: 'Media library',
    desc: 'Reward art, logos and banners stored once on the account (the image is kept in Cloudflare R2 cloud storage, not on the server). Swap an image here and every reward, email and page that uses it shows the new one.',
    actions: ['Name the image and pick its kind', 'Upload the file', 'Swap image on an item to replace it everywhere', 'Copy link to get a signed address for one image'],
    guideHref: '/admin-guide.html#libraries',
  },
  'library-messages': {
    title: 'Message library',
    desc: 'Reward messages, email subjects and SMS wording saved once and picked instead of retyped.',
    actions: ['Save a message with its kind', 'Pick it in the reward editor or an email'],
    guideHref: '/admin-guide.html#libraries',
  },
  'library-questions': {
    title: 'Questions library',
    desc: 'Reusable quiz questions with their scoring — each answer carries its points and tags. Pick a question into any quiz from the quiz builder.',
    actions: ['Write the question and answers', 'Give each answer its points and tags', 'Pick it in the quiz builder'],
    guideHref: '/admin-guide.html#libraries',
  },
  'library-destinations': {
    title: 'Destination presets',
    desc: 'Named URLs (redirect, claim, review, booking) saved once on the account and picked wherever a link is needed.',
    actions: ['Save a name and its URL (https:// only)', 'Pick it where a link is asked for'],
    guideHref: '/admin-guide.html#libraries',
  },
  'sender-identity': {
    title: 'Sender identity',
    desc: 'The company name, colour and logo every email and certificate carries. Upload a logo or pick one from your media bank; the same identity appears on the Settings screen.',
    actions: ['Set the company name and colour', 'Upload a logo or pick one from the media bank', 'Save'],
    guideHref: '/admin-guide.html#libraries',
  },
});

export { QuestionsView, MediaView, MessagesView, DestinationsView, LegalView, SenderIdentityView };
