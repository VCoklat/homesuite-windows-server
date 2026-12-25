// Notifications on a device whose browser is closed: the server sends them through the browser's own push service
// (encrypted, only this device can read them), so no connection is kept open for them.
// It takes the place of gomuks' worker of this name. HomeSuite's: one notification per chat that gathers its last
// lines, none for the chat that is being read, and a tap goes to the window that is open already.
self.addEventListener("install", () => self.skipWaiting())
self.addEventListener("activate", evt => evt.waitUntil(clients.claim()))

const LINES = 5
const windows = () => clients.matchAll({ type: "window", includeUncontrolled: true })

/** the chat that somebody is looking at now */
const chatInSight = async () => {
	const seen = (await windows()).find(client => client.visibilityState === "visible")
	return seen && await new Promise(resolve => {
		const { port1, port2 } = new MessageChannel()
		port1.onmessage = evt => resolve(evt.data)
		setTimeout(resolve, 500)
		seen.postMessage({ type: "homesuite-chat-in-sight" }, [port2])
	})
}

const show = async (notif, imageAuth) => {
	const { sender, room_id, sound } = notif
	const room = notif.room_name || sender.name
	const image = url => url ? `${url}&image_auth=${imageAuth}` : undefined
	const alone = sender.name === room || sender.name.startsWith(`${room} (`)
	const before = (await registration.getNotifications({ tag: room_id })).at(-1)
	const lines = [...before?.data?.lines ?? [], alone ? notif.text : `${sender.name}: ${notif.text}`].slice(-LINES)
	// somebody calls (build/whatsapp): it stays and shakes, unless the phone heard of it too late
	const rings = notif.text?.startsWith("📞 Panggilan") && Date.now() - notif.timestamp < 50_000
	await registration.showNotification(room, {
		tag: room_id,
		renotify: !!sound || rings,
		silent: !sound && !rings,
		...rings ? { requireInteraction: true, vibrate: [600, 400, 600, 400, 600, 400, 600] } : {},
		body: lines.join("\n"),
		timestamp: notif.timestamp,
		badge: "gomuks-transparent.png",
		icon: image(sender.avatar),
		image: image(notif.image),
		data: { lines, hash: `#/uri/${encodeURIComponent(`matrix:roomid/${room_id.slice(1)}`)}` },
	})
}

self.addEventListener("push", evt => {
	if (self.Notification?.permission !== "granted") {
		return
	}
	const { messages = [], image_auth } = evt.data.json()
	evt.waitUntil((async () => {
		const inSight = await chatInSight()
		// one after the other: each adds its line to the one before
		for (const notif of messages) {
			if (notif.room_id !== inSight) {
				await show(notif, image_auth)
			}
		}
	})())
})

self.addEventListener("notificationclick", evt => {
	const { hash } = evt.notification.data
	evt.notification.close()
	evt.waitUntil((async () => {
		const open = await windows()
		const window = open.find(client => client.visibilityState === "visible") ?? open[0]
		try {
			if (window) {
				window.postMessage({ type: "homesuite-open", hash })
				await window.focus()
				return
			}
		} catch (err) {
			console.warn("That window cannot be shown", err)
		}
		await clients.openWindow(new URL(hash, location.origin))
	})())
})
