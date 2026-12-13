// The HomeSuite app: things shared from a phone (Share > HomeSuite) arrive here as a POST; files are
// kept for open.html, which hands them to the right app.
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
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
self.addEventListener('fetch', (e) => {
  const u = new URL(e.request.url);
  if (e.request.method !== 'POST' || u.pathname !== new URL('share', self.registration.scope).pathname) return;
  e.respondWith((async () => {
    const f = await e.request.formData();
    const files = f.getAll('files').filter((x) => x instanceof File && x.size);
    const recs = await Promise.all(files.map(async (x) => ({ name: x.name, type: x.type, bytes: new Uint8Array(await x.arrayBuffer()) })));
    if (recs.length) await keep(recs);
    const q = new URLSearchParams({ url: f.get('url') || '', text: f.get('text') || '' });
    if (recs.length) q.set('shared', '1');
    return Response.redirect(new URL(`open.html?${q}`, self.registration.scope).href, 303);
  })());
});
