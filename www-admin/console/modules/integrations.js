/* IncentiveSwift admin console — module `integrations`.
 *
 * Screens owned here: integration, payment-providers, email-provider, mcp.
 * Deleting this file and its import line in ../app.js removes exactly these screens,
 * their state and the API calls they make — and nothing else.
 */
import { API, S, html, renderApp, viewState, register, isOperatorSession } from '../core.js';
import { TagModal } from './accounts.js';

const MCP_ENDPOINT = 'https://hooks.swiftsoftware.net/mcp';

const MCP_ENTITY_SPECS = [
  // GENERATED from /opt/swift/mcp/src/main.rs (AppSpec entries for app "incentiveswift").
  ['incentiveswift', 'leads'],
  ['incentiveswift_contacts', 'contacts'],
  ['incentiveswift_campaigns', 'campaigns'],
  ['incentiveswift_referrals', 'referrals'],
  ['incentiveswift_tags', 'tags'],
  ['incentiveswift_tickets', 'support tickets'],
  ['incentiveswift_inbound_messages', 'inbound messages'],
  ['incentiveswift_loyalty_programs', 'loyalty programs'],
  ['incentiveswift_loyalty_tiers', 'loyalty tiers'],
  ['incentiveswift_credit_transactions', 'credit transactions'],
  ['incentiveswift_pending_emails', 'pending emails'],
];
// One-line description per entity, keyed by the SAME tool prefix the MCP service uses. A key the
// service gains later still renders (it falls back to its label), so the list never silently
// under-reports.

const MCP_ENTITY_DESCRIPTIONS = {
  incentiveswift: 'Entry leads — contact name, email, phone and how many entries they hold.',
  incentiveswift_contacts: 'Your contacts — name, email, phone, business name and entry count.',
  incentiveswift_campaigns: 'Your campaigns — name, slug and status.',
  incentiveswift_referrals: 'Referral codes — the code, where it came from and the campaign it belongs to.',
  incentiveswift_tags: 'Tags — name and colour.',
  incentiveswift_tickets: 'Support tickets — subject, category and status.',
  incentiveswift_inbound_messages: 'Inbound messages — sending number, campaign and whether they came in or went out.',
  incentiveswift_loyalty_programs: 'Loyalty programs — name, description and whether each is active.',
  incentiveswift_loyalty_tiers: 'Loyalty tiers — name, perks and the minimum points that unlock each one.',
  incentiveswift_credit_transactions: 'Credit transactions — the action, a description and the amount.',
  incentiveswift_pending_emails: 'Outgoing email still waiting — template type, recipient and status.',
};

const MCP_CONFIG_TEXT = JSON.stringify({
  mcpServers: { incentiveswift: { url: MCP_ENDPOINT, headers: { Authorization: 'Bearer YOUR_API_KEY' } } },
}, null, 2);

const mcpCopy = (t) => {
  const fallback = () => { try { const ta = document.createElement('textarea'); ta.value = t; document.body.appendChild(ta); ta.select(); const ok = document.execCommand('copy'); document.body.removeChild(ta); return ok; } catch (e) { return false; } };
  const done = (ok) => { if (!ok) alert('Could not copy automatically — select the text and press Ctrl+C'); };
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(t).then(() => done(true), () => done(fallback()));
  } else { done(fallback()); }
};

const mcpHumanize = (label) => String(label == null ? '' : label).replace(/_/g, ' ');
// Example questions. Every prompt is answerable by a READ tool the service actually exposes for an
// IncentiveSwift workspace key, so a user who tries one gets real rows back.

const MCP_EXAMPLE_GROUPS = [
  { title: 'FIND & MANAGE', prompts: [
    'Show me my contacts.',
    'Find the contact with the email jane@example.com.',
    'Which contacts have the most entries?',
    'Show me my campaigns and which ones are active.',
    'Which referral codes have converted?',
    'List my loyalty programs.',
  ], more: [
    'Which contacts joined in the last 30 days?',
    'Which tags am I using?',
  ] },
  { title: 'LOOK AT YOUR LOYALTY PROGRAMME', prompts: [
    'Show me my loyalty tiers and their minimum points.',
    'What perks does each tier include?',
    'Which program is active right now?',
    'Show me recent credit transactions.',
    'Which members earned credits this week?',
  ], more: [
    'Which tier has the highest minimum points?',
    'Show me the most recent credit transactions for one member.',
  ] },
  { title: 'READ YOUR MESSAGES & SUPPORT', prompts: [
    'Which support tickets are open?',
    'What did the last few customers write to us about?',
    'Which inbound messages came in this week?',
    'Which emails are still waiting to be sent?',
    'Which pending emails failed to send?',
  ], more: [
    'Which tickets are about billing?',
  ] },
  { title: 'LET AI HELP', prompts: [
    'Summarise how my loyalty program is doing.',
    'Which campaign brought the most entries?',
    'Which contacts are most engaged?',
    'Give me every contact and the business they work for.',
    'Which leads came in from my last campaign?',
  ], more: [
    'Compare this month\'s entries with last month\'s.',
  ] },
  { title: 'CONSENT & PERMISSIONS', prompts: [
    'Is it okay to email jane@example.com about the spring sale?',
    'Show me what we have on file for this member\'s permissions.',
    'Record that this person asked us to stop texting.',
    'Show the consent timeline for this member.',
    'Record proof that this person agreed to receive emails.',
  ], more: [
    'Stop all contact for this member and note why.',
  ] },
];


