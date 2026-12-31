// The light Office works without a network: its few files are kept, and asked for anew while the server answers.
const NAME = 'hs-ringan-1', FILES = ['./', 'app.js', 'style.css', 'zip.js', 'docx.js', 'xlsx.js', 'formula.js', 'pptx.js'];
self.addEventListener('install', (e) => e.waitUntil(caches.open(NAME).then((c) => c.addAll(FILES)).then(() => self.skipWaiting())));
self.addEventListener('activate', (e) => e.waitUntil(caches.keys().then((l) => Promise.all(l.filter((n) => n.startsWith('hs-ringan-') && n !== NAME).map((n) => caches.delete(n)))).then(() => self.clients.claim())));
self.addEventListener('fetch', (e) => {
  const u = new URL(e.request.url);
  if (e.request.method !== 'GET' || u.origin !== location.origin || !u.pathname.startsWith('/ringan/')) return;
  const key = u.pathname;
  e.respondWith(caches.open(NAME).then(async (c) => {
    const kept = await c.match(key), now = fetch(e.request.mode === 'navigate' ? key : e.request, { cache: 'no-cache' }).then((r) => { if (r.ok) c.put(key, r.clone()); return r; });
    if (!kept) return now;
    e.waitUntil(now.catch(() => {}));
    return kept; // at once; what is new shows the next time
  }));
});
