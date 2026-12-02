/* IncentiveSwift admin console — module `loyalty`.
 *
 * Screens owned here: loyalty, growth.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, S, h, html, plural, renderApp, viewState, register } from '../core.js';
import { Campaigns } from './campaigns.js';

const LoyaltyPrograms = () => {
  const st = viewState('loyalty', { tab: 'programs', list: [], tiers: [], rewards: [], earned: [], earnedPending: 0, pledges: [], referrals: [], credits: [], members: [], memberProg: null, memberSearch: '', memberErr: '', memberBusy: false, card: null, md: null, mdBusy: false, mdErr: '', scans: [], dashboard: null, showModal: false, editItem: null, search: '', refLoading: false, tierProgId: null, tierErr: '', ladder: [], ladderErr: '', ladderMsg: '', ladderDraft: null });
  if (!st._loaded) { st._loaded = true; loadPrograms(); loadEarned(); loadPlanGate(); loadRedeemSettings(); }

  // The plan gate (cron 2026-11-09). `GET /loyalty/check-plan` existed with no screen anywhere, so
  // a workspace whose plan excludes `module_loyalty_program` met a builder that silently refused
  // at save time with no explanation. This reads the SAME answer `create_program` now enforces
  // (handlers/loyalty.rs::plan_allows_loyalty), so the notice and the refusal cannot disagree.
  // A failed read shows nothing rather than claiming a plan state: an unreachable check is not
  // "your plan excludes this".
  async function loadPlanGate() {
    try { st.planGate = await API.get('/loyalty/check-plan'); }
    catch (e) { st.planGate = null; }
    renderApp();
  }
  const tierLabel = (s) => s ? String(s).replace(/[-_]+/g, ' ').replace(/\b\w/g, c => c.toUpperCase()) : 'current';
  async function loadPrograms() { try { const data = await API.get('/loyalty/programs'); st.list = Array.isArray(data.programs||data) ? (data.programs||data) : []; renderApp(); } catch(e){ console.error(e); } }

  async function loadTiers(progId) { if (!progId) { st.tiers = []; st.tierErr = ''; renderApp(); return; } try { const data = await API.get('/loyalty/tiers?program_id='+encodeURIComponent(progId)); st.tiers = data.tiers||[]; st.tierErr=''; renderApp(); } catch(e){ st.tiers=[]; st.tierErr=(e && e.message) || String(e); renderApp(); } }
  // ── The STATUS ladder ─────────────────────────────────────────────────────────────────────────
  // A DIFFERENT table from the reward tiers above. `loyalty_tiers` is what the check-in path reads
  // (mechanics::loyalty_checkin::resolve_tier) to decide the rung a member holds and the multiplier
  // their points earn, and it is what the public check-in page prints. Until 2026-11-08 nothing in
  // this console could write those rows, so switching Tiers on gave every programme an EMPTY ladder:
  // the switch did nothing and the member page had nothing to show. This card is the writer's front.
  async function loadStatusLadder(progId) {
    st.ladderErr = ''; st.ladderMsg = '';
    if (!progId) { st.ladder = []; st.ladderDraft = null; renderApp(); return; }
    try {
      const data = await API.get('/loyalty/programs/' + encodeURIComponent(progId) + '/status-tiers');
      st.ladder = (data.tiers || []).map(t => ({ name: t.name, min_points: t.min_points, color: t.color || '#94a3b8', multiplier: t.multiplier == null ? 1 : t.multiplier }));
      st.ladderDraft = st.ladder.map(r => Object.assign({}, r));
      st.ladderErr = '';
    } catch (e) { st.ladder = []; st.ladderDraft = null; st.ladderErr = (e && e.message) || String(e); }
    renderApp();
  }
  const ladderRows = () => (st.ladderDraft || st.ladder || []);
  const setLadderField = (i, field, val) => { const rows = ladderRows(); if (!rows[i]) return; rows[i][field] = val; st.ladderMsg = ''; renderApp(); };
  const addLadderRow = () => {
    if (!tierProg()) { alert('Create a loyalty program first - every rung belongs to one.'); return; }
    if (!st.ladderDraft) st.ladderDraft = ladderRows().map(r => Object.assign({}, r));
    const last = st.ladderDraft[st.ladderDraft.length - 1];
    st.ladderDraft.push({ name: '', min_points: last ? (parseInt(last.min_points, 10) || 0) + 100 : 0, color: '#94a3b8', multiplier: last ? (Number(last.multiplier) || 1) : 1 });
    st.ladderMsg = ''; renderApp();
  };
  const removeLadderRow = (i) => {
    if (!st.ladderDraft) st.ladderDraft = ladderRows().map(r => Object.assign({}, r));
    st.ladderDraft.splice(i, 1); st.ladderMsg = ''; renderApp();
  };
  const saveStatusLadder = async () => {
    const p = tierProg();
    if (!p) { alert('Create a loyalty program first.'); return; }
    const rows = ladderRows();
    for (const r of rows) { if (!String(r.name || '').trim()) { st.ladderMsg = ''; st.ladderErr = 'Every rung needs a name.'; renderApp(); return; } }
    try {
      const body = { tiers: rows.map(r => ({ name: String(r.name).trim(), min_points: Math.max(0, parseInt(r.min_points, 10) || 0), color: String(r.color || '#94a3b8').trim(), multiplier: Number(r.multiplier) || 1 })) };
      const res = await API.put('/loyalty/programs/' + p.id + '/status-tiers', body);
      await loadStatusLadder(p.id);
      st.ladderMsg = 'Saved - ' + (res && res.tier_count != null ? res.tier_count : rows.length) + ' rung(s). The public check-in page shows them now.';
      renderApp();
    } catch (e) { st.ladderErr = (e && e.message) || String(e); renderApp(); }
  };

  async function loadRewards() { try { const data = await API.get('/loyalty/rewards'); st.rewards = data.rewards||[]; renderApp(); } catch(e){ st.rewards=[]; } }
  // The redemptions themselves — a different reader from the tier catalogue above. A failure here
  // must be VISIBLE (a blank list and a broken route look identical otherwise).
  async function loadEarned() { try { const d = await API.get('/loyalty/rewards/earned'); st.earned = Array.isArray(d.earned)?d.earned:[]; st.earnedPending = d.pending||0; st.earnedErr=''; renderApp(); } catch(e){ st.earned=[]; st.earnedPending=0; st.earnedErr=(e&&e.message)||String(e); renderApp(); } }
  async function loadPledges() { try { const data = await API.get('/admin/pledges'); st.pledges = data.pending_pledges||[]; renderApp(); } catch(e){ st.pledges=[]; } }
  async function loadReferrals() { st.refLoading = true; renderApp(); try { const data = await API.get('/loyalty/referrals'); st.referrals = data.referrals||[]; st.referralCount = data.referral_count||0; st.referralCode = data.code||null; st.refLoading=false; renderApp(); } catch(e){ st.referrals=[]; st.refLoading=false; renderApp(); } }
  async function loadCredits() { try { const data = await API.get('/credits/balance'); const hist = await API.get('/credits/history'); st.credits = {balance:data,history:hist.transactions||hist||[]}; renderApp(); } catch(e){ st.credits={balance:{},history:[]}; } }
  async function loadDashboard(progSlug) { try { const data = await API.get('/loyalty/dashboard/admin/'+progSlug); st.dashboard = data; renderApp(); } catch(e){ st.dashboard=null; } }
  async function loadLedger() {
    try { const data = await API.get('/admin/treasury/summary'); st.treasury = data; renderApp(); } catch(e){ st.treasury = null; }
    try { const businesses = await API.get('/admin/treasury/businesses'); st.businessLedgers = businesses; renderApp(); } catch(e){ st.businessLedgers = []; }
    // The issuance log is a real route the backend has always served (and the API guide below already
    // lists) but no screen rendered: a backend route with no UI is a defect. Read it alongside the
    // ledger so the Treasury tab shows the actual point-issuance events, not just the monthly rollup.
    try { st.issuanceLog = await API.get('/admin/treasury/issuance-log?limit=50'); } catch(e){ st.issuanceLog = { items: [] }; }
    // The float POSITION and the rule in force. `/summary` is the counters; this is whether the
    // programme can PAY — the two are not the same question and only this one is the safety rule.
    try { st.tFloat = await API.get('/admin/treasury/state'); } catch(e){ st.tFloat = null; }
    try { st.tFunding = await API.get('/admin/treasury/funding'); } catch(e){ st.tFunding = { items: [] }; }
    try { st.tHolds = await API.get('/admin/treasury/holds'); } catch(e){ st.tHolds = { items: [] }; }
    renderApp();
  }

  // Money in. `method` is the provider seam: manual today, Stripe when connected — the field is the
  // whole integration point, so the panel offers it rather than hard-coding 'manual'.
  //
  // HAS THE MONEY ARRIVED? A payment recorded as pending (not settled) or on_hold (the provider is
  // holding it) counts toward NOTHING and holds the payouts it would fund — David, 2026-12-01: *"HOLD
  // payouts until a balance clears (safest)."* The default stays 'cleared' because the operator is
  // normally recording money that is already in hand.
  async function submitTreasuryFunding() {
    const biz = prompt('Which business paid?');
    if (!biz) return;
    const amt = prompt('How much did they pay in? (e.g. 250.00)');
    if (!amt) return;
    const method = prompt('Method — manual, stripe, paypal or bank_transfer', 'manual') || 'manual';
    const clearing = prompt('Has it cleared? cleared (money in hand), pending (not settled yet) or on_hold (provider is holding it)', 'cleared') || 'cleared';
    try {
      const r = await API.post('/admin/treasury/funding', { business_name: biz, amount: amt, method, clearing });
      alert(r.counts_toward_balance
        ? 'Recorded and cleared. Programme balance is now ' + (r.available_after ?? '?')
        : 'Recorded as ' + (r.status || clearing) + ' — it counts toward nothing and holds the payouts behind it until it clears. ' + (r.what_clears_it || ''));
      await loadLedger();
    } catch (e) { alert('Could not record that payment: ' + (e.message || e)); }
  }

  // THE ONE DOOR that turns a payment into money, and its mirror when the provider holds it. Both are
  // records of a state that already exists at the provider — neither moves money (payment processing is
  // frozen until David connects a processor).
  async function clearTreasuryFunding(id) {
    try {
      const r = await API.post('/admin/treasury/funding/' + id + '/clear', {});
      alert('Cleared. ' + (r.amount != null ? '$' + Number(r.amount).toFixed(2) + ' now counts toward the balance' : 'The payment now counts toward the balance') + ' — balance is now ' + (r.available_after ?? '?') + '. Any payout it was holding can be paid.');
      await loadLedger();
    } catch (e) { alert('Could not clear that payment: ' + (e.message || e)); }
  }

  async function holdTreasuryFunding(id) {
    const reason = prompt('Why is the provider holding these funds? (shown next to the payment)', 'Provider hold');
    if (reason === null) return;
    try {
      const r = await API.post('/admin/treasury/funding/' + id + '/hold', { reason });
      alert('Put on hold. ' + (r.what_clears_it || '') + ' Payouts this money was backing are held again.');
      await loadLedger();
    } catch (e) { alert('Could not put that payment on hold: ' + (e.message || e)); }
  }

  async function saveTreasuryRule() {
    // The console offers ONLY what the app performs. The API refuses an unimplemented behaviour (a
    // setting the enforcement does not act on must never be saveable), so the prompt never proposes one
    // — and the choices come from the server, so console copy and API vocabulary cannot drift.
    const choices = (Array.isArray(st.tFloat?.on_float_breach_choices) && st.tFloat.on_float_breach_choices.length)
      ? st.tFloat.on_float_breach_choices : ['hold'];
    const notImplemented = st.tFloat?.on_float_breach_not_implemented || [];
    const current = choices.includes(st.tFloat?.on_float_breach) ? st.tFloat.on_float_breach : choices[0];
    const behaviour = prompt('When paying a reward would take the programme below its safety balance:\n' +
      choices.map(c => '  ' + c + (c === 'hold' ? '  — park it and ask the business to top up (default)' : '')).join('\n') +
      (notImplemented.length ? '\nNot available yet (not implemented, and refused by the API if saved): ' + notImplemented.join(', ') : ''),
      current);
    if (!behaviour) return;
    if (!choices.includes(behaviour)) {
      alert(behaviour + ' is not implemented yet, so the programme does not act on it. Nothing was saved — the rule is still: ' + current + '.');
      return;
    }
    // ALL THREE float conditions are the operator's to set — the same three the guard enforces and the
    // businesses' rules page publishes. Cancelling any prompt leaves that condition unchanged.
    const minimum = prompt('Floor condition — the safety balance the programme must never go below (e.g. 100)', String(st.tFloat?.minimum_float ?? 100));
    const coverage = prompt('Coverage condition — the float must cover at least this % of the value of the points members are holding. Best practice: 100 (fully covered).', String(st.tFloat?.float_coverage_pct ?? 100));
    const burn = prompt('Burn condition — how many months of recent redemptions the float must hold. Best practice: 1; raise to 2-3 for seasonal programmes.', String(st.tFloat?.float_burn_months ?? 1));
    const payload = { on_float_breach: behaviour };
    if (minimum !== null) payload.minimum_float = minimum;
    if (coverage !== null) payload.float_coverage_pct = coverage;
    if (burn !== null) payload.float_burn_months = burn;
    try {
      await API.put('/admin/treasury/rule', payload);
      alert('Saved. The guard and the rules your businesses read now apply all three conditions.');
      await loadLedger();
    } catch (e) { alert('Could not save the rule: ' + (e.message || e)); }
  }

  async function resolveTreasuryHold(id, decision) {
    const note = prompt('Optional note for the record');
    try {
      await API.post('/admin/treasury/holds/' + id + '/resolve', { decision, note });
      await loadLedger();
    } catch (e) { alert('Could not resolve that hold: ' + (e.message || e)); }
  }
  async function loadSettings() { try { const data = await API.get('/admin/clearinghouse/config'); st.chConfig = data; renderApp(); } catch(e){ st.chConfig = null; } try { const caps = await API.get('/admin/clearinghouse/caps'); st.chCaps = caps||[]; renderApp(); } catch(e){ st.chCaps = []; } try { const scfg = await API.get('/admin/clearinghouse/supplier-config'); st.supConfig = scfg||[]; renderApp(); } catch(e){ st.supConfig = []; } }
  // The roster behind the check-in loop. `loyalty_members` rows are written by the PUBLIC check-in
  // page (www-app/loyalty-checkin.html -> POST /api/v1/loyalty/checkin), and until 2026-10-19
  // nothing read them back: the admin dashboard answered totals only, so an operator could see
  // "12 members" and never who they were, and every per-member arm (QR, scans, card) was keyed on
  // an id no screen could obtain. GET /loyalty/members?program_id=… is that read; the card is the
  // member's own scannable code.
  async function loadMembers(progId) {
    const id = progId || st.memberProg || (st.list[0] && st.list[0].id);
    if (!id) { st.members = []; st.memberProg = null; renderApp(); return; }
    st.memberProg = id; st.memberBusy = true; st.memberErr = ''; renderApp();
    try {
      const d = await API.get('/loyalty/members?program_id=' + encodeURIComponent(id));
      st.members = Array.isArray(d.members) ? d.members : [];
    } catch (e) { st.members = []; st.memberErr = (e && e.message) || String(e); }
    st.memberBusy = false; renderApp();
  }

  /* The roster table is capped at 500 rows and has no way off the screen. `loyalty_members` is the
     owner's own customer data, so the same read also comes out as a file (2026-11-13): one CSV of
     the whole programme, opened straight from the Members tab. Auth rides the console's own token,
     the route refuses another account's programme with a 404, and the browser does the download. */
  const exportMembers = async () => {
    const id = st.memberProg || (st.list[0] && st.list[0].id);
    if (!id) { alert('Create a loyalty programme first - the export follows one programme.'); return; }
    try {
      const r = await fetch(window.location.origin + '/api/v1/loyalty/members/export?program_id=' + encodeURIComponent(id), { headers: { 'Authorization': 'Bearer ' + API.token } });
      if (!r.ok) { let m = 'Export failed'; try { const d = await r.json(); m = d.error || d.message || m; } catch (_) {} throw new Error(m); }
      const blob = await r.blob();
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url; a.download = 'loyalty-members.csv';
      document.body.appendChild(a); a.click(); a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 4000);
    } catch (e) { alert('Could not export the member list: ' + (e.message || e)); }
  };
  const show = (item) => { st.editItem = item; st.showModal = true; renderApp(); };
  const hide = () => { st.showModal = false; renderApp(); };
  const save = async (data) => {
    try { if(st.editItem && st.editItem.id) await API.put('/loyalty/programs/'+st.editItem.id, data); else await API.post('/loyalty/programs', data); st.showModal = false; loadPrograms(); } catch(e){ alert(e.message); }
  };
  const remove = async (id) => { if(!confirm('Delete?')) return; await API.del('/loyalty/programs/'+id); loadPrograms(); };

  /* ── Tier editor (kanban t_cef93ccb) ────────────────────────────────────────────────────────────
     The Tiers tab used to advertise tier authoring with no tier editor: `+ Add Tier` set
     `st.editItem = {_type:'tier'}` and the only modal in the view was the PROGRAMME form, so the
     button created a loyalty PROGRAMME, not a tier — and no served root ever called the tier write
     API. All three write arms (POST /loyalty/tiers, PUT|DELETE /loyalty/tiers/:id) and the read
     (GET /loyalty/tiers?program_id=) exist, are mounted and are scoped by the CALLER's ownership of
     the programme (t_3bc758b5); this console is their front end. The tab also used to read the
     ladder of `st.list[0]` — the FIRST programme only — so a tenant with two programmes could not
     reach the second one's tiers; the selector below is what fixes that. */
  const tierProg = () => {
    const found = (st.list||[]).find(p => p.id === st.tierProgId);
    return found || (st.list && st.list.length ? st.list[0] : null);
  };
  const refreshTiers = () => { const p = tierProg(); if (p) { loadTiers(p.id); loadStatusLadder(p.id); } else { st.tiers = []; st.tierErr = ''; st.ladder = []; st.ladderDraft = null; renderApp(); } };
  const selectTierProg = (id) => { st.tierProgId = id; st.tiers = []; refreshTiers(); };
  const showTier = (t) => {
    const prog = tierProg();
    if (!prog) { alert('Create a loyalty program first — every reward tier belongs to one.'); return; }
    st.editItem = t ? Object.assign({}, t, {_type:'tier'}) : {_type:'tier', program_id: prog.id};
    st.showModal = true; renderApp();
  };
  const saveTier = async (data) => {
    try {
      if (st.editItem && st.editItem.id) await API.put('/loyalty/tiers/' + st.editItem.id, data);
      else await API.post('/loyalty/tiers', Object.assign({ program_id: st.editItem.program_id }, data));
      st.showModal = false; refreshTiers();
    } catch(e){ alert(e.message); }
  };
  const removeTier = async (id) => {
    if (!confirm('Delete this reward tier? The ladder loses it; members already awarded it keep the reward.')) return;
    try { await API.del('/loyalty/tiers/' + id); refreshTiers(); } catch(e){ alert(e.message); }
  };

  // REDEMPTION GUARDRAILS (cron 2026-11-15). `GET|PUT /api/v1/loyalty/redeem-settings` are the only
  // write path for `accounts.redemption_cap_pct` / `accounts.min_redemption_credits` — the two numbers
  // the redemption path (`loyalty_v2.rs`) actually enforces, and until this card neither had a screen,
  // so every owner was stuck on the column default (10 % / 100 credits) with no way to change the
  // single most valuable guardrail on their own programme. A backend route with no UI is a defect.
  async function loadRedeemSettings() {
    try { st.redeem = await API.get('/loyalty/redeem-settings'); st.redeemErr = ''; }
    catch(e){ st.redeemErr = (e && e.message) || 'Could not load the guardrails'; }
    renderApp();
  }
  const saveRedeemSettings = async () => {
    const capEl = document.getElementById('redeem-cap');
    const minEl = document.getElementById('redeem-min');
    const msg = document.getElementById('redeem-msg');
    const cap = capEl ? parseInt(capEl.value, 10) : NaN;
    const min = minEl ? parseInt(minEl.value, 10) : NaN;
    if (!Number.isFinite(cap) || !Number.isFinite(min)) {
      if (msg) { msg.style.color = '#991b1b'; msg.textContent = 'Both numbers are needed.'; }
      return;
    }
    if (cap < 0 || cap > 100) { if (msg) { msg.style.color = '#991b1b'; msg.textContent = 'The cap must be between 0 and 100 percent.'; } return; }
    if (min < 0) { if (msg) { msg.style.color = '#991b1b'; msg.textContent = 'The minimum cannot be negative.'; } return; }
    try {
      const saved = await API.put('/loyalty/redeem-settings', { redemption_cap_pct: cap, min_redemption_credits: min });
      // The route echoes the row it wrote (RETURNING), so the screen shows what the redemption path
      // will apply rather than what was typed.
      st.redeem = saved || { redemption_cap_pct: cap, min_redemption_credits: min };
      st.redeemErr = '';
      renderApp();
      const m2 = document.getElementById('redeem-msg');
      if (m2) { m2.style.color = '#047857'; m2.textContent = 'Saved — ' + st.redeem.redemption_cap_pct + '% of a bill, minimum ' + st.redeem.min_redemption_credits + ' credits.'; }
    } catch(e) {
      const m2 = document.getElementById('redeem-msg');
      if (m2) { m2.style.color = '#991b1b'; m2.textContent = 'Save failed: ' + ((e && e.message) || 'unknown error'); }
    }
  };

  const tabs = ['Plans','Programs','Members','Tiers','Rewards','Pledges','Referrals','Credits','Dashboard','Ledger','Settings'];
  const setTab = (t) => { st.tab = t.toLowerCase();
    if (t==='Programs') loadRedeemSettings();
    if (t==='Plans') loadLoyaltyPlans();
    if (t==='Members') loadMembers();
    if (t==='Tiers') refreshTiers();
    if (t==='Rewards') { loadRewards(); loadEarned(); }
    if (t==='Pledges') loadPledges();
    if (t==='Referrals') loadReferrals();
    if (t==='Credits') loadCredits();
    if (t==='Dashboard'&&st.list.length>0) loadDashboard(st.list[0].slug||st.list[0].id);
    if (t==='ledger' || t==='Ledger') { loadLedger(); }
    if (t==='site-config' || t==='SiteConfig') { loadSiteConfig(); }
    if (t==='settings' || t==='Settings') { loadSettings(); }
    renderApp();
  };

  const filtered = st.list.filter(p => !st.search || (p.name||'').toLowerCase().includes(st.search.toLowerCase()));
  const activeProg = st.list.length>0 ? st.list[0] : null;

  // The counter check-in link (kanban t_e8faac56). `p.slug` is the tenant's own programme slug,
  // returned by the authenticated /loyalty/programs — the identifier the printed QR encodes
  // (kanban t_25e9f950). The landing page /loyalty-checkin/<slug> is served on the APP host, and
  // this console is served on BOTH app. and admin.incentiveswift.com, so the link is built from the
  // host the console is on, swapping an admin host for the app host.
  const checkinOrigin = () => {
    const h = window.location.hostname;
    return window.location.protocol + '//' + (h.startsWith('admin.') ? 'app.' + h.slice(6) : h);
  };
  const checkinUrl = (p) => checkinOrigin() + '/loyalty-checkin/' + encodeURIComponent(p.slug);
  // The PRINTABLE COUNTER POSTER (cron 2026-11-11). `GET /api/v1/loyalty/programs/:id/qr` answers
  // the check-in URL and the QR as inline SVG — the same renderer the member card uses — so the
  // owner can print the sign a customer scans instead of being told to generate one on another
  // site. The poster is opened in its own window and the customer only ever sees our own host.
  const printPoster = async (p) => {
    try {
      const d = await API.get('/loyalty/programs/' + encodeURIComponent(p.id) + '/qr');
      if (!d || !d.qr_svg) {
        alert('Could not draw the code for this programme. Reload the page and try again.');
        return;
      }
      const esc = (t) => String(t == null ? '' : t).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
      const w = window.open('', '_blank');
      if (!w) {
        alert('Your browser blocked the poster window. Allow pop-ups for this site, then press Poster again.');
        return;
      }
      w.document.write(
        '<!doctype html><html><head><meta charset="utf-8"><title>' + esc(d.name) + ' - check in</title>' +
        '<style>body{font-family:system-ui,Arial,sans-serif;margin:0;padding:40px;text-align:center;color:#111}' +
        'h1{font-size:34px;margin:0 0 6px}p{color:#555;margin:6px 0}.qr{width:320px;height:320px;margin:24px auto}' +
        '.qr svg{width:100%;height:100%}.u{font-size:13px;word-break:break-all;color:#666}' +
        '@media print{@page{margin:18mm}}</style></head><body>' +
        '<h1>' + esc(d.name) + '</h1><p>Scan to join and check in</p>' +
        '<div class="qr">' + d.qr_svg + '</div>' +
        '<p class="u">' + esc(d.checkin_url) + '</p>' +
        (d.is_active === false ? '<p><b>This programme is paused - scanning shows a paused message until you make it active again.</b></p>' : '') +
        '<p style="margin-top:28px;font-size:12px;color:#999">Press Ctrl+P (or Command+P) to print this page.</p>' +
        '</body></html>'
      );
      w.document.close();
      w.focus();
    } catch (e) {
      alert('Could not build the poster: ' + ((e && e.message) || 'the request failed'));
    }
  };
  const copyCheckin = (p) => {
    const u = checkinUrl(p);
    const done = () => alert('Check-in link copied — this is the link your counter QR must encode for ' + (p.name||'this programme') + ':\n\n' + u);
    if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(u).then(done, () => prompt('Copy the check-in link for ' + (p.name||'this programme'), u));
    else prompt('Copy the check-in link for ' + (p.name||'this programme'), u);
  };

    async function loadLoyaltyPlans() { try { const data = await API.get('/loyalty/plans'); st.loyaltyPlans = Array.isArray(data) ? data : []; renderApp(); } catch(e){ st.loyaltyPlans=[]; } }
  
  // ── Plans Tab ──
  const plansTab = html`<div>
    <div class="flex items-center justify-between mb-4"><h2 class="text-xl font-bold">Subscription Plans</h2><span class="text-sm text-gray-500">For directory businesses</span></div>
    <div class="grid grid-cols-1 md:grid-cols-3 gap-4">
      ${(st.loyaltyPlans||[]).map(p => {
        let feats = p.features || [];
        if (typeof feats === 'string') try { feats = JSON.parse(feats); } catch(e){ feats = []; }
        return html`<div class="card" style="border-top:4px solid ${p.slug==='premium'?'#7c3aed':p.slug==='standard'?'#2563eb':'#059669'}">
          <h3 class="font-bold text-lg">${p.name}</h3>
          <div class="text-2xl font-bold my-2">$${p.monthly_price}<span class="text-sm text-gray-400 font-normal">/mo</span></div>
          <div class="badge badge-blue mb-3">${p.monthly_zc_pool} ZC monthly</div>
          <p class="text-sm text-gray-500 mb-3">${p.description||''}</p>
          <ul class="text-xs text-gray-600 space-y-1">${feats.map(f => html`<li>✓ ${f}</li>`)}</ul>
        </div>`;
      })}
      ${(!st.loyaltyPlans||st.loyaltyPlans.length===0) && html`<div class="card col-span-full text-center text-gray-400 py-8">No subscription plans configured.</div>`}
    </div>
  </div>`;

  // ── Programs Tab ──
  const programsTab = html`<div>
    <div class="flex items-center justify-between mb-4"><h2 class="text-xl font-bold">Loyalty Programs</h2><div class="flex gap-2 items-center"><input class="input" style="width:240px" placeholder="Search..." value=${st.search || ''} onInput=${e => { st.search = e.target.value; renderApp(); }} />${st.planGate && st.planGate.loyalty_enabled === false
          ? html`<button class="btn btn-sm btn-outline" data-ops="loyalty-add-blocked" title="Your plan does not include Loyalty — the create route refuses with the same sentence." onClick=${() => go('my-plan')}>Upgrade to add programmes</button>`
          : html`<button class="btn btn-sm btn-green" onClick=${() => { show(null); }}>+ Add Program</button>`}</div></div>
    <div class="text-xs text-gray-500 mb-2">The check-in link is what your counter QR encodes — scanning it opens the customer check-in page and awards points to THIS programme. It works as soon as the programme is active. Linking the programme to a campaign (from the campaign editor) is optional: it adds that campaign's milestones and delivery to the same points.</div>
    <div class="card mb-4" data-redeem-guardrails>
      <div class="font-semibold">Redemption guardrails</div>
      <div class="text-xs text-gray-500 mb-2">How much of a bill a member may pay with points, and the smallest redemption you accept. These are the numbers the redemption screen enforces the moment you save them — 0% pauses paying with points without pausing earning.</div>
      ${st.redeemErr ? html`<div class="text-xs" style="color:#991b1b">Could not load the guardrails: ${st.redeemErr}</div>` : html`<div class="flex gap-3 items-end flex-wrap">
        <label class="text-xs">Cap — % of a bill<input id="redeem-cap" class="input" type="number" min="0" max="100" style="width:120px" value=${st.redeem ? st.redeem.redemption_cap_pct : ''} /></label>
        <label class="text-xs">Minimum credits per redemption<input id="redeem-min" class="input" type="number" min="0" style="width:170px" value=${st.redeem ? st.redeem.min_redemption_credits : ''} /></label>
        <button class="btn btn-sm btn-green" onClick=${saveRedeemSettings}>Save guardrails</button>
        <span id="redeem-msg" class="text-xs"></span>
      </div>`}
    </div>
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Name</th><th>Currency</th><th>Points/Checkin</th><th>Streaks</th><th>Active</th><th>Check-in link</th><th>Actions</th></tr></thead>
        <tbody>${filtered.map(p => html`<tr>
          <td class="font-medium">${p.name}</td>
          <td><span style="color:${p.currency_color||'#000'}">${p.currency_icon||''} ${p.currency_name||'Points'}</span></td>
          <td>${p.points_per_checkin||0}</td>
          <td>${p.streak_enabled ? html`<span class="badge badge-green">${p.streak_bonus||0} bonus / ${p.streak_days||0}d</span>` : html`<span class="badge badge-yellow">Off</span>`}</td>
          <td><span class="badge ${p.is_active ? 'badge-green' : 'badge-red'}">${p.is_active?'Active':'Inactive'}</span></td>
          <td>${p.slug ? html`<a class="text-blue-600 underline" style="word-break:break-all" href=${checkinUrl(p)} target="_blank" rel="noopener">${checkinUrl(p)}</a> <button class="btn btn-sm btn-outline" onClick=${() => copyCheckin(p)}>Copy</button><button class="btn btn-sm btn-outline" title="A printable sign with the check-in QR - put it on the counter so customers can scan it." onClick=${() => printPoster(p)}>Poster</button><div class="text-xs mt-1">${p.is_active === false ? html`<span class="badge badge-yellow" title="A paused programme refuses check-ins, so this link shows the customer a paused message until the programme is active again.">Paused — scanning refuses</span>` : html`<span class="badge badge-green" title="Scanning this link opens the customer check-in page and awards this programme's points.">Live — scanning checks in</span>`}${p.campaign_slug ? html` <span class="badge badge-blue" title="This programme is linked to a campaign — its check-ins also fire that campaign's milestones and delivery.">Linked to ${p.campaign_slug}</span>` : html` <span class="badge badge-blue" title="No campaign is linked to this programme. The check-in link still works; linking a campaign (from the campaign editor) adds its milestones and delivery to the same points.">Standalone</span>`}</div>` : html`<span class="text-gray-400" title="This programme has no slug, so it has no check-in link.">—</span>`}</td>
          <td><button class="btn btn-sm btn-outline" onClick=${() => { show(p); }}>Edit</button><button class="btn btn-sm btn-red" onClick=${() => remove(p.id)}>Delete</button></td>
        </tr>`)}
        ${filtered.length === 0 && html`<tr><td colspan="7" class="text-center text-gray-400 py-8">No loyalty programs yet. Create one to start.</td></tr>`}
      </tbody></table>
    </div>
  </div>`;

  // ── Tiers Tab ──
  const tiersTab = html`<div>
    <div class="flex items-center justify-between mb-4"><h2 class="text-xl font-bold">Reward Tiers</h2>
      <div class="flex gap-2 items-center">
        ${(st.list && st.list.length > 0) ? html`<select id="tier-prog-select" class="input" style="width:240px" value=${tierProg() ? tierProg().id : ''} onChange=${e => selectTierProg(e.target.value)}>${st.list.map(p => html`<option value=${p.id}>${p.name}</option>`)}</select>` : ''}
        <button id="tier-add-btn" class="btn btn-sm btn-green" onClick=${() => showTier(null)}>+ Add Tier</button>
      </div>
    </div>
    ${tierProg() ? html`<div class="text-xs text-gray-500 mb-2">Tiers of <b>${tierProg().name}</b>. <b>Points required</b> is the balance a member must hold to reach the tier; <b>reward tag</b> is what the member is tagged with when the reward is approved.</div>` : html`<div class="text-xs text-gray-500 mb-2">Create a loyalty program first — every reward tier belongs to one.</div>`}
    <div class="card mb-6" data-status-ladder>
      <div class="flex items-center justify-between mb-2">
        <div>
          <h3 class="text-lg font-semibold">Status ladder</h3>
          <p class="text-xs text-gray-500 max-w-3xl">The rungs a member climbs as they earn. Give each rung a name, the points it starts at, a colour and the points multiplier a member on that rung earns. This is what the public check-in page shows. With Tiers switched off in the programme editor the ladder is still listed, but it pays no multiplier.</p>
        </div>
        <div class="flex gap-2">
          <button class="btn btn-sm btn-outline" id="status-ladder-add" onClick=${() => addLadderRow()}>+ Add rung</button>
          <button class="btn btn-sm btn-green" id="status-ladder-save" onClick=${() => saveStatusLadder()}>Save ladder</button>
        </div>
      </div>
      ${st.ladderErr ? html`<div class="text-sm mb-2" style="border-left:4px solid #dc2626;padding:8px 12px;color:#991b1b" data-ladder-err>Could not load or save the status ladder: ${st.ladderErr}</div>` : null}
      ${st.ladderMsg ? html`<div class="text-sm mb-2" style="border-left:4px solid #16a34a;padding:8px 12px;color:#166534" data-ladder-msg>${st.ladderMsg}</div>` : null}
      ${ladderRows().length === 0 ? html`<div class="text-center text-gray-400 py-6" data-ladder-empty>No rungs yet - a programme with an empty ladder keeps every member on the base rate. Press "+ Add rung".</div>` : html`<table class="table"><thead><tr><th style="width:32%">Rung name</th><th style="width:18%">Starts at (points)</th><th style="width:18%">Colour</th><th style="width:18%">Points multiplier</th><th></th></tr></thead>
        <tbody>${ladderRows().map((r, i) => html`<tr data-ladder-row>
          <td><input class="input" data-ladder-name value=${r.name || ''} onInput=${e => setLadderField(i, 'name', e.target.value)} placeholder="Gold" /></td>
          <td><input class="input" type="number" min="0" step="10" data-ladder-points value=${r.min_points == null ? 0 : r.min_points} onInput=${e => setLadderField(i, 'min_points', e.target.value)} /></td>
          <td><input class="input" data-ladder-color value=${r.color || '#94a3b8'} onInput=${e => setLadderField(i, 'color', e.target.value)} placeholder="#d4af37" /></td>
          <td><input class="input" type="number" min="1" max="10" step="0.1" data-ladder-mult value=${r.multiplier == null ? 1 : r.multiplier} onInput=${e => setLadderField(i, 'multiplier', e.target.value)} /></td>
          <td class="text-right"><button class="btn btn-sm btn-red" data-ladder-remove onClick=${() => removeLadderRow(i)}>Remove</button></td>
        </tr>`)}</tbody></table>`}
    </div>
    <div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-4">
      ${st.tiers.map(t => html`<div class="card" data-tier-id=${t.id} style="border-left:4px solid ${t.color||'#cbd5e1'}">
        <h3 class="font-bold text-lg" data-tier-name>${t.name}</h3>
        <p class="text-sm text-gray-500"><span data-tier-points>${plural(t.points_required||0,'point','points')}</span> required</p>
        <p class="text-xs text-gray-400">${t.requires_approval?'Requires approval':'Auto-approved'} · order ${t.sort_order||0}</p>
        <div class="mt-2"><span class="badge badge-blue" data-tier-tag>${t.reward_tag||''}</span></div>
        <div class="mt-3 flex gap-2"><button class="btn btn-sm btn-outline" data-tier-edit onClick=${() => showTier(t)}>Edit</button><button class="btn btn-sm btn-red" data-tier-del onClick=${() => removeTier(t.id)}>Delete</button></div>
      </div>`)}
      ${st.tiers.length===0 && html`<div class="card col-span-full text-center text-gray-400 py-8">${st.tierErr ? html`Could not load this program's tiers: ${st.tierErr}` : html`No reward tiers configured for this program. Add one with "+ Add Tier".`}</div>`}
    </div>
  </div>`;

  // ── Rewards Tab ──
  // TWO different things, kept apart on purpose. `st.earned` is a real redemption: a member spent
  // points, the row carries a status, and a tier that `requires_approval` waits here for the
  // operator to approve or deny. `st.rewards` is the TIER CATALOGUE — what a member can redeem for.
  // The tab used to render the catalogue under the heading "Rewards Earned", so every row read
  // `pending`, the member read `?` and the date read "Invalid Date", and a real redemption could be
  // neither approved nor denied from this panel although both routes existed (kanban t_ae0f4ef2).
  const moderateReward = async (id, action) => {
    const verb = action === 'approve' ? 'Approve' : 'Deny';
    if (!confirm(verb + ' this redemption?')) return;
    try { await API.post('/loyalty/rewards/' + id + '/' + action, {}); await loadEarned(); loadRewards(); }
    catch (e) { alert('Could not ' + verb.toLowerCase() + ' it: ' + ((e && e.message) || e)); }
  };
  const rewardsTab = html`<div>
    <div class="flex items-center justify-between mb-3">
      <div><h2 class="text-xl font-bold">Rewards Earned</h2>
        <p class="text-sm text-gray-500">Points a member has spent. A reward whose tier needs approval waits here until you approve or deny it.</p></div>
      <span class="text-sm text-gray-500">${st.earned.length} total${st.earnedPending ? ' · ' + st.earnedPending + ' waiting for you' : ''}</span>
    </div>
    ${st.earnedErr ? html`<div class="card mb-4 text-sm" style="border-left:4px solid #dc2626;padding:10px 14px;color:#991b1b">Could not load redemptions: ${st.earnedErr}</div>` : null}
    <div class="card p-0 overflow-hidden mb-6">
      <table class="table"><thead><tr><th>Member</th><th>Reward</th><th>Program</th><th>Points</th><th>Status</th><th>Earned</th><th>Actions</th></tr></thead>
        <tbody>${st.earned.map(r => html`<tr>
          <td>${r.member_name || r.member_email || 'Member'}</td>
          <td>${r.tier_name || '?'}</td>
          <td class="text-sm text-gray-500">${r.program_name || '—'}</td>
          <td>${r.points == null ? '—' : r.points}</td>
          <td><span class="badge ${r.status==='approved'?'badge-green':r.status==='pending'?'badge-yellow':'badge-red'}">${r.status||'pending'}</span></td>
          <td>${r.earned_at ? new Date(r.earned_at).toLocaleDateString() : '—'}</td>
          <td class="text-right">${r.status==='pending' ? html`<button class="text-green-600 text-sm mr-2" onClick=${() => moderateReward(r.id,'approve')}>Approve</button><button class="text-red-600 text-sm" onClick=${() => moderateReward(r.id,'deny')}>Deny</button>` : null}</td>
        </tr>`)}
        ${st.earned.length===0 && html`<tr><td colspan="7" class="text-center text-gray-400 py-8">No redemptions yet. A member appears here when they spend points on a reward that needs your approval.</td></tr>`}
      </tbody></table>
    </div>
    <div class="flex items-center justify-between mb-3">
      <h3 class="text-lg font-semibold">Reward tiers</h3>
      <span class="text-sm text-gray-500">What a member can redeem for</span>
    </div>
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Reward</th><th>Program</th><th>Points</th><th>Approval</th></tr></thead>
        <tbody>${st.rewards.map(t => html`<tr>
          <td>${t.name || '?'}</td>
          <td class="text-sm text-gray-500">${t.program_name || '—'}</td>
          <td>${t.cost == null ? '—' : t.cost}</td>
          <td>${t.requires_approval ? html`<span class="badge badge-yellow">Needs approval</span>` : html`<span class="badge badge-green">Auto</span>`}</td>
        </tr>`)}
        ${st.rewards.length===0 && html`<tr><td colspan="4" class="text-center ${S.loadError ? 'text-red-500' : 'text-gray-400'} py-8">${S.loadError ? 'Not loaded - the request failed, so this is not a count of your records. The reason is at the top of the screen.' : 'No reward tiers yet.'}</td></tr>`}
      </tbody></table>
    </div>
  </div>`;

  // ── Pledges Tab ──
  const pledgesTab = html`<div>
    <div class="flex items-center justify-between mb-4"><h2 class="text-xl font-bold">Business Pledges</h2><span class="text-sm text-gray-500">${st.pledges.length} pending</span></div>
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Business</th><th>Offer</th><th>Value</th><th>Status</th><th>Actions</th></tr></thead>
        <tbody>${st.pledges.map(p => html`<tr>
          <td class="font-medium">${p.business_name||'?'}</td>
          <td>${p.offer_type||'offer'}</td>
          <td>${p.offer_value||''}</td>
          <td><span class="badge ${p.status==='approved'?'badge-green':p.status==='pending'?'badge-yellow':'badge-red'}">${p.status||'pending'}</span></td>
          <td>${p.status==='pending'?html`<button class="btn btn-sm btn-green" onClick=${async () => { await API.post('/admin/pledges/'+p.id+'/review',{status:'approved'}); loadPledges(); }}>Approve</button>`:''}</td>
        </tr>`)}
        ${st.pledges.length===0 && html`<tr><td colspan="5" class="text-center text-gray-400 py-8">No pending pledges.</td></tr>`}
      </tbody></table>
    </div>
  </div>`;

  // kanban t_fb61a467 - the share-link hint below names an angle bracket in PROSE, and htm does
  // not decode entities in STATIC template text (the same class as the My Plan note), so the
  // entity form reached the operator as literal words. An angle bracket the prose genuinely
  // needs is written as an expression child - htm never parses that as markup, and preact
  // renders string children as text nodes.
  // ── Referrals Tab ──
  const referralsTab = html`<div>
    <div class="flex items-center justify-between mb-4"><h2 class="text-xl font-bold">Referrals</h2><div><span class="text-sm text-gray-500 mr-4">Your account code: <b>${st.referralCode||'None'}</b></span><span class="badge badge-blue">${st.referralCount||0} campaign referrals</span></div></div>
    <p class="text-sm text-gray-500 mb-3">Participants of your campaigns share a personal link (<code>/c/${'<campaign>'}?ref=${'<code>'}</code>, shown on the play page); a click counts and a friend who plays through it credits the sharer.</p>
    ${st.refLoading ? html`<div class="card text-center py-8 text-gray-400">Loading...</div>` : html`
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Campaign</th><th>Code</th><th>Source</th><th>Converted</th><th>Clicks</th><th>Points</th><th>Date</th></tr></thead>
        <tbody>${st.referrals.map(r => html`<tr>
          <td>${r.campaign_name||'—'}</td>
          <td class="font-mono">${r.referral_code||'?'}</td>
          <td>${r.source||'direct'}</td>
          <td>${r.converted ? html`<span class="badge badge-green">Yes</span>`: html`<span class="badge badge-yellow">No</span>`}</td>
          <td>${r.click_count||0}</td>
          <td>${r.points_earned||0}</td>
          <td>${new Date(r.created_at).toLocaleDateString()}</td>
        </tr>`)}
        ${st.referrals.length===0 && html`<tr><td colspan="7" class="text-center ${S.loadError ? 'text-red-500' : 'text-gray-400'} py-8">${S.loadError ? 'Not loaded - the request failed, so this is not a count of your records. The reason is at the top of the screen.' : 'No referrals yet.'}</td></tr>`}
      </tbody></table>
    </div>`}
  </div>`;

  // ── Credits Tab ──
  const creditsTab = html`<div>
    <h2 class="text-xl font-bold mb-4">ZaarCash Credits</h2>
    <div class="grid grid-cols-2 md:grid-cols-4 gap-4 mb-4">
      <div class="stat-card"><div class="stat-value">${st.credits.balance?.balance||0}</div><div class="stat-label">Balance</div></div>
      <div class="stat-card"><div class="stat-value">${st.credits.balance?.credits_monthly||0}</div><div class="stat-label">Monthly</div></div>
      <div class="stat-card"><div class="stat-value">${st.credits.balance?.lifetime_used||0}</div><div class="stat-label">Lifetime Used</div></div>
      <div class="stat-card"><div class="stat-value">${st.credits.balance?.plan_name||'\u2014'}</div><div class="stat-label">Plan</div></div>
    </div>
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Type</th><th>Amount</th><th>Description</th><th>Date</th></tr></thead>
        <tbody>${(st.credits.history||[]).slice(0,50).map(t => html`<tr>
          <td><span class="badge ${t.amount>0?'badge-green':'badge-red'}">${t.transaction_type||t.action||'?'}</span></td>
          <td class="${t.amount>0?'text-green-600':'text-red-600'} font-medium">${t.amount>0?'+':''}${t.amount||0}</td>
          <td>${t.description||''}</td>
          <td>${new Date(t.created_at).toLocaleDateString()}</td>
        </tr>`)}
        ${(st.credits.history||[]).length===0 && html`<tr><td colspan="4" class="text-center text-gray-400 py-8">No transaction history.</td></tr>`}
      </tbody></table>
    </div>
  </div>`;

  // ── Dashboard Tab ──
  const dashboardTab = html`<div>
    <h2 class="text-xl font-bold mb-4">Loyalty Dashboard</h2>
    <div class="grid grid-cols-2 md:grid-cols-4 gap-4 mb-4">
      <div class="stat-card"><div class="stat-value">${st.dashboard?.enrolled_businesses??0}</div><div class="stat-label">Businesses</div></div>
      <div class="stat-card"><div class="stat-value">${st.dashboard?.total_suppliers||st.dashboard?.enrolled_suppliers||0}</div><div class="stat-label">Suppliers</div></div>
      <div class="stat-card"><div class="stat-value">${st.dashboard?.scans_this_month??0}</div><div class="stat-label">Scans this month</div></div>
    </div>
    <div class="grid grid-cols-2 md:grid-cols-4 gap-4 mb-4">
      <div class="stat-card"><div class="stat-value">${st.dashboard?.online?.visits??0}</div><div class="stat-label">Online visits</div></div>
      <div class="stat-card"><div class="stat-value">${st.dashboard?.online?.shares??0}</div><div class="stat-label">Social shares</div></div>
      <div class="stat-card"><div class="stat-value">${st.dashboard?.online?.referral_clicks??0}</div><div class="stat-label">Referral clicks</div></div>
      <div class="stat-card"><div class="stat-value">${st.dashboard?.online?.referral_signups??0}</div><div class="stat-label">Referrals signed up</div></div>
    </div>
    <div class="card p-0 overflow-hidden mb-4"><h3 class="font-bold p-4 pb-0">Top online referrers</h3>
      ${(st.dashboard?.online?.top_referrers||[]).length===0
        ? html`<div class="text-sm text-gray-400 p-4">No online activity yet. When members open the check-in link, share it or bring someone in through their referral code, their numbers appear here.</div>`
        : html`<table class="table"><thead><tr><th>Member</th><th>Code</th><th>Visits</th><th>Shares</th><th>Referral clicks</th><th>Referrals</th><th>Points</th></tr></thead>
          <tbody>${(st.dashboard.online.top_referrers||[]).map(r => html`<tr>
            <td>${r.member_name||'\u2014'}</td><td class="text-xs text-gray-500">${r.referral_code||'\u2014'}</td>
            <td>${r.visits||0}</td><td>${r.shares||0}</td><td>${r.referral_clicks||0}</td><td>${r.referrals||0}</td><td>${r.online_points||0}</td>
          </tr>`)}</tbody></table>`}
    </div>
    ${st.dashboard?.recent_scans ? html`<div class="card p-0 overflow-hidden"><h3 class="font-bold p-4 pb-0">Recent Scans</h3>
      <table class="table"><thead><tr><th>Member</th><th>Business</th><th>Points</th><th>Time</th></tr></thead>
        <tbody>${(st.dashboard.recent_scans||[]).map(s => html`<tr>
          <td>${s.member_name||'\u2014'}</td><td>${s.business_name||'\u2014'}</td>
          <td>${s.points_awarded||0}</td><td>${s.scanned_at?new Date(s.scanned_at).toLocaleString():'\u2014'}</td>
        </tr>`)}</tbody></table></div>` : html`<div class="card text-center py-8 text-gray-400">Select a program above to load dashboard data.</div>`}
  </div>`;

  // ── Program Edit Modal ──
  const editModal = st.showModal ? html`<div class="modal" onClick=${e => e.target === e.currentTarget && (hide())}>
    <div class="modal-content" style="max-width:560px"><h3 class="text-lg font-bold mb-4">${st.editItem&&st.editItem.id ? 'Edit' : 'Add'} ${st.editItem&&st.editItem._type==='tier' ? 'Reward Tier' : 'Loyalty Program'}</h3>
      ${st.editItem && st.editItem.slug ? html`<div class="text-xs text-gray-500 mb-3">Counter check-in link: <a class="text-blue-600 underline" style="word-break:break-all" href=${checkinUrl(st.editItem)} target="_blank" rel="noopener">${checkinUrl(st.editItem)}</a> <button class="btn btn-sm btn-outline" onClick=${() => copyCheckin(st.editItem)}>Copy</button><button class="btn btn-sm btn-outline" onClick=${() => printPoster(st.editItem)}>Poster</button></div>` : ''}
      ${st.editItem && st.editItem._type === 'tier' ? (() => {
        const t0 = st.editItem || {};
        const prog = (st.list||[]).find(p => p.id === (st.editItem && st.editItem.program_id)) || tierProg();
        let name = t0.name || '';
        let pts = (t0.points_required != null) ? t0.points_required : 0;
        let tag = t0.reward_tag || '';
        let appr = t0.requires_approval === true;
        let sort = (t0.sort_order != null) ? t0.sort_order : 0;
        let boost = t0.marketing_boost ? JSON.stringify(t0.marketing_boost) : '';
        return html`<div class="space-y-3">
          <div class="text-xs text-gray-500">Program: <b>${prog ? prog.name : '—'}</b></div>
          <div><label class="text-sm font-medium block mb-1">Tier Name</label><input id="tier-field-name" class="input" placeholder="Gold Status" value=${name} onInput=${e => name=e.target.value} /></div>
          <div class="grid grid-cols-3 gap-2">
            <div><label class="text-sm font-medium block mb-1">Points Required</label><input id="tier-field-points" class="input" type="number" min="0" value=${pts} onInput=${e => pts=parseInt(e.target.value)||0} /></div>
            <div><label class="text-sm font-medium block mb-1">Sort Order</label><input id="tier-field-sort" class="input" type="number" value=${sort} onInput=${e => sort=parseInt(e.target.value)||0} /></div>
            <div class="flex items-end"><label class="flex items-center gap-1 text-sm"><input id="tier-field-approval" type="checkbox" checked=${appr} onChange=${e=>appr=e.target.checked} /> Requires approval</label></div>
          </div>
          <div><label class="text-sm font-medium block mb-1">Reward Tag</label><input id="tier-field-tag" class="input" placeholder="gold_badge" value=${tag} onInput=${e => tag=e.target.value} /></div>
          <div><label class="text-sm font-medium block mb-1">Marketing Boost override <span class="text-gray-400">(optional JSON)</span></label><textarea id="tier-field-boost" class="input" rows="3" style="font-family:ui-monospace,monospace" placeholder='{"destinations":[]}' onInput=${e => boost=e.target.value}>${boost}</textarea></div>
          <div class="flex gap-2 justify-end mt-4">
            <button class="btn btn-outline" onClick=${() => { hide(); }}>Cancel</button>
            <button id="tier-field-save" class="btn" onClick=${() => {
              if (!name.trim()) { alert('A reward tier needs a name.'); return; }
              if (!tag.trim()) { alert('A reward tier needs a reward tag — that is what the member is tagged with when the reward is approved.'); return; }
              let mb = null;
              if (boost && boost.trim()) { try { mb = JSON.parse(boost); } catch (e) { alert('Marketing Boost override is not valid JSON — fix it before saving: ' + e.message); return; } }
              const payload = { name: name.trim(), points_required: pts, reward_tag: tag.trim(), requires_approval: appr, sort_order: sort };
              if (mb !== null) payload.marketing_boost = mb;
              saveTier(payload);
            }}>${t0.id ? 'Save' : 'Create'}</button>
          </div>
        </div>`;
      })() : (() => { 
        let p = st.editItem||{};
        let name = p.name||''; let currency = p.currency_name||''; let icon = p.currency_icon||''; 
        let color = p.currency_color||'#10B981'; let cpi = p.points_per_checkin||10; let mx = p.max_checkins_per_day||5;
        let sb = p.streak_bonus||25; let sd=p.streak_days||7; let rb=p.referral_bonus||50; let bb=p.birthday_bonus||100;
        // The three earning rules the app awards at runtime; `??` keeps a deliberate 0.
        let ppv = p.points_per_visit??5; let ssp = p.social_share_points??0; let ped = p.points_expire_days??365;
        let se=p.streak_enabled!==false; let te=p.tiers_enabled!==false; let me=p.milestones_enabled!==false;
        let active=p.is_active!==false;
        return html`<div class="space-y-3">
          <div><label class="text-sm font-medium block mb-1">Program Name</label><input class="input" value=${name} onInput=${e => name=e.target.value} /></div>
          <div class="grid grid-cols-3 gap-2">
            <div><label class="text-sm font-medium block mb-1">Currency Name</label><input class="input" placeholder="ZaarCash" value=${currency} onInput=${e => currency=e.target.value} /></div>
            <div><label class="text-sm font-medium block mb-1">Icon</label><input class="input" placeholder="ZC" value=${icon} onInput=${e => icon=e.target.value} /></div>
            <div><label class="text-sm font-medium block mb-1">Color</label><input class="input" type="color" value=${color} onInput=${e => color=e.target.value} style="height:38px" /></div>
          </div>
          <div class="grid grid-cols-2 gap-2">
            <div><label class="text-sm font-medium block mb-1">Points/Checkin</label><input class="input" type="number" value=${cpi} onInput=${e => cpi=parseInt(e.target.value)||0} /></div>
            <div><label class="text-sm font-medium block mb-1">Max Checkins/Day</label><input class="input" type="number" value=${mx} onInput=${e => mx=parseInt(e.target.value)||0} /></div>
          </div>
          <div class="grid grid-cols-4 gap-2">
            <div><label class="text-sm font-medium block mb-1">Streak Bonus</label><input class="input" type="number" value=${sb} onInput=${e => sb=parseInt(e.target.value)||0} /></div>
            <div><label class="text-sm font-medium block mb-1">Streak Days</label><input class="input" type="number" value=${sd} onInput=${e => sd=parseInt(e.target.value)||0} /></div>
            <div><label class="text-sm font-medium block mb-1">Referral Bonus</label><input class="input" type="number" value=${rb} onInput=${e => rb=parseInt(e.target.value)||0} /></div>
            <div><label class="text-sm font-medium block mb-1">Birthday Bonus</label><input class="input" type="number" value=${bb} onInput=${e => bb=parseInt(e.target.value)||0} /></div>
          </div>
          <div class="grid grid-cols-3 gap-2">
            <div><label class="text-sm font-medium block mb-1">Points/Visit</label><input class="input" type="number" value=${ppv} onInput=${e => ppv=parseInt(e.target.value)||0} /></div>
            <div><label class="text-sm font-medium block mb-1">Points/Social Share</label><input class="input" type="number" value=${ssp} onInput=${e => ssp=parseInt(e.target.value)||0} /></div>
            <div><label class="text-sm font-medium block mb-1">Points Expire (Days)</label><input class="input" type="number" value=${ped} onInput=${e => ped=parseInt(e.target.value)||0} /></div>
          </div>
          <div class="grid grid-cols-4 gap-2">
            <label class="flex items-center gap-1 text-sm"><input type="checkbox" checked=${se} onChange=${e=>se=e.target.checked} />Streaks</label>
            <label class="flex items-center gap-1 text-sm"><input type="checkbox" checked=${te} onChange=${e=>te=e.target.checked} />Tiers</label>
            <label class="flex items-center gap-1 text-sm"><input type="checkbox" checked=${me} onChange=${e=>me=e.target.checked} />Milestones</label>
            <label class="flex items-center gap-1 text-sm"><input type="checkbox" checked=${active} onChange=${e=>active=e.target.checked} />Active</label>
          </div>
          <div class="flex gap-2 justify-end mt-4">
            <button class="btn btn-outline" onClick=${() => { hide(); }}>Cancel</button>
            <button class="btn" onClick=${() => save({name,currency_name:currency,currency_icon:icon,currency_color:color,points_per_checkin:cpi,max_checkins_per_day:mx,streak_bonus:sb,streak_days:sd,referral_bonus:rb,birthday_bonus:bb,streak_enabled:se,tiers_enabled:te,milestones_enabled:me,points_per_visit:ppv,social_share_points:ssp,points_expire_days:ped,is_active:active})}>${p.id ? 'Save' : 'Create'}</button>
          </div>
        </div>`;
      })()}
    </div>
  </div>` : '';

  // Tab content (single ternary defined after every *Tab template below)
  const siteConfigTab = html`<div class="space-y-6">
  <div class="flex items-center justify-between">
    <h2 class="text-xl font-bold">Site Configuration</h2>
  </div>
  <p class="text-xs text-gray-500">SEO, tracking, legal pages, and homepage. Changes are saved here and materialized on the host within 5 minutes.</p>
  <div id="scform"></div>
</div>`;

