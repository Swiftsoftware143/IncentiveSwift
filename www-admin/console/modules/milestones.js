/* IncentiveSwift admin console — module `milestones`.
 *
 * Screens owned here: milestones (points milestones per campaign).
 * Deleting this file and its import line in ../app.js removes exactly this screen,
 * its state and the API calls it makes — and nothing else.
 *
 * WHY: `GET/POST/PUT/DELETE /api/v1/campaigns/:slug/milestones` existed with NO screen (UI-coverage
 * audit) — a threshold, its action and its achieved rows could only be managed with curl. This is
 * the screen. The actions it can configure are the ones the engine fires
 * (`mechanics::milestone_engine`: award_coupon, bonus_entry, fire_webhook, send_email).
 *
 * The email action sends through the workspace's OWN mail server only (Settings → Email); with none
 * connected the achieved row records the refusal in words instead of riding the platform sender.
 */
import { API, html, renderApp, viewState, register } from '../core.js';

const ACTIONS = [
  { id: 'send_email', label: 'Email the contact', hint: 'Subject and message. {{first_name}}, {{name}}, {{campaign}}, {{milestone}}, {{points}} are filled in.' },
  { id: 'award_coupon', label: 'Award a coupon', hint: 'A coupon code is written as a win for the contact.' },
  { id: 'bonus_entry', label: 'Give bonus entries', hint: 'How many extra entries the contact gets.' },
  { id: 'fire_webhook', label: 'Fire a webhook', hint: 'POSTs the milestone event to this URL.' },
];

