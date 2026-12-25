// HomeSuite: PdfCraft offline. The build puts the list of files and a version below.
const VERSION = '__VERSION__';
const PRECACHE = __PRECACHE__;
const CACHE = 'pdfcraft-' + VERSION;
const RUNTIME = 'pdfcraft-runtime';

/* __SILENT__ */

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
  if (req.mode === 'navigate') {
    // the page itself: the server first so an update shows, the kept copy when it does not answer
    const page = url.pathname === '/hs-receive' ? url.pathname : '/index.html';
    const cache = caches.open(CACHE);
    const asking = fetch(req).then((res) => {
      if (res.ok) {
        const copy = res.clone();
        event.waitUntil(cache.then((c) => c.put(page, copy)));
      }
      return res;
    });
    return event.respondWith(hsServerOr(event, asking, cache.then((c) => c.match(page))));
  }
  const path = url.pathname === '/' ? '/index.html' : url.pathname;
  event.respondWith((async () => {
    const cache = await caches.open(CACHE);
    const hit = (await cache.match(path)) || (await caches.match(req));
    if (hit) return hit;
    const res = await fetch(req);
    if (res.ok && res.type === 'basic') (await caches.open(RUNTIME)).put(req, res.clone());
    return res;
  })());
});