function loadSiteConfig() {
  const el = document.getElementById('scform');
  if (!el) return;
  el.innerHTML = '<p class="text-gray-500 text-sm">Loading...</p>';
  API.get('/admin/site').then(d => {
    if (!d) { el.innerHTML='<p class="text-red-500">Not available.</p>'; return; }
    const hp = d.homepage || {};
    const f = (n, v, t) => t==='textarea'
      ? `<div class="mb-3"><label class="block text-xs font-medium text-gray-600 mb-1">${v}</label><textarea name="${n}" rows="3" class="w-full border rounded px-3 py-2 text-sm"></textarea></div>`
      : `<div class="mb-3"><label class="block text-xs font-medium text-gray-600 mb-1">${v}</label><input name="${n}" class="w-full border rounded px-3 py-2 text-sm"></div>`;
    const g = id => { const e = document.querySelector('[name="'+id+'"]'); return e ? e.value : ''; };
    let h = '';
    h += '<div class="border rounded-lg p-4 mb-4"><h3 class="font-semibold mb-3">🔍 SEO & Meta</h3>';
    h += f('title','Page Title')+f('description','Meta Description','textarea')+f('keywords','Keywords','textarea');
    h += f('canonical_url','Canonical URL')+f('og_title','OG Title')+f('og_description','OG Description','textarea');
    h += f('og_image_url','OG Image URL')+f('favicon_url','Favicon URL');
    h += '</div>';
    h += '<div class="border rounded-lg p-4 mb-4"><h3 class="font-semibold mb-3">📊 Analytics & Tracking</h3>';
    h += f('ga_id','Google Analytics ID')+f('gtm_id','Google Tag Manager ID');
    h += f('head_scripts','Head Scripts','textarea')+f('body_scripts','Body Scripts','textarea');
    h += '</div>';
    h += '<div class="border rounded-lg p-4 mb-4"><h3 class="font-semibold mb-3">🏠 Homepage</h3>';
    h += f('homepage_logo_text','Logo Text')+f('homepage_headline','Headline','textarea');
    h += f('homepage_subheadline','Subheadline','textarea')+f('homepage_button_text','CTA Button');
    h += f('homepage_secondary_button_text','Secondary Button');
    h += '</div>';
    h += '<div class="border rounded-lg p-4 mb-4"><h3 class="font-semibold mb-3">⚖️ Legal Pages</h3>';
    h += '<p class="text-xs text-gray-400 mb-2">Rendered at /terms.html, /privacy.html, /refunds.html</p>';
    h += f('legal_tos','Terms of Service','textarea')+f('legal_privacy','Privacy Policy','textarea');
    h += f('legal_refunds','Refund & Cancellation Policy','textarea');
    h += '</div>';
    h += '<div class="border rounded-lg p-4 mb-4"><h3 class="font-semibold mb-3">📋 Structured Data</h3>';
    h += f('schema_json','Schema.org JSON','textarea');
    h += '</div>';
    h += '<button class="btn btn-primary" id="scsave">Save Site Configuration</button> <span id="scstatus" class="text-sm ml-2"></span>';
    el.innerHTML = h;
    // Populate
    const sv = (nm,v) => { const e = document.querySelector('[name="'+nm+'"]'); if(e)e.value=v||''; };
    sv('title',d.title);sv('description',d.description);sv('keywords',d.keywords);
    sv('canonical_url',d.canonical_url);sv('og_title',d.og_title);sv('og_description',d.og_description);
    sv('og_image_url',d.og_image_url);sv('favicon_url',d.favicon_url);
    sv('ga_id',d.ga_id);sv('gtm_id',d.gtm_id);sv('head_scripts',d.head_scripts);sv('body_scripts',d.body_scripts);
    sv('homepage_logo_text',hp.logo_text);sv('homepage_headline',hp.headline);
    sv('homepage_subheadline',hp.subheadline);sv('homepage_button_text',hp.button_text);
    sv('homepage_secondary_button_text',hp.secondary_button_text);
    sv('legal_tos',d.legal_tos);sv('legal_privacy',d.legal_privacy);sv('legal_refunds',d.legal_refunds);
    sv('schema_json',d.schema_json);
    document.getElementById('scsave').onclick = async () => {
      const body = {};
      body.title=g('title');body.description=g('description');body.keywords=g('keywords');
      body.canonical_url=g('canonical_url');body.og_title=g('og_title');body.og_description=g('og_description');
      body.og_image_url=g('og_image_url');body.favicon_url=g('favicon_url');
      body.ga_id=g('ga_id');body.gtm_id=g('gtm_id');body.head_scripts=g('head_scripts');body.body_scripts=g('body_scripts');
      body.homepage={logo_text:g('homepage_logo_text'),headline:g('homepage_headline'),subheadline:g('homepage_subheadline'),button_text:g('homepage_button_text'),secondary_button_text:g('homepage_secondary_button_text')};
      body.legal_tos=g('legal_tos');body.legal_privacy=g('legal_privacy');body.legal_refunds=g('legal_refunds');
      body.schema_json=g('schema_json');
      const st = document.getElementById('scstatus');st.textContent='Saving...';st.className='text-sm ml-2 text-blue-600';
      const r = await API.put('/admin/site',body);
      if(r){st.textContent='Saved! Pages materialize on the host within 5 minutes.';st.className='text-sm ml-2 text-green-600'}
      else{st.textContent='Error saving.';st.className='text-sm ml-2 text-red-600'}
    };
  }).catch(() => el.innerHTML='<p class="text-red-500">Not available.</p>');
}

