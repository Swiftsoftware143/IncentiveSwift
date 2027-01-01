/* IncentiveSwift admin console — module `content`.
 *
 * Screens owned here: email-templates, mail-compliance, knowledge-base.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, html, renderApp, viewState, register } from '../core.js';
const EmojiBtn = (id) => html`<button type="button" class="btn btn-sm btn-outline" data-emoji-btn=${id} aria-haspopup="dialog" aria-label="Insert emoji" title="Insert emoji" style="padding:2px 8px;line-height:1.4">😀 Emoji</button>`;


const EmailTemplates = () => {
  const st = viewState('emailtemplates', { list: [], showModal: false, editItem: null, mode: 'html', types: [], defaults: [] });
  const load = async () => { try { const data = await API.get('/email-templates'); st.list = Array.isArray(data) ? data : (data.items || []); renderApp(); } catch(e) { console.error(e); } };
  // The Type picker's vocabulary comes from the API, never from a list typed here (kanban
  // t_0eed3151): `GET /api/v1/email-templates/types` serves
  // `crate::template_types::sendable_types()` — the types a SENDER can select — and the same list
  // gates `POST`/`PUT` server-side, so the picker cannot offer a type the API would refuse and
  // cannot omit one the API accepts.
  const loadTypes = async () => { try { const d = await API.get('/email-templates/types'); st.types = (d && d.types) || []; renderApp(); } catch(e) { console.error(e); } };
  // GET /api/v1/admin/campaign-email-defaults — the shared copy every NEW campaign is seeded from.
  // It had no caller anywhere: an operator could edit a default (PUT .../:family/:trigger) but could
  // not SEE the set being edited. Read-only here on purpose: the write door is the one that names
  // its family and trigger, so this screen cannot write a row it cannot identify.
  const loadDefaults = async () => { try { const d = await API.get('/admin/campaign-email-defaults'); st.defaults = (d && d.defaults) || []; renderApp(); } catch(e) { st.defaults = []; } };
  if (!st._loaded) { st._loaded = true; load(); loadTypes(); loadDefaults(); }
  const show = (item) => { st.editItem = item || {}; st.formSeeded = false; st.showModal = true; renderApp(); };
  const hide = () => { st.showModal = false; renderApp(); };
  const save = async (data) => {
    try {
      if (st.editItem && st.editItem.id) {
        await API.put('/email-templates/' + st.editItem.id, data);
      } else {
        await API.post('/email-templates', data);
      }
      hide(); load();
    } catch(e) { alert('Error: ' + e.message); }
  };
  // System-mail merge fields (kanban t_375c8c40): ONLY names a sender actually binds.
  // `{{reset_url}}` and `{{support_email}}` were advertised here but bound by NOBODY, so
  // inserting one shipped the braces to the recipient; `{{token}}` is what
  // `email::send_reset_email` really binds. The full, code-checked list — including the
  // campaign fields the lifecycle sender carries — is served by
  // GET /api/v1/email-templates/merge-fields (`merge_field_list`).
  const MERGE_FIELDS = ['{{name}}', '{{email}}', '{{password}}', '{{login_url}}', '{{token}}', '{{app_name}}', '{{app_url}}', '{{plan_name}}'];
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Email Templates</h2><p class="text-sm text-gray-500">Every email the platform can send: account mail, campaign lifecycle and per-mechanic winners. A platform default is inherited by every account until it saves its own copy.</p></div>
      <button class="bg-blue-600 text-white px-4 py-2 rounded text-sm" onClick=${() => show()}>+ Add Template</button>
    </div>
    <div class="space-y-3">
      ${st.list.map(tpl => html`<div class="card p-3 flex items-center justify-between">
        <div>
          <div class="font-medium text-sm">${tpl.name||'Unnamed'} <span class="text-xs text-gray-400 bg-gray-100 px-2 py-0.5 rounded">${tpl.template_type||'general'}</span></div>
          <div class="text-xs text-gray-500">Subject: ${tpl.subject||'—'}</div>
        </div>
        ${tpl.aid
          ? html`<div class="flex gap-2">
              <button class="text-blue-600 text-sm" onClick=${() => show(tpl)}>Edit</button>
              <button class="text-red-600 text-sm" onClick=${() => { if(confirm('Delete?')) { API.del('/email-templates/' + tpl.id); load(); } }}>Delete</button>
            </div>`
          : html`<div class="flex items-center gap-2">
              <span data-default="1" class="text-xs text-gray-400 bg-gray-100 px-2 py-0.5 rounded" title="Platform default - every account inherits this row until it saves its own copy; editing it changes the mail for EVERY account">Platform default</span>
              <button class="text-blue-600 text-sm" onClick=${() => show(tpl)}>Edit</button>
            </div>`}
      </div>`)}
      ${!st.list.length ? html`<div class="text-center text-gray-400 py-8">No email templates yet</div>` : null}
    </div>
    <div class="card p-3 mt-6">
      <h3 class="font-semibold text-sm mb-1">Campaign email defaults</h3>
      <p class="text-xs text-gray-500 mb-3">The copy a NEW campaign starts from, one row per family and trigger. Editing a default changes what every future campaign is seeded with; campaigns that already exist keep their own copy.</p>
      ${!(st.defaults||[]).length ? html`<div class="text-xs text-gray-400">No defaults are set on this deployment.</div>` : html`<table class="table"><thead><tr><th>Family</th><th>Trigger</th><th>Name</th><th>Subject</th><th>Active</th></tr></thead>
        <tbody>${(st.defaults||[]).map(d => html`<tr>
          <td class="text-xs">${d.family||''}</td>
          <td class="text-xs">${d.trigger_event||''}</td>
          <td class="font-medium text-sm">${d.name||''}</td>
          <td class="text-xs text-gray-500">${d.subject||''}</td>
          <td><span class="badge ${d.is_active?'badge-green':'badge-red'}">${d.is_active?'On':'Off'}</span></td>
        </tr>`)}</tbody></table>`}
    </div>
    ${st.showModal ? EmailTemplateModal({ st, show, hide, save, MERGE_FIELDS, TYPES: st.types }) : null}
  </div>`;
};

// The Type picker's options. `TYPES` is the API's sendable vocabulary (grouped); a row whose type
// is NOT in it still gets an option of its own, so an existing row stays representable and its
// `template_type` is never silently rewritten by an untouched select (kanban t_0eed3151). The
// select carries no `value=` attribute: per-option `selected` is what plain HTML and Preact both
// honour, and it is also what makes the legacy-value case select the right option instead of
// none.

const templateTypeOptions = (types, current) => {
  const groups = [];
  const seen = new Set();
  (types || []).forEach(t => {
    let g = groups.find(x => x.name === t.group);
    if (!g) { g = { name: t.group, items: [] }; groups.push(g); }
    g.items.push(t);
    seen.add(t.key);
  });
  const legacy = (current && !seen.has(current))
    ? html`<option value=${current} selected=${true}>${current} (current: no sender selects this)</option>`
    : null;
  return [legacy, ...groups.map(g => html`<optgroup label=${g.name}>
      ${g.items.map(t => html`<option value=${t.key} selected=${t.key === current}>${t.label} — ${t.key}</option>`)}
    </optgroup>`)];
};


const EmailTemplateModal = ({ st, show, hide, save, MERGE_FIELDS, TYPES }) => {
  const item = st.editItem || {};
  // kanban t_d87422a3 - a PLATFORM DEFAULT (`aid IS NULL`) is inherited by EVERY account
  // (`delivery::sender::load_template_by_type`), so editing one here is a FLEET-WIDE edit; the amber
  // banner below says so before the Save. Its key columns are NOT retyped here: the API keeps
  // `template_type` (the key every sender looks the row up by) and `is_default` immutable on an
  // `aid IS NULL` row - retyping would silently re-point every account's mail for that trigger, and
  // `is_default = false` would make the row unreachable for all of them.
  const isFleetDefault = !!(item.id && !item.aid);
  // BOTH of this modal's destructures hit the same mistake as the Integration and Tags modals —
  // `viewState` returns the shared OBJECT, not a [state, setter] pair — so '+ Add Template' (and the
  // per-row Edit beside it) had never rendered (real Chromium, kanban t_244bf427). Read the objects
  // and seed the draft ON OPEN (`show()` clears `formSeeded`), so a keystroke's re-render cannot
  // revert it and the HTML/Text switch keeps both bodies.
  // Field names are the API's: `html_body` and `body` (the columns). The old body_html/body_text
  // answered 200 and stored NULL in both columns — every character the operator typed was dropped.
  // The old `is_active` checkbox had no column behind it at all and was removed rather than mapped
  // to `is_default`, which means something else: a fleet-wide default visible to every account.
  const form = viewState('emailtpl_form', { name: '', template_type: 'welcome', subject: '', html_body: '', body: '' });
  const mode = viewState('emailtpl_mode', { m: 'html' });
  if (!st.formSeeded) {
    form.name = item.name || '';
    form.template_type = item.template_type || 'welcome';
    form.subject = item.subject || '';
    form.html_body = item.html_body || '';
    form.body = item.body || '';
    mode.m = 'html';
    st.formSeeded = true;
  }
  const submit = () => { save({ ...form }); };
  const insertField = (field) => {
    const ta = document.getElementById('email_body_editor');
    if (ta) {
      const start = ta.selectionStart, end = ta.selectionEnd;
      const val = mode.m === 'html' ? form.html_body : form.body;
      const newVal = val.substring(0, start) + field + val.substring(end);
      if (mode.m === 'html') form.html_body = newVal; else form.body = newVal;
      renderApp();
    }
  };
  return html`<div class="fixed inset-0 bg-black bg-opacity-30 flex items-center justify-center z-50" onClick=${hide}>
    <div class="bg-white rounded-xl p-6 w-3xl max-w-2xl shadow-xl max-h-screen overflow-y-auto" onClick=${e => e.stopPropagation()}>
      <h3 class="font-bold mb-4">${item.id ? 'Edit' : 'Add'} Email Template</h3>
      ${isFleetDefault ? html`<div data-fleet-default="1" class="mb-3 rounded border border-amber-300 bg-amber-50 px-3 py-2 text-xs text-amber-800">Platform default — every account inherits this row until it saves its own copy. Saving changes this email for <b>every account</b>.</div>` : null}
      <div class="grid grid-cols-2 gap-3 mb-4">
        <div><label class="block text-xs font-medium mb-1">Name</label><input class="border rounded px-3 py-2 w-full text-sm" value=${form.name} onInput=${e => { form.name = e.target.value; renderApp(); }} /></div>
        <div><label class="block text-xs font-medium mb-1">Type</label>
          ${isFleetDefault
            ? html`<div class="border rounded px-3 py-2 w-full text-sm bg-gray-100 text-gray-700" title="A platform default's key is not retyped here: every sender looks the row up by it, so renaming would re-point every account's mail, and it can collide with the sibling default.">${form.template_type}</div>`
            : ((TYPES || []).length
              ? html`<select class="border rounded px-3 py-2 w-full text-sm" onChange=${e => { form.template_type = e.target.value; renderApp(); }}>
            ${templateTypeOptions(TYPES, form.template_type)}
          </select>`
              : html`<div class="border rounded px-3 py-2 w-full text-sm bg-gray-50 text-gray-500">Loading the sendable types…</div>`)}
        </div>
      </div>
      <div class="mb-3"><label class="block text-xs font-medium mb-1">Subject</label><input class="border rounded px-3 py-2 w-full text-sm" value=${form.subject} onInput=${e => { form.subject = e.target.value; renderApp(); }} /></div>
      <div class="mb-3">
        <div class="flex items-center justify-between mb-1">
          <label class="text-xs font-medium">Body</label>
          <div class="flex gap-2 items-center">
            <button class="text-xs px-2 py-0.5 rounded ${mode.m === 'html' ? 'bg-blue-600 text-white' : 'bg-gray-200'}" onClick=${() => { mode.m = 'html'; renderApp(); }}>HTML</button>
            <button class="text-xs px-2 py-0.5 rounded ${mode.m === 'text' ? 'bg-blue-600 text-white' : 'bg-gray-200'}" onClick=${() => { mode.m = 'text'; renderApp(); }}>Text</button>
            ${EmojiBtn('email_body_editor')}
          </div>
        </div>
        <textarea id="email_body_editor" class="border rounded px-3 py-2 w-full text-sm font-mono" rows="8" value=${mode.m === 'html' ? form.html_body : form.body} onInput=${e => { if(mode.m==='html') form.html_body=e.target.value; else form.body=e.target.value; renderApp(); }}></textarea>
        <div class="flex flex-wrap gap-1 mt-1">
          ${MERGE_FIELDS.map(f => html`<button class="text-xs bg-gray-100 px-2 py-0.5 rounded hover:bg-gray-200" onClick=${() => insertField(f)}>${f}</button>`)}
        </div>
      </div>
      <div class="flex justify-end gap-2">
        <button class="px-4 py-1.5 text-sm rounded border" onClick=${hide}>Cancel</button>
        <button class="px-4 py-1.5 text-sm rounded bg-blue-600 text-white" onClick=${submit}>Save Template</button>
      </div>
    </div>
  </div>`;
};

// ---- DO-NOT-MAIL — the account's own opt-out list (2026-11-20) ----
// The compliance backend shipped with `GET /api/compliance/suppressions` and its `.csv` twin, and
// NOTHING in this console called either: the operator could not see who had asked them to stop
// mailing. A route with no screen is a defect, not a feature. The pair sits on `/api/compliance`,
// NOT under this console's `/api/v1` base, so it is called with its own base and the same bearer
// the API helper holds (a bearer-carrying 401 is still caught by the one funnel above).

const MailCompliance = () => {
  const st = viewState('mailcompliance', { list: [], loaded: false, err: null, busy: false });
  const cbase = window.location.origin + '/api/compliance';
  const cHeaders = () => (API.token ? { Authorization: 'Bearer ' + API.token } : {});
  const load = async () => {
    st.err = null;
    try {
      const r = await fetch(cbase + '/suppressions', { headers: cHeaders() });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(d.error || d.message || ('Request failed (' + r.status + ')'));
      st.list = Array.isArray(d.suppressions) ? d.suppressions : [];
    } catch (e) { st.err = (e && e.message) || String(e); st.list = []; }
    st.busy = false; st.loaded = true; renderApp();
  };
  if (!st.loaded && !st.busy) { st.busy = true; load(); }
  /* The provider's delivery-events address (2026-11-22). A hard bounce or a spam complaint arrives
     there and the address lands on the list below with no human in the loop; the operator only needs
     this URL once, to paste into the provider. Read from the app, never composed in the page, so the
     screen cannot show an address the server would refuse. */
  const loadHook = async () => {
    try {
      const r = await fetch(window.location.origin + '/api/v1/settings/do-not-mail/webhook', { headers: cHeaders() });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(d.error || d.message || ('Request failed (' + r.status + ')'));
      st.operator = d.operator === true;
      st.hook = d.url || ''; st.hookAt = d.last_event_at || null; st.hookErr = null;
    } catch (e) { st.hookErr = (e && e.message) || String(e); st.hook = ''; }
    renderApp();
  };
  if (!st.hookLoaded) { st.hookLoaded = true; loadHook(); }
  const when = (v) => { try { return v ? new Date(v).toLocaleString() : '\u2014'; } catch (e) { return v || '\u2014'; } };
  const scope = (c) => (!c || c === 'all') ? 'All mail' : (c === 'transactional' ? 'Account mail' : c.charAt(0).toUpperCase() + c.slice(1));
  /* Release one entry (2026-11-22). The list could be read and downloaded but never ACTED ON: an
     address that was suppressed in error (a full mailbox that is now empty, a typo) had no way back,
     while the gate that silences it reads nothing but this table. `id` comes from the server; a row
     without one is refused rather than guessed at. */
  const release = async (id, address) => {
    if (!id) { alert('This entry cannot be released from this screen.'); return; }
    if (!confirm('Let ' + address + ' receive mail again?')) return;
    try {
      const r = await fetch(cbase + '/suppressions/' + encodeURIComponent(id), { method: 'DELETE', headers: cHeaders() });
      if (r.status !== 204 && !r.ok) {
        const d = await r.json().catch(() => ({}));
        throw new Error(d.error || ('Release failed (' + r.status + ')'));
      }
      st.loaded = false; st.busy = false; renderApp();
    } catch (e) { alert(e.message || String(e)); }
  };
  /* Add an address by hand (2026-11-23). The list could be read, downloaded and released but never
     ADDED to, so a customer who asked by phone or in a reply could only be honoured by waiting for a
     click on an unsubscribe link. The server owns the validation and the scope; this only carries the
     operator's words. On success the list is re-read from the server rather than patched locally, so
     the row the screen shows is the row the sender will consult. */
  const addAddress = async () => {
    const address = (st.newAddr || '').trim();
    if (!address) { st.addErr = 'Enter the email address to stop mailing.'; renderApp(); return; }
    st.addErr = null; st.addBusy = true; renderApp();
    try {
      const r = await fetch(cbase + '/suppressions', {
        method: 'POST',
        headers: Object.assign({ 'Content-Type': 'application/json' }, cHeaders()),
        body: JSON.stringify({ address: address, mail_class: st.newClass || 'notification', reason: (st.newReason || '').trim() }),
      });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(d.error || d.message || ('Could not add the address (' + r.status + ')'));
      st.newAddr = ''; st.newReason = ''; st.addBusy = false;
      st.loaded = false; st.busy = false; renderApp();
    } catch (e) {
      st.addBusy = false; st.addErr = (e && e.message) || String(e); renderApp();
    }
  };
  const download = async () => {
    try {
      const r = await fetch(cbase + '/suppressions.csv', { headers: cHeaders() });
      if (!r.ok) throw new Error('Download failed (' + r.status + ')');
      const blob = await r.blob();
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url; a.download = 'do-not-mail.csv';
      document.body.appendChild(a); a.click(); a.remove();
      setTimeout(() => { try { URL.revokeObjectURL(url); } catch (e) {} }, 2000);
    } catch (e) { alert(e.message || String(e)); }
  };
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div style="max-width:720px">
        <h2 class="text-xl font-bold">Do-Not-Mail</h2>
        <p class="text-sm text-gray-500">People who asked you to stop emailing them. When someone clicks Unsubscribe in one of your emails, their address lands here and the app stops sending that kind of mail to it. Account mail they asked for \u2014 a password reset, a receipt for a purchase they just made \u2014 still goes out. You can also add an address by hand, below.</p>
      </div>
      <div class="flex gap-2" style="flex-shrink:0">
        <button type="button" class="btn btn-sm btn-outline" onClick=${download} aria-label="Download the do-not-mail list as a CSV file">\u2b07 Download CSV</button>
        <button type="button" class="btn btn-sm" onClick=${() => { st.loaded = false; st.busy = false; renderApp(); }} aria-label="Refresh the do-not-mail list">Refresh</button>
      </div>
    </div>
    <div class="card" data-add-suppression style="margin-bottom:16px">
      <div class="font-medium text-sm">Add an address by hand</div>
      <div class="text-sm text-gray-600" style="margin-top:4px">Use this when someone asks you directly \u2014 by phone, in a reply, or in person \u2014 to stop emailing them. The address is added to the list below and no further mail of the kind you pick goes to it.</div>
      <div class="flex items-end gap-2" style="margin-top:10px;flex-wrap:wrap">
        <div><label class="text-sm font-medium text-gray-600 block mb-1" for="dnm-address">Email address</label><input id="dnm-address" data-add-address class="input" type="email" style="width:260px" placeholder="customer@example.com" value=${st.newAddr || ''} onInput=${e => { st.newAddr = e.target.value; }} /></div>
        <div><label class="text-sm font-medium text-gray-600 block mb-1" for="dnm-class">Stop sending</label><select id="dnm-class" data-add-class class="input" style="width:190px" onChange=${e => { st.newClass = e.target.value; }}><option value="notification" selected=${(st.newClass || 'notification') === 'notification'}>Marketing and notices</option><option value="all" selected=${st.newClass === 'all'}>Everything, including account mail</option></select></div>
        <div><label class="text-sm font-medium text-gray-600 block mb-1" for="dnm-reason">Why (optional)</label><input id="dnm-reason" data-add-reason class="input" style="width:220px" placeholder="asked by phone" value=${st.newReason || ''} onInput=${e => { st.newReason = e.target.value; }} /></div>
        <button type="button" class="btn btn-sm btn-blue" data-add-submit disabled=${st.addBusy === true} onClick=${addAddress}>${st.addBusy === true ? 'Adding\u2026' : 'Add to list'}</button>
      </div>
      ${st.addErr ? html`<div class="text-sm" style="margin-top:8px;color:#991b1b" data-add-error>${st.addErr}</div>` : null}
    </div>
    ${st.hookErr ? html`<div class="card" style="border-left:4px solid #dc2626;margin-bottom:16px">
      <div class="font-medium text-sm" style="color:#991b1b">The provider's delivery-events address could not be read</div>
      <div class="text-sm text-gray-600" style="margin-top:4px">${st.hookErr}</div>
      <div class="text-sm text-gray-600" style="margin-top:8px">The list below still works. Bounces and complaints cannot be recorded until this address is readable — it is read from this app, so this is a server-side fault, not a setting on the provider.</div>
    </div>` : null}
    ${(st.hook || st.operator === false) ? html`<div class="card" data-provider-events-address=${st.hook || ''} style="margin-bottom:16px">
      <div class="font-medium text-sm">Bounces and complaints report themselves</div>
      <div class="text-sm text-gray-600" style="margin-top:4px">
        ${st.hookAt
          ? html`<strong>Connected.</strong> The mail service sends its problem reports here \u2014 the most recent arrived ${when(st.hookAt)} \u2014 so a hard-bounced or complained address joins the list below by itself.`
          : html`<strong>Connected, waiting for its first report.</strong> When a message hard-bounces or a recipient marks it as spam, the mail service tells this account and the address joins the list below. There is nothing to set up.`}
      </div>
      ${st.hook ? html`<div class="flex items-center gap-2" style="margin-top:8px;flex-wrap:wrap">
        <span class="text-xs text-gray-400">For support, the address the mail service posts to is</span>
        <code style="font-size:11px;word-break:break-all;color:#334155">${st.hook}</code>
        <button type="button" class="btn btn-sm btn-outline" aria-label="Copy the delivery-events address" onClick=${() => { try { navigator.clipboard.writeText(st.hook); } catch (e) {} }}>Copy</button>
      </div>` : null}
    </div>` : null}
    ${!st.hook && !st.hookErr && st.operator !== false ? html`<div class="card" style="margin-bottom:16px"><div class="text-sm text-gray-400">Reading the provider's delivery-events address\u2026</div></div>` : null}
    ${st.err ? html`<div class="card" style="border-left:4px solid #dc2626">
      <div class="font-medium text-sm" style="color:#991b1b">This screen could not load</div>
      <div class="text-sm text-gray-600" style="margin-top:4px">${st.err}</div>
      <button type="button" class="btn btn-sm btn-outline" style="margin-top:10px" onClick=${() => { st.loaded = false; st.busy = false; renderApp(); }}>Try again</button>
    </div>` : null}
    ${!st.err && !st.loaded ? html`<div class="text-center text-gray-400 py-8">Loading\u2026</div>` : null}
    ${!st.err && st.loaded && st.list.length ? html`<div class="card p-0" style="overflow-x:auto" data-suppression-rows=${st.list.length}>
      <table class="table">
        <thead><tr><th>Address</th><th>Stopped</th><th>Why</th><th>How</th><th>Recorded</th><th>Release</th></tr></thead>
        <tbody>
          ${st.list.map(r => html`<tr data-suppressed=${r.address}>
            <td style="font-weight:500">${r.address}</td>
            <td><span class="badge badge-blue">${scope(r.mail_class)}</span></td>
            <td>${r.reason || '\u2014'}</td>
            <td>${r.source || '\u2014'}</td>
            <td class="text-gray-500" style="white-space:nowrap">${when(r.created_at)}</td>
            <td><button type="button" class="btn btn-sm btn-outline" data-release=${r.address} aria-label=${'Let ' + r.address + ' receive mail again'} onClick=${() => release(r.id, r.address)}>Release</button></td>
          </tr>`)}
        </tbody>
      </table>
    </div>` : null}
    ${!st.err && st.loaded && !st.list.length ? html`<div class="card text-center" style="padding:32px">
      <div style="font-size:24px">\ud83d\udeab</div>
      <div class="font-medium" style="margin-top:8px">Nobody has opted out</div>
      <div class="text-sm text-gray-500" style="margin-top:4px">Every address on your list is still happy to hear from you. Anyone who clicks Unsubscribe in one of your emails will appear here, and no further mail of that kind goes to them.</div>
    </div>` : null}
  </div>`;
};

// ---- SITE CONFIG (SEO / analytics / homepage / legal) ----

const KnowledgeBase = () => {
  const st = viewState('kb', { side: 'admin', list: [], loaded: false, err: '', editing: null,
                               title: '', slug: '', category: '', order: 100, content: '', published: true,
                               msg: '' });

  const load = async () => {
    st.err = '';
    try {
      const d = await API.get('/knowledge-base?audience=' + st.side);
      st.list = (d && d.articles) || [];
      st.loaded = true;
    } catch (e) { st.err = e.message; }
    renderApp();
  };
  if (!st._loaded) { st._loaded = true; load(); }

  const pick = (side) => { st.side = side; st.editing = null; st.msg = ''; load(); };

  const openNew = () => {
    st.editing = 'new'; st.title = ''; st.slug = ''; st.category = ''; st.order = 100;
    st.content = ''; st.published = true; st.msg = ''; renderApp();
  };
  const openEdit = (a) => {
    st.editing = a; st.title = a.title || ''; st.slug = a.slug || ''; st.category = a.category || '';
    st.order = a.sort_order == null ? 100 : a.sort_order; st.published = a.is_published !== false;
    st.msg = ''; st.content = '';
    // the body only comes from the single-article route, so the list stays cheap
    API.get('/knowledge-base/article/' + encodeURIComponent(a.slug) + '?audience=' + st.side)
      .then(full => { st.content = (full && full.content) || ''; renderApp(); })
      .catch(() => {});
    renderApp();
  };
  const close = () => { st.editing = null; renderApp(); };

  const save = async () => {
    st.msg = '';
    const body = { audience: st.side, title: st.title, slug: st.slug || null, content: st.content,
                   category: st.category || null, sort_order: Number(st.order) || 100,
                   is_published: !!st.published };
    try {
      if (st.editing === 'new') { await API.post('/knowledge-base', body); st.msg = 'Article created.'; }
      else { await API.put('/knowledge-base/' + st.editing.id, body); st.msg = 'Article saved.'; }
      st.editing = null; await load();
    } catch (e) { st.msg = e.message; renderApp(); }
  };
  const remove = async (a) => {
    if (!confirm('Delete "' + a.title + '"? This cannot be undone.')) return;
    try { await API.del('/knowledge-base/' + a.id); st.msg = 'Article deleted.'; await load(); }
    catch (e) { st.msg = e.message; renderApp(); }
  };

  const tab = (id, label) => html`<button onClick=${() => pick(id)}
    class="px-4 py-2 text-sm rounded-t ${st.side === id ? 'bg-white font-semibold border border-b-0' : 'bg-gray-100 text-gray-600'}">${label}</button>`;

  return html`<div class="p-6">
    <div class="flex items-center justify-between mb-4">
      <div>
        <h1 class="text-2xl font-bold">Knowledge Base</h1>
        <p class="text-sm text-gray-500 mt-1">
          The <b>Admin</b> side walks you through running the software; the <b>User</b> side walks your
          users through playing it. Both sides are the same articles — pick a side, then write.
        </p>
      </div>
      <button onClick=${openNew} class="px-4 py-2 bg-blue-600 text-white rounded text-sm">+ New article</button>
    </div>

    <div class="flex gap-1 border-b mb-4">${tab('admin', 'Admin guide')}${tab('user', 'User guide')}</div>

    ${st.err ? html`<div class="mb-3 p-3 bg-red-50 text-red-700 rounded text-sm">${st.err}</div>` : ''}
    ${st.msg ? html`<div class="mb-3 p-3 bg-green-50 text-green-800 rounded text-sm">${st.msg}</div>` : ''}

    ${st.editing ? html`<div class="mb-6 p-4 bg-white border rounded">
      <div class="font-semibold mb-3">${st.editing === 'new' ? 'New' : 'Edit'} ${st.side} article</div>
      <div class="grid grid-cols-2 gap-3 mb-3">
        <label class="text-xs text-gray-600">Title
          <input class="border rounded px-3 py-2 w-full text-sm" value=${st.title}
                 onInput=${e => { st.title = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">Slug (blank = from the title)
          <input class="border rounded px-3 py-2 w-full text-sm" value=${st.slug}
                 onInput=${e => { st.slug = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">Group (shown as the walkthrough section)
          <input class="border rounded px-3 py-2 w-full text-sm" value=${st.category}
                 onInput=${e => { st.category = e.target.value; }} /></label>
        <label class="text-xs text-gray-600">Walkthrough order (low = first)
          <input type="number" class="border rounded px-3 py-2 w-full text-sm" value=${st.order}
                 onInput=${e => { st.order = e.target.value; }} /></label>
      </div>
      <label class="text-xs text-gray-600 block mb-3">Body
        <textarea rows="10" class="border rounded px-3 py-2 w-full text-sm font-mono"
                  value=${st.content} onInput=${e => { st.content = e.target.value; }}></textarea></label>
      <label class="text-xs text-gray-600 flex items-center gap-2 mb-3">
        <input type="checkbox" checked=${st.published} onChange=${e => { st.published = e.target.checked; }} />
        Published (unpublished drafts never reach the reader)</label>
      <div class="flex gap-2">
        <button onClick=${save} class="px-4 py-2 bg-blue-600 text-white rounded text-sm">Save</button>
        <button onClick=${close} class="px-4 py-2 bg-gray-200 rounded text-sm">Cancel</button>
      </div>
    </div>` : ''}

    ${!st.loaded ? html`<div class="text-sm text-gray-500">Loading…</div>` :
      (st.list.length === 0 ? html`<div class="p-6 bg-gray-50 rounded text-sm text-gray-600">
        No ${st.side} articles yet. Use <b>+ New article</b> to write the first one — it appears for
        ${st.side === 'admin' ? 'you and every account holder' : 'your users'} immediately.</div>` :
      html`<table class="w-full text-sm bg-white border rounded">
        <thead><tr class="text-left text-gray-500 border-b">
          <th class="p-3">#</th><th class="p-3">Title</th><th class="p-3">Group</th>
          <th class="p-3">Updated</th><th class="p-3"></th></tr></thead>
        <tbody>${st.list.map(a => html`<tr class="border-b">
          <td class="p-3 text-gray-500">${a.sort_order}</td>
          <td class="p-3 font-medium">${a.title}<div class="text-xs text-gray-400">/${a.slug}</div></td>
          <td class="p-3 text-gray-600">${a.category || '—'}</td>
          <td class="p-3 text-gray-500">${(a.updated_at || '').slice(0, 10)}</td>
          <td class="p-3 text-right">
            <button onClick=${() => openEdit(a)} class="text-blue-600 mr-3">Edit</button>
            <button onClick=${() => remove(a)} class="text-red-600">Delete</button>
          </td></tr>`)}</tbody></table>`)}
  </div>`;
};


// ---- CALL LOGS (in David's spec; the table existed with zero code references) ----

register({
  nav: [
  {
    "order": 29,
    "id": "email-templates",
    "label": "Email Templates",
    "icon": "\ud83d\udce7",
    "adminOnly": true
  },
  {
    "order": 30,
    "id": "mail-compliance",
    "label": "Do-Not-Mail",
    "icon": "\ud83d\udeab"
  },
  {
    "order": 34,
    "id": "knowledge-base",
    "label": "Knowledge Base",
    "icon": "\ud83d\udcda"
  }
],
  views: { 'email-templates': EmailTemplates, 'mail-compliance': MailCompliance, 'knowledge-base': KnowledgeBase },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "knowledge-base": { title: "Knowledge Base", desc: "Help articles you can read and, for operators, publish.", actions: ["Read an article", "Search the base"] , guideHref: '/admin-guide.html#knowledge-base' },
  "email-templates": { title: "Email Templates", desc: "The wording of the emails this app sends (operators only).", actions: ["Edit a template", "Preview it"] , guideHref: '/admin-guide.html#email-templates' },
  "mail-compliance": { title: "Mail Compliance", desc: "The requests that decide whether this deployment may keep mailing an address \u2014 an opt-out, a complaint or a hard bounce. A suppression recorded here is honoured by every subsequent send; an entry that this screen cannot release says so instead of offering a button that would not work.", actions: ["Read the incoming request and which address it covers", "Release an entry the screen offers to release", "Leave a suppression in place when it should stand"] , guideHref: '/admin-guide.html#mail-compliance' }
});
