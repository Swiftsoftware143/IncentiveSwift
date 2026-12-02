/* IncentiveSwift customer dashboard — module `branding.js` (kanban t_7c38a2cd)
 *
 * Owns: the email branding card: logo, colours, live preview and save
 *
 * API calls made here: GET|PATCH /api/v1/settings, POST /api/v1/settings/branding/logo, POST /api/v1/settings/branding/preview
 *
 * A CLASSIC script on purpose. This page carries ~200 inline onclick= handlers that call functions
 * by global name, so each module is loaded from index.html in page order rather than rewritten as
 * an ES module — same order, same globals, same behaviour, one file per feature.
 *
 * The card markup is injected into its mount point below, so this file owns its SCREEN as well as
 * its state and its API calls: deleting it and its one <script> line in index.html removes exactly
 * this feature — card, state, calls — and nothing else.
 */
(function () {
  var mount, html;
  mount = document.getElementById('mount-branding');
  if (mount) {
    html = "  \u003cdiv class=\"card\">\n    \u003ch2 style=\"font-size:16px;font-weight:600;color:#1e293b;margin:0 0 12px\">Email branding\u003c/h2>\n    \u003c!-- The logo and display name every transactional email from THIS workspace carries \u2014 the\n         sign-in details a new user receives, and password resets. The other five apps surface this\n         control on the customer's own dashboard; here it lived only inside the admin console, so a\n         customer had to leave their dashboard to find it. Writes the SAME tenant_settings document\n         the console writes (key \"email_branding\") and uploads through the same\n         POST /api/v1/settings/branding/logo, so there is one store and one writer, never two. -->\n    \u003cp style=\"color:#64748b;font-size:14px;margin:0 0 14px\">Your logo and display name on every email this workspace sends \u2014 the sign-in details a new user receives, and password resets. Leave it blank and the mail keeps the IncentiveSwift look.\u003c/p>\n    \u003cdiv id=\"eb-msg\" style=\"font-size:13px;margin:0 0 10px;color:#64748b\">\u003c/div>\n    \u003cdiv style=\"display:flex;gap:18px;flex-wrap:wrap;align-items:flex-start\">\n      \u003cdiv style=\"flex:1;min-width:220px\">\n        \u003clabel for=\"eb-name\" style=\"display:block;font-size:12px;color:#64748b;margin-bottom:4px\">Brand display name\u003c/label>\n        \u003cinput id=\"eb-name\" placeholder=\"Your business name\" style=\"width:100%;padding:8px 10px;font-size:13px;border:1px solid #e2e8f0;border-radius:8px;box-sizing:border-box\">\n        \u003clabel for=\"eb-colour\" style=\"display:block;font-size:12px;color:#64748b;margin:12px 0 4px\">Brand colour\u003c/label>\n        \u003cinput id=\"eb-colour\" type=\"color\" value=\"#4f46e5\" style=\"width:64px;height:32px;padding:1px;border:1px solid #e2e8f0;border-radius:8px;background:#fff\">\n      \u003c/div>\n      \u003cdiv style=\"flex:1;min-width:220px\">\n        \u003c!-- A `label for` rather than a `div`: the text was already on screen as a heading, but a\n             heading does not NAME the control. Measured 2026-10-22 in the accessibility census of\n             this page: #eb-logo (and #eb-colour, #pp-file) had no accessible name at all, so a\n             screen-reader user heard \"button, choose file\" with nothing saying which file. -->\n        \u003clabel for=\"eb-logo\" style=\"display:block;font-size:12px;color:#64748b;margin-bottom:4px\">Logo\u003c/label>\n        \u003cimg id=\"eb-logo-prev\" alt=\"Preview of your email branding logo\" style=\"max-height:56px;max-width:200px;display:none;border:1px solid #e2e8f0;border-radius:8px;padding:4px;background:#fff\">\n        \u003cinput id=\"eb-logo\" type=\"file\" accept=\"image/png,image/jpeg,image/gif,image/webp\" onchange=\"ebUpload()\" style=\"font-size:13px;display:block;margin-top:8px\">\n      \u003c/div>\n    \u003c/div>\n    \u003cdiv style=\"display:flex;gap:8px;margin-top:14px;flex-wrap:wrap\">\n      \u003cbutton class=\"btn\" onclick=\"ebSave()\">Save branding\u003c/button>\n      \u003cbutton class=\"btn\" style=\"background:#0f766e\" onclick=\"ebPreview()\">Send me a preview\u003c/button>\n      \u003cbutton class=\"btn\" style=\"background:#047857\" id=\"eb-up\" onclick=\"ebUpload()\">Upload logo\u003c/button>\n      \u003cbutton class=\"btn\" id=\"eb-rm\" style=\"background:#64748b;display:none\" onclick=\"ebRemove()\">Remove logo\u003c/button>\n    \u003c/div>\n    \u003c!-- How a RECIPIENT sees it \u2014 the REAL mail, not a drawing of one.\n         This block was a hand-drawn mirror of Branding::header_html: JS copied the logo size, the\n         20px name and the 3px rule, so it could drift from the bytes the mail path emits. The app\n         has always exposed GET /api/v1/settings/branding/preview-body (the rendered subject and\n         body, returned rather than sent) and until now NO screen called it \u2014 a backend arm with no\n         UI. It now asks the sender for its own bytes and shows them, so the preview is the output\n         of the one renderer instead of a second implementation of it. Re-fetched after every save,\n         upload and removal; the frame is sandboxed (no scripts, no access to this document). -->\n    \u003cdiv style=\"margin-top:16px;padding-top:14px;border-top:1px solid #e2e8f0\">\n      \u003cdiv style=\"display:flex;align-items:center;gap:10px;margin-bottom:6px\">\n        \u003cdiv style=\"font-size:12px;color:#64748b;flex:1\">How your customers see it \u2014 the email your sender really produces\u003c/div>\n        \u003cbutton class=\"btn\" style=\"padding:4px 10px;font-size:12px\" onclick=\"ebRender()\">Refresh\u003c/button>\n      \u003c/div>\n      \u003cdiv id=\"eb-subject\" style=\"font-size:12px;color:#64748b;margin:0 0 6px\">\u003c/div>\n      \u003ciframe id=\"eb-frame\" title=\"Preview of the email this workspace sends\" sandbox=\"\" style=\"width:100%;height:260px;border:1px solid #e2e8f0;border-radius:8px;background:#fff\">\u003c/iframe>\n      \u003cdiv id=\"eb-hint\" style=\"font-size:12px;color:#64748b;margin-top:6px\">Loading the email your sender produces&hellip;\u003c/div>\n    \u003c/div>\n  \u003c/div>\n";
    mount.innerHTML = html;
  }
})();