const settingsTab = html`<div>
    <h2 class="text-xl font-bold mb-4">Clearinghouse Settings</h2>

    <h3 class="text-lg font-bold mb-3">Point Economics</h3>
    <div class="grid grid-cols-2 md:grid-cols-4 gap-4 mb-6">
      <div class="stat-card"><div class="stat-value">$${(st.chConfig?.issuance_rate||0.01).toFixed(3)}</div><div class="stat-label">Issue Rate / Point</div></div>
      <div class="stat-card"><div class="stat-value">$${(st.chConfig?.redemption_rate||0.008).toFixed(3)}</div><div class="stat-label">Redeem Rate / Point</div></div>
      <div class="stat-card"><div class="stat-value">${(st.chConfig?.platform_spread_percent||20).toFixed(1)}%</div><div class="stat-label">Platform Spread</div></div>
      <div class="stat-card"><div class="stat-value">$${(st.chConfig?.minimum_float||100).toFixed(2)}</div><div class="stat-label">Min Treasury Float (floor)</div></div>
      <div class="stat-card"><div class="stat-value">${Number(st.chConfig?.float_coverage_pct ?? 100)}%</div><div class="stat-label">Float Coverage</div></div>
      <div class="stat-card"><div class="stat-value">${Number(st.chConfig?.float_burn_months ?? 1)} mo</div><div class="stat-label">Float Burn</div></div>
    </div>

    <h3 class="text-lg font-bold mb-3">Category Redemption Caps</h3>
    <div class="card p-0 overflow-hidden mb-6">
      <table class="table"><thead><tr><th>Category</th><th>Max Redeem %</th><th>Notes</th></tr></thead>
        <tbody>${(st.chCaps||[]).map(c => html`<tr>
          <td class="font-medium">${c.category_name}</td>
          <td><span class="badge ${c.max_redeem_percent>=100?'badge-green':c.max_redeem_percent>=50?'badge-blue':'badge-yellow'}">${c.max_redeem_percent}%</span></td>
          <td class="text-xs text-gray-500">${c.description||''}</td>
        </tr>`)}</tbody></table>
    </div>

    <h3 class="text-lg font-bold mb-3">B2B Supplier Milestone Points</h3>
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Program</th><th>Contract Sign</th><th>Review</th><th>Referral</th><th>Onboarding</th><th>Community</th><th>Monthly Cap</th><th>Active</th><th></th></tr></thead>
        <tbody>${(st.supConfig||[]).map(s => html`<tr>
          <td class="font-medium">${s.program_id||'Global'}</td>
          <td>${s.contract_sign_points} ZC</td>
          <td>${s.verified_review_points} ZC</td>
          <td>${s.supplier_referral_points} ZC</td>
          <td>${s.onboarding_points} ZC</td>
          <td>${s.community_contribution_points} ZC</td>
          <td>${s.max_monthly_earn} ZC</td>
          <td><span class="badge ${s.is_active?'badge-green':'badge-red'}">${s.is_active?'Active':'Off'}</span></td>
          <td><button class="text-blue-600 text-sm" onClick=${async () => {
            try { await API.put('/admin/clearinghouse/supplier-config/' + s.id, { is_active: !s.is_active }); await loadSettings(); }
            catch(e) { alert('Could not save: ' + e.message); }
          }}>${s.is_active?'Turn off':'Turn on'}</button></td>
        </tr>`)}</tbody></table>
    </div>
  </div>`;

