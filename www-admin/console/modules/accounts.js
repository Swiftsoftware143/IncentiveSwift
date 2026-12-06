/* IncentiveSwift admin console — module `accounts`.
 *
 * Screens owned here: tags, leads, contacts, reviews, calendar, call-logs, deals.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, html, renderApp, viewState, register } from '../core.js';

const Tags = () => {
  const st = viewState('tags', { list: [], showModal: false, editItem: null, search: '' });
  const load = async () => { try { const data = await API.get('/tags'); st.list = Array.isArray(data.tags||data) ? (data.tags||data) : []; renderApp(); } catch(e) { console.error(e); } };
  if (!st._loaded) { st._loaded = true; load(); }
  const show = (item) => { st.editItem = item || {}; st.formSeeded = false; st.showModal = true; renderApp(); };
  const hide = () => { st.showModal = false; renderApp(); };
  const save = async (data) => {
    try {
      if (st.editItem && st.editItem.id) {
        await API.put('/tags/' + st.editItem.id, data);
      } else {
        await API.post('/tags', data);
      }
      hide(); load();
    } catch(e) { alert('Error: ' + e.message); }
  };
  const remove = async (id) => { if(!confirm('Delete this tag?')) return; await API.del('/tags/' + id); load(); };
  const filtered = st.list.filter(t => !st.search || (t.name||'').toLowerCase().includes(st.search.toLowerCase()));
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Tags</h2><p class="text-sm text-gray-500">Organize campaigns and leads</p></div>
      <input class="border rounded px-3 py-1.5 text-sm w-48" placeholder="Search..." value=${st.search} onInput=${e => { st.search = e.target.value; renderApp(); }} />
    </div>
    <button class="bg-blue-600 text-white px-4 py-2 rounded text-sm mb-4" onClick=${() => show()}>+ New Tag</button>
    <div class="grid grid-cols-2 md:grid-cols-3 gap-3">
      ${filtered.map(tag => html`<div class="card p-3 flex items-center justify-between">
        <div class="flex items-center gap-2">
          ${tag.color ? html`<span class="w-3 h-3 rounded-full" style="background:${tag.color}"></span>` : null}
          <div><div class="font-medium text-sm">${tag.name}</div>${tag.group ? html`<div class="text-xs text-gray-400">${tag.group}</div>` : null}</div>
        </div>
        <div class="flex gap-1">
          <button class="text-blue-600 text-xs" onClick=${() => show(tag)}>Edit</button>
          <button class="text-red-600 text-xs" onClick=${() => remove(tag.id)}>Del</button>
        </div>
      </div>`)}
      ${!filtered.length ? html`<div class="col-span-3 text-center text-gray-400 py-8">No tags yet — press <b>+ New Tag</b> above to create your first one.</div>` : null}
    </div>
    ${st.showModal ? TagModal({ st, show, hide, save }) : null}
  </div>`;
};


const TagModal = ({ st, show, hide, save }) => {
  const item = st.editItem || {};
  // `viewState(name, defaults)` returns the SHARED state OBJECT (`S.views[name]`), never a
  // [state, setter] pair. The old `const [form, setForm] = viewState('tag_form', {...})` threw
  // `TypeError: viewState is not a function or its return value is not iterable` the moment
  // "+ Add Tag" was clicked — measured in real Chromium 2026-09-26 — so this modal had never once
  // rendered. Read the object directly and seed it from the tag being edited ON OPEN (`show()`
  // clears `formSeeded`), so typing survives the re-render on every keystroke and opening a second
  // tag can never show the previous one's values (kanban t_286aead1).
  const form = viewState('tag_form', { name: '', color: '#3B82F6', group: '' });
  if (!st.formSeeded) {
    form.name = item.name || '';
    form.color = item.color || '#3B82F6';
    form.group = item.group || '';
    st.formSeeded = true;
  }
  const submit = () => { save({ ...form }); };
  return html`<div class="fixed inset-0 bg-black bg-opacity-30 flex items-center justify-center z-50" onClick=${hide}>
    <div class="bg-white rounded-xl p-6 w-96 shadow-xl" onClick=${e => e.stopPropagation()}>
      <h3 class="font-bold mb-4">${item.id ? 'Edit' : 'Add'} Tag</h3>
      <div class="space-y-3">
        <div><label class="block text-xs font-medium mb-1">Name</label><input class="border rounded px-3 py-2 w-full text-sm" value=${form.name} onInput=${e => { form.name = e.target.value; renderApp(); }} /></div>
        <div><label class="block text-xs font-medium mb-1">Color</label><div class="flex gap-2"><input class="border rounded px-3 py-2 text-sm" type="color" value=${form.color} onInput=${e => { form.color = e.target.value; renderApp(); }} /><span class="text-sm text-gray-500 self-center">${form.color}</span></div></div>
        <div><label class="block text-xs font-medium mb-1">Group</label><input class="border rounded px-3 py-2 w-full text-sm" value=${form.group} onInput=${e => { form.group = e.target.value; renderApp(); }} /></div>
      </div>
      <div class="flex justify-end gap-2 mt-4">
        <button class="px-4 py-1.5 text-sm rounded border" onClick=${hide}>Cancel</button>
        <button class="px-4 py-1.5 text-sm rounded bg-blue-600 text-white" onClick=${submit}>Save</button>
      </div>
    </div>
  </div>`;
};

// ---- WORKSPACES (kanban B203) -----------------------------------------------------------------
// `src/workspaces/` serves list / create / rename / set-default / delete / switch, complete with a
// plan ceiling, portfolio protection and role gating — and until this screen existed the console
// called NONE of it. The defect this closes is the fleet's own rule: a backend route with no UI is
// a defect, not a feature. The session token carries `wsid` (create_jwt), so the active workspace
// is read from the token rather than guessed.

const LeadsView = () => {
  const st = viewState('leads', { list: [], search: '', campaignId: '', campaigns: [] });
  const load = async () => {
    try {
      // The campaign filter goes to the SERVER (a client-side filter on a 200-row newest-first
      // answer would hide a chosen campaign's older leads behind other campaigns' newer ones).
      const qs = st.campaignId ? '?campaign_id=' + encodeURIComponent(st.campaignId) : '';
      const data = await API.get('/leads' + qs);
      st.list = Array.isArray(data.leads || data) ? (data.leads || data) : [];
      renderApp();
    } catch (e) { console.error(e); }
  };
  const loadCampaigns = async () => {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = (d && (d.campaigns || d)) || [];
      renderApp();
    } catch (e) { console.error(e); }
  };
  if (!st._loaded) { st._loaded = true; load(); loadCampaigns(); }
  const q = st.search.toLowerCase();
  const filtered = st.list.filter(l => !q || [l.email, l.first_name, l.last_name, l.campaign, l.outcome, (l.tags || []).join(' ')].some(v => String(v || '').toLowerCase().includes(q)));
  const crmBadge = l => {
    const s = (l.crm_status || '').toLowerCase();
    const synced = s === 'synced' || s === 'sent' || s === 'ok' || !!l.crm_synced_at;
    if (synced) return html`<span class="text-xs px-2 py-0.5 rounded bg-green-100 text-green-700">In CoreSwift</span>`;
    if (s === 'failed' || s === 'error') return html`<span class="text-xs px-2 py-0.5 rounded bg-red-100 text-red-700">Failed</span>`;
    return html`<span class="text-xs text-gray-400">—</span>`;
  };
  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div><h2 class="text-xl font-bold">Leads</h2><p class="text-sm text-gray-500">Everyone your campaigns captured — filter by campaign, or search any field</p></div>
      <div class="flex items-center gap-2">
        <select class="border rounded px-3 py-1.5 text-sm" value=${st.campaignId} onChange=${e => { st.campaignId = e.target.value; load(); }}>
          <option value="">All campaigns</option>
          ${(st.campaigns || []).map(c => html`<option value=${c.id}>${c.name}</option>`)}
        </select>
        <input class="border rounded px-3 py-1.5 text-sm w-48" placeholder="Search..." value=${st.search} onInput=${e => { st.search = e.target.value; renderApp(); }} />
      </div>
    </div>
    <div class="card overflow-hidden">
      <table class="table w-full">
        <thead><tr><th>Name</th><th>Email</th><th>Phone</th><th>Campaign</th><th>Score</th><th>Tags</th><th>CRM</th><th>Date</th></tr></thead>
        <tbody>
          ${filtered.map(l => html`<tr>
            <td class="font-medium text-sm">${[l.first_name,l.last_name].filter(Boolean).join(' ') || '—'}</td>
            <td class="text-sm">${l.email||'—'}</td>
            <td class="text-sm">${l.phone||'—'}</td>
            <td class="text-sm">${l.campaign||'—'}</td>
            <td class="text-sm">${l.score != null ? html`<span>${l.score}</span>${l.outcome ? html` <span class="text-gray-500">· ${l.outcome}</span>` : null}` : '—'}</td>
            <td class="text-sm">${(l.tags && l.tags.length) ? l.tags.map(t => html`<span class="text-xs px-1.5 py-0.5 rounded bg-gray-100 text-gray-600 mr-1">${t}</span>`) : '—'}</td>
            <td>${crmBadge(l)}</td>
            <td class="text-sm text-gray-500">${l.created_at ? new Date(l.created_at).toLocaleDateString() : '—'}</td>
          </tr>`)}
        </tbody>
      </table>
      ${!filtered.length ? html`<div class="text-center text-gray-400 py-8">No leads yet${st.campaignId ? ' for this campaign' : ''}. Share a campaign link and leads show up here.</div>` : null}
    </div>
  </div>`;
};

// ---- CONTACTS ----
// Contacts are per-account (kanban t_369cb159, deployed 2026-10-04): GET /contacts returns only the
// people LINKED to the calling account (contact_tenants), and the CSV import LINKS every row it
// writes to the importer, so an import shows up here immediately. The identity row itself is shared
// — public.contacts is still one row per person, deduped by email then phone — so a person captured
// by two businesses is one contact with two links, and each business sees them.

const ContactsView = () => {
  const st = viewState('contacts', { list: [], search: '', impOpen: false, impText: '', impBusy: false, impMsg: '', loaded: false, det: null });
  const load = async () => {
    try { const d = await API.get('/contacts?limit=100'); st.list = (d && d.contacts) || (Array.isArray(d) ? d : []); }
    catch (e) { console.error(e); st.list = []; }
    st.loaded = true; renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }
  const q = st.search.toLowerCase();
  const filtered = st.list.filter(c => !q || [c.first_name, c.last_name, c.email, c.phone, c.business_name].some(v => String(v || '').toLowerCase().includes(q)));
  const runImport = async () => {
    if (!st.impText.trim()) { st.impMsg = 'Paste CSV rows or choose a .csv file first.'; renderApp(); return; }
    st.impBusy = true; st.impMsg = ''; renderApp();
    try {
      const r = await API.post('/analytics/import', { type: 'contacts', csv: st.impText });
      st.impMsg = 'Imported ' + (r.rows || 0) + ' row(s): ' + (r.created || 0) + ' new, ' + (r.updated || 0) + ' updated' + (r.skipped ? ', ' + r.skipped + ' skipped' : '') + '.';
      st.impText = ''; st.impOpen = false;
      st.impBusy = false; await load(); return;
    } catch (e) { st.impMsg = 'Import failed: ' + e.message; }
    st.impBusy = false; renderApp();
  };
  // Contact tags (migration zz_is21): the Tags screen has always listed "Apply a tag to contacts" as
  // an action and the Loyalty tier editor promises the reward tag is what the member is tagged with.
  // Both land here: a chip per tag, "+ Tag" to apply one (a new name is created in this account's own
  // tag library), and a click on the chip takes it off. The server answers with the contact's tags as
  // they now stand, so the row renders the truth instead of assuming the POST worked.
  const assignTag = async (c) => {
    const name = prompt('Tag this contact with which tag? A new name is added to your tag library.');
    if (!name || !name.trim()) return;
    try {
      const r = await API.post('/contacts/' + c.id + '/tags', { name: name.trim() });
      if (r && r.tags) c.tags = r.tags;
      renderApp();
    } catch (e) { alert('Could not tag that contact: ' + e.message); }
  };
  const removeTag = async (c, t) => {
    try {
      const r = await API.del('/contacts/' + c.id + '/tags/' + t.id);
      c.tags = (r && r.tags) || (c.tags || []).filter(x => x.id !== t.id);
      renderApp();
    } catch (e) { alert('Could not remove that tag: ' + e.message); }
  };
  // Contact history (2026-10-22). `GET /api/v1/contacts/:id` has always answered the person's whole
  // record — every entry they made, each with the question/answer pairs behind it — but NO screen
  // called it: the roster showed a row and nothing else, so an operator could see someone had entered
  // three times and could never see WHAT they answered or which campaign it came from. `History` opens
  // that record by the roster's own contact id; the handler's account scope is what keeps a contact
  // shared with another business from showing that business's entries.
  const openDetails = async (c) => {
    st.det = { id: c.id, contact: c, data: null, err: '', busy: true }; renderApp();
    try {
      const d = await API.get('/contacts/' + encodeURIComponent(c.id));
      st.det = { id: c.id, contact: c, data: d, err: '', busy: false };
    } catch (e) {
      st.det = { id: c.id, contact: c, data: null, err: (e && e.message) || 'Could not load this contact', busy: false };
    }
    renderApp();
  };
  // A form answer is JSONB, so it can be a string, a number, or a whole object. Render the scalar
  // as-is and the object as JSON rather than "[object Object]".
  const answerText = (v) => {
    if (v === null || v === undefined) return '—';
    if (typeof v === 'string') {
      // `value` from this API is the answer's JSON TEXT, so a string answer arrives as "Blue" with
      // the quotes still on it. Decode that so the operator reads the answer, not its encoding.
      const t = v.trim();
      if (t.length > 1 && t[0] === '"' && t[t.length - 1] === '"') {
        try { return JSON.parse(t); } catch (e) { return t.slice(1, -1); }
      }
      return v;
    }
    if (typeof v === 'number' || typeof v === 'boolean') return String(v);
    try { return JSON.stringify(v); } catch (e) { return String(v); }
  };
  // All THREE analytics reports this API serves are reachable from here (campaigns, contacts,
  // entries). It used to hard-code `type=contacts` with the download name 'contacts.csv', so the
  // other two had a route and no UI at all -- an operator had to hand-build the URL.
  const exportCsv = async (type) => {
    const wanted = type || 'contacts';
    try {
      const r = await fetch(window.location.origin + '/api/v1/analytics/export?type=' + encodeURIComponent(wanted), { headers: { 'Authorization': ['Bearer', API.token].join(' ') } });
      // A refused export used to say only "Export failed: HTTP 400" -- a status code with no reason.
      // The server's own sentence (e.g. "export type 'contact' is not supported -- use 'campaigns',
      // 'contacts' or 'entries'") is what tells the operator what to fix, so read the body first and
      // fall back to the bare status only when the body has nothing to say.
      if (!r.ok) {
        let why = 'HTTP ' + r.status;
        try { const d = await r.json(); why = (d && (d.error || d.message)) || why; } catch (e) {}
        throw new Error(why);
      }
      const b = await r.blob();
      // The server names the file (Content-Disposition). Fall back to the type so a report is
      // never saved under another report's name.
      let name = wanted + '.csv';
      const cd = r.headers.get('content-disposition') || '';
      const m = /filename="([^"]+)"/.exec(cd);
      if (m) name = m[1];
      const a = document.createElement('a'); a.href = URL.createObjectURL(b); a.download = name;
      document.body.appendChild(a); a.click(); a.remove(); URL.revokeObjectURL(a.href);
    } catch (e) { alert('Export failed: ' + e.message); }
  };
  const pickFile = (e) => {
    const f = e.target.files && e.target.files[0];
    if (!f) return;
    const rd = new FileReader();
    rd.onload = () => { st.impText = String(rd.result || ''); renderApp(); };
    rd.readAsText(f);
  };
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Contacts</h2><p class="text-sm text-gray-500">Everyone your business has captured or imported. One row per person — the same person can belong to more than one business.</p></div>
      <div class="flex items-center gap-2">
        <input class="border rounded px-3 py-1.5 text-sm w-44" placeholder="Search..." value=${st.search} onInput=${e => { st.search = e.target.value; renderApp(); }} />
        <span class="text-xs text-gray-500">Export:</span>
        <button class="border rounded px-3 py-1.5 text-sm" onClick=${() => exportCsv('contacts')} title="Every contact your business has captured or imported">Contacts CSV</button>
        <button class="border rounded px-3 py-1.5 text-sm" onClick=${() => exportCsv('campaigns')} title="One row per campaign: its status, entries and performance">Campaigns CSV</button>
        <button class="border rounded px-3 py-1.5 text-sm" onClick=${() => exportCsv('entries')} title="Every participation record, so the ledger can be reconciled">Entries CSV</button>
        <button class="bg-blue-600 text-white rounded px-4 py-1.5 text-sm" onClick=${() => { st.impOpen = true; st.impMsg = ''; renderApp(); }}>Import CSV</button>
      </div>
    </div>
    ${st.impMsg ? html`<div class="mb-3 text-sm text-gray-700 bg-gray-50 border rounded px-3 py-2">${st.impMsg}</div>` : null}
    ${st.det ? html`<div class="card mb-4" data-contact-details=${st.det.id}>
      <div class="flex items-start justify-between gap-3 flex-wrap mb-3">
        <div>
          <h3 class="font-bold text-lg">${[st.det.contact.first_name, st.det.contact.last_name].filter(Boolean).join(' ') || st.det.contact.email || 'Contact'} — history</h3>
          <p class="text-sm text-gray-500">${[st.det.contact.email, st.det.contact.phone, st.det.contact.business_name].filter(Boolean).join(' · ') || 'No contact details on file'}</p>
        </div>
        <button class="border rounded px-3 py-1 text-sm" onClick=${() => { st.det = null; renderApp(); }}>Close</button>
      </div>
      ${st.det.busy ? html`<p class="text-sm text-gray-400">Loading this contact's history…</p>`
        : st.det.err ? html`<p class="text-sm" style="color:#b91c1c">${st.det.err}</p>`
        : (() => {
            const es = (st.det.data && st.det.data.entries) || [];
            const delivered = es.filter(x => x.entry && x.entry.delivered).length;
            return html`<div>
              <div class="flex gap-3 flex-wrap mb-4">
                <div class="stat-card" style="min-width:130px"><div class="stat-value">${es.length}</div><div class="stat-label">${es.length === 1 ? 'Entry' : 'Entries'}</div></div>
                <div class="stat-card" style="min-width:130px"><div class="stat-value">${delivered}</div><div class="stat-label">Delivered to you</div></div>
                <div class="stat-card" style="min-width:130px"><div class="stat-value">${es.length && es[0].entry && es[0].entry.created_at ? new Date(es[0].entry.created_at).toLocaleDateString() : '—'}</div><div class="stat-label">Most recent</div></div>
              </div>
              ${es.length ? es.map(x => html`<div class="border rounded p-3 mb-2">
                <div class="flex items-center justify-between gap-2 flex-wrap mb-2">
                  <span class="text-sm font-medium">${x.entry && x.entry.created_at ? new Date(x.entry.created_at).toLocaleString() : 'Entry'}</span>
                  <span class="text-xs text-gray-500">${x.entry && x.entry.outcome ? 'Outcome: ' + x.entry.outcome : (x.entry && x.entry.score != null ? 'Score: ' + x.entry.score : '')}${x.entry && x.entry.delivered ? ' · delivered' : ' · not delivered yet'}</span>
                </div>
                ${(x.questions_and_answers || []).length ? html`<ul class="text-sm" style="list-style:none;padding:0;margin:0">
                  ${(x.questions_and_answers || []).map(q => html`<li class="py-1"><span class="text-gray-500">${q.question_text || q.question_key || 'Question'}:</span> ${answerText(q.raw_value !== null && q.raw_value !== undefined ? q.raw_value : q.value)}</li>`)}
                </ul>` : html`<p class="text-sm text-gray-400">No form answers recorded for this entry.</p>`}
              </div>`) : html`<p class="text-sm text-gray-400">This person has no entries yet — the contact was imported or created by hand.</p>`}
            </div>`;
          })()}
    </div>` : null}
    <div class="card overflow-hidden">
      <table class="table w-full">
        <thead><tr><th>Name</th><th>Email</th><th>Phone</th><th>Business</th><th>Tags</th><th>Entries</th><th>Last seen</th><th>History</th></tr></thead>
        <tbody>
          ${filtered.map(c => html`<tr>
            <td class="font-medium text-sm">${[c.first_name, c.last_name].filter(Boolean).join(' ') || '—'}</td>
            <td class="text-sm">${c.email || '—'}</td>
            <td class="text-sm">${c.phone || '—'}</td>
            <td class="text-sm">${c.business_name || '—'}</td>
            <td class="text-sm">${(c.tags && c.tags.length) ? c.tags.map(t => html`<span class="badge" style=${'background:' + (t.color || '#6366f1') + '22;color:' + (t.color || '#6366f1') + ';cursor:pointer'} title=${(t.source === 'loyalty' ? 'Applied by a loyalty reward' : 'Applied by an operator') + ' — click to remove'} onClick=${() => removeTag(c, t)}>${t.name} ✕</span>`) : html`<span class="text-gray-400">—</span>`}<button class="text-xs text-blue-600 ml-1" onClick=${() => assignTag(c)}>+ Tag</button></td>
            <td class="text-sm">${c.total_entries == null ? '—' : c.total_entries}</td>
            <td class="text-sm text-gray-500">${c.last_seen_at ? new Date(c.last_seen_at).toLocaleDateString() : '—'}</td>
            <td class="text-sm"><button class="text-xs text-blue-600" data-contact-history=${c.id} onClick=${() => openDetails(c)}>History</button></td>
          </tr>`)}
        </tbody>
      </table>
      ${!filtered.length ? html`<div class="text-center text-gray-400 py-8">${st.loaded ? 'No contacts yet' : 'Loading...'}</div>` : null}
    </div>
    ${st.impOpen ? html`<div class="fixed inset-0 bg-black bg-opacity-30 flex items-center justify-center z-50" onClick=${() => { st.impOpen = false; renderApp(); }}>
      <div class="bg-white rounded-xl p-6 shadow-xl" style="width:640px;max-width:92vw" onClick=${e => e.stopPropagation()}>
        <h3 class="font-bold mb-1">Import contacts from CSV</h3>
        <p class="text-xs text-gray-500 mb-3">A header row is required. Recognised columns: First Name, Last Name, Email, Phone. A contact is matched by email (then phone), so re-importing updates instead of duplicating.</p>
        <input type="file" accept=".csv,text/csv" onChange=${pickFile} class="text-sm mb-2" />
        <textarea class="border rounded w-full text-sm font-mono p-2" style="height:180px" placeholder="First Name,Last Name,Email" value=${st.impText} onInput=${e => { st.impText = e.target.value; }}></textarea>
        <div class="flex justify-end gap-2 mt-3">
          <button class="px-4 py-1.5 text-sm rounded border" onClick=${() => { st.impOpen = false; renderApp(); }}>Cancel</button>
          <button class="px-4 py-1.5 text-sm rounded bg-blue-600 text-white disabled:opacity-50" disabled=${st.impBusy} onClick=${runImport}>${st.impBusy ? 'Importing...' : 'Import'}</button>
        </div>
      </div>
    </div>` : null}
  </div>`;
};

// ---- ANALYTICS ----
// The app has served four analytics routes since it shipped — `GET /api/v1/analytics/overview`,
// `/contacts`, `/campaigns`, `/loyalty` (src/handlers/analytics_handler.rs, every query bound to the
// caller's own account_id) — and NO screen in either console ever called one of them: the only
// /analytics/* use anywhere in the served pages was Contacts' import/export pair. So this view reads
// them. Every number names a real answer from one of the four routes; a route that does not answer
// renders '—', never a fabricated 0, and a total outage says so instead of painting an empty account.

const Reviews = () => {
  const st = viewState('reviews', { list: [], avg: 0, count: 0, showModal: false, form: { rating:5, title:'', body:'', reviewer_name:'' } });
  const load = async () => { try { const d = await API.get('/reviews'); st.list = Array.isArray(d.reviews) ? d.reviews : []; st.avg = d.average_rating||0; st.count = d.count||0; renderApp(); } catch(e){ console.error(e); } };
  if (!st._loaded) { st._loaded = true; load(); }
  const openNew = () => { st.form = { rating:5, title:'', body:'', reviewer_name:'' }; st.showModal = true; renderApp(); };
  const create = async () => { try { await API.post('/reviews', st.form); st.showModal=false; load(); } catch(e){ alert('Error: '+e.message); } };
  const moderate = async (id, status) => { try { await API.put('/reviews/'+id, { status }); load(); } catch(e){ alert(e.message); } };
  const remove = async (id) => { if(!confirm('Delete this review?')) return; await API.del('/reviews/'+id); load(); };
  const stars = (n) => '★'.repeat(n) + '☆'.repeat(5-n);
  const badge = (s) => s==='approved' ? 'badge badge-green' : s==='pending' ? 'badge badge-yellow' : 'badge badge-red';
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Reviews & Ratings</h2><p class="text-sm text-gray-500">Customer reviews</p></div>
      <button class="btn btn-sm" onClick=${openNew}>+ New Review</button>
    </div>
    <div class="grid grid-cols-3 gap-4 mb-4">
      <div class="stat-card"><div class="stat-value">${st.count}</div><div class="stat-label">Total Reviews</div></div>
      <div class="stat-card"><div class="stat-value">${Number(st.avg).toFixed(1)}</div><div class="stat-label">Average Rating</div></div>
      <div class="stat-card"><div class="stat-value">${st.list.filter(r => r.status==='pending').length}</div><div class="stat-label">Pending Approval</div></div>
    </div>
    <div class="card overflow-hidden">
      <table class="table"><thead><tr><th>Rating</th><th>Reviewer</th><th>Title</th><th>Status</th><th>Date</th><th></th></tr></thead>
        <tbody>${st.list.map(r => html`<tr>
          <td class="text-yellow-500">${stars(r.rating)}</td>
          <td class="text-sm">${r.reviewer_name||'—'}</td>
          <td class="text-sm font-medium">${r.title||'—'}</td>
          <td><span class=${badge(r.status)}>${r.status}</span></td>
          <td class="text-sm text-gray-500">${new Date(r.created_at).toLocaleDateString()}</td>
          <td class="text-right">
            ${r.status==='pending' ? html`<button class="text-green-600 text-sm mr-2" onClick=${() => moderate(r.id,'approved')}>Approve</button><button class="text-red-600 text-sm mr-2" onClick=${() => moderate(r.id,'rejected')}>Reject</button>` : null}
            <button class="text-red-600 text-sm" onClick=${() => remove(r.id)}>Delete</button>
          </td>
        </tr>`)}
        ${!st.list.length ? html`<tr><td colspan="6" class="text-center text-gray-400 py-8">No reviews yet — a review appears here once a customer leaves one after their visit.</td></tr>` : null}
        </tbody></table>
    </div>
    ${st.showModal ? html`<div class="fixed inset-0 bg-black bg-opacity-30 flex items-center justify-center z-50" onClick=${() => { st.showModal=false; renderApp(); }}>
      <div class="bg-white rounded-xl p-6 w-[480px] shadow-xl" onClick=${e => e.stopPropagation()}>
        <h3 class="font-bold mb-4">New Review</h3>
        <div class="space-y-3">
          <div><label class="block text-xs font-medium mb-1">Rating</label><select class="border rounded px-3 py-2 w-full text-sm" value=${st.form.rating} onInput=${e => { st.form.rating=Number(e.target.value); renderApp(); }}>${[1,2,3,4,5].map(n => html`<option value=${n}>${'★'.repeat(n)}${'☆'.repeat(5-n)}</option>`)}</select></div>
          <div><label class="block text-xs font-medium mb-1">Reviewer Name</label><input class="border rounded px-3 py-2 w-full text-sm" value=${st.form.reviewer_name} onInput=${e => { st.form.reviewer_name=e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Title</label><input class="border rounded px-3 py-2 w-full text-sm" value=${st.form.title} onInput=${e => { st.form.title=e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Body</label><textarea class="border rounded px-3 py-2 w-full text-sm" rows="3" value=${st.form.body} onInput=${e => { st.form.body=e.target.value; renderApp(); }}></textarea></div>
        </div>
        <div class="flex justify-end gap-2 mt-4">
          <button class="px-4 py-1.5 text-sm rounded border" onClick=${() => { st.showModal=false; renderApp(); }}>Cancel</button>
          <button class="px-4 py-1.5 text-sm rounded bg-blue-600 text-white" onClick=${create}>Save</button>
        </div>
      </div>
    </div>` : null}
  </div>`;
};

// ---- CALENDAR EVENTS ----

const CalendarEvents = () => {
  const st = viewState('calendar', { list: [], showModal: false, form: { title:'', description:'', starts_at:'', event_type:'event', all_day:false } });
  const load = async () => { try { const d = await API.get('/calendar-events'); st.list = Array.isArray(d.events) ? d.events : []; renderApp(); } catch(e){ console.error(e); } };
  if (!st._loaded) { st._loaded = true; load(); }
  const openNew = () => { st.form = { title:'', description:'', starts_at:'', event_type:'event', all_day:false }; st.showModal = true; renderApp(); };
  const create = async () => { if(!st.form.title||!st.form.starts_at) return alert('Title and start time required'); try { await API.post('/calendar-events', { ...st.form, starts_at: new Date(st.form.starts_at).toISOString() }); st.showModal=false; load(); } catch(e){ alert('Error: '+e.message); } };
  const setStatus = async (id, status) => { try { await API.put('/calendar-events/'+id, { status }); load(); } catch(e){ alert(e.message); } };
  const remove = async (id) => { if(!confirm('Delete this event?')) return; await API.del('/calendar-events/'+id); load(); };
  const fmt = (d) => d ? new Date(d).toLocaleString() : '—';
  const icon = (t) => ({event:'📅', reminder:'⏰', appointment:'📌'}[t] || '📅');
  const badge = (s) => s==='confirmed'?'badge badge-green':s==='cancelled'?'badge badge-red':s==='completed'?'badge badge-blue':'badge badge-yellow';
  const sorted = [...st.list].sort((a,b) => new Date(a.starts_at) - new Date(b.starts_at));
  const upcoming = sorted.filter(e => e.status!=='cancelled' && e.status!=='completed' && new Date(e.starts_at) >= new Date());
  const past = sorted.filter(e => e.status==='completed' || new Date(e.starts_at) < new Date());
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Calendar</h2><p class="text-sm text-gray-500">Schedule and track events</p></div>
      <button class="btn btn-sm" onClick=${openNew}>+ New Event</button>
    </div>
    <div class="grid grid-cols-3 gap-4 mb-4">
      <div class="stat-card"><div class="stat-value">${upcoming.length}</div><div class="stat-label">Upcoming</div></div>
      <div class="stat-card"><div class="stat-value">${past.length}</div><div class="stat-label">Past / Completed</div></div>
      <div class="stat-card"><div class="stat-value">${st.list.filter(e=>e.status==='confirmed').length}</div><div class="stat-label">Confirmed</div></div>
    </div>
    <div class="card overflow-hidden">
      <table class="table"><thead><tr><th></th><th>Title</th><th>Type</th><th>Starts</th><th>Status</th><th></th></tr></thead>
        <tbody>${sorted.map(e => html`<tr class="${new Date(e.starts_at) < new Date() && e.status!=='completed' ? 'opacity-50' : ''}">
          <td>${icon(e.event_type)}</td>
          <td class="text-sm font-medium">${e.title}</td>
          <td class="text-sm capitalize text-gray-500">${e.event_type}</td>
          <td class="text-sm text-gray-500">${fmt(e.starts_at)}</td>
          <td><span class=${badge(e.status)}>${e.status}</span></td>
          <td class="text-right">
            ${e.status==='scheduled' ? html`<button class="text-green-600 text-sm mr-2" onClick=${() => setStatus(e.id,'confirmed')}>Confirm</button>` : null}
            ${e.status!=='completed' ? html`<button class="text-blue-600 text-sm mr-2" onClick=${() => setStatus(e.id,'completed')}>Complete</button>` : null}
            ${e.status!=='cancelled' ? html`<button class="text-red-600 text-sm mr-2" onClick=${() => setStatus(e.id,'cancelled')}>Cancel</button>` : null}
            <button class="text-red-600 text-sm" onClick=${() => remove(e.id)}>Delete</button>
          </td>
        </tr>`)}
        ${!sorted.length ? html`<tr><td colspan="6" class="text-center text-gray-400 py-8">No events yet — press <b>+ New Event</b> above to schedule your first one.</td></tr>` : null}
        </tbody></table>
    </div>
    ${st.showModal ? html`<div class="fixed inset-0 bg-black bg-opacity-30 flex items-center justify-center z-50" onClick=${() => { st.showModal=false; renderApp(); }}>
      <div class="bg-white rounded-xl p-6 w-[480px] shadow-xl" onClick=${e => e.stopPropagation()}>
        <h3 class="font-bold mb-4">New Event</h3>
        <div class="space-y-3">
          <div><label class="block text-xs font-medium mb-1">Title *</label><input class="border rounded px-3 py-2 w-full text-sm" value=${st.form.title} onInput=${e => { st.form.title=e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Description</label><textarea class="border rounded px-3 py-2 w-full text-sm" rows="2" value=${st.form.description} onInput=${e => { st.form.description=e.target.value; renderApp(); }}></textarea></div>
          <div class="grid grid-cols-2 gap-3">
            <div><label class="block text-xs font-medium mb-1">Type</label><select class="border rounded px-3 py-2 w-full text-sm" value=${st.form.event_type} onInput=${e => { st.form.event_type=e.target.value; renderApp(); }}>${['event','reminder','appointment'].map(x => html`<option>${x}</option>`)}</select></div>
            <div><label class="block text-xs font-medium mb-1">Starts *</label><input type="datetime-local" class="border rounded px-3 py-2 w-full text-sm" value=${st.form.starts_at} onInput=${e => { st.form.starts_at=e.target.value; renderApp(); }} /></div>
          </div>
        </div>
        <div class="flex justify-end gap-2 mt-4">
          <button class="px-4 py-1.5 text-sm rounded border" onClick=${() => { st.showModal=false; renderApp(); }}>Cancel</button>
          <button class="px-4 py-1.5 text-sm rounded bg-blue-600 text-white" onClick=${create}>Save</button>
        </div>
      </div>
    </div>` : null}
  </div>`;
};



const CallLogs = () => {
  const st = viewState('calls', { list: [], loaded: false, err: '', msg: '', form: null,
                                  direction: 'outbound', caller: '', callee: '', outcome: '', notes: '', duration: '' });
  const load = async () => {
    st.err = '';
    try { const d = await API.get('/call-logs'); st.list = (d && d.calls) || []; st.loaded = true; }
    catch (e) { st.err = e.message; }
    renderApp();
  };
  if (!st._loaded) { st._loaded = true; load(); }
  const open = () => { st.form = 'new'; st.direction='outbound'; st.caller=''; st.callee=''; st.outcome=''; st.notes=''; st.duration=''; st.msg=''; renderApp(); };
  const save = async () => {
    try {
      await API.post('/call-logs', { direction: st.direction, caller: st.caller, callee: st.callee,
        outcome: st.outcome, notes: st.notes, duration_secs: st.duration === '' ? null : Number(st.duration) });
      st.form = null; st.msg = 'Call logged.'; await load();
    } catch (e) { st.msg = e.message; renderApp(); }
  };
  const remove = async (c) => {
    if (!confirm('Delete this call log?')) return;
    try { await API.del('/call-logs/' + c.id); st.msg = 'Call log deleted.'; await load(); }
    catch (e) { st.msg = e.message; renderApp(); }
  };
  // The API sends `called_at` as RFC3339 UTC (`…Z`). Slicing it printed UTC on an operator's
  // screen — a call logged at 17:03 EST read "22:03" — so this converts to the reader's own clock
  // (the same `new Date(...).toLocaleString()` idiom the rest of this console uses). A value the
  // platform cannot parse is shown verbatim rather than as "Invalid Date".
  const fmt = (v) => { if (!v) return '—'; const d = new Date(v); return isNaN(d.getTime()) ? String(v) : d.toLocaleString(); };
  return html`<div class="p-6">
    <div class="flex items-center justify-between mb-4">
      <div><h1 class="text-2xl font-bold">Call Logs</h1>
        <p class="text-sm text-gray-500 mt-1">Every call your team logs, newest first. Each entry records which way the call went, how it ended and who it was with.</p></div>
      <button onClick=${open} class="px-4 py-2 bg-blue-600 text-white rounded text-sm">+ Log a call</button>
    </div>
    ${st.err ? html`<div class="mb-3 p-3 bg-red-50 text-red-700 rounded text-sm">${st.err}</div>` : ''}
    ${st.msg ? html`<div class="mb-3 p-3 bg-green-50 text-green-800 rounded text-sm">${st.msg}</div>` : ''}
    ${st.form ? html`<div class="mb-6 p-4 bg-white border rounded">
      <div class="font-semibold mb-3">Log a call</div>
      <div class="grid grid-cols-2 gap-3 mb-3">
        <label class="text-xs text-gray-600">Direction
          <select class="border rounded px-3 py-2 w-full text-sm" onChange=${e => { st.direction = e.target.value; }}>
            <option value="outbound" selected=${st.direction==='outbound'}>Outbound (we called them)</option>
            <option value="inbound" selected=${st.direction==='inbound'}>Inbound (they called us)</option>
          </select></label>
        <label class="text-xs text-gray-600">Outcome
          <input class="border rounded px-3 py-2 w-full text-sm" value=${st.outcome} placeholder="e.g. Booked, No answer"
                 onInput=${e => { st.outcome = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">Caller
          <input class="border rounded px-3 py-2 w-full text-sm" value=${st.caller} onInput=${e => { st.caller = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">Callee
          <input class="border rounded px-3 py-2 w-full text-sm" value=${st.callee} onInput=${e => { st.callee = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">Duration (seconds)
          <input type="number" class="border rounded px-3 py-2 w-full text-sm" value=${st.duration} onInput=${e => { st.duration = e.target.value; }} /></label>
      </div>
      <label class="text-xs text-gray-600 block mb-3">Notes
        <textarea rows="3" class="border rounded px-3 py-2 w-full text-sm" value=${st.notes} onInput=${e => { st.notes = e.target.value; }}></textarea></label>
      <div class="flex gap-2">
        <button onClick=${save} class="px-4 py-2 bg-blue-600 text-white rounded text-sm">Save</button>
        <button onClick=${() => { st.form=null; renderApp(); }} class="px-4 py-2 bg-gray-200 rounded text-sm">Cancel</button>
      </div></div>` : ''}
    ${!st.loaded ? html`<div class="text-sm text-gray-500">Loading…</div>` :
      (st.list.length === 0 ? html`<div class="p-6 bg-gray-50 rounded text-sm text-gray-600">
        No calls logged yet. Use <b>+ Log a call</b> — a log needs at least a caller or a callee, since otherwise there is no number to ring back.</div>` :
      html`<table class="w-full text-sm bg-white border rounded">
        <thead><tr class="text-left text-gray-500 border-b"><th class="p-3">When</th><th class="p-3">Direction</th>
          <th class="p-3">With</th><th class="p-3">Outcome</th><th class="p-3">Mins</th><th class="p-3">Notes</th><th class="p-3"></th></tr></thead>
        <tbody>${st.list.map(c => html`<tr class="border-b">
          <td class="p-3 text-gray-600">${fmt(c.called_at)}</td>
          <td class="p-3">${c.direction === 'inbound' ? '⬅ Inbound' : '➡ Outbound'}</td>
          <td class="p-3">${c.caller || '—'} → ${c.callee || '—'}</td>
          <td class="p-3">${c.outcome || '—'}</td>
          <td class="p-3">${c.duration_secs ? Math.round(c.duration_secs/60) : '—'}</td>
          <td class="p-3 text-gray-500">${(c.notes || '').slice(0,60)}</td>
          <td class="p-3 text-right"><button onClick=${() => remove(c)} class="text-red-600">Delete</button></td>
        </tr>`)}</tbody></table>`)}
  </div>`;
};

// ---- DEALS (in David's spec; business_loyalty_deals was a complete table with zero code references) ----

const Deals = () => {
  const st = viewState('deals', { list: [], programs: [], loaded: false, err: '', msg: '', form: null,
                                  business: '', program: '', type: 'discount', value: '', points: '', until: '', limit: '' });
  const load = async () => {
    st.err = '';
    try {
      const d = await API.get('/deals'); st.list = (d && d.deals) || [];
      if (!st.programs.length) {
        try { const pd = await API.get('/loyalty/programs'); st.programs = Array.isArray(pd) ? pd : (pd.programs || []); } catch (e) {}
      }
      st.loaded = true;
    } catch (e) { st.err = e.message; }
    renderApp();
  };
  if (!st._loaded) { st._loaded = true; load(); }
  const open = () => { st.form='new'; st.business=''; st.program = (st.programs[0] && st.programs[0].id) || ''; st.type='discount'; st.value=''; st.points=''; st.until=''; st.limit=''; st.msg=''; renderApp(); };
  const save = async () => {
    try {
      await API.post('/deals', { business_name: st.business, program_id: st.program, deal_type: st.type,
        deal_value: st.value || null, points_required: st.points === '' ? null : Number(st.points),
        valid_until: st.until || null, redemptions_limit: st.limit === '' ? null : Number(st.limit), is_active: true });
      st.form = null; st.msg = 'Deal saved.'; await load();
    } catch (e) { st.msg = e.message; renderApp(); }
  };
  const remove = async (d) => {
    if (!confirm('Delete this deal?')) return;
    try { await API.del('/deals/' + d.id); st.msg = 'Deal deleted.'; await load(); }
    catch (e) { st.msg = e.message; renderApp(); }
  };
  return html`<div class="p-6">
    <div class="flex items-center justify-between mb-4">
      <div><h1 class="text-2xl font-bold">Deals</h1>
        <p class="text-sm text-gray-500 mt-1">Deals you have with businesses on your loyalty programs — what they offer, what it costs the customer, and how many times it can be redeemed.</p></div>
      <button onClick=${open} class="px-4 py-2 bg-blue-600 text-white rounded text-sm">+ New deal</button>
    </div>
    ${st.err ? html`<div class="mb-3 p-3 bg-red-50 text-red-700 rounded text-sm">${st.err}</div>` : ''}
    ${st.msg ? html`<div class="mb-3 p-3 bg-green-50 text-green-800 rounded text-sm">${st.msg}</div>` : ''}
    ${st.form ? html`<div class="mb-6 p-4 bg-white border rounded">
      <div class="font-semibold mb-3">New deal</div>
      ${st.programs.length === 0 ? html`<div class="p-3 bg-amber-50 text-amber-900 rounded text-sm mb-3">
        You need a loyalty program first — a deal belongs to one. Create it under <b>Loyalty Programs</b>, then come back.</div>` : ''}
      <div class="grid grid-cols-2 gap-3 mb-3">
        <label class="text-xs text-gray-600">Business
          <input class="border rounded px-3 py-2 w-full text-sm" value=${st.business} onInput=${e => { st.business = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">Loyalty program
          <select class="border rounded px-3 py-2 w-full text-sm" onChange=${e => { st.program = e.target.value; }}>
            ${st.programs.map(p => html`<option value=${p.id} selected=${p.id===st.program}>${p.name}</option>`)}
          </select></label>
        <label class="text-xs text-gray-600">Deal type
          <select class="border rounded px-3 py-2 w-full text-sm" onChange=${e => { st.type = e.target.value; }}>
            <option value="discount_percent" selected=${st.type==='discount_percent'}>Percent discount</option>
            <option value="fixed_amount" selected=${st.type==='fixed_amount'}>Fixed amount off</option>
            <option value="free_item" selected=${st.type==='free_item'}>Free item</option>
            <option value="bogo" selected=${st.type==='bogo'}>Buy one get one</option>
            <option value="bonus_points" selected=${st.type==='bonus_points'}>Bonus points</option>
          </select></label>
        <label class="text-xs text-gray-600">What they offer
          <input class="border rounded px-3 py-2 w-full text-sm" value=${st.value} placeholder="e.g. 20% off" onInput=${e => { st.value = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">Points needed
          <input type="number" class="border rounded px-3 py-2 w-full text-sm" value=${st.points} onInput=${e => { st.points = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">Valid until
          <input type="date" class="border rounded px-3 py-2 w-full text-sm" value=${st.until} onInput=${e => { st.until = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">How many can be redeemed
          <input type="number" class="border rounded px-3 py-2 w-full text-sm" value=${st.limit} onInput=${e => { st.limit = e.target.value; }} /></label>
      </div>
      <div class="flex gap-2">
        <button onClick=${save} class="px-4 py-2 bg-blue-600 text-white rounded text-sm">Save</button>
        <button onClick=${() => { st.form=null; renderApp(); }} class="px-4 py-2 bg-gray-200 rounded text-sm">Cancel</button>
      </div></div>` : ''}
    ${!st.loaded ? html`<div class="text-sm text-gray-500">Loading…</div>` :
      (st.list.length === 0 ? html`<div class="p-6 bg-gray-50 rounded text-sm text-gray-600">No deals yet. A deal is what a business offers your members — create one with <b>+ New deal</b>.</div>` :
      html`<table class="w-full text-sm bg-white border rounded">
        <thead><tr class="text-left text-gray-500 border-b"><th class="p-3">Business</th><th class="p-3">Type</th>
          <th class="p-3">Offer</th><th class="p-3">Points</th><th class="p-3">Valid until</th>
          <th class="p-3">Redeemed</th><th class="p-3"></th></tr></thead>
        <tbody>${st.list.map(d => html`<tr class="border-b">
          <td class="p-3 font-medium">${d.business_name}</td><td class="p-3">${d.deal_type}</td>
          <td class="p-3">${d.deal_value || '—'}</td><td class="p-3">${d.points_required == null ? '—' : d.points_required}</td>
          <td class="p-3 text-gray-600">${d.valid_until ? String(d.valid_until).slice(0,10) : '—'}</td>
          <td class="p-3 text-gray-600">${d.current_redemptions || 0}${d.redemptions_limit ? ' / ' + d.redemptions_limit : ''}</td>
          <td class="p-3 text-right"><button onClick=${() => remove(d)} class="text-red-600">Delete</button></td>
        </tr>`)}</tbody></table>`)}
  </div>`;
};


// ---- PROVISIONING (admin) · kanban t_dd195073 ----
// Tag → free account: IncentiveSwift is a RECEIVER. FunnelSwift applies a tag that names this app
// and calls POST /api/v1/internal/provision-free-account; the two knobs below are what that door
// reads (backend kanban t_3724204f; frozen contract
// /opt/swift/docs/tag-to-free-account-design-2026-10-06.md §3.1).
//
// The door shipped ON by default with NO screen anywhere that showed or flipped it — the setting
// lived only in `admin_settings`, so the platform operator could neither see nor control it
// (David's rule: a feature that cannot be managed from a panel is a defect). This view is the
// console's editor for it. It renders exactly what GET /api/v1/admin/provisioning-config answers —
// never a local guess — and re-renders from the STORE's answer on save, so the switch can never
// display a state the door would not honour.

register({
  nav: [
  {
    "order": 19,
    "id": "tags",
    "label": "Tags",
    "icon": "\ud83c\udff7"
  },
  {
    "order": 20,
    "id": "leads",
    "label": "Leads",
    "icon": "\ud83d\udccb"
  },
  {
    "order": 21,
    "id": "contacts",
    "label": "Contacts",
    "icon": "\ud83d\udc65"
  },
  {
    "order": 32,
    "id": "reviews",
    "label": "Reviews & Ratings",
    "icon": "\u2b50"
  },
  {
    "order": 33,
    "id": "calendar",
    "label": "Calendar",
    "icon": "\ud83d\udcc5"
  },
  {
    "order": 35,
    "id": "call-logs",
    "label": "Call Logs",
    "icon": "\ud83d\udcde"
  },
  {
    "order": 36,
    "id": "deals",
    "label": "Deals",
    "icon": "\ud83e\udd1d"
  }
],
  views: { 'tags': Tags, 'leads': LeadsView, 'contacts': ContactsView, 'reviews': Reviews, 'calendar': CalendarEvents, 'call-logs': CallLogs, 'deals': Deals },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "tags": { title: "Tags", desc: "Labels that group your contacts. A system tag can also trigger other actions, such as creating a free account in another app.", actions: ["Create a tag", "Apply a tag to contacts"] , guideHref: '/admin-guide.html#tags' },
  "leads": { title: "Leads", desc: "The people your campaigns have captured, with where each one is in the process.", actions: ["Search your leads", "Open a lead's history"] , guideHref: '/admin-guide.html#leads' },
  "contacts": { title: "Contacts", desc: "Everyone on your list, collected in one place.", actions: ["Search your contacts", "Open a contact"] , guideHref: '/admin-guide.html#contacts' },
  "reviews": { title: "Reviews & Ratings", desc: "Feedback customers have left, collected so you can see how you are doing.", actions: ["Read a review", "Respond"] , guideHref: '/admin-guide.html#reviews' },
  "calendar": { title: "Calendar", desc: "Scheduled dates for your campaigns and events, in one view.", actions: ["See what is coming up", "Add a date"] , guideHref: '/admin-guide.html#calendar' },
  "call-logs": { title: "Call Logs", desc: "The history of calls handled on this account.", actions: ["Review recent calls", "Open a call"] , guideHref: '/admin-guide.html#call-logs' },
  "deals": { title: "Deals", desc: "Sales deals tracked as they move from first contact to won.", actions: ["Add a deal", "Move a deal along"] , guideHref: '/admin-guide.html#deals' }
});

/* Used by another module in the console (one feature per file, explicit contract). */
export { TagModal, Tags };
