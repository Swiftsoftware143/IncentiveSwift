#!/usr/bin/env node
/**
 * support-chat-console-proof.cjs — kanban t_e6fbea44
 *
 * Proves on the SERVED IncentiveSwift surfaces in real Chromium that the CoreSwift support chat sits
 * INSIDE the signed-in product:
 *   L1 a signed-in probe session boots the operator console (admin.incentiveswift.com)
 *   L2 the console loads the CoreSwift support widget (/s/<desk>/widget.js) addressed to the
 *      helpdesk's own desk (resolved at runtime from app.coreswiftcrm.com), exactly ONE bubble
 *   L3 the bubble answers from a PUBLISHED help article (the real widget path, clicked)
 *   L4 "Talk to a person" files ONE ticket into the SwiftSoftware desk and shows the reference
 *   L5 the ticket row exists in the CoreSwift database with the conversation attached
 *   L6 NO second chat: no NewOaks widget, one bubble, the floating Feedback button stands down
 *      while the chat holds the corner, and the bubble clears the guide "?" button
 *   L7 signing out removes the bubble and the panel
 *   D1 the customer dashboard (app.incentiveswift.com/dashboard/) mounts the same ONE bubble for a
 *      signed-in session, clears the guide "?" and answers from the published article
 *   Z  probe ticket + probe account removed; counters back to baseline
 *
 * Run: node scripts/support-chat-console-proof.cjs
 */
'use strict';

const crypto = require('crypto');
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');
const puppeteer = require('/usr/lib/node_modules/puppeteer');

const CHROME = process.env.CHROME_PATH || '/root/.cache/ms-playwright/chromium-1234/chrome-linux64/chrome';
const STAMP = String(Date.now()).slice(-7);
const PROBE_EMAIL = `probe-supportchat-${STAMP}@swiftsoftware.dev`;
const PROBE_NAME = 'Support Chat Probe';
const EVIDENCE_DIR = '/opt/swift/evidence/support-chat-incentiveswift-20261225';
const PSQL = '/opt/swift/bin/swift-psql.sh';
const IS_DB = 'incentiveswift';
const CS_DB = 'coreswift_crm';
const DESK = '7c1f787c-6f10-4c4d-ac24-71b82c38934e'; // SwiftSoftware (helpdesk_default_workspace)
const CS_BASE = 'https://app.coreswiftcrm.com';
const CONSOLE_URL = 'https://admin.incentiveswift.com/';
const DASH_URL = 'https://app.incentiveswift.com/dashboard/';

