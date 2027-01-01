/* IncentiveSwift admin console — module `campaigns`.
 *
 * Screens owned here: campaigns.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, S, html, renderApp, viewState, register } from '../core.js';

const MECHANICS = [
  { id: 'score_reveal', label: 'Score Reveal' },
  { id: 'spin_wheel', label: 'Spin Wheel' },
  { id: 'scratch_card', label: 'Scratch Card' },
  { id: 'personality', label: 'Personality Quiz' },
  { id: 'calculator', label: 'Calculator' },
  { id: 'mystery', label: 'Mystery Reveal' },
  { id: 'countdown', label: 'Countdown Timer' },
  { id: 'poll', label: 'Poll' },
  { id: 'chat', label: 'Chat Funnel' },
  { id: 'leaderboard', label: 'Leaderboard' },
  { id: 'raffle', label: 'Raffle & Giveaway' },
  { id: 'long_form_qualifier', label: 'Long-Form Qualifier' },
  { id: 'quiz', label: 'Quiz' },
  { id: 'loyalty', label: 'Loyalty' },
  { id: 'b2b_loyalty', label: 'B2B Loyalty' },
];


const MECHANIC_DEFAULT_CONFIG = {
  score_reveal: { tiers: [{ min: 0, max: 100, label: 'Bronze', message: 'Keep going!' }] },
  // A NEW Spin Wheel / Scratch Card campaign must be PLAYABLE the moment it is created. These two
  // used to seed `{ prize_pool: { prizes: [] } }` — an empty pool, which the draw refuses with
  // "This campaign isn't ready to play yet", so a first-time operator created a dead campaign and
  // had no way to learn the prize shape (measured 2026-11-09: a spin on a default-created campaign
  // answered 409, and a pool whose prize entries used `type` instead of `prize_type` answered
  // "Invalid prize_pool config: missing field `prize_type`"). The seed is now one real win prize
  // and one real no-win slice in the engine's OWN vocabulary (`PrizeConfig` in
  // src/mechanics/prize_draw.rs: id, label, weight and prize_type are required; `lose` is the
  // no-win type).
  spin_wheel: { prize_pool: { prizes: [
    { id: 'p1', label: '10% off', color: '#0ea5e9', weight: 1, prize_type: 'discount' },
    { id: 'p2', label: 'Try again', color: '#cbd5e1', weight: 3, prize_type: 'lose' }
  ] } },
  scratch_card: { win_probability: 0.5, prize_pool: { prizes: [
    { id: 'p1', label: '10% off', color: '#0ea5e9', weight: 1, prize_type: 'discount' },
    { id: 'p2', label: 'Try again', color: '#cbd5e1', weight: 3, prize_type: 'lose' }
  ] } },
  personality: {
    // Two options per question, in the order the player sees them: the FIRST counts as A and the
    // SECOND as B. Add one entry per question, e.g.
    //   { "question": "…", "options": ["…", "…"] }
    questions: [],
    // The four result labels, IN THIS ORDER: 0 Balanced, 1 Driver, 2 Analyzer, 3 Neutral. Leave the
    // labels empty to keep the engine's own. A quiz with no questions cannot be played.
    outcomes: [
      { label: 'Balanced', description: '' },
      { label: 'Driver', description: '' },
      { label: 'Analyzer', description: '' },
      { label: 'Neutral', description: '' }
    ]
  },
  calculator: { formula: '' },
  mystery: { reward: { label: 'Mystery Reward' } },
  countdown: { target_at: '2026-12-31T23:59:59Z' },
  poll: { question: 'Your question here?', options: ['Yes', 'No'] },
  chat: { chat_flow: ['Welcome! How can we help you today?'], system_prompt: 'You are a friendly sales assistant.' },
  leaderboard: {},
  raffle: {},
  long_form_qualifier: { rules: [], outcomes: [], sections: [] },
  quiz: { passing_score: 70 },
  loyalty: {},
  b2b_loyalty: {},
};

// The per-visitor daily cap the prize engine ALREADY enforces (`config.max_spins_per_day`,
// read by src/mechanics/prize_draw.rs -> check_daily_spin_limit, counted per visitor per day in
// `campaign_daily_limits`). It had NO control anywhere in the console, so every spin-wheel /
// scratch-card campaign was farmable: measured live 2026-11-18, one address spun three times and
// collected three prizes and three redemption codes, because the operator could only reach the
// knob by hand-editing the raw Config (JSON) box and nothing told them it existed.
// 0 / blank = unlimited (the engine's own default when the key is absent).

const cfgMaxSpins = (json) => {
  try {
    const o = json && json.trim() ? JSON.parse(json) : {};
    const n = o && o.max_spins_per_day;
    return (n === undefined || n === null) ? '' : String(n);
  } catch (e) { return ''; }
};

const setCfgMaxSpins = (cf, raw) => {
  let o;
  try { o = cf.config && cf.config.trim() ? JSON.parse(cf.config) : {}; } catch (e) { return; }
  const n = parseInt(raw, 10);
  if (!raw || isNaN(n) || n <= 0) { delete o.max_spins_per_day; } else { o.max_spins_per_day = n; }
  cf.config = JSON.stringify(o, null, 2);
  // Keep the raw box in step: `config` is replaced WHOLESALE on save, so the JSON box must never
  // carry a stale copy of what this control just changed.
  const ta = document.getElementById('cfgJson');
  if (ta) { ta.value = cf.config; }
};

// Campaign theme (surface_config.theme) contract defaults — mirror backend src/theme.rs.

const THEME_DEFAULTS = {
  primary_color: '#2563eb',
  accent_color: '#7c3aed',
  background_color: '#ffffff',
  text_color: '#1e293b',
  button_text_color: '#ffffff',
  font_family: 'Inter, system-ui, sans-serif',
  border_radius: '12',
  dark_mode: false,
};

const FONT_OPTIONS = [
  'Inter, system-ui, sans-serif',
  'system-ui, -apple-system, sans-serif',
  'Georgia, "Times New Roman", serif',
  'ui-monospace, SFMono-Regular, monospace',
  'Poppins, system-ui, sans-serif',
];


const Campaigns = () => {
  const st = viewState('campaigns', { list: [], showModal: false, editItem: null, search: '', theme: null, themeErr: '', themeSaved: '', embedItem: null, embed: null, embedErr: '', embedCopied: '', deliveryItem: null, deliveryLegs: null, deliveryTargets: null, deliveryErr: '', deliverySaved: '', boostItem: null, boostCfg: null, boostLoaded: false, boostOn: false, boostType: 'dining_voucher', boostAmount: '50', boostDest: '', boostSender: '', boostBusiness: '', boostWin: true, boostRedeem: true, boostDests: null, boostDestsErr: '', boostErr: '', boostSaved: '', fieldsItem: null, fields: null, fieldsErr: '', fieldsSaved: '', fieldsForm: { field_label: '', field_type: 'text', required: false, options: '' }, cloneMsg: '', cloneErr: '', linkItem: null, links: null, linkTargets: null, linkErr: '', linkMsg: '', linkPick: '', linkSaving: false, drawItem: null, drawEntries: null, drawErr: '', drawMsg: '', redirectsItem: null, redirects: null, redirectsErr: '', redirectsMsg: '', redirectDraft: null, redirectChoices: null, redirectFallback: null, redirectPreview: null, redirectPreviewErr: '', dests: [] });
  // A quiz campaign keeps its questions in the `questions` table (POST /campaigns/:slug/questions),
  // so the list payload cannot carry a count. Ask each quiz's OWN endpoint once per screen load and
  // stamp `question_count` on the row, so `needsQuizQuestions` can warn before the link is shared.
  // A failed read leaves the count UNKNOWN (no badge) rather than claiming zero — a wrong badge is
  // the same class of lie as a missing one.
  const fillQuestionCounts = (rows) => {
    const quizzes = (rows || []).filter((c) => c && c.type === 'quiz' && c.slug);
    if (!quizzes.length) { return; }
    Promise.all(quizzes.map((c) => API.get('/campaigns/' + encodeURIComponent(c.slug) + '/questions')
      .then((d) => { c.question_count = ((d && d.questions) || []).length; })
      .catch(() => {})))
      .then(() => renderApp());
  };
  const load = async () => {
    try { const data = await API.get('/campaigns'); st.list = Array.isArray(data) ? data : (data.campaigns || []); renderApp(); fillQuestionCounts(st.list); } catch(e) { console.error(e); }
    // Account destination presets (kanban t_86868d36): picked into a redirect URL, never retyped.
    try { const dd = await API.get('/library/destinations'); st.dests = (dd && dd.items) || []; renderApp(); } catch(e) { st.dests = []; }
  };
  if (!st._loaded) { st._loaded = true; load(); }

  const show = (item) => {
    st.editItem = item || null;
    st.theme = null;
    st.campaignFormSeeded = false;   // the form draft seeds ON OPEN, never per render

    st.themeErr = ''; st.themeSaved = '';
    if (item && item.slug) {
      // kanban t_f4bd1f6c -- the theme READ used to be GET /api/v1/admin/campaigns/{id}/surface.
      // That route is operator-only: the fleet's admin_guard (security::auth::admin_guard) checks the
      // role on EVERY /api/v1/admin/* path and answers 403 {"code":403,"error":"Admin role required"}
      // for the company_admin this console's own form signs in -- and the .catch() that used to sit
      // here rendered THEME_DEFAULTS, so the editor showed defaults as if they were the campaign's
      // theme. The public embed contract (GET /api/v1/embed/campaign/:slug, the route the Embed panel
      // below already calls) returns the SAME resolve_theme(surface_config) the admin GET returned;
      // the theme is public data either way (it is inlined into /play/{slug} and the widget CSS).
      // A read failure is now VISIBLE: st.themeErr is rendered, never a silent fallback.
      API.get('/embed/campaign/' + item.slug)
        .then(d => {
          if (d && d.theme) { st.theme = d.theme; st.themeErr = ''; }
          else { st.theme = null; st.themeErr = 'the server returned no theme for this campaign'; }
          renderApp();
        })
        .catch(e => { st.theme = null; st.themeErr = e.message; renderApp(); });
    }
    st.showModal = true;
    renderApp();
  };
  const hide = () => { st.showModal = false; renderApp(); };
  const save = async (data) => {
    try { if(st.editItem && st.editItem.id) await API.put('/campaigns/' + (st.editItem.slug || st.editItem.id), data); else await API.post('/campaigns', data); st.showModal = false; load(); } catch(e){ const cf2 = viewState('campaign_form', {}); cf2.formErr = 'The campaign could not be saved — ' + e.message; renderApp(); }
  };
  // ── DELETE IS THE ONLY THING THAT REMOVES DATA (David, 2026-12-11) ───────────────────
  // The old one-press confirm said "wins already recorded are kept", which was not true of the
  // campaign's entries. A delete now opens a dialog that states the REAL numbers (asked from the
  // server), offers the two non-destructive exits — "Download this campaign's data" and "Pause it
  // instead" — and only destroys the campaign after the operator TYPES DELETE.
  const openDelete = async (item) => {
    st.deleteItem = item; st.deleteImpact = null; st.deleteErr = ''; st.deleteTyped = '';
    st.deleteMsg = ''; renderApp();
    try { st.deleteImpact = await API.get('/campaigns/' + (item.slug || item.id) + '/impact'); }
    catch (e) { st.deleteErr = 'The server could not count this campaign\'s data — ' + e.message; }
    renderApp();
  };
  const closeDelete = () => { st.deleteItem = null; st.deleteImpact = null; st.deleteErr = ''; st.deleteTyped = ''; renderApp(); };
  const downloadCampaignData = async (item) => {
    try {
      const token = sessionStorage.getItem('is_token');
      const r = await fetch(window.location.origin + '/api/v1/campaigns/' + (item.slug || item.id) + '/export.csv',
                            { headers: token ? { Authorization: 'Bearer ' + token } : {} });
      if (!r.ok) {
        let msg = 'the server refused the download';
        try { const d = await r.json(); msg = d.error || d.message || msg; } catch (e) {}
        throw new Error(msg);
      }
      const blob = await r.blob();
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url; a.download = (item.slug || 'campaign') + '-data.csv';
      document.body.appendChild(a); a.click(); a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 4000);
      st.deleteMsg = 'Downloaded this campaign\'s data.';
      renderApp();
    } catch (e) {
      st.deleteErr = 'The download failed — ' + e.message;
      renderApp();
    }
  };
  const confirmDelete = async () => {
    if (!st.deleteItem || st.deleteTyped !== 'DELETE') return;
    st.deleteErr = ''; st.deleteMsg = '';
    try {
      await API.del('/campaigns/' + (st.deleteItem.slug || st.deleteItem.id));
      const name = st.deleteItem.name;
      st.deleteItem = null; st.deleteImpact = null; st.deleteTyped = '';
      st.statusMsg = 'Deleted "' + name + '". Its data went with it — that is why the other buttons exist.';
      await load();
    } catch (e) { st.deleteErr = e.message; renderApp(); }
  };
  const pauseInsteadOfDelete = async () => {
    const item = st.deleteItem; if (!item) return;
    st.deleteItem = null; st.deleteImpact = null; st.deleteTyped = '';
    await setCampaignStatus(item, 'paused');
  };

  // ── Embed producer (kanban t_bf1978d6) ─────────────────────────────────────────────────
  // The served public guide §Embedding Campaigns promises this on the campaign detail view:
  // "click the Embed button to get options: Direct Link / Iframe Embed / Widget Script".
  // Until this panel existed the only producer UI on the box was the admin-GATED Operator
  // Console panel 19, so no TENANT could reach the Widget Script option the marketing pages
  // sell.  Both calls are tenant-scoped on the server: GET /api/v1/embed/campaign/:slug and
  // POST|DELETE /api/v1/campaigns/:slug/widget-snippet (owned_campaign -> 404 for a foreign
  // campaign, never 403).  Every value shown is ABSOLUTE, because these strings are pasted
  // onto the customer's own site where a relative /play/... would resolve to their domain.
  const legacyCopy = (text) => {
    const ta = document.createElement('textarea');
    ta.value = text; ta.setAttribute('readonly', ''); ta.style.position = 'fixed'; ta.style.left = '-9999px';
    document.body.appendChild(ta); ta.select();
    try { document.execCommand('copy'); } catch (e) {}
    document.body.removeChild(ta);
  };
  const copyText = (label, text) => {
    const done = () => { st.embedCopied = label; renderApp(); };
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(done).catch(() => { legacyCopy(text); done(); });
    } else { legacyCopy(text); done(); }
  };
  const openEmbed = async (item) => {
    st.embedItem = item; st.embed = null; st.embedErr = ''; st.embedCopied = ''; renderApp();
    try { st.embed = await API.get('/embed/campaign/' + item.slug); } catch (e) { st.embedErr = e.message; }
    renderApp();
  };
  const closeEmbed = () => { st.embedItem = null; st.embed = null; st.embedErr = ''; st.embedCopied = ''; renderApp(); };
  // ── Entry-form fields (cron 2026-10-18) ────────────────────────────────────────────────
  // `campaign_custom_fields` and its full CRUD API (list/create/update/delete/reorder) shipped with
  // NO screen and NO reader: an operator could not define a field, and the served player never asked
  // for one, so the table was write-only. This panel is the definition half. The player half is
  // GET /api/v1/play/<slug>, which now carries `custom_fields`, and /play/<slug> renders them under
  // name + email and posts the values with the entry — so a field defined here reaches a customer.
  const FIELD_TYPES = ['text', 'email', 'phone', 'textarea', 'select', 'checkbox'];
  // `field_key` is the stable column name on the entry (the label can be re-worded later), so it is
  // derived once from the label at creation and never edited afterwards.
  const fieldKey = (label) => {
    const k = String(label || '').toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 40);
    return k || ('field_' + Date.now().toString(36));
  };
  const loadFields = async () => {
    try {
      const d = await API.get('/campaigns/' + st.fieldsItem.slug + '/custom-fields');
      st.fields = (d && Array.isArray(d.fields)) ? d.fields : [];
      st.fieldsErr = '';
    } catch (e) { st.fieldsErr = e.message; }
    renderApp();
  };
  const openFields = async (item) => {
    st.fieldsItem = item; st.fields = null; st.fieldsErr = ''; st.fieldsSaved = '';
    st.fieldsForm = { field_label: '', field_type: 'text', required: false, options: '' };
    renderApp();
    await loadFields();
  };
  const closeFields = () => { st.fieldsItem = null; st.fields = null; st.fieldsErr = ''; st.fieldsSaved = ''; renderApp(); };
  const addField = async () => {
    const label = String(st.fieldsForm.field_label || '').trim();
    if (!label) { st.fieldsErr = 'Give the field a label your customer will read.'; renderApp(); return; }
    const options = String(st.fieldsForm.options || '').split(',').map(s => s.trim()).filter(Boolean);
    try {
      await API.post('/campaigns/' + st.fieldsItem.slug + '/custom-fields', {
        field_key: fieldKey(label),
        field_label: label,
        field_type: st.fieldsForm.field_type,
        required: !!st.fieldsForm.required,
        sort_order: (st.fields || []).length,
        options: options
      });
      st.fieldsSaved = 'Field added — it is live on the entry page now';
      st.fieldsErr = '';
      st.fieldsForm = { field_label: '', field_type: 'text', required: false, options: '' };
      await loadFields();
    } catch (e) { st.fieldsErr = e.message; renderApp(); }
  };
  const toggleFieldRequired = async (f) => {
    try {
      await API.put('/campaigns/' + st.fieldsItem.slug + '/custom-fields/' + f.id, { required: !f.required });
      await loadFields();
    } catch (e) { st.fieldsErr = e.message; renderApp(); }
  };
  const removeField = async (f) => {
    if (!confirm('Delete the field "' + f.field_label + '"?')) return;
    try {
      await API.del('/campaigns/' + st.fieldsItem.slug + '/custom-fields/' + f.id);
      st.fieldsSaved = 'Field deleted';
      await loadFields();
    } catch (e) { st.fieldsErr = e.message; renderApp(); }
  };
  // Order is the operator's, and reorder writes the WHOLE list: the server numbers rows by the
  // position they arrive in, so a partial list would silently renumber only the rows it named.
  const moveField = async (i, delta) => {
    const list = (st.fields || []).slice();
    const j = i + delta;
    if (j < 0 || j >= list.length) return;
    const tmp = list[i]; list[i] = list[j]; list[j] = tmp;
    try {
      await API.put('/campaigns/' + st.fieldsItem.slug + '/custom-fields/reorder', { field_ids: list.map(f => f.id) });
      st.fields = list; st.fieldsSaved = 'Order saved';
      await loadFields();
    } catch (e) { st.fieldsErr = e.message; renderApp(); }
  };

  // ── Duplicate a campaign (cron 2026-10-18) ─────────────────────────────────────────────
  // POST /api/v1/campaigns/<slug>/clone has existed with no button: an operator setting up a second
  // promotion had to rebuild the theme, delivery config, prize pool and entry-form fields by hand.
  // The copy lands as a DRAFT with a fresh tag namespace, so it is inert until the operator
  // publishes it, and the entry-form fields now come with it (the server copies
  // campaign_custom_fields too). Refusals are shown in the operator's own words — the 403 for a
  // plan at its campaign cap says so, and says nothing about a broken button.
  // -- Publish / pause (cron 2026-11-16) -------------------------------------------------
  // `campaigns.status` had NO writer in the product: every campaign the operator created was
  // INSERTed 'active', a CLONE was INSERTed 'draft' together with the message "it is a draft,
  // publish it when you are ready" — and no control existed to publish it, nor to stop a live
  // campaign for a season without DELETING it and its entries. The public play door already
  // refuses anything that is not 'active' and the play page already renders that refusal as
  // "This campaign is not accepting entries right now", so only the write was missing. The row's
  // new state is re-read from the server (load()), never assumed from the click.
  const setCampaignStatus = async (item, next) => {
    if (next === 'paused' && !confirm('Pause "' + item.name + '"?\n\nNothing is accepted on any surface — phone link, tablet or embed — and the public link shows your own branded page saying the campaign is taking a break. Every entry, lead and result stays, and Resume campaign brings it straight back.')) return;
    st.statusMsg = ''; st.statusErr = '';
    try {
      await API.put('/campaigns/' + (item.slug || item.id), { status: next });
      st.statusMsg = (next === 'active' ? 'Resumed — "' : 'Paused — "') + (item.name || 'this campaign')
        + (next === 'active' ? '" is accepting entries again, exactly where it left off.' : '" is not accepting entries anywhere. Nothing was deleted — press Resume campaign when you are ready.');
      await load();
    } catch (e) {
      st.statusErr = e.message;
      renderApp();
    }
  };

  const cloneCampaign = async (item) => {
    if (!confirm('Make a draft copy of "' + item.name + '"?')) return;
    st.cloneMsg = ''; st.cloneErr = '';
    try {
      const d = await API.post('/campaigns/' + item.slug + '/clone');
      const copy = (d && d.campaign) || {};
      st.cloneMsg = 'Copied as "' + (copy.name || (item.name + ' (Copy)')) + '" — it is a draft, publish it when you are ready.';
      await load();
    } catch (e) {
      st.cloneErr = e.message;
      renderApp();
    }
  };

  // -- Raffle draw (cron 2026-11-08) -----------------------------------------------------
  // POST /api/v1/raffles/<slug>/draw and /redraw have existed with no button anywhere in this
  // panel: an operator could create a "Raffle & Giveaway" campaign, collect entries, and then
  // had no way to pick a winner except calling the API by hand. The draw is seeded and recorded
  // server-side (campaigns.config.draw_seed + the winning entry's outcome), so the result can be
  // checked afterwards; this screen names WHO won from the entry's own contact record, never an id.
  const loadRaffleEntries = async (slug) => {
    try {
      const d = await API.get('/campaigns/' + slug + '/entries?limit=500');
      return (d && Array.isArray(d.entries)) ? d.entries : [];
    } catch (e) {
      st.drawErr = "Could not read this raffle's entries: " + e.message;
      return null;
    }
  };
  const currentWinner = () => (st.drawEntries || []).find(e => e.outcome === 'winner') || null;
  const openDraw = async (item) => {
    st.drawItem = item; st.drawEntries = null; st.drawErr = ''; st.drawMsg = '';
    renderApp();
    st.drawEntries = await loadRaffleEntries(item.slug);
    renderApp();
  };
  const closeDraw = () => {
    st.drawItem = null; st.drawEntries = null; st.drawErr = ''; st.drawMsg = ''; renderApp();
  };
  const drawRaffle = async (redraw) => {
    if (!st.drawItem) return;
    st.drawErr = ''; st.drawMsg = ''; renderApp();
    try {
      await API.post('/raffles/' + st.drawItem.slug + (redraw ? '/redraw' : '/draw'));
      st.drawEntries = await loadRaffleEntries(st.drawItem.slug);
      const w = currentWinner();
      const who = w ? (w.contact_name || w.contact_email || 'the selected entry') : '';
      const also = (w && w.contact_name && w.contact_email) ? ' (' + w.contact_email + ')' : '';
      st.drawMsg = w
        ? (redraw ? 'Redrawn. The new winner is ' : 'The winner is ') + who + also + '.'
        : 'The draw was recorded — reopen this panel to read the winner.';
    } catch (e) {
      const m = e.message || 'The draw failed.';
      // The server refuses a second draw in its own words; say what the operator can do about it.
      st.drawErr = /already been drawn/i.test(m) ? m + ' Use Redraw to pick a different winner.' : m;
    }
    await load();
    renderApp();
  };

  const createWidget = async () => {
    try {
      // No body: POST /api/v1/campaigns/:slug/widget-snippet is a bodyless action route
      // (`create_widget_snippet` takes State + Path + credential + headers and no extractor that
      // reads a body) — kanban t_10206d81.
      const d = await API.post('/campaigns/' + st.embedItem.slug + '/widget-snippet');
      st.embed = Object.assign({}, st.embed, { widget_snippet: d.embed_code, widget_snippet_hash: d.snippet_hash, widget_snippet_available: true });
      st.embedCopied = ''; renderApp();
    } catch (e) { st.embedErr = e.message; renderApp(); }
  };
  const disableWidget = async () => {
    try {
      await API.del('/campaigns/' + st.embedItem.slug + '/widget-snippet');
      st.embed = Object.assign({}, st.embed, { widget_snippet: null, widget_snippet_hash: null, widget_snippet_available: false });
      st.embedCopied = ''; renderApp();
    } catch (e) { st.embedErr = e.message; renderApp(); }
  };

  // ── Delivery producer (kanban t_5d5760fb) ─────────────────────────────────────────────
  // The hub reads campaigns.delivery_config, and until this panel existed the ONLY writers of
  // that shape were the RETIRED console wizard and a hand-called PUT /api/v1/campaigns/{slug} --
  // so no tenant could configure the post-win/post-lose redirect, email, webhook targets or the
  // autoresponder. Every write below goes through isdMergeDelivery (read-merge-write), because
  // the same column carries the entry-capture vocabulary (coreswift.list_id written by
  // www-app/iqs.html, integrations[]/_method/api_type/api_key/webhook_url read by
  // handlers::entries) and a blind PUT would break the live CoreSwift push.
  const loadDeliveryTargets = async (accountId) => {
    try {
      const d = await API.get('/integration-targets');
      const all = Array.isArray(d) ? d : (d.targets || []);
      // Scope to THIS campaign's account. The route answers with every row in the table, and the
      // hub's deliver_to_integration_target resolves a target id with no ownership check, so
      // offering a foreign id would let a tenant fire a webhook at another account's URL.
      return accountId ? all.filter(t => t.account_id === accountId) : [];
    } catch (e) { st.deliveryErr = 'Could not load webhook targets: ' + e.message; return []; }
  };
  const openDelivery = async (item) => {
    st.deliveryItem = item;
    st.deliveryLegs = isdDeliveryDraftFromCampaign(item.delivery_config);
    st.deliveryErr = ''; st.deliverySaved = ''; st.deliveryTargets = null; st.deliveryAttempts = null;
    renderApp();
    st.deliveryTargets = await loadDeliveryTargets(item.account_id);
    renderApp();
    st.deliveryAttempts = await loadDeliveryAttempts(item.slug || item.id);
    renderApp();
  };
  // The delivery log is what the app ACTUALLY did with this campaign's outcomes. `null` means the
  // read failed, so the panel can say so instead of claiming "nothing has happened yet".
  const loadDeliveryAttempts = async (slug) => {
    try {
      const d = await API.get('/campaigns/' + slug + '/delivery-attempts');
      return (d && Array.isArray(d.attempts)) ? d.attempts : [];
    } catch (e) { return null; }
  };
  const closeDelivery = () => {
    st.deliveryItem = null; st.deliveryLegs = null; st.deliveryTargets = null; st.deliveryAttempts = null;
    st.deliveryErr = ''; st.deliverySaved = ''; renderApp();
  };
  const toggleDeliveryTarget = (leg, id, on) => {
    const cur = st.deliveryLegs[leg].webhooks || [];
    st.deliveryLegs[leg].webhooks = on ? cur.filter(x => x !== id).concat([id]) : cur.filter(x => x !== id);
    renderApp();
  };
  const saveDelivery = async () => {
    st.deliveryErr = ''; st.deliverySaved = ''; renderApp();
    const next = isdMergeDelivery(st.deliveryItem.delivery_config, st.deliveryLegs);
    try {
      const r = await API.put('/campaigns/' + (st.deliveryItem.slug || st.deliveryItem.id), { delivery_config: next });
      // Read the stored column back out of the WRITE's own response, never out of the local draft:
      // the panel may only report what the server holds. (Not GET /admin/campaigns/{id}/surface --
      // that route answers 403 "Admin role required" for a plain tenant session, measured, which is
      // the same gate the Theme editor's save hits.)
      const stored = (r && r.campaign) ? r.campaign.delivery_config : null;
      st.deliverySaved = 'Saved. delivery_config keys kept: ' + isdConfigKeys(stored);
      if (stored) st.deliveryItem.delivery_config = stored;
      load();
    } catch (e) { st.deliveryErr = e.message; }
    renderApp();
  };
  // ── Reward delivery: the per-campaign direct-API config ───────────────────────
  // The app's live send path reads campaigns.config['marketing_boost']
  // (handlers/campaign_integrations.rs::fire_marketing_boost_with_override); the app's own refusal
  // text sends the operator to "a campaign's Reward delivery panel"; the served guide documents a
  // per-campaign setup. None of it was reachable: no screen called GET|PUT
  // /api/v1/campaigns/:slug/marketing-boost, and GET /api/v1/marketing-boost/destinations (the
  // account's own Offer ID catalogue) had no caller either. This panel is that tab. Amounts and
  // trigger names are the ones the sender itself validates and matches on.
  const BOOST_TYPES = [
    { value: 'dining_voucher', label: 'Dining voucher (Dining Advantage)', amounts: [25, 50, 100, 200], defaultAmount: 50 },
    { value: 'hotel_savings_card', label: 'Hotel savings card (RedeemVacations)', amounts: [100, 200, 300, 500], defaultAmount: 200 },
    { value: 'vacation_incentive', label: 'Vacation incentive (RedeemVacations)', amounts: null, defaultAmount: null },
  ];
  const boostTypeRow = () => BOOST_TYPES.filter(t => t.value === st.boostType)[0] || null;
  const openBoost = async (item) => {
    st.boostItem = item; st.boostCfg = null; st.boostLoaded = false;
    st.boostOn = false; st.boostType = 'dining_voucher'; st.boostAmount = '50'; st.boostDest = '';
    st.boostSender = ''; st.boostBusiness = ''; st.boostWin = true; st.boostRedeem = true;
    st.boostDests = null; st.boostDestsErr = ''; st.boostErr = ''; st.boostSaved = '';
    renderApp();
    try {
      const slug = item.slug || item.id;
      const d = await API.get('/campaigns/' + slug + '/marketing-boost');
      const b = (d && d.marketing_boost) || null;
      st.boostCfg = b;
      if (b && b.enabled) {
        st.boostOn = true;
        if (b.incentive_type) st.boostType = b.incentive_type;
        const row = boostTypeRow();
        if (b.amount !== undefined && b.amount !== null) st.boostAmount = String(b.amount);
        else if (row && row.defaultAmount) st.boostAmount = String(row.defaultAmount);
        if (b.destination !== undefined && b.destination !== null) st.boostDest = String(b.destination);
        st.boostSender = b.sender || '';
        st.boostBusiness = b.business || '';
        const ev = Array.isArray(b.trigger_events) ? b.trigger_events : ['on_win', 'on_redeem'];
        st.boostWin = ev.indexOf('on_win') >= 0;
        st.boostRedeem = ev.indexOf('on_redeem') >= 0;
      }
    } catch (e) {
      st.boostErr = 'Could not read this campaign reward-delivery config: ' + e.message;
    }
    st.boostLoaded = true; renderApp();
  };
  const closeBoost = () => {
    st.boostItem = null; st.boostCfg = null; st.boostDests = null; st.boostSaved = ''; st.boostErr = '';
    renderApp();
  };
  const loadBoostDests = async () => {
    st.boostDests = null; st.boostDestsErr = ''; renderApp();
    try {
      const d = await API.get('/marketing-boost/destinations');
      st.boostDests = (d && d.destinations) || [];
      if (d && d.sender && !st.boostSender) st.boostSender = d.sender;
    } catch (e) { st.boostDestsErr = e.message; }
    renderApp();
  };
  const saveBoost = async () => {
    st.boostErr = ''; st.boostSaved = ''; renderApp();
    const slug = st.boostItem.slug || st.boostItem.id;
    const body = { enabled: !!st.boostOn };
    if (st.boostOn) {
      const row = boostTypeRow();
      if (!row) { st.boostErr = 'Pick an incentive type.'; renderApp(); return; }
      body.incentive_type = st.boostType;
      body.trigger_events = [];
      if (st.boostWin) body.trigger_events.push('on_win');
      if (st.boostRedeem) body.trigger_events.push('on_redeem');
      if (!body.trigger_events.length) { st.boostErr = 'Pick at least one trigger (win or redeem).'; renderApp(); return; }
      if (st.boostSender.trim()) body.sender = st.boostSender.trim();
      if (st.boostBusiness.trim()) body.business = st.boostBusiness.trim();
      if (st.boostType === 'vacation_incentive') {
        const dest = parseInt(st.boostDest, 10);
        if (!(dest > 0)) { st.boostErr = 'A vacation incentive needs a destination (Offer ID). Load the list, or type the id.'; renderApp(); return; }
        body.destination = dest;
      } else {
        const amt = parseInt(st.boostAmount, 10);
        if (row.amounts.indexOf(amt) < 0) { st.boostErr = 'Pick a valid amount: ' + row.amounts.join(' / ') + '.'; renderApp(); return; }
        body.amount = amt;
      }
    }
    try {
      const r = await API.put('/campaigns/' + slug + '/marketing-boost', body);
      st.boostCfg = (r && r.marketing_boost) || null;
      st.boostSaved = st.boostOn
        ? 'Saved. This campaign dispatches ' + body.incentive_type + ' on ' + body.trigger_events.join(' and ') + '.'
        : 'Saved. Reward delivery is off for this campaign.';
      load();
    } catch (e) { st.boostErr = e.message; }
    renderApp();
  };
  const deliveryTargetList = (leg) => {
    const sel = st.deliveryLegs[leg].webhooks || [];
    if (st.deliveryTargets === null) return html`<div class="text-xs text-gray-400">Loading webhook targets…</div>`;
    if (st.deliveryTargets.length === 0) return html`<div class="text-xs text-gray-400" id=${'deliveryNoTargets-' + leg}>No webhook targets on this account yet. Add one in the Integration Center, then pick it here.</div>`;
    return html`<div class="space-y-1">${st.deliveryTargets.map(t => html`<label class="flex items-center gap-2 text-xs">
      <input type="checkbox" id=${'delivery-' + leg + '-target-' + t.id} data-deliver-target=${t.id} checked=${sel.indexOf(t.id) >= 0} onChange=${e => toggleDeliveryTarget(leg, t.id, e.target.checked)} />
      <span>${t.name || t.id} <span class="text-gray-400">${(t.provider || 'webhook') + ' · ' + (t.webhook_url || '')}</span></span>
    </label>`)}</div>`;
  };

const EmojiBtn = (id) => html`<button type="button" class="btn btn-sm btn-outline" data-emoji-btn=${id} aria-haspopup="dialog" aria-label="Insert emoji" title="Insert emoji" style="padding:2px 8px;line-height:1.4">😀 Emoji</button>`;
  const deliveryLegBlock = (leg, title) => {
    const d = st.deliveryLegs[leg];
    return html`<div class="rounded-lg p-3 mb-3" style="border:1px solid #e2e8f0">
      <div class="font-semibold text-sm mb-2">${title}</div>
      <div class="grid grid-cols-2 gap-3">
        <div><label class="text-xs font-medium block mb-1 text-gray-500">Redirect URL</label>
          <input class="input" id=${'delivery-' + leg + '-redirect_url'} placeholder="https://example.com/thanks" value=${d.redirect_url} onInput=${e => { d.redirect_url = e.target.value; }} />
          ${(st.dests || []).length ? html`<select class="border rounded px-2 py-1 text-xs mt-1 w-full" aria-label="Pick a destination preset"
            onChange=${e => { const v = e.target.value; if (v) { d.redirect_url = v; renderApp(); } }}>
            <option value="">Pick a destination preset…</option>
            ${st.dests.map(x => html`<option value=${x.url}>${x.name} — ${x.url}</option>`)}
          </select>` : null}</div>
        <div><label class="text-xs font-medium block mb-1 text-gray-500">Redirect text</label>
          <input class="input" id=${'delivery-' + leg + '-redirect_text'} placeholder="You won!" value=${d.redirect_text} onInput=${e => { d.redirect_text = e.target.value; }} /></div>
        <div><label class="text-xs font-medium block mb-1 text-gray-500">Email subject</label>
          <input class="input" id=${'delivery-' + leg + '-email_subject'} placeholder="You won a prize" value=${d.email_subject} onInput=${e => { d.email_subject = e.target.value; }} /></div>
        <div><label class="text-xs font-medium block mb-1 text-gray-500">Autoresponder</label>
          <label class="flex items-center gap-2 text-xs" style="height:36px"><input type="checkbox" id=${'delivery-' + leg + '-autoresponder'} checked=${d.autoresponder} onChange=${e => { d.autoresponder = e.target.checked; renderApp(); }} /> fire the autoresponder integration</label></div>
      </div>
      <div class="mt-2"><label class="text-xs font-medium block mb-1 text-gray-500">Email body</label>
        <textarea class="input" id=${'delivery-' + leg + '-email_body'} rows="3" placeholder="Thanks for playing!" value=${d.email_body} onInput=${e => { d.email_body = e.target.value; }}></textarea>
        <div class="mt-1 flex items-center gap-1">${EmojiBtn('delivery-' + leg + '-email_body')}</div></div>
      <div class="mt-2"><label class="text-xs font-medium block mb-1 text-gray-500">Webhook targets</label>${deliveryTargetList(leg)}</div>
    </div>`;
  };

  // ── Redirects: where a visitor goes when they finish (kanban t_0e525c6f) ─────
  // David: "if they answer the question a certain way they get redirected one way or the other …
  // with spin the wheel … when they land on a win give them two different types of wins … whichever
  // one they land on, they get redirected to a particular place." One row per TRIGGER lives in
  // campaign_redirects; the play doors resolve it SERVER-SIDE after the entry, score, lead and prize
  // are written, so a redirect can never cost a lead. This panel is the table's only writer.
  const REDIRECT_KINDS = [
    { id: 'answer', label: 'They answer a question a certain way' },
    { id: 'segment', label: 'The wheel / card lands on a segment' },
    { id: 'score', label: 'Their score is in a range' },
    { id: 'outcome', label: 'The outcome is…' },
    { id: 'spins', label: 'After a number of plays' },
  ];
  const redirectDraftFrom = (r) => ({
    rule_kind: (r && r.rule_kind) || 'outcome',
    match: Object.assign({}, (r && r.match) || {}),
    url: (r && r.url) || '',
    priority: r && r.priority != null ? r.priority : 100,
    is_active: !r || r.is_active !== false,
  });
  const blankRedirect = (kind) => {
    const ch = st.redirectChoices || {};
    const base = { rule_kind: kind, url: '', priority: 100, is_active: true, match: {} };
    if (kind === 'answer') {
      const q = (ch.questions || [])[0];
      const o = (q && q.options || [])[0];
      base.match = { question_id: q ? q.id : '', value: o ? o.value : '' };
    } else if (kind === 'segment') {
      const sg = (ch.segments || [])[0];
      base.match = { segment_id: sg ? sg.id : '' };
    } else if (kind === 'score') base.match = { min: 0, max: 59 };
    else if (kind === 'outcome') base.match = { outcome: (ch.outcomes || ['qualified'])[0] };
    else base.match = { max_spins: 3 };
    return base;
  };
  const openRedirects = async (item) => {
    st.redirectsItem = item; st.redirects = null; st.redirectDraft = null;
    st.redirectChoices = null; st.redirectFallback = null;
    st.redirectsErr = ''; st.redirectsMsg = '';
    st.redirectPreview = null; st.redirectPreviewErr = '';
    renderApp();
    try {
      const d = await API.get('/campaigns/' + (item.slug || item.id) + '/redirects');
      st.redirects = d;
      st.redirectChoices = d.choices || {};
      st.redirectFallback = d.fallback || {};
      st.redirectDraft = (d.rules || []).map(redirectDraftFrom);
    } catch (e) { st.redirectsErr = 'Could not read this campaign redirects: ' + e.message; }
    renderApp();
  };
  const closeRedirects = () => {
    st.redirectsItem = null; st.redirects = null; st.redirectDraft = null;
    st.redirectsErr = ''; st.redirectsMsg = '';
    st.redirectPreview = null; st.redirectPreviewErr = '';
    renderApp();
  };
  const addRedirect = () => {
    const first = (st.redirectsItem && st.redirectsItem.type === 'quiz') ? 'answer' : 'segment';
    st.redirectDraft = (st.redirectDraft || []).concat([blankRedirect(first)]);
    st.redirectsMsg = ''; st.redirectPreview = null; renderApp();
  };
  const delRedirect = (i) => {
    st.redirectDraft = st.redirectDraft.filter((_, k) => k !== i);
    st.redirectsMsg = ''; st.redirectPreview = null; renderApp();
  };
  const setRedirectKind = (i, kind) => {
    const cur = st.redirectDraft[i];
    const next = blankRedirect(kind);
    next.url = cur.url; next.priority = cur.priority; next.is_active = cur.is_active;
    st.redirectDraft = st.redirectDraft.map((r, k) => k === i ? next : r);
    st.redirectsMsg = ''; st.redirectPreview = null; renderApp();
  };
  const setRedirectMatch = (i, key, value, again) => {
    st.redirectDraft = st.redirectDraft.map((r, k) => k === i
      ? Object.assign({}, r, { match: Object.assign({}, r.match, { [key]: value }) }) : r);
    st.redirectsMsg = '';
    if (again) renderApp();
  };
  const setRedirectQuestion = (i, questionId) => {
    const ch = st.redirectChoices || {};
    const q = (ch.questions || []).filter(x => String(x.id) === String(questionId))[0];
    const first = (q && q.options || [])[0] || {};
    st.redirectDraft = st.redirectDraft.map((r, k) => k === i
      ? Object.assign({}, r, { match: { question_id: questionId, value: first.value || '' } }) : r);
    st.redirectsMsg = ''; renderApp();
  };
  const saveRedirects = async () => {
    st.redirectsErr = ''; st.redirectsMsg = ''; renderApp();
    const slug = st.redirectsItem.slug || st.redirectsItem.id;
    try {
      const d = await API.put('/campaigns/' + slug + '/redirects', { rules: st.redirectDraft });
      st.redirects = d;
      st.redirectChoices = d.choices || st.redirectChoices;
      st.redirectFallback = d.fallback || st.redirectFallback;
      st.redirectDraft = (d.rules || []).map(redirectDraftFrom);
      st.redirectsMsg = (d && d.message ? d.message + ' ' : '') + 'The play page now follows these rules, after it saves the lead and the result.';
      load();
    } catch (e) { st.redirectsErr = e.message; }
    renderApp();
  };
  // "Test" runs the rule the operator is looking at through the SAME matcher the play doors run
  // (POST /redirects/preview), so the panel can never promise a destination the live door refuses.
  const previewRedirect = async (r) => {
    st.redirectPreview = null; st.redirectPreviewErr = ''; renderApp();
    const body = { rules: st.redirectDraft };
    if (r.rule_kind === 'answer') { body.question_id = r.match.question_id || null; body.answer_value = r.match.value || ''; }
    else if (r.rule_kind === 'segment') body.segment_id = r.match.segment_id || '';
    else if (r.rule_kind === 'score') body.score = (Number(r.match.min != null ? r.match.min : 0) + Number(r.match.max != null ? r.match.max : 100)) / 2;
    else if (r.rule_kind === 'outcome') body.outcome = r.match.outcome || '';
    else if (r.rule_kind === 'spins') body.total_spins = Number(r.match.max_spins || 3);
    try {
      const d = await API.post('/campaigns/' + (st.redirectsItem.slug || st.redirectsItem.id) + '/redirects/preview', body);
      st.redirectPreview = Object.assign({ at: Date.now() }, d, { rule: r });
    } catch (e) { st.redirectPreviewErr = e.message; }
    renderApp();
  };
  const redirectTriggerHtml = (r, i) => {
    const ch = st.redirectChoices || {};
    if (r.rule_kind === 'answer') {
      const qs = ch.questions || [];
      const q = qs.filter(x => String(x.id) === String(r.match.question_id))[0] || qs[0] || null;
      const opts = (q && q.options) || [];
      return html`<div class="grid grid-cols-2 gap-2 mt-2">
        <div><label class="text-xs text-gray-500 block mb-1">Question</label>
          <select class="input" id=${'redirect-' + i + '-question'} onChange=${e => setRedirectQuestion(i, e.target.value)}>
            ${qs.length === 0 ? html`<option value="">This campaign has no questions yet</option>` : qs.map(qq => html`<option value=${String(qq.id)} selected=${!!q && String(q.id) === String(qq.id)}>${qq.text || String(qq.id).slice(0, 8)}</option>`)}
          </select></div>
        <div><label class="text-xs text-gray-500 block mb-1">Answer</label>
          <select class="input" id=${'redirect-' + i + '-answer'} onChange=${e => setRedirectMatch(i, 'value', e.target.value, true)}>
            ${opts.length === 0 ? html`<option value="">No answers recorded</option>` : opts.map(o => html`<option value=${o.value} selected=${String(o.value) === String(r.match.value)}>${o.label}</option>`)}
          </select></div>
      </div>`;
    }
    if (r.rule_kind === 'segment') {
      const segs = ch.segments || [];
      return html`<div class="mt-2"><label class="text-xs text-gray-500 block mb-1">Wheel segment they land on</label>
        <select class="input" id=${'redirect-' + i + '-segment'} onChange=${e => setRedirectMatch(i, 'segment_id', e.target.value, true)}>
          ${segs.length === 0 ? html`<option value="">No prize pool on this campaign yet</option>` : segs.map(sg => html`<option value=${String(sg.id)} selected=${String(sg.id) === String(r.match.segment_id)}>${sg.label}${sg.prize_type === 'lose' ? ' (no win)' : ''}</option>`)}
        </select></div>`;
    }
    if (r.rule_kind === 'score') {
      return html`<div class="grid grid-cols-2 gap-2 mt-2">
        <div><label class="text-xs text-gray-500 block mb-1">From %</label><input class="input" type="number" min="0" max="100" id=${'redirect-' + i + '-scoremin'} value=${r.match.min != null ? r.match.min : 0} onInput=${e => setRedirectMatch(i, 'min', Number(e.target.value))} /></div>
        <div><label class="text-xs text-gray-500 block mb-1">To %</label><input class="input" type="number" min="0" max="100" id=${'redirect-' + i + '-scoremax'} value=${r.match.max != null ? r.match.max : 100} onInput=${e => setRedirectMatch(i, 'max', Number(e.target.value))} /></div>
      </div>`;
    }
    if (r.rule_kind === 'outcome') {
      return html`<div class="mt-2"><label class="text-xs text-gray-500 block mb-1">Outcome</label>
        <select class="input" id=${'redirect-' + i + '-outcome'} onChange=${e => setRedirectMatch(i, 'outcome', e.target.value, true)}>
          ${(ch.outcomes || ['qualified', 'disqualified', 'won', 'lost']).map(o => html`<option value=${o} selected=${String(o) === String(r.match.outcome)}>${o === 'qualified' ? 'qualified (passed the quiz)' : o === 'disqualified' ? 'disqualified (failed the quiz)' : o === 'won' ? 'won a prize' : 'lost (no prize)'}</option>`)}
        </select></div>`;
    }
    return html`<div class="mt-2"><label class="text-xs text-gray-500 block mb-1">Send them here once they have played this many times</label>
      <input class="input" type="number" min="1" id=${'redirect-' + i + '-spins'} value=${r.match.max_spins != null ? r.match.max_spins : 3} onInput=${e => setRedirectMatch(i, 'max_spins', Number(e.target.value))} /></div>`;
  };
  const redirectFallbackHtml = () => {
    const f = st.redirectFallback || {};
    const items = [];
    if (f.delivery_win || f.delivery_lose) items.push('this campaign\'s Delivery redirect' + (f.delivery_win ? ' (on win: ' + f.delivery_win + ')' : '') + (f.delivery_lose ? ' (on lose: ' + f.delivery_lose + ')' : ''));
    if (f.campaign) items.push('the campaign\'s own Redirect URL (' + f.campaign + ')');
    if (f.workspace) items.push('your workspace address (' + f.workspace + ')');
    items.push('otherwise the normal result screen — never a dead end');
    return html`<div class="text-xs text-gray-500 mt-3" id="redirectFallback">
      <div class="font-semibold text-sm mb-1 text-gray-700">When no rule matches</div>
      <div>${items.join(' → ')}.</div>
    </div>`;
  };

  // ── Connected integrations: the Campaign Integration Hub bindings ─────────────
  // The hub's whole API shipped with no way to reach it from this console:
  //   GET    /campaigns/:slug/integrations             bindings, target details joined
  //   POST   /campaigns/:slug/integrations             link (upsert on campaign_id+integration_id)
  //   DELETE /campaigns/:slug/integrations/:id         unlink
  // The dispatch side (campaign_integrations::fire_campaign_integrations) reads exactly this table
  // and fires only "on_win" today, so Connect writes that event instead of offering one that never
  // fires. A binding is what makes a win post to the account's own webhook target; without a screen
  // the operator had to know the API to create one.
  const openLinks = async (item) => {
    st.linkItem = item; st.links = null; st.linkTargets = null;
    st.linkErr = ''; st.linkMsg = ''; st.linkPick = '';
    renderApp();
    try {
      const d = await API.get('/campaigns/' + (item.slug || item.id) + '/integrations');
      st.links = (d && d.integrations) || [];
    } catch (e) { st.linkErr = 'Could not read this campaign\'s connections: ' + e.message; }
    try {
      const t = await API.get('/integration-targets');
      const all = Array.isArray(t) ? t : ((t && t.targets) || []);
      const linked = (st.links || []).map(r => String(r.integration_id));
      st.linkTargets = all.filter(x => String(x.account_id) === String(item.account_id)
                                    && linked.indexOf(String(x.id)) < 0);
    } catch (e) { if (!st.linkErr) st.linkErr = 'Could not read your webhook targets: ' + e.message; st.linkTargets = []; }
    renderApp();
  };
  const closeLinks = () => {
    st.linkItem = null; st.links = null; st.linkTargets = null;
    st.linkErr = ''; st.linkMsg = ''; st.linkPick = ''; renderApp();
  };
  const connectLink = async () => {
    const pick = String(st.linkPick || '');
    if (!pick) { st.linkErr = 'Pick a webhook target to connect.'; st.linkMsg = ''; renderApp(); return; }
    const item = st.linkItem;
    st.linkErr = ''; st.linkMsg = ''; st.linkSaving = true; renderApp();
    try {
      await API.post('/campaigns/' + (item.slug || item.id) + '/integrations',
                     { integration_id: pick, trigger_events: ['on_win'], enabled: true });
    } catch (e) {
      st.linkSaving = false; st.linkErr = 'Connect failed: ' + e.message; renderApp(); return;
    }
    st.linkSaving = false;
    await openLinks(item);
    st.linkMsg = 'Connected. A player who wins this campaign now posts to that target.';
    renderApp();
  };
  const unlinkLink = async (row) => {
    if (!confirm('Disconnect "' + (row.name || 'this target') + '" from this campaign? The target itself stays in the Integration Center.')) return;
    const item = st.linkItem;
    st.linkErr = ''; st.linkMsg = ''; renderApp();
    try {
      await API.del('/campaigns/' + (item.slug || item.id) + '/integrations/' + row.integration_id);
    } catch (e) { st.linkErr = 'Disconnect failed: ' + e.message; renderApp(); return; }
    await openLinks(item);
    st.linkMsg = 'Disconnected.';
    renderApp();
  };
  const filtered = st.list.filter(c => !st.search || (c.name||'').toLowerCase().includes(st.search.toLowerCase()));
  // A spin campaign with no prize to win cannot be PLAYED: the draw refuses with
  // "Campaign has no prize_pool configured", so every participant who opens the shared link is
  // turned away. The operator can only see that at the moment they hand the link out (Embed /
  // reward delivery), which is too late — so the row says it here, before the link goes anywhere.
  // Same predicate the draw uses: `config.prize_pool.prizes` must be a NON-EMPTY list.
  const needsPrizePool = (c) => c.type === 'spin_wheel'
    && !(c.config && c.config.prize_pool
         && Array.isArray(c.config.prize_pool.prizes) && c.config.prize_pool.prizes.length);
  // The same shape for the Personality Quiz: the console offered the type, published the campaign,
  // and the player had nothing to answer — so the result was "Better luck next time" for a quiz
  // with no losing outcome. A quiz with no questions now answers `playable:false`, and the row says
  // it here, before the operator hands out the link.
  const needsPersonalityQuestions = (c) => c.type === 'personality'
    && !(c.config && Array.isArray(c.config.questions) && c.config.questions.length);
  // The same warning for a `quiz` campaign. Its questions live in the `questions` table, not in
  // `config`, so the list row cannot see them: the screen asks each quiz's own questions endpoint
  // and stamps `question_count` on the row (see fillQuestionCounts below). Without this the operator
  // handed out a link to a quiz that asks nothing and answers every visitor "Better luck next time"
  // (measured 2026-11-16 on a freshly created campaign).
  const needsQuizQuestions = (c) => c.type === 'quiz' && c.question_count === 0;

  return html`<div>
    <div class="flex items-center justify-between mb-4"><h2 class="text-xl font-bold">Campaigns</h2><div class="flex gap-2 items-center"><input class="input" style="width:240px" placeholder="Search..." value=${st.search || ''} onInput=${e => { st.search = e.target.value; renderApp(); }} /><a class="btn btn-sm btn-outline" id="campaignIqsLink" href="https://app.incentiveswift.com/iqs.html" target="_blank" rel="noopener" style="text-decoration:none" title="IQS — Intelligent Qualifying Surveys: the qualifying-survey module (separate from campaign types; a survey can optionally gate a campaign)">🎯 IQS — Qualifying Surveys</a><button class="btn btn-sm btn-blue" id="campaignAddButton" onClick=${() => { show(null); }}>+ New Campaign</button></div></div>
    ${st.cloneMsg && html`<div class="text-xs mb-3" style="color:#15803d" id="cloneSaved">✓ ${st.cloneMsg}</div>`}
    ${st.cloneErr && html`<div class="text-xs mb-3 text-red-500" id="cloneErr">${st.cloneErr}</div>`}${st.statusMsg && html`<div class="text-xs mb-3" style="color:#15803d" id="campaignStatusMsg">\u2713 ${st.statusMsg}</div>`}${st.statusErr && html`<div class="text-xs mb-3 text-red-500" id="campaignStatusErr">${st.statusErr}</div>`}
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Name</th><th>Type</th><th>Status</th><th>Actions</th></tr></thead>
        <tbody>${filtered.map(c => html`<tr>
          <td class="font-medium">${c.name}</td>
          <td><span class="badge badge-blue">${(MECHANICS.find(m => m.id === c.type) || {}).label || c.type || '—'}</span>${needsPrizePool(c) && html` <span class="badge badge-yellow" data-needs-prize-pool=${c.slug} title="Nobody can play this campaign yet: the spin refuses because no prize pool is set. Open Prize Pools, add at least one prize, then share the link.">Needs a prize pool</span>`}${needsPersonalityQuestions(c) && html` <span class="badge badge-yellow" data-needs-personality-questions=${c.slug} title="Nobody can play this quiz yet: it has no questions. Edit the campaign, add questions to Config (each with two options), then share the link.">Needs questions</span>`}${needsQuizQuestions(c) && html` <span class="badge badge-yellow" data-needs-quiz-questions=${c.slug} title="Nobody can answer anything yet: this quiz has no questions, so a visitor presses the button and is told they did not win. Add questions on the campaign's Questions screen, then share the link.">Needs questions</span>`}</td>
          <td><span class="badge ${c.status === 'active' ? 'badge-green' : (c.status === 'paused' ? 'badge-yellow' : 'badge-blue')}" data-campaign-status=${c.slug} title=${c.status === 'active' ? 'Active — accepting entries on phones, tablets and embeds.' : (c.status === 'paused' ? 'Paused — nothing is accepted anywhere, the public link says so in your branding, and every entry, lead and result is kept.' : 'Draft — never published, so it is not public and accepts nothing.')}>${c.status === 'active' ? 'Active' : (c.status === 'paused' ? 'Paused' : 'Draft')}</span></td>
          <td>${c.status === 'active' ? html`<button class="btn btn-sm btn-outline" data-pause-slug=${c.slug} title="Stop accepting entries everywhere. The shared link keeps working and says so in your branding; nothing is deleted." onClick=${() => setCampaignStatus(c, 'paused')}>Pause campaign</button>` : html`<button class="btn btn-sm btn-blue" data-publish-slug=${c.slug} title="Start accepting entries again, exactly where it left off. Every entry, lead and result is still here." onClick=${() => setCampaignStatus(c, 'active')}>Resume campaign</button>`}<button class="btn btn-sm btn-outline" data-export-slug=${c.slug} title="Download this campaign's data as a CSV: one row per entry with the lead, score, outcome, tags and date." onClick=${() => downloadCampaignData(c)}>Download data</button><button class="btn btn-sm btn-outline" onClick=${() => { show(c); }}>Edit</button><button class="btn btn-sm btn-outline" data-clone-slug=${c.slug} onClick=${() => cloneCampaign(c)}>Clone</button><button class="btn btn-sm btn-outline" data-embed-slug=${c.slug} onClick=${() => openEmbed(c)}>Embed</button><button class="btn btn-sm btn-outline" data-fields-slug=${c.slug} onClick=${() => openFields(c)}>Fields</button><button class="btn btn-sm btn-outline" data-deliver-slug=${c.slug} onClick=${() => openDelivery(c)}>Delivery</button><button class="btn btn-sm btn-outline" data-redirects-slug=${c.slug} onClick=${() => openRedirects(c)}>Redirects</button><button class="btn btn-sm btn-outline" data-links-slug=${c.slug} onClick=${() => openLinks(c)}>Connections</button><button class="btn btn-sm btn-outline" data-boost-slug=${c.slug} onClick=${() => openBoost(c)}>Reward delivery</button>${c.type === 'raffle' && html`<button class="btn btn-sm btn-outline" data-draw-slug=${c.slug} onClick=${() => openDraw(c)}>Draw winner</button>`}<button class="btn btn-sm btn-red" data-delete-slug=${c.slug} onClick=${() => openDelete(c)}>Delete</button></td>
        </tr>`)}
        ${filtered.length === 0 && html`<tr><td colspan="4" class="text-center ${S.loadError ? 'text-red-500' : 'text-gray-400'} py-8">${S.loadError ? 'Not loaded - the request failed, so this is not a count of your records. The reason is at the top of the screen.' : 'No campaigns yet — press + New Campaign above to create your first one.'}</td></tr>`}
      </tbody></table>
    </div>
    ${st.showModal && html`<div class="modal" onClick=${e => e.target === e.currentTarget && (hide())}>
      <div class="modal-content" style="max-width:760px"><h3 class="text-lg font-bold mb-4">${st.editItem && st.editItem.id ? 'Edit' : 'New'} Campaign</h3>
        ${(() => {
          const isEdit = !!(st.editItem && st.editItem.id);
          // The draft lives in the SHARED state object, seeded ON OPEN — never in per-render
          // locals. `viewState(name, defaults)` returns the shared OBJECT (`S.views[name]`), and
          // the Mechanic Type select's own onChange calls renderApp(), so locals were
          // re-initialised on that re-render: the picker snapped back to 'spin_wheel' and the
          // typed Name was erased before Save could read either. Measured in real Chromium
          // 2026-09-26 (kanban t_f4aefe45): the editor could only ever create spin_wheel
          // campaigns. Same fix shape as the Tags modal (kanban t_286aead1).
          const cf = viewState('campaign_form', { name: '', type: 'spin_wheel', tag_namespace: '', path: '', config: '' });
          if (!st.campaignFormSeeded) {
            cf.name = st.editItem?.name || '';
            cf.type = st.editItem?.type || 'spin_wheel';
            cf.tag_namespace = st.editItem?.tag_namespace || '';
            cf.path = st.editItem?.path || '';
            cf.config = st.editItem?.config ? JSON.stringify(st.editItem.config, null, 2) : JSON.stringify(MECHANIC_DEFAULT_CONFIG[cf.type] || {}, null, 2);
            st.campaignFormSeeded = true;
          }
          const setType = (t) => { cf.type = t; if (!isEdit) { cf.config = JSON.stringify(MECHANIC_DEFAULT_CONFIG[t] || {}, null, 2); } renderApp(); };
          const doSave = () => {
            let parsed = {};
            if (!cf.name || !cf.name.trim()) { cf.formErr = 'Give this campaign a name so your customers can recognise it.'; renderApp(); return; }
            try { parsed = cf.config && cf.config.trim() ? JSON.parse(cf.config) : {}; } catch(err) { cf.formErr = 'The Config JSON is not valid — ' + err.message; renderApp(); return; }
            const payload = isEdit ? { name: cf.name, config: parsed } : { name: cf.name, type: cf.type, tag_namespace: cf.tag_namespace || (cf.name || 'campaign').toLowerCase().replace(/[^a-z0-9]+/g, '_'), config: parsed };
            // The public address (bus 4885). Absent = the server uses the generated slug; a value
            // is normalised and checked free there, and a taken path comes back as a sentence.
            if (cf.path && cf.path.trim()) payload.path = cf.path.trim();
            save(payload);
          };
          // ── Long-form qualifier: sections (ordering-only overlay) ──────────────
          // Sections group existing question keys. They must NEVER wipe rules/outcomes,
          // so every mutation re-parses the live JSON and merges via islfMergeSections.
          let parsedCfg = {};
          try { parsedCfg = cf.config && cf.config.trim() ? JSON.parse(cf.config) : {}; } catch(e) { parsedCfg = {}; }
          const lfOn = cf.type === 'long_form_qualifier';
          const ruleKeys = (lfOn && Array.isArray(parsedCfg.rules) ? parsedCfg.rules : [])
            .map(r => r && r.question).filter(k => typeof k === 'string' && k.length);
          const sections = (lfOn && Array.isArray(parsedCfg.sections)) ? parsedCfg.sections : [];
          const commitSections = (next) => {
            let base = parsedCfg;
            try { base = cf.config && cf.config.trim() ? JSON.parse(cf.config) : parsedCfg; } catch(e) { base = parsedCfg; }
            cf.config = JSON.stringify(islfMergeSections(base, next), null, 2);   // merge, never overwrite
            renderApp();
          };
          const addSection = () => commitSections([...sections, { title: 'Section ' + (sections.length + 1), questions: [] }]);
          const setSectionTitle = (i, v) => commitSections(sections.map((s, j) => j === i ? { ...s, title: v } : s));
          const removeSection = (i) => commitSections(sections.filter((_, j) => j !== i));
          const toggleKey = (i, k) => commitSections(sections.map((s, j) => {
            if (j !== i) return s;
            const cur = Array.isArray(s.questions) ? s.questions : [];
            return { ...s, questions: cur.includes(k) ? cur.filter(x => x !== k) : [...cur, k] };
          }));
          // Theme editor (surface_config.theme) — edit-only (needs an existing campaign id).
          // kanban t_f4bd1f6c -- the WRITE used to be PUT /api/v1/admin/campaigns/{id}/surface, which
          // answered 403 for the company_admin this console serves, so "Save Theme" could never
          // succeed for a tenant. It now goes through the campaign's own PUT -- the same route the
          // Delivery panel below writes delivery_config with. The server deep-merges { theme } into
          // surface_config (campaigns::merge_campaign_theme), so the unrelated surface keys
          // (tablet / widget / full_page) survive, and the stored theme is read back out of the
          // tenant-visible route, so the editor can only report what the server really holds.
          const theme = st.theme || { ...THEME_DEFAULTS };
          const setTheme = (k, v) => { st.theme = { ...(st.theme || THEME_DEFAULTS), [k]: v }; st.themeSaved = ''; renderApp(); };
          const saveTheme = async () => {
            st.themeErr = ''; st.themeSaved = '';
            const slug = st.editItem.slug || st.editItem.id;
            try {
              await API.put('/campaigns/' + slug, { theme: st.theme || THEME_DEFAULTS });
              const d = await API.get('/embed/campaign/' + slug);
              if (d && d.theme) st.theme = d.theme;
              st.themeSaved = 'Theme saved';
            } catch(e) { st.themeErr = 'Theme save failed: ' + e.message; }
            renderApp();
          };
          const resetTheme = () => { st.theme = { ...THEME_DEFAULTS }; renderApp(); };
          const radiusPx = parseInt(theme.border_radius, 10) || 12;
          const colorField = (key, label) => html`<div><label class="text-xs font-medium block mb-1 text-gray-500">${label}</label><input type="color" value=${theme[key] || ''} onInput=${e => setTheme(key, e.target.value)} class="input" style="height:36px;padding:3px;width:100%;cursor:pointer" /></div>`;
          return html`<div class="space-y-3">
            ${!isEdit && html`<div class="text-xs p-2 rounded" id="iqsCampaignLink" style="background:#f5f3ff;border:1px solid #ddd6fe;color:#5b21b6">
              🎯 <b>Qualifying survey (IQS)?</b> A qualifying survey is not a campaign Mechanic Type — it is the separate <b>IQS — Intelligent Qualifying Surveys</b> module (passing score, branching, Hot/Warm/Cold). Create the survey there, then optionally attach it to a campaign as that campaign’s gate: <a href="https://app.incentiveswift.com/iqs.html" target="_blank" rel="noopener" style="text-decoration:underline;font-weight:600">Open IQS — Qualifying Surveys</a>.
            </div>`}
            <div><label class="text-sm font-medium block mb-1" for="campaignName">Name</label><input class="input" id="campaignName" name="name" placeholder="e.g. Summer Giveaway" aria-describedby="campaignFormError" value=${cf.name} onInput=${e => { cf.name = e.target.value; cf.formErr = ''; }} />${cf.formErr ? html`<div class="text-red-500 text-xs mt-1" id="campaignFormError" role="alert">${cf.formErr}</div>` : null}</div>
            <div class="grid grid-cols-2 gap-3">
              <div><label class="text-sm font-medium block mb-1">Mechanic Type</label>
                <select class="input" value=${cf.type} onChange=${e => setType(e.target.value)} disabled=${isEdit}>
                  ${MECHANICS.map(m => html`<option value=${m.id}>${m.label}</option>`)}
                </select>
              </div>
              <div><label class="text-sm font-medium block mb-1">Tag Namespace</label><input class="input" value=${cf.tag_namespace} placeholder="e.g. Summer_Giveaway" disabled=${isEdit} onInput=${e => { cf.tag_namespace = e.target.value; }} /></div>
              <div><label class="text-sm font-medium block mb-1">Public address (path)</label><input class="input" id="cfPath" value=${cf.path} placeholder="e.g. summer-giveaway" onInput=${e => { cf.path = e.target.value; }} />
                <div class="text-xs text-gray-500">The last part of the player link: <b>/play/&lt;your-path&gt;</b> on your own workspace address. Blank uses the campaign&rsquo;s generated code. Choosing a new one moves the link &mdash; give the new address to anyone holding the old one. Two campaigns in one workspace cannot share a path.</div>
              </div>
            </div>
            ${(cf.type === 'spin_wheel' || cf.type === 'scratch_card') && html`<div>
              <label class="text-sm font-medium block mb-1">Spins per visitor per day</label>
              <input class="input" id="cfgMaxSpins" type="number" min="0" step="1" placeholder="0 = unlimited" value=${cfgMaxSpins(cf.config)} onInput=${e => setCfgMaxSpins(cf, e.target.value)} />
              <div class="text-xs text-gray-500" id="cfgMaxSpinsHint">How many times ONE visitor may play in a single day. Blank or 0 keeps it unlimited. The engine counts each visitor's plays per day and refuses the next one with “Daily spin limit reached” — without a cap a single visitor can win a prize on every spin.</div>
            </div>`}
            <div><label class="text-sm font-medium block mb-1">Config (JSON)</label><textarea id="cfgJson" class="input" rows="10" style="font-family:monospace;font-size:12px" value=${cf.config} onInput=${e => { cf.config = e.target.value; }}></textarea></div>
            ${cf.type === 'personality' && html`<div class="text-xs text-gray-500" id="personalityConfigHint">
              <b>Personality Quiz:</b> <code>questions</code> is a list of <code>{ "question": "…", "options": ["first", "second"] }</code> — the <b>first</b> option counts as A and the <b>second</b> as B. <code>outcomes</code> renames the four results in this order: <b>Balanced, Driver, Analyzer, Neutral</b>, each <code>{ "label": "…", "description": "…" }</code>. Leave a label empty to keep the engine's own; a quiz with no questions cannot be played.
            </div>`}
            ${cf.type === 'spin_wheel' && html`<div class="text-xs text-gray-500" id="spinConfigHint">
              <b>Spin Wheel:</b> <code>prize_pool.prizes</code> is a list of <code>{ "id": "p1", "label": "10% off", "weight": 1, "prize_type": "discount", "color": "#0ea5e9" }</code>. <code>id</code>, <code>label</code>, <code>weight</code> and <code>prize_type</code> are required; <code>color</code>, <code>inventory</code> (how many of that prize can be won) and <code>marketing_boost</code> are optional. A <code>prize_type</code> of <b>lose</b> is the no-win slice. Weights are relative — one win at weight 1 against a no-win at weight 3 wins one spin in four. The example saved above is already playable as it stands. <b>Spins per visitor per day</b> above writes <code>max_spins_per_day</code>: blank or 0 means a visitor can spin without limit.
            </div>`}
            ${cf.type === 'scratch_card' && html`<div class="text-xs text-gray-500" id="scratchConfigHint">
              <b>Scratch Card:</b> <code>win_probability</code> (0 to 1) is the share of cards that win, and <code>prize_pool.prizes</code> takes the same entry shape as the Spin Wheel (<code>id</code>, <code>label</code>, <code>weight</code>, <code>prize_type</code>, plus optional <code>color</code> and <code>inventory</code>). A winning card is awarded one of the prizes at random. The example saved above is already playable as it stands. <b>Spins per visitor per day</b> above writes <code>max_spins_per_day</code> and caps how often one visitor may play each day.
            </div>`}
            ${lfOn && html`<div class="border-t border-gray-100 pt-3 mt-3">
              <div class="flex items-center justify-between mb-2">
                <div class="text-sm font-semibold">🧩 Sections <span class="text-xs text-gray-400">(presentation order only — scoring, outcomes, tags, redirects and the webhook are unchanged)</span></div>
                <button class="btn btn-sm btn-outline" onClick=${addSection}>+ Add section</button>
              </div>
              ${ruleKeys.length === 0 && html`<div class="text-xs text-gray-400 mb-2">No question keys in config.rules yet — add rules above, then group them here.</div>`}
              ${sections.map((s, i) => html`<div class="p-2 mb-2 rounded" style="border:1px solid #e2e8f0">
                <div class="flex gap-2 items-center mb-1">
                  <input class="input" value=${s.title || ''} placeholder="Section title" onInput=${e => setSectionTitle(i, e.target.value)} />
                  <button class="btn btn-sm btn-red" onClick=${() => removeSection(i)}>✕</button>
                </div>
                <div class="flex flex-wrap gap-3">${ruleKeys.map(k => html`<label class="text-xs" style="display:flex;align-items:center;gap:4px">
                  <input type="checkbox" checked=${(s.questions || []).includes(k)} onChange=${() => toggleKey(i, k)} />${k}</label>`)}</div>
              </div>`)}
              <div class="text-xs text-gray-400">Saving merges <code>sections</code> into <code>config</code> — <code>rules</code> and <code>outcomes</code> are preserved. Questions not assigned to a section still appear on the public form (trailing); unknown keys are ignored.</div>
            </div>`}
            ${isEdit && html`<div class="border-t border-gray-100 pt-3 mt-3">
              <div class="flex items-center justify-between mb-2">
                <div class="text-sm font-semibold">🎨 Theme</div>
                <div class="flex gap-2">
                  <button class="btn btn-sm btn-outline" onClick=${resetTheme}>Reset to default</button>
                  <button class="btn btn-sm btn-blue" onClick=${saveTheme}>Save Theme</button>
                </div>
              </div>
              ${st.themeErr && html`<div id="themeNotice" class="text-xs mb-2" style="color:#b91c1c">⚠ ${st.themeErr}${st.theme ? '' : ' \u2014 the fields below hold DEFAULTS, not the stored theme'}</div>`}
              ${st.themeSaved && html`<div id="themeSaved" class="text-xs mb-2" style="color:#15803d">✓ ${st.themeSaved}</div>`}
              <div class="grid grid-cols-5 gap-2">
                ${colorField('primary_color', 'Primary')}
                ${colorField('accent_color', 'Accent')}
                ${colorField('background_color', 'Background')}
                ${colorField('text_color', 'Text')}
                ${colorField('button_text_color', 'Button text')}
              </div>
              <div class="grid grid-cols-2 gap-3 mt-3">
                <div><label class="text-xs font-medium block mb-1 text-gray-500">Font family</label>
                  <select class="input" value=${theme.font_family || THEME_DEFAULTS.font_family} onChange=${e => setTheme('font_family', e.target.value)}>${FONT_OPTIONS.map(f => html`<option value=${f}>${f.split(',')[0]}</option>`)}</select>
                </div>
                <div><label class="text-xs font-medium block mb-1 text-gray-500">Border radius: <b>${radiusPx}px</b></label>
                  <input type="range" min="0" max="24" step="1" value=${radiusPx} style="width:100%" onInput=${e => setTheme('border_radius', e.target.value)} />
                </div>
              </div>
              <div class="flex items-center gap-2 mt-3">
                <input type="checkbox" id="is-dark-mode" checked=${!!theme.dark_mode} onChange=${e => setTheme('dark_mode', e.target.checked)} />
                <label for="is-dark-mode" class="text-sm text-gray-600">Dark mode</label>
              </div>
              <div class="mt-3 p-3 rounded-lg" style="background:${theme.background_color};color:${theme.text_color};font-family:${theme.font_family};border-radius:${radiusPx}px;border:1px solid #e2e8f0">
                <div style="font-size:14px;font-weight:600">Preview</div>
                <div style="font-size:12px;color:${theme.accent_color};margin-top:2px">Accent highlight</div>
                <button style="margin-top:8px;background:${theme.primary_color};color:${theme.button_text_color};border:none;border-radius:${radiusPx}px;padding:6px 14px;font-weight:600;cursor:pointer">Primary button</button>
              </div>
            </div>`}
            <div class="flex gap-2 justify-end mt-4">
              <button class="btn btn-outline" onClick=${() => { hide(); }}>Cancel</button>
              <button class="btn" onClick=${doSave}>${isEdit ? 'Save' : 'Create Campaign'}</button>
            </div>
          </div>`;
        })()}
      </div>
    </div>`}
    ${st.embedItem && html`<div class="modal" id="embedModal" onClick=${e => e.target === e.currentTarget && (closeEmbed())}>
      <div class="modal-content" style="max-width:720px">
        <h3 class="text-lg font-bold mb-1">Embed — ${st.embedItem.name}</h3>
        <p class="text-xs text-gray-500 mb-4">Paste these on your own website. The player is served from the app host, so every value below is absolute.</p>
        ${st.embedErr && html`<div class="text-red-500 text-sm mb-3">${st.embedErr}</div>`}
        ${!st.embed && !st.embedErr && html`<div class="text-gray-400 text-sm">Loading embed options…</div>`}
        ${st.embed && html`<div class="space-y-4">
          <div>
            <div class="flex items-center justify-between mb-1"><label class="text-sm font-semibold">Direct Link</label>
              <button class="btn btn-sm btn-outline" id="embedCopyDirect" onClick=${() => copyText('direct', st.embed.play_url)}>Copy</button></div>
            <textarea class="input" id="embedDirect" readonly rows="1" style="font-family:monospace;font-size:11px">${st.embed.play_url}</textarea>
          </div>
          <div>
            <div class="flex items-center justify-between mb-1"><label class="text-sm font-semibold">Iframe Embed</label>
              <button class="btn btn-sm btn-outline" id="embedCopyIframe" onClick=${() => copyText('iframe', st.embed.embed_code)}>Copy</button></div>
            <textarea class="input" id="embedIframe" readonly rows="6" style="font-family:monospace;font-size:11px">${st.embed.embed_code}</textarea>
          </div>
          <div>
            <div class="flex items-center justify-between mb-1"><label class="text-sm font-semibold">Widget Script</label>
              ${st.embed.widget_snippet_available
                ? html`<button class="btn btn-sm btn-red" id="embedDisableWidget" onClick=${disableWidget}>Stop serving</button>`
                : html`<button class="btn btn-sm btn-blue" id="embedCreateWidget" onClick=${createWidget}>Create widget snippet</button>`}</div>
            ${st.embed.widget_snippet_available
              ? html`<textarea class="input" id="embedWidget" readonly rows="2" style="font-family:monospace;font-size:11px">${st.embed.widget_snippet}</textarea>`
              : html`<div class="text-xs text-gray-500" id="embedWidgetNone">No widget snippet yet for this campaign — create one to get the popup overlay script tag.</div>`}
          </div>
          ${st.embedCopied && html`<div class="text-xs text-green-600" id="embedCopied">✓ Copied the ${st.embedCopied === 'direct' ? 'direct link' : st.embedCopied === 'iframe' ? 'iframe embed' : 'widget script'}</div>`}
        </div>`}
        <div class="flex gap-2 justify-end mt-4"><button class="btn btn-outline" id="embedClose" onClick=${closeEmbed}>Close</button></div>
      </div>
    </div>`}
    ${st.drawItem && html`<div class="modal" id="drawModal" onClick=${e => e.target === e.currentTarget && closeDraw()}>
      <div class="modal-content" style="max-width:620px">
        <h3 class="text-lg font-bold mb-1">Draw a winner — ${st.drawItem.name}</h3>
        <p class="text-xs text-gray-500 mb-4">Runs this raffle's draw on the server. The pick is seeded and recorded, so it can be checked afterwards, and the winning entry is marked as the winner. Everyone who entered is in the draw.</p>
        ${st.drawErr && html`<div class="text-red-500 text-sm mb-3" id="drawErr">${st.drawErr}</div>`}
        ${st.drawMsg && html`<div class="text-sm mb-3" style="color:#15803d" id="drawMsg">✓ ${st.drawMsg}</div>`}
        ${!st.drawEntries && !st.drawErr && html`<div class="text-gray-400 text-sm" id="drawLoading">Reading this raffle's entries…</div>`}
        ${st.drawEntries && html`<div class="text-sm mb-3" id="drawCount">${st.drawEntries.length} ${st.drawEntries.length === 1 ? 'entry' : 'entries'} in this raffle.</div>`}
        ${st.drawEntries && st.drawEntries.length === 0 && html`<div class="text-xs text-gray-500 mb-2" id="drawNone">Nobody has entered yet, so there is nothing to draw from. Share this campaign's link first.</div>`}
        ${currentWinner() ? html`<div class="card p-3 mb-3" id="drawWinner">
          <div class="text-xs text-gray-500">Current winner</div>
          <div class="text-base font-semibold" id="drawWinnerName">${currentWinner().contact_name || '(no name on file)'}</div>
          <div class="text-xs text-gray-600" id="drawWinnerContact">${currentWinner().contact_email || ''}${currentWinner().contact_phone ? ' · ' + currentWinner().contact_phone : ''}</div>
        </div>` : html``}
        <div class="flex gap-2 justify-end mt-4">
          <button class="btn btn-outline" id="drawClose" onClick=${closeDraw}>Close</button>
          ${currentWinner()
            ? html`<button class="btn btn-primary" id="drawRedraw" disabled=${!st.drawEntries || st.drawEntries.length < 2} onClick=${() => drawRaffle(true)}>Redraw — pick a different winner</button>`
            : html`<button class="btn btn-primary" id="drawWin" disabled=${!st.drawEntries || st.drawEntries.length === 0} onClick=${() => drawRaffle(false)}>Draw the winner</button>`}
        </div>
      </div>
    </div>`}
    ${st.fieldsItem && html`<div class="modal" id="fieldsModal" onClick=${e => e.target === e.currentTarget && closeFields()}>
      <div class="modal-content" style="max-width:720px">
        <h3 class="text-lg font-bold mb-1">Entry form fields — ${st.fieldsItem.name}</h3>
        <p class="text-xs text-gray-500 mb-4">Extra questions your customer answers on this campaign's own entry page, under the name and email. They are saved with the entry the player sends.</p>
        ${st.fieldsErr && html`<div class="text-red-500 text-sm mb-3" id="fieldsErr">${st.fieldsErr}</div>`}
        ${st.fieldsSaved && html`<div class="text-xs text-green-600 mb-3" id="fieldsSaved">✓ ${st.fieldsSaved}</div>`}
        ${!st.fields && !st.fieldsErr && html`<div class="text-gray-400 text-sm" id="fieldsLoading">Reading this campaign's fields…</div>`}
        ${st.fields && (st.fields.length === 0
          ? html`<div class="text-xs text-gray-500 mb-2" id="fieldsNone">No extra fields yet — the entry form asks for name and email only.</div>`
          : html`<table class="w-full text-sm" id="fieldsTable"><thead><tr class="text-left text-xs text-gray-500"><th class="py-1">Label</th><th>Type</th><th>Required</th><th></th></tr></thead><tbody>
              ${st.fields.map((f, i) => html`<tr data-field-id=${f.id} data-field-key=${f.field_key}>
                <td class="py-1">${f.field_label} <span class="text-xs text-gray-400">${f.field_key}</span></td>
                <td>${f.field_type}</td>
                <td><input type="checkbox" checked=${!!f.required} onChange=${() => toggleFieldRequired(f)} /></td>
                <td class="text-right">
                  <button class="btn btn-sm btn-outline" data-move-up=${f.id} disabled=${i === 0} onClick=${() => moveField(i, -1)}>↑</button>
                  <button class="btn btn-sm btn-outline" data-move-down=${f.id} disabled=${i === st.fields.length - 1} onClick=${() => moveField(i, 1)}>↓</button>
                  <button class="btn btn-sm btn-red" data-field-del=${f.id} onClick=${() => removeField(f)}>Delete</button>
                </td></tr>`)}
            </tbody></table>`)}
        <div class="mt-4 pt-3" style="border-top:1px solid #e2e8f0">
          <label class="text-sm font-semibold">Add a field</label>
          <div class="flex gap-2 mt-2 items-end">
            <div style="flex:2"><label class="text-xs text-gray-500">Label your customer reads</label>
              <input class="input" id="fieldLabel" value=${st.fieldsForm.field_label} placeholder="Company size" onInput=${e => { st.fieldsForm.field_label = e.target.value; }} /></div>
            <div style="flex:1"><label class="text-xs text-gray-500">Type</label>
              <select class="input" id="fieldType" onChange=${e => { st.fieldsForm.field_type = e.target.value; renderApp(); }}>
                ${FIELD_TYPES.map(t => html`<option value=${t} selected=${st.fieldsForm.field_type === t}>${t}</option>`)}
              </select></div>
            <div><label class="text-xs text-gray-500">Required</label><br/>
              <input type="checkbox" id="fieldRequired" checked=${!!st.fieldsForm.required} onChange=${e => { st.fieldsForm.required = e.target.checked; }} /></div>
          </div>
          ${(st.fieldsForm.field_type === 'select' || st.fieldsForm.field_type === 'checkbox') && html`<div class="mt-2"><label class="text-xs text-gray-500">Choices, comma separated</label>
            <input class="input" id="fieldOptions" value=${st.fieldsForm.options} placeholder="1-10, 11-50, 51+" onInput=${e => { st.fieldsForm.options = e.target.value; }} /></div>`}
          <div class="flex justify-end mt-3"><button class="btn btn-primary" id="fieldAdd" onClick=${addField}>Add field</button></div>
        </div>
        <div class="flex gap-2 justify-end mt-4"><button class="btn btn-outline" id="fieldsClose" onClick=${closeFields}>Close</button></div>
      </div>
    </div>`}
    ${st.deliveryItem && html`<div class="modal" id="deliveryModal" onClick=${e => e.target === e.currentTarget && (closeDelivery())}>
      <div class="modal-content" style="max-width:760px">
        <h3 class="text-lg font-bold mb-1">Delivery — ${st.deliveryItem.name}</h3>
        <p class="text-xs text-gray-500 mb-4">What happens when the mechanic resolves. Saved into this campaign's delivery_config beside your IQS/CoreSwift keys, which are left untouched.</p>
        ${st.deliveryErr && html`<div class="text-red-500 text-sm mb-3" id="deliveryErr">${st.deliveryErr}</div>`}
        ${st.deliverySaved && html`<div class="text-xs text-green-600 mb-3" id="deliverySaved">${st.deliverySaved}</div>`}
        ${st.deliveryLegs && html`<div>
          ${deliveryLegBlock('on_win', 'On win')}
          ${deliveryLegBlock('on_lose', 'On lose')}
          <div class="text-xs text-gray-400">Webhook targets come from the Integration Center. The redirect is returned to the player after the outcome; the email and webhooks are recorded in the delivery log.</div>
        </div>`}
        ${st.deliveryAttempts && html`<div class="mt-4" id="deliveryAttempts">
          <div class="font-semibold text-sm mb-1">What actually happened</div>
          ${st.deliveryAttempts.length === 0
            ? html`<div class="text-xs text-gray-400" id="deliveryAttemptsEmpty">No delivery attempt has been recorded for this campaign yet. Every webhook, CRM or Mailchimp push an entry triggers writes one row here.</div>`
            : html`<table class="w-full text-sm" id="deliveryAttemptsTable">
                <thead><tr class="text-left text-xs text-gray-500"><th class="py-1">When</th><th>Where</th><th>Result</th><th>What the far end said</th></tr></thead>
                <tbody>${st.deliveryAttempts.map(a => html`<tr class="border-t" id=${'attempt-' + (a.entry_id || '')}>
                  <td class="py-1 text-xs">${String(a.attempted_at || '').replace('T', ' ').slice(0, 16)}</td>
                  <td class="text-xs">${a.method || 'delivery'}${a.target ? html`<div class="text-gray-400" style="word-break:break-all">${a.target}</div>` : ''}</td>
                  <td class="text-xs" style=${a.success ? 'color:#15803d' : 'color:#b91c1c'}>${a.success ? 'delivered' : 'failed'}${a.response_code ? ' (' + a.response_code + ')' : ''}</td>
                  <td class="text-xs text-gray-500" style="max-width:320px">${String(a.response_body || '').slice(0, 220)}</td>
                </tr>`)}</tbody></table>`}
        </div>`}
        <div class="flex gap-2 justify-end mt-4">
          <button class="btn btn-outline" id="deliveryClose" onClick=${closeDelivery}>Close</button>
          <button class="btn" id="deliverySave" onClick=${saveDelivery}>Save delivery</button>
        </div>
      </div>
    </div>`}
    ${st.linkItem && html`<div class="modal" id="linksModal" onClick=${e => e.target === e.currentTarget && (closeLinks())}>
      <div class="modal-content" style="max-width:820px">
        <h3 class="text-lg font-bold mb-1">Connected integrations — ${st.linkItem.name}</h3>
        <p class="text-xs text-gray-500 mb-4">When a player wins this campaign, IncentiveSwift posts the win to each connected webhook target. Targets themselves live in the Integration Center; this screen only binds one to this campaign.</p>
        ${st.linkErr && html`<div class="text-red-500 text-sm mb-3" id="linksErr">${st.linkErr}</div>`}
        ${st.linkMsg && html`<div class="text-xs text-green-600 mb-3" id="linksMsg">${st.linkMsg}</div>`}
        ${st.links === null && html`<div class="text-xs text-gray-400" id="linksLoading">Loading…</div>`}
        ${st.links && st.links.length === 0 && html`<div class="text-sm text-gray-500 mb-4" id="linksEmpty">Nothing connected yet — a win on this campaign posts to nobody.</div>`}
        ${st.links && st.links.length > 0 && html`<table class="w-full text-sm mb-4">
          <thead><tr class="text-left text-xs text-gray-500"><th class="py-1">Target</th><th>Provider</th><th>Fires on</th><th>State</th><th></th></tr></thead>
          <tbody>${st.links.map(r => html`<tr class="border-t" id=${'link-row-' + r.integration_id}>
            <td class="py-2">${r.name || r.integration_id}<div class="text-xs text-gray-400">${r.webhook_url || ''}</div></td>
            <td>${r.provider || ''}</td>
            <td class="text-xs">${(r.trigger_events || []).join(', ') || '—'}</td>
            <td class="text-xs">${r.enabled === false ? 'switched off' : 'active'}${r.is_active === false ? ' · target itself is off' : ''}</td>
            <td class="text-right"><button class="btn btn-sm btn-red" data-unlink=${r.integration_id} onClick=${() => unlinkLink(r)}>Disconnect</button></td>
          </tr>`)}</tbody></table>`}
        <div class="rounded-lg p-3 mb-3" style="border:1px solid #e2e8f0">
          <div class="font-semibold text-sm mb-2">Connect a target</div>
          ${st.linkTargets === null && html`<div class="text-xs text-gray-400">Loading your targets…</div>`}
          ${st.linkTargets && st.linkTargets.length === 0 && html`<div class="text-xs text-gray-400" id="linksNoTargets">No unconnected webhook targets on this account. Create one in the Integration Center first.</div>`}
          ${st.linkTargets && st.linkTargets.length > 0 && html`<div class="flex gap-2 items-center" id="linksPicker">
            <select class="input" id="linkPick" onChange=${e => { st.linkPick = e.target.value; }}>
              <option value="">Choose a webhook target…</option>
              ${st.linkTargets.map(t => html`<option value=${t.id} selected=${String(st.linkPick) === String(t.id)}>${(t.name || t.id) + ' · ' + (t.provider || 'webhook')}</option>`)}
            </select>
            <button class="btn btn-primary" id="linkConnect" disabled=${!!st.linkSaving} onClick=${connectLink}>Connect</button>
          </div>`}
          <div class="text-xs text-gray-400 mt-2">Fires on a win — the only event this app dispatches today. The payload carries the player, the prize and the campaign.</div>
        </div>
        <div class="flex gap-2 justify-end mt-4"><button class="btn btn-outline" id="linksClose" onClick=${closeLinks}>Close</button></div>
      </div>
    </div>`}
    ${st.boostItem && html`<div class="modal" id="boostModal" onClick=${e => e.target === e.currentTarget && (closeBoost())}>
      <div class="modal-content" style="max-width:760px">
        <h3 class="text-lg font-bold mb-1">Reward delivery — ${st.boostItem.name}</h3>
        <p class="text-xs text-gray-500 mb-4">Email/SMS reward dispatch when this campaign resolves: Dining Advantage dining vouchers and RedeemVacations hotel savings cards. Saved into this campaign own config, beside your IQS and CoreSwift keys, which are left untouched. The API key is the one on your Reward delivery row in the Integration Center.</p>
        ${!st.boostLoaded && html`<div class="text-xs text-gray-400" id="boostLoading">Reading the current config...</div>`}
        ${st.boostErr && html`<div class="text-red-500 text-sm mb-3" id="boostErr">${st.boostErr}</div>`}
        ${st.boostSaved && html`<div class="text-xs text-green-600 mb-3" id="boostSaved">${st.boostSaved}</div>`}
        ${st.boostLoaded && html`<div>
          <label class="flex items-center gap-2 text-sm mb-3"><input type="checkbox" id="boostOn" checked=${st.boostOn} onChange=${e => { st.boostOn = e.target.checked; st.boostSaved = ''; renderApp(); }} /> Send a reward for this campaign</label>
          ${st.boostOn && html`<div>
            <div class="grid grid-cols-2 gap-3">
              <div><label class="text-xs font-medium block mb-1 text-gray-500">Incentive</label>
                <select class="input" id="boostType" onChange=${e => { st.boostType = e.target.value; const r = boostTypeRow(); st.boostAmount = (r && r.defaultAmount) ? String(r.defaultAmount) : ''; st.boostDest = ''; st.boostSaved = ''; renderApp(); }}>
                  ${BOOST_TYPES.map(t => html`<option value=${t.value} selected=${st.boostType === t.value}>${t.label}</option>`)}
                </select></div>
              ${st.boostType === 'vacation_incentive'
                ? html`<div><label class="text-xs font-medium block mb-1 text-gray-500">Destination (Offer ID)</label>
                    <div class="flex gap-2"><input class="input" id="boostDest" placeholder="e.g. 41" value=${st.boostDest} onInput=${e => { st.boostDest = e.target.value; }} /><button class="btn btn-outline" id="boostLoadDests" onClick=${loadBoostDests}>Load list</button></div>
                    ${st.boostDestsErr && html`<div class="text-xs text-amber-600 mt-1" id="boostDestsErr">The reward service did not answer: ${st.boostDestsErr}</div>`}
                    ${st.boostDests && html`<div class="text-xs mt-1"><select class="input" id="boostDestPick" onChange=${e => { if (e.target.value) { st.boostDest = e.target.value; renderApp(); } }}><option value="">${st.boostDests.length} destination${st.boostDests.length === 1 ? '' : 's'} on this account</option>${st.boostDests.map(d => html`<option value=${String(d.id)}>${d.id} - ${d.name}${d.country ? ' (' + d.country + ')' : ''}</option>`)}</select></div>`}
                  </div>`
                : html`<div><label class="text-xs font-medium block mb-1 text-gray-500">Amount</label>
                    <select class="input" id="boostAmount" onChange=${e => { st.boostAmount = e.target.value; st.boostSaved = ''; renderApp(); }}>
                      ${(boostTypeRow() ? boostTypeRow().amounts : []).map(a => html`<option value=${String(a)} selected=${String(a) === st.boostAmount}>$${a}</option>`)}
                    </select></div>`}
            </div>
            <div class="grid grid-cols-2 gap-3 mt-3">
              <div><label class="text-xs font-medium block mb-1 text-gray-500">Sender (optional)</label><input class="input" id="boostSender" placeholder="your sender id from your reward account" value=${st.boostSender} onInput=${e => { st.boostSender = e.target.value; }} /></div>
              <div><label class="text-xs font-medium block mb-1 text-gray-500">Business (optional)</label><input class="input" id="boostBusiness" placeholder="your business id from your reward account" value=${st.boostBusiness} onInput=${e => { st.boostBusiness = e.target.value; }} /></div>
            </div>
            <div class="mt-3"><label class="text-xs font-medium block mb-1 text-gray-500">Send it when</label>
              <label class="flex items-center gap-2 text-xs"><input type="checkbox" id="boostWin" checked=${st.boostWin} onChange=${e => { st.boostWin = e.target.checked; st.boostSaved = ''; renderApp(); }} /> the player wins</label>
              <label class="flex items-center gap-2 text-xs"><input type="checkbox" id="boostRedeem" checked=${st.boostRedeem} onChange=${e => { st.boostRedeem = e.target.checked; st.boostSaved = ''; renderApp(); }} /> the player redeems a reward</label>
            </div>
            <div class="text-xs text-gray-400 mt-3">The contact comes from the entry that triggered this. An entry with no email address is skipped and logged, never sent to the vendor.</div>
          </div>`}
        </div>`}
        <div class="flex gap-2 justify-end mt-4">
          <button class="btn btn-outline" id="boostClose" onClick=${closeBoost}>Close</button>
          <button class="btn" id="boostSave" onClick=${saveBoost}>Save reward delivery</button>
        </div>
      </div>
    </div>`}
    ${st.redirectsItem && html`<div class="modal" id="redirectsModal" onClick=${e => e.target === e.currentTarget && (closeRedirects())}>
      <div class="modal-content" style="max-width:820px">
        <h3 class="text-lg font-bold mb-1">Redirects — ${st.redirectsItem.name}</h3>
        <p class="text-xs text-gray-500 mb-4">Where a visitor goes after they finish. A specific answer or wheel segment beats a score band or outcome; every rule is checked AFTER the entry, score, lead and prize are saved, so a redirect can never cost you a lead.</p>
        ${st.redirectsErr && html`<div class="text-red-500 text-sm mb-3" id="redirectsErr">${st.redirectsErr}</div>`}
        ${st.redirectsMsg && html`<div class="text-xs text-green-600 mb-3" id="redirectsMsg">${st.redirectsMsg}</div>`}
        ${st.redirects === null && !st.redirectsErr && html`<div class="text-xs text-gray-400" id="redirectsLoading">Reading this campaign's rules…</div>`}
        ${st.redirectDraft && html`<div>
          ${st.redirectDraft.length === 0 && html`<div class="text-sm text-gray-500 mb-3" id="redirectsEmpty">No rules yet — everyone sees the normal result screen. Add a rule to send a particular answer, wheel segment, score, outcome or Nth play somewhere else.</div>`}
          <div id="redirectRules">${st.redirectDraft.map((r, i) => html`<div class="rounded-lg p-3 mb-2" style="border:1px solid #e2e8f0" id=${'redirect-rule-' + i}>
            <div class="flex items-center gap-2">
              <select class="input" id=${'redirect-' + i + '-kind'} onChange=${e => setRedirectKind(i, e.target.value)}>
                ${REDIRECT_KINDS.map(k => html`<option value=${k.id} selected=${r.rule_kind === k.id}>${k.label}</option>`)}
              </select>
              <label class="flex items-center gap-1 text-xs whitespace-nowrap"><input type="checkbox" id=${'redirect-' + i + '-active'} checked=${r.is_active !== false} onChange=${e => { st.redirectDraft[i].is_active = e.target.checked; st.redirectsMsg = ''; renderApp(); }} /> on</label>
              <button class="btn btn-sm btn-outline whitespace-nowrap" id=${'redirect-' + i + '-test'} onClick=${() => previewRedirect(r)}>Test</button>
              <button class="btn btn-sm btn-red" id=${'redirect-' + i + '-remove'} onClick=${() => delRedirect(i)}>Remove</button>
            </div>
            ${redirectTriggerHtml(r, i)}
            <div class="mt-2"><label class="text-xs text-gray-500 block mb-1">Send them to</label>
              <input class="input" type="url" id=${'redirect-' + i + '-url'} placeholder="https://example.com/winner" value=${r.url || ''} onInput=${e => { st.redirectDraft[i].url = e.target.value; }} /></div>
            <div class="text-xs text-gray-400 mt-1">Full address including https://. On a spin wheel you can put {code} in it and the winner's redemption code is filled in.</div>
          </div>`)}</div>
          <button class="btn btn-outline" id="redirectAdd" onClick=${addRedirect}>+ Add rule</button>
          ${st.redirectPreviewErr && html`<div class="text-red-500 text-sm mt-3" id="redirectPreviewErr">${st.redirectPreviewErr}</div>`}
          ${st.redirectPreview && html`<div class="rounded-lg p-3 mt-3 text-sm" style="background:#f0f9ff;border:1px solid #bae6fd" id="redirectPreview">
            <div class="font-semibold mb-1">Test result</div>
            ${st.redirectPreview.redirect_url
              ? html`<div>A visitor matching this rule is sent to <b>${st.redirectPreview.redirect_url}</b>${st.redirectPreview.matched ? html` <span class="text-xs text-gray-500">(decided by: ${st.redirectPreview.matched.description})</span>` : ''}${st.redirectPreview.loop_guard_applied ? html`<div class="text-xs text-amber-600 mt-1">That address points back at this play page, so the visitor would loop — save a different address.</div>` : ''}</div>`
              : html`<div class="text-xs text-gray-600">${st.redirectPreview.fallback_shown || 'No rule matched.'}</div>`}
          </div>`}
          ${redirectFallbackHtml()}
        </div>`}
        <div class="flex gap-2 justify-end mt-4">
          <button class="btn btn-outline" id="redirectsClose" onClick=${closeRedirects}>Close</button>
          <button class="btn" id="redirectsSave" disabled=${!st.redirectDraft} onClick=${saveRedirects}>Save redirects</button>
        </div>
      </div>
    </div>`}
    ${st.deleteItem && html`<div class="modal" id="deleteCampaignModal" onClick=${e => e.target === e.currentTarget && closeDelete()}>
      <div class="modal-content" style="max-width:620px">
        <h3 class="text-lg font-bold mb-1">Delete “${st.deleteItem.name}” permanently?</h3>
        <p class="text-xs text-gray-500 mb-4">Deleting is the only action that removes a campaign's data. Pausing stops it and keeps everything.</p>
        ${st.deleteErr && html`<div class="text-red-500 text-sm mb-3" id="deleteErr">${st.deleteErr}</div>`}
        ${st.deleteMsg && html`<div class="text-sm mb-3" style="color:#15803d" id="deleteMsg">✓ ${st.deleteMsg}</div>`}
        ${!st.deleteImpact && !st.deleteErr && html`<div class="text-gray-400 text-sm mb-3" id="deleteLoading">Counting what this campaign holds…</div>`}
        ${st.deleteImpact && html`<div class="rounded-lg p-3 mb-4" id="deleteCounts" style="background:#fef2f2;border:1px solid #fecaca">
          <div class="text-sm font-semibold mb-1" style="color:#991b1b">This deletes, for good:</div>
          <ul class="text-sm" style="color:#7f1d1d">
            <li><b id="deleteEntryCount">${st.deleteImpact.entries}</b> ${st.deleteImpact.entries === 1 ? 'entry' : 'entries'}</li>
            <li><b id="deleteLeadCount">${st.deleteImpact.leads}</b> ${st.deleteImpact.leads === 1 ? 'lead' : 'leads'} (the people behind them)</li>
            <li><b id="deleteResultCount">${st.deleteImpact.results}</b> ${st.deleteImpact.results === 1 ? 'recorded result' : 'recorded results'}</li>
            ${st.deleteImpact.kiosk_plays ? html`<li><b id="deleteKioskCount">${st.deleteImpact.kiosk_plays}</b> tablet ${st.deleteImpact.kiosk_plays === 1 ? 'play' : 'plays'}</li>` : ''}
          </ul>
          ${st.deleteImpact.coreswift_connected && html`<div class="text-xs mt-2" id="deleteCoreswiftSafe" style="color:#166534">These leads are already in CoreSwift — they are safe there.</div>`}
        </div>`}
        <div class="flex flex-wrap gap-2 mb-4">
          <button class="btn btn-sm btn-outline" id="deleteDownload" onClick=${() => downloadCampaignData(st.deleteItem)}>Download this campaign's data</button>
          <button class="btn btn-sm btn-outline" id="deletePauseInstead" onClick=${pauseInsteadOfDelete}>Pause it instead</button>
        </div>
        <label class="text-xs font-medium block mb-1 text-gray-500">To confirm, type <b>DELETE</b> in the box</label>
        <input class="input" id="deleteTypedConfirm" placeholder="DELETE" value=${st.deleteTyped || ''} onInput=${e => { st.deleteTyped = e.target.value; renderApp(); }} />
        <div class="flex gap-2 justify-end mt-4">
          <button class="btn btn-outline" id="deleteCancel" onClick=${closeDelete}>Cancel</button>
          <button class="btn btn-red" id="deleteConfirm" disabled=${st.deleteTyped !== 'DELETE'} onClick=${confirmDelete}>Delete campaign</button>
        </div>
      </div>
    </div>`}
  </div>`;
};

// ---- LOYALTY PROGRAMS ----
// ============================================================
// LOYALTY — Full Admin Module (14 areas)
// ============================================================


register({
  nav: [
  {
    "order": 7,
    "id": "campaigns",
    "label": "Campaigns",
    "icon": "\ud83d\udce2"
  },
  {
    "order": 7.5,
    "id": "iqs",
    "label": "IQS — Qualifying Surveys",
    "icon": "\ud83c\udfaf",
    "href": "https://app.incentiveswift.com/iqs.html",
    "title": "IQS — Intelligent Qualifying Surveys: the qualifying-survey module (separate from campaign types; a survey can optionally gate a campaign)"
  }
],
  views: { 'campaigns': Campaigns },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "campaigns": { title: "Campaigns", desc: "Your incentive campaigns \u2014 the games and forms customers play (quizzes, spin wheels, scratch cards and more). Every row shows Active, Paused or Draft. Pausing stops a campaign everywhere (phone link, tablet, embed) and keeps every entry, lead and result; Resume campaign starts it again where it left off. Download data saves every entry as a spreadsheet file. Redirects decides where a finished player goes — a chosen answer, a wheel segment, a score band, an outcome, or after a set number of plays — and Test shows the destination before you save. Delete is the only action that removes data, and it asks you to type DELETE first.", actions: ["Create a campaign", "Pause or resume a campaign without deleting anything", "Download a campaign's data as a spreadsheet", "Send finished players to different pages based on what they answered, which segment they landed on, their score or how many times they played", "Delete a campaign only after the warning and the typed DELETE"] , guideHref: '/admin-guide.html#campaigns' }
});

/* Used by another module in the console (one feature per file, explicit contract). */
export { Campaigns };
