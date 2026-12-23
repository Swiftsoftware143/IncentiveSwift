//! The PUBLIC photo-contest page (`GET /gallery/<campaign>`), server-rendered (kanban t_db284739).
//!
//! WHY A PAGE OF ITS OWN: the gallery used to be a bare `<ol>` of names appended inside the JSON
//! handler. A photo contest has to SHOW the photos, fit on a phone, carry an "enter with a photo"
//! form and stay light. Keeping the markup here leaves [`crate::campaign_gallery`] to own the data
//! and the votes, and this module to own what the visitor sees.
//!
//! Everything a visitor typed is HTML-escaped (text AND attributes) before it is written back out;
//! the photo address is the token-signed route the app itself minted for that entry.

use serde_json::Value;
use uuid::Uuid;

use crate::state::AppState;

/// Escape text for HTML text nodes AND attribute values (quotes included).
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn css() -> &'static str {
    r#":root{color-scheme:light}
*{box-sizing:border-box}
body{margin:0;background:#f8fafc;color:#0f172a;font:16px/1.55 system-ui,-apple-system,"Segoe UI",Roboto,sans-serif}
.wrap{max-width:1100px;margin:0 auto;padding:24px 16px 56px}
h1{font-size:1.55rem;line-height:1.2;margin:0 0 4px}
h2{font-size:1.1rem;margin:28px 0 12px}
.hint{color:#64748b;font-size:14px;margin:0 0 18px}
.enter{background:#fff;border:1px solid #e2e8f0;border-radius:14px;padding:18px;margin:0 0 8px}
.enter h2{margin:0 0 2px}
.grid{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:10px}
@media (max-width:720px){.grid{grid-template-columns:1fr}}
.field{display:flex;flex-direction:column;gap:4px;font-size:14px;color:#334155;margin-top:10px}
.field input,.field textarea{width:100%;border:1px solid #cbd5e1;border-radius:9px;padding:.5rem .6rem;font:inherit;background:#fff;color:#0f172a}
.field input[type=file]{padding:.35rem;background:#fff}
.btn{background:#2563eb;color:#fff;border:0;border-radius:9px;padding:.55rem 1rem;font:inherit;font-weight:600;cursor:pointer;margin-top:14px}
.btn:disabled{background:#94a3b8;cursor:default}
.msg{font-size:14px;margin-top:10px;min-height:1.2em}
.msg.ok{color:#15803d}
.msg.err{color:#b91c1c}
.cards{display:grid;grid-template-columns:repeat(auto-fill,minmax(240px,1fr));gap:16px;padding:0;margin:0;list-style:none}
.card{background:#fff;border:1px solid #e2e8f0;border-radius:14px;overflow:hidden;display:flex;flex-direction:column;box-shadow:0 1px 2px rgba(15,23,42,.05)}
.card img{width:100%;aspect-ratio:4/3;object-fit:cover;display:block;background:#e2e8f0}
.card .body{padding:12px 14px 14px;display:flex;flex-direction:column;gap:6px;flex:1}
.who{font-weight:650;font-size:15px}
.caption{color:#475569;font-size:14px;overflow-wrap:anywhere}
.row{display:flex;align-items:center;justify-content:space-between;gap:8px;margin-top:auto;padding-top:8px}
.votes{font-size:14px;color:#334155;font-weight:600}
.vote{background:#2563eb;color:#fff;border:0;border-radius:9px;padding:.45rem .9rem;font:inherit;font-size:14px;font-weight:600;cursor:pointer}
.vote:disabled{background:#94a3b8;cursor:default}
.empty{color:#64748b;font-size:15px;background:#fff;border:1px dashed #cbd5e1;border-radius:14px;padding:22px;text-align:center}"#
}

/// Render the whole page. `rows` are the APPROVED gallery rows (`campaign_gallery::standings`).
pub async fn render(
    state: &AppState,
    campaign: &str,
    slug: &str,
    account_id: Uuid,
    enabled: bool,
    per_voter: i32,
    participation_hint: Option<&str>,
    rows: &[Value],
) -> String {
    let mut body = String::new();
    body.push_str(&format!(
        "<div class=\"wrap\"><header><h1>{}</h1>",
        esc(campaign)
    ));
    if enabled {
        body.push_str(&format!(
            "<p class=\"hint\">A photo contest: enter with your photo, vote for your favourite. \
             Each person gets {} vote(s).</p></header>",
            if per_voter > 0 {
                per_voter.to_string()
            } else {
                "unlimited".into()
            }
        ));

        // ── The entry form: anyone with this link may enter ONE photo. The server re-checks
        //    everything (size, type, caption length) — the attributes here are convenience only.
        body.push_str(
            "<section class=\"enter\"><h2>Enter the contest</h2>\
             <p class=\"hint\" style=\"margin-bottom:0\">One photo — JPEG, PNG, GIF or WebP, up to 2&nbsp;MB. \
             New photos appear in the gallery once the organiser approves them.</p>",
        );
        // What entering pays (kanban t_5952bfee) — rendered only when the contest has the automatic
        // participation reward switched on; the text comes from the contest's own settings.
        if let Some(hint) = participation_hint {
            body.push_str(&format!(
                "<p class=\"hint\" style=\"margin:6px 0 0\"><strong>{}</strong></p>",
                esc(hint)
            ));
        }
        body.push_str(
            "<form id=\"enter-form\" enctype=\"multipart/form-data\">\
             <div class=\"grid\">\
             <label class=\"field\">Your name (shown under your photo)\
             <input name=\"first_name\" maxlength=\"80\" required autocomplete=\"name\"></label>\
             <label class=\"field\">Email (optional — where a reward or reply can reach you)\
             <input name=\"email\" type=\"email\" maxlength=\"200\" autocomplete=\"email\"></label>\
             <label class=\"field\">Caption (optional — what the photo shows)\
             <input name=\"caption\" maxlength=\"140\"></label>\
             </div>\
             <label class=\"field\">Your photo\
             <input name=\"photo\" type=\"file\" accept=\"image/png,image/jpeg,image/gif,image/webp\" required></label>\
             <button class=\"btn\" id=\"enter-btn\" type=\"submit\">Enter with this photo</button>\
             <div class=\"msg\" id=\"enter-msg\" role=\"status\"></div>\
             </form></section>",
        );

        body.push_str("<h2>Entries</h2>");
        if rows.is_empty() {
            body.push_str(
                "<p class=\"empty\">No approved entries yet — be the first to enter.</p>",
            );
        } else {
            body.push_str("<ul class=\"cards\">");
            for r in rows {
                let entry_id = r["entry_id"].as_str().unwrap_or("");
                let name = r["name"].as_str().unwrap_or("Entrant");
                let caption = r["caption"].as_str().unwrap_or("");
                let votes = r["votes"].as_i64().unwrap_or(0);
                let photo = r["photo_url"].as_str().unwrap_or("");
                body.push_str("<li class=\"card\">");
                if !photo.is_empty() {
                    body.push_str(&format!(
                        "<img src=\"{}\" alt=\"{}\" loading=\"lazy\" decoding=\"async\">",
                        esc(photo),
                        esc(if caption.is_empty() { name } else { caption })
                    ));
                }
                body.push_str(&format!(
                    "<div class=\"body\"><div class=\"who\">{}</div>",
                    esc(name)
                ));
                if !caption.is_empty() {
                    body.push_str(&format!("<div class=\"caption\">{}</div>", esc(caption)));
                }
                body.push_str(&format!(
                    "<div class=\"row\"><span class=\"votes\">{votes} vote(s)</span>\
                     <button class=\"vote\" data-entry=\"{}\" type=\"button\">Vote</button></div></div></li>",
                    esc(entry_id)
                ));
            }
            body.push_str("</ul>");
        }
        body.push_str("<div class=\"msg\" id=\"vote-msg\" role=\"status\"></div>");
    } else {
        body.push_str(
            "<p class=\"hint\">This contest is not open yet — check back soon.</p></header>",
        );
    }
    body.push_str("</div>");

    let slug_json = serde_json::to_string(slug).unwrap_or_else(|_| "\"\"".into());
    let script = if enabled {
        format!(
            r#"<script>
(function(){{
  var SLUG = {slug_json};
  var base = '/api/v1/campaigns/' + encodeURIComponent(SLUG) + '/gallery';
  function say(el, text, ok){{ el.textContent = text; el.className = 'msg ' + (ok ? 'ok' : 'err'); }}
  document.querySelectorAll('.vote').forEach(function(b){{
    b.addEventListener('click', function(){{
      var msg = document.getElementById('vote-msg');
      b.disabled = true;
      fetch(base + '/' + b.dataset.entry + '/vote', {{method:'POST', headers:{{'content-type':'application/json'}}, body:'{{}}'}})
        .then(function(r){{ return r.json().then(function(d){{ return {{ok:r.ok, d:d}}; }}); }})
        .then(function(res){{
          if (res.ok) {{ b.previousElementSibling.textContent = res.d.votes + ' vote(s)'; say(msg, 'Thanks for voting!', true); }}
          else {{ say(msg, (res.d && res.d.error) || 'Vote failed — please try again.', false); b.disabled = false; }}
        }})
        .catch(function(){{ say(msg, 'Vote failed — please check your connection.', false); b.disabled = false; }});
    }});
  }});
  var form = document.getElementById('enter-form');
  if (form) {{
    form.addEventListener('submit', function(e){{
      e.preventDefault();
      var btn = document.getElementById('enter-btn');
      var msg = document.getElementById('enter-msg');
      var fd = new FormData(form);
      btn.disabled = true;
      say(msg, 'Uploading your photo…', true);
      fetch(base + '/entries', {{method:'POST', body: fd}})
        .then(function(r){{ return r.json().then(function(d){{ return {{ok:r.ok, d:d}}; }}); }})
        .then(function(res){{
          if (res.ok) {{
            say(msg, (res.d && res.d.message) || 'Thanks — your photo is waiting for approval.', true);
            form.reset();
            btn.disabled = false;
          }} else {{
            say(msg, (res.d && res.d.error) || 'Could not enter — please try again.', false);
            btn.disabled = false;
          }}
        }})
        .catch(function(){{ say(msg, 'Could not enter — please check your connection.', false); btn.disabled = false; }});
    }});
  }}
}})();
</script>"#
        )
    } else {
        String::new()
    };

    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{title}</title><style>{css}</style></head><body>{body}{script}</body></html>",
        title = esc(campaign),
        css = css(),
        body = body,
        script = script
    );

    // The customer's page carries their own (blank when they have none) icon — never ours — and the
    // powered-by badge, whose plan gate is derived per request.
    let html = html.replacen(
        "</head>",
        &format!("{}</head>", crate::public_badge::icon_tag(None)),
        1,
    );
    let show = crate::public_badge::shows_for(state, account_id).await;
    crate::public_badge::inject(&html, crate::public_badge::Surface::Gallery, show)
}
