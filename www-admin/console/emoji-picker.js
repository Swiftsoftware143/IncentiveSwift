/* IncentiveSwift — one emoji picker, reused beside every message field (David, 2027-01-01).
 *
 * HOW IT IS USED
 *   Put a button beside the field (in its formatting row, not floating over the text):
 *
 *     <button type="button" data-emoji-btn="email_body_editor"
 *             aria-haspopup="dialog" aria-expanded="false"
 *             aria-label="Insert emoji" class="emoji-btn">😀</button>
 *
 *   `data-emoji-btn` is the id of the field (textarea or input) the emoji goes into. The click is
 *   delegated from the document, so a re-render of the template never leaves a dead button.
 *
 * WHAT IT DOES
 *   - Search by name and keyword ("smile", "happy", "grin", "dog", "fire"), categories, recents.
 *   - Inserts AT THE CURSOR and keeps focus in the field (dispatches `input` so the existing
 *     onInput handler saves the new value — no second state copy).
 *   - Enter in the search inserts the first result; Escape / click-outside closes; arrow keys move
 *     through the results; every emoji carries its proper name as its label.
 *   - Recents: last 24, kept in this browser only (localStorage), never sent anywhere.
 *   - No message is stored here: the emoji is plain UTF-8 text in the message body.
 *   - Skin tones are NOT offered (the spec makes them optional and off by default); adding them
 *     later means one tone selector that re-maps the base emoji, never five grid cells per emoji.
 *
 * SMS COUNTER
 *   window.ISEmoji.segmentInfo(text) returns { encoding, length, segments, limit, remaining }.
 *   An emoji leaves the 7-bit GSM alphabet, so the message becomes UCS-2: 70 characters in one
 *   text and 67 per part when split (instead of 160 / 153). The SMS wording field uses this to
 *   show the real count and warn before a message silently costs an extra segment.
 */
import { EMOJI, EMOJI_CATEGORIES } from './emoji-data.js';

const RECENT_KEY = 'swift.emoji.recent';
const MAX_RECENT = 24;
const PAGE = 96; // how many cells are mounted at once (the grid is lazy; 1,870 emoji never all mount)

const CAT_LABELS = {
  recent: 'Recently used',
  smileys: 'Smileys',
  people: 'People',
  animals: 'Animals',
  food: 'Food',
  activity: 'Activity',
  travel: 'Travel',
  objects: 'Objects',
  symbols: 'Symbols',
  flags: 'Flags',
};

const BY_EMOJI = new Map(EMOJI.map((r) => [r[0], r]));

function readRecents() {
  try {
    const raw = JSON.parse(localStorage.getItem(RECENT_KEY) || '[]');
    return Array.isArray(raw) ? raw.filter((e) => typeof e === 'string' && BY_EMOJI.has(e)) : [];
  } catch (_) {
    return [];
  }
}

function saveRecent(emoji) {
  let list = readRecents().filter((e) => e !== emoji);
  list.unshift(emoji);
  list = list.slice(0, MAX_RECENT);
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(list));
  } catch (_) {
    /* storage full or blocked: recents simply do not persist */
  }
  return list;
}

// ── search ─────────────────────────────────────────────────────────────────────────────────────

function matches(row, terms) {
  const name = row[1].toLowerCase();
  const keywords = row[2];
  return terms.every((t) => name.includes(t) || keywords.includes(t));
}

function score(row, terms) {
  const name = row[1].toLowerCase();
  const first = terms[0];
  // An exact name, then a keyword that is a whole word ("smile" -> grinning face, which is
  // tagged smile), then a name that starts with the term, then a name that merely contains it.
  // Ties keep the data file's order, so the most common emoji wins.
  if (name === terms.join(' ')) return 0;
  if (row[2].split(' ').includes(first)) return 1;
  if (name.startsWith(first)) return 2;
  if (name.includes(first)) return 3;
  return 4;
}

function search(query) {
  const terms = query.toLowerCase().trim().split(/\s+/).filter(Boolean);
  if (!terms.length) return [];
  const scored = [];
  for (let i = 0; i < EMOJI.length; i++) {
    const row = EMOJI[i];
    if (!matches(row, terms)) continue;
    scored.push([score(row, terms), i, row]);
  }
  scored.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  return scored.map((s) => s[2]);
}

