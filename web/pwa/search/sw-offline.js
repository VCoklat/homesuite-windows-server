
// ---- HomeSuite: offline. The start page and the last searches you opened stay available offline
// (search results themselves need the internet); anything else shows a short offline page.
const HS_PAGES = "degoog-pages-v1";
const HS_MAX_PAGES = 40;
const HS_OFFLINE = new Response(
  '<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">' +
    '<title>Offline</title><body style="font:16px system-ui;padding:40px;text-align:center;color:#555">' +
    '<h2>Anda sedang offline</h2><p>Pencarian baru butuh internet. Pencarian yang pernah Anda buka tetap bisa dilihat.</p>' +
    '<p><a href="/">Ke halaman awal</a></p></body>',
  { headers: { "Content-Type": "text/html; charset=utf-8" } }
);

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches.open(HS_PAGES).then((c) => c.add("/").catch(() => {}))
  );
});

self.addEventListener("fetch", (event) => {
  const req = event.request;
  if (req.method !== "GET" || req.mode !== "navigate") return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin || url.pathname.startsWith("/settings")) return;
  event.respondWith(
    fetch(req)
      .then(async (res) => {
        if (res.ok) {
          const cache = await caches.open(HS_PAGES);
          await cache.put(req, res.clone());
          const keys = await cache.keys();
          for (const k of keys.slice(0, Math.max(0, keys.length - HS_MAX_PAGES))) {
            if (new URL(k.url).pathname !== "/") await cache.delete(k);
          }
        }
        return res;
      })
      .catch(async () => {
        const cache = await caches.open(HS_PAGES);
        return (await cache.match(req)) || (await cache.match("/")) || HS_OFFLINE.clone();
      })
  );
});
