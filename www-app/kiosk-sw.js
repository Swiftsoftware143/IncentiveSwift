/* IncentiveSwift — kiosk service worker (kanban t_3afd8d6a).
 *
 * WHAT THIS IS FOR. A tablet in a shop is on a shop's Wi-Fi: it drops, it roams, a customer stands
 * between the tablet and the router. The kiosk must not show a browser error page when that
 * happens. This worker keeps the SHELL and the PLAYER on the device so the screen still paints;
 * the play itself is queued in IndexedDB by `play.html` and replayed with its client reference
 * when the network returns, so a dropped connection never loses an entry and never writes two.
 *
 * WHAT IT DELIBERATELY DOES NOT CACHE:
 *   - `POST`/`PUT`/`DELETE` (a submission is never answered from cache — a fake 200 would tell the
 *     player an entry was saved when it was not);
 *   - `/api/v1/kiosk/config` (it answers "am I paired, and is the campaign playable" — a stale
 *     answer would let a paused campaign keep playing);
 *   - anything outside the workspace's own pages and static assets.
 *
 * Bump CACHE when the shell changes: the old caches are deleted on activate.
 */
const CACHE = 'iw-kiosk-v1';
/* The player's own assets. Everything else is cached on first use. */
const PRECACHE = ['/favicon.svg', '/favicon.ico', '/quiz-player.js'];

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE).then((c) => c.addAll(PRECACHE).catch(() => undefined)).then(() => self.skipWaiting())
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim())
  );
});

const isAsset = (url) => /\.(?:js|css|png|svg|ico|webp|jpg|jpeg|gif|woff2?|ttf|map)$/i.test(url.pathname);

/* Network first, cache as the fallback. Used for the pages themselves: a changed page must reach
 * the tablet as soon as it is online, but an offline tablet still paints what it last had. */
async function networkFirst(request) {
  const cache = await caches.open(CACHE);
  try {
    const fresh = await fetch(request);
    if (fresh && fresh.ok) cache.put(request, fresh.clone());
    return fresh;
  } catch (err) {
    const hit = await cache.match(request, { ignoreSearch: true });
    if (hit) return hit;
    throw err;
  }
}

/* Cache first for versioned static assets, refreshed in the background. */
async function staleWhileRevalidate(request) {
  const cache = await caches.open(CACHE);
  const hit = await cache.match(request, { ignoreSearch: true });
  const refresh = fetch(request).then((fresh) => {
    if (fresh && fresh.ok) cache.put(request, fresh.clone());
    return fresh;
  }).catch(() => null);
  return hit || (await refresh) || Response.error();
}

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;                      // never answer a write from cache
  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return;        // the page's own origin only
  if (url.pathname.startsWith('/api/')) return;           // API answers are always live

  if (req.mode === 'navigate') { event.respondWith(networkFirst(req)); return; }
  if (isAsset(url)) { event.respondWith(staleWhileRevalidate(req)); return; }
  event.respondWith(networkFirst(req));
});

/* The page can ask the worker to flush its queue when connectivity returns. The queue itself lives
 * in IndexedDB owned by `play.html` (one writer); this only nudges the open kiosk windows to sync. */
self.addEventListener('message', (event) => {
  if (event.data && event.data.type === 'iw-kiosk-sync') {
    event.waitUntil(
      self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((clients) => {
        clients.forEach((c) => c.postMessage({ type: 'iw-kiosk-sync-now' }));
      })
    );
  }
});