const ledgerTab = html`<div>
  <h2 class="text-xl font-bold mb-4">Treasury Ledger</h2>

  <!-- THE SAFETY RULE. Shown FIRST because the counters below describe what already happened, and this
       answers the question that matters: can the programme pay right now? -->
  ${st.tFloat ? html`
    <div class="card mb-6" style="border-left:4px solid ${st.tFloat.is_safe ? '#12b76a' : '#f04438'}">
      <div class="flex items-center justify-between flex-wrap gap-3">
        <div>
          <div class="text-sm text-gray-500">Programme can pay rewards</div>
          <div class="text-2xl font-bold" style="color:${st.tFloat.is_safe ? '#067647' : '#b42318'}">
            ${st.tFloat.is_safe ? 'Yes' : 'No — held for topping up'}
          </div>
          <div class="text-sm text-gray-600 mt-1">
            Available $${Number(st.tFloat.available||0).toFixed(2)} · safety balance $${Number(st.tFloat.minimum_float||0).toFixed(2)} ·
            headroom $${Number(st.tFloat.headroom||0).toFixed(2)}
          </div>
          <div class="text-xs text-gray-500 mt-1">Rule in force: <strong>${st.tFloat.on_float_breach||'hold'}</strong> · breaches counted: ${st.tFloat.float_breaches||0}</div>
          <!-- THE PAYOUT RULE (David, 2026-12-01): HOLD UNTIL THE BALANCE CLEARS. Both the flag and the
               sentence come from the API, so this panel, the holds list and the page a business reads
               cannot describe different rules — and the "Pay it" button below obeys the same verdict. -->
          <div class="text-xs mt-1" style="color:${st.tFloat.payouts_released ? '#067647' : '#b42318'}">
            <strong>Payout rule: hold until cleared.</strong> ${st.tFloat.payout_rule_plain_english || ''}
          </div>
          <!-- MONEY IN THAT HAS NOT CLEARED (kanban t_8e014de6). This is the OTHER half of "hold until
               the balance clears": a payment still on its way counts toward nothing and is the reason a
               payout is held. Shown here beside the balance, with the payment that is outstanding. -->
          ${(st.tFloat.uncleared_count) ? html`<div class="text-xs mt-1" style="color:#b42318">
            <strong>${st.tFloat.uncleared_count} payment${st.tFloat.uncleared_count===1?'':'s'} not cleared — $${Number(st.tFloat.uncleared_amount||0).toFixed(2)}.</strong>
            ${(st.tFloat.uncleared_items||[]).map(i => html`<div>${i.business_name}: $${Number(i.amount||0).toFixed(2)} ${String(i.status||'').replace(/_/g,' ')}${i.reference ? ' (ref ' + i.reference + ')' : ''} — not clearing until it settles</div>`)}
          </div>` : ''}
          <!-- THE THREE CONDITIONS, each with the numbers that decided it. One flat comparison cannot
               adapt; the guard holds a redemption when ANY of these three fails. -->
          ${(Array.isArray(st.tFloat.rules) && st.tFloat.rules.length) ? html`
            <div class="mt-2 text-xs">
              ${st.tFloat.rules.map(r => html`<div style="color:${r.passed ? '#067647' : '#b42318'}">${r.passed ? '✓' : '✕'} ${r.sentence}</div>`)}
              <div class="text-gray-500 mt-1">${st.tFloat.float_rule_plain_english || ''}</div>
            </div>` : ''}
        </div>
        <div class="flex gap-2">
          <button class="btn btn-primary" onClick=${() => submitTreasuryFunding()}>Record a payment in</button>
          <button class="btn" onClick=${() => saveTreasuryRule()}>Change the rule</button>
          <a class="btn" href="/rules.html" target="_blank" rel="noopener">What the rules mean</a>
        </div>
      </div>
    </div>` : html`<p class="text-gray-500 text-sm mb-6">Float position unavailable.</p>`}

  <!-- HELD REDEMPTIONS: rewards the guard parked rather than paying out of money that was not there. -->
  ${(st.tHolds && st.tHolds.items && st.tHolds.items.length) ? html`
    <h3 class="text-lg font-bold mb-3">Held rewards (${st.tHolds.items.length})</h3>
    <div class="card p-0 overflow-hidden mb-6">
      <table class="table"><thead><tr><th>Business</th><th>Points</th><th>Amount</th><th>Short by</th><th>Status</th><th></th></tr></thead>
        <tbody>${st.tHolds.items.map(h => html`<tr>
          <td class="font-medium">${h.business_name||'—'}</td>
          <td>${h.points||0}</td>
          <!-- The amount and its clearing state together: "held" is never shown without the reason that
               decided it, right next to the money (David, 2026-12-01, kanban t_8e014de6). -->
          <td>$${Number(h.amount||0).toFixed(2)}${h.status==='pending'
            ? (h.balance_cleared
                ? html`<div class="text-xs mt-1" style="color:#067647">Balance cleared</div>`
                : html`<div class="text-xs mt-1" style="color:#b42318">Balance not cleared — $${Number(h.uncleared_amount||0).toFixed(2)} still pending</div>`)
            : ''}</td>
          <td>$${Number(h.shortfall||0).toFixed(2)}</td>
          <td><span class="badge ${h.status==='pending'?'badge-yellow':'badge-green'}">${h.status}</span></td>
          <td>${h.status==='pending' ? html`
            ${h.payable
              ? html`<button class="btn btn-sm btn-primary" onClick=${() => resolveTreasuryHold(h.id, 'approved')}>Pay it</button>`
              : html`<button class="btn btn-sm" disabled title=${h.blocked_because||'Held until the balance clears'}>Held — balance not cleared</button>`}
            <button class="btn btn-sm" onClick=${() => resolveTreasuryHold(h.id, 'declined')}>Refuse</button>
            ${h.payable ? '' : html`<div class="text-xs mt-1" style="color:#b42318">${h.blocked_because||''}</div>`}` : html`—`}</td>
        </tr>`)}</tbody></table>
    </div>` : ''}

  <h3 class="text-lg font-bold mb-3">Money in</h3>
  <div class="card p-0 overflow-hidden mb-6">
    <table class="table"><thead><tr><th>Business</th><th>Amount</th><th>Method</th><th>Reference</th><th>Status</th><th></th></tr></thead>
      <tbody>${((st.tFunding&&st.tFunding.items)||[]).map(f => html`<tr>
        <td class="font-medium">${f.business_name||'—'}</td>
        <!-- Money that has not cleared is marked as holding payouts, right beside the amount. -->
        <td>$${Number(f.amount||0).toFixed(2)}${f.holding_payouts
          ? html`<div class="text-xs mt-1" style="color:#b42318">Holding payouts until it clears</div>`
          : ''}</td>
        <td>${f.method||'—'}</td>
        <td class="text-xs text-gray-500">${f.reference||'—'}${f.cleared_at ? html`<div class="text-xs text-gray-400">cleared ${String(f.cleared_at).slice(0,16)}</div>` : ''}</td>
        <td><span class="badge ${f.status==='received' ? 'badge-green' : (f.status==='refunded' ? 'badge-blue' : 'badge-yellow')}">${f.status||'received'}</span>
          <div class="text-xs text-gray-500 mt-1">${f.counts_toward_balance ? 'Counts toward the balance' : (f.what_clears_it||'')}</div></td>
        <td>${f.holding_payouts
          ? html`<button class="btn btn-sm btn-primary" onClick=${() => clearTreasuryFunding(f.id)}>Mark cleared</button>`
          : (f.status==='received' ? html`<button class="btn btn-sm" onClick=${() => holdTreasuryFunding(f.id)}>Put on hold</button>` : html`—`)}</td>
      </tr>`)}
      ${(!st.tFunding||!st.tFunding.items||st.tFunding.items.length===0) ? html`<tr><td colspan="6" class="text-center text-gray-500 py-4">No payments recorded yet — use "Record a payment in".</td></tr>` : ''}
    </tbody></table>
  </div>
  ${st.treasury ? html`<div class="grid grid-cols-2 md:grid-cols-3 gap-4 mb-6">
    <div class="stat-card"><div class="stat-value">${Number(st.treasury.total_points_issued||0).toLocaleString()}</div><div class="stat-label">Points Issued</div></div>
    <div class="stat-card"><div class="stat-value">${Number(st.treasury.total_points_redeemed||0).toLocaleString()}</div><div class="stat-label">Points Redeemed</div></div>
    <div class="stat-card"><div class="stat-value">$${Number(st.treasury.total_revenue_collected||0).toFixed(2)}</div><div class="stat-label">Revenue Collected</div></div>
    <div class="stat-card"><div class="stat-value">$${Number(st.treasury.total_reimbursements_paid||0).toFixed(2)}</div><div class="stat-label">Reimbursements Paid</div></div>
    <div class="stat-card"><div class="stat-value">$${Number(st.treasury.outstanding_liability||0).toFixed(2)}</div><div class="stat-label">Outstanding Liability</div></div>
    <div class="stat-card"><div class="stat-value">$${Number(st.treasury.minimum_float||0).toFixed(2)}</div><div class="stat-label">Minimum Float</div></div>
  </div>` : html`<p class="text-gray-500 text-sm mb-6">No treasury data loaded.</p>`}
  <h3 class="text-lg font-bold mb-3">Business Point Ledger</h3>
  <div class="card p-0 overflow-hidden">
    <table class="table"><thead><tr><th>Business</th><th>Issued</th><th>Redeemed</th><th>Billed</th><th>Reimbursed</th><th>Net</th></tr></thead>
      <tbody>${(st.businessLedgers||[]).map(b => html`<tr>
        <td class="font-medium">${b.business_name||'—'}</td>
        <td>${b.points_issued_this_month||0}</td>
        <td>${b.points_redeemed_this_month||0}</td>
        <td>$${Number(b.total_billed_this_month||0).toFixed(2)}</td>
        <td>$${Number(b.total_reimbursed_this_month||0).toFixed(2)}</td>
        <td>$${Number(b.net_position||0).toFixed(2)}</td>
      </tr>`)}
      ${(!st.businessLedgers||st.businessLedgers.length===0) ? html`<tr><td colspan="6" class="text-center text-gray-400 py-8">No ledger data.</td></tr>` : null}
    </tbody></table>
  </div>
  <h3 class="text-lg font-bold mb-3 mt-6">Point Issuance Log</h3>
  <div class="card p-0 overflow-hidden">
    <table class="table"><thead><tr><th>When</th><th>Business</th><th>Member</th><th>Points</th><th>Billed</th></tr></thead>
      <tbody>${(((st.issuanceLog&&st.issuanceLog.items)||[])).map(r => html`<tr>
        <td class="text-xs text-gray-500">${(r.time ? new Date(r.time).toLocaleString() : '') || '—'}</td>
        <td class="font-medium">${r.business_name||'—'}</td>
        <td class="text-xs text-gray-500">${r.member_id||'—'}</td>
        <td>${r.points||0}</td>
        <td>$${Number(r.billed||0).toFixed(2)}</td>
      </tr>`)}
      ${(!st.issuanceLog||!st.issuanceLog.items||st.issuanceLog.items.length===0) ? html`<tr><td colspan="5" class="text-center ${S.loadError ? 'text-red-500' : 'text-gray-400'} py-8">${S.loadError ? 'Not loaded - the request failed, so this is not a count of your records. The reason is at the top of the screen.' : 'No points issued yet.'}</td></tr>` : null}
    </tbody></table>
  </div>
</div>`;

  // ── Members Tab ──
  const fmtDay = (s) => { if (!s) return '—'; const d = new Date(s); return isNaN(d.getTime()) ? '—' : d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' }); };
  const memberRows = (st.members || []).filter(m => {
    const q = (st.memberSearch || '').toLowerCase();
    if (!q) return true;
    return [m.name, m.email, m.phone, m.tier_name].map(v => String(v || '').toLowerCase()).join(' ').includes(q);
  });
  const openCard = async (m) => {
    st.card = { member: m, qr: null, err: '', busy: true }; renderApp();
    try {
      const q = await API.get('/loyalty/member/' + encodeURIComponent(m.id) + '/qr');
      st.card = { member: m, qr: q, err: '', busy: false };
    } catch (e) {
      st.card = { member: m, qr: null, err: (e && e.message) || 'Could not load the member card', busy: false };
    }
    renderApp();
  };
  const refreshCard = async () => {
    if (!st.card || !st.card.member) return;
    try {
      const q = await API.get('/loyalty/member/' + encodeURIComponent(st.card.member.id) + '/qr');
      st.card = { member: st.card.member, qr: q, err: '', busy: false };
    } catch (e) { st.card.busy = false; st.card.err = (e && e.message) || 'Could not load the code'; }
    renderApp();
  };
  const replaceCode = async () => {
    if (!st.card || !st.card.member) return;
    if (!confirm('Replace this member\'s code? Every card already printed with the old code stops working.')) return;
    st.card.busy = true; renderApp();
    try {
      const q = await API.post('/loyalty/member/' + encodeURIComponent(st.card.member.id) + '/qr/regenerate');
      st.card = { member: st.card.member, qr: q, err: '', busy: false };
    } catch (e) { st.card.busy = false; st.card.err = (e && e.message) || 'Could not replace the code'; }
    renderApp();
  };

  // Member history (2026-10-22). GET /api/v1/loyalty/dashboard/member/:id has always answered the
  // member's lifetime points, streaks, referral count and last ten scans, but NO screen called it: the
  // roster showed a balance and a card, so an operator could see that a customer's balance moved and
  // had no way to ask WHY — the scan log that answers it was unreachable. `Details` opens it by the
  // roster's own member id, so the ownership gate in the handler is the caller's own account.
  const openDetails = async (m) => {
    st.md = { member: m, data: null, err: '', busy: true, rewards: [], rewardsErr: '' }; renderApp();
    try {
      const d = await API.get('/loyalty/dashboard/member/' + encodeURIComponent(m.id));
      // Rewards EARNED (2026-11-09). `loyalty_rewards_earned` is the tier ledger — a member earns a
      // row when check-in credits push them past a reward tier — and until now the only reader was a
      // per-account list, so the roster could show a balance and never WHICH rewards this customer had
      // unlocked. GET /loyalty/rewards-earned/:contact_id has existed with no caller; the roster now
      // returns the member's contact id, so this card is its caller. Scoped by the handler, keyed on
      // the contact the roster row already names.
      let rewards = [], rewardsErr = '';
      if (m.contact_id) {
        try {
          const rw = await API.get('/loyalty/rewards-earned/' + encodeURIComponent(m.contact_id));
          rewards = Array.isArray(rw.rewards) ? rw.rewards : [];
        } catch (e) { rewardsErr = (e && e.message) || 'Could not load rewards earned'; }
      }
      st.md = { member: m, data: d, err: '', busy: false, rewards, rewardsErr };
    } catch (e) {
      st.md = { member: m, data: null, err: (e && e.message) || 'Could not load this member', busy: false, rewards: [], rewardsErr: '' };
    }
    renderApp();
  };

  /* ── Credit a purchase (2026-11-19) ─────────────────────────────────────────────────────────────
     `POST /api/v1/loyalty/purchase/verify` is the "the customer just bought something, give them
     their points" door, and it had NO caller anywhere: the console could create programmes, enrol
     members and show balances, but a business had no way to credit a real purchase. The handler now
     credits the member's OWN ledger (`loyalty_members`), and `GET /loyalty/purchase/pin` shows the
     business the counter PIN it is meant to type — the only previous reader was admin-gated, so a
     plain owner got a 403. No email is sent and nothing is charged. */
  const loadPurchasePin = async () => {
    if (st.pin && st.pin.loaded) { st.pin = null; renderApp(); return; }
    st.pin = { loading: true };
    try { const d = await API.get('/loyalty/purchase/pin'); st.pin = { pin: d.pin || '', loaded: true, err: '' }; }
    catch (e) { st.pin = { pin: '', loaded: true, err: (e && e.message) || 'Could not read the PIN' }; }
    renderApp();
  };
  const savePin = async () => {
    const v = String((st.pinEdit && st.pinEdit.value) || '').trim();
    if (!/^[A-Za-z0-9]{4,8}$/.test(v)) { alert('A counter PIN is 4 to 8 letters or digits.'); return; }
    st.pinEdit = { ...(st.pinEdit || {}), busy: true, msg: '', err: '' }; renderApp();
    try {
      const d = await API.put('/loyalty/purchase/pin', { pin: v });
      st.pin = { pin: d.pin || v.toUpperCase(), loaded: true, err: '' };
      st.pinEdit = { value: '', busy: false, msg: d.message || 'Counter PIN changed.', err: '' };
      if (st.pc) st.pc = { ...st.pc, pin: '' };
      renderApp();
    } catch (e) {
      st.pinEdit = { ...(st.pinEdit || {}), busy: false, msg: '', err: (e && e.message) || 'Could not change the PIN' };
      renderApp();
    }
  };
  const creditPurchase = async () => {
    const p = st.pc || {};
    if (!p.memberId) { alert('Pick the member this purchase belongs to.'); return; }
    const amount = Number(p.amount);
    if (!(amount > 0)) { alert('Enter the receipt total first.'); return; }
    let earnable = null;
    if (p.earnable !== '' && p.earnable != null) {
      earnable = Number(p.earnable);
      if (!(earnable >= 0)) { alert('The earning amount must be a number.'); return; }
    }
    const pin = String(p.pin || '').trim();
    if (!pin) { alert('Enter the counter PIN — press "Show my counter PIN" if you do not know it.'); return; }
    st.pc = { ...p, busy: true, msg: '', err: '' }; renderApp();
    const body = { contact_id: p.memberId, amount: amount, pin: pin };
    if (earnable !== null) body.subtotal_amount = earnable;
    if (String(p.deal || '').trim()) body.deal_description = String(p.deal).trim();
    try {
      const d = await API.post('/loyalty/purchase/verify', body);
      st.pc = { ...st.pc, busy: false, msg: d.message || 'Purchase credited.', err: '' };
      await loadMembers(st.memberProg);
    } catch (e) {
      st.pc = { ...st.pc, busy: false, msg: '', err: (e && e.message) || 'Could not credit this purchase' };
      renderApp();
    }
  };
  const membersTab = html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <h2 class="text-xl font-bold">Members</h2>
      <div class="flex gap-2 items-center flex-wrap">
        ${(st.list && st.list.length > 0) ? html`<select class="input" style="width:240px" value=${st.memberProg || ''} onChange=${e => loadMembers(e.target.value)}>${st.list.map(p => html`<option value=${p.id}>${p.name}</option>`)}</select>` : ''}
        <input class="input" style="width:240px" placeholder="Search name, email or phone" value=${st.memberSearch || ''} onInput=${e => { st.memberSearch = e.target.value; renderApp(); }} />
        <button class="btn btn-sm btn-outline" disabled=${st.memberBusy} onClick=${() => loadMembers(st.memberProg)}>Refresh</button>
        <button class="btn btn-sm btn-outline" data-export-members disabled=${st.memberBusy} onClick=${exportMembers}>Export CSV</button>
      </div>
    </div>
    <div class="text-xs text-gray-500 mb-3">Everyone who has checked in at your counter for the selected programme. <b>Member card</b> shows the scannable code that customer presents, and replaces it if a card is lost or copied.</div>
    <div class="card mb-4" data-credit-purchase>
      <div class="flex items-start justify-between gap-3 flex-wrap mb-2">
        <div>
          <h3 class="font-bold text-lg">Credit a purchase</h3>
          <p class="text-xs text-gray-500">Pick the member, enter the receipt total and your counter PIN — the points land on that member's own balance straight away. Nothing is charged and no email is sent.</p>
        </div>
        <button class="btn btn-sm btn-outline" data-credit-pin onClick=${loadPurchasePin}>${(st.pin && st.pin.loaded) ? (st.pin.pin ? 'PIN: ' + st.pin.pin : (st.pin.err || 'No PIN set')) : 'Show my counter PIN'}</button>
      </div>
      <div class="flex gap-2 items-end flex-wrap mb-2" data-pin-change>
        <label class="text-sm">Change counter PIN (4&ndash;8 letters or digits)<br/>
          <input class="input" style="width:150px" maxLength=8 autocomplete="off" value=${(st.pinEdit && st.pinEdit.value) || ''} onInput=${e => { st.pinEdit = { ...(st.pinEdit || {}), value: e.target.value }; }} /></label>
        <button class="btn btn-sm btn-outline" data-pin-save disabled=${(st.pinEdit && st.pinEdit.busy) || false} onClick=${savePin}>${(st.pinEdit && st.pinEdit.busy) ? 'Saving&hellip;' : 'Save new PIN'}</button>
        ${(st.pinEdit && st.pinEdit.msg) ? html`<p class="text-sm" data-pin-ok style="color:#047857;margin:0">${st.pinEdit.msg}</p>` : ''}
        ${(st.pinEdit && st.pinEdit.err) ? html`<p class="text-sm" data-pin-err style="color:#b91c1c;margin:0">${st.pinEdit.err}</p>` : ''}
      </div>
      <div class="flex gap-2 items-end flex-wrap">
        <label class="text-sm">Member<br/>
          <select class="input" style="width:250px" value=${(st.pc && st.pc.memberId) || ''} onChange=${e => { st.pc = { ...(st.pc || {}), memberId: e.target.value }; renderApp(); }}>
            <option value="">— pick a member —</option>
            ${(memberRows || []).map(m => html`<option value=${m.contact_id || ''}>${(m.name || 'Member') + (m.email ? ' · ' + m.email : '')}</option>`)}
          </select></label>
        <label class="text-sm">Receipt total ($)<br/>
          <input class="input" style="width:120px" type="number" min="0" step="0.01" value=${(st.pc && st.pc.amount) || ''} onInput=${e => { st.pc = { ...(st.pc || {}), amount: e.target.value }; }} /></label>
        <label class="text-sm">Earns on ($, optional)<br/>
          <input class="input" style="width:140px" type="number" min="0" step="0.01" placeholder="whole receipt" value=${(st.pc && st.pc.earnable) || ''} onInput=${e => { st.pc = { ...(st.pc || {}), earnable: e.target.value }; }} /></label>
        <label class="text-sm">Counter PIN<br/>
          <input class="input" style="width:110px" value=${(st.pc && st.pc.pin) || ''} onInput=${e => { st.pc = { ...(st.pc || {}), pin: e.target.value }; }} /></label>
        <button class="btn btn-sm" data-credit-submit disabled=${(st.pc && st.pc.busy) || false} onClick=${creditPurchase}>${(st.pc && st.pc.busy) ? 'Crediting…' : 'Credit this purchase'}</button>
      </div>
      ${(st.pc && st.pc.msg) ? html`<p class="text-sm mt-3" data-credit-ok style="color:#047857">${st.pc.msg}</p>` : ''}
      ${(st.pc && st.pc.err) ? html`<p class="text-sm mt-3" data-credit-err style="color:#b91c1c">${st.pc.err}</p>` : ''}
    </div>
    ${st.md ? html`<div class="card mb-4" data-member-details=${st.md.member.id}>
      <div class="flex items-start justify-between gap-3 flex-wrap mb-3">
        <div>
          <h3 class="font-bold text-lg">${st.md.member.name || 'Member'} \u2014 activity</h3>
          <p class="text-sm text-gray-500">${st.md.data ? ((st.md.data.program_name || '') + (st.md.data.currency_name ? ' \u00b7 ' + st.md.data.currency_name : '')) : (st.md.member.email || st.md.member.phone || '')}</p>
        </div>
        <button class="btn btn-sm btn-outline" onClick=${() => { st.md = null; renderApp(); }}>Close</button>
      </div>
      ${st.md.busy ? html`<p class="text-sm text-gray-400">Loading this member's history\u2026</p>`
        : st.md.err ? html`<p class="text-sm" style="color:#b91c1c">${st.md.err}</p>`
        : html`<div>
          <div class="flex gap-3 flex-wrap mb-4">
            <div class="stat-card" style="min-width:130px"><div class="stat-value">${plural(st.md.data.points_balance || 0, 'point', 'points')}</div><div class="stat-label">Balance</div></div>
            <div class="stat-card" style="min-width:130px"><div class="stat-value">${plural(st.md.data.lifetime_points || 0, 'point', 'points')}</div><div class="stat-label">Earned all time</div></div>
            <div class="stat-card" style="min-width:130px"><div class="stat-value">${st.md.data.current_streak || 0}</div><div class="stat-label">Current streak</div></div>
            <div class="stat-card" style="min-width:130px"><div class="stat-value">${st.md.data.longest_streak || 0}</div><div class="stat-label">Longest streak</div></div>
            <div class="stat-card" style="min-width:130px"><div class="stat-value">${st.md.data.total_referrals || 0}</div><div class="stat-label">Referrals</div></div>
          </div>
          <p class="text-sm mb-3">Member since <b>${fmtDay(st.md.data.member_since)}</b> \u00b7 last activity <b>${fmtDay(st.md.data.last_activity_date)}</b>${st.md.data.referral_code ? html` \u00b7 referral code <b style="letter-spacing:.06em">${st.md.data.referral_code}</b>` : ''}${st.md.data.has_qr ? '' : html` \u00b7 <span style="color:#b45309">no card code yet</span>`}</p>
          <h4 class="font-semibold mb-2">Recent activity</h4>
          ${(st.md.data.recent_scans || []).length === 0
            ? html`<p class="text-sm text-gray-400">No check-ins recorded for this member yet.</p>`
            : html`<table class="table"><thead><tr><th>When</th><th>Where</th><th>Change</th><th>Balance after</th></tr></thead><tbody>
                ${(st.md.data.recent_scans || []).map(s => html`<tr>
                  <td>${fmtDay(s.scanned_at)}</td>
                  <td>${s.business_name || s.scan_type || '\u2014'}</td>
                  <td>${s.points_awarded > 0 ? '+' + s.points_awarded : String(s.points_awarded || 0)}</td>
                  <td>${plural(s.points_balance || 0, 'point', 'points')}</td>
                </tr>`)}
              </tbody></table>`}
          <h4 class="font-semibold mb-2 mt-4">Rewards earned</h4>
          ${st.md.rewardsErr
            ? html`<p class="text-sm" style="color:#b91c1c">${st.md.rewardsErr}</p>`
            : (st.md.rewards || []).length === 0
              ? html`<p class="text-sm text-gray-400" data-member-rewards-empty>No reward tier earned yet. A member earns one when their points reach a tier's level, and it is listed here the moment it is awarded.</p>`
              : html`<table class="table" data-member-rewards><thead><tr><th>Reward</th><th>Points</th><th>Status</th><th>Earned</th></tr></thead><tbody>
                  ${(st.md.rewards || []).map(r => html`<tr data-reward-id=${r.id}>
                    <td>${r.reward || 'Reward'}</td>
                    <td>${plural(r.points || 0, 'point', 'points')}</td>
                    <td>${r.status === 'pending' ? 'awaiting approval' : (r.status || 'earned')}</td>
                    <td>${fmtDay(r.earned_at)}</td>
                  </tr>`)}
                </tbody></table>`}
        </div>`}
    </div>` : ''}
    ${st.card ? html`<div class="card mb-4" data-member-card=${st.card.member.id}>
      <div class="flex items-start gap-4 flex-wrap">
        <div style="width:220px;height:220px;background:#fff;border:1px solid #e5e7eb;border-radius:8px;display:flex;align-items:center;justify-content:center;overflow:hidden">
          ${st.card.busy ? html`<span class="text-sm text-gray-400">Loading code…</span>`
            : (st.card.qr && st.card.qr.qr_svg) ? html`<div style="width:200px;height:200px" dangerouslySetInnerHTML=${{ __html: st.card.qr.qr_svg }}></div>`
            : html`<span class="text-sm" style="color:#b91c1c;padding:0 12px;text-align:center">${st.card.err || 'No code yet'}</span>`}
        </div>
        <div class="flex-1" style="min-width:240px">
          <h3 class="font-bold text-lg">${st.card.member.name || 'Member'}</h3>
          <p class="text-sm text-gray-500">${st.card.member.email || st.card.member.phone || ''}</p>
          <p class="text-sm mt-2">Code <b data-member-code style="letter-spacing:.06em">${(st.card.qr && st.card.qr.qr_code) || '—'}</b>${st.card.qr && st.card.qr.generated_at ? html` <span class="text-xs text-gray-400">· issued ${fmtDay(st.card.qr.generated_at)}</span>` : ''}</p>
          <div class="flex gap-2 mt-3 flex-wrap">
            <button class="btn btn-sm btn-outline" disabled=${st.card.busy} onClick=${refreshCard}>Refresh</button>
            <button class="btn btn-sm btn-red" disabled=${st.card.busy} onClick=${replaceCode}>Replace code</button>
            <button class="btn btn-sm btn-outline" onClick=${() => { st.card = null; renderApp(); }}>Close</button>
          </div>
          <p class="text-xs text-gray-400 mt-2">This image is what the counter scans. Replacing the code invalidates any printed copy.</p>
        </div>
      </div>
    </div>` : ''}
    <div class="card p-0 overflow-hidden">
      <table class="table"><thead><tr><th>Member</th><th>Contact</th><th>Points</th><th>Tier</th><th>Last check-in</th><th>Member since</th><th>Actions</th></tr></thead>
        <tbody>
          ${memberRows.map(m => html`<tr>
            <td class="font-medium">${m.name || 'Member'}</td>
            <td>${m.email || m.phone || html`<span class="text-gray-400">—</span>`}</td>
            <td>${plural(m.points_balance || 0, 'point', 'points')}</td>
            <td>${m.tier_name ? html`<span class="badge badge-blue">${m.tier_name}</span>` : html`<span class="text-gray-400">—</span>`}</td>
            <td>${fmtDay(m.last_checkin_at)}</td>
            <td>${fmtDay(m.member_since)}</td>
            <td><button class="btn btn-sm btn-outline" data-member-card-btn=${m.id} onClick=${() => openCard(m)}>Member card</button> <button class="btn btn-sm btn-outline" data-member-details-btn=${m.id} onClick=${() => openDetails(m)}>Details</button></td>
          </tr>`)}
          ${memberRows.length === 0 && html`<tr><td colspan="7" class="text-center text-gray-400 py-8">${st.memberErr ? html`Could not load members: ${st.memberErr}` : html`No members yet. A customer appears here after their first check-in — open the check-in link from the Programs tab.`}</td></tr>`}
        </tbody></table>
    </div>
  </div>`;

  // The plan gate's own screen (cron 2026-11-09). Two states, both read from the live answer the
  // create route enforces: a quiet confirmation naming the REAL plan, or — when the tier has
  // `module_loyalty_program` switched off — the sentence plus a door to the plans screen. Nothing
  // renders until the read answers, so a slow or failed check never claims a plan state.
  const planGateBanner = !st.planGate ? '' : (st.planGate.loyalty_enabled === false
    ? html`<div class="card mb-4" data-ops="loyalty-plan-gate" data-plan-gate="disabled" style="border-left:4px solid #f59e0b;background:#fffbeb">
        <div class="flex items-center justify-between flex-wrap gap-3">
          <div>
            <div class="font-bold" data-ops="loyalty-plan-gate-title">Loyalty is not part of your ${tierLabel(st.planGate.plan_tier)} plan</div>
            <div class="text-sm text-gray-600">${st.planGate.message || 'Upgrade your plan to unlock Loyalty rewards.'} Your existing programmes keep working; creating a new one needs a plan that includes Loyalty.</div>
          </div>
          <button class="btn btn-sm btn-green" data-ops="loyalty-plan-gate-upgrade" onClick=${() => go('my-plan')}>See plans</button>
        </div>
      </div>`
    : html`<div class="text-xs text-gray-500 mb-3" data-ops="loyalty-plan-gate" data-plan-gate="included">Loyalty is included in your ${tierLabel(st.planGate.plan_tier)} plan.</div>`);

  const tabContent = st.tab==='plans' ? plansTab : st.tab==='programs' ? programsTab : st.tab==='members' ? membersTab : st.tab==='tiers' ? tiersTab : st.tab==='rewards' ? rewardsTab : st.tab==='pledges' ? pledgesTab : st.tab==='referrals' ? referralsTab : st.tab==='credits' ? creditsTab : st.tab==='dashboard' ? dashboardTab : st.tab==='ledger' ? ledgerTab : st.tab==='site-config' ? siteConfigTab : st.tab==='settings' ? settingsTab : programsTab;

  return html`<div>
    ${planGateBanner}
    <div class="flex gap-2 mb-4 flex-wrap">${tabs.map(t => html`<button class="btn btn-sm ${st.tab===t.toLowerCase()?'':'btn-outline'}" onClick=${()=>setTab(t)}>${t}</button>`)}</div>
    ${editModal}
    ${tabContent}
  </div>`;
};

// ---- REFERRALS, STANDINGS, VIP LEVELS & WHITE-LABEL (kanban t_9fb638ee, David 2026-12-02) ----
// The referral ladder, refused rewards, standings, badge rules, VIP levels and the white-label
// embeds had no screen. They share one operator page so a campaign is judged in one place. Each
// card renders the API's own `guide` sentence, so screen and route cannot drift apart.

const ReferralGrowth = () => {
  const st = viewState('growth', { campaigns: [], slug: '', ladder: null, ladderDraft: null, fraud: null, board: null, badges: null, vip: null, wl: null, busy: false, msg: '', err: '', badge: { key: '', name: '', description: '', rule_kind: 'points', threshold: 10, color: '#4f46e5' } });
  if (!st._loaded) { st._loaded = true; loadCampaigns(); }
  async function loadCampaigns() {
    try { const d = await API.get('/campaigns'); st.campaigns = Array.isArray(d) ? d : (d.campaigns || []); st.slug = st.campaigns[0] ? st.campaigns[0].slug : ''; renderApp(); if (st.slug) loadAll(); }
    catch (e) { st.err = 'Could not load your campaigns: ' + ((e && e.message) || e); renderApp(); }
  }
  const q = () => encodeURIComponent(st.slug);
  async function loadAll() {
    if (!st.slug) return;
    try {
      const [ladder, fraud, board, badges, vip, wl] = await Promise.all([
        API.get('/campaigns/' + q() + '/referral-ladder'),
        API.get('/campaigns/' + q() + '/referral-fraud'),
        API.get('/campaigns/' + q() + '/leaderboard'),
        API.get('/campaigns/' + q() + '/badges'),
        API.get('/campaigns/' + q() + '/vip-tiers'),
        API.get('/campaigns/' + q() + '/white-label'),
      ]);
      st.ladder = ladder; st.ladderDraft = Object.assign({}, ladder.ladder || {}); st.fraud = fraud; st.board = board; st.badges = badges; st.vip = vip; st.wl = wl; st.err = '';
    } catch (e) { st.err = 'Could not load this campaign’s growth screen: ' + ((e && e.message) || e); }
    renderApp();
  }
  function pick(slug) { st.slug = slug; st.ladder = null; st.fraud = null; st.board = null; st.badges = null; st.vip = null; st.wl = null; st.msg = ''; renderApp(); loadAll(); }
  const setL = (k, v) => { st.ladderDraft = Object.assign({}, st.ladderDraft, { [k]: v }); st.msg = ''; renderApp(); };
  async function saveLadder() {
    st.busy = true; st.msg = ''; renderApp();
    try { const r = await API.put('/campaigns/' + q() + '/referral-ladder', st.ladderDraft); st.ladder = r; st.ladderDraft = Object.assign({}, r.ladder || {}); st.msg = 'Saved. A referral now pays ' + r.ladder.referrer_points + ' to the sharer and ' + r.ladder.referee_points + ' to the friend.'; }
    catch (e) { st.msg = ''; st.err = (e && e.message) || String(e); }
    st.busy = false; renderApp();
  }
  async function clearFlag(id) {
    try { await API.post('/campaigns/' + q() + '/referral-fraud/' + id + '/clear'); await loadAll(); st.msg = 'Flag cleared. The refused reward stays unpaid.'; renderApp(); }
    catch (e) { st.err = (e && e.message) || String(e); renderApp(); }
  }
  async function createBadge() {
    try { await API.post('/campaigns/' + q() + '/badges', st.badge); st.badge = { key: '', name: '', description: '', rule_kind: 'points', threshold: 10, color: '#4f46e5' }; await loadAll(); st.msg = 'Badge created. It is awarded by its rule from now on.'; }
    catch (e) { st.err = (e && e.message) || String(e); }
    renderApp();
  }
  async function deleteBadge(id) {
    if (!confirm('Delete this badge rule? Members keep the badges already awarded; no new one is given.')) return;
    try { await API.del('/campaigns/' + q() + '/badges/' + id); await loadAll(); st.msg = 'Badge rule deleted.'; }
    catch (e) { st.err = (e && e.message) || String(e); }
    renderApp();
  }
  const L = st.ladderDraft || {};
  const num = (k, label, hint) => html`<label class="block text-sm mb-3"><span class="font-medium">${label}</span><span class="block text-xs text-gray-500 mb-1">${hint}</span><input type="number" class="input w-full" value=${L[k] == null ? 0 : L[k]} onChange=${e => setL(k, parseInt(e.target.value, 10) || 0)} /></label>`;
  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-3">
      <h1 class="text-2xl font-bold">Referrals, standings & badges</h1>
      <select class="input" value=${st.slug} onChange=${e => pick(e.target.value)}>
        ${st.campaigns.map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>
    ${st.err && html`<div class="card mb-4" data-growth-err style="border-left:4px solid #dc2626">${st.err}</div>`}
    ${st.msg && html`<div class="card mb-4" data-growth-msg style="border-left:4px solid #16a34a">${st.msg}</div>`}
    ${!st.slug && html`<div class="card text-sm text-gray-600">No campaign yet. A referral ladder belongs to a campaign — create one on the Campaigns screen first.</div>`}
    ${st.ladder && st.ladderDraft && html`<div class="card mb-4" data-referral-ladder>
      <h2 class="text-lg font-semibold">What a referral pays</h2>
      <p class="text-sm text-gray-600 mb-3" data-referral-ladder-guide>${st.ladder.guide}</p>
      <div class="grid grid-cols-1 md:grid-cols-2 gap-x-6">
        ${num('referrer_points', 'Points to the sharer', 'Paid when a friend joins through this member’s link.')}
        ${num('referee_points', 'Points to the friend', 'The other half of the double-sided reward.')}
        ${num('milestone_count', 'Milestone after N joined friends', 'Every time a member reaches this many joined friends, the bonus below lands. 0 turns the milestone off.')}
        ${num('milestone_bonus', 'Milestone bonus points', 'Paid on top of the per-friend reward at each milestone.')}
        ${num('velocity_per_hour', 'Fraud ceiling: joined friends per hour', 'More joined friends than this from one code in an hour is refused and flagged. 0 turns the ceiling off.')}
      </div>
      <label class="flex items-center gap-2 text-sm mb-3"><input type="checkbox" checked=${L.block_same_ip !== false} onChange=${e => setL('block_same_ip', e.target.checked)} /> Refuse a reward when the friend joins from the same IP address as the sharer</label>
      <div class="flex items-center gap-3 flex-wrap">
        <button class="btn btn-green" data-referral-ladder-save disabled=${st.busy} onClick=${() => saveLadder()}>Save referral ladder</button>
        <span class="text-xs text-gray-500">Paid so far: ${st.ladder.paid.referrer_points} to sharers, ${st.ladder.paid.referee_points} to friends, ${st.ladder.paid.milestone_points} in milestone bonuses.</span>
      </div>
    </div>`}
    ${st.fraud && html`<div class="card mb-4" data-referral-fraud>
      <div class="flex items-center justify-between mb-2"><h2 class="text-lg font-semibold">Refused referral rewards</h2><span class="badge badge-blue">${st.fraud.open} open</span></div>
      <p class="text-sm text-gray-600 mb-3" data-referral-fraud-guide>${st.fraud.guide}</p>
      <table class="table w-full text-sm"><thead><tr><th>When</th><th>Reason</th><th>Detail</th><th>IP</th><th>Friend</th><th>Status</th><th></th></tr></thead><tbody>
        ${(st.fraud.flags || []).map(f => html`<tr><td>${fmtDay(f.created_at)}</td><td>${f.reason}</td><td class="text-xs">${f.detail}</td><td class="font-mono text-xs">${f.ip || '—'}</td><td class="text-xs">${f.referee_email || '—'}</td><td>${f.status}</td><td>${f.status === 'open' ? html`<button class="btn btn-sm btn-outline" onClick=${() => clearFlag(f.id)}>Clear</button>` : '—'}</td></tr>`)}
        ${(st.fraud.flags || []).length === 0 && html`<tr><td colspan="7" class="text-center text-gray-400 py-6">No refused reward on this campaign. Every referral that arrived was paid.</td></tr>`}
      </tbody></table>
    </div>`}
    ${st.board && html`<div class="card mb-4" data-leaderboard>
      <h2 class="text-lg font-semibold">Standings</h2>
      <p class="text-sm text-gray-600 mb-3" data-leaderboard-guide>${st.board.guide}</p>
      <table class="table w-full text-sm"><thead><tr><th>#</th><th>Member</th><th>Points</th><th>Badges</th></tr></thead><tbody>
        ${(st.board.standings || []).map((r, i) => html`<tr><td>${i + 1}</td><td>${r.name || r.member || 'Member'}</td><td>${r.points || 0}</td><td>${r.badges || 0}</td></tr>`)}
        ${(st.board.standings || []).length === 0 && html`<tr><td colspan="4" class="text-center text-gray-400 py-6">No standings yet. A member appears here only after points have actually landed in this campaign.</td></tr>`}
      </tbody></table>
    </div>`}
    ${st.vip && html`<div class="card mb-4" data-vip-tiers>
      <div class="flex items-center justify-between mb-2"><h2 class="text-lg font-semibold">VIP levels</h2><span class="badge ${st.vip.enabled ? 'badge-green' : 'badge-yellow'}">${st.vip.enabled ? 'On' : 'Off'}</span></div>
      <p class="text-sm text-gray-600 mb-3" data-vip-tiers-guide>${st.vip.guide}</p>
      ${(st.vip.tiers || []).length === 0 && html`<div class="text-sm text-gray-500">${st.vip.note || 'No level is defined yet. Add levels and their multipliers on the Loyalty Programs screen.'}</div>`}
      ${(st.vip.tiers || []).length > 0 && html`<table class="table w-full text-sm"><thead><tr><th>Level</th><th>From points</th><th>Multiplier</th><th>Members on it</th></tr></thead><tbody>
        ${st.vip.tiers.map(t => html`<tr><td><span style="display:inline-block;width:10px;height:10px;border-radius:50%;background:${t.color};margin-right:6px"></span>${t.name}</td><td>${t.min_points}</td><td class="font-semibold">${t.multiplier}×</td><td>${t.members}</td></tr>`)}
      </tbody></table>`}
      <p class="text-xs text-gray-500 mt-2">Editing the levels and multipliers happens on the Loyalty Programs screen; this card shows the ladder the check-in engine is actually using.</p>
    </div>`}
    ${st.wl && html`<div class="card" data-white-label>
      <h2 class="text-lg font-semibold">White-label widget</h2>
      <p class="text-sm text-gray-600 mb-3" data-white-label-guide>${st.wl.guide}</p>
      <div class="flex items-center gap-3 mb-3 flex-wrap">
        ${st.wl.brand.logo_url ? html`<img src=${st.wl.brand.logo_url} alt=${st.wl.brand.name} style="height:28px;width:auto;border-radius:4px" />` : ''}
        <span class="text-sm font-semibold" style=${'color:' + st.wl.brand.color}>${st.wl.brand.name}</span>
        <span class="text-xs text-gray-500">${st.wl.brand.configured ? 'Your brand is set on this widget.' : 'No brand configured yet — set a name, logo and colour on the Settings screen.'}</span>
      </div>
      <label class="block text-sm mb-3"><span class="font-medium">Standings leaderboard — paste anywhere</span>
        <textarea class="input w-full font-mono text-xs" rows="3" readonly>${st.wl.snippets.standings}</textarea></label>
      <label class="block text-sm mb-3"><span class="font-medium">Play page — paste anywhere</span>
        <textarea class="input w-full font-mono text-xs" rows="3" readonly>${st.wl.snippets.play}</textarea></label>
      <div class="flex items-center gap-3 flex-wrap">
        <button class="btn btn-sm btn-outline" onClick=${() => { navigator.clipboard.writeText(st.wl.snippets.standings); st.msg = 'Standings snippet copied.'; renderApp(); }}>Copy standings snippet</button>
        <button class="btn btn-sm btn-outline" onClick=${() => { navigator.clipboard.writeText(st.wl.snippets.play); st.msg = 'Play snippet copied.'; renderApp(); }}>Copy play snippet</button>
        <span class="text-xs text-gray-500">Rendered from this campaign's own standings and your workspace's brand — no software name appears in the snippet or the card.</span>
      </div>
    </div>`}
  </div>`;
};

