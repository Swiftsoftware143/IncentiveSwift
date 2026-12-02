/* IncentiveSwift admin console — module `profile`.
 *
 * Screens owned here: profile.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, S, html, renderApp, viewState, register } from '../core.js';

/* ── kanban t_4fcbe895 — PROFILE ────────────────────────────────────────────────────────────────
   David: "there is no user profile, so he cannot change his password". The backend already existed
   (GET /api/v1/auth/me, PUT /api/v1/auth/profile, PUT /api/v1/auth/password) plus the new
   /api/v1/auth/avatar pair; this is the screen that calls it. /auth/me is re-read every time the
   screen is opened, so what the form shows is what the server holds — never a stale copy kept in
   the page.

   The picture is posted as multipart and therefore NOT through API.post(): that helper forces
   `Content-Type: application/json`, which would destroy the multipart boundary the browser
   generates for a FormData body. The cap below is the server's own limit, from src/image_store.rs
   (the 2 MB envelope minus its multipart headroom), so the picker and the server refuse the SAME
   files. */
const AVATAR_MAX_BYTES = 2031616;


const ProfileView = () => {
  const st = viewState('profile', {
    me: null, err: null, saving: false, saved: '', savedErr: false,
    nameDraft: null, companyDraft: null, usernameDraft: null,
    avMsg: '', avKind: 'info', pwMsg: '', pwKind: 'info',
    np: '', np2: '', cp: '',
    // Sign out every other device (2026-11-01): the sentence the server hands back, and the busy
    // flag for the one button. The 401 here is a real refusal, so it lands in this message and
    // never in the global "session expired" path.
    soMsg: '', soKind: 'info', soBusy: false,
    // Sign-in address change (kanban t_6b2702e3): the typed address, and the sentence the server
    // hands back after a request. `delivered:false` means the address is a reserved test address,
    // so the message says "no mail was sent" rather than "check your inbox".
    newEmail: '', mailMsg: '', mailKind: 'info', mailBusy: false,
    // Close my account (cron 2026-11-15): POST /api/v1/auth/close-account has been mounted and
    // documented since migration zz_is27 - it re-verifies the password, demands the word CLOSE,
    // records closed_at, clears the password hash, bumps session_epoch and retires every API key -
    // but NO console screen called it, so a customer's only route out was asking support to DELETE
    // the row (which CASCADEs campaigns, the loyalty journal and the ledger). A closure is a STATE.
    clPw: '', clConfirm: '', clBusy: false, clDone: false, clMsg: '', clKind: 'info',
    // Erase my account and data (2026-11-24): the destructive twin of close. Same gates — the
    // password re-verified and the word DELETE — but it DELETES the account row (every FK
    // CASCADEs) instead of setting closed_at. Billing documents are kept (detached) for tax, and
    // one erasure audit row remains.
    erPw: '', erConfirm: '', erBusy: false, erDone: false, erMsg: '', erKind: 'info',
    // Danger-zone dialog open flags — one per action, never both.
    dzClose: false, dzErase: false,
    // Download my data (2026-11-15): GET /api/v1/account/export hands the whole workspace back as
    // one JSON file. The button streams it to the browser's own download, so the console never
    // holds the document in memory.
    dlBusy: false, dlMsg: '', dlKind: 'info',
  });

  // ONE reader of the profile: /auth/me. It also feeds the sidebar header (`S.me`), so the name,
  // the picture and the tier painted there come from the same response this form renders.
  const load = () => {
    API.get('/auth/me').then(d => {
      const u = (d && d.user) || null;
      st.me = u; st.err = null;
      if (u) { S.me = u; st.nameDraft = u.name || ''; st.companyDraft = u.company || ''; st.usernameDraft = u.username || ''; }
      renderApp();
    }).catch(e => { st.err = e.message; renderApp(); });
  };
  if (!st._loaded) { st._loaded = true; load(); }

  const me = st.me || S.me || {};
  const avMsgStyle = 'margin-left:8px;font-size:12px;color:' +
    (st.avKind === 'err' ? '#dc2626' : (st.avKind === 'ok' ? '#059669' : '#64748b'));
  const pwMsgStyle = 'margin-left:8px;font-size:12px;color:' +
    (st.pwKind === 'err' ? '#dc2626' : (st.pwKind === 'ok' ? '#059669' : '#64748b'));
  const mailMsgStyle = 'margin-left:8px;font-size:12px;color:' +
    (st.mailKind === 'err' ? '#dc2626' : (st.mailKind === 'ok' ? '#059669' : '#64748b'));

  const saveProfile = async () => {
    const n = String(st.nameDraft == null ? (me.name || '') : st.nameDraft).trim();
    const c = String(st.companyDraft == null ? (me.company || '') : st.companyDraft).trim();
    // Username travels with the same PUT: the backend has accepted it since the fleet profile
    // port (accounts.username, COALESCE'd so a blank CLEARS it), /auth/me returns it, and the
    // customer dashboard already edits it — the console did not render a field for it.
    const un = String(st.usernameDraft == null ? (me.username || '') : st.usernameDraft).trim();
    if (!n) { st.savedErr = true; st.saved = 'Enter your name'; renderApp(); return; }
    st.saving = true; st.saved = ''; renderApp();
    try {
      // The response carries the saved row back (same shape as /auth/me), so the form and the
      // header repaint from what the SERVER stored rather than from what was typed.
      const d = await API.put('/auth/profile', { name: n, company: c, username: un });
      const u = (d && d.user) || null;
      const next = u || Object.assign({}, me, { name: n, company: c, username: un });
      st.me = next; S.me = next;
      st.nameDraft = next.name || ''; st.companyDraft = next.company || ''; st.usernameDraft = next.username || '';
      API.setAuth(API.token, Object.assign({}, API.user || {}, { name: next.name || '', company: next.company || '' }));
      st.savedErr = false; st.saved = 'Saved';
    } catch (e) { st.savedErr = true; st.saved = e.message || 'Could not save'; }
    st.saving = false; renderApp();
  };

  // A customer who changes company, or whose domain changes, has no way to move their SIGN-IN
  // address: the field above is read-only. Two sibling apps (FunnelSwift, WorkflowSwift) already
  // ship the two-arm flow, so this is the same contract, not a new one — POST the new address, the
  // server mails a link to it, and `accounts.email` moves only when that link is opened. Nothing is
  // disabled while a request is pending: the customer can retype and resend, and the server retires
  // the previous link when it does.
  const requestEmailChange = async () => {
    const v = String(st.newEmail || '').trim();
    const cur = String(me.email || '').toLowerCase();
    if (!v) { st.mailKind = 'err'; st.mailMsg = 'Enter the address you want to sign in with'; renderApp(); return; }
    if (v.toLowerCase() === cur) { st.mailKind = 'err'; st.mailMsg = 'That is already your sign-in address'; renderApp(); return; }
    st.mailBusy = true; st.mailKind = 'info'; st.mailMsg = 'Sending…'; renderApp();
    try {
      const d = await API.post('/auth/email-change', { new_email: v });
      // `delivered:false` is the reserved-test-address arm: the request was recorded but no mail
      // was sent. That is information, not a success — colour it neutral and say so.
      st.mailKind = (d && d.delivered === false) ? 'info' : 'ok';
      st.mailMsg = (d && d.message) || 'Check the new address for a confirmation link.';
      if (!d || d.delivered !== false) st.newEmail = '';
    } catch (e) { st.mailKind = 'err'; st.mailMsg = e.message || 'Could not send the confirmation link'; }
    st.mailBusy = false; renderApp();
  };

  const uploadAvatar = async () => {
    const inp = document.getElementById('pf-file');
    const f = inp && inp.files ? inp.files[0] : null;
    if (!f) { st.avKind = 'err'; st.avMsg = 'Choose an image first'; renderApp(); return; }
    if (f.size > AVATAR_MAX_BYTES) { st.avKind = 'err'; st.avMsg = 'That image is too large — 2 MB maximum'; renderApp(); return; }
    st.avKind = 'info'; st.avMsg = 'Uploading…'; renderApp();
    const fd = new FormData();
    fd.append('file', f);
    try {
      const r = await fetch(window.location.origin + '/api/v1/auth/avatar', {
        method: 'POST', headers: { 'Authorization': 'Bearer ' + API.token }, body: fd,
      });
      const t = await r.text();
      let d = null; try { d = JSON.parse(t); } catch (x) {}
      if (!r.ok) throw new Error((d && (d.error || d.message)) || ('Error ' + r.status));
      if (inp) inp.value = '';
      st.avKind = 'ok'; st.avMsg = 'Picture updated';
      load();   // re-read /auth/me so the picture's URL (and its cache stamp) come from the server
      return;
    } catch (e) { st.avKind = 'err'; st.avMsg = e.message || 'Upload failed'; }
    renderApp();
  };

  // The REMOVAL twin of uploadAvatar (kanban t_0358054d). The upload only ever REPLACES the row
  // (`ON CONFLICT (user_id) DO UPDATE` on the server), so before this control existed a picture
  // could be swapped for another one but never taken down: an operator who wanted their initials
  // back had no way to ask. The account's own email-branding logo has had its own Remove button
  // since it shipped; the profile did not. It is an authenticated DELETE on the caller's OWN
  // account — there is no id in the path to spoof — and it is idempotent on the server, so a second
  // press is a no-op rather than an error.
  const removeAvatar = async () => {
    if (!me.avatar_url) { st.avKind = 'err'; st.avMsg = 'There is no picture to remove'; renderApp(); return; }
    if (!window.confirm('Remove your profile picture?')) return;
    st.avKind = 'info'; st.avMsg = 'Removing…'; renderApp();
    try {
      const r = await fetch(window.location.origin + '/api/v1/auth/avatar', {
        method: 'DELETE', headers: { 'Authorization': 'Bearer ' + API.token },
      });
      const t = await r.text();
      let d = null; try { d = JSON.parse(t); } catch (x) {}
      if (!r.ok) throw new Error((d && (d.error || d.message)) || ('Error ' + r.status));
      st.avKind = 'ok'; st.avMsg = 'Picture removed';
      // `avatar_url` is DERIVED from the user_avatars row by /auth/me, so the screen re-reads it
      // instead of guessing: the initials placeholder comes back and this very button is painted
      // away again (the render below is what reveals/withdraws it), in place, with no tab reopen.
      await load();
      return;
    } catch (e) { st.avKind = 'err'; st.avMsg = e.message || 'Remove failed'; }
    renderApp();
  };

  // The whole workspace as one file (2026-11-15). GET /api/v1/account/export is scoped by this
  // session's account, so there is nothing to type and nothing to choose: the button is the whole
  // interaction. The name the server puts on the file wins when it sends one.
  const downloadMyData = async () => {
    st.dlBusy = true; st.dlKind = 'info'; st.dlMsg = 'Preparing your copy…'; renderApp();
    try {
      const r = await fetch(window.location.origin + '/api/v1/account/export', {
        headers: { 'Authorization': 'Bearer ' + API.token },
      });
      if (!r.ok) {
        let d = null; try { d = await r.json(); } catch (x) {}
        throw new Error((d && (d.error || d.message)) || ('Error ' + r.status));
      }
      const blob = await r.blob();
      const cd = r.headers.get('Content-Disposition') || '';
      const m = cd.match(/filename="([^"]+)"/);
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url; a.download = (m && m[1]) || 'incentiveswift-account.json';
      document.body.appendChild(a); a.click(); a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 4000);
      const kb = Math.max(1, Math.round(blob.size / 1024));
      st.dlKind = 'ok'; st.dlMsg = 'Your copy downloaded (' + kb + ' KB).';
    } catch (e) {
      st.dlKind = 'err'; st.dlMsg = 'Could not build your copy: ' + (e.message || e);
    }
    st.dlBusy = false; renderApp();
  };

  const closeAccount = async () => {
    st.clBusy = true; st.clMsg = ''; st.clKind = 'info'; renderApp();
    try {
      const d = await API.post('/auth/close-account', { password: (st.clPw || ''), confirm: ((st.clConfirm || '') + '').trim() });
      st.clDone = true; st.clBusy = false; st.dzClose = false;
      st.clMsg = (d && d.message) || 'Your account is closed.'; st.clKind = 'ok';
      renderApp();
      // The closure bumped session_epoch, so the token this tab holds is dead: leave for sign-in
      // rather than keep a shell that answers 401 on every screen.
      setTimeout(() => { API.logout(); S.sessionEnded = true; S.view = 'dashboard'; renderApp(); }, 1600);
    } catch (e) {
      st.clBusy = false; st.clMsg = (e && e.message) || 'Could not close the account'; st.clKind = 'err'; renderApp();
    }
  };

  // The destructive twin of closeAccount (2026-11-24). Same shape — the password re-verified and
  // the word DELETE — but the account row is DELETED (every FK CASCADEs) instead of marked closed.
  // The dialog already made them type the password and DELETE and press a disabled-until-both
  // button, so there is no second window.confirm here; the server re-checks all of it regardless.
  const eraseAccount = async () => {
    st.erBusy = true; st.erMsg = ''; st.erKind = 'info'; renderApp();
    try {
      const d = await API.post('/auth/erase-data', { password: (st.erPw || ''), confirm: ((st.erConfirm || '') + '').trim() });
      st.erDone = true; st.erBusy = false; st.dzErase = false;
      st.erMsg = (d && d.message) || 'Your account and data are erased.'; st.erKind = 'ok';
      renderApp();
      // The account row is gone, so the token in hand is dead: leave for a plain sign-out screen.
      setTimeout(() => { API.logout(); S.sessionEnded = true; S.view = 'dashboard'; renderApp(); }, 1600);
    } catch (e) {
      st.erBusy = false; st.erMsg = (e && e.message) || 'Could not erase the account'; st.erKind = 'err'; renderApp();
    }
  };
  // The NEW password and its confirmation first, the CURRENT password UNDERNEATH as the check,
  // then Save — the order the fleet profile contract specifies.
  const changePw = async () => {
    const np = st.np || '', np2 = st.np2 || '', cp = st.cp || '';
    if (np.length < 8) { st.pwKind = 'err'; st.pwMsg = 'The new password must be at least 8 characters'; renderApp(); return; }
    if (np !== np2) { st.pwKind = 'err'; st.pwMsg = 'The two new passwords do not match'; renderApp(); return; }
    if (!cp) { st.pwKind = 'err'; st.pwMsg = 'Enter your current password to confirm'; renderApp(); return; }
    st.pwKind = 'info'; st.pwMsg = 'Saving…'; renderApp();
    try {
      const d = await API.put('/auth/password', { current_password: cp, new_password: np });
      // A password change moves the account's session line, so the token in hand dies with it.
      // The route now mints a FRESH token for the tab that pressed the button (cron 2026-11-06);
      // adopt it exactly as "Sign out every other device" below already does, or this screen says
      // "Password changed" while every panel behind it answers 401 until the customer signs in again.
      if (d && d.token) API.setAuth(d.token, API.user || {});
      st.np = ''; st.np2 = ''; st.cp = '';
      st.pwKind = 'ok'; st.pwMsg = 'Password changed';
    } catch (e) { st.pwKind = 'err'; st.pwMsg = e.message || 'Could not change the password'; }
    renderApp();
  };

  // Ends every OTHER signed-in device on this account and ADOPTS the fresh token the server
  // returns, so the tab the customer pressed from stays signed in. Before this the only way to
  // end an old session was to change a password you already knew.
  const signOutOthers = async () => {
    st.soBusy = true; st.soKind = 'info'; st.soMsg = 'Signing out…'; renderApp();
    try {
      const d = await API.post('/auth/logout-all');
      if (d && d.token) API.setAuth(d.token, API.user || {});
      st.soKind = 'ok'; st.soMsg = (d && d.message) || 'Every other device has been signed out.';
    } catch (e) { st.soKind = 'err'; st.soMsg = e.message || 'Could not sign the other devices out'; }
    st.soBusy = false; renderApp();
  };

  const initial = (String(me.name || me.email || '?') + '?').charAt(0).toUpperCase();

  return html`<div>
    <h2 class="text-xl font-bold mb-2">Profile</h2>
    <p class="text-sm text-gray-500 mb-4">Your name, company, picture and the password you sign in with.</p>
    ${st.err ? html`<div class="card">
      <p class="text-red-600 text-sm">Could not load your profile: ${st.err}</p>
      <button class="btn btn-outline btn-sm mt-3" onClick=${load}>Retry</button></div>` : null}
    ${!st.me && !st.err ? html`<div class="card text-sm text-gray-500">Loading…</div>` : html`
    <div class="card">
      <h3 class="text-base font-semibold mb-3">Profile picture</h3>
      <div class="flex items-center gap-4 flex-wrap">
        ${me.avatar_url
          ? html`<img class="uav" style="width:72px;height:72px;border-radius:50%" src=${me.avatar_url} alt="" />`
          : html`<span class="uav-ph" style="width:72px;height:72px;font-size:28px">${initial}</span>`}
        <div>
          <input type="file" id="pf-file" accept="image/png,image/jpeg,image/gif,image/webp" style="font-size:12px" />
          <p class="text-xs text-gray-400" style="margin:4px 0 6px">PNG, JPEG, GIF or WebP, up to 2 MB.</p>
          <button class="btn btn-sm" onClick=${uploadAvatar}>Upload picture</button>
          ${me.avatar_url ? html`<button class="btn btn-sm" style="margin-left:6px" onClick=${removeAvatar}>Remove picture</button>` : null}
          <span style=${avMsgStyle}>${st.avMsg}</span>
        </div>
      </div>
    </div>
    <div class="card">
      <h3 class="text-base font-semibold mb-3">Your details</h3>
      <div class="mb-3">
        <label class="block text-sm font-medium text-gray-600 mb-1" for="pf-name">Name</label>
        <input class="input" id="pf-name" value=${st.nameDraft == null ? (me.name || '') : st.nameDraft} onInput=${e => { st.nameDraft = e.target.value; }} placeholder="Your name" />
      </div>
      <div class="mb-3">
        <label class="block text-sm font-medium text-gray-600 mb-1" for="pf-user">Username</label>
        <input class="input" id="pf-user" maxlength="255" value=${st.usernameDraft == null ? (me.username || '') : st.usernameDraft} onInput=${e => { st.usernameDraft = e.target.value; }} placeholder="Optional" />
        <p class="text-xs text-gray-400" style="margin-top:4px">Optional. A short name the console can show in place of your full name. Clear it to remove it.</p>
      </div>
      <div class="mb-3">
        <label class="block text-sm font-medium text-gray-600 mb-1" for="pf-co">Company</label>
        <input class="input" id="pf-co" value=${st.companyDraft == null ? (me.company || '') : st.companyDraft} onInput=${e => { st.companyDraft = e.target.value; }} placeholder="Your company" />
      </div>
      <div class="mb-3">
        <label class="block text-sm font-medium text-gray-600 mb-1" for="pf-email">Email</label>
        <input class="input" id="pf-email" value=${me.email || ''} disabled style="background:#f8fafc;color:#94a3b8" />
        <p class="text-xs text-gray-400" style="margin-top:4px">This is the address you sign in with.</p>
        <div style="margin-top:10px;padding-top:10px;border-top:1px solid #e5e7eb">
          <label class="block text-sm font-medium text-gray-600 mb-1" for="pf-newmail">Change sign-in email</label>
          <input class="input" id="pf-newmail" type="email" autocomplete="email" value=${st.newEmail || ''} onInput=${e => { st.newEmail = e.target.value; }} placeholder="you@yourcompany.com" />
          <p class="text-xs text-gray-400" style="margin:4px 0 6px">We send a confirmation link to the NEW address. Nothing changes until you open it — your current address keeps working.</p>
          <button class="btn btn-sm" onClick=${requestEmailChange} disabled=${st.mailBusy}>${st.mailBusy ? 'Sending…' : 'Send confirmation link'}</button>
          <span style=${mailMsgStyle}>${st.mailMsg}</span>
        </div>
      </div>
      <button class="btn" onClick=${saveProfile} disabled=${st.saving}>${st.saving ? 'Saving…' : 'Save'}</button>
      <span style=${'margin-left:8px;font-size:12px;color:' + (st.savedErr ? '#dc2626' : '#059669')}>${st.saved}</span>
    </div>
    <div class="card">
      <h3 class="text-base font-semibold mb-3">Change Password</h3>
      <div class="mb-3">
        <label class="block text-sm font-medium text-gray-600 mb-1" for="pf-np">New password</label>
        <input class="input" id="pf-np" type="password" autocomplete="new-password" value=${st.np || ''} onInput=${e => { st.np = e.target.value; }} placeholder="At least 8 characters" />
      </div>
      <div class="mb-3">
        <label class="block text-sm font-medium text-gray-600 mb-1" for="pf-np2">Confirm new password</label>
        <input class="input" id="pf-np2" type="password" autocomplete="new-password" value=${st.np2 || ''} onInput=${e => { st.np2 = e.target.value; }} />
      </div>
      <div class="mb-3">
        <label class="block text-sm font-medium text-gray-600 mb-1" for="pf-cp">Current password (verifies it is you)</label>
        <input class="input" id="pf-cp" type="password" autocomplete="current-password" value=${st.cp || ''} onInput=${e => { st.cp = e.target.value; }} />
      </div>
      <button class="btn" onClick=${changePw}>Save</button>
      <span style=${pwMsgStyle}>${st.pwMsg}</span>
    </div>
    <div class="card" id="signout-others-card">
      <h3 class="text-base font-semibold mb-1">Signed-in devices</h3>
      <p class="text-sm text-gray-500 mb-3">If you think someone else is signed in — an old phone you sold, a shared computer, a password someone saw — end every other session now. This device stays signed in; every other one has to sign in again.</p>
      <button class="btn" id="signout-others" onClick=${signOutOthers} disabled=${st.soBusy}>${st.soBusy ? 'Signing out…' : 'Sign out every other device'}</button>
      <span id="signout-others-msg" style=${'margin-left:8px;font-size:12px;color:' + (st.soKind === 'err' ? '#dc2626' : (st.soKind === 'ok' ? '#059669' : '#64748b'))}>${st.soMsg}</span>
    </div>`}
    <div class="card" id="download-my-data-card">
      <h3 class="text-base font-semibold mb-1">Download my data</h3>
      <p class="text-sm text-gray-500 mb-3">Get your own copy of everything your account holds — your account details, team, campaigns, loyalty programmes, members and their entries, offers, tags, credit history, reviews, support tickets and API key names — in one file you keep. Nothing that could be used to sign in as anyone is included: no passwords, no key secrets, no mail-server passwords.</p>
      <button class="btn" id="download-my-data-btn" onClick=${downloadMyData} disabled=${st.dlBusy}>${st.dlBusy ? 'Preparing…' : 'Download my data'}</button>
      <span id="download-my-data-msg" style=${'margin-left:8px;font-size:12px;color:' + (st.dlKind === 'err' ? '#dc2626' : (st.dlKind === 'ok' ? '#059669' : '#64748b'))}>${st.dlMsg}</span>
    </div>
    <div class="card" id="danger-zone" style="margin-top:8px;border:2px solid #dc2626;border-radius:12px;padding:20px;background:#fef2f2">
      <h3 class="text-base font-semibold mb-1" style="color:#b91c1c">⚠️ Danger zone</h3>
      <p class="text-sm mb-3" style="color:#7f1d1d">These actions change or end your account. Cancel keeps your data for 30 days so support can restore it. Delete removes your data now and <strong>cannot be undone</strong>.</p>
      <div style="display:flex;gap:10px;flex-wrap:wrap">
        <button class="btn btn-outline" id="cancel-plan-btn" onClick=${() => { st.dzClose = true; renderApp(); }}>Cancel plan</button>
        <button class="btn btn-red" id="delete-account-btn" onClick=${() => { st.dzErase = true; renderApp(); }}>Delete account and data</button>
      </div>
    </div>
    ${st.dzClose && html`<div class="modal" onClick=${e => { if (e.target === e.currentTarget) { st.dzClose = false; renderApp(); } }}>
      <div class="modal-content">
        <h3 class="text-lg font-bold mb-3">Cancel plan?</h3>
        <p class="text-sm text-gray-600 mb-2">Closing ends every session and API key on this account, and signing in is refused from then on.</p>
        <p class="text-sm text-gray-600 mb-3">Your campaigns, loyalty journal and ledger are <strong>kept for 30 days</strong>. You can restore this within 30 days by contacting support.</p>
        <div class="mb-3">
          <label class="block text-sm font-medium text-gray-600 mb-1" for="cl-pw">Your password (verifies it is you)</label>
          <input class="input" id="cl-pw" type="password" autocomplete="current-password" value=${st.clPw || ''} onInput=${e => { st.clPw = e.target.value; renderApp(); }} />
        </div>
        <div class="mb-3">
          <label class="block text-sm font-medium text-gray-600 mb-1" for="cl-confirm">Type CLOSE to confirm</label>
          <input class="input" id="cl-confirm" value=${st.clConfirm || ''} placeholder="CLOSE" onInput=${e => { st.clConfirm = e.target.value; renderApp(); }} />
        </div>
        <div style="display:flex;gap:10px;align-items:center;flex-wrap:wrap">
          <button class="btn" id="close-account-btn" onClick=${closeAccount} disabled=${st.clBusy || st.clDone || !((st.clPw || '') && ((st.clConfirm || '') + '').trim().toUpperCase() === 'CLOSE')}>${st.clBusy ? 'Closing…' : (st.clDone ? 'Account closed' : 'Cancel plan')}</button>
          <button class="btn btn-outline" onClick=${() => { st.dzClose = false; renderApp(); }}>Cancel</button>
          <span id="close-account-msg" style=${'font-size:12px;color:' + (st.clKind === 'err' ? '#dc2626' : (st.clKind === 'ok' ? '#059669' : '#64748b'))}>${st.clMsg}</span>
        </div>
      </div>
    </div>`}
    ${st.dzErase && html`<div class="modal" onClick=${e => { if (e.target === e.currentTarget) { st.dzErase = false; renderApp(); } }}>
      <div class="modal-content">
        <h3 class="text-lg font-bold mb-3" style="color:#b91c1c">⚠️ Delete account and data?</h3>
        <p class="text-sm text-gray-600 mb-2"><strong>This deletes</strong> your account, your campaigns and entries, loyalty programmes and members, offers, tags, contacts, credit history, reviews, support tickets, and every session and API key. <strong>This cannot be undone.</strong></p>
        <p class="text-sm text-gray-600 mb-3"><strong>This keeps</strong> your invoices and payment receipts — the law requires us to keep them for tax, stored without your name.</p>
        <div class="mb-3">
          <label class="block text-sm font-medium text-gray-600 mb-1" for="er-pw">Your password (verifies it is you)</label>
          <input class="input" id="er-pw" type="password" autocomplete="current-password" value=${st.erPw || ''} onInput=${e => { st.erPw = e.target.value; renderApp(); }} />
        </div>
        <div class="mb-3">
          <label class="block text-sm font-medium text-gray-600 mb-1" for="er-confirm">Type DELETE to confirm</label>
          <input class="input" id="er-confirm" value=${st.erConfirm || ''} placeholder="DELETE" onInput=${e => { st.erConfirm = e.target.value; renderApp(); }} />
        </div>
        <div style="display:flex;gap:10px;align-items:center;flex-wrap:wrap">
          <button class="btn btn-red" id="delete-account-confirm-btn" onClick=${eraseAccount} disabled=${st.erBusy || st.erDone || !((st.erPw || '') && ((st.erConfirm || '') + '').trim().toUpperCase() === 'DELETE')}>${st.erBusy ? 'Deleting…' : 'Delete permanently'}</button>
          <button class="btn btn-outline" onClick=${() => { st.dzErase = false; renderApp(); }}>Cancel</button>
          <span id="delete-account-msg" style=${'font-size:12px;color:' + (st.erKind === 'err' ? '#dc2626' : (st.erKind === 'ok' ? '#059669' : '#64748b'))}>${st.erMsg}</span>
        </div>
      </div>
    </div>`}
  </div>`;
};


