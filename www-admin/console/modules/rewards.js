/* IncentiveSwift admin console — module `rewards`.
 *
 * Screens owned here: viral, promo-codes, loyalty-secret-codes, prizes, wins, entries, offers.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, html, renderApp, viewState, register } from '../core.js';
const EmojiBtn = (id) => html`<button type="button" class="btn btn-sm btn-outline" data-emoji-btn=${id} aria-haspopup="dialog" aria-label="Insert emoji" title="Insert emoji" style="padding:2px 8px;line-height:1.4">😀 Emoji</button>`;

import { Campaigns } from './campaigns.js';
import { awardReward } from './award.js';

/* ── PRIZE POOLS ────────────────────────────────────────────────────────────────────────────────
   IS-17. Measured 2026-10-01: `POST /api/v1/campaigns/<slug>/spin` answered
   {"error":"Campaign has no prize_pool configured"} for every campaign, because prize_draw READS
   config.prize_pool and nothing ever WROTE it — the loyalty mechanic could not run at all and no
   screen could fix it. The writer now exists (PUT /campaigns/:slug/prize-pool); this is the screen,
   because a capability only reachable by curl is a defect in this fleet ("I should be able to do
   everything in the admin panel").
   The odds column is the SERVER's number (it sums the weights it actually stored), so what the
   operator reads is what the draw will use, not a guess this page made. */
const PrizePools = () => {
  const st = viewState('prizes', { campaigns: [], slug: '', pool: null, saving: false, msg: '', err: '', loaded: false, rewards: [] });
  const fresh = () => ({ id: '', label: '', weight: 10, prize_type: 'prize', inventory: '', color: '#6b7280', odds_percent: null });

  const loadCampaigns = async () => {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = Array.isArray(d) ? d : (d.campaigns || []);
      // The reward bank (kanban t_bdb1eb18): a segment may name a bank reward instead of carrying
      // its own delivery. A failed read must not block the prize pool screen — the picker is simply
      // empty and the campaign keeps whatever it already has.
      try { const rb = await API.get('/rewards'); st.rewards = (rb && rb.rewards) || []; } catch (e) {}
      if (!st.slug && st.campaigns.length) await pick(st.campaigns[0].slug);
    } catch (e) { st.err = e.message; }
    renderApp();
  };
  const pick = async (slug) => {
    st.slug = slug; st.pool = null; st.msg = ''; st.err = ''; renderApp();
    if (!slug) return;
    try {
      const d = await API.get('/campaigns/' + slug + '/prize-pool');
      const pp = d.prize_pool || {};
      st.pool = {
        prizes: (pp.prizes || []).map(x => ({
          id: x.id || '', label: x.label || '', weight: x.weight != null ? x.weight : 1,
          prize_type: x.prize_type || 'prize',
          reward_id: x.reward_id || '',
          inventory: (x.inventory === null || x.inventory === undefined) ? '' : x.inventory,
          color: x.color || '#6b7280', odds_percent: x.odds_percent
        })),
        inventory_tracking: !!pp.inventory_tracking,
        allow_when_exhausted: !!pp.allow_when_exhausted
      };
      if (!st.pool.prizes.length) st.pool.prizes.push(fresh());
    } catch (e) { st.err = e.message; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; loadCampaigns(); }

  const total = () => st.pool ? st.pool.prizes.reduce((n, p) => n + (Number(p.weight) || 0), 0) : 0;
  const liveOdds = (p) => { const t = total(); return t > 0 ? Math.round(((Number(p.weight) || 0) / t) * 10000) / 100 : 0; };
  const addPrize = () => { st.pool.prizes.push(fresh()); renderApp(); };
  const dropPrize = (i) => { st.pool.prizes.splice(i, 1); renderApp(); };
  const save = async () => {
    st.saving = true; st.err = ''; st.msg = ''; renderApp();
    try {
      const body = {
        prizes: st.pool.prizes.map(p => {
          const q = { label: (p.label || '').trim(), weight: Number(p.weight) || 0, prize_type: p.prize_type || 'prize' };
          if (p.id) q.id = p.id;
          if (p.inventory !== '' && p.inventory !== null && p.inventory !== undefined) q.inventory = Number(p.inventory);
          if (p.color) q.color = p.color;
          // Blank means this segment keeps its own per-campaign delivery, exactly as before the bank.
          if (p.reward_id) q.reward_id = p.reward_id;
          return q;
        }),
        inventory_tracking: !!st.pool.inventory_tracking,
        allow_when_exhausted: !!st.pool.allow_when_exhausted
      };
      const d = await API.put('/campaigns/' + st.slug + '/prize-pool', body);
      st.msg = d.message || 'Prize pool saved.';
      await pick(st.slug);
      st.msg = 'Prize pool saved — a spin now draws from these prizes.';
    } catch (e) { st.err = e.message; }
    st.saving = false; renderApp();
  };

  const th = 'text-xs font-medium text-gray-500 text-left px-2 py-1';

  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <h2 class="text-xl font-bold">Prize Pools</h2>
      ${st.pool && html`<button class="btn btn-sm btn-blue" disabled=${st.saving} onClick=${save}>${st.saving ? 'Saving…' : 'Save prize pool'}</button>`}
    </div>

    <div class="card mb-4">
      <label class="text-xs font-medium block mb-1 text-gray-500">Campaign</label>
      <select class="input" style="max-width:420px" value=${st.slug} onChange=${e => pick(e.target.value)}>
        ${st.campaigns.map(c => html`<option value=${c.slug} selected=${c.slug === st.slug}>${c.name} (${c.slug})</option>`)}
      </select>
      ${st.campaigns.length === 0 && html`<div class="text-sm text-gray-400 mt-2">No campaigns yet — create one on the Campaigns screen first.</div>`}
    </div>

    ${st.err && html`<div class="card mb-4" style="border-left:4px solid #dc2626"><div class="text-sm text-red-600">${st.err}</div></div>`}
    ${st.msg && html`<div class="card mb-4" style="border-left:4px solid #16a34a"><div class="text-sm text-green-700">${st.msg}</div></div>`}

    ${!st.pool ? html`<div class="card text-gray-400 text-sm">${st.slug ? 'Loading…' : 'Pick a campaign.'}</div>` : html`
    <div class="card p-0 overflow-hidden">
      <div class="px-4 pt-4 pb-2">
        <div class="text-sm font-semibold">What a spin can win</div>
        <div class="text-xs text-gray-500 mt-1">The chance column is the server's own calculation from the weights
        it stored — what you read here is what the draw uses. A prize with a weight of 0 can never be won, so it is refused.</div>
      </div>
      <table class="table"><thead><tr>
        <th>Prize</th><th>Weight</th><th>Chance</th><th>Type</th><th>Reward bank</th><th>Stock</th><th>Colour</th><th></th>
      </tr></thead><tbody>
        ${st.pool.prizes.map((p, i) => html`<tr>
          <td><input class="input" style="min-width:180px" placeholder="e.g. Free coffee" value=${p.label} onInput=${e => { p.label = e.target.value; }} /></td>
          <td><input class="input" style="width:90px" type="number" min="1" value=${p.weight} onInput=${e => { p.weight = e.target.value; renderApp(); }} /></td>
          <td class="text-sm">${p.odds_percent != null ? p.odds_percent : liveOdds(p)}%</td>
          <td><select class="input" value=${p.prize_type} onChange=${e => { p.prize_type = e.target.value; renderApp(); }}>
            <option value="prize" selected=${p.prize_type === 'prize'}>prize</option>
            <option value="lose" selected=${p.prize_type === 'lose'}>lose (try again)</option>
            <option value="coupon" selected=${p.prize_type === 'coupon'}>coupon</option>
            <option value="points" selected=${p.prize_type === 'points'}>points</option>
            <option value="physical" selected=${p.prize_type === 'physical'}>physical</option>
            <option value="discount" selected=${p.prize_type === 'discount'}>discount</option>
          </select></td>
          <td><select class="input" style="min-width:190px" value=${p.reward_id || ''} onChange=${e => { p.reward_id = e.target.value; renderApp(); }}>
            <option value="" selected=${!p.reward_id}>— this prize's own delivery —</option>
            ${(st.rewards || []).map(r => html`<option value=${r.id} selected=${String(p.reward_id) === String(r.id)}>${r.name} (${rbMoney(r.value_cents)})</option>`)}
          </select></td>
          <td><input class="input" style="width:100px" type="number" min="0" placeholder="unlimited" value=${p.inventory} onInput=${e => { p.inventory = e.target.value; }} /></td>
          <td><input type="color" value=${p.color} onInput=${e => { p.color = e.target.value; }} style="width:44px;height:32px;border:1px solid #e2e8f0;border-radius:6px" /></td>
          <td><button class="btn btn-sm btn-red" onClick=${() => dropPrize(i)}>Remove</button></td>
        </tr>`)}
      </tbody></table>
      <div class="px-4 py-3 flex items-center justify-between" style="border-top:1px solid #f1f5f9">
        <button class="btn btn-sm btn-outline" onClick=${addPrize}>+ Add prize</button>
        <div class="text-xs text-gray-500">Total weight <strong>${total()}</strong> — the chance column is each prize's share of it.</div>
      </div>
    </div>

    <div class="card mt-4">
      <div class="text-sm font-semibold mb-2">Stock rules</div>
      <label class="flex items-center gap-2 text-sm mb-2"><input type="checkbox" checked=${st.pool.inventory_tracking} onChange=${e => { st.pool.inventory_tracking = e.target.checked; renderApp(); }} /> Count stock down as prizes are won (a prize with a stock number stops being offered once it reaches 0)</label>
      <label class="flex items-center gap-2 text-sm"><input type="checkbox" checked=${st.pool.allow_when_exhausted} onChange=${e => { st.pool.allow_when_exhausted = e.target.checked; renderApp(); }} /> Keep offering exhausted prizes anyway</label>
      <div class="text-xs text-gray-500 mt-3">Nothing is paid out here — this decides what a spin can win. Whether a campaign is live is on the Campaigns screen.</div>
    </div>
    `}
  </div>`;
};


const Offers = () => {
  const st = viewState('offers', { list: [], loaded: false, saving: false, msg: '', err: '',
                                   show: false, editId: null, name: '', discount: 10, cap: 5 });
  const load = async () => {
    try { const d = await API.get('/offers'); st.list = d.offers || []; st.err = ''; }
    catch (e) { st.err = e.message; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const open = (o) => {
    st.editId = o ? o.id : null;
    st.name = o ? o.name : '';
    st.discount = o ? o.discount_percent : 10;
    st.cap = o ? o.cap_dollars : 5;
    st.show = true; st.msg = ''; st.err = ''; renderApp();
  };
  const close = () => { st.show = false; st.err = ''; renderApp(); };

  const save = async () => {
    st.saving = true; st.err = ''; st.msg = ''; renderApp();
    const body = { name: (st.name || '').trim(), discount_percent: Number(st.discount), cap_dollars: Number(st.cap) };
    try {
      if (st.editId) await API.put('/offers/' + st.editId, body);
      else await API.post('/offers', body);
      st.msg = st.editId ? 'Offer saved.' : 'Offer created — it can be applied to a redemption now.';
      st.show = false;
      await load();
    } catch (e) { st.err = e.message; }
    st.saving = false; renderApp();
  };

  const setActive = async (o, active) => {
    st.err = ''; st.msg = ''; renderApp();
    try { await API.put('/offers/' + o.id, { active: active });
          st.msg = active ? 'Offer is active again.' : 'Offer deactivated — it can no longer be redeemed.';
          await load(); }
    catch (e) { st.err = e.message; renderApp(); }
  };

  const remove = async (o) => {
    if (!confirm('Deactivate "' + o.name + '"? A redemption can no longer be applied to it.')) return;
    st.err = ''; st.msg = ''; renderApp();
    try { await API.del('/offers/' + o.id); st.msg = 'Offer deactivated.'; await load(); }
    catch (e) { st.err = e.message; renderApp(); }
  };

  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <h2 class="text-xl font-bold">Offers</h2>
      <button class="btn btn-sm" onClick=${() => open(null)}>New offer</button>
    </div>
    <p class="text-sm text-gray-500 mb-4">An offer is what a customer's loyalty credits can be spent on:
      a percentage off, capped at a dollar amount per redemption.</p>
    ${st.msg && html`<div class="text-sm p-2 rounded-lg mb-3" style="background:#ecfdf5;color:#065f46">${st.msg}</div>`}
    ${st.err && html`<div class="text-sm p-2 rounded-lg mb-3" style="background:#fef2f2;color:#b91c1c">${st.err}</div>`}

    ${st.show && html`<div class="card mb-4">
      <h3 class="text-base font-semibold mb-3">${st.editId ? 'Edit offer' : 'New offer'}</h3>
      <div class="mb-3">
        <label class="block text-sm font-medium text-gray-600 mb-1" for="of-name">Name</label>
        <input class="input" id="of-name" value=${st.name} onInput=${e => { st.name = e.target.value; }} placeholder="Free coffee" />
      </div>
      <div class="flex gap-3">
        <div class="mb-3" style="flex:1">
          <label class="block text-sm font-medium text-gray-600 mb-1" for="of-pct">Discount %</label>
          <input class="input" id="of-pct" type="number" min="1" max="100" value=${st.discount} onInput=${e => { st.discount = e.target.value; }} />
        </div>
        <div class="mb-3" style="flex:1">
          <label class="block text-sm font-medium text-gray-600 mb-1" for="of-cap">Cap per redemption ($)</label>
          <input class="input" id="of-cap" type="number" min="1" value=${st.cap} onInput=${e => { st.cap = e.target.value; }} />
        </div>
      </div>
      <button class="btn" disabled=${st.saving} onClick=${save}>${st.saving ? 'Saving…' : 'Save offer'}</button>
      <button class="btn btn-outline" style="margin-left:8px" onClick=${close}>Cancel</button>
    </div>`}

    <div class="card">
      ${st.list.length === 0 ? html`<div class="text-sm text-gray-400">No offers yet — "New offer" adds the first one.</div>`
      : html`<table class="table">
        <thead><tr><th>Name</th><th>Discount</th><th>Cap</th><th>Status</th><th></th></tr></thead>
        <tbody>
          ${st.list.map(o => html`<tr>
            <td>${o.name}</td>
            <td>${o.discount_percent}%</td>
            <td>$${o.cap_dollars}</td>
            <td>${o.active ? html`<span class="badge badge-green">Active</span>` : html`<span class="badge badge-red">Inactive</span>`}</td>
            <td style="white-space:nowrap">
              <button class="btn btn-sm btn-outline" onClick=${() => open(o)}>Edit</button>
              ${o.active
                ? html`<button class="btn btn-sm btn-red" style="margin-left:6px" onClick=${() => remove(o)}>Deactivate</button>`
                : html`<button class="btn btn-sm btn-blue" style="margin-left:6px" onClick=${() => setActive(o, true)}>Reactivate</button>`}
            </td>
          </tr>`)}
        </tbody>
      </table>`}
    </div>
  </div>`;
};


