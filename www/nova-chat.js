/* SwiftSoftware — Nova on the Swift Agent Hub (migrated 2026-12-26/27 from the NewOaks embed; the
   NewOaks chat stays alive as the backup and is not deleted).
   The marketing pages inline the widget <script> itself, so this loader is a no-op there; it exists
   for any page that carries only this file. Openers are plain anchors with
   data-swift-agent-open="<deployment key>" — the widget's own embed.js binds them. */
(function () {
  if (document.querySelector('script[src*="chat.swiftsoftware.net/w/embed.js"]')) return;
  var s = document.createElement('script');
  s.src = 'https://chat.swiftsoftware.net/w/embed.js';
  s.setAttribute('data-key', 'RrylOW4YOByW1lEtQJ2QUrwp');
  s.async = true;
  (document.head || document.documentElement).appendChild(s);
})();