// ── SMS segment counting (GSM-7 vs UCS-2) ─────────────────────────────────────────────────────

// GSM 03.38 basic alphabet (1 unit each). Everything else forces UCS-2.
const GSM_BASIC =
  '@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞÆæßÉ !"#¤%&\'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà';
// These count as TWO units each in GSM-7 (escape-prefixed).
const GSM_EXT = '^{}\\[~]|€';

export function segmentInfo(text) {
  const s = String(text == null ? '' : text);
  let gsm = true;
  let units = 0;
  for (const ch of s) {
    if (GSM_BASIC.includes(ch)) {
      units += 1;
    } else if (GSM_EXT.includes(ch)) {
      units += 2;
    } else {
      gsm = false;
      break;
    }
  }
  if (gsm) {
    const single = 160;
    const multi = 153;
    const segments = units <= single ? (units === 0 ? 0 : 1) : Math.ceil(units / multi);
    const limit = segments <= 1 ? single : multi * segments;
    return {
      encoding: 'GSM-7',
      length: units,
      characters: [...s].length,
      segments,
      limit,
      remaining: Math.max(0, limit - units),
    };
  }
  // UCS-2: count UTF-16 code units the way the SMS gateway does (an emoji is 2).
  const u = s.length;
  const single = 70;
  const multi = 67;
  const segments = u <= single ? 1 : Math.ceil(u / multi);
  const limit = segments <= 1 ? single : multi * segments;
  return {
    encoding: 'UCS-2',
    length: u,
    characters: [...s].length,
    segments,
    limit,
    remaining: Math.max(0, limit - u),
  };
}

// ── insertion ─────────────────────────────────────────────────────────────────────────────────

function insertAtCursor(field, text) {
  const isField = field && (field.tagName === 'TEXTAREA' || field.tagName === 'INPUT');
  if (!isField) return;
  const start =
    typeof field.selectionStart === 'number' ? field.selectionStart : field.value.length;
  const end = typeof field.selectionEnd === 'number' ? field.selectionEnd : start;
  const before = field.value.slice(0, start);
  const after = field.value.slice(end);
  const next = before + text + after;
  field.value = next;
  const caret = (before + text).length;
  try {
    field.setSelectionRange(caret, caret);
  } catch (_) {
    /* an input type that does not support selection: the value is still set */
  }
  // The templates save on `input`; dispatching it updates the one state copy, exactly as typing does.
  field.dispatchEvent(new Event('input', { bubbles: true }));
  field.focus();
}

// ── the panel ─────────────────────────────────────────────────────────────────────────────────

let panel = null; // { el, button, field, ... }
let lastFocus = null;

function closePanel(restoreFocus) {
  if (!panel) return;
  const { el, button, field } = panel;
  document.removeEventListener('pointerdown', onDocPointerDown, true);
  document.removeEventListener('keydown', onDocKeyDown, true);
  window.removeEventListener('resize', onReposition);
  el.remove();
  if (button && button.setAttribute) button.setAttribute('aria-expanded', 'false');
  panel = null;
  if (restoreFocus && field && field.focus) field.focus();
  else if (lastFocus && lastFocus.focus) lastFocus.focus();
  lastFocus = null;
}

function onDocPointerDown(e) {
  if (!panel) return;
  if (panel.el.contains(e.target)) return;
  if (panel.button && panel.button.contains(e.target)) return;
  closePanel(false);
}

function onDocKeyDown(e) {
  if (panel && e.key === 'Escape') {
    e.preventDefault();
    closePanel(true);
  }
}

function onReposition() {
  if (panel) positionPanel(panel.el, panel.button);
}

function positionPanel(el, button) {
  const r = button.getBoundingClientRect();
  const w = 344;
  const maxH = 420;
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  let left = Math.min(Math.max(8, r.left), Math.max(8, vw - w - 8));
  const below = vh - r.bottom - 12;
  const above = r.top - 12;
  const openUp = below < 280 && above > below;
  el.style.left = left + 'px';
  el.style.width = Math.min(w, vw - 16) + 'px';
  if (openUp) {
    el.style.bottom = Math.max(8, vh - r.top + 6) + 'px';
    el.style.top = 'auto';
    el.style.maxHeight = Math.min(maxH, above) + 'px';
  } else {
    el.style.top = r.bottom + 6 + 'px';
    el.style.bottom = 'auto';
    el.style.maxHeight = Math.min(maxH, Math.max(240, below)) + 'px';
  }
}

