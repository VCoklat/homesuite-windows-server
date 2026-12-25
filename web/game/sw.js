// HomeSuite games: the page and the emulator are kept, so games that are on the device open without a line. Progress
// that could not be sent goes to the PC when the line is back, also with the page closed.
const VERSION = '__VERSION__', EMULATOR = '__EMULATOR__';
const CACHE = 'game-' + VERSION, ENGINE = 'game-mgba-' + EMULATOR;
const BASE = new URL('./', self.registration.scope).pathname;
const PAGE = BASE + 'index.html';
const FILES = ['app.js', 'sync.js', 'manifest.webmanifest', 'hs/game.svg', 'hs/game-180.png', 'hs/game-192.png', 'hs/game-512.png', 'hs/game-maskable-512.png'].map((f) => BASE + f);
const PARTS = ['mgba.wrapper.js', 'mgba.js', 'mgba.wasm', 'mgba.data'].map((f) => BASE + 'mgba/' + f);
importScripts('sync.js?__VERSION__');

self.addEventListener('install', (e) => {
  e.waitUntil((async () => {
    const c = await caches.open(CACHE);
    const get = (c, f) => c.add(new Request(f, { cache: 'no-cache' }));
    await Promise.all([PAGE, ...FILES].map((f) => get(c, f)));
    await self.skipWaiting();
  })());
});
self.addEventListener('activate', (e) => {
  e.waitUntil((async () => {
    for (const k of await caches.keys()) if (k.startsWith('game-') && k !== CACHE && k !== ENGINE) await caches.delete(k);
    await self.clients.claim();
    // the emulator only once for each of its versions, and after the page has what it needs
    const c = await caches.open(ENGINE);
    for (const f of PARTS) if (!(await c.match(f))) await c.add(f).catch(() => {});
  })());
});
self.addEventListener('fetch', (e) => {
  const req = e.request, url = new URL(req.url), at = url.pathname;
  if (req.method !== 'GET' || url.origin !== location.origin || at.startsWith(BASE + 'hs-game/')) return;
  const engine = PARTS.includes(at);
  const key = engine || FILES.includes(at) ? at : req.mode === 'navigate' || at === PAGE ? PAGE : null;
  if (!key) return;
  // the kept copy at once; a new version is fetched as a whole by the browser's check of this file
  e.respondWith((async () => {
    const c = await caches.open(engine ? ENGINE : CACHE), kept = await c.match(key);
    if (kept) return kept;
    const r = await fetch(req);
    if (r.ok) e.waitUntil(c.put(key, r.clone()));
    return r;
  })());
});
self.addEventListener('sync', (e) => {
  // the page itself is usually quicker; then nothing is left to do here
  if (e.tag === 'simpanan') e.waitUntil(new Promise((ok) => setTimeout(ok, 3000)).then(Sync.pushAll).then((left) => { if (left) throw new Error('later'); }));
});