const PASS = [];
const FAIL = [];
function check(name, ok, detail) {
  (ok ? PASS : FAIL).push(name);
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `  [${detail}]` : ''}`);
}
function sql(db, q) {
  return execFileSync(PSQL, [db, '-Atc', q], { encoding: 'utf8' }).trim();
}
function b64url(buf) {
  return Buffer.from(buf).toString('base64').replace(/=+$/, '').replace(/\+/g, '-').replace(/\//g, '_');
}
function mintJwt(secret, sub, email, role, epoch) {
  const now = Math.floor(Date.now() / 1000);
  const head = b64url(JSON.stringify({ alg: 'HS256', typ: 'JWT' }));
  const body = b64url(JSON.stringify({ sub, aid: sub, email, role, iat: now, exp: now + 900, sv: Number(epoch) }));
  const sig = b64url(crypto.createHmac('sha256', secret).update(head + '.' + body).digest());
  return head + '.' + body + '.' + sig;
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function main() {
  fs.mkdirSync(EVIDENCE_DIR, { recursive: true });
  const baseTickets = Number(sql(CS_DB, 'SELECT count(*) FROM tickets'));
  const baseMsgs = Number(sql(CS_DB, 'SELECT count(*) FROM ticket_messages'));
  const baseNotifs = Number(sql(CS_DB, 'SELECT count(*) FROM notifications'));
  const baseNext = Number(sql(CS_DB, `SELECT next_number FROM helpdesk_ticket_counters WHERE tenant_id='${DESK}'`));
  const baseIsAccounts = Number(sql(IS_DB, 'SELECT count(*) FROM accounts'));

  // ── probe account (throwaway; the row is deleted in cleanup) ────────────────────────────
  const acctId = crypto.randomUUID();
  sql(IS_DB, `INSERT INTO accounts (id, tenant_id, email, name, role, sms_mode, credits_balance) VALUES ('${acctId}', '${acctId}', '${PROBE_EMAIL}', '${PROBE_NAME}', 'user', 'credits', 0)`);
  const acctRow = sql(IS_DB, `SELECT email||'|'||role||'|'||coalesce(session_epoch,0) FROM accounts WHERE id='${acctId}'`);
  const [aEmail, aRole, aEpoch] = acctRow.split('|');
  check('S1 a throwaway probe account exists', aEmail === PROBE_EMAIL, acctRow);
  const jwtSecret = execFileSync('docker', ['exec', 'incentiveswift', 'printenv', 'JWT_SECRET'], { encoding: 'utf8' }).trim();
  const token = mintJwt(jwtSecret, acctId, PROBE_EMAIL, aRole, aEpoch);

  const pageErrors = [];
  const netFails = [];
  let ticketNumber = null;
  let shotClosed = null;
  let shotOpen = null;
  let shotDash = null;
  const browser = await puppeteer.launch({
    headless: 'new',
    executablePath: CHROME,
    args: ['--no-sandbox', '--disable-dev-shm-usage', `--user-data-dir=/tmp/incentiveswift-supportchat-${STAMP}`],
  });

  let fatal = null;
  try {
    // ══ CONSOLE ═══════════════════════════════════════════════════════════════════════════
    const page = await browser.newPage();
    await page.setViewport({ width: 1440, height: 1000 });
    await page.setCacheEnabled(false);
    page.on('pageerror', (e) => pageErrors.push(String(e)));
    page.on('dialog', async (d) => { try { await d.accept(); } catch (_) {} });
    page.on('requestfailed', (r) => netFails.push(`${r.url()} ${(r.failure() || {}).errorText || ''}`));

    await page.goto(CONSOLE_URL, { waitUntil: 'domcontentloaded', timeout: 60000 });
    await page.evaluate((t, u) => {
      sessionStorage.setItem('is_token', t);
      sessionStorage.setItem('is_user', JSON.stringify(u));
    }, token, { email: PROBE_EMAIL, name: PROBE_NAME, role: aRole });
    await page.reload({ waitUntil: 'domcontentloaded', timeout: 60000 });

    // L1 the console boots signed in (the shell paints, the sign-in form is gone)
    await page.waitForFunction(() => !!document.querySelector('.avatar-menu-btn') || !!document.querySelector('input[type=password]'), { timeout: 30000 });
    const l1 = await page.evaluate(() => ({
      loginForm: !!document.querySelector('input[type=password]'),
      shell: !!document.querySelector('.avatar-menu-btn'),
    }));
    check('L1 the console boots signed in as the probe account (no sign-in form)', l1.shell && !l1.loginForm, JSON.stringify(l1));

    // L2 the support chat widget loads for the signed-in session, once
    await page.waitForSelector('.csb-fab', { timeout: 25000 });
    const l2 = await page.evaluate(() => {
      const chat = document.getElementById('incentiveswift-support-chat');
      const fabs = [...document.querySelectorAll('.csb-fab')];
      return {
        chatSrc: chat ? chat.getAttribute('src') : null,
        fabs: fabs.length,
        label: (fabs[0] && (fabs[0].innerText || fabs[0].getAttribute('aria-label'))) || '',
        style: (document.getElementById('incentiveswift-support-chat-style') || {}).textContent || '',
      };
    });
    check('L2a the in-app support widget is addressed to the helpdesk\'s own desk',
      l2.chatSrc === `${CS_BASE}/s/${DESK}/widget.js`, String(l2.chatSrc));
    check('L2b exactly ONE support bubble is mounted', l2.fabs === 1 && /Support/.test(l2.label), `fabs=${l2.fabs} label=${JSON.stringify(l2.label)}`);

    // L6 no second chat widget; feedback stands down; bubble clears the guide "?" and is hittable
    await page.waitForFunction(() => {
      const fb = document.getElementById('feedbackFab');
      return !!fb && getComputedStyle(fb).display === 'none';
    }, { timeout: 10000 }).catch(() => {});
    // The console's inline guide panel opens itself on a first visit and sits over the bottom-right
    // corner (z-index above the bubble). Close it the way a person does before judging the corner.
    const guideWasOpen = await page.evaluate(() => {
      const igp = document.getElementById('ig-panel');
      if (igp && getComputedStyle(igp).display !== 'none') {
        const c = document.getElementById('ig-close');
        if (c) { c.click(); return true; }
      }
      return false;
    });
    await sleep(300);
    const l6 = await page.evaluate(() => {
      const scripts = [...document.querySelectorAll('script[src]')].map((s) => s.getAttribute('src'));
      const fb = document.getElementById('feedbackFab');
      const rect = (sel) => { const el = document.querySelector(sel); if (!el) return null; const b = el.getBoundingClientRect(); if (!b.width) return null; return { l: b.left, t: b.top, r: b.right, b: b.bottom, cx: b.left + b.width / 2, cy: b.top + b.height / 2 }; };
      const fab = rect('.csb-fab');
      const ig = rect('#ig-toggle');
      const hit = fab ? document.elementFromPoint(fab.cx, fab.cy) : null;
      return {
        scripts,
        deskWidgets: scripts.filter((s) => /\/s\/[^/]+\/widget\.js/.test(s)),
        newoaks: scripts.filter((s) => /newoaks/i.test(s || '')),
        fbDisplay: fb ? getComputedStyle(fb).display : 'absent',
        iframes: [...document.querySelectorAll('iframe')].map((f) => f.src || '').filter((s) => /chat|widget|newoaks/i.test(s)),
        fab, ig,
        fabHittable: !!(hit && hit.closest('.csb-fab')),
      };
    });
    check('L6a no NewOaks (or other) chat widget on the signed-in console — only the CoreSwift one',
      l6.newoaks.length === 0 && l6.deskWidgets.length === 1 && l6.deskWidgets[0] === `${CS_BASE}/s/${DESK}/widget.js` && l6.iframes.length === 0,
      JSON.stringify({ deskWidgets: l6.deskWidgets, newoaks: l6.newoaks, iframes: l6.iframes }));
    check('L6b the floating Feedback button stands down while the support chat holds the corner',
      l6.fbDisplay === 'none', `display=${l6.fbDisplay}`);
    const overlap = l6.fab && l6.ig && !(l6.fab.r <= l6.ig.l || l6.fab.l >= l6.ig.r || l6.fab.b <= l6.ig.t || l6.fab.t >= l6.ig.b);
    check('L6c the support bubble does not overlap the console guide "?" and is itself the hit target',
      !!l6.fab && !!l6.ig && !overlap && l6.fabHittable === true,
      JSON.stringify({ fab: l6.fab, guide: l6.ig, overlap: !!overlap, hittable: l6.fabHittable }));

    shotClosed = path.join(EVIDENCE_DIR, 'console-support-chat-closed.png');
    await page.screenshot({ path: shotClosed });

    // L3 the bubble answers from a published help article
    await page.click('.csb-fab');
    await page.waitForSelector('#crm-support-root.on', { timeout: 15000 });
    const greet = await page.evaluate(() => document.querySelector('#csb-log').innerText);
    check('L3a the chat opens with a greeting', /What can we help you with/i.test(greet), greet.slice(0, 80).replace(/\n/g, ' '));
    await page.type('#csb-in', 'How do I export my contacts?');
    await page.click('#csb-send');
    await page.waitForSelector('.csb-art', { timeout: 20000 });
    const arts = await page.evaluate(() => [...document.querySelectorAll('.csb-art')].map((b) => b.innerText.trim()));
    check('L3b the chat offers the published article by title',
      arts.some((a) => /How do I export my contacts\?/i.test(a)), JSON.stringify(arts).slice(0, 160));

    // L4 "Talk to a person" files ONE ticket and shows the reference
    await page.evaluate(() => {
      const b = [...document.querySelectorAll('.csb-chip')].find((x) => /Talk to a person/i.test(x.textContent));
      if (b) b.click();
    });
    await page.waitForSelector('#csb-email', { timeout: 10000 });
    await page.type('#csb-name', PROBE_NAME);
    await page.type('#csb-email', PROBE_EMAIL);
    await page.click('.csb-go');
    await page.waitForFunction(() => /CS-\d+/.test(document.querySelector('#csb-log').innerText), { timeout: 20000 });
    const logText = await page.evaluate(() => document.querySelector('#csb-log').innerText);
    const m = logText.match(/CS-(\d+)/);
    ticketNumber = m ? Number(m[1]) : null;
    check('L4 the widget confirms a ticket reference', !!ticketNumber, `CS-${ticketNumber}`);
    shotOpen = path.join(EVIDENCE_DIR, 'console-support-chat-in-app.png');
    await page.screenshot({ path: shotOpen });

    // L5 the ticket row exists with the conversation attached
    const row = sql(CS_DB, `SELECT id||'|'||coalesce(number::text,'')||'|'||status||'|'||source||'|'||tenant_id||'|'||coalesce(contact_email,'') FROM tickets WHERE number=${ticketNumber} AND tenant_id='${DESK}'`);
    const parts = row ? row.split('|') : [];
    const ticketId = parts[0] || '';
    check('L5a the ticket is in the SwiftSoftware desk queue',
      parts.length === 6 && parts[1] === String(ticketNumber) && parts[4] === DESK, row || 'none');
    const conv = ticketId ? sql(CS_DB, `SELECT length(description)||'|'||(description LIKE '%Conversation from the website widget%')::text||'|'||(description LIKE '%export my contacts%')::text FROM tickets WHERE id='${ticketId}'`) : '';
    check('L5b the visitor\'s own words (the transcript) are attached to the ticket', /\|true\|true$/.test(conv), conv || 'none');

    // L7 signing out removes the bubble and the panel (real avatar-menu Logout control)
    await page.click('.avatar-menu-btn');
    await sleep(400);
    const clickedLogout = await page.evaluate(() => {
      const btns = [...document.querySelectorAll('button')];
      const b = btns.find((x) => /Logout/i.test(x.innerText || ''));
      if (!b) return false;
      b.click();
      return true;
    });
    await page.waitForFunction(() => !document.getElementById('incentiveswift-support-chat'), { timeout: 15000 });
    await sleep(300);
    const l7 = await page.evaluate(() => ({
      script: !!document.getElementById('incentiveswift-support-chat'),
      fabs: document.querySelectorAll('.csb-fab').length,
      root: !!document.getElementById('crm-support-root'),
      loginForm: !!document.querySelector('input[type=password]'),
    }));
    check('L7 sign-out removes the support chat from the page (sign-in form shows, no bubble)',
      !!clickedLogout && !l7.script && l7.fabs === 0 && !l7.root && l7.loginForm, JSON.stringify(l7));

    // ══ CUSTOMER DASHBOARD ════════════════════════════════════════════════════════════════
    const page2 = await browser.newPage();
    await page2.setViewport({ width: 1440, height: 1000 });
    await page2.setCacheEnabled(false);
    page2.on('pageerror', (e) => pageErrors.push('DASH ' + String(e)));
    page2.on('dialog', async (d) => { try { await d.accept(); } catch (_) {} });
    page2.on('requestfailed', (r) => netFails.push(`DASH ${r.url()} ${(r.failure() || {}).errorText || ''}`));
    await page2.goto(DASH_URL, { waitUntil: 'domcontentloaded', timeout: 60000 });
    await page2.evaluate((t, u) => {
      sessionStorage.setItem('is_token', t);
      sessionStorage.setItem('is_user', JSON.stringify(u));
      localStorage.setItem('ws_fs_token', t);
    }, token, { email: PROBE_EMAIL, name: PROBE_NAME, role: aRole });
    // A signed-out visitor at /dashboard/ is bounced to /login, so come back with the session set.
    await page2.goto(DASH_URL, { waitUntil: 'domcontentloaded', timeout: 60000 });
    await page2.waitForSelector('.csb-fab', { timeout: 25000 });
    // Close the page's own guide panel if it opened over the corner (first visit).
    await page2.evaluate(() => {
      const igp = document.getElementById('ig-panel');
      if (igp && getComputedStyle(igp).display !== 'none') {
        const c = document.getElementById('ig-close');
        if (c) c.click();
      }
    });
    await sleep(300);
    const d1 = await page2.evaluate(() => {
      const scripts = [...document.querySelectorAll('script[src]')].map((s) => s.getAttribute('src'));
      const chat = document.getElementById('incentiveswift-support-chat');
      const rect = (sel) => { const el = document.querySelector(sel); if (!el) return null; const b = el.getBoundingClientRect(); if (!b.width) return null; return { l: b.left, t: b.top, r: b.right, b: b.bottom, cx: b.left + b.width / 2, cy: b.top + b.height / 2 }; };
      const fab = rect('.csb-fab');
      const ig = rect('#ig-toggle');
      const hit = fab ? document.elementFromPoint(fab.cx, fab.cy) : null;
      return {
        chatSrc: chat ? chat.getAttribute('src') : null,
        fabs: document.querySelectorAll('.csb-fab').length,
        deskWidgets: scripts.filter((s) => /\/s\/[^/]+\/widget\.js/.test(s)),
        newoaks: scripts.filter((s) => /newoaks/i.test(s || '')),
        fab, ig, fabHittable: !!(hit && hit.closest('.csb-fab')),
      };
    });
    const dOverlap = d1.fab && d1.ig && !(d1.fab.r <= d1.ig.l || d1.fab.l >= d1.ig.r || d1.fab.b <= d1.ig.t || d1.fab.t >= d1.ig.b);
    check('D1a the customer dashboard mounts the same ONE CoreSwift bubble for the signed-in session',
      d1.fabs === 1 && d1.deskWidgets.length === 1 && d1.chatSrc === `${CS_BASE}/s/${DESK}/widget.js` && d1.newoaks.length === 0,
      JSON.stringify({ fabs: d1.fabs, chatSrc: d1.chatSrc, newoaks: d1.newoaks }));
    check('D1b the dashboard bubble clears the guide "?" and is itself the hit target',
      !!d1.fab && !!d1.ig && !dOverlap && d1.fabHittable === true,
      JSON.stringify({ fab: d1.fab, guide: d1.ig, overlap: !!dOverlap, hittable: d1.fabHittable }));
    shotDash = path.join(EVIDENCE_DIR, 'dashboard-support-chat-closed.png');
    await page2.screenshot({ path: shotDash });
    await page2.click('.csb-fab');
    await page2.waitForSelector('#crm-support-root.on', { timeout: 15000 });
    await page2.type('#csb-in', 'How do I export my contacts?');
    await page2.click('#csb-send');
    await page2.waitForSelector('.csb-art', { timeout: 20000 });
    const dArts = await page2.evaluate(() => [...document.querySelectorAll('.csb-art')].map((b) => b.innerText.trim()));
    check('D1c the dashboard chat answers from the same published article (no ticket filed)',
      dArts.some((a) => /How do I export my contacts\?/i.test(a)), JSON.stringify(dArts).slice(0, 160));

    check('Z0 no uncaught page error on either surface', pageErrors.length === 0, pageErrors.slice(0, 2).join(' | '));
  } catch (e) {
    fatal = e;
  } finally {
    await browser.close();
  }

  // ── cleanup: the probe ticket, its messages, the probe account ──────────────────────────
  if (ticketNumber) {
    const tid = sql(CS_DB, `SELECT id FROM tickets WHERE number=${ticketNumber} AND tenant_id='${DESK}'`);
    if (tid) {
      sql(CS_DB, `DELETE FROM ticket_messages WHERE ticket_id='${tid}'; DELETE FROM tickets WHERE id='${tid}';`);
    }
  }
  sql(IS_DB, `DELETE FROM accounts WHERE id='${acctId}';`);

  const leftTickets = Number(sql(CS_DB, `SELECT count(*) FROM tickets WHERE number=${ticketNumber || -1}`));
  const leftMsgs = ticketNumber
    ? Number(sql(CS_DB, `SELECT count(*) FROM ticket_messages m LEFT JOIN tickets t ON t.id=m.ticket_id WHERE t.id IS NULL AND m.message LIKE '%export my contacts%' AND m.tenant_id='${DESK}'`))
    : 0;
  const leftAcct = Number(sql(IS_DB, `SELECT count(*) FROM accounts WHERE email='${PROBE_EMAIL}'`));
  const nowTickets = Number(sql(CS_DB, 'SELECT count(*) FROM tickets'));
  const nowMsgs = Number(sql(CS_DB, 'SELECT count(*) FROM ticket_messages'));
  const nowNext = Number(sql(CS_DB, `SELECT next_number FROM helpdesk_ticket_counters WHERE tenant_id='${DESK}'`));
  if (nowNext === baseNext + 1) sql(CS_DB, `UPDATE helpdesk_ticket_counters SET next_number=${baseNext} WHERE tenant_id='${DESK}'`);
  const restoredNext = Number(sql(CS_DB, `SELECT next_number FROM helpdesk_ticket_counters WHERE tenant_id='${DESK}'`));
  const nowNotifs = Number(sql(CS_DB, 'SELECT count(*) FROM notifications'));

  check('Z1 the probe ticket and its messages are gone', leftTickets === 0 && nowTickets === baseTickets, `ticketRow=${leftTickets} tickets ${baseTickets}->${nowTickets}`);
  check('Z2 message rows are back to baseline', nowMsgs === baseMsgs, `messages ${baseMsgs}->${nowMsgs} orphan=${leftMsgs}`);
  check('Z3 the probe account left no row behind', leftAcct === 0 && Number(sql(IS_DB, 'SELECT count(*) FROM accounts')) === baseIsAccounts,
    `accounts ${baseIsAccounts}->${sql(IS_DB, 'SELECT count(*) FROM accounts')}`);
  check('Z4 the desk ticket counter is back where it started', restoredNext === baseNext, `${baseNext}->${restoredNext}`);
  check('Z5 no notice/bell row was left behind', nowNotifs === baseNotifs, `notifications ${baseNotifs}->${nowNotifs}`);
  check('Z6 the evidence screenshots exist', !!shotClosed && fs.existsSync(shotClosed) && !!shotOpen && fs.existsSync(shotOpen) && !!shotDash && fs.existsSync(shotDash),
    [shotClosed, shotOpen, shotDash].map((p) => (p ? path.basename(p) : 'none')).join(','));

  console.log(`\n${PASS.length} PASS / ${FAIL.length} FAIL`);
  if (fatal) { console.log('HARNESS ERROR: ' + ((fatal && fatal.stack) || fatal)); process.exit(2); }
  if (FAIL.length) { console.log('FAILED: ' + FAIL.join('; ')); process.exit(1); }
}

main().catch((e) => { console.error('HARNESS ERROR:', (e && e.stack) || e); process.exit(2); });
