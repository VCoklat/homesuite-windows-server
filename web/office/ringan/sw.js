// The light Office is gone: its worker takes its files away and ends, so that the page here can lead on to the editors.
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (e) => e.waitUntil((async () => {
  for (const n of await caches.keys()) if (n.startsWith('hs-ringan-')) await caches.delete(n);
  await self.registration.unregister();
})()));
