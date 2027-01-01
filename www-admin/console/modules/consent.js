/* IncentiveSwift admin console — module `consent`.
 *
 * The operator screen for the shared consent layer (docs/03-operator-screen.md; kanban
 * t_ad1234d5). Screens owned here: `consent` — find a person, the permission grid, the timeline,
 * the actions, the merge-review queue, the import (dry run first) and the consent wording editor.
 *
 * THE RULE THIS SCREEN OBEYS: it never works out permission for itself. Every yes/no, every
 * lifecycle label, every explanation, reason and next action is printed verbatim from what
 * `GET/POST /api/v1/consent/...` answers — that door forwards to the shared ConsentLayer service
 * with the credential of the signed-in account, so the tenant comes from the credential and never
 * from this page.
 *
 * Deleting this file, its import line in ../app.js and its nav line in ../core.js removes exactly
 * this screen and nothing else.
 */
import { API, html, renderApp, viewState, register, feedbackToast } from '../core.js';

/* Every consent control carries its own sentence IN VIEW: a small grey line directly under the
   button, not a hover tooltip only, so the sentence is read without clicking (David's rule: the
   guide lives where the person does the thing). Module scope — the person view, the merge-review
   queue, the import tab and the search form all render it. */
const inlineHint = (key, text) => html`<div class="consent-inline" data-consent-inline=${key} style="font-size:.72rem;color:#64748b;line-height:1.35;margin-top:2px">${text}</div>`;

/* ── tiny helpers ─────────────────────────────────────────────────────────────────────────── */

const pad2 = (n) => (n < 10 ? '0' + n : '' + n);
const when = (iso) => {
  if (!iso) return '';
  const d = new Date(iso);
  if (isNaN(d.getTime())) return String(iso);
  return d.getFullYear() + '-' + pad2(d.getMonth() + 1) + '-' + pad2(d.getDate()) + ' ' + pad2(d.getHours()) + ':' + pad2(d.getMinutes());
};
const isoNow = () => new Date().toISOString();
const freshKey = (prefix) => {
  try { if (window.crypto && window.crypto.randomUUID) return prefix + ':' + window.crypto.randomUUID(); } catch (e) {}
  return prefix + ':' + Date.now() + '-' + Math.random().toString(16).slice(2);
};
const shortId = (s) => (s ? String(s).slice(0, 8) : '');
const cons = {
  get: (p) => API.get('/consent' + p),
  post: (p, b) => API.post('/consent' + p, b),
  put: (p, b) => API.put('/consent' + p, b),
};

/* The purposes the service knows, in its own order (vocab.rs); the grid only draws the ones the
 * service actually returned for this person. */
const PURPOSE_ORDER = ['marketing', 'prospecting', 'transactional', 'service', 'booking', 'support', 'newsletter', 'contest_loyalty', 'other'];
const CHANNELS = ['email', 'sms', 'voice', 'social_dm', 'chat', 'push', 'direct_mail', 'other'];

/* Import row codes → the sentence the operator reads (docs/03-operator-screen.md, "Import row codes"). */
const IMPORT_CODES = {
  do_not_contact: 'Skipped. This person asked for no contact.',
  partly_suppressed: 'Staged. Some contact is blocked.',
  opt_out_recorded: 'The opt-out in the file was saved.',
  possible_match_queued: 'This may be someone already on file. Review it.',
  permission_recorded: 'Documented permission is on file.',
  permission_already_recorded: 'Documented permission is on file.',
  permission_blocked_by_suppression: 'Permission was saved, but an opt-out still blocks it.',
  permission_not_recorded: 'Staged as cold. The claim had no proof.',
  invalid_identifier: 'Rejected: an identifier in the row is not valid.',
  no_identifiers: 'Rejected: the row has no address or number.',
  row_is_incomplete: 'Rejected: the row is missing something it must carry.',
  collected_in_the_future: 'Rejected: the collected date is in the future.',
  opt_out_matches_no_identifier: 'Rejected: the opt-out names no address in the row.',
  source_record_reused_with_different_content: 'Rejected: this source record was already used with different content.',
};
const codeSentence = (c) => IMPORT_CODES[c] || c;

/* A cold record is NEVER painted green and never called a lead or a subscriber: the label printed
 * is the service's own `lifecycle_label`, verbatim, and the chip colour follows `lifecycle`. */
const lifecycleChipStyle = (lifecycle) => {
  if (lifecycle === 'warm') return 'background:#e0f2fe;color:#075985;border:1px solid #7dd3fc';
  return 'background:#f1f5f9;color:#334155;border:1px solid #cbd5e1';
};

/* ── the screen ───────────────────────────────────────────────────────────────────────────── */

