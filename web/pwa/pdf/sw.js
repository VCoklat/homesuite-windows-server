// HomeSuite: PdfCraft offline. The build puts the list of files and a version below.
const VERSION = '__VERSION__';
const PRECACHE = __PRECACHE__;
const CACHE = 'pdfcraft-' + VERSION;
const RUNTIME = 'pdfcraft-runtime';

self.addEventListener('install', (event) => {
  event.waitUntil((async () => {
    const cache = await caches.open(CACHE);
    // one file at a time: the editor's WebAssembly is large, and a phone should not fetch it twice
    for (const url of PRECACHE) {
      if (await cache.match(url)) continue;
      try {
        const res = await fetch(url, { cache: 'no-cache' });
        if (res.ok) await cache.put(url, res);
      } catch (e) { /* offline now: fetched again on the next visit */ }
    }
    await self.skipWaiting();
  })());
});

self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    for (const key of await caches.keys()) {
      if (key.startsWith('pdfcraft-') && key !== CACHE && key !== RUNTIME) await caches.delete(key);
    }
    await self.clients.claim();
  })());
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== location.origin) return;
  const path = url.pathname === '/' ? '/index.html' : url.pathname;
  event.respondWith((async () => {
    const cache = await caches.open(CACHE);
    if (req.mode === 'navigate') {
      // the page itself: network first so an update shows, the cached copy when offline
      try {
        const res = await fetch(req);
        if (res.ok) cache.put('/index.html', res.clone());
        return res;
      } catch (e) {
        return (await cache.match('/index.html')) || Response.error();
      }
    }
    const hit = (await cache.match(path)) || (await caches.match(req));
    if (hit) return hit;
    const res = await fetch(req);
    if (res.ok && res.type === 'basic') (await caches.open(RUNTIME)).put(req, res.clone());
    return res;
  })());
});
