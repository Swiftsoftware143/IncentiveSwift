/* IncentiveSwift public quiz player (served as an EXTERNAL file on purpose).
 *
 * It used to be inline in quiz-player.html, and the app's CSP is `script-src 'self'` — no
 * 'unsafe-inline' — so every browser refused it and a visitor sat on "Loading your quiz…"
 * forever (measured 2026-12-07 in Chromium: securitypolicyviolation script-src-elem | blocked=inline,
 * zero /api fetches, the quiz never rendered. curl and the API both answered 200, which is exactly
 * how it was reported as shipped.)
 *
 * Keeping it external is also what closes the old reflected-script hole: the slug used to be
 * templated into a JS string literal by the HTML rewriter (HTML-escaped, not JS-escaped). Now the
 * slug is read from the URL path at run time and never interpolated into executable text.
 */
(function () {
  var SLUG = (function () {
    var p = location.pathname || "";
    var i = p.indexOf("/q/");
    var s = i >= 0 ? p.slice(i + 3) : "";
    s = s.replace(/\/+$/, "");
    try { return decodeURIComponent(s); } catch (e) { return s; }
  })();
  var API = "/api/v1/quizzes/" + encodeURIComponent(SLUG);
  var app = document.getElementById("app"), stage = document.getElementById("stage"),
      bar = document.getElementById("bar"), sub = document.getElementById("sub"), foot = document.getElementById("foot");
  var versionId = null, quiz = null, answers = {}, stack = [], startedAt = Date.now();

  function showErr(msg) { stage.innerHTML = '<div class="err"></div>'; stage.firstChild.textContent = msg; }

  function esc(s) { var d = document.createElement("div"); d.textContent = s == null ? "" : String(s); return d.innerHTML; }

  fetch(API + "/version", { headers: { "Accept": "application/json" } })
    .then(function (r) { if (!r.ok) throw new Error("This quiz is not available right now."); return r.json(); })
    .then(function (d) {
      versionId = d.version_id; quiz = d.quiz || {};
      if (!quiz.start || !quiz.steps || !quiz.steps[quiz.start]) throw new Error("This quiz has not been published yet.");
      sub.textContent = "Version " + d.version_no + " · " + Object.keys(quiz.steps).length + " questions";
      render(quiz.start);
    })
    .catch(function (e) { sub.textContent = ""; showErr(e.message || "Could not load this quiz."); });

  function progress(stepId) {
    var seen = new Set(stack.concat([stepId])), n = Object.keys(quiz.steps).length || 1;
    bar.style.width = Math.min(95, Math.round(seen.size / n * 100)) + "%";
  }

  function render(stepId) {
    var step = quiz.steps[stepId];
    if (!step) return showErr("That question is no longer part of this quiz.");
    progress(stepId);
    var html = '<div class="q">' + esc(step.text || "Question") + "</div>";
    (step.options || []).forEach(function (o) {
      html += '<button class="opt" type="button" data-id="' + esc(o.id) + '">' + esc(o.label) + "</button>";
    });
    stage.innerHTML = html;
    Array.prototype.forEach.call(stage.querySelectorAll(".opt"), function (b) {
      b.addEventListener("click", function () { choose(stepId, step, b.dataset.id); });
    });
    foot.textContent = "Your answers are stored against version " + (versionId ? versionId.slice(0, 8) : "") + " so your result stays reproducible.";
  }

  function choose(stepId, step, optionId) {
    answers[stepId] = optionId;
    var picked = (step.options || []).filter(function (o) { return o.id === optionId; })[0] || {};
    var next = picked.next;
    if (!next || next === "optin" || next.indexOf("result:") === 0) return optin(next);
    stack.push(stepId);
    render(next);
  }

  // The opt-in asks for the five standard lead fields (lead-capture contract §1). Phone is optional
  // and gets type=tel/inputmode=tel so the number pad appears; the SERVER decides what a phone
  // number is and answers the fleet's one sentence (§2) — the browser only helps.
  function optin() {
    bar.style.width = "90%";
    sub.textContent = "Almost done";
    stage.innerHTML =
      '<div class="q">Where should we send your result?</div>' +
      '<label for="fn">First name</label><input id="fn" autocomplete="given-name">' +
      '<label for="ln">Last name</label><input id="ln" autocomplete="family-name">' +
      '<label for="em">Provide the email you want your rewards sent to</label><input id="em" type="email" autocomplete="email">' +
      '<label for="ph">Phone (optional)</label><input id="ph" type="tel" inputmode="tel" autocomplete="tel">' +
      '<button class="primary" id="go" type="button">See my result</button>';
    document.getElementById("go").addEventListener("click", submit);
  }

  function submit() {
    var fn = document.getElementById("fn").value.trim(),
        ln = document.getElementById("ln").value.trim(),
        em = document.getElementById("em").value.trim(),
        ph = document.getElementById("ph").value.trim();
    if (!em || em.indexOf("@") < 1) return showErr("Please enter your email address so we can save your result.");
    var go = document.getElementById("go"); go.disabled = true; go.textContent = "Sending…";
    fetch(API + "/responses", {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ version_id: versionId, answers: answers, first_name: fn, last_name: ln, email: em, phone: ph })
    }).then(function (r) {
      return r.json().then(function (d) { return { ok: r.ok, status: r.status, d: d }; });
    }).then(function (x) {
      if (!x.ok) throw new Error(x.d.error || "We could not save your answers. Please try again.");
      bar.style.width = "100%";
      sub.textContent = "Done — " + Math.round((Date.now() - startedAt) / 1000) + "s";
      var tags = (x.d.tags || []).map(function (t) { return '<span class="tag">' + esc(t) + "</span>"; }).join("");
      stage.innerHTML = '<div class="result"><div class="score">' + (x.d.score || 0) + "</div>" +
        '<div>points from this quiz</div><div class="tags">' + tags + "</div></div>";
      foot.textContent = "Saved against version " + (x.d.version_no || "") + ". Your answers and result are stored.";
    }).catch(function (e) {
      go.disabled = false; go.textContent = "See my result";
      showErr(e.message);
    });
  }
})();
