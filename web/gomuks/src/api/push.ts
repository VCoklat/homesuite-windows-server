// The page's side of notifications that come while the browser is closed (pushmuks-sw.js).
import type Client from "./client.ts"
import type { RoomID } from "./types"

async function registration(): Promise<ServiceWorkerRegistration | undefined> {
	const reg = window.isSecureContext ? await navigator.serviceWorker?.getRegistration("pushmuks") : undefined
	// without it, the browser gives the one of the page
	return reg?.scope.endsWith("/pushmuks") ? reg : undefined
}

/** what was read, here or on another device, needs no notification any more */
export async function tidyNotifications(client: Client, open?: RoomID) {
	try {
		const reg = await registration()
		for (const notif of await reg?.getNotifications() ?? []) {
			const entry = client.store.roomListEntries.get(notif.tag as RoomID)
			if (notif.tag === open || entry && !entry.unread_messages && !entry.unread_notifications) {
				notif.close()
			}
		}
	} catch (err) {
		console.warn("Notifications cannot be tidied up", err)
	}
}

/** the worker asks which chat is being read, and says which one was tapped */
export function answerWorker(client: Client) {
	if (!("serviceWorker" in navigator)) {
		return
	}
	navigator.serviceWorker.addEventListener("message", (evt: MessageEvent) => {
		if (evt.data?.type === "homesuite-chat-in-sight") {
			evt.ports[0]?.postMessage(document.visibilityState === "visible" ? client.store.activeRoomID : null)
		} else if (evt.data?.type === "homesuite-open") {
			location.hash = evt.data.hash
		}
	})
	navigator.serviceWorker.startMessages()
}

export type PushState = "on" | "off" | "blocked" | "impossible"

export async function pushState(client: Client): Promise<PushState> {
	if (!window.isSecureContext || !("PushManager" in window) || !window.Notification) {
		return "impossible"
	} else if (Notification.permission === "denied") {
		return "blocked"
	} else if (!client.store.preferences.web_push) {
		return "off"
	}
	const reg = await registration()
	return await reg?.pushManager.getSubscription() ? "on" : "off"
}

/** true if this device is told of new messages from now on */
export async function setPush(client: Client, on: boolean): Promise<PushState> {
	if (on && await Notification.requestPermission() !== "granted") {
		return pushState(client)
	}
	client.store.localPreferenceCache.web_push = on
	client.registerWebPush()
	const end = Date.now() + 15_000
	// registerWebPush turns the setting off again when the browser refuses
	while (on && client.store.localPreferenceCache.web_push && Date.now() < end) {
		if (await pushState(client) === "on") {
			return "on"
		}
		await new Promise(resolve => setTimeout(resolve, 300))
	}
	return pushState(client)
}
