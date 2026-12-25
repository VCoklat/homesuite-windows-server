// HomeSuite: PdfCraft offline. The build puts the list of files, a version and the program's parts below.
const VERSION = '__VERSION__';
const PRECACHE = __PRECACHE__;
const PROGRAM = __PROGRAM__; // [path, how many parts]
const CACHE = 'pdfcraft-' + VERSION;
const RUNTIME = 'pdfcraft-runtime';
const KEEP = 'pdfcraft-program'; // the program, whole, by its name (which changes with its content)

// The page and its program belong together, so what is kept is used as it is, at once and without asking the server.
// A new version is fetched here, in the background, and takes over once it is complete: for the next visit.
self.addEventListener('install', (event) => {
  event.waitUntil((async () => {
    const cache = await caches.open(CACHE);
    for (const url of PRECACHE) {
      if (await cache.match(url)) continue;
      const res = await fetch(url, { cache: 'no-cache' });
      if (!res.ok) throw new Error(url + ': ' + res.status);
      await cache.put(url, res);
    }
    const keep = await caches.open(KEEP);
    if (!(await keep.match(PROGRAM[0]))) {
      // an older version of this app kept the program with its other files
      const old = await caches.match(PROGRAM[0]);
      if (old) {
        await keep.put(PROGRAM[0], old);
      } else {
        // parts that have come stay in the browser's cache, should this be cut short
        const parts = [];
        for (let i = 0; i < PROGRAM[1]; i++) {
          const res = await fetch(PROGRAM[0] + '.' + i);
          if (!res.ok) throw new Error(PROGRAM[0] + '.' + i + ': ' + res.status);
          parts.push(await res.blob());
        }
        const whole = new Blob(parts, { type: 'application/wasm' });
        await keep.put(PROGRAM[0], new Response(whole, { headers: { 'content-type': 'application/wasm' } }));
      }
    }
    await self.skipWaiting();
  })());
});

self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    for (const key of await caches.keys()) {
      if (key.startsWith('pdfcraft-') && ![CACHE, RUNTIME, KEEP].includes(key)) await caches.delete(key);
    }
    const keep = await caches.open(KEEP);
    for (const req of await keep.keys()) if (new URL(req.url).pathname !== PROGRAM[0]) await keep.delete(req);
    await self.clients.claim();
  })());
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== location.origin) return;
  if (/\.wasm\.\d+$/.test(url.pathname)) return; // a part of the program: the browser's own cache has it
  const page = req.mode === 'navigate' && url.pathname !== '/hs-receive';
  const path = page || url.pathname === '/' ? '/index.html' : url.pathname;
  event.respondWith((async () => {
    const cache = await caches.open(CACHE);
    const hit = (await cache.match(path)) || (!page && (await caches.match(req)));
    if (hit) return hit;
    const res = await fetch(req);
    if (res.ok && res.type === 'basic') {
      const copy = res.clone();
      event.waitUntil(caches.open(RUNTIME).then((c) => c.put(req, copy)).catch(() => {}));
    }
    return res;
  })());
});
