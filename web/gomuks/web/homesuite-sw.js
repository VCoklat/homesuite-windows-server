// The chat page from this device: it opens without waiting for the server. Only the page's own files pass through here,
// never messages, pictures or the sign-in. Built in for each version of the page (vite-homesuite.ts): a browser that
// finds this file changed fetches the new page in the background, and compiles it while it is at it, which saves a
// slow phone a fifth of a second at each start.
const NAME = "homesuite-chat-page"
const CACHE = `${NAME}-__VERSION__`
const PARTS = __PARTS__

self.addEventListener("install", evt => {
	// where the browser can, it takes the files from the cache without even starting this worker (Chrome 123 and later)
	if (evt.addRoutes) {
		const source = { cacheName: CACHE }
		const at = pathname => ({ urlPattern: new URLPattern({ pathname }) })
		evt.waitUntil(evt.addRoutes([
			{ condition: { ...at("/assets/*"), requestMethod: "GET" }, source },
			{ condition: { urlPattern: new URLPattern({ pathname: "/", search: "" }), requestMode: "navigate" }, source },
			// pictures, files and the sign-in go straight to the server
			{ condition: at("/_gomuks/*"), source: "network" },
			{ condition: at("/hs-*"), source: "network" },
		]).catch(err => console.warn("No shortcuts", err)))
	}
	evt.waitUntil((async () => {
		// the newest page is the one that was added last, also when an older version comes back
		await caches.delete(CACHE)
		const cache = await caches.open(CACHE)
		await cache.addAll([new Request("./", { cache: "no-cache" }), ...PARTS])
		await self.skipWaiting()
	})())
})

self.addEventListener("activate", evt => evt.waitUntil((async () => {
	// a page of the version before may still be open and need parts it has not used yet
	const old = (await caches.keys()).filter(name => name.startsWith(NAME) && name !== CACHE)
	await Promise.all(old.slice(0, -1).map(name => caches.delete(name)))
	await self.clients.claim()
})()))

const part = async request => {
	const kept = await caches.match(request, { ignoreVary: true })
	if (kept) {
		return kept
	}
	const res = await fetch(request)
	if (res.status === 200) {
		const cache = await caches.open(CACHE)
		await cache.put(request, res.clone())
	}
	return res
}

self.addEventListener("fetch", evt => {
	const { request } = evt
	const url = new URL(request.url)
	if (request.method !== "GET" || url.origin !== location.origin) {
		return
	}
	if (url.pathname.startsWith("/assets/")) {
		// named by their content: they never change
		evt.respondWith(part(request))
	} else if (request.mode === "navigate" && url.pathname === "/" && !url.search) {
		evt.respondWith(caches.open(CACHE).then(cache => cache.match("./")).then(kept => kept ?? fetch(request)))
	}
})