function ebMsg(t, kind) {
  var m = document.getElementById('eb-msg');
  if (!m) return;
  m.style.color = (kind === 'e') ? '#dc2626' : (kind === 's' ? '#16a34a' : '#64748b');
  m.textContent = t;
}
function ebAuth() { return { 'Authorization': 'Bearer ' + token }; }
function ebLogoUrl(u) {
  if (!u) return '';
  return (u.indexOf('http://') === 0 || u.indexOf('https://') === 0) ? u : window.location.origin + u;
}
function ebSetLogo(u) {
  var im = document.getElementById('eb-logo-prev');
  var rm = document.getElementById('eb-rm');
  if (!im) return;
  if (u) { im.src = ebLogoUrl(u); im.style.display = 'block'; if (rm) rm.style.display = ''; }
  else { im.style.display = 'none'; im.removeAttribute('src'); if (rm) rm.style.display = 'none'; }
  ebRenderSoon();
}
// The email this workspace REALLY sends — fetched from the mail path, never redrawn here.
// GET /api/v1/settings/branding/preview-body renders the subject and body through the same
// renderer every real send uses and returns them WITHOUT mailing anything (the response carries
// sent:false, and no address is taken from the request, so it cannot relay). This replaces a
// hand-drawn mirror of Branding::header_html: with the renderer's own output on screen there is
// no second implementation to drift, and the preview proves an UPLOADED logo reached the body —
// the send-only arm could not, because nothing read the result back.
var ebRenderTimer = null;
function ebRenderSoon() { clearTimeout(ebRenderTimer); ebRenderTimer = setTimeout(ebRender, 400); }
function ebRender() {
  var frame = document.getElementById('eb-frame');
  if (!frame) return;
  var subject = document.getElementById('eb-subject');
  var hint = document.getElementById('eb-hint');
  fetch(window.location.origin + '/api/v1/settings/branding/preview-body', { headers: ebAuth(), cache: 'no-store' })
    .then(function (r) {
      return r.text().then(function (t) {
        var d = null; try { d = JSON.parse(t); } catch (e) {}
        if (!r.ok) throw new Error((d && (d.message || d.error)) || ('Error ' + r.status));
        return d || {};
      });
    })
    .then(function (d) {
      // Sandboxed frame, so this markup cannot run a script or reach this document.
      frame.srcdoc = '<!doctype html><meta charset="utf-8">'
        + '<body style="margin:0;padding:16px;background:#fff;font:14px/1.5 -apple-system,Segoe UI,Roboto,Helvetica,Arial,sans-serif;color:#111827">'
        + (d.html || '<p style="color:#64748b">The sender returned an empty body.</p>')
        + '</body>';
      if (subject) subject.textContent = d.subject ? ('Subject: ' + d.subject) : '';
      if (hint) {
        hint.textContent = d.branded
          ? (d.logo_is_own
              ? 'This is the real message, built from your SAVED logo, display name and colour. Save or upload to update it.'
              : 'This is the real message, built from your SAVED display name and colour. Save to update it.')
          : 'Nothing is branded yet, so this is the header your customers receive today. Set a name or a logo and save to change it.';
      }
    })
    .catch(function (e) {
      if (hint) hint.textContent = 'Could not load the email preview: ' + ((e && e.message) || 'unknown error');
    });
}
function ebLoad() {
  fetch(window.location.origin + '/api/v1/settings', { headers: ebAuth(), cache: 'no-store' })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (d) {
      var rows = (d && d.settings) || [], row = null;
      for (var i = 0; i < rows.length; i++) { if (rows[i].key === 'email_branding') { row = rows[i]; break; } }
      var b = (row && row.value && typeof row.value === 'object') ? row.value : {};
      var n = document.getElementById('eb-name');
      var c = document.getElementById('eb-colour');
      if (n && b.brand_name) n.value = b.brand_name;
      if (c && /^#[0-9a-fA-F]{6}$/.test(b.brand_color || '')) c.value = b.brand_color;
      ebSetLogo(b.logo_url || '');
    })
    .catch(function () {});
}
function ebSave() {
  var n = (document.getElementById('eb-name').value || '').trim();
  var c = (document.getElementById('eb-colour').value || '').trim();
  ebMsg('Saving…', 'i');
  fetch(window.location.origin + '/api/v1/settings', {
    method: 'PUT',
    headers: Object.assign({ 'Content-Type': 'application/json' }, ebAuth()),
    body: JSON.stringify({ settings: [{ key: 'email_branding', value: { brand_name: n, brand_color: c } }] })
  }).then(function (r) {
    return r.text().then(function (t) {
      var d = null; try { d = JSON.parse(t); } catch (e) {}
      if (!r.ok) throw new Error((d && (d.message || d.error)) || ('Error ' + r.status));
      ebMsg('Branding saved', 's');
      ebLoad();
      ebRender();
    });
  }).catch(function (e) { ebMsg((e && e.message) || 'Could not save', 'e'); });
}
// A real-inbox proof of the header above (POST /api/v1/settings/branding/preview): the server mails
// the CALLER's own address a sample carrying this workspace's logo, name and colour, through the
// PLATFORM mailer — so it works for an account with no mail server of its own (the Settings mail
// test goes through the tenant's server and says nothing about branding). The recipient is the
// caller's own address and is not a request field, so this cannot be used to mail anyone else.
function ebPreview() {
  ebMsg('Sending a preview to your own address…', 'i');
  fetch(window.location.origin + '/api/v1/settings/branding/preview', { method: 'POST', headers: ebAuth() })
    .then(function (r) {
      return r.text().then(function (t) {
        var d = null; try { d = JSON.parse(t); } catch (e) {}
        if (!r.ok) throw new Error((d && (d.message || d.error)) || ('Error ' + r.status));
        return d || {};
      });
    })
    .then(function (d) {
      ebMsg(d.detail || (d.sent ? 'Preview sent to your own address' : 'The preview was not sent'), d.sent ? 's' : 'e');
    })
    .catch(function (e) { ebMsg((e && e.message) || 'Could not send the preview', 'e'); });
}
var ebBusy = false;
function ebUpload() {
  // Same one-pick-one-upload rule as the profile picture above, and as the other five apps.
  if (ebBusy) return;
  var f = document.getElementById('eb-logo');
  var file = (f && f.files) ? f.files[0] : null;
  if (!file) { ebMsg('Choose an image first', 'i'); return; }
  if (file.size > 2031616) { ebMsg('That image is too large — 2 MB maximum', 'e'); return; }
  var fd = new FormData(); fd.append('file', file, file.name || 'logo');
  ebBusy = true;
  var upBtn = document.getElementById('eb-up'); if (upBtn) upBtn.disabled = true;
  ebMsg('Uploading…', 'i');
  fetch(window.location.origin + '/api/v1/settings/branding/logo', { method: 'POST', headers: ebAuth(), body: fd })
    .then(function (r) {
      return r.text().then(function (t) {
        var d = null; try { d = JSON.parse(t); } catch (e) {}
        if (!r.ok) throw new Error((d && (d.message || d.error)) || ('Error ' + r.status));
        return d || {};
      });
    })
    .then(function (d) { ebSetLogo(d.logo_url || ''); if (f) f.value = ''; ebMsg('Logo uploaded', 's'); ebRender(); })
    .catch(function (e) { ebMsg((e && e.message) || 'Upload failed', 'e'); })
    .then(function () { ebBusy = false; if (upBtn) upBtn.disabled = false; });
}
function ebRemove() {
  ebMsg('Removing…', 'i');
  fetch(window.location.origin + '/api/v1/settings/branding/logo', { method: 'DELETE', headers: ebAuth() })
    .then(function (r) {
      if (!r.ok) throw new Error('Error ' + r.status);
      ebSetLogo('');
      ebMsg('Logo removed', 's');
      ebRender();
    })
    .catch(function (e) { ebMsg((e && e.message) || 'Could not remove the logo', 'e'); });
}