function buildPanel(button, field) {
  const el = document.createElement('div');
  el.className = 'emoji-panel';
  el.setAttribute('role', 'dialog');
  el.setAttribute('aria-label', 'Emoji picker');
  el.dataset.emojiPanel = '1';
  el.style.cssText =
    'position:fixed;z-index:9999;background:#fff;color:#0f172a;border:1px solid #cbd5e1;' +
    'border-radius:12px;box-shadow:0 12px 32px rgba(15,23,42,.18);display:flex;flex-direction:column;' +
    'overflow:hidden;font:14px/1.4 system-ui,sans-serif';

  const top = document.createElement('div');
  top.style.cssText = 'padding:8px;border-bottom:1px solid #e2e8f0;display:flex;gap:6px;align-items:center';
  const search = document.createElement('input');
  search.type = 'search';
  search.id = 'emoji-search';
  search.placeholder = 'Search emoji (smile, dog, fire…)';
  search.setAttribute('aria-label', 'Search emoji');
  search.autocomplete = 'off';
  search.style.cssText =
    'flex:1;min-width:0;border:1px solid #cbd5e1;border-radius:8px;padding:6px 8px;font:inherit';
  top.appendChild(search);
  el.appendChild(top);

  const tabs = document.createElement('div');
  tabs.className = 'emoji-tabs';
  tabs.setAttribute('role', 'tablist');
  tabs.setAttribute('aria-label', 'Emoji categories');
  tabs.style.cssText =
    'display:flex;gap:4px;padding:6px 8px;overflow-x:auto;border-bottom:1px solid #e2e8f0';
  el.appendChild(tabs);

  const grid = document.createElement('div');
  grid.className = 'emoji-grid';
  grid.setAttribute('role', 'listbox');
  grid.setAttribute('aria-label', 'Emojis');
  grid.style.cssText =
    'display:grid;grid-template-columns:repeat(8,1fr);gap:2px;padding:6px;overflow-y:auto;' +
    'min-height:120px;flex:1';
  el.appendChild(grid);

  const foot = document.createElement('div');
  foot.className = 'emoji-foot';
  foot.setAttribute('aria-live', 'polite');
  foot.style.cssText = 'padding:4px 8px;font-size:11px;color:#64748b;border-top:1px solid #e2e8f0';
  el.appendChild(foot);

  document.body.appendChild(el);
  const state = {
    el,
    button,
    field,
    search,
    tabs,
    grid,
    foot,
    category: 'smileys',
    results: [],
    mounted: 0,
    active: -1,
    recents: readRecents(),
  };
  return state;
}

function rowsFor(st, query) {
  if (query.trim()) return search(query);
  if (st.category === 'recent') {
    return st.recents.map((e) => BY_EMOJI.get(e)).filter(Boolean);
  }
  return EMOJI.filter((r) => r[3] === st.category);
}

function renderTabs(st) {
  st.tabs.innerHTML = '';
  const cats = st.recents.length ? ['recent', ...EMOJI_CATEGORIES] : EMOJI_CATEGORIES;
  for (const c of cats) {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = c === 'recent' ? '🕘' : CAT_LABELS[c];
    b.dataset.emojiCat = c;
    b.title = CAT_LABELS[c];
    b.setAttribute('role', 'tab');
    b.setAttribute('aria-selected', String(st.category === c));
    b.setAttribute('aria-label', CAT_LABELS[c]);
    b.style.cssText =
      'border:0;border-radius:6px;padding:3px 8px;font:12px/1.6 inherit;cursor:pointer;white-space:nowrap;' +
      (st.category === c ? 'background:#2563eb;color:#fff' : 'background:#f1f5f9;color:#334155');
    b.addEventListener('click', () => {
      st.category = c;
      st.search.value = '';
      renderTabs(st);
      renderResults(st, st.search.value);
      st.search.focus();
    });
    st.tabs.appendChild(b);
  }
}

