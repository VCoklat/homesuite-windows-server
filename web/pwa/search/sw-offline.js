
// ---- HomeSuite: offline. The start page and the last searches you opened stay available offline
// (search results themselves need the internet); anything else shows a short offline page.
/* __SILENT__ */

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
  const pages = caches.open(HS_PAGES);
  const asking = fetch(req).then((res) => {
    if (res.ok) {
      const copy = res.clone();
      event.waitUntil(
        pages.then(async (cache) => {
          await cache.put(req, copy);
          const keys = await cache.keys();
          for (const k of keys.slice(0, Math.max(0, keys.length - HS_MAX_PAGES))) {
            if (new URL(k.url).pathname !== "/") await cache.delete(k);
          }
        })
      );
    }
    return res;
  });
  // a search asks many engines and may take a while; only the start page is known to come at once
  const patience = url.pathname === "/" ? HS_PATIENCE : 15000;
  event.respondWith(
    hsServerOr(event, asking, pages.then((cache) => cache.match(req)), patience).then(async (res) =>
      res.type === "error" ? (await (await pages).match("/")) || HS_OFFLINE.clone() : res
    )
  );
});
