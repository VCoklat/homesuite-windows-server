// HomeSuite player: the player works offline. Files are never stored; /api (the server's converter) is never cached.
const VERSION = '__VERSION__';
const CACHE = 'player-' + VERSION;
const FILES = ['/', '/index.html', '/manifest.webmanifest', '/hs/player.svg', '/hs/player-180.png', '/hs/player-192.png', '/hs/player-512.png', '/hs/player-maskable-512.png'];

self.addEventListener('install', (e) => {
  e.waitUntil(caches.open(CACHE).then((c) => c.addAll(FILES.map((f) => new Request(f, { cache: 'no-cache' })))).then(() => self.skipWaiting()));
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
  if (req.method !== 'GET' || url.origin !== location.origin || url.pathname.startsWith('/api/')) return;
  // network first (an update shows at once), the cached copy when offline
  e.respondWith((async () => {
    const cache = await caches.open(CACHE);
    try {
      const res = await fetch(req);
      if (res.ok && FILES.includes(url.pathname)) cache.put(req, res.clone());
      return res;
    } catch (err) {
      return (await cache.match(req, { ignoreSearch: true })) || (req.mode === 'navigate' ? cache.match('/index.html') : Response.error());
    }
  })());
});
