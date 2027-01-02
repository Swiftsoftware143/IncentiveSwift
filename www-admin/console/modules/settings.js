/* IncentiveSwift admin console — module `settings`.
 *
 * Screens owned here: api-keys, site-config, settings.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, html, renderApp, viewState, register } from '../core.js';

const ApiKeysView = () => {
  const st = viewState('apikeys', { list: [], events: [], showModal: false, newKeyName: '', revealed: null, revealedPrefix: '' });
  // The API answers `{ api_keys: [...] }`, not a bare array. Reading it as an array left this panel
  // permanently empty even when the account held a key, so the owner could not see, rotate or revoke
  // it (measured 2026-11-13 against the live route: one key returned, "No API keys yet" painted).
  // The ledger rides the same load, so a mint / rotate / revoke shows up the moment it happens.
  const load = async () => {
    try {
      const [keys, ledger] = await Promise.all([API.get('/api-keys'), API.get('/api-key-events')]);
      st.list = Array.isArray(keys) ? keys : (keys.api_keys || []);
      st.events = (ledger && ledger.events) || [];
      renderApp();
    } catch(e) { console.error(e); }
  };
  if (!st._loaded) { st._loaded = true; load(); }
  // View = ONE click, console session only (plan §6.2 / §8). No password re-prompt: the key is
  // already masked on load and every view is recorded. Shows the SAME stored key again (repeatable).
  const view = async (id) => {
    try { const r = await API.post('/api-keys/' + id + '/reveal', {}); st.revealed = r.api_key; st.revealedPrefix = r.prefix; renderApp(); }
    catch(e) { alert('Could not show the key: ' + e.message); }
  };
  // Copy = fetch the sealed value (the SAME session-only reveal View uses) and write it to the
  // clipboard WITHOUT rendering it — the secret never reaches st.revealed or the DOM (plan §6 rule 2).
  const copy = async (id) => {
    try {
      const r = await API.post('/api-keys/' + id + '/reveal', {});
      let ok = false;
      try { if (navigator.clipboard && navigator.clipboard.writeText) { await navigator.clipboard.writeText(r.api_key); ok = true; } } catch(e) {}
      alert(ok ? 'Key copied to the clipboard.' : 'Could not copy — use View and copy it manually.');
    } catch(e) { alert('Could not copy the key: ' + e.message); }
  };
  // Regenerate = revoke the old key and issue a new one in ONE atomic action.
  const regen = async (id) => {
    if (!confirm('Regenerate this key? The current key stops working immediately, so anything already wired up with it stops until you paste the new one in.')) return;
    try { const r = await API.post('/api-keys/' + id + '/regenerate', {}); st.revealed = r.api_key; st.revealedPrefix = r.prefix; load(); }
    catch(e) { alert('Could not regenerate the key: ' + e.message); }
  };
  const copyRevealed = () => {
    if (!st.revealed) return;
    try { if (navigator.clipboard) navigator.clipboard.writeText(st.revealed); } catch(e) {}
    alert('Key copied to the clipboard.');
  };
  const create = async () => {
    if (!st.newKeyName) return;
    try { await API.post('/api-keys', { name: st.newKeyName }); st.newKeyName = ''; st.showModal = false; load(); } catch(e) { alert('Error: ' + e.message); }
  };
  const remove = async (id) => { if(!confirm('Revoke this key?')) return; await API.del('/api-keys/' + id); load(); };
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">API Keys</h2><p class="text-sm text-gray-500">Manage API access keys</p></div>
      <button class="bg-blue-600 text-white px-4 py-2 rounded text-sm" onClick=${() => { st.showModal = true; st.newKeyName = ''; renderApp(); }}>+ Generate Key</button>
    </div>
    <div class="space-y-3">
      ${st.list.map(key => html`<div class="card p-3 flex items-center justify-between">
        <div>
          <div class="font-medium text-sm">${key.name||'API Key'}</div>
          <div class="text-xs text-gray-400 font-mono">${key.prefix||''}${key.prefix?'…':''}</div>
          <div class="text-xs text-gray-400">Created: ${key.created_at ? new Date(key.created_at).toLocaleDateString() : '—'}${key.is_active === false ? ' · revoked' : ''}</div>
        </div>
        <div class="flex gap-3">
          <button class="text-blue-600 text-sm" onClick=${() => view(key.id)}>View</button>
          <button class="text-blue-600 text-sm" onClick=${() => copy(key.id)}>Copy</button>
          <button class="text-blue-600 text-sm" onClick=${() => regen(key.id)}>Regenerate</button>
          <button class="text-red-600 text-sm" onClick=${() => remove(key.id)}>Revoke</button>
        </div>
      </div>`)}
      ${!st.list.length ? html`<div class="text-center text-gray-400 py-8">No API keys yet</div>` : null}
    </div>
    <div class="card p-4 mt-6">
      <div class="text-sm font-medium">Key activity</div>
      <p class="text-xs text-gray-500 mb-2">Every time a key was created, rotated or revoked is recorded automatically. Only the key's first characters are shown here — never the key itself.</p>
      ${st.events.length ? html`<div class="divide-y">
        ${st.events.map(ev => html`<div class="py-2 flex items-center justify-between gap-4 text-sm">
          <div>
            <span class="font-medium">${ev.action === 'created' ? 'Created' : ev.action === 'regenerated' ? 'Rotated — the previous key stopped working' : ev.action === 'revoked' ? 'Revoked' : (ev.action || 'Changed')}</span>
            ${ev.key_prefix ? html`<span class="text-xs text-gray-400 font-mono ml-2">${ev.key_prefix}…</span>` : null}
          </div>
          <div class="text-xs text-gray-400 whitespace-nowrap">${ev.actor ? ev.actor + ' · ' : ''}${ev.created_at ? new Date(ev.created_at).toLocaleString() : ''}</div>
        </div>`)}
      </div>` : html`<div class="text-sm text-gray-400 py-3">No key activity yet.</div>`}
    </div>
    ${st.revealed ? html`<div class="fixed inset-0 bg-black bg-opacity-30 flex items-center justify-center z-50" onClick=${() => { st.revealed = null; renderApp(); }}>
      <div class="bg-white rounded-xl p-6 w-[34rem] shadow-xl" onClick=${e => e.stopPropagation()}>
        <h3 class="font-bold mb-2">Your API key</h3>
        <p class="text-xs text-gray-500 mb-3">Prefix ${st.revealedPrefix}. You can view and copy this key again at any time — every view is recorded.</p>
        <input class="border rounded px-3 py-2 w-full text-xs font-mono" readonly value=${st.revealed} onFocus=${e => e.target.select()} />
        <div class="flex justify-end gap-2 mt-4">
          <button class="px-4 py-1.5 text-sm rounded border" onClick=${() => { st.revealed = null; renderApp(); }}>Close</button>
          <button class="px-4 py-1.5 text-sm rounded bg-blue-600 text-white" onClick=${copyRevealed}>Copy key</button>
        </div>
      </div>
    </div>` : null}
    ${st.showModal ? html`<div class="fixed inset-0 bg-black bg-opacity-30 flex items-center justify-center z-50" onClick=${() => { st.showModal = false; renderApp(); }}>
      <div class="bg-white rounded-xl p-6 w-96 shadow-xl" onClick=${e => e.stopPropagation()}>
        <h3 class="font-bold mb-4">Generate API Key</h3>
        <div><label class="block text-xs font-medium mb-1">Key Name</label><input class="border rounded px-3 py-2 w-full text-sm" placeholder="e.g. Mobile App" value=${st.newKeyName} onInput=${e => { st.newKeyName = e.target.value; renderApp(); }} /></div>
        <div class="flex justify-end gap-2 mt-4">
          <button class="px-4 py-1.5 text-sm rounded border" onClick=${() => { st.showModal = false; renderApp(); }}>Cancel</button>
          <button class="px-4 py-1.5 text-sm rounded bg-blue-600 text-white" onClick=${create}>Generate</button>
        </div>
      </div>
    </div>` : null}
  </div>`;
};

// ---- SETTINGS ----
// Settings → Email (kanban t_ba200ddf) — the TENANT's OWN mail server.
//
// The `smtp_*` family in `tenant_settings` is read by `delivery::sender::load_smtp_config` for
// every tenant-scoped send (the pending-email ticker, lifecycle mail, entry confirmations, output
// actions). It was API-only: the ONLY writer was PUT /api/v1/settings and no shipped screen ever
// called it, so a customer could not manage their own mail server at all (David's rule: a feature
// that cannot be managed from a panel is a defect).
//
// The contract the server enforces (t_123b886b), which this pane has to respect:
//   * GET answers the fixed bullet mask for `smtp_password` ONLY when the stored value opens, and
//     an empty string when nothing is stored — so the box's emptiness is a real "not set";
//   * posting that mask back keeps the STORED credential (the literal mask is never stored), which
//     is why Save sends the password field EXACTLY as rendered and never blanks it;
//   * `smtp_host` is refused by the provider-endpoint gate at write time, and the test-send goes
//     through the same gate plus a real STARTTLS connection to that host.
//
// The test-send is the server's own answer about the SAVED configuration (POST
// /api/v1/settings/email/test never falls back to the platform mailer) — hence the unsaved-changes
// note beside the button instead of a silent surprise.

const SettingsView = () => {
  const st = viewState('settings', { rows: [], mail: {}, stored: {}, error: null, saved: false, saving: false, testing: false, test: null, removing: false, removed: false, brand: {}, brandMsg: null, brandBusy: false, previewBusy: false, previewMsg: null, sig: { full_name: '', job_title: '', company: '', phone: '', line: '' }, sigBusy: false, sigMsg: null });
  const MAIL_KEYS = ['smtp_host', 'smtp_port', 'smtp_username', 'smtp_password', 'smtp_from_email', 'smtp_from_name', 'email_hourly_cap', 'email_recipient_hourly_cap'];
  const asText = (v) => (v === null || v === undefined) ? '' : (typeof v === 'object' ? JSON.stringify(v) : String(v));
  const load = async () => {
    try {
      const d = await API.get('/settings');
      st.rows = (d && d.settings) || [];
      const node = {};
      st.rows.forEach(r => { node[r.key] = asText(r.value); });
      st.mail = Object.assign({}, node);
      st.stored = Object.assign({}, node);
      // Account email branding (kanban t_feab8aff) rides the same settings document under its own
      // key; keep the raw object (asText would stringify it) for the branding card below.
      const brandRow = st.rows.find(r => r.key === 'email_branding');
      st.brand = (brandRow && brandRow.value && typeof brandRow.value === 'object') ? brandRow.value : {};
      // The workspace signature (kanban cron 2026-11-15). GET|PUT /api/v1/private-email/signature/workspace
      // is the ONLY writer of the account default the send path prints under the logo, and this pane is
      // where a user is told to set it — a route with no UI on the screen that promises it is a defect.
      try {
        const sg = await API.get('/private-email/signature/workspace');
        const g = (sg && sg.signature) || {};
        st.sig = { full_name: g.full_name || '', job_title: g.job_title || '', company: g.company || '',
                   phone: g.phone || '', line: g.line || '' };
      } catch (e) { /* the signature is optional — a refusal must never blank this pane */ }
      st.error = null;
    } catch (e) { st.error = e.message; }
    renderApp();
  };
  if (!st._loaded) { st._loaded = true; load(); }
  // The workspace signature save: PUT /private-email/signature/workspace is the one writer the mail
  // client's "set it in the branding pane" promise depends on.
  const saveSignature = async () => {
    st.sigBusy = true; st.sigMsg = null; renderApp();
    try {
      const d = await API.put('/private-email/signature/workspace', {
        full_name: asText(st.sig.full_name).trim(), job_title: asText(st.sig.job_title).trim(),
        company: asText(st.sig.company).trim(), phone: asText(st.sig.phone).trim(), line: asText(st.sig.line).trim() });
      st.sigMsg = { ok: true, text: (d && d.detail) || 'Signature saved' };
      if (d && d.signature) st.sig = Object.assign({}, d.signature);
    } catch (e) { st.sigMsg = { ok: false, text: 'Signature not saved: ' + (e.message || e) }; }
    st.sigBusy = false; renderApp();
  };
  const dirty = MAIL_KEYS.some(k => asText(st.mail[k] || '') !== asText(st.stored[k] || ''));
  const save = async () => {
    const host = asText(st.mail.smtp_host).trim();
    const user = asText(st.mail.smtp_username).trim();
    const from = asText(st.mail.smtp_from_email).trim();
    const name = asText(st.mail.smtp_from_name).trim();
    const pw = asText(st.mail.smtp_password);
    const port = parseInt(asText(st.mail.smtp_port).trim(), 10);
    if (!host || !user || !from) {
      st.error = 'Fill in the mail server host, the username and the from address — or press Remove mail server to go back to the platform mail service.';
      st.saved = false; renderApp(); return;
    }
    if (!pw.trim()) {
      st.error = 'Enter the mail server password — saving without one would leave a mail server this account cannot sign in to.';
      st.saved = false; renderApp(); return;
    }
    const list = [
      { key: 'smtp_host', value: host },
      { key: 'smtp_port', value: (Number.isFinite(port) && port > 0) ? port : 587 },
      { key: 'smtp_username', value: user },
      { key: 'smtp_from_email', value: from }
    ];
    if (name) list.push({ key: 'smtp_from_name', value: name });
    // Sent EXACTLY as rendered: the bullet mask means "keep the saved password", a new value is
    // sealed by the server before it is stored (the panel never sees the plaintext again).
    list.push({ key: 'smtp_password', value: pw });
    // The send throttle (whole workspace / one address, both per hour) rides the same settings write.
    ['email_hourly_cap', 'email_recipient_hourly_cap'].forEach(k => {
      const v = asText(st.mail[k]).trim();
      if (v !== '') list.push({ key: k, value: Number(v) });
    });
    st.saving = true; st.error = null; renderApp();
    try {
      await API.put('/settings', { settings: list });
      st.saved = true; st.test = null;
      await load();
    } catch (e) { st.error = e.message; st.saved = false; }
    st.saving = false; renderApp();
  };
  const testSend = async () => {
    st.testing = true; st.test = null; renderApp();
    try { st.test = await API.post('/settings/email/test'); }
    catch (e) { st.test = { success: false, detail: e.message }; }
    st.testing = false; renderApp();
  };
  // REMOVE this account's own mail server (kanban t_2e9117a5): the only way back to the platform
  // mail service once a server has been saved — the save path requires a host, and a blank host is
  // refused, so without this an account that ever saved a server could never take it away.
  const removeMailServer = async () => {
    if (!window.confirm("Remove this account's mail server? Campaign email will be HELD until you connect a provider — it never goes out from the shared IncentiveSwift sender. Account mail (sign-in links) still arrives from IncentiveSwift.")) return;
    st.removing = true; st.error = null; st.removed = false; st.saved = false; renderApp();
    try {
      await API.del('/settings/email');
      st.test = null; st.removed = true;
      await load();
    } catch (e) { st.error = e.message; st.removed = false; }
    st.removing = false; renderApp();
  };
  const field = (label, key, type, placeholder) => html`<div>
    <label class="text-xs font-medium block mb-1 text-gray-500">${label}</label>
    <input id=${'mail-' + key} class="input" type=${type || 'text'} placeholder=${placeholder || ''} value=${asText(st.mail[key])}
      onInput=${e => { st.mail[key] = e.target.value; renderApp(); }} />
  </div>`;
  // ── Account email branding (kanban t_feab8aff) ──────────────────────────────────────────────
  // The brand name + colour ride this account's OWN settings document (the same PUT /settings the
  // mail-server pane above uses, key `email_branding`); the logo BYTES go to the upload route.
  // `logo_url` is written only by the logo endpoints — this pane never sends it, so a save cannot
  // un-reference a logo that is still stored. The picker checks the same byte cap the server does.
  const BRAND_LOGO_MAX_BYTES = 2031616;
  // The colour the mail actually paints with: a well-formed hex value, else the app's default.
  // Same rule as Branding::effective_color (src/branding.rs), applied here so the preview cannot
  // show a colour the server would refuse to paint.
  const effColor = (c) => /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/.test(asText(c).trim()) ? asText(c).trim() : '#4f46e5';
  // What a recipient sees — mirrors Branding::header_html in the app (src/branding.rs): a centred
  // logo (max 56px high, max 240px wide); otherwise the brand name in 20px #111827; then a 3px rule
  // in the brand colour. Nothing at all when neither is set. Updated IN PLACE on every keystroke so
  // the panel never re-renders and steals focus from the field being typed in, and nothing is sent.
  const syncPreview = () => {
    const name = asText(st.brand && st.brand.brand_name).trim();
    const logo = asText(st.brand && st.brand.logo_url).trim();
    const branded = !!(name || logo);
    const wrap = document.getElementById('bp-header');
    const blank = document.getElementById('bp-blank');
    const nm = document.getElementById('bp-name');
    const img = document.getElementById('bp-logo');
    const rule = document.getElementById('bp-rule');
    if (wrap) wrap.style.display = branded ? 'block' : 'none';
    if (blank) blank.style.display = branded ? 'none' : 'block';
    if (nm) { nm.textContent = name; nm.style.display = (branded && !logo) ? 'inline-block' : 'none'; }
    if (img) { img.style.display = logo ? 'inline-block' : 'none'; if (logo) img.setAttribute('src', logo); }
    if (rule) rule.style.borderTop = '3px solid ' + effColor(st.brand && st.brand.brand_color);
  };
  // The operator's own inbox proof. The backend mails a sample of THEIR branded mail to their own
  // address (no recipient field, so no relay) and answers {sent, detail}; a reserved test address is
  // reported as NOT sent rather than a false success.
  const brandPreview = async () => {
    st.previewBusy = true; st.previewMsg = null; renderApp();
    try {
      const r = await API.post('/settings/branding/preview');
      st.previewMsg = { ok: !!(r && r.sent), text: (r && r.detail) || ((r && r.sent) ? ('Preview sent to ' + r.to) : 'No preview was sent.') };
    } catch(e) { st.previewMsg = { ok: false, text: e.message }; }
    st.previewBusy = false; renderApp();
  };
  // The exact bytes the mail path emits, RENDERED BY THE SERVER and returned (no send). The block
  // above is drawn by this browser, so it can describe a header the mailer does not emit; this asks
  // the backend for the real body and shows it in a frame. Nothing is mailed, and the recipient is
  // always the caller, so it is not a relay.
  const brandExact = async () => {
    st.exactBusy = true; st.exactMsg = null; renderApp();
    try {
      const r = await API.get('/settings/branding/preview-body');
      st.exactSubject = (r && r.subject) || '';
      const esc = (t) => String(t || '').replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' }[c]));
      st.exactHtml = (r && r.html) || ('<pre style="font:13px/1.5 -apple-system,Segoe UI,Roboto,sans-serif;white-space:pre-wrap;padding:16px;color:#111827">' + esc(r && r.text) + '</pre>');
      st.exactMsg = {
        ok: true,
        text: (r && r.logo_is_own)
          ? 'This is the exact mail, with YOUR logo and name at the top of it.'
          : ((r && r.branded)
            ? 'This is the exact mail. Your branding has no logo yet, so the header carries the IncentiveSwift wordmark.'
            : 'This is the exact mail with nothing branded yet — it carries the IncentiveSwift identity.')
      };
    } catch(e) { st.exactMsg = { ok: false, text: 'Could not render the exact email: ' + e.message }; }
    st.exactBusy = false; renderApp();
  };
  const brandSave = async () => {
    const name = asText(st.brand && st.brand.brand_name).trim();
    const color = asText(st.brand && st.brand.brand_color).trim();
    if (color && !/^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/.test(color)) {
      st.brandMsg = { ok: false, text: 'Brand colour must be a hex colour such as #4f46e5' };
      renderApp(); return;
    }
    st.brandBusy = true; st.brandMsg = null; renderApp();
    try {
      await API.put('/settings', { settings: [{ key: 'email_branding', value: { brand_name: name, brand_color: color } }] });
      st.brandMsg = { ok: true, text: 'Email branding saved.' };
      st.brandBusy = false;
      await load();
    } catch (e) { st.brandBusy = false; st.brandMsg = { ok: false, text: e.message }; }
    renderApp();
  };
  const brandUpload = async (file) => {
    if (!file) return;
    if (file.size > BRAND_LOGO_MAX_BYTES) {
      st.brandMsg = { ok: false, text: 'That image is ' + file.size + ' bytes — the limit is ' + BRAND_LOGO_MAX_BYTES + ' bytes.' };
      renderApp(); return;
    }
    st.brandBusy = true; st.brandMsg = null; renderApp();
    try {
      const fd = new FormData();
      fd.append('file', file, file.name);
      const r = await fetch(window.location.origin + '/api/v1/settings/branding/logo', {
        method: 'POST',
        headers: { 'Authorization': ['Bearer', API.token].join(' ') },
        body: fd,
      });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error((d && (d.error || d.message)) || ('Upload failed (' + r.status + ')'));
      st.brandMsg = { ok: true, text: 'Logo saved.' };
      st.brandBusy = false;
      await load();
    } catch (e) { st.brandBusy = false; st.brandMsg = { ok: false, text: e.message }; }
    renderApp();
  };
  const brandRemove = async () => {
    st.brandBusy = true; st.brandMsg = null; renderApp();
    try {
      await API.del('/settings/branding/logo');
      st.brandMsg = { ok: true, text: 'Logo removed.' };
      st.brandBusy = false;
      await load();
    } catch (e) { st.brandBusy = false; st.brandMsg = { ok: false, text: e.message }; }
    renderApp();
  };
  return html`<div>
    <h2 class="text-xl font-bold mb-4">Settings</h2>
    <div class="card max-w-2xl">
      <div class="flex items-start justify-between gap-3 mb-3">
        <div>
          <h3 class="font-medium">Email — your branding</h3>
          <div class="text-sm text-gray-500">Your logo and display name on every transactional email this account's users receive — welcome, receipts, password resets and the campaign mail you send. Leave it blank and the mail keeps the IncentiveSwift look.</div>
        </div>
        <span class=${'badge ' + ((st.brand && (st.brand.brand_name || st.brand.logo_url)) ? 'badge-green' : 'badge-yellow')}>${(st.brand && (st.brand.brand_name || st.brand.logo_url)) ? 'branded' : 'not branded'}</span>
      </div>
      ${st.brandMsg ? html`<div class=${'text-sm mb-3 ' + (st.brandMsg.ok ? 'text-green-800' : 'text-red-700')}>${st.brandMsg.text}</div>` : null}
      <div class="flex gap-4 items-start flex-wrap">
        <div>
          <div class="text-xs font-medium text-gray-500 mb-1">Logo</div>
          <div style="width:150px;height:88px;border:1px dashed #cbd5e1;border-radius:10px;display:flex;align-items:center;justify-content:center;background:#f8fafc;overflow:hidden">
            ${st.brand && st.brand.logo_url
              ? html`<img id="brand-logo-img" src=${st.brand.logo_url} alt=${st.brand.brand_name || 'Your logo'} style="max-width:100%;max-height:100%"/>`
              : html`<span id="brand-logo-none" class="text-xs text-gray-400">No logo yet</span>`}
          </div>
          <div class="flex gap-2 mt-2">
            <input id="brand-logo-input" type="file" accept="image/png,image/jpeg,image/gif,image/webp" style="display:none"
              onChange=${e => { const f = e.target.files && e.target.files[0]; e.target.value = ''; brandUpload(f); }} />
            <button class="btn btn-sm" id="brand-upload-btn" disabled=${st.brandBusy} onClick=${() => document.getElementById('brand-logo-input').click()}>Upload</button>
            <button class="btn btn-sm btn-red" id="brand-remove-btn" disabled=${st.brandBusy} onClick=${brandRemove}>Remove</button>
          </div>
          <div class="text-xs text-gray-400 mt-1">PNG, JPEG, GIF or WebP · up to 2 MB</div>
        </div>
        <div class="flex-1" style="min-width:240px">
          <div class="mb-3">
            <label class="text-xs font-medium block mb-1 text-gray-500">Brand display name</label>
            <input id="brand-name-input" class="input" maxlength="60" placeholder="e.g. Giraudy Capital" value=${asText(st.brand && st.brand.brand_name)}
              onInput=${e => { st.brand.brand_name = e.target.value; syncPreview(); }} />
          </div>
          <div class="mb-3">
            <label class="text-xs font-medium block mb-1 text-gray-500">Brand colour</label>
            <input id="brand-color-input" class="input" maxlength="9" placeholder="#4f46e5" value=${asText(st.brand && st.brand.brand_color)}
              onInput=${e => { st.brand.brand_color = e.target.value; syncPreview(); }} />
            <div class="text-xs text-gray-400 mt-1">A hex colour such as #4f46e5, used for the rule under your logo.</div>
          </div>
          <button class="btn" id="brand-save-btn" disabled=${st.brandBusy} onClick=${brandSave}>Save branding</button>
        </div>
      </div>
      <div class="mt-5 pt-4" style="border-top:1px solid #e2e8f0">
        <div class="font-medium mb-1">What your recipients see</div>
        <p class="text-xs text-gray-500 mb-3">The header block the app puts at the top of every email this account sends. It follows the fields above as you type; this preview sends nothing and saves nothing.</p>
        <div style="border:1px solid #e2e8f0;border-radius:12px;padding:22px;background:#fff;max-width:560px">
          <div id="bp-header" style=${'display:' + ((st.brand && (asText(st.brand.brand_name).trim() || asText(st.brand.logo_url).trim())) ? 'block' : 'none')}>
            <div style="text-align:center;padding:18px 0 6px">
              <img id="bp-logo" alt=${asText(st.brand && st.brand.brand_name) || 'Your logo'} src=${(st.brand && asText(st.brand.logo_url).trim()) ? asText(st.brand.logo_url) : undefined}
                style=${'max-height:56px;max-width:240px;display:' + (st.brand && asText(st.brand.logo_url).trim() ? 'inline-block' : 'none')} />
              <span id="bp-name" style=${'font:700 20px/1.3 -apple-system,\'Segoe UI\',Roboto,Helvetica,Arial,sans-serif;color:#111827;display:' + ((st.brand && asText(st.brand.brand_name).trim() && !asText(st.brand.logo_url).trim()) ? 'inline-block' : 'none')}>${asText(st.brand && st.brand.brand_name)}</span>
            </div>
            <div id="bp-rule" style=${'border-top:3px solid ' + effColor(st.brand && st.brand.brand_color) + ';margin:0 0 18px'}></div>
          </div>
          <div style="font:14px/1.5 -apple-system,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;color:#111827">Hi Alex — this is a sample of the message body. Only the header above comes from your branding.</div>
        </div>
        <div class="mt-3 flex items-center gap-2 flex-wrap">
          <button class="btn btn-sm" id="brand-preview-btn" disabled=${st.previewBusy} onClick=${brandPreview}>${st.previewBusy ? 'Sending…' : 'Send me a preview email'}</button>
          <span class="text-xs text-gray-400">Mails this sample, with your logo and colour, to your own address.</span>
        </div>
        ${st.previewMsg ? html`<div class=${'text-sm mt-2 ' + (st.previewMsg.ok ? 'text-green-800' : 'text-red-700')}>${st.previewMsg.text}</div>` : null}
        <div class="mt-3 flex items-center gap-2 flex-wrap">
          <button class="btn btn-sm" id="brand-exact-btn" disabled=${st.exactBusy} onClick=${brandExact}>${st.exactBusy ? 'Rendering\u2026' : 'Show the exact email'}</button>
          <span class="text-xs text-gray-400">Renders the real mail body here, straight from the server. Nothing is mailed.</span>
        </div>
        ${st.exactMsg ? html`<div class=${'text-sm mt-2 ' + (st.exactMsg.ok ? 'text-green-800' : 'text-red-700')}>${st.exactMsg.text}</div>` : null}
        ${st.exactHtml ? html`<div class="mt-2">
          <div class="text-xs font-medium text-gray-500 mb-1">Subject: ${st.exactSubject}</div>
          <iframe title="The exact email your customers receive" srcDoc=${st.exactHtml} style="width:100%;max-width:560px;height:420px;border:1px solid #e2e8f0;border-radius:10px;background:#fff"></iframe>
        </div>` : null}
        <div id="bp-blank" class="text-xs text-gray-400 mt-2" style=${(st.brand && (asText(st.brand.brand_name).trim() || asText(st.brand.logo_url).trim())) ? 'display:none' : 'display:block'}>Nothing is set yet, so mail keeps the IncentiveSwift header.</div>
      </div>
    </div>
    ${st.error ? html`<div class="card p-3 text-sm text-red-700" style="background:#fef2f2">${st.error}</div>` : null}
    ${st.removed && !st.error ? html`<div class="card p-3 text-sm text-green-800" style="background:#f0fdf4">Mail server removed — campaign email is now held until you connect a sending provider. Account mail such as sign-in still arrives from IncentiveSwift.</div>` : null}
    ${st.saved && !st.error ? html`<div class="card p-3 text-sm text-green-800" style="background:#f0fdf4">Mail server settings saved.</div>` : null}
    <div class="card p-4 max-w-2xl">
      <div class="flex items-start justify-between gap-3 mb-3">
        <div>
          <h3 class="font-medium">Email — your mail server</h3>
          <div class="text-sm text-gray-500">Your campaigns' email goes out through this server with your own credentials and your own from address. Campaign email goes out ONLY through your own server. With none connected, campaign email is held (not sent) — it never goes out from the shared IncentiveSwift sender. Account mail such as sign-in and password links still arrives from IncentiveSwift.</div>
        </div>
        <span class=${'badge ' + (asText(st.mail.smtp_password) ? 'badge-green' : 'badge-yellow')}>${asText(st.mail.smtp_password) ? 'password saved' : 'no password'}</span>
      </div>
      <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
        ${field('Mail server host', 'smtp_host', 'text', 'smtp.example.com')}
        ${field('Port', 'smtp_port', 'number', '587')}
        ${field('Username', 'smtp_username', 'text', 'postmaster@example.com')}
        ${field('Password', 'smtp_password', 'password', '')}
        ${field('From address', 'smtp_from_email', 'email', 'noreply@example.com')}
        ${field('From name (optional)', 'smtp_from_name', 'text', 'Acme Rewards')}
        ${field('Email sent per hour (whole workspace, 0 = default)', 'email_hourly_cap', 'number', '300')}
        ${field('Emails per hour to one address (0 = default)', 'email_recipient_hourly_cap', 'number', '5')}
      </div>
      <div class="text-xs text-gray-500 mt-2">Campaign email is throttled twice: how many messages the whole workspace may send in an hour, and how many one address may receive. A message over either cap is held and sent later — never resent twice. Leave a box empty for the default (300 an hour; 5 to one address).</div>
      <div class="flex items-center gap-2 mt-4 flex-wrap">
        <button class="btn" disabled=${st.saving} onClick=${save}>${st.saving ? 'Saving...' : 'Save'}</button>
        <button class="btn btn-outline" disabled=${st.testing} onClick=${testSend}>${st.testing ? 'Sending...' : 'Send test email'}</button>
        <button class="btn btn-outline" disabled=${st.removing} onClick=${removeMailServer}>${st.removing ? 'Removing...' : 'Remove mail server'}</button>
        ${dirty ? html`<span class="text-xs" style="color:#b45309">You have unsaved changes — the test uses the SAVED settings.</span>` : null}
      </div>
      <div class="text-xs text-gray-400 mt-2">The password box shows dots when a password is saved. Save with the box untouched to keep it; type a new one to replace it. The test sends one message to your own account address through the saved server. Press Remove mail server to delete this account's mail server — every mail after that goes out through the platform mail service.</div>
      ${st.test ? html`<div class="mt-3 p-3 rounded text-sm" style=${st.test.success ? 'background:#f0fdf4;color:#166534' : 'background:#fffbeb;color:#92400e'}>
        ${st.test.success
          ? html`<div><strong>Sent.</strong> ${st.test.detail} <span class="text-xs">(to ${st.test.to})</span></div>`
          : html`<div><strong>Not sent.</strong> ${st.test.detail}</div>`}
      </div>` : null}
    </div>
    <div class="card p-4 max-w-2xl">
      <h3 class="font-medium mb-2">Company signature</h3>
      <div class="text-sm text-gray-500 mb-3">Five plain fields printed under your logo on every message this account sends — welcome mail, receipts, password resets and the campaign mail you send. Each mailbox can use this default, write its own, or send without one.</div>
      <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
        <div><label class="text-xs font-medium text-gray-500 mb-1 block">Full name</label>
          <input id="sig-full-name" class="input" maxlength="120" placeholder="e.g. Dana Reed" value=${asText(st.sig.full_name)} onInput=${e => { st.sig.full_name = e.target.value; }} /></div>
        <div><label class="text-xs font-medium text-gray-500 mb-1 block">Job title</label>
          <input id="sig-job-title" class="input" maxlength="120" placeholder="e.g. Owner" value=${asText(st.sig.job_title)} onInput=${e => { st.sig.job_title = e.target.value; }} /></div>
        <div><label class="text-xs font-medium text-gray-500 mb-1 block">Company</label>
          <input id="sig-company" class="input" maxlength="120" placeholder="e.g. Acme Rewards" value=${asText(st.sig.company)} onInput=${e => { st.sig.company = e.target.value; }} /></div>
        <div><label class="text-xs font-medium text-gray-500 mb-1 block">Phone</label>
          <input id="sig-phone" class="input" maxlength="120" placeholder="e.g. +1 555 010 1234" value=${asText(st.sig.phone)} onInput=${e => { st.sig.phone = e.target.value; }} /></div>
        <div class="md:col-span-2"><label class="text-xs font-medium text-gray-500 mb-1 block">A line</label>
          <input id="sig-line" class="input" maxlength="160" placeholder="e.g. Miami - Mon-Fri" value=${asText(st.sig.line)} onInput=${e => { st.sig.line = e.target.value; }} /></div>
      </div>
      <div class="flex items-center gap-2 mt-4 flex-wrap">
        <button class="btn" id="sig-save" disabled=${st.sigBusy} onClick=${saveSignature}>${st.sigBusy ? 'Saving...' : 'Save signature'}</button>
        ${st.sigMsg ? html`<span class=${'text-xs ' + (st.sigMsg.ok ? 'text-green-700' : 'text-red-700')}>${st.sigMsg.text}</span>` : null}
      </div>
    </div>
    <div class="card p-4 max-w-2xl">
      <h3 class="font-medium mb-2">All tenant settings</h3>
      <div class="text-sm text-gray-500 mb-2">Every key/value stored for this account. Mail credentials are shown masked.</div>
      <div class="space-y-2">
        ${(st.rows || []).map(r => html`<div class="flex items-center justify-between py-2 border-b">
          <span class="text-sm font-medium">${r.key}</span>
          <span class="text-sm text-gray-500">${asText(r.value)}</span>
        </div>`)}
      </div>
      ${!(st.rows || []).length ? html`<div class="text-gray-400 text-sm py-4">No settings configured</div>` : null}
    </div>
  </div>`;
};