// ---- OFFERS (redemption offers) -------------------------------------------------------------
// Backend: GET|POST /api/v1/offers, PUT|DELETE /api/v1/offers/:id (tenant-scoped) — the admin
// alias at /api/v1/admin/offers stays for operators, but a `company_admin` was refused there by
// `admin_guard`, which is why a real customer saw `403` on this screen (measured 2026-10-17). Until
// this screen the
// Offers CRUD was reachable only by hand (a backend route with no UI is a defect), and its writers
// were broken as well: they bound a `tenants.id` into `offers.tenant_id`, a column that FK-references
// `accounts(id)` — so every create answered 500 and every list came back empty (fixed in
// `offers_handler::get_tenant_id`, measured 2026-10-17). This screen is the front half.

register({
  nav: [
  {
    "order": 6,
    "id": "profile",
    "label": "Profile",
    "icon": "\ud83d\udc64"
  }
],
  views: { 'profile': ProfileView },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {profile:        { title: "Profile", desc: "Your own account: change your name and company, change your password (your current one must verify first), set or remove your profile picture, and sign every OTHER device out if you think someone else is signed in. The picture is PNG, JPEG, GIF or WebP up to 2 MB, and its type is read from the file's own bytes rather than its name.", actions: ["Update your name and company", "Change your password", "Upload or remove a picture", "Press Sign out every other device to end an old session without changing your password"] }, guideHref: '/admin-guide.html#profile'
});
