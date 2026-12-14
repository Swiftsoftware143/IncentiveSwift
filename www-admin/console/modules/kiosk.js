/* IncentiveSwift admin console — module `kiosk` (the Tablets screen).
 *
 * Screens owned here: kiosk. Deleting this file and its import line in ../app.js removes exactly
 * this screen, its state and the API calls it makes — and nothing else.
 *
 * WHAT IT DOES (kanban t_3afd8d6a). A tablet in a shop plays ONE campaign on the BUSINESS'S
 * device. The tablet shows a 6-character code; the owner types it here against a campaign and the
 * tablet is bound. From then on this screen is where the owner:
 *   - sees every paired tablet, what it is showing, how many plays it took today and when it was last seen;
 *   - re-points a tablet at another campaign (nothing about the old campaign's data moves);
 *   - switches a campaign's TABLET experience on or off without pausing it for phones and embeds;
 *   - disconnects a tablet for good (its token stops working on its next call).
 *
 * THE THREE SWITCHES, and what each one really does — the copy on screen says this too:
 *   Campaign Active/Paused  the campaign itself. Paused refuses EVERY surface.
 *   Tablets on / off        this campaign, on tablets only (`campaigns.kiosk_enabled`).
 *   Disconnect tablet       that one device. The campaign and all its data are untouched.
 * None of the three ever deletes an entry, a lead or a result.
 */
import { API, html, renderApp, viewState, register } from '../core.js';

const fmtWhen = (iso) => {
  if (!iso) return 'never';
  try {
    const d = new Date(iso);
    const mins = Math.round((Date.now() - d.getTime()) / 60000);
    if (mins < 1) return 'just now';
    if (mins < 60) return mins + ' min ago';
    if (mins < 1440) return Math.round(mins / 60) + ' h ago';
    return d.toLocaleDateString();
  } catch (_) { return iso; }
};