// ---- SHELL ----

// ---- SHELL ----

// ---- INTEGRATION CENTER ----
// ---- PAYMENT PROVIDERS -------------------------------------------------------------------------
// The app's own billing router (src/billing/mod.rs) mounts
//   GET    /api/v1/payment-providers               list this account's providers
//   POST   /api/v1/payment-providers               upsert one (blank secret = keep the stored one)
//   DELETE /api/v1/payment-providers/:provider_type
// account-scoped, secrets sealed at rest as `enc:v1:` ciphertext and returned MASKED, and until
// now NO screen anywhere in this console called any of them — so an account could not connect the
// payment provider its own checkout path and webhook receivers use. David's rule: a backend route
// with no UI is a DEFECT, not a feature.
// At-rest posture of a payment provider's SAVED credential (kanban t_d1fcda7e). Measured by the API
// from the ciphertext COLUMN, never asserted by this page: until 2026-10-16 the header above claimed
// "stored encrypted" whatever the row held, and the masked string cannot tell a stored credential
// from an empty slot (the mask is `***` for both) — hence `_set` beside `_sealed`.

const ppPostureCell = (set, sealed) => !set
  ? html`<span class="text-gray-400">—</span>`
  : (sealed ? html`<span class="badge badge-green" data-pp="sealed">encrypted</span>`
            : html`<span class="badge badge-red" data-pp="plain">in the clear</span>`);