// ---- EMAIL TEMPLATES (Admin Only) ----

const SiteConfigView = () => {
  const st = viewState('siteConfig', { data: null, loaded: false, saving: false, status: '',
    // The industry registry (kanban t_a08c2926). `industries` is the platform-wide list; the table
    // that renders it is the screen `PUT|DELETE /api/v1/admin/industries/:id` never had —
    // before this card the only control was the Operator Console's API exerciser, where the id had
    // to be typed in by hand.
    industries: [], indLoaded: false, indStatus: '', renamingId: null, renameVal: '', newInd: '' });
  const load = async () => { try { st.data = await API.get('/admin/site'); } catch(e) { st.data = null; } st.loaded = true; renderApp(); };
  if (!st.loaded) { load(); }
  // GET /api/v1/admin/industries answers `{industries:[{id,name,slug,description,icon,is_active,
  // sort_order,...}]}` — INCLUDING inactive rows, which is what makes a deactivated industry findable
  // (and restorable) at all. A failed read says so instead of painting an empty registry.
  const loadIndustries = async () => {
    try { const d = await API.get('/admin/industries'); st.industries = (d && d.industries) || []; }
    catch (e) { st.indStatus = 'Could not load industries: ' + e.message; }
    st.indLoaded = true; renderApp();
  };
  if (!st.indLoaded) { st.indLoaded = true; loadIndustries(); }
  const startRename = (ind) => { st.renamingId = ind.id; st.renameVal = ind.name; st.indStatus = ''; renderApp(); };
  // PUT /api/v1/admin/industries/:id — the SLUG IS SENT EXPLICITLY. The handler rebuilds the slug
  // from the name whenever `slug` is absent, and industries auto-sync with template categories BY
  // SLUG: a rename that did not carry the slug would silently re-key the industry and break every
  // account dashboard assigned to the old one.
  const saveIndustry = async (ind) => {
    const name = (st.renameVal || '').trim();
    if (!name) { st.indStatus = 'Could not rename: a name is required.'; renderApp(); return; }
    try {
      const d = await API.put('/admin/industries/' + ind.id, { name, slug: ind.slug });
      st.indStatus = 'Renamed to ' + ((d && d.industry && d.industry.name) || name) + '.';
      st.renamingId = null; loadIndustries();
    } catch (e) { st.indStatus = 'Could not rename: ' + e.message; renderApp(); }
  };
  // DELETE is a SOFT delete: the row stays with is_active = false, so the response's 200 is not the
  // proof — the reloaded list is. The row is painted with its state for exactly that reason.
  const retireIndustry = async (ind) => {
    if (!confirm('Deactivate "' + ind.name + '"? It stops being offered to new accounts. Accounts that already hold it keep it.')) return;
    try { await API.del('/admin/industries/' + ind.id); st.indStatus = 'Deactivated ' + ind.name + '.'; loadIndustries(); }
    catch (e) { st.indStatus = 'Could not deactivate: ' + e.message; renderApp(); }
  };
  // Restore goes through the SAME PUT, with the stored slug so the re-key trap above cannot fire.
  const restoreIndustry = async (ind) => {
    try { await API.put('/admin/industries/' + ind.id, { name: ind.name, slug: ind.slug, is_active: true });
      st.indStatus = 'Restored ' + ind.name + '.'; loadIndustries(); }
    catch (e) { st.indStatus = 'Could not restore: ' + e.message; renderApp(); }
  };
  const createIndustry = async () => {
    const name = (st.newInd || '').trim();
    if (!name) { st.indStatus = 'Could not add: a name is required.'; renderApp(); return; }
    try { const d = await API.post('/admin/industries', { name });
      st.newInd = ''; st.indStatus = 'Added ' + ((d && d.industry && d.industry.name) || name) + '.';
      loadIndustries(); }
    catch (e) { st.indStatus = 'Could not add: ' + e.message; renderApp(); }
  };
  const set = (k, v) => { st.data[k] = v; renderApp(); };
  const sethp = (k, v) => { if (!st.data.homepage) st.data.homepage = {}; st.data.homepage[k] = v; renderApp(); };
  const save = async () => {
    if (!st.data) return;
    st.saving = true; st.status = 'Saving...'; renderApp();
    try {
      const body = { ...st.data };
      body.homepage = st.data.homepage || {};
      await API.put('/admin/site', body);
      st.status = 'Saved! Pages materialize on the host within 5 minutes.';
    } catch(e) { st.status = 'Error saving: ' + e.message; }
    st.saving = false; renderApp();
  };
  const d = st.data;
  const field = (k, label, ta) => html`<div class="mb-3"><label class="block text-xs font-medium text-gray-600 mb-1">${label}</label>${ta
    ? html`<textarea class="input" rows="3" value=${d[k]||''} onInput=${e => set(k, e.target.value)}></textarea>`
    : html`<input class="input" value=${d[k]||''} onInput=${e => set(k, e.target.value)} />`}</div>`;
  const hpfield = (k, label, ta) => html`<div class="mb-3"><label class="block text-xs font-medium text-gray-600 mb-1">${label}</label>${ta
    ? html`<textarea class="input" rows="3" value=${(d.homepage||{})[k]||''} onInput=${e => sethp(k, e.target.value)}></textarea>`
    : html`<input class="input" value=${(d.homepage||{})[k]||''} onInput=${e => sethp(k, e.target.value)} />`}</div>`;
  if (!st.loaded) return html`<div class="card"><p class="text-gray-500 text-sm">Loading site configuration...</p></div>`;
  if (!d) return html`<div class="card"><p class="text-red-500">Site configuration not available.</p></div>`;
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Site Config</h2><p class="text-sm text-gray-500">SEO, analytics, homepage & legal content</p></div>
      <button class="bg-blue-600 text-white px-4 py-2 rounded text-sm" onClick=${save}>${st.saving ? 'Saving...' : 'Save Site Configuration'}</button>
    </div>
    ${st.status ? html`<div class="text-sm mb-3 ${st.status.startsWith('Error') ? 'text-red-600' : 'text-green-600'}">${st.status}</div>` : null}
    <div class="card"><h3 class="font-semibold mb-3">🔍 SEO & Meta</h3>
      ${field('title','Page Title')}${field('description','Meta Description',1)}${field('keywords','Keywords',1)}
      ${field('canonical_url','Canonical URL')}${field('og_title','OG Title')}${field('og_description','OG Description',1)}
      ${field('og_image_url','OG Image URL')}${field('favicon_url','Favicon URL')}
    </div>
    <div class="card"><h3 class="font-semibold mb-3">📊 Analytics & Tracking</h3>
      ${field('ga_id','Google Analytics ID')}${field('gtm_id','Google Tag Manager ID')}
      ${field('head_scripts','Head Scripts',1)}${field('body_scripts','Body Scripts',1)}
    </div>
    <div class="card"><h3 class="font-semibold mb-3">🏠 Homepage</h3>
      ${hpfield('logo_text','Logo Text')}${hpfield('headline','Headline',1)}
      ${hpfield('subheadline','Subheadline',1)}${hpfield('button_text','CTA Button')}${hpfield('secondary_button_text','Secondary Button')}
    </div>
    <div class="card"><h3 class="font-semibold mb-3">⚖️ Legal Pages</h3>
      <p class="text-xs text-gray-400 mb-2">Rendered at /terms.html, /privacy.html, /refunds.html</p>
      ${field('legal_tos','Terms of Service',1)}${field('legal_privacy','Privacy Policy',1)}${field('legal_refunds','Refund & Cancellation Policy',1)}
    </div>
    <div class="card"><h3 class="font-semibold mb-3">📋 Structured Data</h3>
      ${field('schema_json','Schema.org JSON',1)}
    </div>
    <!-- Industries (kanban t_a08c2926) — the registry screen for PUT|DELETE /api/v1/admin/industries/:id.
         Lives on this screen because the registry is PLATFORM-WIDE (admin_list_industries returns every
         row, active or not), which is exactly what an operator screen is for. Read the state of a row
         after every write: DELETE is a soft delete, so a green 200 with the row still listed Active
         would be a lie the screen told itself. -->
    <div class="card"><h3 class="font-semibold mb-3">🏭 Industries</h3>
      <p class="text-xs text-gray-500 mb-2">The industry registry behind every account's dashboards and the template categories it syncs with (matched by slug). Deactivating an industry stops it being offered to new accounts; accounts that already hold it keep it.</p>
      ${st.indStatus ? html`<div class="text-sm mb-2 ${st.indStatus.startsWith('Could not') ? 'text-red-600' : 'text-green-600'}">${st.indStatus}</div>` : null}
      ${!st.indLoaded
        ? html`<div class="text-sm text-gray-400 py-2">Loading industries…</div>`
        : html`<div class="divide-y">
            ${st.industries.map(ind => html`<div class="py-2 flex items-center justify-between gap-3" data-industry-id=${ind.id} data-industry-slug=${ind.slug} data-industry-active=${ind.is_active ? '1' : '0'}>
              <div class="min-w-0">
                ${st.renamingId === ind.id ? html`<div class="flex items-center gap-2">
                    <input class="input" aria-label=${'New name for ' + ind.name} value=${st.renameVal} onInput=${e => { st.renameVal = e.target.value; renderApp(); }} />
                    <button class="text-blue-600 text-sm" onClick=${() => saveIndustry(ind)}>Save</button>
                    <button class="text-gray-500 text-sm" onClick=${() => { st.renamingId = null; renderApp(); }}>Cancel</button>
                  </div>`
                  : html`<div class="text-sm font-medium">${ind.name} <span class="text-xs text-gray-400 font-mono">${ind.slug}</span></div>`}
                <div class="text-xs ${ind.is_active ? 'text-gray-400' : 'text-amber-600'}">${ind.is_active ? 'Active' : 'Deactivated'} · sort order ${ind.sort_order}</div>
              </div>
              <div class="flex gap-3 shrink-0">
                ${st.renamingId === ind.id ? null : html`<button class="text-blue-600 text-sm" onClick=${() => startRename(ind)}>Rename</button>`}
                ${ind.is_active
                  ? html`<button class="text-red-600 text-sm" onClick=${() => retireIndustry(ind)}>Deactivate</button>`
                  : html`<button class="text-green-600 text-sm" onClick=${() => restoreIndustry(ind)}>Restore</button>`}
              </div>
            </div>`)}
            ${!st.industries.length ? html`<div class="text-sm text-gray-400 py-3">The registry is empty.</div>` : null}
          </div>`}
      <div class="flex items-end gap-2 mt-3 pt-3 border-t">
        <div class="flex-1"><label class="block text-xs font-medium text-gray-600 mb-1">Add an industry</label>
          <input class="input" placeholder="e.g. Salons" value=${st.newInd} onInput=${e => { st.newInd = e.target.value; renderApp(); }} /></div>
        <button class="bg-blue-600 text-white px-3 py-2 rounded text-sm" onClick=${createIndustry}>Add</button>
      </div>
    </div>
  </div>`;
};

// ---- SUPPORT TICKETS ----

register({
  nav: [
  {
    "order": 22,
    "id": "api-keys",
    "label": "API Keys",
    "icon": "\ud83d\udd11"
  },
  {
    "order": 23,
    "id": "site-config",
    "label": "Site Config",
    "icon": "\ud83c\udf10",
    "adminOnly": true
  },
  {
    "order": 24,
    "id": "settings",
    "label": "Settings",
    "icon": "\u2699"
  }
],
  views: { 'api-keys': ApiKeysView, 'site-config': SiteConfigView, 'settings': SettingsView },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "api-keys": { title: "API Keys", desc: "Keys that let other tools call IncentiveSwift for you. Treat them like passwords.", actions: ["Create a key", "Revoke one you no longer use"] , guideHref: '/admin-guide.html#api-keys' },
  "settings": { title: "Settings", desc: "This account's own settings: the mail server its outgoing mail goes through \u2014 host, port, credentials and from-address, with a Test button that sends one message \u2014 and the Email Branding card that puts your own logo, brand name and colour on the transactional email this account sends. Saving branding writes the name and colour; the logo is uploaded on its own and a new upload replaces the old one. The preview button, Send me a preview email, mails a sample of your own branded mail to the address you sign in with, so you see exactly what a customer receives, and a reserved test address cannot receive it, so no preview is sent and the card tells you why.", actions: ["Review the saved mail server", "Send one test message", "Upload a logo and set a brand name and colour", "Send yourself a preview, or press Show the exact email to render the real message body on the page straight from the server \u2014 nothing is mailed"] , guideHref: '/admin-guide.html#settings' },
  "site-config": { title: "Site Config", desc: "Operator settings for how this deployment behaves (operators only), plus the platform-wide Industry registry: add an industry, rename one, deactivate one that is no longer offered to new accounts, or restore one.", actions: ["Review the settings", "Rename, deactivate or restore an industry"] , guideHref: '/admin-guide.html#site-config' }
});
