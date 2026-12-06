/* IncentiveSwift admin console — accessible-name pass (kanban t_0c713ce1, UI audit 2026-12-05).
 *
 * The feature-module templates render a visible <label> with no for= beside a control with no id,
 * so the label is decorative to a screen reader and the control has no accessible name (WCAG 4.1.2
 * Name/Role/Value, 1.3.1 Info & Relationships). Rather than touch hundreds of template sites, this
 * one file pairs them once per DOM change: the visible label's own words become the control's
 * aria-label, an explicit for= is set when the control already has an id, and an existing
 * aria-label / aria-labelledby is never overwritten. Idempotent by construction. Label-in-name
 * (SC 2.5.3) holds because the accessible name IS the visible label text.
 *
 * Its own file (not inline in index.html) because the console stays a shell: the modularity gate
 * refuses inline growth, and rightly so — one partial inline edit can take the whole console down.
 */
(function(){
  'use strict';
  function nameBare(root){
    if(!root || !root.querySelectorAll) return;
    var labels = root.querySelectorAll('label:not([for])');
    for (var i=0;i<labels.length;i++){
      var lab = labels[i];
      var c = lab.nextElementSibling;
      if(!c || !/^(INPUT|SELECT|TEXTAREA)$/.test(c.tagName)) continue;
      if(c.id){ if(!c.labels || !c.labels.length) lab.setAttribute('for', c.id); continue; }
      if(c.getAttribute('aria-label') || c.getAttribute('aria-labelledby')) continue;
      var t = (lab.textContent||'').replace(/\s+/g,' ').trim().replace(/\s*\*$/,'');
      if(!t) continue;
      c.setAttribute('aria-label', t);
    }
  }
  function boot(){
    var root = document.body;
    if(!root) return;
    nameBare(root);
    try { new MutationObserver(function(){ nameBare(root); }).observe(root,{childList:true,subtree:true}); } catch(e){}
  }
  if(document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot); else boot();
})();