const MilestonesView = () => {
  const blank = () => ({ id: null, name: '', description: '', points_required: 100, action_type: 'send_email', subject: '', body: '', url: '', value: 0, spin_count: 1, is_repeatable: false, cooldown_hours: 0 });
  const st = viewState('milestones', { campaigns: [], slug: '', list: [], achieved: [], f: blank(), msg: null, loaded: false, busy: false });

  const load = async () => {
    try {
      const d = await API.get('/campaigns');
      st.campaigns = (d && (d.campaigns || d)) || [];
      if (!st.slug && st.campaigns[0]) st.slug = st.campaigns[0].slug;
      st.loaded = true;
      if (st.slug) await loadOne();
      else renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const loadOne = async () => {
    try {
      const d = await API.get('/campaigns/' + encodeURIComponent(st.slug) + '/milestones');
      st.list = (d && d.milestones) || [];
      try {
        const a = await API.get('/campaigns/' + encodeURIComponent(st.slug) + '/milestones/achieved');
        st.achieved = ((a && a.achieved) || []).slice(0, 20);
      } catch (e) { st.achieved = []; }
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const pick = (m) => {
    const c = (m && m.action_config) || {};
    st.f = {
      id: m.id, name: m.name || '', description: m.description || '',
      points_required: m.points_required || 0, action_type: m.action_type || 'send_email',
      subject: c.subject || '', body: c.body || '', url: c.url || '',
      value: c.value || 0, spin_count: c.spin_count || 1,
      is_repeatable: !!m.is_repeatable, cooldown_hours: m.cooldown_hours || 0,
    };
    st.msg = null;
    renderApp();
  };

  const save = async () => {
    const f = st.f;
    if (!String(f.name || '').trim()) { st.msg = { kind: 'err', text: 'Give the milestone a name.' }; renderApp(); return; }
    const cfg = f.action_type === 'send_email'
      ? { subject: f.subject || '', body: f.body || '' }
      : f.action_type === 'fire_webhook'
        ? { url: f.url || '' }
        : f.action_type === 'award_coupon'
          ? { value: Number(f.value) || 0 }
          : { spin_count: Number(f.spin_count) || 1 };
    const body = {
      name: String(f.name).trim(),
      description: f.description || null,
      points_required: Number(f.points_required) || 0,
      action_type: f.action_type,
      action_config: cfg,
      is_repeatable: !!f.is_repeatable,
      cooldown_hours: Number(f.cooldown_hours) || 0,
    };
    st.busy = true; renderApp();
    try {
      if (f.id) await API.put('/campaigns/' + encodeURIComponent(st.slug) + '/milestones/' + f.id, body);
      else await API.post('/campaigns/' + encodeURIComponent(st.slug) + '/milestones', body);
      st.msg = { kind: 'ok', text: f.id ? 'Milestone saved.' : 'Milestone created.' };
      st.f = blank();
      await loadOne();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; }
    st.busy = false; renderApp();
  };

  const del = async (m) => {
    if (!confirm('Delete the milestone "' + (m.name || '') + '"? Achieved rows already recorded stay.')) return;
    try {
      await API.del('/campaigns/' + encodeURIComponent(st.slug) + '/milestones/' + m.id);
      st.msg = { kind: 'ok', text: 'Milestone deleted.' };
      await loadOne();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const toggle = async (m) => {
    try {
      await API.put('/campaigns/' + encodeURIComponent(st.slug) + '/milestones/' + m.id, { is_active: !m.is_active });
      await loadOne();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  const act = ACTIONS.find(a => a.id === st.f.action_type) || ACTIONS[0];

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div>
        <h2 class="text-xl font-bold">Milestones</h2>
        <p class="text-sm text-gray-500">When a contact crosses a points threshold, the action here fires once — a coupon, bonus entries, a webhook or an email from your own mail server.</p>
      </div>
      <select class="border rounded px-3 py-1.5 text-sm" value=${st.slug} onChange=${e => { st.slug = e.target.value; loadOne(); }}>
        ${(st.campaigns || []).map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>
    ${st.msg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${st.msg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${st.msg.text}</div>` : null}

    <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
      <div class="card p-4">
        <h3 class="font-semibold mb-2">Milestones on this campaign</h3>
        ${(st.list || []).length === 0
          ? html`<div class="text-sm text-gray-500 py-4">No milestones yet — add one on the right.</div>`
          : html`<div class="space-y-2">${st.list.map(m => html`<div class="border rounded p-3 flex items-start justify-between gap-3" data-milestone-row=${m.id}>
              <div>
                <div class="font-medium">${m.name} <span class="text-xs text-gray-500">at ${m.points_required} points</span>
                  <span class="badge ${m.is_active ? 'badge-green' : 'badge-yellow'} ml-1">${m.is_active ? 'active' : 'paused'}</span></div>
                <div class="text-xs text-gray-500">${(ACTIONS.find(a => a.id === m.action_type) || {}).label || m.action_type}${m.is_repeatable ? ' · repeatable' : ''}</div>
              </div>
              <div class="flex gap-3 shrink-0 text-sm">
                <button class="text-blue-600" onClick=${() => pick(m)}>Edit</button>
                <button class="text-gray-600" onClick=${() => toggle(m)}>${m.is_active ? 'Pause' : 'Resume'}</button>
                <button class="text-red-600" onClick=${() => del(m)}>Delete</button>
              </div>
            </div>`)}</div>`}
      </div>

      <div class="card p-4">
        <h3 class="font-semibold mb-2">${st.f.id ? 'Edit milestone' : 'Add a milestone'}</h3>
        <div class="grid grid-cols-2 gap-2">
          <label class="text-xs text-gray-500 col-span-2">Name<input class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.name} onInput=${e => st.f.name = e.target.value} placeholder="e.g. Gold status at 500 points" /></label>
          <label class="text-xs text-gray-500 col-span-2">Description (optional)<input class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.description} onInput=${e => st.f.description = e.target.value} /></label>
          <label class="text-xs text-gray-500">Points required<input type="number" class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.points_required} onInput=${e => st.f.points_required = e.target.value} /></label>
          <label class="text-xs text-gray-500">Action
            <select class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.action_type} onChange=${e => { st.f.action_type = e.target.value; renderApp(); }}>
              ${ACTIONS.map(a => html`<option value=${a.id}>${a.label}</option>`)}
            </select>
          </label>
          <div class="text-xs text-gray-500 col-span-2">${act.hint}</div>
          ${st.f.action_type === 'send_email' ? html`
            <label class="text-xs text-gray-500 col-span-2">Subject<input class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.subject} onInput=${e => st.f.subject = e.target.value} placeholder="You reached {{milestone}}!" /></label>
            <label class="text-xs text-gray-500 col-span-2">Message (plain text)<textarea class="border rounded px-2 py-1.5 text-sm w-full h-24" value=${st.f.body} onInput=${e => st.f.body = e.target.value} placeholder="Hi {{first_name}}, you just reached {{milestone}} on {{campaign}}."></textarea></label>` : null}
          ${st.f.action_type === 'fire_webhook' ? html`
            <label class="text-xs text-gray-500 col-span-2">Webhook URL<input class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.url} onInput=${e => st.f.url = e.target.value} placeholder="https://example.com/hook" /></label>` : null}
          ${st.f.action_type === 'award_coupon' ? html`
            <label class="text-xs text-gray-500">Coupon value (cents)<input type="number" class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.value} onInput=${e => st.f.value = e.target.value} /></label>` : null}
          ${st.f.action_type === 'bonus_entry' ? html`
            <label class="text-xs text-gray-500">Bonus entries<input type="number" class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.spin_count} onInput=${e => st.f.spin_count = e.target.value} /></label>` : null}
          <label class="text-sm flex items-center gap-2 col-span-2"><input type="checkbox" checked=${st.f.is_repeatable} onChange=${e => st.f.is_repeatable = e.target.checked} /> Repeatable (fires again after the cooldown)</label>
          ${st.f.is_repeatable ? html`<label class="text-xs text-gray-500">Cooldown (hours)<input type="number" class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.cooldown_hours} onInput=${e => st.f.cooldown_hours = e.target.value} /></label>` : null}
        </div>
        <div class="flex gap-2 mt-3">
          <button class="btn btn-sm" onClick=${save} disabled=${st.busy}>${st.busy ? 'Saving…' : (st.f.id ? 'Save changes' : 'Add milestone')}</button>
          ${st.f.id ? html`<button class="btn btn-sm" style="background:0 0;border:1px solid #cbd5e1;color:#475569" onClick=${() => { st.f = blank(); renderApp(); }}>Cancel</button>` : null}
        </div>
      </div>
    </div>

    ${(st.achieved || []).length ? html`<div class="card p-4 mt-4">
      <h3 class="font-semibold mb-2">Recently reached</h3>
      <div class="space-y-1 text-sm">
        ${st.achieved.map(a => html`<div class="flex justify-between gap-3" data-achieved-row=${a.id}>
          <span>${(st.list.find(m => m.id === a.milestone_id) || {}).name || 'Milestone'}</span>
          <span class="text-gray-500">${new Date(a.achieved_at).toLocaleString()} ${a.action_result && a.action_result.error ? '· ' + a.action_result.error : ''}</span>
        </div>`)}
      </div>
    </div>` : null}
  </div>`;
};

register({
  nav: [{ id: 'milestones', label: 'Milestones', icon: '🎯', order: 27 }],
  views: { milestones: MilestonesView },
});

Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  'milestones': {
    title: 'Milestones',
    desc: 'A points threshold that fires an action when a contact crosses it: a coupon, bonus entries, a webhook, or an email. Each milestone fires once unless it is repeatable.',
    actions: ['Pick the campaign', 'Add a milestone with its points and action', 'Watch the "Recently reached" list for what fired'],
    guideHref: '/admin-guide.html#milestones',
  },
});

export { MilestonesView };
