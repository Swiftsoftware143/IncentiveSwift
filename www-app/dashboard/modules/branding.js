/* IncentiveSwift dashboard — module `branding.js` (kanban t_3d428153).
 *
 * Owns: branding card: logo, colours, live preview, save.
 *
 * Classic script on purpose: this page's inline onclick= handlers call these functions by global
 * name, so each module is loaded in the original order rather than rewritten as an ES module —
 * same order, same globals, same behaviour, one file per feature. Deleting this file and its one
 * <script> line in index.html removes exactly this feature and nothing else.
 */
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