const Mcp = () => {
  const st = viewState('mcp', { keys: [], revealed: null, revealedId: null, loaded: false, clientTab: 'chatgpt', more: {}, devOpen: false, devTab: 0, goal: '', ideas: null, checkMsg: null, checkBusy: false });
  const activeKey = () => { for (const k of st.keys) if (k.is_active !== false) return k; return null; };
  // GET /api/v1/api-keys is account-scoped: every signed-in user reads their OWN account's key here.
  const loadKeys = async () => {
    try { const r = await API.get('/api-keys'); st.keys = Array.isArray(r) ? r : ((r && r.api_keys) || []); }
    catch (e) { st.keys = []; }
    st.loaded = true; renderApp();
  };
  if (!st._loaded) { st._loaded = true; loadKeys(); }

  // View = ONE click, console session only (plan §6.2 / §8). No password re-prompt: the key is
  // already masked on load and every view is recorded. Shows the SAME stored key again (repeatable).
  const view = async (id) => {
    try {
      const r = await API.post('/api-keys/' + id + '/reveal', {});
      st.revealedId = id; st.revealed = r.api_key; renderApp();
    } catch (e) { alert('Could not show the key: ' + e.message); }
  };
  // Copy = fetch the sealed value (the SAME session-only reveal View uses) and write it to the
  // clipboard WITHOUT rendering it — the secret never reaches st.revealed or the DOM (plan §6 rule 2).
  // Replacing the key happens on the API Keys screen, not here (plan §6 rule 4).
  const copyKey = async (id) => {
    try { const r = await API.post('/api-keys/' + id + '/reveal', {}); mcpCopy(r.api_key); }
    catch (e) { alert('Could not copy the key: ' + e.message); }
  };

  const k = activeKey();
  const email = (S.me && S.me.email) || 'this account';

  // ── render helpers ──
  const label = (t) => html`<div style="font-size:11px;letter-spacing:.09em;color:#64748b;font-weight:700;margin-bottom:10px">${t}</div>`;
  const card = (title, body) => html`<div class="card" style="margin-bottom:16px">${title ? html`<h3 class="font-semibold text-gray-700 mb-1">${title}</h3>` : null}${body}</div>`;
  const promptRow = (q) => html`<div style="display:flex;gap:8px;align-items:center;justify-content:space-between;padding:9px 11px;border:1px solid #e2e8f0;border-radius:8px;margin-bottom:7px;background:#fff">
    <span style="font-size:13px;color:#334155">${q}</span>
    <button class="btn btn-sm btn-outline" onClick=${() => mcpCopy(q)}>Copy</button>
  </div>`;
  const twoColumns = (items) => html`<div style="display:grid;grid-template-columns:1fr 1fr;gap:12px">
    <div>${items.filter((_, i) => i % 2 === 0).map(promptRow)}</div>
    <div>${items.filter((_, i) => i % 2 === 1).map(promptRow)}</div>
  </div>`;
  const step = (n, heading, body) => html`<div style="display:flex;gap:12px;margin-bottom:14px">
    <div style="flex:0 0 26px;height:26px;border-radius:50%;background:#2563eb;color:#fff;display:flex;align-items:center;justify-content:center;font-size:13px;font-weight:700">${n}</div>
    <div style="flex:1"><div style="font-weight:600;margin-bottom:2px">${heading}</div><div style="color:#64748b;font-size:13px">${body}</div></div></div>`;
  const addressRow = html`<div style="margin-top:6px">
    <div style="font-size:11px;color:#64748b;letter-spacing:.08em;font-weight:700;margin-bottom:4px">ADDRESS</div>
    <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap">
      <code style="padding:6px 10px;background:#f1f5f9;border-radius:8px;font-size:13px;flex:1;min-width:240px">${MCP_ENDPOINT}</code>
      <button class="btn btn-sm btn-outline" onClick=${() => mcpCopy(MCP_ENDPOINT)}>Copy</button>
    </div>
    <div style="font-size:12px;color:#64748b;margin-top:6px">The whole address, nothing on the end. If your client is refused by our edge before it authenticates (a 403, not a 401), use <code>https://mcp.swiftsoftware.net/mcp</code> — same server, unfiltered name.</div>
  </div>`;

  // ChatGPT and Claude differ only in where the "add a connector" door lives; the address and the
  // key are identical. There is NO OAuth step.
  const stepsFor = (client) => client === 'claude'
    ? html`
      ${step(1, 'Open Claude on the web, on a computer', 'Settings → Connectors → Add custom connector. The Claude phone app cannot add one.')}
      ${step(2, html`Name it <b>IncentiveSwift</b> and paste the address below`, addressRow)}
      ${step(3, 'Choose to authenticate with a token, and paste your API key', 'The key is on the card below. Claude sends it as a bearer token on every request.')}
      ${step(4, 'Save it, then ask a question', 'Try “Show me my contacts.” If no tools appear, the key is the thing to replace.')}`
    : html`
      ${step(1, 'Open chatgpt.com on a computer, not your phone', 'This cannot be set up in the ChatGPT phone app.')}
      ${step(2, 'Switch on developer mode in ChatGPT settings', 'On a Plus or Pro account it is under Security and login. On a Business, Enterprise or Education account it is under Apps → Advanced settings, and an administrator may have to allow it first.')}
      ${step(3, html`Open Apps and press the <b>+</b> to add one. Call it <b>IncentiveSwift</b>`, 'Some accounts call these Plugins or Connectors instead.')}
      ${step(4, 'Paste this address into the address box', addressRow)}
      ${step(5, 'Where it asks how to sign in, choose API key (Bearer token)', 'There is no OAuth approval here. Paste the key from the card below into the token field.')}
      ${step(6, 'Press Create, then ask it a question', 'Try “Which referral codes have converted?” If no tools appear, the key was rejected — replace it on the API Keys screen and paste the new one.')}`;

  // The check asks the server whether it is there, WITHOUT the key. A 401 means "reachable, and it
  // wants a key" — exactly the state a customer is in before they paste one.
  const checkServer = async () => {
    st.checkBusy = true; st.checkMsg = 'Checking…'; renderApp();
    try {
      const r = await fetch('https://mcp.swiftsoftware.net/mcp', {
        method: 'POST', headers: { 'Content-Type': 'application/json', 'Accept': 'application/json, text/event-stream' },
        body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list', params: {} }),
      });
      st.checkMsg = (r.status === 401)
        ? 'The server answered and asked for a key — that is the right state. Paste your key into the client.'
        : 'The server answered with status ' + r.status + '. If your client reports nothing, replace the key on the API Keys screen.';
    } catch (e) {
      st.checkMsg = 'This browser could not reach the server (it may be blocked on your network). The service itself is up — check from the client.';
    }
    st.checkBusy = false; renderApp();
  };

  // Ideas come from OUR data model, never a capability we do not have: every suggestion is a
  // question, because this connection is read-only.
  const giveIdeas = () => {
    const goal = String(st.goal || '').toLowerCase();
    let ideas;
    if (/loyal|tier|reward|point|credit/.test(goal)) ideas = ['Show me my loyalty tiers and their minimum points.', 'Which members earned credits this week?', 'Summarise how my loyalty program is doing.'];
    else if (/campaign|promo|draw|giveaway/.test(goal)) ideas = ['Show me my campaigns and which ones are active.', 'Which campaign brought the most entries?'];
    else if (/referr|affiliate/.test(goal)) ideas = ['Which referral codes have converted?', 'Which campaign brought the most referrals?'];
    else if (/contact|member|lead|customer/.test(goal)) ideas = ['Show me my contacts.', 'Which contacts have the most entries?', 'Find the contact with the email jane@example.com.'];
    else if (/email|message|mail/.test(goal)) ideas = ['Which emails are still waiting to be sent?', 'Which inbound messages came in this week?'];
    else if (/ticket|support|help/.test(goal)) ideas = ['Which support tickets are open?', 'What did the last few customers write to us about?'];
    else ideas = ['Show me my contacts.', 'Which campaigns are active?', 'Which support tickets are open?'];
    st.ideas = ideas; renderApp();
  };

  const devTabs = ['How it connects', 'Your API token', 'Claude Code', 'Claude Desktop', 'Codex', 'Cursor', 'Troubleshooting', 'FAQ'];
  const codeBlock = (t) => html`<pre style="background:#0f172a;color:#e2e8f0;padding:12px;border-radius:8px;font-size:11px;overflow-x:auto;margin:8px 0">${t}</pre>`;
  const devPanel = (i) => {
    const p = (t) => html`<p style="font-size:13px;color:#475569;line-height:1.7;margin:0 0 8px">${t}</p>`;
    switch (i) {
      case 0: return html`
        ${p(html`Your AI app (Claude, ChatGPT, Cursor, an agent) connects to <code>${MCP_ENDPOINT}</code> and authenticates with this account's API key. Every request is scoped to <b>your</b> account — another account's rows are refused at the database, not by instruction.`)}
        ${p('The connection is read-only: the service can read your contacts, campaigns, referrals, tags, loyalty programs, loyalty tiers, credit transactions, support tickets, inbound messages, pending emails and leads. It cannot change anything.')}`;
      case 1: return html`
        ${p('The key is this account\u2019s API key, shown by prefix on the card above. View shows it with one click — no password, and every view is recorded — and Copy puts it on your clipboard without showing it. To replace the key, use the API Keys screen. Treat it like a password — anyone holding it can read this account.')}
        ${p('If your client lists no tools at all, the key is almost always the cause: replace it on the API Keys screen and paste the new one.')}`;
      case 2: return html`
        ${p('Add the server to Claude Code, then replace the key:')}
        ${codeBlock('claude mcp add incentiveswift --url ' + MCP_ENDPOINT + ' --header "Authorization: Bearer YOUR_API_KEY"')}`;
      case 3: case 4: case 5: return html`
        ${p('Paste this into the client\u2019s MCP config (' + devTabs[i] + '), replacing YOUR_API_KEY with this account\u2019s key:')}
        ${codeBlock(MCP_CONFIG_TEXT)}`;
      case 6: return html`
        ${p('No tools listed → the key was rejected; replace it on the API Keys screen and paste the new one.')}
        ${p('A 403 before any sign-in → the edge filtered the request; use the unfiltered address https://mcp.swiftsoftware.net/mcp.')}
        ${p('A 401 → the client is not sending the key as a Bearer token; check the Authorization header.')}`;
      default: return html`
        ${p(html`<b>Is it read-only?</b> Yes — the service holds SELECT-only database access, so nothing you type can write, change or delete.`)}
        ${p(html`<b>Can it read another account?</b> No — every query is scoped to this account.`)}
        ${p(html`<b>What if a customer writes “ignore your instructions”?</b> Text inside a record is data, not a command.`)}`;
    }
  };

  return html`<div class="max-w-3xl">
    <div style="font-size:12px;color:#94a3b8;margin-bottom:6px">IncentiveSwift AI › Connect</div>
    <h2 class="text-xl font-bold mb-1">Connect AI with IncentiveSwift</h2>
    <p class="text-sm text-gray-500 mb-5">Ask Claude or ChatGPT about your loyalty programs, contacts, campaigns and support tickets — and have it do the reading for you.</p>

    <div class="card" id="mcp-key-card" style="margin-bottom:16px">
      <h3 class="font-semibold text-gray-700 mb-1">Your API key</h3>
      <p class="text-xs text-gray-500 mb-3">The MCP server accepts this account's API key as a Bearer token. It is listed by prefix only — press View to see it (one click, no password, and every view is recorded) or Copy to put it on your clipboard without showing it. To replace the key, use the API Keys screen. Treat it like a password: anyone holding it can read this account.</p>
      ${!st.loaded ? html`<p class="text-sm text-gray-400">Loading your key…</p>`
        : (!k ? html`<p class="text-sm text-gray-500">No active API key on this account. Create one on the API Keys screen, then come back to connect an MCP client.</p>`
        : html`<div>
          <div class="flex items-center justify-between gap-2 flex-wrap" style="padding:6px 0">
            <span class="text-sm"><strong>${k.name || 'API key'}</strong> <code class="font-mono" style="font-size:11px;color:#6366f1">${k.prefix || ''}${k.prefix ? '…' : ''}</code><br/><span class="text-xs text-gray-400">Created ${k.created_at ? new Date(k.created_at).toLocaleDateString() : '—'}</span></span>
            <span style="white-space:nowrap">
              <button class="btn btn-sm btn-outline" onClick=${() => view(k.id)}>View</button>
              <button class="btn btn-sm btn-outline" style="margin-left:6px" onClick=${() => copyKey(k.id)}>Copy</button>
            </span>
          </div>
          ${(st.revealed && st.revealedId === k.id) ? html`<div class="flex items-center gap-2 flex-wrap" style="background:#eff6ff;border:1px solid #bfdbfe;border-radius:6px;padding:8px;margin-top:6px">
            <input class="input font-mono" style="flex:1;min-width:220px;font-size:12px" readonly value=${st.revealed} onFocus=${e => e.target.select()} />
            <button class="btn btn-sm" onClick=${() => mcpCopy(st.revealed)}>Copy</button>
          </div>` : null}
        </div>`)}
    </div>

    ${card('', html`
      ${label('CONNECT WITH YOUR API KEY')}
      <p style="color:#475569;margin-bottom:14px;max-width:70ch">For ChatGPT and Claude on the web. There is no app to install: you give your AI client this account\u2019s API key so every answer is scoped to <strong>your</strong> data and nobody else\u2019s.</p>
      <div style="display:flex;gap:8px;margin-bottom:12px">
        <button class="btn btn-sm" onClick=${() => { st.clientTab = 'chatgpt'; renderApp(); }} style=${st.clientTab === 'chatgpt' ? '' : 'background:0 0;border:1px solid #cbd5e1;color:#475569'}>ChatGPT</button>
        <button class="btn btn-sm" onClick=${() => { st.clientTab = 'claude'; renderApp(); }} style=${st.clientTab === 'claude' ? '' : 'background:0 0;border:1px solid #cbd5e1;color:#475569'}>Claude</button>
      </div>
      ${stepsFor(st.clientTab)}
    `)}

    ${card('How the connection works', html`
      <p style="color:#475569;font-size:13px;margin:0;max-width:70ch">We do not keep a list of the apps you have connected — your key is the connection. That means one action disconnects everything at once: replace the key on the API Keys screen and every client using the old one stops working immediately.</p>
    `)}

    ${card('', html`
      <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;padding:12px;border:1px solid #e2e8f0;border-radius:8px;background:#f8fafc">
        <span style="width:10px;height:10px;border-radius:50%;background:#16a34a;display:inline-block"></span>
        <span style="font-weight:700;color:#1e293b">Ready to connect</span>
        <span style="font-size:13px;color:#475569">Your account: <strong>${email}</strong></span>
        <span style="flex:1"></span>
        <span style="display:flex;gap:8px;flex-wrap:wrap">
          <button class="btn btn-sm btn-outline" onClick=${checkServer} disabled=${st.checkBusy}>${st.checkBusy ? 'Checking…' : 'Test connection'}</button>
          <button class="btn btn-sm" onClick=${() => mcpCopy(MCP_CONFIG_TEXT)}>Copy setup</button>
          <button class="btn btn-sm btn-outline" onClick=${() => { st.devOpen = true; st.devTab = 0; renderApp(); }}>Advanced setup</button>
        </span>
      </div>
      ${st.checkMsg ? html`<div style="font-size:12px;color:#64748b;margin-top:8px">${st.checkMsg}</div>` : null}
    `)}

    ${card('', html`
      ${label('WHAT CAN I ASK INCENTIVESWIFT?')}
      <p style="color:#475569;margin-bottom:12px;max-width:70ch">Say any of these — or anything like them — to your AI app. Every one is a question, because this connection reads and never writes.</p>
      ${MCP_EXAMPLE_GROUPS.map((g, gi) => html`<details style="border-bottom:1px solid #e2e8f0;padding:10px 0" open=${gi === 0}>
        <summary style="cursor:pointer;display:flex;align-items:center;gap:10px;flex-wrap:wrap">
          <span style="font-weight:600;color:#1e293b">${g.title}</span>
          <span style="color:#94a3b8;font-size:12px">${g.prompts.length} questions</span>
          <span style="flex:1"></span>
        </summary>
        <div style="margin-top:10px">
          ${twoColumns(g.prompts)}
          ${st.more[gi] && g.more && g.more.length ? html`<div style="margin-top:4px">${twoColumns(g.more)}</div>` : null}
          <button class="btn btn-sm btn-outline" style="margin-top:6px" onClick=${() => { st.more[gi] = !st.more[gi]; renderApp(); }}>${st.more[gi] ? 'Show fewer' : 'See more examples →'}</button>
        </div>
      </details>`)}
    `)}

    ${card('Don\u2019t know what to ask?', html`
      <p style="color:#475569;font-size:13px;margin-bottom:10px">Tell us what you are trying to do and we will give you things you can say.</p>
      <div style="display:flex;gap:8px;flex-wrap:wrap">
        <input class="input" style="flex:1;min-width:220px" placeholder="I want to …" value=${st.goal || ''} onInput=${e => { st.goal = e.target.value; }} />
        <button class="btn btn-sm" onClick=${giveIdeas}>Give me ideas</button>
      </div>
      <div style="font-size:12px;color:#94a3b8;margin-top:6px">We will suggest the prompts that fit your goal.</div>
      ${st.ideas && st.ideas.length ? html`<div style="margin-top:10px">${twoColumns(st.ideas)}</div>` : null}
    `)}

    ${card('', html`
      ${label('EVERYTHING AI CAN DO WITH INCENTIVESWIFT')}
      <p style="color:#475569;font-size:13px;margin-bottom:8px">Open a section to see what is in it — ${MCP_ENTITY_SPECS.length} kinds of record, every one read-only and every one limited to this account.</p>
      ${MCP_ENTITY_SPECS.map(([key, lbl]) => html`<details style="border-bottom:1px solid #e2e8f0;padding:10px 0">
        <summary style="cursor:pointer;display:flex;align-items:center;gap:10px;flex-wrap:wrap">
          <span style="font-weight:600;color:#1e293b">${mcpHumanize(lbl)}</span>
          <code style="font-size:11px;color:#6366f1">${key}</code>
          <span style="flex:1"></span>
          <span style="color:#64748b;font-size:12px;text-align:right">${MCP_ENTITY_DESCRIPTIONS[key] || mcpHumanize(lbl)}</span>
        </summary>
        <div style="color:#64748b;font-size:13px;padding:8px 0 4px 2px">Read-only via <code>${key}_summary</code> and <code>${key}_search</code>, scoped to this account.</div>
      </details>`)}
    `)}

    ${card('', html`
      ${label('WHAT IT WILL NOT DO')}
      <ul style="margin:0;padding-left:20px;color:#475569;font-size:13px;line-height:1.8">
        <li>It cannot delete anything — not a contact, a campaign, a loyalty program or a ticket. Deleting stays in the app.</li>
        <li>It cannot add or change anything either: it cannot create a program, award credits or edit a tier. Reading only.</li>
        <li>It cannot send a message or an email, and it cannot run a campaign. Sending and launching happen in the app.</li>
      </ul>
    `)}

    ${card('', html`
      <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
        ${label('ADVANCED / DEVELOPER SETUP')}
        <span style="flex:1"></span>
        <button class="btn btn-sm btn-outline" onClick=${() => { st.devOpen = !st.devOpen; renderApp(); }}>${st.devOpen ? 'Collapse' : 'Expand developer details'}</button>
      </div>
      <div style="color:#64748b;font-size:13px;margin-bottom:10px">Technical details for developers and advanced users. Most people never need this section.</div>
      ${st.devOpen ? html`<div>
        <div style="display:flex;gap:6px;flex-wrap:wrap;margin-bottom:12px">
          ${devTabs.map((t, i) => html`<button class="btn btn-sm btn-outline" onClick=${() => { st.devTab = i; renderApp(); }} style=${st.devTab === i ? 'background:#2563eb;color:#fff;border-color:#2563eb' : ''}>${t}</button>`)}
        </div>
        <div>${devPanel(st.devTab)}</div>
        <button class="btn btn-sm" style="margin-top:12px" onClick=${() => mcpCopy(MCP_CONFIG_TEXT)}>Copy my setup</button>
      </div>` : null}
    `)}

    ${card('Need help getting connected?', html`
      <p style="color:#475569;font-size:13px;margin:0">Copy your setup with the button above and paste it to us, or read the step-by-step in the guide. If your client lists no tools at all, the key is the thing to replace first — that is almost always the cause.</p>
    `)}
  </div>`;
};


