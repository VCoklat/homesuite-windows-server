// HomeSuite assistant: the page is kept, so that plans can be looked up with the PC off. What it showed last is kept by
// the page itself (app.js).
const VERSION = '__VERSION__';
const CACHE = 'asisten-' + VERSION;
const BASE = new URL('./', self.registration.scope).pathname;
const PAGE = BASE + 'index.html';
const FILES = ['app.js', 'style.css', 'manifest.webmanifest', 'hs/asisten.svg', 'hs/asisten-192.png'].map((f) => BASE + f);

self.addEventListener('install', (e) => {
  e.waitUntil((async () => {
    const c = await caches.open(CACHE);
    await Promise.all([PAGE, ...FILES].map((f) => c.add(new Request(f, { cache: 'no-cache' }))));
    await self.skipWaiting();
  })());
});
self.addEventListener('activate', (e) => {
  e.waitUntil((async () => {
    for (const k of await caches.keys()) if (k.startsWith('asisten-') && k !== CACHE) await caches.delete(k);
    await self.clients.claim();
  })());
});
self.addEventListener('fetch', (e) => {
  const req = e.request, url = new URL(req.url), at = url.pathname;
  if (req.method !== 'GET' || url.origin !== location.origin || !at.startsWith(BASE)) return;
  const key = FILES.includes(at) ? at : req.mode === 'navigate' || at === PAGE ? PAGE : null;
  if (!key) return;
  e.respondWith((async () => (await (await caches.open(CACHE)).match(key)) || fetch(req))());
});
