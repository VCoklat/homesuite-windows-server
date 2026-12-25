// The HomeSuite app. The start page also opens with the server off, for the apps that work without it (Office, PDF,
// the player). Things shared from a phone (Share > HomeSuite) arrive here as a POST; files are kept for open.html,
// which hands them to the right app.
const CACHE = 'portal-__VERSION__';
const FILES = __FILES__;

/* __SILENT__ */

self.addEventListener('install', (e) => e.waitUntil((async () => {
  const cache = await caches.open(CACHE);
  await Promise.all(FILES.map((f) => cache.add(new Request(f, { cache: 'no-cache' })).catch(() => {})));
  await self.skipWaiting();
})()));
self.addEventListener('activate', (e) => e.waitUntil((async () => {
  for (const k of await caches.keys()) if (k.startsWith('portal-') && k !== CACHE) await caches.delete(k);
  await self.clients.claim();
})()));

const keep = (recs) => new Promise((ok) => {
  const req = indexedDB.open('hs-share', 1);
  req.onupgradeneeded = () => req.result.createObjectStore('files');
  req.onerror = () => ok();
  req.onsuccess = () => {
    const tx = req.result.transaction('files', 'readwrite');
    tx.objectStore('files').put(recs, 'pending');
    tx.oncomplete = tx.onerror = () => ok();
  };
});
const share = async (request) => {
  const f = await request.formData();
  const files = f.getAll('files').filter((x) => x instanceof File && x.size);
  const recs = await Promise.all(files.map(async (x) => ({ name: x.name, type: x.type, bytes: new Uint8Array(await x.arrayBuffer()) })));
  if (recs.length) await keep(recs);
  const q = new URLSearchParams({ url: f.get('url') || '', text: f.get('text') || '' });
  if (recs.length) q.set('shared', '1');
  return Response.redirect(new URL(`open.html?${q}`, self.registration.scope).href, 303);
};

self.addEventListener('fetch', (e) => {
  const u = new URL(e.request.url);
  if (u.origin !== location.origin) return;
  if (e.request.method === 'POST') {
    if (u.pathname === new URL('share', self.registration.scope).pathname) e.respondWith(share(e.request));
    return;
  }
  const key = u.pathname.replace(/index\.html$/, '');
  if (e.request.method !== 'GET' || !FILES.includes(key)) return;
  // the server first (an update shows at once), the kept copy when it does not answer
  const cache = caches.open(CACHE);
  const asking = fetch(e.request).then((res) => {
    if (res.ok) {
      const copy = res.clone();
      e.waitUntil(cache.then((c) => c.put(key, copy)));
    }
    return res;
  });
  e.respondWith(hsServerOr(e, asking, cache.then((c) => c.match(key))));
});