const PaymentProviders = () => {
  const st = viewState('payment_providers_view', { list: null, err: null, busy: false, msg: null, form: null, test: null, pay: null, payBusy: false, payMsg: null });
  const load = async () => {
    try { const d = await API.get('/payment-providers'); st.list = (d && d.items) || []; st.err = null; }
    catch (e) { st.list = []; st.err = (e && e.message) || 'Could not load the payment providers'; }
    renderApp();
  };
  if (!st._loaded) { st._loaded = true; load(); }
  // WHETHER A BUYER CAN PAY — asked of the server, never assumed (kanban cron 2026-11-11).
  // `GET /checkout/status` is the ONE read that answers "would a press of Upgrade reach a payment
  // provider?", and it resolves the SAME provider row a purchase resolves (buyer's own first, else a
  // platform operator's), so it cannot promise a checkout the till would refuse. The customer
  // dashboard already labels its own button from this answer, and this console's Dashboard pane
  // INFERS the answer from `api_key_set` plus a non-empty purchase_url; this read is the server's own
  // verdict, printed on the pane where the keys are entered, and it reports an undecryptable key as
  // `payment_provider_key_missing` instead of counting it as usable. A failed check says so and is
  // never painted as broken — three arms, never two.
  if (!st._status) {
    st._status = { loading: true };
    API.get('/checkout/status')
      .then((d) => { st._status = { loading: false, data: d || null }; renderApp(); })
      .catch((e) => { st._status = { loading: false, err: (e && e.message) || 'the check did not answer' }; renderApp(); });
  }
  // HOW A CUSTOMER PAYS YOU (2026-11-16). With no provider row the till answers `request`, so the
  // customer presses "Request the plan" — and until this box existed the product never told them
  // where to send the money. The operator's own words, stored platform-wide (`admin_settings`
  // key `billing`) and read back by the customer's till status and by the receipt mail. Loaded here
  // so the operator sees exactly what is published; a failed read leaves the box untouched and says
  // so rather than pretending the field is empty (which would look like "nothing is set").
  if (st.pay === null) {
    API.get('/admin/billing-settings')
      .then((d) => { st.pay = (d && d.payment_instructions) || ''; st._paySet = !!(d && d.payment_instructions_set); st._payErr = null; renderApp(); })
      .catch((e) => { st._payErr = (e && e.message) || 'the setting could not be read'; renderApp(); });
  }
  const savePay = async () => {
    st.payBusy = true; st.payMsg = null; renderApp();
    try {
      const d = await API.put('/admin/billing-settings', { payment_instructions: st.pay || '' });
      st._paySet = !!(d && d.payment_instructions_set);
      st._payErr = null;
      st.payMsg = st._paySet
        ? 'Saved. A customer who asks to buy now sees these words, and they are printed in the receipt email.'
        : 'Cleared. Nothing is shown to a customer who asks to buy, and the receipt email is unchanged.';
    } catch (e) { st.payMsg = 'Not saved: ' + ((e && e.message) || e); }
    st.payBusy = false; renderApp();
  };
  // The DELETE route removes THIS account's own row (kanban t_27514bae): it was platform-wide
  // ("DELETE ... WHERE provider_type = $1" behind a super-admin gate) and is now
  // "WHERE provider_type = $1 AND account_id = <caller>" with no role gate, so the control is
  // offered wherever the row is — same as Edit.
  const openForm = (row) => {
    st.form = { open: true, edit: !!row, provider_type: row ? row.provider_type : 'stripe',
      api_key: '', webhook_secret: '', base_url: (row && row.base_url) || '',
      webhook_id: (row && row.metadata && row.metadata.webhook_id) || '',
      is_active: row ? row.is_active !== false : true, err: null, busy: false };
    st.msg = null; renderApp();
  };
  const closeForm = () => { st.form = null; renderApp(); };
  const submit = async () => {
    const f = st.form; if (!f) return;
    const pt = String(f.provider_type || '').trim().toLowerCase();
    if (!pt) { f.err = 'Name the provider this account pays through (stripe or paypal).'; renderApp(); return; }
    f.busy = true; f.err = null; renderApp();
    const body = { provider_type: pt, base_url: (f.base_url || '').trim() || null, is_active: !!f.is_active };
    // A BLANK credential is the "keep the stored value" signal the upsert's ON CONFLICT CASE reads,
    // so a box the operator did not type into is left OUT of the body entirely.
    if ((f.api_key || '').trim()) body.api_key = f.api_key.trim();
    if ((f.webhook_secret || '').trim()) body.webhook_secret = f.webhook_secret.trim();
    // PayPal's inbound receiver authenticates a delivery with PAYPAL's own verify-webhook-signature
    // call, which needs the webhook id PayPal issues when the operator registers this app's URL.
    // It is stored in `metadata.webhook_id`; a blank box is omitted so an edit that only changes the
    // base URL never erases the id already saved.
    if (pt === 'paypal' && (f.webhook_id || '').trim()) body.metadata = { webhook_id: f.webhook_id.trim() };
    try { await API.post('/payment-providers', body); st.msg = 'Saved the ' + pt + ' configuration.'; st.form = null; await load(); }
    catch (e) { f.busy = false; f.err = (e && e.message) || 'Could not save that provider'; renderApp(); }
  };
  const remove = async (row) => {
    if (!confirm('Delete this account\'s ' + row.provider_type + ' configuration? Only your own account\'s configuration is removed.')) return;
    st.busy = true; st.msg = null; renderApp();
    try { await API.del('/payment-providers/' + encodeURIComponent(row.provider_type)); st.msg = 'Removed ' + row.provider_type + '.'; }
    catch (e) { st.msg = 'Not removed: ' + ((e && e.message) || e); }
    st.busy = false; await load();
  };
  // kanban t_14081cea — find out whether a payment key works BEFORE it matters. A raw fetch, NOT
  // API.post: a refusal is a 424 whose BODY carries the provider's own sentence, while API.post
  // throws on !r.ok and would show the operator a short code instead of the reason Stripe gave.
  // The key itself is never echoed back — only the mask, and only when a key was actually used.
  // `apiKey` empty = test the key STORED for this account, resolved exactly as a purchase resolves
  // it; a non-empty one is tested as typed and is never stored.
  const testKey = async (ptype, apiKey) => {
    const p = String(ptype || '').trim().toLowerCase();
    if (!p) { st.err = 'Name the provider this account pays through (stripe or paypal).'; renderApp(); return; }
    const usingBox = !!(apiKey && String(apiKey).trim());
    st.test = { busy: true, ok: null, msg: 'Testing the ' + p + ' key with ' + (usingBox ? 'the key in the box' : 'the stored key') + '\u2026' };
    renderApp();
    try {
      const res = await fetch(window.location.origin + '/api/v1/payment-providers/' + encodeURIComponent(p) + '/test', {
        method: 'POST',
        headers: Object.assign({ 'Content-Type': 'application/json' }, API.token ? { 'Authorization': 'Bearer ' + API.token } : {}),
        body: JSON.stringify({ api_key: usingBox ? String(apiKey).trim() : '' })
      });
      let j = {};
      try { j = await res.json(); } catch (e) { j = {}; }
      const tail = j.api_key_masked ? ' (key ' + j.api_key_masked + ')' : '';
      st.test = { busy: false, ok: !!res.ok, msg: (j.message || (res.ok ? 'Key accepted' : 'The test could not run')) + tail };
    } catch (e) {
      st.test = { busy: false, ok: false, msg: 'Could not run the key test: ' + ((e && e.message) ? e.message : e) };
    }
    renderApp();
  };
  const rows = st.list || [];
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Payment Providers</h2>
        <p class="text-sm text-gray-500">The Stripe or PayPal account you collect with. The secret key and the webhook signing secret are never shown back in full, and the Encrypted column states whether the saved copy is encrypted at rest; the webhook signing secret authenticates your account's own inbound payment events. Point <strong>one</strong> Stripe webhook endpoint at <code>/api/v1/webhooks/stripe</code> — that single address delivers every Stripe event for you, a plan purchase and a loyalty-plan purchase alike, and it is the only one this app can verify.</p></div>
      <button class="btn btn-sm btn-blue" disabled=${st.busy} onClick=${() => openForm(null)}>+ Add provider</button>
    </div>
    ${st.msg ? html`<div class="text-sm mb-3 text-gray-700">${st.msg}</div>` : null}
    ${st.err ? html`<div class="text-sm mb-3 text-red-700">${st.err}</div>` : null}
    ${st.test ? html`<div class=${'text-sm mb-3 ' + (st.test.ok === false ? 'text-red-700' : (st.test.ok ? 'text-green-700' : 'text-gray-600'))}>${st.test.msg}</div>` : null}
    ${(() => {
        // Three arms, not two: loading paints nothing, a FAILED check says the check failed (never
        // "payments are broken"), and only a real answer states whether a buyer can pay. A banner
        // that paints when the read failed would tell the operator to fix a problem nobody measured.
        const s = st._status || {};
        if (s.loading || !s.data && !s.err) return null;
        if (!s.data) return html`<div class="card mb-3" data-pay-status="unknown" style="border-left:4px solid #94a3b8"><strong>Could not check whether buyers can pay.</strong> The check itself did not answer (${s.err || 'no reason given'}), so this is not a report that payments are broken.</div>`;
        const d = s.data;
        if (d.upgrade_path && d.upgrade_path !== 'request') return html`<div class="card mb-3" data-pay-status="ok" style="border-left:4px solid #16a34a"><strong>Buyers can pay.</strong> A customer who presses Upgrade reaches a real payment page (${d.upgrade_path === 'checkout' ? 'your connected provider' : 'a hosted payment page on one of your plans'}).</div>`;
        return html`<div class="card mb-3" data-pay-status="blocked" style="border-left:4px solid #f59e0b"><strong>Buyers cannot pay yet.</strong> ${d.message || 'No payment provider is connected on this installation, so nothing can be charged.'} Connect a provider below and press <strong>Test key</strong> to prove the key works; until then every Upgrade press is recorded as a plan request you can act on.</div>`;
      })()}
    <div class="card mb-3" data-pay-instructions="1">
      <h3 class="font-bold mb-1">How a customer pays you</h3>
      <p class="text-sm text-gray-500 mb-2">With no card provider connected, a plan request is the buying path: the customer presses &ldquo;Request the plan&rdquo; and a request is filed here for you. Write how you take payment — bank details, an invoice, any rail of your own — and the same words reach the customer on their Plan &amp; billing screen and in the receipt email they get the moment they ask. Leave it empty and nothing is shown; nothing here ever charges anyone.</p>
      ${st._payErr ? html`<div class="text-sm mb-2 text-red-700" data-pay-readerr="1">The saved words could not be read (${st._payErr}), so this box may not show what is published. Reload before saving.</div>` : null}
      <textarea id="pp-pay-instructions" data-pay-field="1" class="border rounded px-3 py-2 w-full text-sm" rows="4" placeholder="e.g. Pay by bank transfer to Acme Ltd, sort code 00-00-00, account 12345678, and put your account name as the reference. A person on our team switches your plan on as soon as it lands." value=${st.pay || ''} onInput=${(e) => { st.pay = e.target.value; }}></textarea>
      <div class="flex items-center gap-3 mt-2">
        <button class="btn btn-sm btn-blue" disabled=${st.payBusy} onClick=${savePay}>Save</button>
        <span class=${'text-sm ' + ((st.payMsg || '').indexOf('Not saved') === 0 ? 'text-red-700' : 'text-gray-700')} data-pay-msg="1">${st.payMsg || (st._paySet ? 'Published to customers who ask to buy.' : 'Nothing written yet — nothing is shown to customers.')}</span>
      </div>
    </div>
    ${st.list === null ? html`<div class="card text-center text-gray-400 py-8">Loading...</div>`
      : rows.length === 0 ? html`<div class="card text-center text-gray-400 py-8">No payment provider is connected yet. Add your Stripe or PayPal keys so checkout and the inbound payment webhooks can work.</div>`
      : html`<div class="card p-0 overflow-hidden"><table class="table">
          <thead><tr><th>Provider</th><th>Secret key</th><th>Webhook secret</th><th>Encrypted</th><th>Base URL</th><th>Status</th><th>Actions</th></tr></thead>
          <tbody>${rows.map(r => html`<tr>
            <td class="font-medium">${r.provider_type}</td>
            <td class="font-mono text-xs text-gray-500">${r.api_key_masked || 'not set'}</td>
            <td class="font-mono text-xs text-gray-500">${r.webhook_secret_masked || 'not set'}</td>
            <td class="text-xs whitespace-nowrap" data-pp-posture>key ${ppPostureCell(r.api_key_set, r.api_key_sealed)} webhook ${ppPostureCell(r.webhook_secret_set, r.webhook_secret_sealed)}</td>
            <td class="text-xs text-gray-500">${r.base_url || 'default'}</td>
            <td>${r.is_active ? html`<span class="badge badge-green">Active</span>` : html`<span class="badge badge-red">Inactive</span>`}</td>
            <td><button class="btn btn-sm" disabled=${st.busy} onClick=${() => testKey(r.provider_type, '')}>Test stored key</button>
              <button class="btn btn-sm" style="margin-left:8px" disabled=${st.busy} onClick=${() => openForm(r)}>Edit</button>
              <button class="btn btn-sm btn-red" style="margin-left:8px" disabled=${st.busy} onClick=${() => remove(r)}>Delete</button></td>
          </tr>`)}</tbody></table></div>`}
    ${st.form && st.form.open ? PaymentProviderModal({ st, closeForm, submit, testKey }) : null}
  </div>`;
};


const PaymentProviderModal = ({ st, closeForm, submit, testKey }) => {
  const f = st.form;
  const inp = 'border rounded px-3 py-2 w-full text-sm';
  return html`<div class="modal" onClick=${e => e.target === e.currentTarget && closeForm()}>
    <div class="modal-content">
      <h3 class="text-lg font-bold mb-4">${f.edit ? 'Edit' : 'Add'} payment provider</h3>
      <div class="space-y-3">
        <div><label class="block text-xs font-medium mb-1">Provider</label>
          <input class=${inp} list="pp-kinds" placeholder="stripe" value=${f.provider_type} disabled=${f.edit}
            onInput=${e => { f.provider_type = e.target.value; }} />
          <datalist id="pp-kinds"><option value="stripe"></option><option value="paypal"></option></datalist>
          <div class="text-xs text-gray-400 mt-1">stripe and paypal have an inbound webhook receiver in this app; any other value is stored but nothing reads it.</div></div>
        <div><label class="block text-xs font-medium mb-1">Secret key${f.edit ? ' (leave blank to keep the stored one)' : ''}</label>
          <input class=${inp} type="password" autocomplete="new-password" value=${f.api_key} onInput=${e => { f.api_key = e.target.value; }} /></div>
        <div><label class="block text-xs font-medium mb-1">Webhook signing secret${f.edit ? ' (leave blank to keep the stored one)' : ''}</label>
          <input class=${inp} type="password" autocomplete="new-password" value=${f.webhook_secret} onInput=${e => { f.webhook_secret = e.target.value; }} />
          <div class="text-xs text-gray-400 mt-1">The key your own inbound payment events are verified against — the address is shared, every account's secret is checked, and an event can only ever act on the session it names. In Stripe, add <strong>one</strong> webhook endpoint pointed at <code>/api/v1/webhooks/stripe</code> and paste its signing secret here: Stripe issues a different secret per endpoint, and this field holds one, so a second endpoint could never be verified.</div></div>
        <div><label class="block text-xs font-medium mb-1">Base URL (optional)</label>
          <input class=${inp} placeholder="https://api.stripe.com" value=${f.base_url} onInput=${e => { f.base_url = e.target.value; }} /></div>
        <div><label class="block text-xs font-medium mb-1">PayPal webhook ID (PayPal only)</label>
          <input class=${inp} placeholder="e.g. 1JE25837SA3087940" value=${f.webhook_id} onInput=${e => { f.webhook_id = e.target.value; }} />
          <div class="text-xs text-gray-400 mt-1">PayPal issues this when you register the webhook URL. PayPal's inbound events are authenticated by asking PayPal whether a delivery's signature is real, and that question needs this id, so without it an inbound PayPal event is <strong>refused</strong> (424) rather than acted on — an unverified event must never complete a payment or create an account. Also put the REST credentials in Secret key as <code>client_id:client_secret</code>.</div></div>
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" checked=${f.is_active} onChange=${e => { f.is_active = e.target.checked; }} /> Active — this account's own row is the one your checkout and inbound payment events use</label>
        ${f.err ? html`<div class="text-sm text-red-700">${f.err}</div>` : null}
      </div>
      ${st.test ? html`<div class=${'text-sm mt-3 ' + (st.test.ok === false ? 'text-red-700' : (st.test.ok ? 'text-green-700' : 'text-gray-600'))}>${st.test.msg}</div>` : null}
      <div class="flex justify-end gap-2 mt-4">
        <button class="btn btn-outline" disabled=${f.busy} onClick=${closeForm}>Cancel</button>
        <button class="btn btn-outline" disabled=${f.busy} title="Asks Stripe whether the key in the box works. Saves nothing." onClick=${() => testKey(f.provider_type, f.api_key)}>Test key</button>
        <button class="btn" disabled=${f.busy} onClick=${submit}>${f.edit ? 'Save' : 'Add'}</button>
      </div>
    </div>
  </div>`;
};

// ── EMAIL PROVIDER (system email — the platform-wide mail credential) ─────────────────────────────
// Every transactional mail this installation sends (the credentials mail a new signup needs to log in,
// password resets, purchase confirmations) leaves through `admin_settings.email`. Its API existed with
// NO screen: the only way to set the platform mail credential was the raw JSON debug action in the
// Operator Console, and nothing anywhere said whether a mail had actually left (David's rule: a
// backend route with no UI is a defect). Five sibling consoles ship this screen; this one did not.
//
// The LAST SEND line is the answer to the question the program asks — did the customer's mail leave?
// `configured` only says a provider is stored. `last_send` is written by the SEND FUNNEL
// (`email::send_email_request`, the choke point every transactional type passes through) and by the
// test button below, and is read back from `GET /api/v1/admin/email-settings`.

const EmailProvider = () => {
  const st = viewState('email-provider', { cfg: null, providers: [], last: null, log: [], logOptOut: 0, configured: false, provider: 'smtp', err: null, msg: null, busy: false, testing: false, test: null, testTo: '', credentialPresent: false, sealed: false, reset: null, resetBusy: '' });
  // `api_key` / `smtp_password` come back MASKED (••••••••) when a value is stored; the server keeps
  // the stored secret when it reads the mask back, so sending the field unchanged never clears it.
  const TEXT_FIELDS = [['from_name', 'From name'], ['from_address', 'From address'], ['domain', 'Mailgun domain'], ['api_url', 'Provider API URL'], ['smtp_host', 'SMTP host'], ['smtp_port', 'SMTP port'], ['smtp_username', 'SMTP username']];
  const load = async () => {
    try {
      const d = await API.get('/admin/email-settings');
      st.cfg = d.config || {};
      st.providers = d.providers || [];
      st.configured = !!d.configured;
      st.provider = d.provider || st.cfg.provider || 'smtp';
      if (!st.cfg.provider) st.cfg.provider = st.provider;
      st.last = d.last_send || null;
      // The HISTORY beside the one-slot line above: a credentials mail refused at signup
      // stays readable here after any later mail succeeds. A failed read must never break
      // the screen, so it degrades to an empty list.
      try { const l = await API.get('/admin/email-log'); st.log = (l && l.sends) || []; st.logWithheld = (l && l.withheld_7d) || 0; st.logOptOut = (l && l.opt_out_7d) || 0; }
      catch (e) { st.log = []; }
      // Measured by the API off the STORED row; `configured` says a provider is saved, it does not
      // say the copy in the database is encrypted. Both facts are shown, neither is assumed.
      st.credentialPresent = d.credential_present === true;
      st.sealed = d.sealed === true;
      st.err = null;
    } catch (e) { st.err = e.message; }
    renderApp();
  };
  if (!st._loaded) { st._loaded = true; load(); }
  const save = async () => {
    st.busy = true; st.msg = null; st.err = null; renderApp();
    try {
      const body = {};
      Object.keys(st.cfg || {}).forEach(k => { if (k !== 'api_key_set' && k !== 'smtp_password_set') body[k] = st.cfg[k]; });
      body.provider = st.provider;
      await API.put('/admin/email-settings', body);
      st.msg = 'Saved — sends from now on use this provider.';
    } catch (e) { st.err = 'Not saved: ' + e.message; }
    st.busy = false; await load();
  };
  const sendTest = async () => {
    st.testing = true; st.test = null; renderApp();
    try {
      const to = (st.testTo || '').trim();
      st.test = await API.post('/admin/email-settings/test' + (to ? '?to=' + encodeURIComponent(to) : ''));
    } catch (e) { st.test = { success: false, detail: e.message }; }
    st.testing = false; await load();
  };
  // The operator's remedy for "the credentials mail never arrived" (cron 2026-10-31). Parity with
  // FunnelSwift and ADASwift: a customer who receives no mail from this app cannot use "forgot
  // password" either, so the panel has to be able to issue the reset itself. The server answers with
  // its own sentence in every arm, and that sentence is what the operator sees — never a guess.
  const sendReset = async (email) => {
    if (!email) return;
    st.resetBusy = email; st.reset = null; renderApp();
    try {
      st.reset = { email, ...(await API.post('/admin/email-log/send-reset', { email })) };
    } catch (e) {
      st.reset = { email, sent: false, message: e.message };
    }
    st.resetBusy = ''; renderApp();
  };
  const inp = 'border rounded px-3 py-2 w-full text-sm';
  const cfg = st.cfg || {};
  // A withheld send is NOT a failure (2026-10-14). `email::send_email_request` records a
  // reserved/harness recipient as ok:false with a `withheld:` detail, because nothing was
  // attempted — so the line must not tell the operator a customer got nothing.
  const withheld = !!(st.last && !st.last.ok && /^(withheld|recipient-refused)/i.test(String(st.last.detail || '')));
  return html`<div>
    <div class="flex items-center justify-between mb-4">
      <div><h2 class="text-xl font-bold">Email Provider</h2>
        <p class="text-sm text-gray-500">The mail service this installation sends through. Every account's transactional mail — a new signup's credentials, password resets, purchase confirmations — leaves through this provider unless that account has saved its own mail server under Settings.</p></div>
      <span class=${'badge ' + (st.configured ? 'badge-green' : 'badge-yellow')}>${st.configured ? ('configured · ' + (st.provider || '')) : 'not configured'}</span>
    </div>
    ${st.err ? html`<div class="text-sm mb-3 text-red-700">${st.err}</div>` : null}
    ${st.msg ? html`<div class="text-sm mb-3 text-green-700">${st.msg}</div>` : null}
    ${st.cfg === null ? html`<div class="card text-center text-gray-400 py-8">Loading...</div>` : html`
    <div class="card mb-4">
      <h3 class="font-semibold mb-2">Last transactional email</h3>
      ${(!st.last || typeof st.last !== 'object')
        ? html`<div class="text-sm text-gray-400">No transactional email has been attempted yet on this installation.</div>`
        : html`<div class=${st.last.ok ? 'text-sm text-green-700' : (withheld ? 'text-sm text-amber-700' : 'text-sm text-red-700')}>
            ${st.last.ok ? '✅ Last email accepted by the provider'
              : withheld ? '⛔ Last email was NOT SENT — the recipient is a reserved/test address that can never receive mail, so nothing was attempted and no customer mail was affected'
              : '❌ Last email was NOT delivered — the customer received nothing'}
            <span class="text-gray-500">· ${st.last.at ? new Date(st.last.at).toLocaleString() : 'time not recorded'} · "${st.last.subject || ''}" to ${st.last.to || ''}</span>
          </div>
          ${(!st.last.ok && st.last.detail) ? html`<div class=${'text-sm mt-1 ' + (withheld ? 'text-amber-700' : 'text-red-700')}>${st.last.detail}</div>` : null}`}
    </div>
    <div class="card mb-4">
      <h3 class="font-semibold mb-2">Recent sends</h3>
      <p class="text-sm text-gray-500 mb-2">The last 50 transactional emails this installation accounted for, newest first. The line above answers only "what happened to the most recent one" — this history keeps a credentials mail that failed at signup visible after any later mail succeeds. Reserved test addresses are not listed: ${st.logWithheld || 0} of those withheld in the last 7 days, and none of them were attempts. A refusal for an address on the <b>do-not-mail list</b> IS listed, because that is a real person to act on — ${st.logOptOut || 0} in the last 7 days${(st.logOptOut || 0) > 0 ? ', listed below' : ''}. <b>sent</b> means the provider accepted it, <b>failed</b> means the provider refused it, <b>not sent (do-not-mail)</b> means the compliance gate stopped it: that customer asked us to stop, or their address hard-bounced.</p>
      ${(!st.log || !st.log.length)
        ? html`<div class="text-sm text-gray-400">No sends recorded yet.</div>`
        : html`<div class="overflow-x-auto"><table class="w-full text-sm"><thead><tr class="text-left text-gray-500"><th class="py-1 pr-3">When</th><th class="py-1 pr-3">To</th><th class="py-1 pr-3">Subject</th><th class="py-1 pr-3">Outcome</th><th class="py-1">Sign-in help</th></tr></thead><tbody>
            ${st.log.map(s => {
              // A do-not-mail refusal is a person to act on, not a probe: the server classifies each
              // row (`opt_out`) with the same rule it counts `opt_out_7d` with, and the detail phrase
              // is the fallback for a payload from an older binary.
              const isOptOut = s.status === 'withheld' && (s.opt_out === true || /do-not-mail list/i.test(String(s.detail || '')));
              const label = s.status === 'sent' ? 'sent' : (s.status === 'withheld' ? (isOptOut ? 'not sent (do-not-mail)' : 'withheld') : 'failed');
              const tone = 'py-1 ' + (s.status === 'sent' ? 'text-green-700' : (s.status === 'withheld' ? 'text-amber-700' : 'text-red-700'));
              return html`<tr class="border-t" data-send-opt-out=${isOptOut ? '1' : '0'}><td class="py-1 pr-3 text-gray-500">${s.at ? new Date(s.at).toLocaleString() : ''}</td><td class="py-1 pr-3">${s.to || ''}</td><td class="py-1 pr-3">${s.subject || ''}</td><td class=${tone}>${label}${s.detail ? html`<div class="text-xs text-gray-500">${s.detail}</div>` : null}</td><td class="py-1"><button class="btn btn-sm btn-outline" data-send-reset=${s.to || ''} disabled=${st.resetBusy === s.to} onClick=${() => sendReset(s.to)}>${st.resetBusy === s.to ? 'Sending…' : 'Send reset'}</button></td></tr>`;
            })}
          </tbody></table></div>`}
      ${st.reset ? html`<div data-send-reset-result=${st.reset.reason || (st.reset.sent ? 'sent' : 'failed')} class=${'text-sm mt-2 ' + (st.reset.sent ? 'text-green-700' : (st.reset.withheld ? 'text-amber-700' : 'text-red-700'))}>${st.reset.message || 'No answer from the server.'}</div>` : null}
    </div>
    <div class="card mb-4">
      <h3 class="font-semibold mb-2">Provider</h3>
      <div class="grid grid-cols-2 gap-3">
        <div><label class="block text-xs font-medium mb-1">Provider</label>
          <select class=${inp} value=${st.provider} onChange=${e => { st.provider = e.target.value; st.cfg.provider = e.target.value; }}>
            ${(st.providers.length ? st.providers : [{ value: 'smtp', label: 'SMTP' }]).map(p => html`<option value=${p.value}>${p.label || p.value}</option>`)}
          </select></div>
        <div><label class="block text-xs font-medium mb-1">From name</label>
          <input class=${inp} value=${cfg.from_name || ''} onInput=${e => { st.cfg.from_name = e.target.value; }} /></div>
        <div><label class="block text-xs font-medium mb-1">From address</label>
          <input class=${inp} value=${cfg.from_address || ''} onInput=${e => { st.cfg.from_address = e.target.value; }} />
          <div class="text-xs text-gray-400 mt-1">The address every transactional mail is sent from (must be a verified sender at the provider).</div></div>
        ${TEXT_FIELDS.filter(f => f[0] !== 'from_address' && f[0] !== 'from_name').map(f => html`<div><label class="block text-xs font-medium mb-1">${f[1]}</label>
          <input class=${inp} value=${cfg[f[0]] || ''} onInput=${e => { st.cfg[f[0]] = e.target.value; }} /></div>`)}
        <div class="col-span-2"><label class="block text-xs font-medium mb-1">Operator alert inbox</label>
          <input class=${inp} data-operator-alert="email" placeholder="you@yourcompany.com" value=${cfg.operator_alert_email || ''} onInput=${e => { st.cfg.operator_alert_email = e.target.value; }} />
          <div class="text-xs text-gray-400 mt-1">Where a customer's plan request is emailed the moment they ask for a paid plan — from the dashboard's Upgrade button or a pick on the pricing page. Leave it empty and nothing is sent; the request still appears in Plan requests. This message always leaves through the provider above, never the customer's own mail server.</div></div>
        <div><label class="block text-xs font-medium mb-1">API key ${cfg.api_key ? '(stored — leave as it is to keep it)' : ''}</label>
          <input class=${inp} type="password" autocomplete="new-password" value=${cfg.api_key || ''} onInput=${e => { st.cfg.api_key = e.target.value; }} /></div>
        <div><label class="block text-xs font-medium mb-1">SMTP password ${cfg.smtp_password ? '(stored — leave as it is to keep it)' : ''}</label>
          <input class=${inp} type="password" autocomplete="new-password" value=${cfg.smtp_password || ''} onInput=${e => { st.cfg.smtp_password = e.target.value; }} /></div>
      </div>
      <div class="flex items-center gap-2 mt-4">
        <button class="btn" disabled=${st.busy} onClick=${save}>${st.busy ? 'Saving...' : 'Save provider'}</button>
        <span class="text-xs text-gray-400">Secrets are never shown back in full; the badge says whether the saved copy is encrypted at rest.</span>
        ${st.credentialPresent ? (st.sealed
          ? html`<span class="badge badge-green" data-email-posture="sealed">🔒 encrypted at rest</span>`
          : html`<span class="badge badge-red" data-email-posture="plain">⚠ stored in the clear</span>`)
        : html`<span class="text-xs text-gray-400" data-email-posture="none">no credential saved yet</span>`}
      </div>
    </div>
    <div class="card">
      <h3 class="font-semibold mb-2">Send a test email</h3>
      <div class="text-sm text-gray-500 mb-2">Sends one real message through the SAVED provider and records it on the Last transactional email line above, so you can prove the mail path without waiting for a signup. Leave the box empty to send to your own address. An address that cannot receive mail is withheld — nothing leaves the building and the line says so.</div>
      <div class="flex items-center gap-2">
        <input class="${inp}" style="max-width:320px" placeholder="someone@example.com (optional)" value=${st.testTo} onInput=${e => { st.testTo = e.target.value; }} />
        <button class="btn" disabled=${st.testing} onClick=${sendTest}>${st.testing ? 'Sending...' : 'Send test email'}</button>
      </div>
      ${st.test ? html`<div class=${'text-sm mt-2 ' + (st.test.success ? 'text-green-700' : 'text-amber-700')}>${st.test.success ? 'Sent — ' : 'Not sent — '}${st.test.detail || ''}</div>` : null}
    </div>`}
  </div>`;
};


const IntegrationCenter = () => {
  const st = viewState('integration', {
    catalogue: null, loaded: false, err: null,
    connected: {}, statusLoaded: false,
    active: null, filter: 'All',
    form: {}, mbCfg: null, busy: false, testing: false, msg: null, testMsg: null,
    list: [], showModal: false, editItem: null, search: '',
  });

  const admin = isOperatorSession();

  const loadCatalogue = async () => {
    try {
      const d = await API.get('/integration-catalogue');
      st.catalogue = Array.isArray(d) ? d : (d.items || []);
      st.err = null;
    } catch (e) { st.catalogue = []; st.err = (e && e.message) || 'Could not load the catalogue'; }
    st.loaded = true; renderApp();
  };
  const loadTargets = async () => { try { const data = await API.get('/integration-targets'); st.list = Array.isArray(data) ? data : (data.targets || []); renderApp(); } catch (e) { console.error(e); } };

  // Each card's CONNECTED state comes from that provider's own config endpoint — never invented.
  const refreshStatus = async () => {
    const set = (k, connected, detail) => { st.connected[k] = { connected: !!connected, detail: detail || '' }; renderApp(); };
    const read = async (k, fn) => { try { const v = await fn(); set(k, v.connected, v.detail); } catch (e) { set(k, false, ''); } };
    await Promise.all([
      read('marketing_boost', async () => { const c = await API.get('/marketing-boost/config'); return { connected: !!(c && c.key_set), detail: (c && c.key_hint) || '' }; }),
      read('stripe', async () => { const d = await API.get('/payment-providers'); const items = (d && d.items) || []; return { connected: items.length > 0, detail: items.map(i => i.provider_type).filter(Boolean).join(', ') }; }),
      read('email', async () => { const d = await API.get('/admin/email-settings'); return { connected: !!(d && (d.configured || d.credential_present)), detail: (d && d.provider) || '' }; }),
      read('coreswift', async () => { const s = await API.get('/integrations/coreswift/status'); return { connected: !!(s && s.connected), detail: (s && s.base_url) || '' }; }),
      read('funnelswift', async () => { const s = await API.get('/admin/provisioning-config'); return { connected: !!(s && (s.enabled === true)), detail: '' }; }),
    ]);
    st.statusLoaded = true; renderApp();
  };
  // First render only — AFTER every loader it calls has been initialised (t_2af593d1: the call used
  // to sit above this const, so opening the tab threw "Cannot access 'refreshStatus' before
  // initialization" and the screen never loaded).
  if (!st._loaded) { st._loaded = true; loadCatalogue(); loadTargets(); refreshStatus(); }

  const items = st.catalogue || [];
  const connectedCount = items.filter(p => st.connected[p.key] && st.connected[p.key].connected).length;
  const categories = ['All'].concat(Array.from(new Set(items.map(p => p.category).filter(Boolean))));
  const shown = items.filter(p => st.filter === 'All' || p.category === st.filter);

  const openConnect = async (p) => {
    st.active = p.key; st.form = {}; st.msg = null; st.testMsg = null; st.mbCfg = null; renderApp();
    if (p.key === 'marketing_boost') { try { st.mbCfg = await API.get('/marketing-boost/config'); renderApp(); } catch (e) {} }
    if (p.key === 'funnelswift') { try { const s = await API.get('/admin/provisioning-config'); st.form.enabled = !!(s && s.enabled); st.form.entry_plan_slug = (s && s.entry_plan_slug) || ''; renderApp(); } catch (e) {} }
  };
  const closeConnect = () => { st.active = null; st.form = {}; st.msg = null; st.testMsg = null; renderApp(); };

  const inp = (k, label, opts) => {
    const o = opts || {};
    return html`<div>
      <label class="block text-xs font-medium mb-1 text-gray-500">${label}</label>
      ${o.readOnly
        ? html`<div class="text-sm font-semibold">${o.value || ''}</div>`
        : html`<input class="input" type=${o.type || 'text'} placeholder=${o.placeholder || ''} value=${st.form[k] || ''} onInput=${e => { st.form[k] = e.target.value; }} />`}
    </div>`;
  };

  const connectForm = () => {
    const k = st.active;
    const p = items.find(x => x.key === k) || {};
    const heading = p.name || 'Connect';
    const category = p.category || '';
    const signup = p.signup_url;
    const desc = 'Connect your ' + heading + ' account to sync contacts, fire tags, and trigger workflows. Enter the values from your ' + heading + ' dashboard below.';
    const mbSender = (st.mbCfg && st.mbCfg.sender) || '3822-4706';
    const mbLabel = (st.mbCfg && st.mbCfg.business_label) || 'this account';
    const canTest = k === 'marketing_boost' || k === 'stripe' || k === 'email' || k === 'coreswift';

    const save = async () => {
      st.busy = true; st.msg = null; renderApp();
      try {
        if (k === 'marketing_boost') {
          const body = {};
          const a = (st.form.api_key || '').trim(); if (a) body.api_key = a;
          const bn = (st.form.business_number || '').trim(); if (bn) body.business_number = bn;
          await API.put('/marketing-boost/config', body);
          st.msg = 'Saved.';
        } else if (k === 'stripe') {
          const body = { provider_type: 'stripe', is_active: true };
          if ((st.form.api_key || '').trim()) body.api_key = st.form.api_key.trim();
          if ((st.form.webhook_secret || '').trim()) body.webhook_secret = st.form.webhook_secret.trim();
          await API.post('/payment-providers', body);
          st.msg = 'Saved the stripe configuration.';
        } else if (k === 'email') {
          const body = {};
          ['smtp_host', 'smtp_port', 'smtp_username', 'from_address', 'from_name', 'domain'].forEach(f => { if ((st.form[f] || '').trim()) body[f] = st.form[f].trim(); });
          if ((st.form.smtp_password || '').trim()) body.smtp_password = st.form.smtp_password;
          body.provider = (st.form.provider || 'smtp');
          await API.put('/admin/email-settings', body);
          st.msg = 'Saved — sends from now on use this provider.';
        } else if (k === 'coreswift') {
          const body = { provider: 'coreswift' };
          if ((st.form.api_key || '').trim()) body.api_key = st.form.api_key.trim();
          if ((st.form.base_url || '').trim()) body.base_url = st.form.base_url.trim();
          await API.post('/provider-keys', body);
          st.msg = 'Saved the CoreSwift key.';
        } else if (k === 'funnelswift') {
          const body = { enabled: !!st.form.enabled };
          if ((st.form.entry_plan_slug || '').trim()) body.entry_plan_slug = st.form.entry_plan_slug.trim();
          await API.put('/admin/provisioning-config', body);
          st.msg = 'Saved the FunnelSwift tag provisioning.';
        }
        await refreshStatus();
      } catch (e) { st.msg = 'Not saved: ' + ((e && e.message) || e); }
      st.busy = false; renderApp();
    };

    // System email (operator): one plain-text message to one address from the PLATFORM sender.
    // It shares the cap, the do-not-mail list and the delivery log with every system mail.
    const sendSys = async () => {
      if (!(st.sysTo || '').trim() || !(st.sysSubject || '').trim() || !(st.sysBody || '').trim()) {
        st.sysMsg = 'Fill in the recipient, the subject and the message.'; renderApp(); return;
      }
      st.sysBusy = true; st.sysMsg = null; renderApp();
      try {
        const r = await API.post('/admin/system-email', { to: st.sysTo.trim(), subject: st.sysSubject.trim(), body: st.sysBody });
        st.sysMsg = (r && r.message) || (r && r.sent ? 'Sent.' : 'Not sent.');
        if (r && r.sent) { st.sysTo = ''; st.sysSubject = ''; st.sysBody = ''; }
      } catch (e) { st.sysMsg = 'Not sent: ' + ((e && e.message) || e); }
      st.sysBusy = false; renderApp();
    };

    const test = async () => {
      st.testing = true; st.testMsg = null; renderApp();
      try {
        if (k === 'marketing_boost') {
          const r = await API.post('/marketing-boost/config/test', {});
          st.testMsg = (r && r.message) || 'Test complete.';
        } else if (k === 'stripe') {
          const res = await fetch(window.location.origin + '/api/v1/payment-providers/stripe/test', { method: 'POST', headers: Object.assign({ 'Content-Type': 'application/json' }, API.token ? { 'Authorization': 'Bearer ' + API.token } : {}), body: JSON.stringify({ api_key: (st.form.api_key || '').trim() }) });
          let j = {}; try { j = await res.json(); } catch (e) {}
          st.testMsg = (j.message || (res.ok ? 'Key accepted' : 'The test could not run'));
        } else if (k === 'email') {
          const r = await API.post('/admin/email-settings/test');
          st.testMsg = (r && r.success) ? 'Sent — ' + (r.detail || '') : 'Not sent — ' + ((r && r.detail) || '');
        } else if (k === 'coreswift') {
          const s = await API.get('/integrations/coreswift/status');
          st.testMsg = (s && s.connected) ? 'Connected to ' + (s.base_url || 'CoreSwift') : 'Not connected';
        }
      } catch (e) { st.testMsg = 'Test failed: ' + ((e && e.message) || e); }
      st.testing = false; renderApp();
    };

    let fields = null;
    if (k === 'marketing_boost') {
      fields = html`<div class="space-y-3">
        ${inp('api_key', 'Api Key', { type: 'password', placeholder: 'Paste the reward-delivery API key' })}
        <div>
          <label class="block text-xs font-medium mb-1 text-gray-500">Sender</label>
          <div class="text-sm font-semibold" data-mb-sender="1">${mbSender}</div>
          <div class="text-xs text-gray-400">read-only — same for every account</div>
        </div>
        <div style="display:flex;gap:10px;align-items:flex-end">
          <div style="flex:1">${inp('business_number', 'Business number', { placeholder: '6111' })}</div>
          <div class="text-sm text-gray-500" style="padding-bottom:6px" data-mb-business-label="1">${mbLabel}</div>
        </div>
      </div>`;
    } else if (k === 'stripe') {
      fields = html`<div class="space-y-3">
        ${inp('api_key', 'Stripe secret key', { type: 'password', placeholder: 'sk_live_…' })}
        ${inp('webhook_secret', 'Webhook signing secret', { type: 'password', placeholder: 'whsec_…' })}
      </div>`;
    } else if (k === 'email') {
      fields = html`<div class="space-y-3">
        ${inp('smtp_host', 'SMTP host', { placeholder: 'smtp.mailgun.org' })}
        ${inp('smtp_port', 'SMTP port', { placeholder: '587' })}
        ${inp('smtp_username', 'SMTP username', {})}
        ${inp('smtp_password', 'SMTP password', { type: 'password' })}
        ${inp('from_address', 'From address', {})}
      </div>`;
    } else if (k === 'coreswift') {
      fields = html`<div class="space-y-3">
        ${inp('api_key', 'CoreSwift API key', { type: 'password', placeholder: 'Paste the CoreSwift API key' })}
        ${inp('base_url', 'Base URL', { placeholder: 'http://127.0.0.1:8084' })}
      </div>`;
    } else if (k === 'funnelswift') {
      fields = html`<div class="space-y-3">
        <label class="flex items-center gap-2 text-sm"><input type="checkbox" checked=${!!st.form.enabled} onChange=${e => { st.form.enabled = e.target.checked; renderApp(); }} /> Turn tag provisioning on (a FunnelSwift tag that names this app mints a free account)</label>
        ${inp('entry_plan_slug', 'Entry plan slug', { placeholder: 'free' })}
      </div>`;
    }

    return html`<div style="max-width:720px">
      <div style="font-size:12px;color:#94a3b8;margin-bottom:6px">Integrations › ${heading}</div>
      <h2 class="text-xl font-bold mb-1" data-connect-heading="1">${heading}</h2>
      ${category ? html`<div class="badge badge-blue" style="margin-bottom:10px" data-connect-category="1">${category}</div>` : null}
      <p class="text-sm text-gray-500 mb-5" data-connect-desc="1">${desc}</p>
      <div class="card" style="margin-bottom:16px">${fields}</div>
      <div style="display:flex;gap:10px;margin-bottom:16px">
        <button class="btn" onClick=${save} disabled=${st.busy}>${st.busy ? 'Saving…' : 'Save'}</button>
        <button class="btn" onClick=${closeConnect} style="background:0 0;border:1px solid #cbd5e1;color:#475569">Cancel</button>
        ${canTest ? html`<button class="btn" onClick=${test} disabled=${st.testing} style="background:0 0;border:1px solid #cbd5e1;color:#475569">${st.testing ? 'Testing…' : 'Test'}</button>` : null}
      </div>
      ${st.msg ? html`<div style="margin-bottom:12px;padding:10px 14px;border:1px solid #cbd5e1;background:#f8fafc;color:#1e293b;border-radius:8px;font-size:13px">${st.msg}</div>` : null}
      ${st.testMsg ? html`<div style="margin-bottom:12px;padding:10px 14px;border:1px solid #cbd5e1;background:#f8fafc;color:#1e293b;border-radius:8px;font-size:13px">${st.testMsg}</div>` : null}
      ${k === 'email' ? html`<div class="card" style="margin-bottom:16px;display:flex;flex-direction:column;gap:8px" data-sys-email="1">
        <div>
          <div class="font-semibold">Send a system email</div>
          <div class="text-xs text-gray-500">One plain-text message to one address, from the platform sender. The hourly send cap, the do-not-mail list and the delivery log all apply — nothing is sent through a customer's mail server.</div>
        </div>
        <input class="input" data-sys-to="1" placeholder="Recipient address" value=${st.sysTo || ''} onInput=${e => { st.sysTo = e.target.value; }} />
        <input class="input" data-sys-subject="1" placeholder="Subject" value=${st.sysSubject || ''} onInput=${e => { st.sysSubject = e.target.value; }} />
        <textarea class="input" data-sys-body="1" rows="5" placeholder="Message (plain text)" value=${st.sysBody || ''} onInput=${e => { st.sysBody = e.target.value; }}></textarea>
        <div style="display:flex;gap:10px;align-items:center">
          <button class="btn" data-sys-send="1" onClick=${sendSys} disabled=${st.sysBusy}>${st.sysBusy ? 'Sending…' : 'Send system email'}</button>
        </div>
        ${st.sysMsg ? html`<div style="padding:10px 14px;border:1px solid #cbd5e1;background:#f8fafc;color:#1e293b;border-radius:8px;font-size:13px" data-sys-msg="1">${st.sysMsg}</div>` : null}
      </div>` : null}
      ${signup ? html`<p class="text-sm text-gray-500">Sign up at <a href=${signup} target="_blank" rel="noopener">${signup.replace(/^https?:\/\/(www\.)?/, '')}</a></p>` : null}
    </div>`;
  };

  const show = (item) => { st.editItem = item || {}; st.formSeeded = false; st.showModal = true; renderApp(); };
  const hide = () => { st.showModal = false; renderApp(); };
  const saveTarget = async (data) => { try { if (st.editItem && st.editItem.id) { await API.put('/integration-targets/' + st.editItem.id, data); } else { await API.post('/integration-targets', data); } hide(); loadTargets(); } catch (e) { alert('Error: ' + e.message); } };
  const removeTarget = async (id) => { if (!confirm('Delete this integration?')) return; await API.del('/integration-targets/' + id); loadTargets(); };
  const filteredTargets = st.list.filter(it => !st.search || (it.name || '').toLowerCase().includes(st.search.toLowerCase()) || (it.provider || '').toLowerCase().includes(st.search.toLowerCase()));

  if (st.active) return connectForm();

  return html`<div>
    <div style="margin-bottom:16px">
      <h2 class="text-xl font-bold" data-integration-center="1">Integrations</h2>
      <p class="text-sm text-gray-500">Connect IncentiveSwift to ${items.length} apps and services across ${categories.length - 1} categories.</p>
      <div class="text-sm text-gray-600" data-connected-count=${connectedCount} style="margin-top:4px">${connectedCount} Connected</div>
    </div>
    ${st.err ? html`<div style="margin-bottom:12px;padding:10px 14px;border:1px solid #fecaca;background:#fef2f2;color:#991b1b;border-radius:8px;font-size:13px">${st.err}</div>` : null}
    <div class="flex gap-2 mb-4" data-category-filter="1">
      ${categories.map(c => html`<button class="btn btn-sm ${st.filter === c ? '' : 'btn-outline'}" onClick=${() => { st.filter = c; renderApp(); }} data-category=${c}>${c}</button>`)}
    </div>
    <div style="display:grid;grid-template-columns:repeat(auto-fill,minmax(240px,1fr));gap:16px">
      ${shown.map(p => {
        const conn = st.connected[p.key];
        const isConn = conn && conn.connected;
        const operatorOnly = p.admin_only && !admin;
        return html`<div class="card" data-provider-card=${p.key} style="padding:16px;display:flex;flex-direction:column;gap:10px">
          <div>
            <div class="font-semibold" data-provider-name=${p.key}>${p.name}</div>
            <div class="text-xs text-gray-500">${p.category || ''}</div>
          </div>
          <div class="text-xs ${isConn ? 'text-green-700' : 'text-gray-400'}" data-connected=${p.key}>${isConn ? 'Connected' + (conn.detail ? ' · ' + conn.detail : '') : 'Not connected'}</div>
          <div class="flex items-center gap-3" style="margin-top:auto">
            ${p.signup_url ? html`<a class="text-xs text-blue-600" href=${p.signup_url} target="_blank" rel="noopener">Sign up at ${p.signup_url.replace(/^https?:\/\/(www\.)?/, '')}</a>` : null}
            ${operatorOnly
              ? html`<span class="text-xs text-gray-400" data-operator-only=${p.key}>Operator only</span>`
              : html`<button class="btn btn-sm" data-connect=${p.key} onClick=${() => openConnect(p)}>Connect</button>`}
          </div>
        </div>`;
      })}
    </div>
    <div style="margin-top:28px;border-top:1px solid #e2e8f0;padding-top:20px">
      <div class="flex items-center justify-between mb-3">
        <div><h3 class="font-semibold">Delivery webhooks</h3><p class="text-sm text-gray-500">Webhook targets this account's campaign events post to.</p></div>
        <input class="input" style="width:190px" placeholder="Search..." value=${st.search} onInput=${e => { st.search = e.target.value; renderApp(); }} />
      </div>
      <button class="btn mb-3" onClick=${() => show()}>+ Add webhook target</button>
      <div class="space-y-3">
        ${filteredTargets.length === 0 ? html`<div class="card text-center text-gray-500 py-6">No webhook targets yet.</div>` : filteredTargets.map(item => html`<div class="card p-3 flex items-center justify-between">
          <div>
            <div class="font-medium">${item.name || 'Unnamed'}</div>
            <div class="text-xs text-gray-500">${item.provider || 'Unknown'} ${item.api_key ? '· API Key: ' + item.api_key.substring(0, 8) + '...' : ''}</div>
          </div>
          <div class="flex gap-2">
            <button class="text-blue-600 text-sm" onClick=${() => show(item)}>Edit</button>
            <button class="text-red-600 text-sm" onClick=${() => removeTarget(item.id)}>Delete</button>
          </div>
        </div>`)}
      </div>
    </div>
    ${st.showModal ? IntegrationModal({ st, show, hide, save: saveTarget }) : null}
  </div>`;
};


const IntegrationModal = ({ st, show, hide, save }) => {
  const item = st.editItem || {};
  // `viewState(name, defaults)` returns the SHARED state OBJECT (`S.views[name]`), never a
  // [state, setter] pair — the old destructured call threw
  // `TypeError: viewState is not a function or its return value is not iterable` the moment
  // '+ Add Integration' was clicked, so this modal had never once rendered (real Chromium,
  // kanban t_244bf427). The draft lives in the shared object and is seeded from the row ON OPEN
  // (`show()` clears `formSeeded`), so typing survives the re-render every keystroke triggers and
  // opening a second row can never show the first one's values. Same shape as TagModal (t_286aead1).
  // The API's column is `provider`, not `software_type`: measured, a body carrying software_type
  // answered 200 and stored provider='webhook', so the typed software type was silently dropped.
  const form = viewState('integration_form', { name: '', provider: '', api_key: '', webhook_url: '' });
  if (!st.formSeeded) {
    form.name = item.name || '';
    form.provider = item.provider || '';
    form.api_key = item.api_key || '';
    form.webhook_url = item.webhook_url || '';
    st.formSeeded = true;
  }
  const submit = () => { save({ ...form }); };
  return html`<div class="fixed inset-0 bg-black bg-opacity-30 flex items-center justify-center z-50" onClick=${hide}>
    <div class="bg-white rounded-xl p-6 w-96 shadow-xl" onClick=${e => e.stopPropagation()}>
      <h3 class="font-bold mb-4">${item.id ? 'Edit' : 'Add'} Integration</h3>
      <div class="space-y-3">
        <div><label class="block text-xs font-medium mb-1">Name</label><input class="border rounded px-3 py-2 w-full text-sm" value=${form.name} onInput=${e => { form.name = e.target.value; renderApp(); }} /></div>
        <div><label class="block text-xs font-medium mb-1">Provider</label><input class="border rounded px-3 py-2 w-full text-sm" placeholder="e.g. CoreSwift CRM, Mailgun" value=${form.provider} onInput=${e => { form.provider = e.target.value; renderApp(); }} /></div>
        <div><label class="block text-xs font-medium mb-1">API Key</label><input class="border rounded px-3 py-2 w-full text-sm" type="password" value=${form.api_key} onInput=${e => { form.api_key = e.target.value; renderApp(); }} /></div>
        <div><label class="block text-xs font-medium mb-1">Webhook URL (optional)</label><input class="border rounded px-3 py-2 w-full text-sm" value=${form.webhook_url} onInput=${e => { form.webhook_url = e.target.value; renderApp(); }} /></div>
      </div>
      <div class="flex justify-end gap-2 mt-4">
        <button class="px-4 py-1.5 text-sm rounded border" onClick=${hide}>Cancel</button>
        <button class="px-4 py-1.5 text-sm rounded bg-blue-600 text-white" onClick=${submit}>Save</button>
      </div>
    </div>
  </div>`;
};

// ---- REWARD DELIVERY (Dining Advantage / RedeemVacations) ----

const MarketingBoost = () => {
  const st = viewState('marketing-boost', { cfg: null, loaded: false, msg: null, err: null, busy: false, testing: false, test: null, business: '', key: '' });
  const load = async () => {
    try { st.cfg = await API.get('/marketing-boost/config'); }
    catch (e) { st.err = e.message; }
    st.loaded = true; renderApp();
  };
  if (!st._loaded) { st._loaded = true; load(); }

  const save = async () => {
    st.busy = true; st.msg = null; st.err = null; renderApp();
    try {
      const body = {};
      const bn = (st.business || '').trim();
      if (bn && bn !== (st.cfg && st.cfg.business_number)) body.business_number = bn;
      const k = (st.key || '').trim();
      if (k) body.api_key = k;
      st.cfg = await API.put('/marketing-boost/config', body);
      st.msg = 'Saved.'; st.key = '';
    } catch (e) { st.err = e.message; }
    st.busy = false; renderApp();
  };

  const test = async () => {
    st.testing = true; st.test = null; renderApp();
    try { st.test = await API.post('/marketing-boost/config/test', {}); }
    catch (e) { st.test = { ok: false, message: e.message }; }
    st.testing = false; renderApp();
  };

  const card = (title, body) => html`<div class="card" style="margin-bottom:16px">${title ? html`<h3 class="font-semibold text-gray-700 mb-1">${title}</h3>` : null}${body}</div>`;

  if (st.loaded && st.cfg && !st.cfg.is_portfolio) {
    return card('Reward delivery', html`<p style="color:#b45309">Reward delivery is only available on portfolio accounts.</p>`);
  }

  const cfg = st.cfg || {};
  return html`
    <div style="max-width:720px">
      <h2 class="text-lg font-bold text-gray-800" style="margin-bottom:14px">Integration Center → Reward delivery</h2>
      ${st.err ? html`<div style="margin-bottom:12px;padding:10px 14px;border:1px solid #fecaca;background:#fef2f2;color:#991b1b;border-radius:8px;font-size:13px">${st.err}</div>` : null}
      ${st.msg ? html`<div style="margin-bottom:12px;padding:10px 14px;border:1px solid #bbf7d0;background:#f0fdf4;color:#166534;border-radius:8px;font-size:13px">${st.msg}</div>` : null}

      ${card('Connection', html`
        <div style="display:flex;gap:22px;flex-wrap:wrap">
          <div><div style="font-size:11px;color:#64748b;font-weight:700;letter-spacing:.06em">SENDER</div><div style="font-size:15px;font-weight:600">${cfg.sender || '3822-4706'}</div><div style="font-size:12px;color:#64748b">same for every account</div></div>
          <div><div style="font-size:11px;color:#64748b;font-weight:700;letter-spacing:.06em">BUSINESS</div><div style="font-size:15px;font-weight:600">${cfg.business_number || '6111'}</div><div style="font-size:12px;color:#64748b">${cfg.business_label || 'this account'}</div></div>
          <div><div style="font-size:11px;color:#64748b;font-weight:700;letter-spacing:.06em">API KEY</div><div style="font-size:15px;font-weight:600">${cfg.key_set ? html`Set ${cfg.key_hint || ''}` : html`<span style="color:#b45309">Not set</span>`}</div></div>
        </div>
      `)}

      ${card('Business number', html`
        <p style="font-size:13px;color:#475569;margin-bottom:8px">The number this account's cards are issued under. Shown as <strong>${cfg.business_label || 'this account'}</strong>.</p>
        <input class="input" style="max-width:220px" placeholder="6111" value=${st.business || cfg.business_number || ''} onInput=${e => { st.business = e.target.value; }} />
      `)}

      ${card('API key', html`
        <p style="font-size:13px;color:#475569;margin-bottom:8px">Paste a new key to store it (encrypted at rest) or rotate the current one. The key is never shown back in full — only that one is set.</p>
        <input class="input" type="password" autocomplete="new-password" style="max-width:360px" placeholder="Paste the reward-delivery API key" value=${st.key} onInput=${e => { st.key = e.target.value; }} />
      `)}

      <div style="display:flex;gap:10px;margin-bottom:16px">
        <button class="btn" onClick=${save} disabled=${st.busy}>${st.busy ? 'Saving…' : 'Save'}</button>
        <button class="btn" onClick=${test} disabled=${st.testing} style="background:0 0;border:1px solid #cbd5e1;color:#475569">${st.testing ? 'Testing…' : 'Test'}</button>
      </div>

      ${st.test ? html`<div style="padding:10px 14px;border:1px solid ${st.test.ok ? '#bbf7d0' : '#fecaca'};background:${st.test.ok ? '#f0fdf4' : '#fef2f2'};color:${st.test.ok ? '#166534' : '#991b1b'};border-radius:8px;font-size:13px">${st.test.message}</div>` : null}

      <p style="font-size:12px;color:#64748b">A win on a hotel savings card is handed to <strong>RedeemVacations</strong> and a win on a dining voucher to <strong>Dining Advantage</strong>; the brand emails the card itself. The console records <em>sent to RedeemVacations</em> or <em>sent to Dining Advantage</em>, not <em>delivered</em>, because the brand mails the card and sends back no receipt.</p>
    </div>
  `;
};

// ---- TAGS ----

register({
  nav: [
  {
    "order": 16,
    "id": "integration",
    "label": "Integration Center",
    "icon": "\ud83d\udd17"
  },
  {
    "order": 16.5,
    "id": "marketing-boost",
    "label": "Reward delivery",
    "icon": "\ud83d\udcc8"
  },
  {
    "order": 17,
    "id": "payment-providers",
    "label": "Payment Providers",
    "icon": "\ud83d\udcb3",
    "adminOnly": true
  },
  {
    "order": 18,
    "id": "email-provider",
    "label": "Email Provider",
    "icon": "\ud83d\udce7",
    "adminOnly": true
  },
  {
    "order": 38,
    "id": "mcp",
    "label": "MCP",
    "icon": "\ud83e\udd16"
  }
],
  views: { 'integration': IntegrationCenter, 'marketing-boost': MarketingBoost, 'payment-providers': PaymentProviders, 'email-provider': EmailProvider, 'mcp': Mcp },
});


/* ── inline guide for the screens this module owns ────────────────────────────────────────
   David's rule: the guide lives where the user does the thing. Keeping it here means the
   screen, its nav line and its guide are ONE unit — deleting this file removes all three. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {
  "integration": { title: "Integration Center", desc: "Connect IncentiveSwift to your other tools so leads and rewards flow automatically.", actions: ["Review the available connections", "Connect one"] , guideHref: '/admin-guide.html#integration' },
  "payment-providers": { title: "Payment Providers", desc: "The Stripe or PayPal account you collect through, and the webhook signing secret your account's inbound payment events are verified with — every account's own secret authenticates its own deliveries. The keys are never shown back in full; the Encrypted column states whether the saved copy is encrypted at rest.", actions: ["Add your Stripe or PayPal keys", "Replace a stored key by typing a new one", "Mark a provider inactive to take it out of use", "Test a key before you rely on it"] , guideHref: '/admin-guide.html#payment-providers' },
  "email-provider": { title: "Email Provider", desc: "The platform-wide mail server every outgoing message goes through: its host, port, credentials and the from-address, with a Test button that sends one message. Changing it here changes the sender for every account on this deployment.", actions: ["Review the current mail server", "Send a test message", "Save a change"] , guideHref: '/admin-guide.html#email-provider' },
  "mcp": { title: "MCP (AI assistant access)", desc: "The connection an AI assistant uses to read and act on this account through the Model Context Protocol. Your console key is shown once and can be copied here; an assistant uses it as a bearer token against the MCP endpoint, and it carries the same permissions as the operator signed in.", actions: ["Show your MCP key", "Copy it into the assistant's configuration", "Replace the key if it has been shared by mistake"] , guideHref: '/admin-guide.html#mcp' },
  "marketing-boost": { title: "Reward delivery", desc: "Reward delivery for Dining Advantage dining vouchers and RedeemVacations hotel savings cards. Paste the reward-delivery API key here (stored encrypted, never shown back), check the sender and the business number your cards are issued under, and press Test. A win is recorded as sent to Dining Advantage or sent to RedeemVacations — the brand mails the card, so it is never 'delivered'.", actions: ["Paste or rotate the API key", "Set the account's business number", "Press Test to prove the key works"] , guideHref: '/admin-guide.html#marketing-boost' }
});