/* ── WINS & REDEMPTIONS ─────────────────────────────────────────────────────────────────────────
   GET /api/v1/campaigns/:slug/wins and POST /api/v1/campaigns/:slug/wins/:win_id/redeem have
   existed since the spin mechanic landed, and no screen in this console ever called either one
   (cron 2026-10-18). A participant who wins is shown a redemption code; the code lives only in the
   campaign_wins row, so the operator holding that voucher had no way to find the win or to record
   it as honoured — a backend pair with no UI, which is a defect. This screen is the way in, and it
   reads the winner's own name and address from the API (the row carries contact_id alone). */
const WinsRedemptions = () => {
  const st = viewState('wins', { campaigns: [], slug: '', wins: [], total: 0, filter: 'open', busy: '', msg: '', err: '', loaded: false });

  const load = async (slug, filter) => {
    const use = slug || st.slug;
    if (!use) { renderApp(); return; }
    st.err = '';
    try {
      const flt = filter || st.filter;
      const d = await API.get('/campaigns/' + use + '/wins?limit=200' + (flt === 'redeemed' ? '&redeemed_only=true' : ''));
      st.wins = Array.isArray(d.wins) ? d.wins : [];
      st.total = d.total != null ? d.total : st.wins.length;
    } catch (e) { st.err = e.message; st.wins = []; }
    renderApp();
  };
  const loadCampaigns = async () => {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = Array.isArray(d) ? d : (d.campaigns || []);
      if (!st.slug && st.campaigns.length) st.slug = st.campaigns[0].slug;
      await load(st.slug, st.filter);
    } catch (e) { st.err = e.message; renderApp(); }
  };
  const pick = (slug) => { st.slug = slug; st.msg = ''; renderApp(); load(slug, st.filter); };
  const setFilter = (f) => { st.filter = f; st.msg = ''; renderApp(); load(st.slug, f); };
  const redeem = async (w) => {
    if (!confirm('Mark "' + (w.prize_label || 'this prize') + '" as redeemed? Do this when you hand the prize over — it records the win as honoured and the code can no longer be claimed twice.')) return;
    st.busy = w.id; st.msg = ''; st.err = ''; renderApp();
    try {
      await API.post('/campaigns/' + st.slug + '/wins/' + w.id + '/redeem', {});
      st.msg = 'Marked redeemed — the win now shows as honoured.';
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
    await load(st.slug, st.filter);
  };
  const copy = async (code) => {
    try { await navigator.clipboard.writeText(code); st.msg = 'Copied ' + code + ' to the clipboard.'; }
    catch (e) { st.msg = 'Copy failed — the code is ' + code + '.'; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; loadCampaigns(); }

  const who = (w) => {
    const name = String(w.contact_name || '').trim();
    const email = String(w.contact_email || '').trim();
    if (name && email) return html`<div class="text-sm">${name}</div><div class="text-xs text-gray-500">${email}</div>`;
    if (email) return html`<div class="text-sm">${email}</div>`;
    if (name) return html`<div class="text-sm">${name}</div>`;
    return html`<div class="text-xs text-gray-400">contact ${String(w.contact_id || '').slice(0, 8)}… has no address on file</div>`;
  };
  const outstanding = st.wins.filter(w => !w.redeemed).length;
  const th = 'text-xs font-medium text-gray-500 text-left px-2 py-1';

  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <h2 class="text-xl font-bold">Wins & Redemptions</h2>
      <button class="btn btn-sm btn-outline" onClick=${() => load(st.slug, st.filter)}>Reload</button>
    </div>

    <div class="card mb-4" style="padding:12px 14px">
      <div class="flex flex-wrap items-center gap-2">
        <label class="text-xs text-gray-500">Campaign</label>
        <select class="input" style="max-width:320px" value=${st.slug} onChange=${e => pick(e.target.value)}>
          ${st.campaigns.length === 0 && html`<option value="">No campaigns yet</option>`}
          ${st.campaigns.map(c => html`<option value=${c.slug} selected=${c.slug === st.slug}>${c.name}</option>`)}
        </select>
        <span class="text-xs text-gray-300">|</span>
        <button class="btn btn-sm ${st.filter === 'open' ? 'btn-blue' : 'btn-outline'}" onClick=${() => setFilter('open')}>Outstanding</button>
        <button class="btn btn-sm ${st.filter === 'redeemed' ? 'btn-blue' : 'btn-outline'}" onClick=${() => setFilter('redeemed')}>Redeemed</button>
        <span class="text-xs text-gray-500 ml-2">${st.total} win${st.total === 1 ? '' : 's'} on this campaign · ${outstanding} outstanding on this page</span>
      </div>
      <div class="text-xs text-gray-500 mt-2">
        A winner is shown a redemption code the moment they win. Find that code here, hand the prize
        over, then press <b>Mark redeemed</b> — the record is what stops the same code being honoured
        twice. A win whose contact was deleted still appears, so the history stays complete.
      </div>
    </div>

    ${st.err ? html`<div class="card mb-4 text-sm" style="border-left:4px solid #dc2626;padding:10px 14px;color:#991b1b">Could not load wins: ${st.err}</div>` : null}
    ${st.msg ? html`<div class="card mb-4 text-sm" style="border-left:4px solid #059669;padding:10px 14px;color:#065f46">${st.msg}</div>` : null}

    <div class="card">
      ${st.wins.length === 0
        ? html`<div class="text-center text-gray-400 py-10 text-sm">${st.filter === 'redeemed'
            ? 'No win has been marked redeemed on this campaign yet.'
            : 'No wins on this campaign yet. A row appears here the moment a participant wins a prize.'}</div>`
        : html`<table class="w-full text-sm">
        <thead><tr>
          <th class=${th}>When</th>
          <th class=${th}>Winner</th>
          <th class=${th}>Prize</th>
          <th class=${th}>Code the winner was shown</th>
          <th class=${th}>Status</th>
          <th class=${th}></th>
        </tr></thead>
        <tbody>
          ${st.wins.map(w => html`<tr class="border-t border-gray-100">
            <td class="px-2 py-2 text-gray-500" style="white-space:nowrap">${w.created_at ? new Date(w.created_at).toLocaleString() : '—'}</td>
            <td class="px-2 py-2">${who(w)}</td>
            <td class="px-2 py-2">
              <div>${w.prize_label || '—'}</div>
              <div class="text-xs text-gray-400">${w.prize_type || ''}${w.was_pity ? ' · pity win' : ''}</div>
            </td>
            <td class="px-2 py-2">
              <code style="font-size:12px">${w.redemption_code || '—'}</code>
              ${w.redemption_code ? html`<button class="btn btn-sm btn-outline" style="margin-left:6px;padding:0 6px" onClick=${() => copy(w.redemption_code)}>Copy</button>` : null}
            </td>
            <td class="px-2 py-2">
              ${w.redeemed
                ? html`<span class="badge badge-green">Redeemed</span><div class="text-xs text-gray-400">${w.redeemed_at ? new Date(w.redeemed_at).toLocaleDateString() : ''}</div>`
                : html`<span class="badge badge-yellow">Outstanding</span>`}
            </td>
            <td class="px-2 py-2" style="white-space:nowrap">
              ${w.redeemed
                ? html`<span class="text-xs text-gray-400">honoured</span>`
                : html`<button class="btn btn-sm btn-blue" disabled=${st.busy === w.id} onClick=${() => redeem(w)}>${st.busy === w.id ? 'Saving…' : 'Mark redeemed'}</button>`}
            </td>
          </tr>`)}
        </tbody>
      </table>`}
    </div>
  </div>`;
};

/* ── ENTRIES & ANSWERS ───────────────────────────────────────────────────────────────────────────
   The reader for what the entry form captured (kanban t_7cb597c4). An operator defines per-campaign
   questions from Campaigns -> Fields; the public /play/<slug> renders them and the answers are
   stored on the entry as `answers._custom`. Nothing read them back: the only entries reader in the
   product was a PARTICIPANT's own history, so the person who wrote the question could not see a
   single answer to it — a write with no reader. GET /api/v1/campaigns/:slug/entries answers with the
   campaign's fields IN FORM ORDER plus its entries, so each value can be labelled with the question
   the operator actually typed instead of a raw key. */
const EntriesAnswers = () => {
  const st = viewState('entries', { campaigns: [], slug: '', entries: [], fields: [], total: 0, answered: 0, err: '', loaded: false });

  const load = async (slug) => {
    const use = slug || st.slug;
    if (!use) { renderApp(); return; }
    st.err = '';
    try {
      const d = await API.get('/campaigns/' + use + '/entries?limit=200');
      st.entries = Array.isArray(d.entries) ? d.entries : [];
      st.fields = Array.isArray(d.fields) ? d.fields : [];
      st.total = d.total != null ? d.total : st.entries.length;
      st.answered = d.answered != null ? d.answered : 0;
    } catch (e) { st.err = e.message; st.entries = []; st.fields = []; st.total = 0; st.answered = 0; }
    renderApp();
  };
  const loadCampaigns = async () => {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = Array.isArray(d) ? d : (d.campaigns || []);
      if (!st.slug && st.campaigns.length) st.slug = st.campaigns[0].slug;
      await load(st.slug);
    } catch (e) { st.err = e.message; renderApp(); }
  };
  const pick = (slug) => { st.slug = slug; renderApp(); load(slug); };
  if (!st.loaded) { st.loaded = true; loadCampaigns(); }

  const who = (e) => {
    const name = String(e.contact_name || '').trim();
    const email = String(e.contact_email || '').trim();
    const phone = String(e.contact_phone || '').trim();
    const biz = String(e.contact_business || '').trim();
    return html`<div>
      ${name ? html`<div class="text-sm">${name}</div>` : null}
      ${!name && !email ? html`<div class="text-xs text-gray-400">contact ${String(e.contact_id || '').slice(0, 8)}… has no address on file</div>` : null}
      ${email ? html`<div class="text-xs text-gray-500">${email}</div>` : null}
      ${phone ? html`<div class="text-xs text-gray-500">${phone}</div>` : null}
      ${biz ? html`<div class="text-xs text-gray-400">${biz}</div>` : null}
    </div>`;
  };

  /* The answers as (question, value) pairs, in the order the form asks them. A field the operator
     DELETED after the entry was taken still has a stored answer, so its key is listed at the end
     rather than silently dropped — hiding data a participant gave would be the same defect in the
     other direction. */
  const answersOf = (e) => {
    const doc = (e.answers && typeof e.answers === 'object' && !Array.isArray(e.answers)) ? e.answers : {};
    const custom = (doc._custom && typeof doc._custom === 'object' && !Array.isArray(doc._custom)) ? doc._custom : {};
    const defined = {};
    const rows = [];
    (st.fields || []).forEach(f => {
      defined[f.field_key] = true;
      const v = custom[f.field_key];
      const blank = v === null || v === undefined || String(v).trim() === '';
      if (!blank) rows.push({ label: f.field_label || f.field_key, value: String(v) });
    });
    Object.keys(custom).forEach(k => {
      if (defined[k]) return;
      const v = custom[k];
      if (v === null || v === undefined || String(v).trim() === '') return;
      rows.push({ label: k, value: String(v) });
    });
    return rows;
  };

  const th = 'text-xs font-medium text-gray-500 text-left px-2 py-1';

  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <h2 class="text-xl font-bold">Entries & Answers</h2>
      <button class="btn btn-sm btn-outline" onClick=${() => load(st.slug)}>Reload</button>
    </div>

    <div class="card mb-4" style="padding:12px 14px">
      <div class="flex flex-wrap items-center gap-2">
        <label class="text-xs text-gray-500">Campaign</label>
        <select class="input" style="max-width:320px" value=${st.slug} onChange=${e => pick(e.target.value)}>
          ${st.campaigns.length === 0 && html`<option value="">No campaigns yet</option>`}
          ${st.campaigns.map(c => html`<option value=${c.slug} selected=${c.slug === st.slug}>${c.name}</option>`)}
        </select>
        <span class="text-xs text-gray-300">|</span>
        <span class="text-xs text-gray-500" id="entriesCount">${st.total} entr${st.total === 1 ? 'y' : 'ies'} on this campaign · ${st.answered} answered your questions</span>
      </div>
      <div class="text-xs text-gray-500 mt-2">
        ${st.fields.length === 0
          ? 'This campaign has no extra questions yet, so an entry shows the participant and the standard fields only. Add questions from Campaigns → Fields and every answer lands here, under the question you wrote, the moment someone submits.'
          : 'Each answer below was given by a participant on your public entry form. Questions appear in the order the form asks them.'}
      </div>
    </div>

    ${st.err ? html`<div class="card mb-4 text-sm" style="border-left:4px solid #dc2626;padding:10px 14px;color:#991b1b">Could not load entries: ${st.err}</div>` : null}

    <div class="card">
      ${st.entries.length === 0
        ? html`<div class="text-center text-gray-400 py-10 text-sm">No entries on this campaign yet. A row appears here the moment someone submits the public entry form.</div>`
        : html`<table class="w-full text-sm">
        <thead><tr>
          <th class=${th}>When</th>
          <th class=${th}>Participant</th>
          <th class=${th}>Answers to your questions</th>
          <th class=${th}>Result</th>
          <th class=${th}>Delivery</th>
        </tr></thead>
        <tbody>
          ${st.entries.map(e => {
            const rows = answersOf(e);
            const result = [e.score != null ? 'Score ' + e.score : '', e.outcome || ''].filter(x => x).join(' · ');
            return html`<tr class="border-t border-gray-100">
              <td class="px-2 py-2 text-gray-500" style="white-space:nowrap">${e.created_at ? new Date(e.created_at).toLocaleString() : '—'}</td>
              <td class="px-2 py-2">${who(e)}</td>
              <td class="px-2 py-2">
                ${rows.length === 0
                  ? html`<span class="text-xs text-gray-400">${(st.fields || []).length === 0 ? 'no questions on this campaign' : 'did not answer'}</span>`
                  : html`<div>${rows.map(r => html`<div class="text-sm"><span class="text-xs text-gray-500">${r.label}:</span> ${r.value}</div>`)}</div>`}
              </td>
              <td class="px-2 py-2 text-gray-600">${result || html`<span class="text-xs text-gray-400">—</span>`}</td>
              <td class="px-2 py-2">
                ${e.delivered
                  ? html`<span class="badge badge-green">Sent</span>${e.delivered_at ? html`<div class="text-xs text-gray-400">${new Date(e.delivered_at).toLocaleDateString()}</div>` : null}`
                  : html`<span class="badge badge-yellow">Not sent</span>`}
              </td>
            </tr>`;
          })}
        </tbody>
      </table>`}
    </div>
  </div>`;
};

// ---- PROMO CODES (a campaign's secret codes) ----
// Why this screen exists (2026-11-01): the customer guide told an operator that promo codes are
// "managed from the admin console's 16 - Campaign secret codes", which is the generic API form. The
// backend has carried GET|POST /campaigns/:id/secret-codes and PUT|DELETE
// /campaigns/:id/secret-codes/:code_id since 2026-10-17, and no screen ever read them - a backend
// route with no UI is a defect, and a customer who is not reading API hints could not run a promo.
// Every field here is the column the handler actually writes (src/handlers/campaign_secret_codes.rs):
// code (upper-cased by the server), points, max_uses (blank = unlimited), expires_at (blank = never).

const PromoCodes = () => {
  const blank = () => ({ code: '', points: 100, max_uses: '', expires_at: '' });
  const st = viewState('promo-codes', { campaigns: [], campaignId: '', list: [], msg: null, form: blank() });
  if (!st.form) st.form = blank();

  const loadCampaigns = async () => {
    try {
      const d = await API.get('/campaigns');
      const arr = Array.isArray(d) ? d : (d.campaigns || []);
      st.campaigns = arr;
      if (!st.campaignId && arr.length) st.campaignId = arr[0].id;
      renderApp();
      if (st.campaignId) loadCodes();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const loadCodes = async () => {
    if (!st.campaignId) return;
    try {
      const d = await API.get('/campaigns/' + st.campaignId + '/secret-codes');
      const payload = (d && d.data) || d || {};
      st.list = payload.secret_codes || [];
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  if (!st._loaded) { st._loaded = true; loadCampaigns(); }

  const create = async () => {
    const f = st.form;
    const code = String(f.code || '').trim().toUpperCase();
    if (!code) { st.msg = { kind: 'err', text: 'Type the code the customer will enter.' }; renderApp(); return; }
    const body = { code: code, points: Number(f.points) || 100 };
    if (String(f.max_uses).trim() !== '') body.max_uses = Number(f.max_uses);
    if (f.expires_at) body.expires_at = new Date(f.expires_at + 'T23:59:59Z').toISOString();
    try {
      await API.post('/campaigns/' + st.campaignId + '/secret-codes', body);
      st.form = blank();
      st.msg = { kind: 'ok', text: 'Code ' + code + ' is live: a customer who types it on this campaign gets its points.' };
      loadCodes();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const toggle = async (c) => {
    try {
      await API.put('/campaigns/' + st.campaignId + '/secret-codes/' + c.id, { is_active: !c.is_active });
      st.msg = { kind: 'ok', text: c.is_active ? ('Code ' + c.code + ' is paused: typing it no longer earns anything.') : ('Code ' + c.code + ' is live again.') };
      loadCodes();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const remove = async (c) => {
    if (!confirm('Delete the code ' + c.code + '? It can no longer be redeemed.')) return;
    try {
      await API.del('/campaigns/' + st.campaignId + '/secret-codes/' + c.id);
      st.msg = { kind: 'ok', text: 'Code ' + c.code + ' deleted.' };
      loadCodes();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const fmtDate = (s) => { try { return new Date(s).toLocaleDateString(); } catch (e) { return '—'; } };

  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Promo Codes</h2><p class="text-sm text-gray-500">Codes a customer types on a campaign to earn its points</p></div>
      <select class="border rounded px-3 py-1.5 text-sm" value=${st.campaignId} onChange=${e => { st.campaignId = e.target.value; st.list = []; st.msg = null; renderApp(); loadCodes(); }}>
        ${st.campaigns.map(c => html`<option value=${c.id} selected=${c.id === st.campaignId}>${c.name}</option>`)}
      </select>
    </div>
    ${!st.campaigns.length ? html`<div class="card p-6 text-center text-gray-500">Create a campaign first — a promo code belongs to one campaign.</div>` : html`<div>
      <div class="card mb-4">
        <h3 class="font-semibold text-sm mb-3">New promo code</h3>
        <div class="grid grid-cols-2 md:grid-cols-4 gap-3">
          <div><label class="block text-xs font-medium mb-1">Code</label><input class="input text-sm" placeholder="SPRING25" value=${st.form.code} onInput=${e => { st.form.code = e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Points</label><input class="input text-sm" type="number" min="1" value=${st.form.points} onInput=${e => { st.form.points = e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Max uses (blank = unlimited)</label><input class="input text-sm" type="number" min="1" placeholder="unlimited" value=${st.form.max_uses} onInput=${e => { st.form.max_uses = e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Expires (blank = never)</label><input class="input text-sm" type="date" value=${st.form.expires_at} onInput=${e => { st.form.expires_at = e.target.value; renderApp(); }} /></div>
        </div>
        <button class="btn btn-sm mt-3" onClick=${create}>Create code</button>
        ${st.msg ? html`<div class="text-sm mt-2" style="color:${st.msg.kind === 'err' ? '#b91c1c' : '#15803d'}">${st.msg.text}</div>` : null}
      </div>
      <div class="card overflow-hidden">
        <table class="table w-full">
          <thead><tr><th>Code</th><th>Points</th><th>Uses</th><th>Expires</th><th>Status</th><th></th></tr></thead>
          <tbody>
            ${st.list.map(c => html`<tr>
              <td class="font-medium text-sm">${c.code}</td>
              <td class="text-sm">${c.points}</td>
              <td class="text-sm">${c.uses_count}${c.max_uses ? ' of ' + c.max_uses : ''}</td>
              <td class="text-sm text-gray-500">${c.expires_at ? fmtDate(c.expires_at) : 'never'}</td>
              <td>${c.is_active ? html`<span class="badge badge-green">Live</span>` : html`<span class="badge badge-yellow">Paused</span>`}</td>
              <td class="text-right whitespace-nowrap">
                <button class="text-blue-600 text-xs mr-2" onClick=${() => toggle(c)}>${c.is_active ? 'Pause' : 'Resume'}</button>
                <button class="text-red-600 text-xs" onClick=${() => remove(c)}>Delete</button>
              </td>
            </tr>`)}
            ${!st.list.length ? html`<tr><td colspan="6" class="text-center text-gray-400 py-6">No promo codes for this campaign yet.</td></tr>` : null}
          </tbody>
        </table>
      </div>
    </div>`}
  </div>`;
};

// ---- LOYALTY SECRET CODES (program-level, redeemable on the check-in page) ----
// The check-in page (www-app/loyalty-checkin.html) redeems PROGRAM-level secret codes via
// POST /api/v1/loyalty/secret-code/verify; these are the `loyalty_secret_codes` rows, distinct from
// the campaign-scoped Promo Codes screen above. The backend has carried GET|POST
// /api/v1/loyalty/secret-codes, DELETE /:id and POST /:id/toggle with no screen reading them — a
// route with no UI is a defect, and an operator who is not reading API hints could not issue a
// check-in code. Fields are the columns the handler writes (src/handlers/secret_codes_handler.rs):
// code (upper-cased by the server), description, points_reward (default 25), max_uses (blank =
// unlimited), expires_at (blank = never). Operator-only: the handler is admin-level and its list is
// not account-scoped, so only operators may see it.
// ---- VIRAL ACTIONS & CODES (kanban: David 2026-12-02) ----
// The backend has carried the whole viral engine since 2026-10-17 — earn_channels (click/visit
// actions with points, caps and three verification modes), campaign_secret_codes (the "join the
// group, type the code" proof) and their redemption logs — and NO screen ever read any of it. A
// campaign could not be given a single action or a single code from the console, so the
// participant-facing box on play.html could never be satisfied. One screen, one campaign picker,
// both halves side by side: that is the whole point of this view.

const ViralActions = () => {
  const blankAction = () => ({ label: '', description: '', points_per_click: 25, max_clicks_per_contact: 1, redirect_url: '', verification_type: 'auto_approve_all', expected_answer: '', verification_label: '' });
  const blankCode = () => ({ code: '', points: 50, max_uses: '' });
  const st = viewState('viral', { campaigns: [], campaignId: '', channels: [], codes: [], msg: null, af: blankAction(), cf: blankCode(), openA: false, openC: false, start: '', end: '', fired: [], emails: [], editId: null, eSubject: '', eBody: '', ms: [], mPoints: 100, mPrize: '', mValue: 50 });
  if (!st.af) st.af = blankAction();
  if (!st.cf) st.cf = blankCode();
  const cur = () => (st.campaigns || []).find(c => c.id === st.campaignId) || {};
  // datetime-local wants `YYYY-MM-DDTHH:MM` in LOCAL time; the server stores UTC.
  const toLocalInput = (iso) => {
    if (!iso) return '';
    const d = new Date(iso);
    const pad = n => String(n).padStart(2, '0');
    return d.getFullYear() + '-' + pad(d.getMonth() + 1) + '-' + pad(d.getDate()) + 'T' + pad(d.getHours()) + ':' + pad(d.getMinutes());
  };
  const applyScheduleFields = () => {
    const c = (st.campaigns || []).find(x => x.id === st.campaignId) || {};
    st.start = toLocalInput(c.starts_at);
    st.end = toLocalInput(c.ends_at);
  };
  const saveSchedule = async () => {
    const c = cur();
    const body = {};
    if (st.start) body.starts_at = new Date(st.start).toISOString();
    if (st.end) body.ends_at = new Date(st.end).toISOString();
    try {
      await API.put('/campaigns/' + encodeURIComponent(c.slug) + '/schedule', body);
      st.msg = { kind: 'ok', text: 'Schedule saved. The clock fires the halfway boost, the 24-hour last chance and the wrap-up.' };
      st.fired = [];
      await loadCampaigns();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const runClock = async () => {
    const c = cur();
    try {
      const r = await API.post('/campaigns/' + encodeURIComponent(c.slug) + '/clock/run', {});
      st.fired = (r && r.fired) || [];
      st.msg = { kind: st.fired.length ? 'ok' : 'err', text: st.fired.length ? 'Queued the due lifecycle emails.' : 'Nothing is due yet — set a closing date in the past half of the window to test.' };
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const loadAll = async () => {
    const c = cur();
    if (!c || !c.slug) return;
    try {
      const [a, s, m] = await Promise.all([
        API.get('/campaigns/' + encodeURIComponent(c.slug) + '/earn-channels'),
        API.get('/campaigns/' + st.campaignId + '/secret-codes'),
        API.get('/campaigns/' + encodeURIComponent(c.slug) + '/emails'),
      ]);
      st.channels = (a && (a.earn_channels || a)) || [];
      const sp = (s && (s.data || s)) || {};
      st.codes = sp.secret_codes || [];
      st.emails = (m && m.templates) || [];
      try { const ms = await API.get('/campaigns/' + encodeURIComponent(c.slug) + '/milestones'); st.ms = (ms && ms.milestones) || []; } catch (e) { st.ms = []; }
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const loadCampaigns = async () => {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = (d && (d.campaigns || d)) || [];
      if (!st.campaignId && st.campaigns[0]) st.campaignId = st.campaigns[0].id;
      applyScheduleFields();
      renderApp();
      loadAll();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  if (!st._loaded) { st._loaded = true; loadCampaigns(); }

  const createAction = async () => {
    const c = cur(); const f = st.af;
    const label = String(f.label || '').trim();
    const url = String(f.redirect_url || '').trim();
    if (!label) { st.msg = { kind: 'err', text: 'Give the action a name — that is what the participant clicks.' }; renderApp(); return; }
    if (!url) { st.msg = { kind: 'err', text: 'Paste the link the participant must open (the group invite, the page, anything).' }; renderApp(); return; }
    const body = {
      channel_code: label.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') + '-' + Math.random().toString(36).slice(2, 6),
      label: label, description: String(f.description || ''), points_per_click: Number(f.points_per_click) || 0,
      max_clicks_per_contact: Number(f.max_clicks_per_contact) || 0, redirect_url: url,
      verification_type: f.verification_type || 'auto_approve_all',
      expected_answer: f.verification_type === 'auto_approve_answer' ? String(f.expected_answer || '').trim() : '',
      verification_label: String(f.verification_label || '').trim(),
    };
    try {
      await API.post('/campaigns/' + encodeURIComponent(c.slug) + '/earn-channels', body);
      st.msg = { kind: 'ok', text: 'Action "' + label + '" is live on the play page.' };
      st.af = blankAction(); st.openA = false; await loadAll();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const toggleAction = async (ch) => {
    try { await API.patch('/campaigns/' + encodeURIComponent(cur().slug) + '/earn-channels/' + ch.id, { is_active: !ch.is_active }); await loadAll(); }
    catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const delAction = async (ch) => {
    if (!confirm('Delete the action "' + ch.label + '"? Points already awarded stay.')) return;
    try { await API.del('/campaigns/' + encodeURIComponent(cur().slug) + '/earn-channels/' + ch.id); await loadAll(); }
    catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const createCode = async () => {
    const f = st.cf; const code = String(f.code || '').trim().toUpperCase();
    if (!code) { st.msg = { kind: 'err', text: 'Type the code the participant will find in your group.' }; renderApp(); return; }
    const body = { code: code, points: Number(f.points) || 0 };
    if (String(f.max_uses).trim() !== '') body.max_uses = Number(f.max_uses);
    try {
      await API.post('/campaigns/' + st.campaignId + '/secret-codes', body);
      st.msg = { kind: 'ok', text: 'Code ' + code + ' is live — a participant who types it earns ' + (Number(f.points) || 0) + ' points.' };
      st.cf = blankCode(); st.openC = false; await loadAll();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const toggleCode = async (c) => {
    try { await API.patch('/campaigns/' + st.campaignId + '/secret-codes/' + c.id, { is_active: !c.is_active }); await loadAll(); }
    catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const delCode = async (c) => {
    if (!confirm('Delete the code ' + c.code + '?')) return;
    try { await API.del('/campaigns/' + st.campaignId + '/secret-codes/' + c.id); await loadAll(); }
    catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const editEmail = (t) => { st.editId = t.id; st.eSubject = t.subject; st.eBody = t.body; renderApp(); };
  const saveEmail = async () => {
    try {
      await API.put('/campaigns/' + encodeURIComponent(cur().slug) + '/emails/' + st.editId, { subject: st.eSubject, body: st.eBody });
      st.msg = { kind: 'ok', text: 'Template saved — the next send uses your words.' };
      st.editId = null; await loadAll();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const addMilestone = async () => {
    const c = cur();
    if (!st.mPrize.trim()) { st.msg = { kind: 'err', text: 'Name the prize this milestone delivers.' }; renderApp(); return; }
    try {
      await API.post('/campaigns/' + encodeURIComponent(c.slug) + '/milestones', {
        name: st.mPrize.trim(), points_required: Number(st.mPoints) || 0,
        action_type: 'award_coupon', action_config: { value: Number(st.mValue) || 0 }
      });
      st.msg = { kind: 'ok', text: 'Milestone saved — crossing ' + st.mPoints + ' points emails the winner their prize code.' };
      st.mPrize = ''; await loadAll();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const vtype = { auto_approve_all: 'Opens the link — points immediately', auto_approve_answer: 'Must type the answer/code', manual_approve: 'Wait for your approval' };

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div>
        <h2 class="text-xl font-bold">Actions & Codes</h2>
        <p class="text-sm text-gray-500">The viral half: what a participant can do to earn points, and the code that proves they did it.</p>
      </div>
      <select class="border rounded px-3 py-1.5 text-sm" value=${st.campaignId} onChange=${e => { st.campaignId = e.target.value; st.channels = []; st.codes = []; loadAll(); }}>
        ${(st.campaigns || []).map(c => html`<option value=${c.id}>${c.name}</option>`)}
      </select>
    </div>
    ${st.msg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${st.msg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${st.msg.text}</div>` : null}

    <div class="card p-4 mb-4">
      <div class="flex items-center justify-between mb-2 flex-wrap gap-2">
        <div>
          <h3 class="font-semibold">Campaign schedule</h3>
          <p class="text-xs text-gray-500">The closing date drives three emails: halfway boost, 24-hour last chance, and the wrap-up.</p>
        </div>
        <button class="btn btn-sm" onClick=${runClock}>Run due emails now</button>
      </div>
      <div class="flex items-end gap-3 flex-wrap">
        <label class="text-xs text-gray-500">Opens<input type="datetime-local" class="border rounded px-2 py-1.5 text-sm block" value=${st.start} onInput=${e => st.start = e.target.value} /></label>
        <label class="text-xs text-gray-500">Closes<input type="datetime-local" class="border rounded px-2 py-1.5 text-sm block" value=${st.end} onInput=${e => st.end = e.target.value} /></label>
        <button class="btn btn-sm" onClick=${saveSchedule}>Save schedule</button>
      </div>
      ${(st.fired || []).length ? html`<div class="text-xs text-gray-500 mt-2">Fired: ${st.fired.map(f => f.trigger + ' (' + f.sent + ')').join(' · ')}</div>` : null}
    </div>

    <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
      <div class="card p-4">
        <div class="flex items-center justify-between mb-3">
          <div><h3 class="font-semibold">Earn actions</h3><p class="text-xs text-gray-500">Open a link, join a group, visit a page — earn points.</p></div>
          <button class="btn btn-sm" onClick=${() => { st.openA = !st.openA; renderApp(); }}>${st.openA ? 'Close' : '+ New action'}</button>
        </div>
        ${st.openA ? html`<div class="border rounded p-3 mb-3 bg-gray-50">
          <div class="grid grid-cols-2 gap-2">
            <input class="border rounded px-2 py-1.5 text-sm col-span-2" placeholder="Action name — e.g. Join our WhatsApp group" value=${st.af.label} onInput=${e => st.af.label = e.target.value} />
            <input class="border rounded px-2 py-1.5 text-sm col-span-2" placeholder="Link to open — https://chat.whatsapp.com/..." value=${st.af.redirect_url} onInput=${e => st.af.redirect_url = e.target.value} />
            <input class="border rounded px-2 py-1.5 text-sm" type="number" placeholder="Points" value=${st.af.points_per_click} onInput=${e => st.af.points_per_click = e.target.value} />
            <input class="border rounded px-2 py-1.5 text-sm" type="number" placeholder="Max per person (0 = unlimited)" value=${st.af.max_clicks_per_contact} onInput=${e => st.af.max_clicks_per_contact = e.target.value} />
            <select class="border rounded px-2 py-1.5 text-sm col-span-2" value=${st.af.verification_type} onChange=${e => { st.af.verification_type = e.target.value; renderApp(); }}>
              ${Object.keys(vtype).map(k => html`<option value=${k}>${vtype[k]}</option>`)}
            </select>
            ${st.af.verification_type === 'auto_approve_answer' ? html`<input class="border rounded px-2 py-1.5 text-sm col-span-2" placeholder="The answer they must type (the code in the group)" value=${st.af.expected_answer} onInput=${e => st.af.expected_answer = e.target.value} />` : null}
          </div>
          <button class="btn btn-sm mt-2" onClick=${createAction}>Create action</button>
        </div>` : null}
        <table class="table w-full">
          <thead><tr><th>Action</th><th>How</th><th>Points</th><th>Cap</th><th></th></tr></thead>
          <tbody>
            ${(st.channels || []).map(ch => html`<tr>
              <td class="text-sm"><div class="font-medium">${ch.label}</div><div class="text-xs text-gray-400 break-all">${'/earn/' + ch.channel_code}</div></td>
              <td class="text-xs">${vtype[ch.verification_type] || ch.verification_type}</td>
              <td class="text-sm">${ch.points_per_click}</td>
              <td class="text-sm">${ch.max_clicks_per_contact > 0 ? ch.max_clicks_per_contact : '∞'}</td>
              <td class="text-right whitespace-nowrap">
                <button class="text-xs underline mr-2" onClick=${() => toggleAction(ch)}>${ch.is_active ? 'Pause' : 'Activate'}</button>
                <button class="text-xs text-red-600 underline" onClick=${() => delAction(ch)}>Delete</button>
              </td>
            </tr>`)}
          </tbody>
        </table>
        ${!(st.channels || []).length ? html`<div class="text-center text-gray-400 py-6 text-sm">No actions yet — add the first one.</div>` : null}
      </div>

      <div class="card p-4">
        <div class="flex items-center justify-between mb-3">
          <div><h3 class="font-semibold">Secret codes</h3><p class="text-xs text-gray-500">The proof: put a code in your group, the participant types it here.</p></div>
          <button class="btn btn-sm" onClick=${() => { st.openC = !st.openC; renderApp(); }}>${st.openC ? 'Close' : '+ New code'}</button>
        </div>
        ${st.openC ? html`<div class="border rounded p-3 mb-3 bg-gray-50">
          <div class="grid grid-cols-3 gap-2">
            <input class="border rounded px-2 py-1.5 text-sm" placeholder="CODE" value=${st.cf.code} onInput=${e => st.cf.code = e.target.value} />
            <input class="border rounded px-2 py-1.5 text-sm" type="number" placeholder="Points" value=${st.cf.points} onInput=${e => st.cf.points = e.target.value} />
            <input class="border rounded px-2 py-1.5 text-sm" type="number" placeholder="Max uses" value=${st.cf.max_uses} onInput=${e => st.cf.max_uses = e.target.value} />
          </div>
          <button class="btn btn-sm mt-2" onClick=${createCode}>Create code</button>
        </div>` : null}
        <table class="table w-full">
          <thead><tr><th>Code</th><th>Points</th><th>Used</th><th>Status</th><th></th></tr></thead>
          <tbody>
            ${(st.codes || []).map(c => html`<tr>
              <td class="font-mono text-sm">${c.code}</td>
              <td class="text-sm">${c.points}</td>
              <td class="text-sm">${c.uses_count}${c.max_uses ? ' / ' + c.max_uses : ''}</td>
              <td class="text-xs">${c.is_active ? html`<span class="px-2 py-0.5 rounded bg-green-100 text-green-700">Active</span>` : html`<span class="px-2 py-0.5 rounded bg-gray-100 text-gray-600">Paused</span>`}</td>
              <td class="text-right whitespace-nowrap">
                <button class="text-xs underline mr-2" onClick=${() => toggleCode(c)}>${c.is_active ? 'Pause' : 'Activate'}</button>
                <button class="text-xs text-red-600 underline" onClick=${() => delCode(c)}>Delete</button>
              </td>
            </tr>`)}
          </tbody>
        </table>
        ${!(st.codes || []).length ? html`<div class="text-center text-gray-400 py-6 text-sm">No codes yet — add the first one.</div>` : null}
      </div>
    </div>

    <div class="card p-4 mt-4">
      <div class="mb-2">
        <h3 class="font-semibold">Prize milestones</h3>
        <p class="text-xs text-gray-500">When a participant reaches this many points they win — the prize code is minted, recorded in Wins &amp; Redemptions, and emailed to them.</p>
      </div>
      <div class="flex items-end gap-2 flex-wrap mb-3">
        <label class="text-xs text-gray-500">Points<input type="number" class="border rounded px-2 py-1.5 text-sm block w-24" value=${st.mPoints} onInput=${e => st.mPoints = e.target.value} /></label>
        <label class="text-xs text-gray-500">Prize<input class="border rounded px-2 py-1.5 text-sm block w-56" placeholder="e.g. $50 store credit" value=${st.mPrize} onInput=${e => st.mPrize = e.target.value} /></label>
        <label class="text-xs text-gray-500">Value<input type="number" class="border rounded px-2 py-1.5 text-sm block w-24" value=${st.mValue} onInput=${e => st.mValue = e.target.value} /></label>
        <button class="btn btn-sm" onClick=${addMilestone}>Add milestone</button>
      </div>
      <table class="table w-full">
        <thead><tr><th>Prize</th><th>Points needed</th><th>Action</th></tr></thead>
        <tbody>
          ${(st.ms || []).map(m => html`<tr>
            <td class="text-sm font-medium">${m.name}</td>
            <td class="text-sm">${m.points_required}</td>
            <td class="text-xs text-gray-500">${m.action_type === 'award_coupon' ? 'Prize code + email' : m.action_type}</td>
          </tr>`)}
        </tbody>
      </table>
      ${!(st.ms || []).length ? html`<div class="text-center text-gray-400 py-4 text-sm">No milestones yet — add the first prize threshold.</div>` : null}
    </div>

    <div class="card p-4 mt-4">
      <div class="mb-2">
        <h3 class="font-semibold">Campaign emails</h3>
        <p class="text-xs text-gray-500">Six emails, pre-filled for this campaign type and yours to edit. They fire on entry, referral, halfway, 24 hours before close, on a win, and at the wrap-up.</p>
      </div>
      <table class="table w-full">
        <thead><tr><th>Email</th><th>Subject</th><th>Status</th><th></th></tr></thead>
        <tbody>
          ${(st.emails || []).map(t => html`<tr>
            <td class="text-sm font-medium">${t.name}</td>
            <td class="text-sm text-gray-600">${t.subject}</td>
            <td class="text-xs">${t.is_active ? html`<span class="px-2 py-0.5 rounded bg-green-100 text-green-700">On</span>` : html`<span class="px-2 py-0.5 rounded bg-gray-100 text-gray-500">Off</span>`}</td>
            <td class="text-right"><button class="text-xs underline" onClick=${() => editEmail(t)}>Edit</button></td>
          </tr>`)}
        </tbody>
      </table>
      ${st.editId ? html`<div class="border rounded p-3 mt-3 bg-gray-50">
        <label class="text-xs text-gray-500">Subject</label>
        <input class="border rounded px-2 py-1.5 text-sm w-full mb-2" value=${st.eSubject} onInput=${e => st.eSubject = e.target.value} />
        <label class="text-xs text-gray-500">Body — {{first_name}}, {{campaign_name}}, {{share_link}}, {{total_entries}}, {{prize_name}}, {{consolation_code}}</label>
        <textarea id="reward-email-body" class="border rounded px-2 py-1.5 text-sm w-full h-40 font-mono" value=${st.eBody} onInput=${e => st.eBody = e.target.value}></textarea>
        <div class="mt-1">${EmojiBtn('reward-email-body')}</div>
        <div class="mt-2"><button class="btn btn-sm" onClick=${saveEmail}>Save template</button>
        <button class="text-xs underline ml-3" onClick=${() => { st.editId = null; renderApp(); }}>Cancel</button></div>
      </div>` : null}
      ${!(st.emails || []).length ? html`<div class="text-center text-gray-400 py-6 text-sm">Open a campaign to load its six emails.</div>` : null}
    </div>
  </div>`;
};


const LoyaltySecretCodes = () => {
  const blank = () => ({ code: '', description: '', points: 25, max_uses: '', expires_at: '' });
  const st = viewState('loyalty-secret-codes', { list: [], msg: null, form: blank() });
  if (!st.form) st.form = blank();

  const loadCodes = async () => {
    try {
      const d = await API.get('/loyalty/secret-codes');
      const payload = (d && d.data) || d || {};
      st.list = payload.codes || [];
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  if (!st._loaded) { st._loaded = true; loadCodes(); }

  const create = async () => {
    const f = st.form;
    const code = String(f.code || '').trim().toUpperCase();
    if (!code) { st.msg = { kind: 'err', text: 'Type the code a member will enter on the check-in page.' }; renderApp(); return; }
    const body = { code: code, points_reward: Number(f.points) || 25 };
    if (String(f.description || '').trim() !== '') body.description = String(f.description).trim();
    if (String(f.max_uses).trim() !== '') body.max_uses = Number(f.max_uses);
    if (f.expires_at) body.expires_at = new Date(f.expires_at + 'T23:59:59Z').toISOString();
    try {
      await API.post('/loyalty/secret-codes', body);
      st.form = blank();
      st.msg = { kind: 'ok', text: 'Code ' + code + ' is live: a member who types it on the check-in page earns its points.' };
      loadCodes();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const toggle = async (c) => {
    try {
      await API.post('/loyalty/secret-codes/' + c.id + '/toggle');
      st.msg = { kind: 'ok', text: c.is_active ? ('Code ' + c.code + ' is paused: typing it no longer earns anything.') : ('Code ' + c.code + ' is live again.') };
      loadCodes();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const remove = async (c) => {
    if (!confirm('Delete the code ' + c.code + '? It can no longer be redeemed.')) return;
    try {
      await API.del('/loyalty/secret-codes/' + c.id);
      st.msg = { kind: 'ok', text: 'Code ' + c.code + ' deleted.' };
      loadCodes();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  const fmtDate = (s) => { try { return new Date(s).toLocaleDateString(); } catch (e) { return '—'; } };

  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Loyalty Secret Codes</h2><p class="text-sm text-gray-500">Codes a member types on the check-in page to earn loyalty points — program-level, not tied to one campaign</p></div>
    </div>
    <div>
      <div class="card mb-4">
        <h3 class="font-semibold text-sm mb-3">New secret code</h3>
        <div class="grid grid-cols-2 md:grid-cols-4 gap-3">
          <div><label class="block text-xs font-medium mb-1">Code</label><input class="input text-sm" placeholder="FBGROUP2026" value=${st.form.code} onInput=${e => { st.form.code = e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Points</label><input class="input text-sm" type="number" min="1" value=${st.form.points} onInput=${e => { st.form.points = e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Max uses (blank = unlimited)</label><input class="input text-sm" type="number" min="1" placeholder="unlimited" value=${st.form.max_uses} onInput=${e => { st.form.max_uses = e.target.value; renderApp(); }} /></div>
          <div><label class="block text-xs font-medium mb-1">Expires (blank = never)</label><input class="input text-sm" type="date" value=${st.form.expires_at} onInput=${e => { st.form.expires_at = e.target.value; renderApp(); }} /></div>
          <div class="col-span-2 md:col-span-4"><label class="block text-xs font-medium mb-1">Description (shown to the member)</label><input class="input text-sm" placeholder="e.g. Facebook group bonus" value=${st.form.description} onInput=${e => { st.form.description = e.target.value; renderApp(); }} /></div>
        </div>
        <button class="btn btn-sm mt-3" onClick=${create}>Create code</button>
        ${st.msg ? html`<div class="text-sm mt-2" style="color:${st.msg.kind === 'err' ? '#b91c1c' : '#15803d'}">${st.msg.text}</div>` : null}
      </div>
      <div class="card overflow-hidden">
        <table class="table w-full">
          <thead><tr><th>Code</th><th>Points</th><th>Description</th><th>Uses</th><th>Expires</th><th>Status</th><th></th></tr></thead>
          <tbody>
            ${st.list.map(c => html`<tr>
              <td class="font-medium text-sm">${c.code}</td>
              <td class="text-sm">${c.points_reward}</td>
              <td class="text-sm text-gray-500">${c.description || ''}</td>
              <td class="text-sm">${c.uses_so_far}${c.max_uses ? ' of ' + c.max_uses : ''}</td>
              <td class="text-sm text-gray-500">${c.expires_at ? fmtDate(c.expires_at) : 'never'}</td>
              <td>${c.is_active ? html`<span class="badge badge-green">Live</span>` : html`<span class="badge badge-yellow">Paused</span>`}</td>
              <td class="text-right whitespace-nowrap">
                <button class="text-blue-600 text-xs mr-2" onClick=${() => toggle(c)}>${c.is_active ? 'Pause' : 'Resume'}</button>
                <button class="text-red-600 text-xs" onClick=${() => remove(c)}>Delete</button>
              </td>
            </tr>`)}
            ${!st.list.length ? html`<tr><td colspan="7" class="text-center text-gray-400 py-6">No loyalty secret codes yet — create one above and members can redeem it on the check-in page.</td></tr>` : null}
          </tbody>
        </table>
      </div>
    </div>
  </div>`;
};


/* ── REWARD BANK (kanban t_bdb1eb18) ─────────────────────────────────────────────────────────────
   David's model: a reward is defined ONCE for this workspace — name, value, stock and HOW it is
   delivered (email / integration claim link / webhook / on-screen) — and every campaign or points
   tier refers to it by id. Delivery is wired and TESTED once per reward, so editing a campaign can
   never break delivery. The approval threshold decides which wins go out instantly and which wait
   for the owner: value above the threshold waits, everything else is hands-off.
   Server owns every rule and every sentence; this screen only shows what the server said. */
const rbMoney = (c) => '$' + ((Number(c) || 0) / 100).toFixed(2);
const RB_KINDS = [['certificate', 'Certificate'], ['coupon', 'Coupon'], ['points', 'Points'], ['custom', 'Custom']];
const RB_DELIVERY = [
  ['none', 'Show the code on screen only'],
  ['email', 'Email the message and the code'],
  ['marketing_boost', 'Brand reward delivery (Dining Advantage / RedeemVacations emails the card)'],
  ['claim_link', 'Call an integration and hand back its claim link'],
  ['webhook', 'POST the win to an integration']
];
// The stored kind for a brand-delivered reward is `marketing_boost`; the screen only ever names
// the consumer brands that issue the card: Dining Advantage (dining) / RedeemVacations (hotel).
const rbBrandForReward = (r) => {
  const n = String((r && r.name) || '').toLowerCase();
  if (n.indexOf('hotel') >= 0) return 'RedeemVacations';
  if (n.indexOf('dining') >= 0 || n.indexOf('restaurant') >= 0) return 'Dining Advantage';
  if (n.indexOf('travel') >= 0 || n.indexOf('vacation') >= 0 || n.indexOf('trip') >= 0) return 'RedeemVacations (travel incentive)';
  return 'Dining Advantage / RedeemVacations';
};
const rbDeliveryText = (r) => {
  if (r.delivery_kind === 'marketing_boost') return rbBrandForReward(r);
  const m = RB_DELIVERY.filter(k => k[0] === r.delivery_kind)[0];
  return (m ? m[1] : r.delivery_kind) + (r.integration_name ? ' → ' + r.integration_name : '');
};
const RB_STATUS = {
  awaiting_approval: 'Waiting for your approval',
  queued: 'Queued to send',
  sent: 'Sent',
  failed: 'Failed',
  suppressed: 'Not sent (suppressed)',
  denied: 'Declined',
  out_of_stock: 'Out of stock'
};

const RewardBank = () => {
  const st = viewState('reward-bank', {
    bank: null, integrations: [], tiers: [], deliveries: [], loaded: false,
    busy: '', msg: '', err: '', draft: null, threshold: '', travelCooldown: '',
    // Account-level library banks (kanban t_86868d36): pick a reward image or a saved message
    // instead of retyping / re-uploading it.
    media: [], messages: [], pickMedia: '', pickMsg: '', preview: null,
    // Travel incentives: the Marketing Boost destination catalogue for the picker (portfolio only).
    catalogue: null
  });

  // A travel reward is a marketing-boost reward whose name is a vacation/travel incentive.
  const isTravel = (d) => !!(d && d.delivery_kind === 'marketing_boost' && /travel|vacation|trip/i.test(d.name || ''));

  const load = async () => {
    try {
      const [bank, ints, dels, tiers] = await Promise.all([
        API.get('/rewards'), API.get('/rewards/integrations'),
        API.get('/rewards/deliveries'), API.get('/rewards/tiers')
      ]);
      st.bank = bank || null;
      st.integrations = (ints && ints.integrations) || [];
      st.deliveries = (dels && dels.deliveries) || [];
      st.tiers = (tiers && tiers.tiers) || [];
      if (st.bank && !st.draft) st.threshold = ((st.bank.threshold_cents || 0) / 100).toFixed(2);
      if (st.bank && !st.draft) st.travelCooldown = String(st.bank.travel_redemption_cooldown_months ?? 12);
      try { const m = await API.get('/library/media'); st.media = (m.items || []); } catch (e) { st.media = []; }
      try { const m = await API.get('/library/messages'); st.messages = (m.items || []); } catch (e) { st.messages = []; }
      try { st.catalogue = await API.get('/rewards/destinations'); } catch (e) { st.catalogue = null; }
    } catch (e) { st.err = e.message; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const blank = () => ({
    id: '', name: '', kind: 'certificate', value: '', delivery_kind: 'none',
    delivery_integration_id: '', delivery_subject: '', delivery_body: '',
    inventory_cap: '', points_price: '', auto_deliver: true, image_url: '', fee_amount: '',
    destination_label: '', destinations: []
  });

  const edit = (r) => {
    st.draft = r ? {
      id: r.id, name: r.name, kind: r.kind, value: ((r.value_cents || 0) / 100).toFixed(2),
      delivery_kind: r.delivery_kind, delivery_integration_id: r.delivery_integration_id || '',
      delivery_subject: r.delivery_subject || '', delivery_body: r.delivery_body || '',
      inventory_cap: r.inventory_cap == null ? '' : String(r.inventory_cap),
      points_price: r.points_price == null ? '' : String(r.points_price),
      auto_deliver: !!r.auto_deliver, image_url: r.image_url || '', fee_amount: r.fee_amount || '',
      destination_label: r.destination_label || '', destinations: (r.destinations || []).map(d => String(d.id))
    } : blank();
    st.msg = ''; st.err = ''; renderApp();
  };

  const saveDraft = async () => {
    const d = st.draft; if (!d) return;
    st.busy = 'save'; st.err = ''; st.msg = ''; renderApp();
    const needsIntegration = d.delivery_kind === 'claim_link' || d.delivery_kind === 'webhook';
    const body = {
      name: (d.name || '').trim(),
      kind: d.kind,
      value_cents: Math.round((Number(d.value) || 0) * 100),
      delivery_kind: d.delivery_kind,
      delivery_integration_id: needsIntegration ? (d.delivery_integration_id || '') : '',
      delivery_subject: d.delivery_subject || '',
      delivery_body: d.delivery_body || '',
      fee_amount: d.fee_amount || '',
      auto_deliver: !!d.auto_deliver,
      inventory_cap: d.inventory_cap === '' ? null : Number(d.inventory_cap),
      points_price: d.points_price === '' ? null : Number(d.points_price)
    };
    if (isTravel(d)) {
      body.destinations = d.destinations || [];
      body.destination_label = d.destination_label || '';
    }
    try {
      if (d.id) await API.patch('/rewards/' + d.id, body);
      else await API.post('/rewards', body);
      st.msg = d.id
        ? 'Reward saved — every campaign and points tier that uses it follows, with no campaign edit.'
        : 'Reward added to the bank. Point a campaign prize or a points tier at it next.';
      st.draft = null;
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  const uploadImage = async (e) => {
    const file = e.target.files && e.target.files[0];
    if (!file || !st.draft || !st.draft.id) return;
    st.busy = 'img'; st.err = ''; st.msg = ''; renderApp();
    try {
      const fd = new FormData();
      fd.append('file', file);
      await API.postForm('/rewards/' + st.draft.id + '/image', fd);
      st.msg = 'Image uploaded — it shows on the reward card and the win page.';
      await load();
      const r = (st.bank && st.bank.rewards || []).find(x => String(x.id) === String(st.draft.id));
      if (r) st.draft.image_url = r.image_url || '';
    } catch (err) { st.err = err.message; }
    st.busy = ''; renderApp();
  };

  // Pick a reward image from the account's MEDIA BANK (kanban t_86868d36): the bytes are fetched
  // from the public media URL and stored on the reward exactly like a fresh upload.
  const pickImageFromBank = async () => {
    const it = (st.media || []).find(m => String(m.id) === String(st.pickMedia));
    if (!it) { st.err = 'Pick a media-bank image first.'; renderApp(); return; }
    if (!st.draft || !st.draft.id) { st.err = 'Save the reward once, then pick its image.'; renderApp(); return; }
    st.busy = 'img'; st.err = ''; st.msg = ''; renderApp();
    try {
      const r = await fetch(window.location.origin + it.url);
      if (!r.ok) throw new Error('Could not read that media-bank image');
      const blob = await r.blob();
      const fd = new FormData();
      fd.append('file', new File([blob], (it.name || 'image') + '.png', { type: blob.type || 'image/png' }));
      await API.postForm('/rewards/' + st.draft.id + '/image', fd);
      st.msg = 'Image picked from your media bank — it shows on the reward card and the win page.';
      await load();
      const rr = (st.bank && st.bank.rewards || []).find(x => String(x.id) === String(st.draft.id));
      if (rr) st.draft.image_url = rr.image_url || '';
    } catch (err) { st.err = err.message; }
    st.busy = ''; renderApp();
  };

  // Pick a saved message from the MESSAGE BANK into the reward's subject/body.
  const pickMessage = () => {
    const it = (st.messages || []).find(m => String(m.id) === String(st.pickMsg));
    if (!it || !st.draft) { st.err = 'Pick a saved message first.'; renderApp(); return; }
    if (it.subject) st.draft.delivery_subject = it.subject;
    if (it.body) st.draft.delivery_body = it.body;
    st.msg = 'Message picked from your library — save the reward to keep it.';
    renderApp();
  };

  // Toggle one destination in a travel reward's curated set (the customer picks one of them).
  const toggleDest = (id, on) => {
    const set = new Set((st.draft && st.draft.destinations) || []);
    if (on) set.add(String(id)); else set.delete(String(id));
    st.draft.destinations = Array.from(set);
    renderApp();
  };

  const removeImage = async () => {
    if (!st.draft || !st.draft.id) return;
    st.busy = 'img'; st.err = ''; st.msg = ''; renderApp();
    try {
      await API.del('/rewards/' + st.draft.id + '/image');
      st.msg = 'Image removed — the placeholder shows until you upload one.';
      await load();
      const r = (st.bank && st.bank.rewards || []).find(x => String(x.id) === String(st.draft.id));
      if (r) st.draft.image_url = r.image_url || '';
    } catch (err) { st.err = err.message; }
    st.busy = ''; renderApp();
  };

  const test = async (r, dry) => {
    let to = '';
    if (r.delivery_kind === 'email' || r.delivery_kind === 'marketing_boost') {
      to = window.prompt(dry
        ? 'Preview the test ' + (r.delivery_kind === 'marketing_boost' ? rbBrandForReward(r) + ' card' : 'email') + ' for which email address? (Nothing is sent.)'
        : (r.delivery_kind === 'marketing_boost'
          ? 'Send the test ' + rbBrandForReward(r) + ' card to which email address?'
          : 'Send the test email to which address?'), '') || '';
      if (!dry && !to.trim()) return;
    }
    let destination_id = '';
    if (isTravel(r)) {
      const dests = (r.destinations || []);
      if (!dests.length) { st.err = 'This travel incentive has no destination set — edit it and tick one first.'; renderApp(); return; }
      const list = dests.map((d, i) => (i + 1) + ': ' + d.label).join('\n');
      const pick = window.prompt('Which destination does this test travel incentive go to?\n' + list + '\n(type the number)', '1');
      const n = parseInt(pick, 10);
      const chosen = dests[n - 1] || dests.find(d => String(d.id) === String(pick));
      if (!chosen) return;
      destination_id = String(chosen.id);
    }
    st.busy = (dry ? 'preview-' : 'test-') + r.id; st.err = ''; st.msg = ''; st.preview = null; renderApp();
    try {
      const body = {};
      if (to.trim()) body.to = to.trim();
      if (destination_id) body.destination_id = destination_id;
      if (dry) body.dry_run = true;
      const out = await API.post('/rewards/' + r.id + '/test', body);
      if (dry && out && out.dry_run) {
        st.preview = out.preview || {};
        st.msg = 'Preview only — nothing was sent.';
      } else if (out && out.ok) {
        st.msg = 'Test delivery succeeded' + (out.delivery_kind ? ' (' + (out.delivery_kind === 'marketing_boost' ? rbBrandForReward(r) : out.delivery_kind) + ')' : '')
          + (out.claim_url ? ' — claim link: ' + out.claim_url : '') + '.';
      } else {
        st.err = (out && out.message) || 'The test did not succeed.';
      }
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  /* Re-queue a FAILED delivery on the SAME row (kanban t_dac169c6): same code, same atomic claim,
   * so it can only ever be sent once. */
  const retry = async (d) => {
    st.busy = 'retry-' + d.id; st.err = ''; st.msg = ''; renderApp();
    try {
      const out = await API.post('/rewards/deliveries/' + d.id + '/retry');
      st.msg = out && out.status === 'sent'
        ? 'Retried — the reward was sent to ' + (d.recipient_email || 'the winner') + '.'
        : 'Retried — the same row is back in the queue and will try again' + ((out && out.note) ? ' (' + out.note + ')' : '') + '; it can only send once.';
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  /* Give this reward to a person by hand (kanban t_3d47ac22) — the SAME award door the contest
   * tally uses, and the same reward_deliveries row a win writes. */
  const award = async (r) => {
    const to = window.prompt('Give “' + r.name + '” to which email address? They are emailed the reward.', '') || '';
    if (!to.trim()) return;
    st.busy = 'award-' + r.id; st.err = ''; st.msg = ''; renderApp();
    try {
      const out = await awardReward(r.id, { email: to.trim() });
      st.msg = (out && out.sentence) || 'The reward was handed to the delivery queue.';
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  const toggle = async (r) => {
    st.busy = 'toggle-' + r.id; st.err = ''; st.msg = ''; renderApp();
    try {
      await API.patch('/rewards/' + r.id, { is_active: !r.is_active });
      st.msg = r.is_active
        ? 'Reward turned off — a campaign pointing at it will not deliver until it is on again.'
        : 'Reward turned on.';
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  const remove = async (r) => {
    if (!window.confirm('Delete "' + r.name + '"? A reward that was ever won is kept and only turned off, so its history stays readable.')) return;
    st.busy = 'del-' + r.id; st.err = ''; st.msg = ''; renderApp();
    try {
      const out = await API.del('/rewards/' + r.id);
      st.msg = out && out.deactivated
        ? 'That reward has history, so it was turned off instead of deleted — nothing a winner was promised disappears.'
        : 'Reward deleted.';
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  const saveThreshold = async () => {
    const cents = Math.round((Number(st.threshold) || 0) * 100);
    st.busy = 'threshold'; st.err = ''; st.msg = ''; renderApp();
    try {
      const out = await API.put('/rewards/settings', { threshold_cents: cents });
      st.msg = out.sentence || 'Saved.';
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  const saveTravelCooldown = async () => {
    const months = Math.round(Number(st.travelCooldown) || 0);
    if (months < 0) { st.err = 'Months cannot be negative — use 0 for no limit.'; renderApp(); return; }
    st.busy = 'cooldown'; st.err = ''; st.msg = ''; renderApp();
    try {
      const out = await API.put('/rewards/settings', { travel_redemption_cooldown_months: months });
      st.msg = (out && out.travel_cooldown_sentence) || 'Saved.';
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  const decide = async (d, approve) => {
    st.busy = 'dec-' + d.id; st.err = ''; st.msg = ''; renderApp();
    try {
      const out = await API.post('/rewards/deliveries/' + d.id + (approve ? '/approve' : '/deny'));
      st.msg = approve
        ? 'Approved — the same job is now ' + ((out && out.status) || 'queued') + '; it can only send once.'
        : 'Declined — nothing is sent and the winner sees that their prize is under review.';
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  const attach = async (tierId, rewardId) => {
    st.busy = 'tier-' + tierId; st.err = ''; st.msg = ''; renderApp();
    try {
      await API.post('/rewards/tiers', { tier_id: tierId, reward_id: rewardId || '' });
      st.msg = rewardId
        ? 'Points tier now pays that reward — delivery comes from the reward, not the campaign.'
        : 'Reward detached; this tier is back to its own coupon/static code delivery.';
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  const rewards = (st.bank && st.bank.rewards) || [];
  const pending = st.deliveries.filter(d => d.status === 'awaiting_approval');
  const recent = st.deliveries.slice(0, 25);

  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div>
        <h2 class="text-xl font-bold">Reward Bank</h2>
        <div class="text-xs text-gray-500 mt-1">
          ${st.bank && st.bank.account_line ? st.bank.account_line : 'Your reward bank'}
          — a reward is defined once for the account and every workspace's campaigns refer to it.
        </div>
      </div>
      <button class="btn btn-sm btn-blue" onClick=${() => edit(null)}>+ New reward</button>
    </div>

    ${st.err && html`<div class="card mb-4" style="border-left:4px solid #dc2626"><div class="text-sm text-red-600">${st.err}</div></div>`}
    ${st.msg && html`<div class="card mb-4" style="border-left:4px solid #16a34a"><div class="text-sm text-green-700">${st.msg}</div></div>`}
    ${st.preview && html`<div class="card mb-4" style="border-left:4px solid #2563eb">
      <div class="flex items-center justify-between mb-2">
        <div class="text-sm font-semibold">Test preview — nothing was sent</div>
        <button class="btn btn-sm btn-outline" onClick=${() => { st.preview = null; renderApp(); }}>Close</button>
      </div>
      <div class="text-xs text-gray-500 mb-2">
        This is exactly what a real send would go out with. Press Test delivery to send one for real.
      </div>
      <div class="text-sm"><strong>Reward:</strong> ${(st.preview.reward_name || '') + ' — ' + (st.preview.delivery_kind || '')}${st.preview.recipient ? ' → ' + st.preview.recipient : ''}</div>
      ${st.preview.subject && html`<div class="text-sm mt-2"><strong>Subject:</strong> ${st.preview.subject}</div>`}
      ${st.preview.body && html`<div class="mt-2"><div class="text-xs font-medium text-gray-500 mb-1">Message</div><pre style="white-space:pre-wrap;font-size:12px;background:#f8fafc;border:1px solid #e2e8f0;border-radius:6px;padding:8px;max-height:220px;overflow:auto">${st.preview.body}</pre></div>`}
      ${st.preview.url && html`<div class="text-sm mt-2"><strong>Posts to:</strong> <span class="text-xs">${st.preview.url}</span></div>`}
      ${st.preview.payload && html`<div class="mt-2"><div class="text-xs font-medium text-gray-500 mb-1">Payload</div><pre style="white-space:pre-wrap;font-size:12px;background:#f8fafc;border:1px solid #e2e8f0;border-radius:6px;padding:8px;max-height:220px;overflow:auto">${JSON.stringify(st.preview.payload, null, 2)}</pre></div>`}
      ${st.preview.provider_request && html`<div class="mt-2">
        <div class="text-sm"><strong>Would send a ${st.preview.provider_request.brand} card — ${st.preview.provider_request.connected ? 'key is connected' : 'no API key connected yet (a real send would be refused)'}</strong></div>
        <div class="text-xs text-gray-500 mt-1">Endpoint: ${st.preview.provider_request.endpoint}</div>
        <pre style="white-space:pre-wrap;font-size:12px;background:#f8fafc;border:1px solid #e2e8f0;border-radius:6px;padding:8px;max-height:220px;overflow:auto">${JSON.stringify(st.preview.provider_request.request, null, 2)}</pre>
      </div>`}
    </div>`}

    <div class="card mb-4">
      <div class="text-sm font-semibold mb-1">Approval before sending</div>
      <div class="text-xs text-gray-500 mb-3">
        ${st.bank ? st.bank.threshold_sentence : 'Loading…'}
        A reward worth more than this waits here until you press Approve. 0 means every reward is sent instantly.
      </div>
      <div class="flex items-end gap-3 flex-wrap">
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Approve rewards over ($)</label>
          <input class="input" style="width:140px" type="number" min="0" step="0.01"
                 value=${st.threshold} onInput=${e => { st.threshold = e.target.value; }} />
        </div>
        <button class="btn btn-sm btn-blue" disabled=${st.busy === 'threshold'} onClick=${saveThreshold}>${st.busy === 'threshold' ? 'Saving…' : 'Save threshold'}</button>
        <div class="text-xs text-gray-500">${st.bank && st.bank.pending_approvals ? st.bank.pending_approvals + ' reward(s) waiting for you below.' : 'Nothing is waiting for approval.'}</div>
      </div>
      <div class="text-xs text-gray-500 mt-2">Hotel Savings Cards: only <strong>one card per email address every 12 months</strong>. A second card to the same address is refused and reads “already received” — no stock is counted and nothing is sent. The other printed card terms (7-day activation, 18 months to travel, 30-day advance booking, 100-mile radius, one per household) are the provider’s own rules and are not checked here.</div>
    </div>

    <div class="card mb-4">
      <div class="text-sm font-semibold mb-1">Travel incentives — how often</div>
      <div class="text-xs text-gray-500 mb-3">
        ${st.bank ? st.bank.travel_cooldown_sentence : 'Loading…'}
      </div>
      <div class="flex items-end gap-3 flex-wrap">
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">One travel incentive per customer email every (months, 0 = no limit)</label>
          <input class="input" style="width:140px" type="number" min="0" step="1"
                 value=${st.travelCooldown} onInput=${e => { st.travelCooldown = e.target.value; }} />
        </div>
        <button class="btn btn-sm btn-blue" disabled=${st.busy === 'cooldown'} onClick=${saveTravelCooldown}>${st.busy === 'cooldown' ? 'Saving…' : 'Save'}</button>
      </div>
    </div>

    ${st.draft && html`<div class="card mb-4" style="border-left:4px solid #2563eb">
      <div class="text-sm font-semibold mb-3">${st.draft.id ? 'Edit reward' : 'New reward'}</div>
      <div class="grid gap-3" style="grid-template-columns:repeat(auto-fit,minmax(210px,1fr))">
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Name</label>
          <input class="input" placeholder="e.g. $50 hotel savings certificate" value=${st.draft.name}
                 onInput=${e => { st.draft.name = e.target.value; }} />
        </div>
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Kind</label>
          <select class="input" value=${st.draft.kind} onChange=${e => { st.draft.kind = e.target.value; renderApp(); }}>
            ${RB_KINDS.map(k => html`<option value=${k[0]} selected=${st.draft.kind === k[0]}>${k[1]}</option>`)}
          </select>
        </div>
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Value ($)</label>
          <input class="input" type="number" min="0" step="0.01" value=${st.draft.value}
                 onInput=${e => { st.draft.value = e.target.value; }} />
        </div>
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Points price (points to redeem, blank = not redeemable)</label>
          <input class="input" type="number" min="1" placeholder="blank" value=${st.draft.points_price}
                 onInput=${e => { st.draft.points_price = e.target.value; }} />
        </div>
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Stock across every campaign (blank = unlimited)</label>
          <input class="input" type="number" min="0" value=${st.draft.inventory_cap}
                 onInput=${e => { st.draft.inventory_cap = e.target.value; }} />
        </div>
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">How it is delivered</label>
          <select class="input" value=${st.draft.delivery_kind} onChange=${e => { st.draft.delivery_kind = e.target.value; renderApp(); }}>
            ${RB_DELIVERY.map(k => html`<option value=${k[0]} selected=${st.draft.delivery_kind === k[0]}>${k[1]}</option>`)}
          </select>
        </div>
        ${(st.draft.delivery_kind === 'claim_link' || st.draft.delivery_kind === 'webhook') && html`<div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Integration</label>
          <select class="input" value=${st.draft.delivery_integration_id} onChange=${e => { st.draft.delivery_integration_id = e.target.value; }}>
            <option value="">— pick one —</option>
            ${st.integrations.map(i => html`<option value=${i.id} selected=${st.draft.delivery_integration_id === i.id}>${i.name} (${i.provider})</option>`)}
          </select>
          ${st.integrations.length === 0 && html`<div class="text-xs text-gray-500 mt-1">No integrations yet — add one on the Integrations screen first.</div>`}
        </div>`}
      </div>
      <label class="flex items-center gap-2 text-sm mt-3">
        <input type="checkbox" checked=${st.draft.auto_deliver}
               onChange=${e => { st.draft.auto_deliver = e.target.checked; renderApp(); }} />
        Send automatically when it is under the approval threshold (untick to ALWAYS ask you first)
      </label>
      <div class="grid gap-3 mt-3" style="grid-template-columns:repeat(auto-fit,minmax(280px,1fr))">
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Email subject (optional — the account template is used when blank)</label>
          <input class="input" value=${st.draft.delivery_subject} onInput=${e => { st.draft.delivery_subject = e.target.value; }} />
        </div>
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Message (optional)</label>
          <textarea id="reward-delivery-body" class="input" rows="3" value=${st.draft.delivery_body} onInput=${e => { st.draft.delivery_body = e.target.value; }}></textarea>
          <div class="mt-1">${EmojiBtn('reward-delivery-body')}</div>
        </div>
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Fee / taxes amount (this reward's own number, shown at redemption — leave blank for none)</label>
          <input class="input" placeholder="Exact fee text shown at redemption, e.g. Taxes and Fees" value=${st.draft.fee_amount} onInput=${e => { st.draft.fee_amount = e.target.value; }} />
        </div>
      </div>
      ${isTravel(st.draft) && html`<div class="mt-3" style="border:1px solid #e2e8f0;border-radius:8px;padding:10px">
        <div class="text-xs font-semibold mb-1 text-gray-600">Complimentary stay — destination (stays)</div>
        <div>
          <label class="text-xs font-medium block mb-1 text-gray-500">Destination label (optional)</label>
          <input class="input" placeholder="e.g. Orlando resorts" value=${st.draft.destination_label || ''} onInput=${e => { st.draft.destination_label = e.target.value; }} />
        </div>
        ${st.catalogue && st.catalogue.count
          ? html`<div class="text-xs text-gray-500 mb-2 mt-2">${st.catalogue.count} destinations from Marketing Boost${st.catalogue.note ? ' · ' + st.catalogue.note : ''}. Tick every place this reward may send a winner to — the customer picks one.</div>
            <div style="max-height:240px;overflow:auto;border-top:1px solid #f1f5f9;padding-top:6px">
              ${Object.keys(st.catalogue.countries || {}).sort().map(country => html`<div class="mb-2">
                <div class="text-xs font-semibold text-gray-700" style="padding:2px 0">${country}</div>
                ${(st.catalogue.countries[country] || []).map(cd => html`<label class="flex items-center gap-2 text-sm" style="padding:2px 0">
                  <input type="checkbox" checked=${(st.draft.destinations || []).indexOf(String(cd.id)) >= 0}
                         onChange=${e => toggleDest(cd.id, e.target.checked)} />
                  <span>${cd.label}${cd.status === 'Active' ? '' : ' · inactive'}</span>
                </label>`)}
              </div>`)}
            </div>`
          : html`<div class="text-xs text-gray-500 mt-2">The destination list loads from Marketing Boost for portfolio accounts — it is unavailable right now, so you cannot change the set here.</div>`}
      </div>`}
      <div class="flex items-center gap-2 flex-wrap mt-2">
        <span class="text-xs text-gray-500">Pick a saved message:</span>
        <select class="border rounded px-2 py-1 text-xs" value=${st.pickMsg} onChange=${e => { st.pickMsg = e.target.value; renderApp(); }}>
          <option value="">Choose from your message library…</option>
          ${(st.messages || []).map(m => html`<option value=${m.id}>${m.name} (${m.kind})</option>`)}
        </select>
        <button class="btn btn-sm" disabled=${!st.pickMsg} onClick=${pickMessage}>Use message</button>
      </div>
      ${st.draft.id && html`<div class="mt-3" style="border-top:1px solid #f1f5f9;padding-top:12px">
        <label class="text-xs font-medium block mb-1 text-gray-500">Reward image — shown on the reward card and the win page</label>
        <div class="flex items-center gap-3">
          ${st.draft.image_url
            ? html`<img src=${st.draft.image_url} alt="" style="height:48px;width:48px;object-fit:cover;border-radius:8px;border:1px solid #e2e8f0" />`
            : html`<div style="height:48px;width:48px;border-radius:8px;border:1px dashed #cbd5e1;display:flex;align-items:center;justify-content:center;color:#94a3b8;font-size:20px" title="No image yet">🖼</div>`}
          <input type="file" accept="image/*" disabled=${st.busy === 'img'} onChange=${uploadImage} />
          <select class="border rounded px-2 py-1 text-xs" value=${st.pickMedia} onChange=${e => { st.pickMedia = e.target.value; renderApp(); }}>
            <option value="">…or pick from your media bank</option>
            ${(st.media || []).filter(m => m.byte_size > 0).map(m => html`<option value=${m.id}>${m.name} (${m.kind})</option>`)}
          </select>
          <button class="btn btn-sm" disabled=${st.busy === 'img' || !st.pickMedia} onClick=${pickImageFromBank}>Use image</button>
          ${st.draft.image_url && html`<button class="btn btn-sm btn-outline" disabled=${st.busy === 'img'} onClick=${removeImage}>Remove</button>`}
        </div>
        <div class="text-xs text-gray-500 mt-1">No image yet — customers see a placeholder until you upload one.</div>
      </div>`}
      <div class="flex gap-2 mt-3">
        <button class="btn btn-sm btn-blue" disabled=${st.busy === 'save'} onClick=${saveDraft}>${st.busy === 'save' ? 'Saving…' : 'Save reward'}</button>
        <button class="btn btn-sm btn-outline" onClick=${() => { st.draft = null; renderApp(); }}>Cancel</button>
      </div>
    </div>`}

    ${pending.length > 0 && html`<div class="card mb-4" style="border-left:4px solid #d97706">
      <div class="text-sm font-semibold mb-2">Waiting for your approval (${pending.length})</div>
      ${pending.map(d => html`<div class="flex items-center justify-between" style="padding:8px 0;border-bottom:1px solid #f1f5f9">
        <div class="text-sm">
          <strong>${d.reward_name}</strong> ${d.value_label}
          ${d.campaign_name ? ' — ' + d.campaign_name : ''}
          <span class="text-xs text-gray-500">code ${d.code}${d.recipient_email ? ' · ' + d.recipient_email : ''}</span>
        </div>
        <div class="flex gap-2">
          <button class="btn btn-sm btn-blue" disabled=${st.busy === 'dec-' + d.id} onClick=${() => decide(d, true)}>Approve &amp; send</button>
          <button class="btn btn-sm btn-outline" disabled=${st.busy === 'dec-' + d.id} onClick=${() => decide(d, false)}>Decline</button>
        </div>
      </div>`)}
    </div>`}

    <div class="card p-0 overflow-hidden mb-4">
      <div class="px-4 pt-4 pb-2">
        <div class="text-sm font-semibold">Rewards in this account</div>
        <div class="text-xs text-gray-500 mt-1">
          Each row is wired once. Campaigns and points tiers point at a row, so changing a reward's
          destination or message changes it everywhere, with no campaign edited.
        </div>
      </div>
      <table class="table"><thead><tr>
        <th>Reward</th><th>Value</th><th>Fee</th><th>Points</th><th>Delivery</th><th>Stock</th><th>Auto</th><th>State</th><th></th>
      </tr></thead><tbody>
        ${rewards.length === 0 && html`<tr><td colspan="9" class="text-sm text-gray-400">No rewards yet — press “+ New reward”.</td></tr>`}
        ${rewards.map(r => html`<tr>
          <td><div class="flex items-center gap-2">${r.image_url
            ? html`<img src=${r.image_url} alt="" style="height:32px;width:32px;object-fit:cover;border-radius:6px;border:1px solid #e2e8f0" />`
            : html`<div style="height:32px;width:32px;border-radius:6px;border:1px dashed #cbd5e1;display:flex;align-items:center;justify-content:center;color:#94a3b8;font-size:14px">🖼</div>`}<div><strong>${r.name}</strong><div class="text-xs text-gray-500">${r.kind}</div></div></div></td>
          <td class="text-sm">${rbMoney(r.value_cents)}</td>
          <td class="text-sm">${r.fee_amount ? r.fee_amount : '—'}</td>
          <td class="text-sm">${r.points_price == null ? '—' : r.points_price}</td>
          <td class="text-sm">${rbDeliveryText(r)}${r.destinations && r.destinations.length ? html`<div class="text-xs text-gray-500">${r.destinations.map(d => d.label).join(' · ')}</div>` : ''}</td>
          <td class="text-sm">${r.inventory_cap == null ? 'unlimited' : r.inventory_used + ' / ' + r.inventory_cap}</td>
          <td class="text-sm">${r.auto_deliver ? 'yes' : 'asks first'}</td>
          <td class="text-sm">${r.is_active ? 'on' : 'off'}</td>
          <td>
            <div class="flex gap-2 justify-end">
              <button class="btn btn-sm btn-outline" disabled=${st.busy === 'preview-' + r.id} onClick=${() => test(r, true)}>${st.busy === 'preview-' + r.id ? 'Previewing…' : 'Preview'}</button>
              <button class="btn btn-sm btn-outline" disabled=${st.busy === 'test-' + r.id} onClick=${() => test(r, false)}>${st.busy === 'test-' + r.id ? 'Testing…' : 'Test delivery'}</button>
              <button class="btn btn-sm btn-outline" disabled=${!r.is_active || st.busy === 'award-' + r.id} onClick=${() => award(r)}>${st.busy === 'award-' + r.id ? 'Giving…' : 'Award'}</button>
              <button class="btn btn-sm btn-outline" onClick=${() => edit(r)}>Edit</button>
              <button class="btn btn-sm btn-outline" disabled=${st.busy === 'toggle-' + r.id} onClick=${() => toggle(r)}>${r.is_active ? 'Turn off' : 'Turn on'}</button>
              <button class="btn btn-sm btn-red" disabled=${st.busy === 'del-' + r.id} onClick=${() => remove(r)}>Delete</button>
            </div>
          </td>
        </tr>`)}
      </tbody></table>
    </div>

    <div class="card p-0 overflow-hidden mb-4">
      <div class="px-4 pt-4 pb-2">
        <div class="text-sm font-semibold">Points tiers</div>
        <div class="text-xs text-gray-500 mt-1">
          A tier that names a reward is paid by that reward's own delivery. A tier with no reward keeps
          its old coupon or static-code behaviour — nothing already running changes.
        </div>
      </div>
      <table class="table"><thead><tr>
        <th>Campaign</th><th>Tier</th><th>Points</th><th>Reward paid</th>
      </tr></thead><tbody>
        ${st.tiers.length === 0 && html`<tr><td colspan="4" class="text-sm text-gray-400">No points tiers in this workspace yet.</td></tr>`}
        ${st.tiers.map(t => html`<tr>
          <td class="text-sm">${t.campaign_name}</td>
          <td class="text-sm">${t.name}</td>
          <td class="text-sm">${t.threshold_points}</td>
          <td><select class="input" value=${t.reward_id || ''} disabled=${st.busy === 'tier-' + t.id}
                      onChange=${e => attach(t.id, e.target.value)}>
            <option value="" selected=${!t.reward_id}>— tier's own delivery —</option>
            ${rewards.map(r => html`<option value=${r.id} selected=${String(t.reward_id) === String(r.id)}>${r.name} (${rbMoney(r.value_cents)})</option>`)}
          </select></td>
        </tr>`)}
      </tbody></table>
    </div>

    <div class="card p-0 overflow-hidden">
      <div class="px-4 pt-4 pb-2">
        <div class="text-sm font-semibold">Recent deliveries</div>
        <div class="text-xs text-gray-500 mt-1">One row per reward win. Approving flips that same row — it can never send twice.</div>
      </div>
      <table class="table"><thead><tr>
        <th>When</th><th>Reward</th><th>Campaign</th><th>Winner</th><th>Status</th><th>Code</th><th>Claim link</th><th></th>
      </tr></thead><tbody>
        ${recent.length === 0 && html`<tr><td colspan="8" class="text-sm text-gray-400">No reward has been won yet.</td></tr>`}
        ${recent.map(d => html`<tr>
          <td class="text-xs text-gray-500">${(d.created_at || '').replace('T', ' ').slice(0, 16)}</td>
          <td class="text-sm">${d.reward_name} ${d.value_label}</td>
          <td class="text-sm">${d.campaign_name || '—'}</td>
          <td class="text-sm">${d.recipient_email || '—'}</td>
          <td class="text-sm">${RB_STATUS[d.status] || d.status}${d.attempts ? html`<span class="text-xs text-gray-500"> · ${d.attempts} attempt${d.attempts === 1 ? '' : 's'}</span>` : ''}${d.last_error ? html`<div class="text-xs text-red-600">${d.last_error}</div>` : ''}</td>
          <td class="text-xs">${d.code}</td>
          <td class="text-xs">${d.claim_url ? html`<a href=${d.claim_url} target="_blank" rel="noopener">open</a>` : '—'}</td>
          <td>${d.status === 'failed' && html`<button class="btn btn-sm btn-blue" disabled=${st.busy === 'retry-' + d.id} onClick=${() => retry(d)}>${st.busy === 'retry-' + d.id ? 'Retrying…' : 'Retry'}</button>`}</td>
        </tr>`)}
      </tbody></table>
    </div>
  </div>`;
};

const RewardTerms = () => {
  const st = viewState('reward-terms', { terms: [], loaded: false, busy: '', msg: '', err: '', active: null });

  const TYPE_LABEL = {
    vacation_incentive: 'Vacation incentive (RedeemVacations)',
    dining_voucher: 'Dining vouchers (Dining Advantage)',
    hotel_savings_card: 'Hotel savings card'
  };

  const load = async () => {
    try {
      const t = await API.get('/rewards/terms');
      st.terms = (t && t.terms) || [];
      if (st.active && !st.terms.some(x => x.terms.reward_type === st.active)) st.active = null;
      if (!st.active && st.terms.length) st.active = st.terms[0].terms.reward_type;
    } catch (e) { st.err = e.message; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const cur = () => st.terms.find(x => x.terms.reward_type === st.active) || null;

  const save = async () => {
    const a = cur(); if (!a) return;
    st.busy = 'save'; st.err = ''; st.msg = ''; renderApp();
    const t = a.terms;
    const body = {
      title: t.title, short_block: t.short_block, fee_line: t.fee_line, fee_amount: t.fee_amount,
      full_terms: t.full_terms, acknowledgement: t.acknowledgement,
      requires_acknowledgement: !!t.requires_acknowledgement, is_active: !!t.is_active,
      faqs: (a.faqs || []).map(f => ({ question: f.question, answer: f.answer }))
    };
    try {
      await API.put('/rewards/terms/' + t.reward_type, body);
      st.msg = 'Saved — the result page and the emails now use this text, with no deploy.';
      await load();
    } catch (e) { st.err = e.message; }
    st.busy = ''; renderApp();
  };

  const addFaq = () => { const a = cur(); if (a) { a.faqs = a.faqs || []; a.faqs.push({ question: '', answer: '' }); renderApp(); } };
  const dropFaq = (i) => { const a = cur(); if (a) { a.faqs.splice(i, 1); renderApp(); } };

  const a = cur();
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div>
        <h2 class="text-xl font-bold">Reward terms & FAQ</h2>
        <div class="text-xs text-gray-500 mt-1">
          Customer-facing text, served from the database and shown on the result page and in the reward email.
          It must never name the provider — use the fulfiler names RedeemVacations and Dining Advantage.
        </div>
      </div>
    </div>

    ${st.err && html`<div class="card mb-4" style="border-left:4px solid #dc2626"><div class="text-sm text-red-600">${st.err}</div></div>`}
    ${st.msg && html`<div class="card mb-4" style="border-left:4px solid #16a34a"><div class="text-sm text-green-700">${st.msg}</div></div>`}

    <div class="card mb-4">
      <label class="text-xs font-medium block mb-1 text-gray-500">Reward type</label>
      <select class="input" style="max-width:420px" value=${st.active || ''} onChange=${e => { st.active = e.target.value; st.msg = ''; renderApp(); }}>
        ${st.terms.map(x => html`<option value=${x.terms.reward_type} selected=${st.active === x.terms.reward_type}>${TYPE_LABEL[x.terms.reward_type] || x.terms.reward_type}</option>`)}
      </select>
    </div>

    ${!a && html`<div class="card"><div class="text-sm text-gray-400">Nothing to edit — the terms rows are seeded by migration and should always be present.</div></div>`}
    ${a && html`<div>
      <div class="card mb-4" style="border-left:4px solid #2563eb">
        <div class="text-sm font-semibold mb-3">${TYPE_LABEL[a.terms.reward_type] || a.terms.reward_type}</div>
        <div class="grid gap-3" style="grid-template-columns:repeat(auto-fit,minmax(240px,1fr))">
          <div>
            <label class="text-xs font-medium block mb-1 text-gray-500">Title</label>
            <input class="input" value=${a.terms.title} onInput=${e => { a.terms.title = e.target.value; }} />
          </div>
          <div>
            <label class="text-xs font-medium block mb-1 text-gray-500">Activation-fee rule (in words — never a fixed number)</label>
            <input class="input" value=${a.terms.fee_line} onInput=${e => { a.terms.fee_line = e.target.value; }} />
          </div>
        </div>
        <div class="grid gap-3 mt-3">
          <div>
            <label class="text-xs font-medium block mb-1 text-gray-500">Short block — always visible before the claim</label>
            <textarea class="input" rows="3" value=${a.terms.short_block} onInput=${e => { a.terms.short_block = e.target.value; }}></textarea>
          </div>
          <div>
            <label class="text-xs font-medium block mb-1 text-gray-500">Full terms — behind the “Terms” link and in the email</label>
            <textarea class="input" rows="10" value=${a.terms.full_terms} onInput=${e => { a.terms.full_terms = e.target.value; }}></textarea>
          </div>
          <div>
            <label class="text-xs font-medium block mb-1 text-gray-500">Acknowledgement — the tick the claimant must accept (claim refused without it)</label>
            <textarea class="input" rows="2" value=${a.terms.acknowledgement} onInput=${e => { a.terms.acknowledgement = e.target.value; }}></textarea>
          </div>
        </div>
        <label class="flex items-center gap-2 text-sm mt-3">
          <input type="checkbox" checked=${!!a.terms.requires_acknowledgement}
                 onChange=${e => { a.terms.requires_acknowledgement = e.target.checked; renderApp(); }} />
          Require the acknowledgement tick before the claim is accepted (vacation incentive only)
        </label>
        <label class="flex items-center gap-2 text-sm mt-2">
          <input type="checkbox" checked=${!!a.terms.is_active}
                 onChange=${e => { a.terms.is_active = e.target.checked; renderApp(); }} />
          Active (untick to hide this type's terms everywhere)
        </label>
      </div>

      <div class="card mb-4">
        <div class="flex items-center justify-between mb-2">
          <div class="text-sm font-semibold">FAQ</div>
          <button class="btn btn-sm btn-outline" onClick=${addFaq}>+ Add question</button>
        </div>
        <div class="text-xs text-gray-500 mb-3">Shown under the terms on the result page. Only keep customer-facing questions; anything that names the provider must be rewritten or dropped.</div>
        ${(a.faqs || []).length === 0 && html`<div class="text-sm text-gray-400">No FAQ rows for this type.</div>`}
        ${(a.faqs || []).map((f, i) => html`<div class="grid gap-2 mb-3" style="grid-template-columns:1fr 2fr auto">
          <input class="input" placeholder="Question" value=${f.question} onInput=${e => { f.question = e.target.value; }} />
          <textarea class="input" rows="2" placeholder="Answer" value=${f.answer} onInput=${e => { f.answer = e.target.value; }}></textarea>
          <button class="btn btn-sm btn-outline" onClick=${() => dropFaq(i)}>Remove</button>
        </div>`)}
      </div>

      <div class="flex gap-2 mb-4">
        <button class="btn btn-sm btn-blue" disabled=${st.busy === 'save'} onClick=${save}>${st.busy === 'save' ? 'Saving…' : 'Save terms & FAQ'}</button>
      </div>
    </div>`}
  </div>`;
};

register({
  nav: [
  {
    "order": 8,
    "id": "viral",
    "label": "Actions & Codes",
    "icon": "\u26a1"
  },
  {
    "order": 9,
    "id": "promo-codes",
    "label": "Promo Codes",
    "icon": "\ud83c\udf9f"
  },
  {
    "order": 10,
    "id": "loyalty-secret-codes",
    "label": "Loyalty Secret Codes",
    "icon": "\ud83d\udc8e",
    "adminOnly": true
  },
  {
    "order": 10.5,
    "id": "reward-bank",
    "label": "Reward Bank",
    "icon": "\ud83c\udfe6"
  },
  {
    "order": 10.6,
    "id": "reward-terms",
    "label": "Reward Terms & FAQ",
    "icon": "\ud83d\udcdc"
  },
  {
    "order": 11,
    "id": "prizes",
    "label": "Prize Pools",
    "icon": "\ud83c\udf81"
  },
  {
    "order": 12,
    "id": "wins",
    "label": "Wins & Redemptions",
    "icon": "\ud83c\udfc6"
  },
  {
    "order": 13,
    "id": "entries",
    "label": "Entries & Answers",
    "icon": "\ud83d\udcdd"
  },
  {
    "order": 37,
    "id": "offers",
    "label": "Offers",
    "icon": "\ud83c\udf9f"
  }
],
  views: { 'reward-bank': RewardBank, 'reward-terms': RewardTerms, 'viral': ViralActions, 'promo-codes': PromoCodes, 'loyalty-secret-codes': LoyaltySecretCodes, 'prizes': PrizePools, 'wins': WinsRedemptions, 'entries': EntriesAnswers, 'offers': Offers },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "reward-bank": { title: "Reward Bank", desc: "Each reward is defined once for this account \u2014 every workspace inside it shares the bank \u2014 its name, value, how much stock exists and HOW it is delivered. Campaigns and points tiers point at a reward, so you wire and test the delivery once and every campaign follows; editing a campaign can never break a reward. Press Award on a row to give that reward to any email address by hand \u2014 a contest winner or anyone you choose \u2014 through the same delivery queue, stock count and approval rule as a win.", actions: ["Add a reward and choose how it is delivered", "Set the exact fee the customer sees at redemption \u2014 the Fee column on each row", "Press Preview to see what a test would send without sending anything", "Press Test delivery to send one for real", "Press Retry on a failed delivery to put the same row back in the queue", "Press Award to give this reward to a person by email", "Set the amount over which a reward needs your approval", "Approve or decline a reward that is waiting"] , guideHref: '/admin-guide.html#reward-bank' },
  "reward-terms": { title: "Reward Terms & FAQ", desc: "The customer-facing legal text for each reward type \u2014 the always-visible block, the activation-fee line, the full terms behind the Terms link, the acknowledgement a vacation-incentive claimant must tick, and the FAQ shown under the terms. It is served from the database, so an edit here reaches the result page and the reward email with no deploy. It must never name the provider \u2014 use the fulfiler names RedeemVacations and Dining Advantage.", actions: ["Pick a reward type", "Edit the terms, fee line and acknowledgement", "Add or remove FAQ questions", "Save \u2014 the result page and emails use the new text immediately"] , guideHref: '/admin-guide.html#reward-terms' },
  "prizes": { title: "Prize Pools", desc: "The prizes your campaigns can award, and how many of each are left.", actions: ["Add a prize", "Set how many are available"] , guideHref: '/admin-guide.html#prizes' },
  "wins": { title: "Wins & Redemptions", desc: "Everyone who has won a prize in a campaign, with the redemption code they were shown and whether you have honoured it yet.", actions: ["Pick a campaign", "Read the code the winner was shown", "Mark a win redeemed when you hand the prize over"] , guideHref: '/admin-guide.html#wins' },
  "entries": { title: "Entries & Answers", desc: "The raw record of play, one row per entry: when it was made, who made it, what the result was and its delivery state. This is the row to check when an entry is disputed, rather than the summary counts.", actions: ["Find an entry", "Check its result and delivery state"] , guideHref: '/admin-guide.html#entries' },
  "offers": { title: "Offers", desc: "The offers you can hand out \u2014 each one's name, its discount, any cap on it and whether it is active. Deactivating stops an offer being handed out without deleting its history, and reactivating brings it back.", actions: ["Add an offer", "Edit one", "Deactivate it, or reactivate it later"] , guideHref: '/admin-guide.html#offers' },
  "viral": { title: "Viral Actions", desc: "The share actions that earn a member extra entries \u2014 a social share, a review, a friend invited \u2014 each with its own reward and its own daily or total cap. The lifecycle messages (halfway boost, 24-hour last chance, wrap-up) are scheduled from the campaign's closing date set here.", actions: ["Add a viral action and its reward", "Cap how often it can be claimed", "Set a campaign's closing date so the lifecycle messages can be scheduled", "Queue the messages that are due"] , guideHref: '/admin-guide.html#viral' },
  "promo-codes": { title: "Promo Codes", desc: "The codes a customer types to enter a campaign or claim an offer: what each one is worth, how many times it may be used and whether it is still live. A code at its limit stops being accepted without being deleted, and its history stays readable.", actions: ["Create a code", "Set its value and use limit", "Deactivate a code without deleting it"] , guideHref: '/admin-guide.html#promo-codes' },
  "loyalty-secret-codes": { title: "Loyalty Secret Codes", desc: "The codes a loyalty member types on the check-in page to collect points \u2014 printed on a receipt or read out at the till. Each code carries its own points and its own use limit, and deleting one stops it being accepted while the points already paid stay in the journal.", actions: ["Create a code and set its points", "Print or hand it out", "Delete a code that should stop working"] , guideHref: '/admin-guide.html#loyalty-secret-codes' }
});