const ConsentScreen = () => {
  const st = viewState('consent', {
    tab: 'people',
    status: null,
    statusErr: null,
    q: '', qKind: 'email', qNs: '', results: null, searching: false, searchErr: null,
    resolveOut: null, resolveErr: null,
    person: null,
    reviews: null, reviewErr: null,
    reviewNew: { left_id: '', right_id: '', note: '' }, reviewNewMsg: null,
    importText: '', importFileName: '', dry: null, drySig: null, importErr: null, importMsg: null, importBusy: false, committed: null,
    importReportId: '', importReport: null, importReportErr: null,
    wordings: null, wordingErr: null, wordingEdit: null, wordingMsg: null,
    act: null, busy: false, msg: null,
    batchText: '', batchResult: null, batchErr: null,
    decisionId: '', decisionOut: null, decisionErr: null,
  });

  const loadStatus = async () => {
    try { st.status = await cons.get('/status'); st.statusErr = null; }
    catch (e) { st.statusErr = e.message || 'Could not read the consent connection state.'; }
    renderApp();
  };
  if (!st._statusLoaded) { st._statusLoaded = true; loadStatus(); }

  const isAdmin = !!(st.status && st.status.role === 'admin');

  /* ── find a person ─────────────────────────────────────────────────────────────────────── */

  const buildSearch = () => {
    const q = (st.q || '').trim();
    if (st.qKind === 'name') return { name: q };
    if (st.qKind === 'business') return { business: q };
    if (st.qKind === 'social') return { identifier: { kind: 'social', value: q, ...(st.qNs.trim() ? { namespace: st.qNs.trim() } : {}) } };
    if (st.qKind === 'external_id') return { identifier: { kind: 'external_id', value: q, ...(st.qNs.trim() ? { namespace: st.qNs.trim() } : {}) } };
    return { identifier: { kind: st.qKind, value: q } };
  };

  const search = async () => {
    st.searchErr = null; st.msg = null;
    if (!(st.q || '').trim()) { st.searchErr = 'Type something to find.'; renderApp(); return; }
    if ((st.qKind === 'name' || st.qKind === 'business') && st.q.trim().length < 2) { st.searchErr = 'Name and business searches need at least two characters.'; renderApp(); return; }
    st.searching = true; renderApp();
    try { const r = await cons.post('/identities/search', buildSearch()); st.results = Array.isArray(r) ? r : []; }
    catch (e) { st.searchErr = e.message || 'The search failed.'; st.results = null; }
    st.searching = false; renderApp();
  };

  /* "Is this address already known?" — POST /identities/resolve, never creates anyone. */
  const doResolve = async () => {
    st.resolveErr = null; st.resolveOut = null;
    const q = (st.q || '').trim();
    if (!q) { st.resolveErr = 'Type an address or number first.'; renderApp(); return; }
    if (st.qKind === 'name' || st.qKind === 'business') { st.resolveErr = 'Resolve needs an email, phone, social handle or external id — not a name.'; renderApp(); return; }
    try {
      const ident = buildSearch().identifier;
      const r = await cons.post('/identities/resolve', { identifiers: [ident], source_record_id: freshKey('resolve'), create_if_missing: false });
      st.resolveOut = r; renderApp();
    } catch (e) { st.resolveErr = e.message || 'The lookup failed.'; renderApp(); }
  };

  /* Batch check: one line per check — "channel, purpose, address" (up to 500). Nothing is sent. */
  const doBatch = async (text) => {
    st.batchErr = null; st.batchResult = null;
    const rows = String(text || '').split(/\n/).map((l) => l.trim()).filter(Boolean).slice(0, 500);
    if (!rows.length) { st.batchErr = 'Paste one line per check: channel, purpose, address'; renderApp(); return; }
    const checks = rows.map((line) => {
      const parts = line.split(/[,\t]/).map((s) => s.trim()).filter(Boolean);
      const channel = parts[0] || 'email';
      const purpose = parts[1] || 'marketing';
      const rest = parts.slice(2).join(',');
      let subject;
      if (rest.indexOf('identifier_id=') === 0) subject = { identifier_id: rest.slice('identifier_id='.length) };
      else if (rest.indexOf('identity_id=') === 0) subject = { identity_id: rest.slice('identity_id='.length) };
      else subject = { identifier: { kind: /^\+?[0-9][0-9 ()-]{6,}$/.test(rest) ? 'phone' : 'email', value: rest } };
      return { subject: subject, channel: channel, purpose: purpose };
    });
    try { st.batchResult = await cons.post('/contact-checks/batch', checks); st.batchBusy = false; renderApp(); }
    catch (e) { st.batchErr = e.message || 'The batch check failed.'; renderApp(); }
  };

  const lookDecision = async (id) => {
    st.decisionErr = null; st.decisionOut = null;
    const k = String(id || '').trim();
    if (!k) { st.decisionErr = 'Paste a decision id.'; renderApp(); return; }
    try { st.decisionOut = await cons.get('/contact-checks/' + encodeURIComponent(k)); renderApp(); }
    catch (e) { st.decisionErr = e.message || 'That decision could not be read.'; renderApp(); }
  };

  const doRequestReview = async () => {
    const f = st.reviewNew;
    if (!f.left_id.trim() || !f.right_id.trim()) { st.reviewNewMsg = { ok: false, text: 'Both identity ids are needed.' }; renderApp(); return; }
    if (!f.note.trim()) { st.reviewNewMsg = { ok: false, text: 'A note is required.' }; renderApp(); return; }
    try {
      await cons.post('/match-reviews', { left_id: f.left_id.trim(), right_id: f.right_id.trim(), note: f.note.trim() });
      st.reviewNewMsg = { ok: true, text: 'Review asked for. It is in the queue below.' };
      st.reviewNew = { left_id: '', right_id: '', note: '' };
      await loadReviews();
    } catch (e) { st.reviewNewMsg = { ok: false, text: e.message || 'The review could not be requested.' }; renderApp(); }
  };

  const lookImportReport = async () => {
    st.importReportErr = null; st.importReport = null;
    const id = (st.importReportId || '').trim();
    if (!id) { st.importReportErr = 'Paste the import batch id.'; renderApp(); return; }
    try { st.importReport = await cons.get('/imports/' + encodeURIComponent(id)); }
    catch (e) { st.importReportErr = e.message || 'The report could not be read.'; }
    renderApp();
  };

  const openPerson = async (id, keepMsg) => {
    st.busy = true; if (!keepMsg) st.msg = null; renderApp();
    try {
      const [summary, events] = await Promise.all([
        cons.get('/identities/' + id + '/permissions'),
        cons.get('/identities/' + id + '/events?limit=200'),
      ]);
      let warm = null;
      try { warm = await cons.get('/identities/' + id + '/warm-eligibility'); } catch (e) { warm = null; }
      st.person = {
        id: id, summary: summary, events: Array.isArray(events) ? events : [], warm: warm,
        filter: (st.person && st.person.filter) || 'all', openEv: {}, expl: null,
      };
      st.act = null;
    } catch (e) { st.msg = { ok: false, text: e.message || 'That person could not be opened.' }; }
    st.busy = false; renderApp();
  };

  const loadOlder = async () => {
    const p = st.person; if (!p || !p.events.length) return;
    const last = p.events[p.events.length - 1];
    try {
      const more = await cons.get('/identities/' + p.id + '/events?limit=200&before=' + encodeURIComponent(last.occurred_at) + (last.id ? '&before_id=' + encodeURIComponent(last.id) : ''));
      const known = {}; p.events.forEach((e) => { known[e.id] = 1; });
      p.events = p.events.concat((more || []).filter((e) => !known[e.id]));
      renderApp();
    } catch (e) { st.msg = { ok: false, text: e.message || 'Older history could not be loaded.' }; renderApp(); }
  };

  const reloadPerson = async () => { const id = st.person && st.person.id; if (id) await openPerson(id, true); };

  /* ── person action forms ───────────────────────────────────────────────────────────────── */

  const actor = () => ({ kind: 'operator', reference: (st.status && st.status.signed_in_as) || 'operator' });
  const src = (recordId) => ({ system: 'operator_console', record_id: recordId || ('ui-' + freshKey('r')) });

  const fail = (e) => { st.msg = { ok: false, text: (e && e.message) || 'The action failed.' }; st.busy = false; renderApp(); };
  const done = (text) => { st.msg = { ok: true, text: text }; st.busy = false; feedbackToast(text); };

  const doStopAll = async (note) => {
    if (!note || !note.trim()) { st.msg = { ok: false, text: 'A note is required.' }; renderApp(); return; }
    st.busy = true; renderApp();
    try {
      const key = freshKey('stop-all');
      await cons.post('/suppression-events', {
        subject: { identity_id: st.person.id },
        event: { action: 'suppressed', reason: 'do_not_contact', actor: actor(), source: src(key), captured_at: isoNow(), note: note.trim(), idempotency_key: key },
      });
      st.act = null; done('Contact stopped for this person. Every channel and purpose is blocked.');
      await reloadPerson();
    } catch (e) { fail(e); }
  };

  const doBlockChannel = async (f) => {
    if (!f.identifier_id) { st.msg = { ok: false, text: 'Choose the address to block.' }; renderApp(); return; }
    if (!f.note || !f.note.trim()) { st.msg = { ok: false, text: 'A note is required.' }; renderApp(); return; }
    st.busy = true; renderApp();
    try {
      const key = freshKey('block-chan');
      await cons.post('/suppression-events', {
        subject: { identifier_id: f.identifier_id },
        event: { action: 'suppressed', channel: f.channel, reason: 'do_not_contact', actor: actor(), source: src(key), captured_at: isoNow(), note: f.note.trim(), idempotency_key: key },
      });
      st.act = null; done('That address is blocked on ' + f.channel + '.');
      await reloadPerson();
    } catch (e) { fail(e); }
  };

  const doAddProof = async (f) => {
    if (!f.identifier_id) { st.msg = { ok: false, text: 'Choose the address the permission is for.' }; renderApp(); return; }
    if (!f.text || !f.text.trim() || !f.version || !f.version.trim()) { st.msg = { ok: false, text: 'The exact wording and its version are both required.' }; renderApp(); return; }
    if (!f.date) { st.msg = { ok: false, text: 'The date the permission was given is required.' }; renderApp(); return; }
    if (!f.evref || !f.evref.trim()) { st.msg = { ok: false, text: 'An evidence reference is required.' }; renderApp(); return; }
    st.busy = true; renderApp();
    try {
      const key = freshKey('proof');
      const r = await cons.post('/consent-events', {
        subject: { identifier_id: f.identifier_id },
        event: {
          action: 'granted', channel: f.channel, purpose: f.purpose, basis: 'manual_with_evidence',
          source: src(f.evref.trim()),
          wording: { version: f.version.trim(), text: f.text.trim() },
          captured_at: new Date(f.date).toISOString(),
          actor: actor(),
          evidence: { reference: f.evref.trim() },
          note: (f.note || '').trim() || undefined,
          idempotency_key: key,
        },
      });
      st.act = null;
      done(r && r.still_suppressed
        ? 'Permission saved, but an active suppression still blocks it.'
        : 'Permission saved and in force.');
      await reloadPerson();
    } catch (e) { fail(e); }
  };

  const doTestContact = async (f) => {
    if (!f.identifier_id && !f.channel) { st.msg = { ok: false, text: 'Choose the address and channel to test.' }; renderApp(); return; }
    st.busy = true; renderApp();
    try {
      const r = await cons.post('/contact-checks', {
        subject: { identifier_id: f.identifier_id },
        channel: f.channel, purpose: f.purpose,
        ...(f.correlation && f.correlation.trim() ? { correlation_key: f.correlation.trim() } : {}),
      });
      st.testResult = r;
      st.busy = false; renderApp();
    } catch (e) { fail(e); }
  };

  const suppressionEvent = (eventId) => {
    const p = st.person;
    if (!p) return null;
    return (p.events || []).find((e) => e.id === eventId && e.item === 'permission') || null;
  };

  const doLift = async (f) => {
    const ev = suppressionEvent(f.event_id);
    const detail = ev && ev.detail ? ev.detail : null;
    if (!detail) { st.msg = { ok: false, text: 'That suppression is not in the loaded timeline, so it cannot be lifted from here. Load older history first.' }; renderApp(); return; }
    if (!f.kind) { st.msg = { ok: false, text: 'Say whether it was recorded in error or the person came back.' }; renderApp(); return; }
    if (!f.evref || !f.evref.trim()) { st.msg = { ok: false, text: 'Evidence is required to lift a suppression.' }; renderApp(); return; }
    if (!f.note || !f.note.trim()) { st.msg = { ok: false, text: 'A note is required.' }; renderApp(); return; }
    st.busy = true; renderApp();
    try {
      const key = freshKey('lift');
      const subject = detail.identifier_id ? { identifier_id: detail.identifier_id } : { identity_id: st.person.id };
      await cons.post('/suppression-events', {
        subject: subject,
        event: {
          action: 'unsuppressed', lift: f.kind, supersedes: f.event_id,
          channel: detail.channel || undefined, purpose: detail.purpose || undefined,
          actor: actor(), source: src(f.evref.trim()),
          evidence: { reference: f.evref.trim() },
          captured_at: isoNow(), note: f.note.trim(), idempotency_key: key,
        },
      });
      st.act = null; done('Suppression lifted. Older grants count again only when it was recorded in error.');
      await reloadPerson();
    } catch (e) { fail(e); }
  };

  const doLink = async (f) => {
    if (!f.value || !f.value.trim()) { st.msg = { ok: false, text: 'Type the address to add.' }; renderApp(); return; }
    st.busy = true; renderApp();
    try {
      await cons.post('/identities/' + st.person.id + '/identifiers', {
        identifier: { kind: f.kind, value: f.value.trim(), ...(f.kind === 'social' || f.kind === 'external_id' ? { namespace: (f.ns || '').trim() || 'incentiveswift' } : {}), verified: false },
        source_record_id: f.record || freshKey('link'),
      });
      st.act = null; done('Address added to this person.');
      await reloadPerson();
    } catch (e) { fail(e); }
  };

  const doUnlink = async (identifierId) => {
    const note = (window.prompt('Why is this address being unlinked? A short note is required.') || '').trim();
    if (!note) return;
    st.busy = true; renderApp();
    try {
      await cons.post('/identities/' + st.person.id + '/identifiers/' + identifierId + '/unlink', { note: note });
      done('Address unlinked.');
      await reloadPerson();
    } catch (e) { fail(e); }
  };

  const doSplit = async (f) => {
    if (!f.note || !f.note.trim()) { st.msg = { ok: false, text: 'A note is required.' }; renderApp(); return; }
    if (!f.confirmed) { st.msg = { ok: false, text: 'Tick the box to confirm.' }; renderApp(); return; }
    let plan = null;
    if (f.undo_history_id) plan = { undo_merge: f.undo_history_id };
    else if (f.move && f.move.length) plan = { identifiers: f.move };
    if (!plan) { st.msg = { ok: false, text: 'Tick at least one address to move, or pick a merge to undo.' }; renderApp(); return; }
    st.busy = true; renderApp();
    try {
      const r = await cons.post('/identities/' + st.person.id + '/split', { plan: plan, note: f.note.trim(), confirmed: true });
      st.act = null; done('Split done. Kept ' + shortId(r.kept_id) + ', moved out ' + shortId(r.other_id) + '.');
      await reloadPerson();
    } catch (e) { fail(e); }
  };

  const doEngagement = async (f) => {
    if (!f.identifier_id) { st.msg = { ok: false, text: 'Choose the address.' }; renderApp(); return; }
    if (!f.evref || !f.evref.trim()) { st.msg = { ok: false, text: 'A source record reference is required.' }; renderApp(); return; }
    st.busy = true; renderApp();
    try {
      const key = freshKey('eng');
      const r = await cons.post('/engagement-events', {
        subject: { identifier_id: f.identifier_id },
        engagement: {
          kind: f.kind, source_system: 'operator_console', source_record_id: f.evref.trim(),
          occurred_at: f.when ? new Date(f.when).toISOString() : isoNow(),
          actor: actor(), idempotency_key: key,
        },
      });
      st.act = null;
      done(r && r.qualifies ? ('Engagement recorded — this person is now ' + (r.lifecycle || 'warm') + '.') : 'Engagement recorded. It did not change what this person is (that is not consent).');
      await reloadPerson();
    } catch (e) { fail(e); }
  };

  const doAdmin = async (kind, f) => {
    if (!f.note || !f.note.trim()) { st.msg = { ok: false, text: 'A note is required.' }; renderApp(); return; }
    st.busy = true; renderApp();
    try {
      let r;
      if (kind === 'export') r = await cons.post('/identities/' + st.person.id + '/export', { note: f.note.trim() });
      else if (kind === 'hold') r = await cons.post('/identities/' + st.person.id + '/legal-holds', { note: f.note.trim() });
      else if (kind === 'release') r = await cons.post('/legal-holds/' + f.hold_id + '/release', { note: f.note.trim() });
      else if (kind === 'erase') r = await cons.post('/identities/' + st.person.id + '/erasure-requests', { note: f.note.trim() });
      else if (kind === 'approve') r = await cons.post('/erasure-requests/' + f.request_id + '/approve', {});
      st.act = null;
      if (kind === 'export') { st.exportResult = r; done('Export built. It is shown below.'); }
      else if (kind === 'hold') done('Legal hold placed. Nothing about this person may be erased while the hold stands.');
      else if (kind === 'release') done('Legal hold released.');
      else if (kind === 'erase') { st.eraseRequestId = (r && r.request_id) || ''; done('Erasure requested. A second administrator must approve it.'); }
      else if (kind === 'approve') done('Erasure approved and carried out.');
      await reloadPerson();
    } catch (e) { fail(e); }
  };

  /* ── merge review queue ────────────────────────────────────────────────────────────────── */

  const loadReviews = async () => {
    st.reviewErr = null;
    try { const r = await cons.get('/match-reviews'); st.reviews = Array.isArray(r) ? r : []; }
    catch (e) { st.reviewErr = e.message || 'The review queue could not be read.'; st.reviews = null; }
    renderApp();
  };
  const reviewState = (id) => {
    if (!st.reviewDrafts) st.reviewDrafts = {};
    if (!st.reviewDrafts[id]) st.reviewDrafts[id] = { pick: null, note: '', confirmed: false, busy: false, msg: null };
    return st.reviewDrafts[id];
  };
  const doDismiss = async (item) => {
    const d = reviewState(item.id);
    if (!d.note || !d.note.trim()) { d.msg = { ok: false, text: 'A note is required.' }; renderApp(); return; }
    d.busy = true; renderApp();
    try {
      await cons.post('/match-reviews/' + item.id + '/dismiss', { note: d.note.trim() });
      d.busy = false; feedbackToast('Dismissed — these stay two separate people.');
      await loadReviews();
    } catch (e) { d.msg = { ok: false, text: e.message || 'Dismiss failed.' }; d.busy = false; renderApp(); }
  };
  const doMerge = async (item) => {
    const d = reviewState(item.id);
    if (!d.pick) { d.msg = { ok: false, text: 'Choose which person is kept. Nothing is preselected.' }; renderApp(); return; }
    if (!d.confirmed) { d.msg = { ok: false, text: 'Tick the box to confirm this is the same person.' }; renderApp(); return; }
    if (!d.note || !d.note.trim()) { d.msg = { ok: false, text: 'A note is required.' }; renderApp(); return; }
    d.busy = true; renderApp();
    try {
      const kept = d.pick === 'left' ? item.left.id : item.right.id;
      const absorbed = d.pick === 'left' ? item.right.id : item.left.id;
      await cons.post('/identities/merge', { kept_id: kept, absorbed_id: absorbed, note: d.note.trim(), confirmed: true });
      d.busy = false; feedbackToast('Merged. Do-not-contact now covers both people; consent did NOT widen.');
      await loadReviews();
    } catch (e) { d.msg = { ok: false, text: e.message || 'Merge failed.' }; d.busy = false; renderApp(); }
  };

  /* ── import (dry run first) ────────────────────────────────────────────────────────────── */

  const parseCsv = (text) => {
    const rows = []; let row = [], cur = '', q = false;
    for (let i = 0; i < text.length; i++) {
      const ch = text[i];
      if (q) {
        if (ch === '"') { if (text[i + 1] === '"') { cur += '"'; i++; } else q = false; }
        else cur += ch;
      } else if (ch === '"') q = true;
      else if (ch === ',') { row.push(cur); cur = ''; }
      else if (ch === '\n') { row.push(cur); rows.push(row); row = []; cur = ''; }
      else if (ch !== '\r') cur += ch;
    }
    if (cur.length || row.length) { row.push(cur); rows.push(row); }
    return rows.filter((r) => r.some((c) => String(c).trim() !== ''));
  };

  /* CSV columns (all optional except source_record_id and collected_at):
   *   source_record_id, email, phone, name, business, collected_at,
   *   opted_out (yes/no), perm_channel, perm_purpose, perm_text, perm_version, perm_evidence, perm_captured_at
   * A CSV row becomes ONE ImportRow. Collected_at is required by the service and is NEVER read as consent. */
  const csvToRows = (text) => {
    const table = parseCsv(text);
    if (table.length < 2) throw new Error('The CSV needs a header row and at least one data row.');
    const head = table[0].map((h) => String(h).trim().toLowerCase());
    const col = (name) => head.indexOf(name);
    const rows = [];
    for (let i = 1; i < table.length; i++) {
      const r = table[i]; const get = (name) => { const c = col(name); return c < 0 ? '' : String(r[c] == null ? '' : r[c]).trim(); };
      const ids = [];
      if (get('email')) ids.push({ kind: 'email', value: get('email') });
      if (get('phone')) ids.push({ kind: 'phone', value: get('phone') });
      const out = { source_record_id: get('source_record_id') || ('row-' + i), identifiers: ids, collected_at: get('collected_at') || isoNow() };
      if (get('name')) out.display_name = get('name');
      if (get('business')) out.business_name = get('business');
      if (/^(yes|true|1|y)$/i.test(get('opted_out'))) out.opt_out = {};
      if (get('perm_channel') && get('perm_purpose')) {
        const claim = { identifier_index: 0, channel: get('perm_channel'), purpose: get('perm_purpose') };
        if (get('perm_captured_at')) claim.captured_at = get('perm_captured_at');
        if (get('perm_text') && get('perm_version')) claim.wording = { text: get('perm_text'), version: get('perm_version') };
        if (get('perm_evidence')) claim.evidence = { reference: get('perm_evidence') };
        out.permission_claim = claim;
      }
      rows.push(out);
    }
    return rows;
  };

  const importRows = () => {
    const text = (st.importText || '').trim();
    if (!text) throw new Error('Choose a CSV file or paste one.');
    if (text[0] === '[') {
      const parsed = JSON.parse(text);
      if (!Array.isArray(parsed)) throw new Error('Paste a JSON array of rows.');
      return parsed;
    }
    return csvToRows(text);
  };

  const fileSig = (text) => { let h = 0; const s = String(text || ''); for (let i = 0; i < s.length; i++) { h = ((h << 5) - h + s.charCodeAt(i)) | 0; } return String(s.length) + ':' + h; };

  const runDry = async () => {
    st.importErr = null; st.importMsg = null; st.dry = null; st.drySig = null; st.committed = null;
    let rows;
    try { rows = importRows(); } catch (e) { st.importErr = e.message; renderApp(); return; }
    if (!rows.length) { st.importErr = 'No rows in the file.'; renderApp(); return; }
    st.importBusy = true; renderApp();
    try {
      const r = await cons.post('/imports', {
        source_system: 'operator_console', dry_run: true, idempotency_key: freshKey('dry'),
        rows: rows,
      });
      st.dry = r; st.drySig = fileSig(st.importText);
      st.importBusy = false; renderApp();
    } catch (e) { st.importErr = e.message || 'The dry run failed.'; st.importBusy = false; renderApp(); }
  };

  const runCommit = async () => {
    if (!st.dry || !st.dry.batch_id || st.drySig !== fileSig(st.importText)) { st.importErr = 'Run a fresh dry run on THIS file first.'; renderApp(); return; }
    let rows;
    try { rows = importRows(); } catch (e) { st.importErr = e.message; renderApp(); return; }
    st.importBusy = true; renderApp();
    try {
      const r = await cons.post('/imports', {
        source_system: 'operator_console', dry_run: false, dry_run_batch_id: st.dry.batch_id,
        idempotency_key: freshKey('commit'), rows: rows,
      });
      st.committed = r; st.importBusy = false; renderApp();
    } catch (e) { st.importErr = e.message || 'The commit failed.'; st.importBusy = false; renderApp(); }
  };

  /* ── wording editor ────────────────────────────────────────────────────────────────────── */

  const loadWordings = async () => {
    st.wordingErr = null;
    try { st.wordings = await cons.get('/wordings'); }
    catch (e) { st.wordingErr = e.message || 'The consent wording could not be read.'; st.wordings = null; }
    renderApp();
  };
  const saveWording = async (purpose) => {
    const ed = st.wordingEdit; if (!ed || ed.purpose !== purpose) return;
    st.wordingMsg = null;
    try {
      await cons.put('/wordings/' + purpose, { version: ed.version, text: ed.text });
      st.wordingEdit = null; st.wordingMsg = { ok: true, text: 'Saved. New entries record this wording and its version.' };
      await loadWordings();
    } catch (e) { st.wordingMsg = { ok: false, text: e.message || 'The wording could not be saved.' }; renderApp(); }
  };

  /* ── render: small pieces ──────────────────────────────────────────────────────────────── */

  const tabs = [['people', 'Find a person'], ['reviews', 'Merge review'], ['import', 'Import'], ['wording', 'Consent wording']];
  const tabBtn = (id, label) => html`<button type="button" class="btn btn-sm ${st.tab === id ? '' : 'btn-outline'}" onClick=${() => {
    st.tab = id; renderApp();
    if (id === 'reviews' && st.reviews === null) loadReviews();
    if (id === 'wording' && st.wordings === null) loadWordings();
  }}>${label}</button>`;

  const msgBox = (m) => m ? html`<div data-consent-msg=${m.ok ? 'ok' : 'error'} style="margin:8px 0;padding:8px 12px;border-radius:8px;font-size:.85rem;${m.ok ? 'background:#ecfdf5;color:#065f46;border:1px solid #a7f3d0' : 'background:#fef2f2;color:#991b1b;border:1px solid #fecaca'}">${m.text}</div>` : null;

  const idLabel = (p, identifierId) => {
    const ids = (p.summary && p.summary.identity && p.summary.identity.identifiers) || [];
    const found = ids.find((i) => i.id === identifierId);
    return found ? ((found.kind || '') + ' ' + (found.value || '')) : ('address ' + shortId(identifierId));
  };

  const explainBox = () => {
    const p = st.person; const line = p && p.expl;
    if (!line) return null;
    return html`<div data-consent-explanation="1" class="card p-3" style="margin-top:8px;background:#f8fafc">
      <div style="font-size:.8rem;font-weight:600;color:#334155">${idLabel(p, line.identifier_id)} · ${line.channel} · ${line.purpose}</div>
      <div style="font-size:.85rem;margin-top:4px">${line.explanation}</div>
      <div style="font-size:.76rem;color:#64748b;margin-top:2px">Each row is one address or phone number and each column is one reason you might contact them. Yes means they said you may; No means they have not said yes.</div>
      <div style="font-size:.75rem;color:#64748b;margin-top:4px">Code: <code>${line.code}</code>${line.review_at ? ' · review by ' + when(line.review_at) : ''}</div>
    </div>`;
  };

  const searchResults = () => {
    if (!st.results) return null;
    if (!st.results.length) return html`<div class="card p-3" style="color:#64748b">Nobody on file answered that search.</div>`;
    return html`<div class="card p-3" style="margin-top:10px">
      <div style="font-size:.8rem;color:#64748b;margin-bottom:6px">${st.results.length} result(s)</div>
      ${st.results.map((v) => html`<div class="flex items-center justify-between" style="padding:8px 0;border-top:1px solid #e2e8f0;gap:12px;flex-wrap:wrap">
        <div>
          <div style="font-weight:600">${v.display_name || '(no name)'}${v.business_name ? ' · ' + v.business_name : ''}</div>
          <div style="font-size:.78rem;color:#475569">${(v.identifiers || []).map((i) => i.kind + ' ' + i.value).join(' · ')}</div>
          <div style="margin-top:4px"><span class="badge" style=${lifecycleChipStyle(v.lifecycle)}>${v.lifecycle_label}</span></div>
        </div>
        <button type="button" class="btn btn-secondary btn-sm" onClick=${() => openPerson(v.id)}>Open</button>
      </div>`)}
    </div>`;
  };

  /* ── render: the person view ───────────────────────────────────────────────────────────── */

  const personView = () => {
    const p = st.person; if (!p) return null;
    const s = p.summary || {}; const v = s.identity || {};
    const lines = s.lines || [];
    const supps = s.suppressions || [];
    const active = supps.filter((x) => x.active);
    const inConflict = (v.identifiers || []).some((i) => i.in_conflict);

    const purposes = PURPOSE_ORDER.filter((pu) => lines.some((l) => l.purpose === pu));
    const rows = [];
    const rowSeen = {};
    lines.forEach((l) => { const k = l.identifier_id + '|' + l.channel; if (!rowSeen[k]) { rowSeen[k] = 1; rows.push({ identifier_id: l.identifier_id, channel: l.channel }); } });
    const cellFor = (r, pu) => lines.find((l) => l.identifier_id === r.identifier_id && l.channel === r.channel && l.purpose === pu) || null;
    const cellStyle = (allowed) => allowed
      ? 'background:#f0fdf4;color:#166534;border:1px solid #86efac'
      : 'background:#fef2f2;color:#991b1b;border:1px solid #fca5a5';

    const timeline = (p.events || []).filter((e) => p.filter === 'all' || e.item === p.filter);

    const evSummary = (e) => {
      const d = e.detail || {};
      if (e.item === 'permission') return [d.action, d.channel, d.purpose].filter(Boolean).join(' · ') + (d.reason ? ' (' + d.reason + ')' : '');
      if (e.item === 'capture') return [d.kind, d.namespace ? '(' + d.namespace + ')' : '', d.source_system].filter(Boolean).join(' ');
      if (e.item === 'engagement') return [d.kind, d.source_record_id].filter(Boolean).join(' · ');
      if (e.item === 'decision') return [d.allowed ? 'allowed' : 'not allowed', d.decision_code, d.channel, d.purpose].filter(Boolean).join(' · ');
      if (e.item === 'identity_change') return 'merge history ' + shortId(d.id) + ' kept ' + shortId(d.kept_id) + ' + ' + shortId(d.other_id);
      return '';
    };

    const evDetail = (e) => {
      const d = e.detail || {};
      if (e.item !== 'permission') {
        return html`<pre style="font-size:.72rem;white-space:pre-wrap;margin:6px 0 0;color:#475569">${JSON.stringify(d, null, 1)}</pre>`;
      }
      return html`<div style="margin-top:6px;font-size:.8rem;line-height:1.5">
        <div><b>Wording:</b> ${d.wording_text || '(none recorded)'}</div>
        <div><b>Version:</b> ${d.wording_version || '(none)'}</div>
        <div><b>Source:</b> ${d.source_system || '(unknown)'}${d.source_record_id ? ' · record ' + d.source_record_id : ''}</div>
        <div><b>Recorded by:</b> ${d.recorded_by || '(unknown)'}${d.captured_at ? ' · ' + when(d.captured_at) : ''}</div>
        ${d.note ? html`<div><b>Note:</b> ${d.note}</div>` : null}
        ${d.supersedes_event_id ? html`<div><b>Lifts:</b> ${shortId(d.supersedes_event_id)} (${d.lift_kind || ''})</div>` : null}
        <div style="color:#64748b"><b>Event:</b> ${e.id}${d.target ? ' · applies to the ' + d.target : ''}</div>
      </div>`;
    };

    /* action form fields (all draft values live in st.drafts so re-renders never blank them) */
    const d = st.drafts || (st.drafts = {});
    const draft = (k, init) => { if (!d[k]) d[k] = init; return d[k]; };
    const ids = v.identifiers || [];
    const canAdmin = isAdmin;

    /* Every consent control carries its own sentence IN VIEW (declared at module scope above:
       `inlineHint`), rendered as a small grey line directly under the button. */
    const actBtn = (id, label, tip) => html`<div data-consent-control=${id} style="display:flex;flex-direction:column;align-items:flex-start;max-width:230px">
      <button type="button" class="btn btn-sm ${st.act === id ? '' : 'btn-outline'}" title=${tip || ''} onClick=${() => { st.act = st.act === id ? null : id; st.msg = null; renderApp(); }}>${label}</button>
      ${inlineHint(id, tip)}
    </div>`;

    const idSelect = (f, key) => html`<select class="border rounded px-2 py-1.5 text-sm" value=${f[key] || ''} onChange=${(ev) => { f[key] = ev.target.value; renderApp(); }}>
      <option value="">Choose an address…</option>
      ${ids.map((i) => html`<option value=${i.id}>${i.kind} ${i.value}${i.in_conflict ? ' (in conflict)' : ''}</option>`)}
    </select>`;
    const chanSelect = (f, key) => html`<select class="border rounded px-2 py-1.5 text-sm" value=${f[key] || 'email'} onChange=${(ev) => { f[key] = ev.target.value; renderApp(); }}>
      ${CHANNELS.map((c) => html`<option value=${c}>${c}</option>`)}
    </select>`;
    const purposeSelect = (f, key) => html`<select class="border rounded px-2 py-1.5 text-sm" value=${f[key] || 'marketing'} onChange=${(ev) => { f[key] = ev.target.value; renderApp(); }}>
      ${PURPOSE_ORDER.map((pu) => html`<option value=${pu}>${pu}</option>`)}
    </select>`;

    const formCard = (title, body) => html`<div class="card p-3" style="margin-top:10px;background:#f8fafc" data-consent-form="1">
      <div style="font-weight:600;margin-bottom:6px">${title}</div>${body}</div>`;

    const stopForm = () => {
      const f = draft('stop', { note: '' });
      return formCard('Stop all contact', html`<div>
        <p style="font-size:.82rem;color:#475569;margin:0 0 6px">Blocks this person on every channel and every purpose. A text "STOP" can create two records — one for the number and one for the person; lift both to undo a mistake.</p>
        <textarea class="border rounded px-2 py-1.5 text-sm w-full" rows="2" placeholder="Why are you stopping contact? (required)" aria-label="Note for stopping all contact" value=${f.note} onInput=${(ev) => { f.note = ev.target.value; }}></textarea>
        <button type="button" class="btn btn-primary btn-sm" style="margin-top:6px" disabled=${st.busy} onClick=${() => doStopAll(f.note)}>Stop all contact</button>
      </div>`);
    };

    const blockForm = () => {
      const f = draft('block', { identifier_id: '', channel: 'email', note: '' });
      return formCard('Block one channel', html`<div class="flex gap-2" style="flex-wrap:wrap;align-items:center">
        ${idSelect(f, 'identifier_id')} ${chanSelect(f, 'channel')}
      </div>
      <textarea class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" rows="2" placeholder="Why is this channel blocked? (required)" aria-label="Note for blocking one channel" value=${f.note} onInput=${(ev) => { f.note = ev.target.value; }}></textarea>
      <button type="button" class="btn btn-primary btn-sm" style="margin-top:6px" disabled=${st.busy} onClick=${() => doBlockChannel(f)}>Block this channel</button>`);
    };

    const proofForm = () => {
      const f = draft('proof', { identifier_id: '', channel: 'email', purpose: 'marketing', version: '', text: '', date: '', evref: '', note: '' });
      return formCard('Add proof of permission', html`<div>
        <p style="font-size:.82rem;color:#475569;margin:0 0 6px">A manual entry needs the exact wording the person agreed to, its version, the date and an evidence reference. Nothing is inferred.</p>
        <div class="flex gap-2" style="flex-wrap:wrap">${idSelect(f, 'identifier_id')} ${chanSelect(f, 'channel')} ${purposeSelect(f, 'purpose')}</div>
        <div class="flex gap-2" style="margin-top:6px;flex-wrap:wrap">
          <input class="border rounded px-2 py-1.5 text-sm" style="width:150px" placeholder="Wording version" aria-label="Wording version" value=${f.version} onInput=${(ev) => { f.version = ev.target.value; }} />
          <input class="border rounded px-2 py-1.5 text-sm" type="date" aria-label="Date permission was given" value=${f.date} onInput=${(ev) => { f.date = ev.target.value; }} />
          <input class="border rounded px-2 py-1.5 text-sm" style="flex:1;min-width:180px" placeholder="Evidence reference (ticket, form, call note)" aria-label="Evidence reference" value=${f.evref} onInput=${(ev) => { f.evref = ev.target.value; }} />
        </div>
        <textarea class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" rows="2" placeholder="The exact wording the person agreed to (required)" aria-label="Exact consent wording" value=${f.text} onInput=${(ev) => { f.text = ev.target.value; }}></textarea>
        <input class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" placeholder="Note (optional)" aria-label="Note for the permission proof" value=${f.note} onInput=${(ev) => { f.note = ev.target.value; }} />
        <button type="button" class="btn btn-primary btn-sm" style="margin-top:6px" disabled=${st.busy} onClick=${() => doAddProof(f)}>Save proof of permission</button>
      </div>`);
    };

    const testForm = () => {
      const f = draft('test', { identifier_id: '', channel: 'email', purpose: 'marketing', correlation: '' });
      const r = st.testResult;
      return formCard('Test a contact', html`<div>
        <p style="font-size:.82rem;color:#475569;margin:0 0 6px">Checks whether a message would be allowed right now. It does not send anything, and the check is logged.</p>
        <div class="flex gap-2" style="flex-wrap:wrap">${idSelect(f, 'identifier_id')} ${chanSelect(f, 'channel')} ${purposeSelect(f, 'purpose')}</div>
        <input class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" placeholder="Correlation key (optional — ties retries of one send together)" aria-label="Correlation key" value=${f.correlation} onInput=${(ev) => { f.correlation = ev.target.value; }} />
        <button type="button" class="btn btn-primary btn-sm" disabled=${st.busy} onClick=${() => doTestContact(f)} title="Checks whether a message would be allowed right now. It does not send anything, and the check is logged.">Test this contact</button>
        ${r ? html`<div data-contact-check-result="1" style="margin-top:8px;padding:8px;border-radius:8px;background:#fff;border:1px solid #cbd5e1;font-size:.83rem">
          <div><b>Answer:</b> ${r.allowed ? 'Allowed' : 'Not allowed'} (${r.code || 'no code'})</div>
          <div><b>Reason:</b> ${r.reason || ''}</div>
          <div><b>Next action:</b> ${r.next_action || 'None'}</div>
          <div style="color:#64748b"><b>Decision ID:</b> ${r.decision_id} · attempt ${r.attempt} · ${r.must_block ? 'must block' : 'may send'}</div>
          <div style="color:#64748b">Nothing was sent. This check is in the log.</div>
        </div>` : null}
        <div style="border-top:1px solid #cbd5e1;margin-top:10px;padding-top:8px">
          <div style="font-weight:600;font-size:.85rem">Check a whole list at once (up to 500)</div>
          <div style="font-size:.78rem;color:#475569">Checks a whole list at once, up to 500. Nothing is sent and every answer is logged. One line per check: <code>channel, purpose, address</code> (or <code>identifier_id=…</code> / <code>identity_id=…</code>).</div>
          <textarea class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:4px" rows="3" placeholder="email, marketing, person@example.com" aria-label="Batch contact check list" value=${st.batchText} onInput=${(ev) => { st.batchText = ev.target.value; }}></textarea>
          <button type="button" class="btn btn-secondary btn-sm" style="margin-top:4px" onClick=${() => doBatch(st.batchText)}>Run the batch check</button>
          ${st.batchErr ? msgBox({ ok: false, text: st.batchErr }) : null}
          ${Array.isArray(st.batchResult) ? html`<div data-batch-check-result="1" style="margin-top:6px;font-size:.8rem">
            ${st.batchResult.map((x) => html`<div style="border-top:1px solid #e2e8f0;padding:3px 0"><b>${x.allowed ? 'Allowed' : 'Not allowed'}</b> (${x.code || ''}) · ${x.reason || ''} · decision ${x.decision_id}</div>`)}
          </div>` : null}
        </div>
        <div style="border-top:1px solid #cbd5e1;margin-top:10px;padding-top:8px">
          <div style="font-weight:600;font-size:.85rem">Look up an old answer</div>
          <div style="font-size:.78rem;color:#475569">Shows the answer and the reasons exactly as they were at that moment. An old answer cannot be used to send later.</div>
          <div class="flex gap-2" style="margin-top:4px;flex-wrap:wrap">
            <input class="border rounded px-2 py-1.5 text-sm" style="flex:1;min-width:220px" placeholder="Decision id" aria-label="Decision id to look up" value=${st.decisionId} onInput=${(ev) => { st.decisionId = ev.target.value; }} />
            <button type="button" class="btn btn-secondary btn-sm" onClick=${() => lookDecision(st.decisionId)}>Look up this decision</button>
          </div>
          ${st.decisionErr ? msgBox({ ok: false, text: st.decisionErr }) : null}
          ${st.decisionOut ? html`<div data-decision-lookup="1" style="margin-top:6px;padding:8px;border-radius:8px;background:#fff;border:1px solid #cbd5e1;font-size:.82rem">
            <div><b>Answer:</b> ${st.decisionOut.allowed ? 'Allowed' : 'Not allowed'} (${st.decisionOut.code || ''})</div>
            <div><b>Reason:</b> ${st.decisionOut.reason || ''}</div>
            <div><b>Next action:</b> ${st.decisionOut.next_action || 'None'}</div>
            <div style="color:#64748b">${when(st.decisionOut.decided_at)}${st.decisionOut.valid_until ? ' · valid until ' + when(st.decisionOut.valid_until) : ''}</div>
          </div>` : null}
        </div>
      </div>`);
    };

    const liftForm = (s) => {
      const f = draft('lift', { event_id: '', kind: '', evref: '', note: '' });
      if (f.event_id !== s.event_id) { f.event_id = s.event_id; f.kind = ''; f.evref = ''; f.note = ''; }
      return formCard('Lift this suppression (administrator)', html`<div>
        <p style="font-size:.82rem;color:#475569;margin:0 0 6px">This lifts ONE suppression: <code>${s.event_id}</code> (${s.reason || 'suppression'}${s.channel ? ' · ' + s.channel : ' · all channels'}${s.purpose ? ' · ' + s.purpose : ' · all purposes'}).</p>
        <div class="flex gap-3" style="font-size:.83rem;margin-bottom:6px">
          <label><input type="radio" name="liftkind" checked=${f.kind === 'recorded_in_error'} onChange=${() => { f.kind = 'recorded_in_error'; renderApp(); }} /> It was recorded in error</label>
          <label><input type="radio" name="liftkind" checked=${f.kind === 'person_reopted_in'} onChange=${() => { f.kind = 'person_reopted_in'; renderApp(); }} /> The person came back</label>
        </div>
        <input class="border rounded px-2 py-1.5 text-sm w-full" placeholder="Evidence reference (required)" aria-label="Evidence for lifting the suppression" value=${f.evref} onInput=${(ev) => { f.evref = ev.target.value; }} />
        <textarea class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" rows="2" placeholder="Note (required)" aria-label="Note for lifting the suppression" value=${f.note} onInput=${(ev) => { f.note = ev.target.value; }}></textarea>
        <button type="button" class="btn btn-primary btn-sm" style="margin-top:6px" disabled=${st.busy} onClick=${() => doLift(f)}>Lift this suppression</button>
      </div>`);
    };

    const linkForm = () => {
      const f = draft('link', { kind: 'email', value: '', ns: '', record: '' });
      return formCard('Add an address to this person', html`<div class="flex gap-2" style="flex-wrap:wrap">
        <select class="border rounded px-2 py-1.5 text-sm" value=${f.kind} onChange=${(ev) => { f.kind = ev.target.value; renderApp(); }}>
          ${['email', 'phone', 'social', 'external_id', 'chat_visitor', 'form_capture', 'postal_address'].map((k) => html`<option value=${k}>${k}</option>`)}
        </select>
        <input class="border rounded px-2 py-1.5 text-sm" style="flex:1;min-width:170px" placeholder="Address / handle / id" aria-label="Identifier to add" value=${f.value} onInput=${(ev) => { f.value = ev.target.value; }} />
        ${(f.kind === 'social' || f.kind === 'external_id') ? html`<input class="border rounded px-2 py-1.5 text-sm" placeholder="namespace" aria-label="Identifier namespace" value=${f.ns} onInput=${(ev) => { f.ns = ev.target.value; }} />` : null}
        <input class="border rounded px-2 py-1.5 text-sm" placeholder="source record id (optional)" aria-label="Source record for the new address" value=${f.record} onInput=${(ev) => { f.record = ev.target.value; }} />
      </div>
      <button type="button" class="btn btn-primary btn-sm" style="margin-top:6px" disabled=${st.busy} onClick=${() => doLink(f)}>Add address</button>`);
    };

    const mergeForm = () => {
      const f = draft('merge', { other_id: '', note: '', confirmed: false });
      return formCard('Merge this person with another (use Merge review when unsure)', html`<div>
        <p style="font-size:.82rem;color:#475569;margin:0 0 6px">A merge is kept on record. <b>Do-not-contact will cover both people. Consent will not widen.</b></p>
        <input class="border rounded px-2 py-1.5 text-sm w-full" placeholder="The other person's identity id" aria-label="Other identity id" value=${f.other_id} onInput=${(ev) => { f.other_id = ev.target.value; }} />
        <textarea class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" rows="2" placeholder="Note (required)" aria-label="Note for the merge" value=${f.note} onInput=${(ev) => { f.note = ev.target.value; }}></textarea>
        <label style="display:block;font-size:.83rem;margin-top:6px"><input type="checkbox" checked=${f.confirmed} onChange=${(ev) => { f.confirmed = ev.target.checked; renderApp(); }} /> I confirm these are the same person</label>
        <button type="button" class="btn btn-primary btn-sm" style="margin-top:6px" disabled=${st.busy} onClick=${async () => {
          if (!f.other_id.trim()) { st.msg = { ok: false, text: 'Type the other identity id.' }; renderApp(); return; }
          if (!f.confirmed) { st.msg = { ok: false, text: 'Tick the box to confirm.' }; renderApp(); return; }
          if (!f.note.trim()) { st.msg = { ok: false, text: 'A note is required.' }; renderApp(); return; }
          st.busy = true; renderApp();
          try {
            await cons.post('/identities/merge', { kept_id: st.person.id, absorbed_id: f.other_id.trim(), note: f.note.trim(), confirmed: true });
            st.act = null; done('Merged. Do-not-contact covers both people; consent did not widen.');
            await reloadPerson();
          } catch (e) { fail(e); }
        }}>Keep this person and merge the other into it</button>
      </div>`);
    };

    const splitForm = () => {
      const f = draft('split', { move: [], undo: '', note: '', confirmed: false });
      const merges = (p.events || []).filter((e) => e.item === 'identity_change');
      const toggle = (id) => { const i = f.move.indexOf(id); if (i < 0) f.move.push(id); else f.move.splice(i, 1); renderApp(); };
      return formCard('Split, or undo a merge', html`<div>
        <p style="font-size:.82rem;color:#475569;margin:0 0 6px">Tick the addresses that will move to a new person. ${f.move.length ? ('Moving: ' + f.move.map(shortId).join(', ')) : 'Nothing ticked yet.'}</p>
        ${ids.map((i) => html`<label style="display:block;font-size:.83rem"><input type="checkbox" checked=${f.move.indexOf(i.id) >= 0} onChange=${() => toggle(i.id)} /> ${i.kind} ${i.value}</label>`)}
        ${merges.length ? html`<div style="margin-top:6px">
          <div style="font-size:.82rem;font-weight:600">Or undo a merge</div>
          <select class="border rounded px-2 py-1.5 text-sm" value=${f.undo} onChange=${(ev) => { f.undo = ev.target.value; renderApp(); }}>
            <option value="">Do not undo a merge</option>
            ${merges.map((e) => html`<option value=${(e.detail || {}).id}>undo merge ${shortId((e.detail || {}).id)} (kept ${shortId((e.detail || {}).kept_id)} + ${shortId((e.detail || {}).other_id)})</option>`)}
          </select>
        </div>` : null}
        <textarea class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" rows="2" placeholder="Note (required)" aria-label="Note for the split" value=${f.note} onInput=${(ev) => { f.note = ev.target.value; }}></textarea>
        <label style="display:block;font-size:.83rem;margin-top:6px"><input type="checkbox" checked=${f.confirmed} onChange=${(ev) => { f.confirmed = ev.target.checked; renderApp(); }} /> I confirm which addresses move</label>
        <button type="button" class="btn btn-primary btn-sm" style="margin-top:6px" disabled=${st.busy} onClick=${() => doSplit({ move: f.move, undo_history_id: f.undo || null, note: f.note, confirmed: f.confirmed })}>Do the split</button>
      </div>`);
    };

    const engagementForm = () => {
      const f = draft('eng', { identifier_id: '', kind: 'reply', evref: '', when: '' });
      return formCard('Record an engagement', html`<div>
        <p style="font-size:.82rem;color:#475569;margin:0 0 6px">A reply, booking, purchase or form submission can warm a person. Being warm is not consent to anything.</p>
        <div class="flex gap-2" style="flex-wrap:wrap">${idSelect(f, 'identifier_id')}
          <select class="border rounded px-2 py-1.5 text-sm" value=${f.kind} onChange=${(ev) => { f.kind = ev.target.value; renderApp(); }}>
            ${['reply', 'opt_in', 'booking', 'purchase', 'form_submission'].map((k) => html`<option value=${k}>${k}</option>`)}
          </select>
        </div>
        <div class="flex gap-2" style="margin-top:6px;flex-wrap:wrap">
          <input class="border rounded px-2 py-1.5 text-sm" style="flex:1;min-width:180px" placeholder="Source record reference (required)" aria-label="Engagement source record" value=${f.evref} onInput=${(ev) => { f.evref = ev.target.value; }} />
          <input class="border rounded px-2 py-1.5 text-sm" type="date" aria-label="When the engagement happened" value=${f.when} onInput=${(ev) => { f.when = ev.target.value; }} />
        </div>
        <button type="button" class="btn btn-primary btn-sm" style="margin-top:6px" disabled=${st.busy} onClick=${() => doEngagement(f)}>Record engagement</button>
      </div>`);
    };

    const adminForm = () => {
      const f = draft('admin', { note: '', hold_id: '', request_id: '', kind: 'export' });
      const adminBtn = (key, label, onClick, sentence) => html`<div data-consent-control=${key} style="display:flex;flex-direction:column;align-items:flex-start;max-width:230px">
        <button type="button" class="btn btn-secondary btn-sm" disabled=${st.busy} onClick=${onClick}>${label}</button>
        ${inlineHint(key, sentence)}
      </div>`;
      return formCard('Export, legal hold, erase (administrator)', html`<div>
        <p style="font-size:.82rem;color:#475569;margin:0 0 6px">An erasure needs a SECOND administrator to approve it. What is kept: the record that the request was made, the suppression that stops contact, and any legal hold — the person's address details are gone.</p>
        <textarea class="border rounded px-2 py-1.5 text-sm w-full" rows="2" placeholder="Note (required for every one of these)" aria-label="Note for the administrator action" value=${f.note} onInput=${(ev) => { f.note = ev.target.value; }}></textarea>
        <div class="flex gap-2" style="margin-top:6px;flex-wrap:wrap">
          ${adminBtn('export', 'Export this person', () => doAdmin('export', f), 'Download everything stored about this person. This is logged as a sensitive action.')}
          ${adminBtn('hold', 'Place a legal hold', () => doAdmin('hold', f), "Keeps this person's record even if they ask for erasure. Use only when a law or a court needs it.")}
          ${adminBtn('erase', 'Request erasure', () => doAdmin('erase', f), "Asks for this person's details to be removed or anonymised. A second administrator must approve it.")}
        </div>
        <div class="flex gap-2" style="margin-top:8px;flex-wrap:wrap">
          <input class="border rounded px-2 py-1.5 text-sm" placeholder="Hold id to release" aria-label="Legal hold id" value=${f.hold_id} onInput=${(ev) => { f.hold_id = ev.target.value; }} />
          ${adminBtn('release', 'Release that hold', () => doAdmin('release', f), "Ends a legal hold. The record can then be erased if the person asks.")}
        </div>
        <div class="flex gap-2" style="margin-top:8px;flex-wrap:wrap">
          <input class="border rounded px-2 py-1.5 text-sm" placeholder="Erasure request id to approve" aria-label="Erasure request id" value=${f.request_id} onInput=${(ev) => { f.request_id = ev.target.value; }} />
          ${adminBtn('approve', 'Approve that erasure (second administrator)', () => doAdmin('approve', f), 'Only a different administrator can approve an erasure. You cannot approve one you asked for.')}
        </div>
      </div>`);
    };

    return html`<div data-consent-person=${v.id || ''}>
      <div class="card p-4" style="margin-top:12px">
        <div class="flex items-center justify-between" style="gap:10px;flex-wrap:wrap">
          <div>
            <div style="font-size:1.05rem;font-weight:700">${v.display_name || '(no name on file)'}${v.business_name ? html` <span style="font-weight:400;color:#475569">· ${v.business_name}</span>` : null}</div>
            <div style="font-size:.78rem;color:#64748b">id ${v.id} · status ${v.status || ''}</div>
          </div>
          <div style="text-align:right">
            <span class="badge" data-lifecycle-label=${v.lifecycle || ''} style=${lifecycleChipStyle(v.lifecycle)}>${v.lifecycle_label || ''}</span>
            ${p.warm ? html`<div style="font-size:.78rem;color:#475569;margin-top:4px" data-warm-eligibility=${p.warm.eligible ? 'yes' : 'no'}>CoreSwift may hold this contact: <b>${p.warm.eligible ? 'yes' : 'no'}</b> — ${p.warm.reason}${inlineHint('warm', 'Answers whether CoreSwift may keep this contact as a lead. A record that never gave permission cannot be kept.')}</div>` : null}
          </div>
        </div>
        ${inConflict ? html`<div data-conflict-banner="1" style="margin-top:8px;padding:8px 12px;border-radius:8px;background:#fffbeb;border:1px solid #fcd34d;color:#92400e;font-size:.84rem"><b>An address on this record is in conflict.</b> Two people claim the same address. Settle the match in the merge-review queue before trusting permission for it.</div>` : null}
        <div style="margin-top:8px;font-size:.8rem;color:#475569">${ids.length} address(es): ${ids.map((i) => html`<span style="display:inline-block;margin:2px 6px 2px 0;padding:2px 6px;border-radius:6px;background:#f1f5f9">${i.kind} ${i.value}${i.in_conflict ? ' ⚠' : ''}${i.verification && i.verification !== 'unverified' ? ' ✓' : ''}
          <button type="button" title="Takes one email or phone number off this person. Other people's records are not touched." style="margin-left:4px;color:#b91c1c;background:none;border:none;cursor:pointer" onClick=${() => doUnlink(i.id)}>×</button></span>`)}</div>
        ${ids.length ? inlineHint('unlink', "Takes one email or phone number off this person. Other people's records are not touched.") : null}
      </div>

      ${msgBox(st.msg)}

      <div class="card p-4" style="margin-top:12px" data-suppressions="1">
        <div style="font-weight:600;margin-bottom:6px">Active suppressions ${active.length ? html`<span class="badge" style="background:#fee2e2;color:#991b1b;border:1px solid #fca5a5">${active.length}</span>` : html`<span class="badge" style="background:#f1f5f9;color:#475569">none</span>`}</div>
        ${active.length === 0 ? html`<div style="font-size:.82rem;color:#64748b">No active suppression on this person.</div>` : active.map((s) => html`<div style="border-top:1px solid #fee2e2;padding:6px 0;font-size:.84rem">
          <b>${s.reason}</b> · ${s.channel || 'all channels'} · ${s.purpose || 'all purposes'} · since ${when(s.effective_from)}${s.effective_until ? ' until ' + when(s.effective_until) : ''}
          ${canAdmin ? html`<span data-consent-control="lift" style="display:inline-flex;flex-direction:column;align-items:flex-start;vertical-align:top;margin-left:8px"><button type="button" class="btn btn-sm btn-outline" onClick=${() => { st.act = 'lift:' + s.event_id; renderApp(); }}>Lift…</button>${inlineHint('lift', 'Only lift a stop when the person asks you to start contact again. Say why and keep the evidence.')}</span>` : null}
          ${st.act === 'lift:' + s.event_id ? liftForm(s) : null}
        </div>`)}
      </div>

      <div class="card p-4" style="margin-top:12px" data-permission-grid="1">
        <div style="font-weight:600;margin-bottom:6px">Permission now <span style="font-weight:400;font-size:.78rem;color:#64748b">— every cell is the consent service's own answer. Each row is one address or phone number and each column is one reason you might contact them. Yes means they said you may; No means they have not said yes. Click a cell for its explanation.</span></div>
        ${rows.length === 0 ? html`<div style="font-size:.82rem;color:#64748b">This person has no address or number on file, so there is nothing to allow.</div>` : html`
        <div style="overflow-x:auto">
          <table style="border-collapse:collapse;font-size:.78rem">
            <thead><tr>
              <th style="text-align:left;padding:4px 8px">Address · channel</th>
              ${purposes.map((pu) => html`<th style="padding:4px 8px;text-align:left">${pu}</th>`)}
            </tr></thead>
            <tbody>
              ${rows.map((r) => html`<tr>
                <td style="padding:4px 8px;white-space:nowrap">${idLabel(p, r.identifier_id)}<div style="color:#64748b">${r.channel}</div></td>
                ${purposes.map((pu) => { const line = cellFor(r, pu); if (!line) return html`<td style="padding:4px 8px;color:#94a3b8">—</td>`;
                  const open = p.expl && p.expl.identifier_id === line.identifier_id && p.expl.channel === line.channel && p.expl.purpose === line.purpose;
                  return html`<td style="padding:4px 8px"><button type="button" data-permission-cell=${(line.allowed ? 'yes' : 'no')} style=${'border-radius:6px;padding:3px 8px;font-size:.75rem;cursor:pointer;white-space:nowrap;' + cellStyle(!!line.allowed) + (open ? ';box-shadow:0 0 0 2px #6366f1' : '')} onClick=${() => { p.expl = open ? null : line; renderApp(); }}>${line.allowed ? 'Yes — allowed' : 'No — not allowed'}</button></td>`;
                })}
              </tr>`)}
            </tbody>
          </table>
        </div>
        ${explainBox()}`}
        <div class="flex gap-2" style="margin-top:10px;flex-wrap:wrap">
          ${actBtn('stop', 'Stop all contact', 'Records that the person said no: an opt-out, a bounce or a complaint.')} ${actBtn('block', 'Block one channel', 'Records that the person said no: an opt-out, a bounce or a complaint.')} ${actBtn('proof', 'Add proof of permission', 'Records that the person said yes. Keep the exact words they agreed to.')} ${actBtn('test', 'Test a contact', 'Checks whether a message would be allowed right now. It does not send anything, and the check is logged.')}
          ${actBtn('link', 'Add an address', 'Adds another email or phone number to this person. It is their record, not a new one.')} ${actBtn('eng', 'Record an engagement', 'Records something the person did, like a reply or a booking. It is not permission to contact them.')} ${actBtn('merge', 'Merge…', 'Combines two records into one person. All their permissions and history are kept together.')} ${actBtn('split', 'Split / undo a merge', 'Undoes a merge when one record turned out to be two different people.')}
          ${canAdmin ? actBtn('admin', 'Export / hold / erase', 'Download everything stored about this person; keep the record under a legal hold; or ask for it to be erased.') : null}
        </div>
        ${st.act === 'stop' ? stopForm() : null}
        ${st.act === 'block' ? blockForm() : null}
        ${st.act === 'proof' ? proofForm() : null}
        ${st.act === 'test' ? testForm() : null}
        ${st.act === 'link' ? linkForm() : null}
        ${st.act === 'eng' ? engagementForm() : null}
        ${st.act === 'merge' ? mergeForm() : null}
        ${st.act === 'split' ? splitForm() : null}
        ${st.act === 'admin' ? adminForm() : null}
        ${!canAdmin ? html`<div style="font-size:.76rem;color:#64748b;margin-top:8px">Lifting a suppression, exporting, legal holds and approving an erasure need an account administrator.</div>` : null}
        ${st.exportResult ? html`<div data-export-result="1" style="margin-top:10px"><div style="font-weight:600;font-size:.85rem">Export — download everything stored about this person. This is logged as a sensitive action.
          <button type="button" class="btn btn-sm btn-outline" style="margin-left:8px" onClick=${() => {
            try {
              const blob = new Blob([JSON.stringify(st.exportResult, null, 2)], { type: 'application/json' });
              const a = document.createElement('a'); a.href = URL.createObjectURL(blob);
              a.download = 'consent-export-' + shortId(st.person && st.person.id) + '.json'; a.click();
              setTimeout(() => { try { URL.revokeObjectURL(a.href); } catch (e) {} }, 2000);
            } catch (e) { feedbackToast('Could not start the download', true); }
          }}>Download JSON</button></div><pre style="font-size:.72rem;white-space:pre-wrap;background:#0f172a;color:#e2e8f0;padding:8px;border-radius:8px;max-height:260px;overflow:auto">${JSON.stringify(st.exportResult, null, 1)}</pre></div>` : null}
        ${st.eraseRequestId ? html`<div style="margin-top:8px;font-size:.82rem">Erasure request <code>${st.eraseRequestId}</code> is waiting for a SECOND administrator to approve it.</div>` : null}
      </div>

      <div class="card p-4" style="margin-top:12px" data-timeline="1">
        <div class="flex items-center justify-between" style="gap:8px;flex-wrap:wrap;margin-bottom:6px">
          <div style="font-weight:600">Timeline <span style="font-weight:400;font-size:.78rem;color:#64748b">— Newest first. Open any entry to see the exact words the person agreed to, who recorded it and when it started.</span></div>
          <div class="flex gap-1" style="flex-wrap:wrap">
            ${[['all', 'All'], ['capture', 'Capture'], ['permission', 'Permission'], ['engagement', 'Engagement'], ['decision', 'Decision'], ['identity_change', 'Identity change']].map(([k, lab]) => html`<button type="button" class="btn btn-sm ${p.filter === k ? '' : 'btn-outline'}" onClick=${() => { p.filter = k; renderApp(); }}>${lab}</button>`)}
          </div>
        </div>
        ${timeline.length === 0 ? html`<div style="font-size:.82rem;color:#64748b">Nothing in the timeline for that filter.</div>` : timeline.map((e) => html`<div style="border-top:1px solid #e2e8f0;padding:6px 0;font-size:.83rem">
          <div class="flex items-center justify-between" style="gap:8px;flex-wrap:wrap">
            <div><span class="badge" style="background:#eef2ff;color:#3730a3">${e.item}</span> ${evSummary(e)}</div>
            <div style="color:#64748b;font-size:.76rem">${when(e.occurred_at)}</div>
          </div>
          ${e.item === 'permission' ? html`<button type="button" class="btn btn-sm btn-outline" style="margin-top:4px" onClick=${() => { p.openEv[e.id] = !p.openEv[e.id]; renderApp(); }}>${p.openEv[e.id] ? 'Hide wording and source' : 'Show wording, version, source and who recorded it'}</button>` : null}
          ${e.item === 'permission' ? (p.openEv[e.id] ? evDetail(e) : null) : null}
        </div>`)}
        ${(p.events || []).length >= 200 ? html`<button type="button" class="btn btn-sm btn-outline" style="margin-top:8px" onClick=${loadOlder}>Load older</button>` : null}
      </div>
    </div>`;
  };

  /* ── render: merge-review queue ────────────────────────────────────────────────────────── */

  const reviewView = () => {
    if (st.reviewErr) return html`<div class="card p-3" style="color:#991b1b">${st.reviewErr}</div>`;
    if (st.reviews === null) return html`<div class="card p-3" style="color:#64748b">Loading the queue…</div>`;
    if (!st.reviews.length) return html`<div class="card p-3" style="color:#64748b">Every possible duplicate waiting for a person to look at would appear here. Nothing is waiting right now.</div>`;
    return st.reviews.map((item) => {
      const d = reviewState(item.id);
      const side = (v) => html`<div class="card p-3" style="flex:1;min-width:220px">
        <div style="font-weight:600">${v.display_name || '(no name)'}${v.business_name ? ' · ' + v.business_name : ''}</div>
        <div style="margin:4px 0"><span class="badge" style=${lifecycleChipStyle(v.lifecycle)}>${v.lifecycle_label}</span></div>
        <div style="font-size:.78rem;color:#475569">${(v.identifiers || []).map((i) => i.kind + ' ' + i.value + (i.in_conflict ? ' (conflict)' : '')).join(' · ')}</div>
        <div style="font-size:.72rem;color:#94a3b8">id ${v.id}</div>
      </div>`;
      return html`<div class="card p-4" style="margin-top:12px" data-review-item=${item.id}>
        <div style="font-weight:600;margin-bottom:6px">Possible match · score ${item.score} · ${item.note || 'no note'}</div>
        <div style="margin-bottom:8px">${(item.signals || []).map((s) => html`<span class="badge" style="background:#fef3c7;color:#92400e;margin-right:4px">${s}</span>`)}</div>
        <div class="flex gap-3" style="flex-wrap:wrap">
          ${side(item.left)}
          <div style="align-self:center;font-weight:700;color:#94a3b8">vs</div>
          ${side(item.right)}
        </div>
        <div class="flex gap-2" style="margin-top:8px;flex-wrap:wrap">
          <button type="button" class="btn btn-sm ${d.pick === 'left' ? '' : 'btn-outline'}" onClick=${() => { d.pick = d.pick === 'left' ? null : 'left'; renderApp(); }}>Keep LEFT, merge right into it</button>
          <button type="button" class="btn btn-sm ${d.pick === 'right' ? '' : 'btn-outline'}" onClick=${() => { d.pick = d.pick === 'right' ? null : 'right'; renderApp(); }}>Keep RIGHT, merge left into it</button>
          <button type="button" class="btn btn-sm btn-outline" onClick=${() => doDismiss(item)} disabled=${d.busy}>Dismiss — two separate people</button>
        </div>
        ${inlineHint('dismiss', 'Says these two records are different people, so they stay separate.')}
        <textarea class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" rows="2" placeholder="Note (required for merge or dismiss)" aria-label="Note for this match review" value=${d.note} onInput=${(ev) => { d.note = ev.target.value; }}></textarea>
        <label style="display:block;font-size:.83rem;margin-top:6px"><input type="checkbox" checked=${d.confirmed} onChange=${(ev) => { d.confirmed = ev.target.checked; renderApp(); }} /> I confirm these are the same person. I understand do-not-contact will cover both and consent will not widen.</label>
        ${msgBox(d.msg)}
        <button type="button" class="btn btn-primary btn-sm" style="margin-top:6px" disabled=${d.busy} onClick=${() => doMerge(item)}>Merge the chosen side</button>
        <div style="font-size:.75rem;color:#94a3b8;margin-top:4px">Nothing is preselected. Pick a side and tick the box.</div>
      </div>`;
    });
  };

  /* ── render: import ────────────────────────────────────────────────────────────────────── */

  const importView = () => {
    const sig = fileSig(st.importText);
    const commitAllowed = !!(st.dry && st.dry.batch_id && st.drySig === sig && !st.committed);
    return html`<div class="card p-4" style="margin-top:12px">
      <div style="font-weight:600;margin-bottom:6px">Import permission records</div>
      <p style="font-size:.82rem;color:#475569">Always run the <b>dry run</b> first. Nothing is written by it. The commit button unlocks only for the same file you dry-ran.</p>
      <input type="file" accept=".csv,.json,text/csv,application/json" aria-label="Import file" onChange=${(ev) => {
        const f = ev.target.files && ev.target.files[0]; if (!f) return;
        st.importFileName = f.name; st.dry = null; st.drySig = null; st.committed = null; st.importErr = null;
        const rd = new FileReader();
        rd.onload = () => { st.importText = String(rd.result || ''); renderApp(); };
        rd.readAsText(f);
      }} />
      <div style="font-size:.76rem;color:#64748b;margin:6px 0">CSV columns: source_record_id, email, phone, name, business, collected_at, opted_out (yes/no), perm_channel, perm_purpose, perm_text, perm_version, perm_evidence, perm_captured_at. (A JSON array of rows also works.)</div>
      <textarea class="border rounded px-2 py-1.5 text-sm w-full" rows="6" placeholder="Paste the CSV here (or choose a file above)" aria-label="Import rows" value=${st.importText} onInput=${(ev) => { st.importText = ev.target.value; st.dry = null; st.drySig = null; st.committed = null; renderApp(); }}></textarea>
      <div class="flex gap-2" style="margin-top:6px;flex-wrap:wrap">
        <button type="button" class="btn btn-primary btn-sm" disabled=${st.importBusy} onClick=${runDry} title="Bring in old opt-outs from a list. Run the dry run first: it shows what would change without changing anything.">${st.importBusy ? 'Working…' : 'Run the dry run'}</button>
        <button type="button" class="btn btn-secondary btn-sm" disabled=${!commitAllowed || st.importBusy} onClick=${runCommit}>Commit this file</button>
        ${st.importFileName ? html`<span style="font-size:.78rem;color:#64748b">File: ${st.importFileName}</span>` : null}
      </div>
      ${inlineHint('import', 'Bring in old opt-outs from a list. Run the dry run first: it shows what would change without changing anything.')}
      ${st.importErr ? msgBox({ ok: false, text: st.importErr }) : null}
      ${st.dry ? html`<div data-import-dry="1" style="margin-top:10px">
        <div style="font-weight:600;font-size:.88rem">Dry run ${st.dry.batch_id} — nothing was written</div>
        <div style="margin:4px 0;font-size:.82rem">${Object.keys(st.dry.counts || {}).map((k) => html`<span class="badge" style="background:#f1f5f9;color:#334155;margin-right:4px">${k}: ${st.dry.counts[k]}</span>`)}</div>
        <div style="overflow-x:auto"><table style="font-size:.78rem;border-collapse:collapse;width:100%">
          <thead><tr><th style="text-align:left;padding:3px 6px">#</th><th style="text-align:left;padding:3px 6px">Source record</th><th style="text-align:left;padding:3px 6px">Status</th><th style="text-align:left;padding:3px 6px">What it means</th></tr></thead>
          <tbody>${(st.dry.rows || []).map((r) => html`<tr style="border-top:1px solid #e2e8f0">
            <td style="padding:3px 6px">${r.row_number}</td>
            <td style="padding:3px 6px">${r.source_record_id}</td>
            <td style="padding:3px 6px">${r.status}</td>
            <td style="padding:3px 6px">${(r.codes || []).map(codeSentence).join(' ')}</td>
          </tr>`)}</tbody>
        </table></div>
        ${st.drySig === sig ? html`<div style="font-size:.8rem;color:#065f46;margin-top:6px">The commit button is unlocked for THIS file.</div>` : html`<div style="font-size:.8rem;color:#92400e;margin-top:6px">The file changed after this dry run — run the dry run again.</div>`}
      </div>` : null}
      ${st.committed ? html`<div data-import-committed="1" style="margin-top:10px">
        <div style="font-weight:600;font-size:.88rem">Committed ${st.committed.batch_id}</div>
        <div style="margin:4px 0;font-size:.82rem">${Object.keys(st.committed.counts || {}).map((k) => html`<span class="badge" style="background:#ecfdf5;color:#065f46;margin-right:4px">${k}: ${st.committed.counts[k]}</span>`)}</div>
        <div style="overflow-x:auto"><table style="font-size:.78rem;border-collapse:collapse;width:100%">
          <thead><tr><th style="text-align:left;padding:3px 6px">#</th><th style="text-align:left;padding:3px 6px">Source record</th><th style="text-align:left;padding:3px 6px">Status</th><th style="text-align:left;padding:3px 6px">What it means</th></tr></thead>
          <tbody>${(st.committed.rows || []).map((r) => html`<tr style="border-top:1px solid #e2e8f0">
            <td style="padding:3px 6px">${r.row_number}</td><td style="padding:3px 6px">${r.source_record_id}</td><td style="padding:3px 6px">${r.status}</td>
            <td style="padding:3px 6px">${(r.codes || []).map(codeSentence).join(' ')}</td>
          </tr>`)}</tbody>
        </table></div>
      </div>` : null}
      <div style="border-top:1px solid #e2e8f0;margin-top:12px;padding-top:10px">
        <div style="font-weight:600;font-size:.86rem">Look up an import report</div>
        <div style="font-size:.78rem;color:#475569">Shows what happened to each row of your import: added, skipped or refused.</div>
        <div class="flex gap-2" style="margin-top:4px;flex-wrap:wrap">
          <input class="border rounded px-2 py-1.5 text-sm" style="flex:1;min-width:220px" placeholder="Import batch id" aria-label="Import batch id" value=${st.importReportId} onInput=${(ev) => { st.importReportId = ev.target.value; }} />
          <button type="button" class="btn btn-secondary btn-sm" onClick=${lookImportReport}>Look up this report</button>
        </div>
        ${st.importReportErr ? msgBox({ ok: false, text: st.importReportErr }) : null}
        ${st.importReport ? html`<div data-import-report="1" style="margin-top:6px;font-size:.8rem">
          <div>Batch ${st.importReport.batch_id} · ${st.importReport.dry_run ? 'dry run' : 'committed'}</div>
          <div>${Object.keys(st.importReport.counts || {}).map((k) => html`<span class="badge" style="background:#f1f5f9;color:#334155;margin-right:4px">${k}: ${st.importReport.counts[k]}</span>`)}</div>
          <div style="overflow-x:auto"><table style="font-size:.78rem;border-collapse:collapse;width:100%">
            <tbody>${(st.importReport.rows || []).map((r) => html`<tr style="border-top:1px solid #e2e8f0"><td style="padding:3px 6px">${r.row_number}</td><td style="padding:3px 6px">${r.source_record_id}</td><td style="padding:3px 6px">${r.status}</td><td style="padding:3px 6px">${(r.codes || []).map(codeSentence).join(' ')}</td></tr>`)}</tbody>
          </table></div>
        </div>` : null}
      </div>
    </div>`;
  };

  /* ── render: consent wording ───────────────────────────────────────────────────────────── */

  const wordingView = () => {
    if (st.wordingErr) return html`<div class="card p-3" style="color:#991b1b">${st.wordingErr}</div>`;
    if (!st.wordings) return html`<div class="card p-3" style="color:#64748b">Loading the wording…</div>`;
    const editable = !!st.wordings.editable;
    return html`<div class="card p-4" style="margin-top:12px" data-consent-wordings="1">
      <div style="font-weight:600;margin-bottom:4px">Consent wording</div>
      <p style="font-size:.82rem;color:#475569">These three statements are what the contest entry form shows and what each grant records as its exact wording. Changing one here changes it for the next entry only; every past grant keeps the wording it was given under.</p>
      ${msgBox(st.wordingMsg)}
      ${(st.wordings.wordings || []).map((w) => html`<div style="border-top:1px solid #e2e8f0;padding:8px 0">
        <div style="font-weight:600;font-size:.86rem">${w.purpose} <span style="font-weight:400;color:#64748b">— ${w.description}</span></div>
        ${st.wordingEdit && st.wordingEdit.purpose === w.purpose ? html`<div style="margin-top:6px">
          <input class="border rounded px-2 py-1.5 text-sm" style="width:170px" placeholder="Version (e.g. 2027-01-01.2)" aria-label="Wording version" value=${st.wordingEdit.version} onInput=${(ev) => { st.wordingEdit.version = ev.target.value; }} />
          <textarea class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" rows="3" aria-label="Wording text" value=${st.wordingEdit.text} onInput=${(ev) => { st.wordingEdit.text = ev.target.value; }}></textarea>
          <div class="flex gap-2" style="margin-top:6px">
            <button type="button" class="btn btn-primary btn-sm" onClick=${() => saveWording(w.purpose)}>Save wording</button>
            <button type="button" class="btn btn-outline btn-sm" onClick=${() => { st.wordingEdit = null; renderApp(); }}>Cancel</button>
          </div>
        </div>` : html`<div style="font-size:.84rem;margin-top:4px">${w.usable ? w.text : '(no usable wording row on file — the entry form will show nothing for this box)'}</div>
        <div style="font-size:.76rem;color:#64748b;margin-top:2px">version ${w.version || '—'}${w.updated_at ? ' · updated ' + when(w.updated_at) : ''}
          ${editable ? html`<button type="button" class="btn btn-sm btn-outline" style="margin-left:8px" onClick=${() => { st.wordingMsg = null; st.wordingEdit = { purpose: w.purpose, version: w.version || '', text: w.text || '' }; renderApp(); }}>Edit</button>` : null}
        </div>`}
      </div>`)}
      ${!editable ? html`<div style="font-size:.78rem;color:#64748b;margin-top:6px">Only an account administrator can edit the wording.</div>` : null}
    </div>`;
  };

  /* ── render: the screen ────────────────────────────────────────────────────────────────── */

  const statusBanner = () => {
    if (st.statusErr) return html`<div style="margin:8px 0;padding:8px 12px;border-radius:8px;background:#fef2f2;border:1px solid #fecaca;color:#991b1b;font-size:.85rem">${st.statusErr}</div>`;
    if (!st.status) return null;
    if (!st.status.connected) {
      return html`<div data-consent-disconnected="1" style="margin:8px 0;padding:8px 12px;border-radius:8px;background:#fffbeb;border:1px solid #fcd34d;color:#92400e;font-size:.85rem">
        <b>The consent service is not connected${st.status.credential_configured === false ? ' for this account' : ''} yet.</b>
        ${!st.status.service_configured ? 'The service address is not set for this installation.' : 'This account has no consent credential yet.'}
        Nothing can be read or changed here until that is done. You can still read and edit the consent wording below.
      </div>`;
    }
    return html`<div data-consent-connected="1" style="margin:8px 0;padding:6px 12px;border-radius:8px;background:#f0f9ff;border:1px solid #bae6fd;color:#075985;font-size:.82rem">
      Connected as <b>${st.status.signed_in_as || ''}</b> · your role here: <b>${st.status.role === 'admin' ? 'administrator' : 'operator'}</b> (reads and records; lifting a suppression, export, legal holds and approving an erasure need an account administrator)
    </div>`;
  };

  const findView = () => html`<div class="card p-4" style="margin-top:12px" data-consent-find="1">
    <div style="font-weight:600;margin-bottom:6px">Find a person</div>
    <div class="flex gap-2" style="flex-wrap:wrap">
      <select class="border rounded px-2 py-1.5 text-sm" aria-label="Search by" value=${st.qKind} onChange=${(ev) => { st.qKind = ev.target.value; st.results = null; st.searchErr = null; renderApp(); }}>
        <option value="email">Email</option><option value="phone">Phone</option><option value="social">Social handle</option>
        <option value="external_id">External ID</option><option value="name">Name</option><option value="business">Business</option>
      </select>
      ${(st.qKind === 'social' || st.qKind === 'external_id') ? html`<input class="border rounded px-2 py-1.5 text-sm" style="width:130px" placeholder="namespace" aria-label="Identifier namespace" value=${st.qNs} onInput=${(ev) => { st.qNs = ev.target.value; }} />` : null}
      <input class="border rounded px-2 py-1.5 text-sm" style="flex:1;min-width:180px" placeholder=${st.qKind === 'name' || st.qKind === 'business' ? 'At least two characters…' : 'Type the exact address, number or handle…'} aria-label="Search text" value=${st.q} onInput=${(ev) => { st.q = ev.target.value; }} onKeyDown=${(ev) => { if (ev.key === 'Enter') search(); }} />
      <button type="button" class="btn btn-primary btn-sm" disabled=${st.searching} onClick=${search} title="Find a person before you contact them. Type any part of their email, phone, name or business.">${st.searching ? 'Searching…' : 'Search'}</button>
      <button type="button" class="btn btn-secondary btn-sm" onClick=${doResolve} title="Looks up whether this person is already known and links the new detail to them.">Is this already known?</button>
      ${st.results !== null ? html`<button type="button" class="btn btn-outline btn-sm" onClick=${() => { st.results = null; st.searchErr = null; renderApp(); }}>Clear</button>` : null}
    </div>
    <div class="flex gap-3" style="flex-wrap:wrap;margin-top:2px">
      ${inlineHint('search', 'Find a person before you contact them. Type any part of their email, phone, name or business.')}
      ${inlineHint('resolve', 'Looks up whether this person is already known and links the new detail to them.')}
    </div>
    <div style="font-size:.76rem;color:#64748b;margin-top:4px">Name and business match from the start of the text and need two characters. Searches go in the POST body so addresses never sit in a URL.</div>
    ${st.searchErr ? msgBox({ ok: false, text: st.searchErr }) : null}
    ${st.resolveErr ? msgBox({ ok: false, text: st.resolveErr }) : null}
    ${st.resolveOut ? html`<div data-resolve-result="1" style="margin-top:8px;padding:8px 12px;border-radius:8px;background:#f0f9ff;border:1px solid #bae6fd;font-size:.84rem">
      <b>Lookup answer:</b> ${st.resolveOut.outcome}${st.resolveOut.lifecycle ? ' · ' + st.resolveOut.lifecycle : ''}${st.resolveOut.suppressed ? ' · suppressed' : ''}
      ${st.resolveOut.identity_id ? html` <button type="button" class="btn btn-sm btn-outline" style="margin-left:6px" onClick=${() => openPerson(st.resolveOut.identity_id)}>Open this person</button>` : html` <span style="color:#64748b">No single person is named for this (nothing was created).</span>`}
      ${(st.resolveOut.review_ids || []).length ? html`<div>This opened ${st.resolveOut.review_ids.length} review item(s) — look in Merge review.</div>` : null}
    </div>` : null}
  </div>
  ${searchResults()}
  ${personView()}`;

  return html`<div data-consent-screen="1">
    <div class="flex items-center justify-between" style="gap:10px;flex-wrap:wrap">
      <div>
        <h1 style="font-size:1.25rem;font-weight:700">Consent & permissions</h1>
        <div style="font-size:.82rem;color:#64748b">Find a person, see what the consent service says, and record what happened. This screen shows the service's answers; it does not work permission out for itself.</div>
      </div>
      <div class="flex gap-1" style="flex-wrap:wrap">${tabs.map(([id, label]) => tabBtn(id, label))}</div>
    </div>
    ${statusBanner()}
    ${st.tab === 'people' ? findView() : null}
    ${st.tab === 'reviews' ? html`<div class="card p-4" style="margin-top:12px" data-review-request="1">
      <div style="font-weight:600;margin-bottom:4px">Ask for a review</div>
      <div style="font-size:.8rem;color:#475569">Asks a person to look at two records that might be the same person.</div>
      <div class="flex gap-2" style="flex-wrap:wrap;margin-top:6px">
        <input class="border rounded px-2 py-1.5 text-sm" style="flex:1;min-width:220px" placeholder="First person's id" aria-label="First identity id" value=${st.reviewNew.left_id} onInput=${(ev) => { st.reviewNew.left_id = ev.target.value; }} />
        <input class="border rounded px-2 py-1.5 text-sm" style="flex:1;min-width:220px" placeholder="Second person's id" aria-label="Second identity id" value=${st.reviewNew.right_id} onInput=${(ev) => { st.reviewNew.right_id = ev.target.value; }} />
      </div>
      <input class="border rounded px-2 py-1.5 text-sm w-full" style="margin-top:6px" placeholder="Why do you think they may be the same person? (required)" aria-label="Note for the review request" value=${st.reviewNew.note} onInput=${(ev) => { st.reviewNew.note = ev.target.value; }} />
      <div class="flex gap-2" style="margin-top:6px;flex-wrap:wrap;align-items:center">
        <button type="button" class="btn btn-primary btn-sm" onClick=${doRequestReview}>Ask for a review</button>
        <button type="button" class="btn btn-outline btn-sm" onClick=${loadReviews}>Refresh the queue</button>
        <span style="font-size:.78rem;color:#64748b">Every possible duplicate waiting for a person to look at. These sit below.</span>
      </div>
      ${msgBox(st.reviewNewMsg)}
    </div>${reviewView()}` : null}
    ${st.tab === 'import' ? importView() : null}
    ${st.tab === 'wording' ? wordingView() : null}
  </div>`;
};

register({
  nav: [
    { order: 14, id: 'consent', label: 'Consent & permissions', icon: '🛡️' },
  ],
  views: { consent: ConsentScreen },
});

/* ── inline guide for the screen this module owns ───────────────────────────────────────────
   David's rule: the guide lives where the person does the thing, in ONE unit with the screen. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  consent: {
    title: 'Consent & permissions',
    desc: 'The consent screen finds a person and shows what the shared consent service says about them: the lifecycle label, a grid of every address and channel against every purpose (each cell says yes or no in words, with its own explanation when clicked), the active suppressions above the grid, and the full timeline. From here you can stop all contact, block one channel, add proof of permission (with the exact wording, its version, the date and an evidence reference), test a contact without sending anything, merge or split people, settle a possible match in the review queue, import a list (always a dry run first), and edit the three consent wording statements the contest entry form shows. Nothing on this screen decides permission itself — it shows the service\'s own answers. Lifting a suppression, exporting, legal holds and approving an erasure need an account administrator.',
    actions: ['Find a person and open their permission grid', 'Test a contact (sends nothing, is logged)', 'Add proof of permission', 'Lift a suppression as an administrator', 'Run an import dry run first'],
  },
});
