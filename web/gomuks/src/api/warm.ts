// What the chat showed last, kept on this device: it opens at once, also while the server cannot be reached.
// gomuks keeps the list of chats itself (statestore/cache.ts, which it used with only one of its kinds of connection).
// Here: the last messages of the chats that were open, who is signed in, and the page itself (homesuite-sw.js).
// Signing out, or another person signing in, removes all of it.
import type Client from "./client.ts"
import type { RoomStateStore } from "./statestore"
import type { ClientState, DBReceipt, EventID, RawDBEvent, RoomID, TimelineRowTuple } from "./types"

/** what the last messages of a chat need to be shown */
export interface KeptChat {
	room_id: RoomID
	at: number
	timeline: TimelineRowTuple[]
	events: RawDBEvent[]
	members: RawDBEvent[]
	receipts: Record<EventID, DBReceipt[]>
}

const DB = "homesuite-chat"
const STORE = "chats"
const CHATS = 60
const MESSAGES = 40

const chats = new Map<RoomID, KeptChat>()
/** all that this device keeps can be had with get() */
export let allRead: Promise<void> = Promise.resolve()
let db: Promise<IDBDatabase> | undefined

const done = <T>(req: IDBRequest<T>) => new Promise<T>((resolve, reject) => {
	req.onsuccess = () => resolve(req.result)
	req.onerror = () => reject(req.error)
})

function open(): Promise<IDBDatabase> {
	db ??= new Promise((resolve, reject) => {
		const req = indexedDB.open(DB, 1)
		req.onupgradeneeded = () => req.result.createObjectStore(STORE, { keyPath: "room_id" })
		req.onsuccess = () => {
			req.result.onversionchange = () => {
				req.result.close()
				db = undefined
			}
			resolve(req.result)
		}
		req.onerror = () => reject(req.error)
	})
	return db
}

const store = async (mode: IDBTransactionMode) => (await open()).transaction(STORE, mode).objectStore(STORE)

/** the chat that opens first, and the others when there is time */
export async function load(first?: RoomID) {
	try {
		if (first) {
			const chat = await done<KeptChat | undefined>((await store("readonly")).get(first))
			if (chat) {
				chats.set(first, chat)
			}
		}
	} catch (err) {
		console.warn("Kept messages cannot be read", err)
		return
	}
	allRead = new Promise(resolve => setTimeout(async () => {
		try {
			for (const chat of await done<KeptChat[]>((await store("readonly")).getAll())) {
				if (!chats.has(chat.room_id)) {
					chats.set(chat.room_id, chat)
				}
			}
		} catch (err) {
			console.warn("Kept messages cannot be read", err)
		}
		reading = false
		resolve()
	}, 1500))
	reading = true
}

let reading = false

export const get = (roomID: RoomID) => chats.get(roomID)

/** a chat that is opened before all of them have been read */
export async function find(roomID: RoomID): Promise<KeptChat | undefined> {
	if (reading && !chats.has(roomID)) {
		try {
			const chat = await done<KeptChat | undefined>((await store("readonly")).get(roomID))
			if (chat && !chats.has(roomID)) {
				chats.set(roomID, chat)
			}
		} catch (err) {
			console.warn("Kept messages cannot be read", err)
		}
	}
	return chats.get(roomID)
}

/** a chat that is closed, or a page that is put away */
export async function keep(room: RoomStateStore) {
	const chat = room.keep(MESSAGES)
	if (!chat) {
		return
	}
	chats.delete(chat.room_id)
	chats.set(chat.room_id, chat)
	try {
		const kept = await store("readwrite")
		kept.put(chat)
		const oldest = [...chats.values()].sort((a, b) => a.at - b.at)
		for (const { room_id } of oldest.slice(0, Math.max(0, oldest.length - CHATS))) {
			chats.delete(room_id)
			kept.delete(room_id)
		}
	} catch (err) {
		console.warn("Messages cannot be kept", err)
	}
}

type SignedIn = ClientState & { is_logged_in: true }

export function lastState(): SignedIn | null {
	try {
		return JSON.parse(localStorage.hs_client_state ?? "null")
	} catch {
		return null
	}
}

export function rememberState(state: ClientState) {
	if (state.is_logged_in && state.is_verified) {
		localStorage.hs_client_state = JSON.stringify(state)
	} else {
		delete localStorage.hs_client_state
	}
}

export async function forget() {
	delete localStorage.hs_client_state
	chats.clear()
	try {
		(await store("readwrite")).clear()
	} catch (err) {
		console.warn("Kept messages cannot be removed", err)
	}
}

/** a borrowed device: nothing of the chats, the sign-in and the page stays on it */
export async function forgetDevice(client: Client) {
	client.rpc.stop()
	for (const reg of await navigator.serviceWorker?.getRegistrations() ?? []) {
		await reg.pushManager?.getSubscription().then(sub => sub?.unsubscribe()).catch(() => {})
		await reg.unregister()
	}
	await Promise.all([forget(), client.store.deleteCache()]).catch(err => console.warn("Not all could be removed", err))
	for (const name of await caches.keys()) {
		await caches.delete(name)
	}
	localStorage.clear()
	sessionStorage.clear()
}

let touched = false
for (const type of ["pointerdown", "keydown", "wheel"]) {
	window.addEventListener(type, () => { touched = true }, { capture: true, once: true, passive: true })
}

/** a newer page took the place of the one this was opened with: at once if nobody touched it yet, else when it is put away */
function onNewerPage() {
	console.info("A newer chat page is ready")
	if (!touched || document.visibilityState === "hidden") {
		location.reload()
	} else {
		document.addEventListener("visibilitychange", () => location.reload(), { once: true })
	}
}

/** the page that opens the next time */
async function keptPage() {
	const name = (await caches.keys()).findLast(name => name.startsWith("homesuite-chat-page"))
	const cache = name ? await caches.open(name) : undefined
	return { cache, html: await (await cache?.match("./"))?.text() }
}

// the browser asks for a newer page by itself too, often before keepPage does
const own = import.meta.url.slice(import.meta.url.lastIndexOf("/") + 1)
let newer = false
if (import.meta.env.PROD && "serviceWorker" in navigator) {
	navigator.serviceWorker.addEventListener("controllerchange", async () => {
		const { html } = await keptPage()
		if (html && !html.includes(own) && !newer) {
			newer = true
			onNewerPage()
		}
	})
}

/**
 * The next time the page itself comes from this device (homesuite-sw.js). Whether there is a newer one is asked after
 * the page has opened: about a kilobyte.
 */
export async function keepPage() {
	if (!import.meta.env.PROD || !window.isSecureContext || !("serviceWorker" in navigator) || window.gomuksAndroid) {
		return
	}
	try {
		const worker = await navigator.serviceWorker.register("homesuite-sw.js")
		await worker.update()
		if (worker.installing || worker.waiting) {
			return
		}
		// the server writes its settings into the page
		const { cache, html: before } = await keptPage()
		const page = cache && before && await fetch("./", { cache: "no-cache" })
		if (page && page.ok) {
			const now = await page.clone().text()
			const parts = (html: string) => html.match(/assets\/[^"]+/g)?.join()
			if (now !== before && parts(now) === parts(before)) {
				await cache.put("./", page)
			}
		}
	} catch (err) {
		console.warn("The page cannot be kept on this device", err)
	}
}
