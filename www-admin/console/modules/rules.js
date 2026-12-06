/* IncentiveSwift admin console — module `rules`.
 *
 * Screens owned here: rules (official rules & eligibility per campaign).
 * Deleting this file and its import line in ../app.js removes exactly this screen,
 * its state and the API calls it makes — and nothing else.
 *
 * WHY (David 2026-12-02, "do everything but captcha"): the rules existed only as a static page and
 * the minimum age was not enforced anywhere. This screen edits the row the public rules page is
 * GENERATED from, and the same row gates the capture doors.
 */
import { API, S, html, renderApp, viewState, register } from '../core.js';

const RulesView = () => {
  const blank = () => ({ brand_name: '', prize_name: '', prize_value_cents: 0, eligibility_text: '', min_age: 0, no_purchase: true, support_email: '' });
  const st = viewState('rules', { campaigns: [], slug: '', f: blank(), preview: '', msg: null, loaded: false });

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
      const d = await API.get('/campaigns/' + encodeURIComponent(st.slug) + '/rules');
      st.f = {
        brand_name: '', prize_name: d.prize_name || '', prize_value_cents: d.prize_value_cents || 0,
        eligibility_text: '', min_age: d.min_age || 0, no_purchase: d.no_purchase !== false, support_email: ''
      };
      st.preview = d.rules || '';
      renderApp();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };
  if (!st.loaded) { st.loaded = true; load(); }

  const save = async () => {
    const body = Object.assign({}, st.f, { prize_value_cents: Math.round((Number(st.f.prize_value_cents) || 0)) });
    try {
      await API.put('/campaigns/' + encodeURIComponent(st.slug) + '/rules', body);
      st.msg = { kind: 'ok', text: 'Rules saved. The public page and the age gate read this row.' };
      await loadOne();
    } catch (e) { st.msg = { kind: 'err', text: e.message }; renderApp(); }
  };

  return html`<div>
    <div class="flex items-center justify-between mb-4 flex-wrap gap-2">
      <div>
        <h2 class="text-xl font-bold">Rules &amp; eligibility</h2>
        <p class="text-sm text-gray-500">The official rules page is generated from these fields — and a minimum age here is enforced on every capture door, not just printed.</p>
      </div>
      <select class="border rounded px-3 py-1.5 text-sm" value=${st.slug} onChange=${e => { st.slug = e.target.value; loadOne(); }}>
        ${(st.campaigns || []).map(c => html`<option value=${c.slug}>${c.name}</option>`)}
      </select>
    </div>
    ${st.msg ? html`<div class="mb-3 text-sm rounded px-3 py-2 ${st.msg.kind === 'ok' ? 'bg-green-50 text-green-700' : 'bg-red-50 text-red-700'}">${st.msg.text}</div>` : null}
    <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
      <div class="card p-4">
        <div class="grid grid-cols-2 gap-2">
          <label class="text-xs text-gray-500 col-span-2">Sponsor brand<input class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.brand_name} onInput=${e => st.f.brand_name = e.target.value} /></label>
          <label class="text-xs text-gray-500">Prize<input class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.prize_name} onInput=${e => st.f.prize_name = e.target.value} /></label>
          <label class="text-xs text-gray-500">Value (cents)<input type="number" class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.prize_value_cents} onInput=${e => st.f.prize_value_cents = e.target.value} /></label>
          <label class="text-xs text-gray-500 col-span-2">Eligibility (who may enter, where)<textarea class="border rounded px-2 py-1.5 text-sm w-full h-20" value=${st.f.eligibility_text} onInput=${e => st.f.eligibility_text = e.target.value}></textarea></label>
          <label class="text-xs text-gray-500">Minimum age (0 = none)<input type="number" class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.min_age} onInput=${e => st.f.min_age = e.target.value} /></label>
          <label class="text-xs text-gray-500">Support email<input class="border rounded px-2 py-1.5 text-sm w-full" value=${st.f.support_email} onInput=${e => st.f.support_email = e.target.value} /></label>
          <label class="text-sm flex items-center gap-2 col-span-2"><input type="checkbox" checked=${st.f.no_purchase} onChange=${e => st.f.no_purchase = e.target.checked} /> No purchase necessary</label>
        </div>
        <button class="btn btn-sm mt-3" onClick=${save}>Save rules</button>
        ${st.slug ? html`<a class="text-xs underline ml-3" href=${'https://app.incentiveswift.com/rules/' + st.slug} target="_blank" rel="noopener">Open the public rules page</a>` : null}
      </div>
      <div class="card p-4">
        <h3 class="font-semibold mb-2">What an entrant reads</h3>
        <pre class="text-xs whitespace-pre-wrap text-gray-700">${st.preview || 'Save once to generate the page.'}</pre>
      </div>
    </div>
  </div>`;
};

register({
  nav: [{ id: 'rules', label: 'Rules & eligibility', icon: '📜', order: 26 }],
  views: { rules: RulesView },
});


/* kanban t_0c713ce1 (UI audit 2026-12-05) — this screen had no inline guide entry, so the
   widget had nothing to open on it (2 of 36 screens). Same shape as every other module. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  'rules': {
    title: 'Rules & eligibility',
    desc: 'The official rules page is generated from the terms you set here — entry eligibility, the age and country limits, the prize and the closing date. Save once and the page an entrant reads is rebuilt from these fields; nothing on it is written by hand.',
    actions: ['Set the eligibility and country limits', 'Name the prize and its value', 'Save, then open the entrant page to check the wording'],
    guideHref: '/admin-guide.html#rules',
  },
});

export { RulesView };