// ── MCP — rebuilt 2026-11-21 to docs/fleet-mcp-screen-design-spec.md ─────────────────────────
// Shape taken from the Global Control page David supplied (app.globalcontrol.io/mcp): breadcrumb,
// big promise, client tabs, an uppercase "CONNECT" label, numbered steps with a copyable ADDRESS
// row, a "ready to connect" strip naming the account, prompts in two columns with Copy buttons, a
// "don't know what to ask" input, a capability list generated from the MCP service source, "what
// it will not do", and a collapsed developer drawer.
//
// TWO HONEST DIFFERENCES, because the reference does things this app cannot:
//  1. It connects "with one click" over OAuth. This service authenticates with the account's OWN
//     API key (a Bearer token), so the steps say that instead of printing "choose OAuth".
//  2. The fleet MCP server's database role is SELECT-only, so every example is a question and the
//     limitations state plainly that nothing is written.

register({
  nav: [
  {
    "order": 14,
    "id": "loyalty",
    "label": "Loyalty Programs",
    "icon": "\u2b50"
  },
  {
    "order": 15,
    "id": "growth",
    "label": "Referrals & Badges",
    "icon": "\ud83c\udf31"
  }
],
  views: { 'loyalty': LoyaltyPrograms, 'growth': ReferralGrowth },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "loyalty": { title: "Loyalty Programs", desc: "Point-based loyalty for your customers \u2014 earning, tiers and check-ins.", actions: ["Set up a program", "Review earning and redemptions"] , guideHref: '/admin-guide.html#loyalty' },
  "growth": { title: "Growth (referrals, badges, VIP)", desc: "How this campaign grows itself: a member refers someone and both sides are paid in points, refused rewards stay visible and unpaid, badge rules award a badge by their own rule from then on, and VIP levels multiply every point a member earns. Points are paid into the campaign's loyalty programme, so a campaign without one says so here rather than silently paying nobody.", actions: ["Set what a referral pays the referrer and the referee", "Clear a refused reward once it has been settled", "Add a badge rule", "Edit the VIP levels and their multipliers"] , guideHref: '/admin-guide.html#growth' }
});