function cellFor(row) {
  const [emoji, name] = row;
  const b = document.createElement('button');
  b.type = 'button';
  b.textContent = emoji;
  b.dataset.emoji = emoji;
  b.setAttribute('role', 'option');
  b.setAttribute('aria-label', name);
  b.title = name;
  b.tabIndex = -1;
  b.style.cssText =
    'border:0;background:transparent;cursor:pointer;border-radius:8px;font-size:22px;' +
    'line-height:1;padding:6px 0;min-height:36px;min-width:36px';
  b.addEventListener('click', () => choose(emoji));
  b.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      choose(emoji);
    }
  });
  return b;
}

function mountMore(st) {
  const rows = st.results;
  const end = Math.min(rows.length, st.mounted + PAGE);
  for (let i = st.mounted; i < end; i++) {
    st.grid.appendChild(cellFor(rows[i]));
  }
  st.mounted = end;
  updateFoot(st);
}

function updateFoot(st) {
  const total = st.results.length;
  st.foot.textContent = total
    ? `${total} emoji${total === 1 ? '' : 's'} — Enter inserts the first, Esc closes`
    : 'No emoji matches that search.';
}

function renderResults(st, query) {
  st.results = rowsFor(st, query);
  st.mounted = 0;
  st.active = -1;
  st.grid.innerHTML = '';
  st.grid.scrollTop = 0;
  mountMore(st);
}

function focusCell(st, idx) {
  const cells = st.grid.querySelectorAll('[data-emoji]');
  if (!cells.length) return;
  if (idx >= cells.length - 4 && st.mounted < st.results.length) mountMore(st);
  const all = st.grid.querySelectorAll('[data-emoji]');
  const clamped = Math.max(0, Math.min(idx, all.length - 1));
  st.active = clamped;
  all[clamped].focus({ preventScroll: false });
}

function choose(emoji) {
  if (!panel) return;
  const field = panel.field;
  const st = panel;
  st.recents = saveRecent(emoji);
  insertAtCursor(field, emoji);
  closePanel(true);
}

function fieldText(field) {
  return field && typeof field.value === 'string' ? field.value : '';
}

export function togglePicker(button, targetId) {
  if (panel && panel.button === button) {
    closePanel(true);
    return;
  }
  if (panel) closePanel(false);
  const field = document.getElementById(targetId);
  if (!field) return;
  lastFocus = document.activeElement;
  const st = buildPanel(button, field);
  panel = st;
  button.setAttribute('aria-expanded', 'true');

  const currentCat = st.recents.length ? 'recent' : 'smileys';
  st.category = currentCat;
  renderTabs(st);
  renderResults(st, '');
  positionPanel(st.el, button);

  st.search.addEventListener('input', () => {
    const q = st.search.value;
    if (q.trim()) {
      // While searching, no tab is active.
      st.tabs.querySelectorAll('[role=tab]').forEach((t) => t.setAttribute('aria-selected', 'false'));
    } else {
      renderTabs(st);
    }
    renderResults(st, q);
  });
  st.search.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      focusCell(st, 0);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (st.results.length) choose(st.results[0][0]);
    }
  });
  st.grid.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowRight') {
      e.preventDefault();
      focusCell(st, st.active + 1);
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault();
      if (st.active <= 0) st.search.focus();
      else focusCell(st, st.active - 1);
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      focusCell(st, st.active + 8);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (st.active < 8) st.search.focus();
      else focusCell(st, st.active - 8);
    }
  });
  st.grid.addEventListener('scroll', () => {
    if (st.grid.scrollTop + st.grid.clientHeight >= st.grid.scrollHeight - 120) mountMore(st);
  });

  document.addEventListener('pointerdown', onDocPointerDown, true);
  document.addEventListener('keydown', onDocKeyDown, true);
  window.addEventListener('resize', onReposition);
  st.search.focus();
  // Keep the field's text visible behind the panel; nothing is written until a pick.
  void fieldText(field);
}

// One delegated click listener for every `data-emoji-btn` button in the app.
document.addEventListener('click', (e) => {
  const btn = e.target && e.target.closest ? e.target.closest('[data-emoji-btn]') : null;
  if (!btn) return;
  e.preventDefault();
  togglePicker(btn, btn.getAttribute('data-emoji-btn'));
});

// The SMS counter helper + the picker's public surface (modules call it from templates).
if (typeof window !== 'undefined') {
  window.ISEmoji = { segmentInfo, togglePicker, insertAtCursor };
}