const KioskView = () => {
  const st = viewState('kiosk', {
    devices: [], campaigns: [], loaded: false, busy: '',
    code: '', name: '', campaignId: '', msg: null,
  });

  const load = async () => {
    try {
      const [d, c] = await Promise.all([API.get('/kiosk/devices'), API.get('/kiosk/campaigns')]);
      st.devices = (d && d.devices) || [];
      st.campaigns = (c && c.campaigns) || [];
      st.loaded = true;
      if (!st.campaignId) {
        const first = st.campaigns.filter(x => x.status === 'active')[0] || st.campaigns[0];
        if (first) st.campaignId = first.id;
      }
    } catch (e) { st.msg = { kind: 'err', text: e.message }; }
    renderApp();
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const pair = async () => {
    const code = (st.code || '').trim().toUpperCase();
    if (code.length !== 6) { st.msg = { kind: 'err', text: 'Type the 6-character code the tablet is showing.' }; return renderApp(); }
    st.busy = 'pair'; renderApp();
    try {
      await API.post('/kiosk/claim', { code, campaign_id: st.campaignId || null, name: (st.name || '').trim() || null });
      st.msg = { kind: 'ok', text: 'Tablet connected. It will pick up the campaign within a few seconds — no refresh needed on the tablet.' };
      st.code = ''; st.name = ''; st.busy = '';
      await load();
    } catch (e) { st.busy = ''; st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const repoint = async (dev, campaign_id) => {
    st.busy = dev.id; renderApp();
    try {
      await API.put('/kiosk/devices/' + dev.id, { campaign_id: campaign_id || '' });
      st.msg = { kind: 'ok', text: 'Tablet re-pointed. Nothing from the previous campaign was removed — its entries and results stay where they are.' };
      await load();
    } catch (e) { st.busy = ''; st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const rename = async (dev, name) => {
    try {
      await API.put('/kiosk/devices/' + dev.id, { name });
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const disconnect = async (dev) => {
    if (!window.confirm('Disconnect "' + (dev.name || 'this tablet') + '"?\n\nThe tablet stops working on its next check-in. The campaign, its entries, leads and results are NOT touched — only this device loses access.')) return;
    st.busy = dev.id; renderApp();
    try {
      await API.del('/kiosk/devices/' + dev.id);
      st.msg = { kind: 'ok', text: 'Tablet disconnected. Its code and token no longer work.' };
      await load();
    } catch (e) { st.busy = ''; st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const toggleTablets = async (camp) => {
    st.busy = 'c:' + camp.id; renderApp();
    try {
      const next = !camp.kiosk_enabled;
      await API.put('/kiosk/campaigns/' + camp.id, { kiosk_enabled: next });
      st.msg = {
        kind: 'ok',
        text: next
          ? 'Tablets can play "' + camp.name + '" again. Its entries and results were never touched.'
          : 'Tablets now show "Not available right now" for "' + camp.name + '". Its entries, leads and results stay and stay reportable.',
      };
      await load();
    } catch (e) { st.busy = ''; st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const pill = (s) => {
    const map = { active: 'bg-green-100 text-green-700', paused: 'bg-amber-100 text-amber-800', draft: 'bg-gray-100 text-gray-600' };
    return html`<span class="text-xs px-2 py-0.5 rounded-full ${map[s] || 'bg-gray-100 text-gray-600'}">${s === 'active' ? 'Active' : s === 'paused' ? 'Paused' : 'Draft'}</span>`;
  };

  const deviceUrl = (camp) => camp.surface_url || ('https://app.incentiveswift.com/surface/' + camp.path);

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div>
        <h2 class="text-xl font-bold">Tablets (kiosk mode)</h2>
        <p class="text-sm text-gray-500">A tablet in your shop plays one campaign on your own device. Open the tablet address below on the tablet, then type the 6-character code it shows here.</p>
      </div>
      <button class="btn btn-sm" onClick=${load}>Refresh</button>
    </div>

    ${st.msg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${st.msg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${st.msg.text}</div>` : null}

    <div class="grid grid-cols-1 lg:grid-cols-3 gap-4">
      <!-- PAIR A TABLET -->
      <div class="card p-4">
        <h3 class="font-semibold mb-2">Connect a tablet</h3>
        <ol class="text-xs text-gray-500 mb-3 list-decimal pl-4 space-y-1">
          <li>On the tablet, open the campaign's tablet address.</li>
          <li>The tablet shows a 6-character code.</li>
          <li>Type that code here and pick the campaign it should show.</li>
        </ol>
        <label class="text-xs text-gray-500 block mb-2">Code on the tablet
          <input class="border rounded px-2 py-1.5 text-lg font-mono tracking-widest w-full uppercase" maxlength="6"
                 value=${st.code} onInput=${e => { st.code = e.target.value; }} placeholder="ABC123" />
        </label>
        <label class="text-xs text-gray-500 block mb-2">Name this tablet (optional)
          <input class="border rounded px-2 py-1.5 text-sm w-full" value=${st.name}
                 onInput=${e => { st.name = e.target.value; }} placeholder="Front counter" />
        </label>
        <label class="text-xs text-gray-500 block mb-3">This tablet shows
          <select class="border rounded px-2 py-1.5 text-sm w-full" value=${st.campaignId} onChange=${e => { st.campaignId = e.target.value; }}>
            ${st.campaigns.map(c => html`<option value=${c.id}>${c.name}${c.status !== 'active' ? ' (' + c.status + ')' : ''}</option>`)}
          </select>
        </label>
        <button class="btn w-full" disabled=${st.busy === 'pair' || !st.campaigns.length} onClick=${pair}>
          ${st.busy === 'pair' ? 'Connecting…' : 'Connect this tablet'}
        </button>
        ${!st.campaigns.length ? html`<p class="text-xs text-amber-700 mt-2">Create a campaign first — a tablet must show something.</p>` : null}
      </div>

      <!-- CAMPAIGNS AND THEIR TABLET SWITCH -->
      <div class="card p-4 lg:col-span-2">
        <h3 class="font-semibold mb-1">Which campaigns may play on tablets</h3>
        <p class="text-xs text-gray-500 mb-3">Turning tablets off for a campaign keeps it live everywhere else (phone links, embeds, full pages) and keeps every entry it already collected. Pausing the campaign itself is a separate switch and stops every surface.</p>
        ${!st.campaigns.length ? html`<p class="text-sm text-gray-500">No campaigns yet.</p>` : html`
        <div class="divide-y">
          ${st.campaigns.map(c => html`<div class="flex items-center justify-between gap-2 py-2 flex-wrap">
            <div class="min-w-0">
              <div class="font-medium truncate">${c.name} ${pill(c.status)}</div>
              <a class="text-xs underline text-gray-500 truncate" href=${deviceUrl(c)} target="_blank" rel="noopener">${deviceUrl(c)}</a>
              ${c.custom_surface_url && c.custom_surface_url !== c.surface_url ? html`<div class="text-xs text-gray-400 truncate">on your domain: <a class="underline" href=${c.custom_surface_url} target="_blank" rel="noopener">${c.custom_surface_url}</a></div>` : null}
            </div>
            <div class="flex items-center gap-2">
              <span class="text-xs ${c.kiosk_enabled ? 'text-green-700' : 'text-gray-500'}">Tablets ${c.kiosk_enabled ? 'on' : 'off'}</span>
              <button class="btn btn-sm ${c.kiosk_enabled ? 'btn-secondary' : ''}" disabled=${st.busy === 'c:' + c.id} onClick=${() => toggleTablets(c)}>
                ${st.busy === 'c:' + c.id ? '…' : c.kiosk_enabled ? 'Turn tablets off' : 'Turn tablets on'}
              </button>
            </div>
          </div>`)}
        </div>`}
      </div>
    </div>

    <!-- PAIRED TABLETS -->
    <div class="card p-4 mt-4">
      <h3 class="font-semibold mb-2">Your tablets</h3>
      ${!st.devices.length ? html`<p class="text-sm text-gray-500">No tablets connected yet. Pair one above.</p>` : html`
      <div class="overflow-x-auto">
        <table class="w-full text-sm">
          <thead class="text-xs text-gray-500 text-left">
            <tr>
              <th class="py-2 pr-3">Tablet</th>
              <th class="py-2 pr-3">Showing</th>
              <th class="py-2 pr-3">Plays today</th>
              <th class="py-2 pr-3">Plays total</th>
              <th class="py-2 pr-3">Last seen</th>
              <th class="py-2"></th>
            </tr>
          </thead>
          <tbody>
            ${st.devices.map(dev => html`<tr class="border-t align-top">
              <td class="py-2 pr-3">
                <input class="border rounded px-2 py-1 text-sm w-40" value=${dev.name || ''}
                       onBlur=${e => rename(dev, e.target.value)} title="Rename on blur" />
                <div class="text-xs text-gray-400 font-mono">${dev.token_hint || ''}</div>
                ${dev.status !== 'paired' ? html`<div class="text-xs text-amber-700">Not paired yet</div>` : null}
              </td>
              <td class="py-2 pr-3">
                <select class="border rounded px-2 py-1 text-sm" value=${dev.campaign_id || ''} onChange=${e => repoint(dev, e.target.value)}>
                  <option value="">Not connected</option>
                  ${st.campaigns.map(c => html`<option value=${c.id}>${c.name}${c.status !== 'active' ? ' (' + c.status + ')' : ''}</option>`)}
                </select>
                ${dev.campaign_name ? html`<div class="text-xs text-gray-500 mt-1">${dev.campaign_name}${dev.campaign_status && dev.campaign_status !== 'active' ? ' — campaign paused' : ''}</div>` : null}
              </td>
              <td class="py-2 pr-3 font-semibold">${dev.plays_today || 0}</td>
              <td class="py-2 pr-3">${dev.plays_total || 0}</td>
              <td class="py-2 pr-3 text-xs text-gray-500">${fmtWhen(dev.last_seen_at)}</td>
              <td class="py-2 text-right">
                <button class="text-xs text-red-600 underline" disabled=${st.busy === dev.id} onClick=${() => disconnect(dev)}>Disconnect</button>
              </td>
            </tr>`)}
          </tbody>
        </table>
      </div>`}
    </div>
  </div>`;
};

register({
  nav: [{ id: 'kiosk', label: 'Tablets', icon: '📱', order: 27 }],
  views: { kiosk: KioskView },
});

/* Inline guide: the widget opens this on the Tablets screen (every screen carries one). */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  'kiosk': {
    title: 'Tablets (kiosk mode)',
    desc: 'Put a tablet on the counter and let customers play on YOUR device instead of their phones. The tablet is locked to one campaign at a time and shows a short code; type that code here to connect it. Plays are saved on the tablet first, so a dropped connection never loses an entry — it syncs when the tablet is back online.',
    actions: ['Open the campaign\'s tablet address on the tablet', 'Type the 6-character code here and pick the campaign', 'Use "Turn tablets off" to stop a campaign on tablets without pausing it anywhere else'],
    guideHref: '/admin-guide.html#tablets',
  },
});

export { KioskView };