// ---- Plan & billing ------------------------------------------------------------------------
// GET /api/v1/plans is the PUBLIC catalogue (the marketing pricing page reads the same rows), so
// every price on screen is the server's. The current plan comes from GET /api/v1/auth/me, already
// fetched for the account panel above. The upgrade POSTs /api/v1/checkout/create and prints the
// server's reply: it redirects to the returned session URL when a provider is configured, and
// otherwise shows the server's own refusal sentence — nothing here invents a price or a promise.
// PB (the plan-ladder state) is declared with the page's other globals, above the boot block.

/* ── inline guide for the card this module owns (kanban t_d45a9d46) ─────────────────────
   The panel's key is the card's own anchor, so /dashboard opens the page-level entry and
   /dashboard#<card> opens that card's. Content lives here, never in the shell: deleting
   this module removes its card, its nav and its guide together. */
Object.assign(window.appGuidePages = window.appGuidePages || {}, {"branding": {"title": "Email branding", "desc": "Your own logo, brand name and colour on the transactional mail this workspace sends. Saving writes the name and colour; the logo is uploaded on its own and a new upload replaces the old one. The live preview shows the branded message before a customer ever sees it.", "actions": ["Upload a logo", "Set a brand name and colour", "Read the live preview (no mail is sent)"], "guideHref": "https://app.incentiveswift.com/guide.html#settings"}});
