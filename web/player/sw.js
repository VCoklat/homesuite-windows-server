// HomeSuite player: the player works offline. Files are never stored; /api (the server's converter) is never cached.
const VERSION = '__VERSION__';
const CACHE = 'player-' + VERSION;
// relative to where the player is served, so it also works under a sub-path
const BASE = new URL('./', self.registration.scope).pathname;
const PAGE = BASE + 'index.html';
const REST = ['hs-receive', 'manifest.webmanifest', 'hs/player.svg', 'hs/player-180.png', 'hs/player-192.png', 'hs/player-512.png', 'hs/player-maskable-512.png'].map((f) => BASE + f);

/* __SILENT__ */

self.addEventListener('install', (e) => {
  e.waitUntil((async () => {
    const cache = await caches.open(CACHE);
    const get = (f) => cache.add(new Request(f, { cache: 'no-cache' }));
    await get(PAGE); // the player itself is all in this one page
    await Promise.all(REST.map((f) => get(f).catch(() => {})));
    await self.skipWaiting();
  })());
});
self.addEventListener('activate', (e) => {
  e.waitUntil((async () => {
    for (const k of await caches.keys()) if (k.startsWith('player-') && k !== CACHE) await caches.delete(k);
    await self.clients.claim();
  })());
});
self.addEventListener('fetch', (e) => {
  const req = e.request;
  const url = new URL(req.url);
  if (req.method !== 'GET' || url.origin !== location.origin || url.pathname.startsWith(BASE + 'api/')) return;
  const key = REST.includes(url.pathname) ? url.pathname : req.mode === 'navigate' || url.pathname === PAGE ? PAGE : null;
  if (!key) return;
  // the server first (an update shows at once), the kept copy when it does not answer
  const cache = caches.open(CACHE);
  const asking = fetch(req).then((res) => {
    if (res.ok) {
      const copy = res.clone();
      e.waitUntil(cache.then((c) => c.put(key, copy)));
    }
    return res;
  });
  e.respondWith(hsServerOr(e, asking, cache.then((c) => c.match(key))));
});
