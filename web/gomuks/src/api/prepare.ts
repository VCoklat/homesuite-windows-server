// The chats at the top of the list open at once, also those that were never opened on this device: their newest
// messages are fetched right after the page has connected, while the phone's radio is awake anyway. Only the chats
// that got messages since then are asked for, once in a connection; compressed that is a few kilobytes for each.
import type Client from "./client.ts"
import type { RoomStateStore } from "./statestore"
import { slowLine } from "./line.ts"
import * as warm from "./warm.ts"

const CHATS = 20
const MAILS = 6
// on a slow line fewer of them, one after the other: what the person opens comes first
const SLOW_CHATS = 6
const SLOW_MAILS = 2

let done = 0

/** the message that the list shows of a chat is not here */
function lacksNewest(room: RoomStateStore): boolean {
	const newest = room.meta.current.preview_event_rowid
	if (!newest || (room.known && !room.stale)) {
		return false
	}
	const here = room.known ? room.timeline : warm.get(room.roomID)?.timeline
	return !here?.some(row => row.event_rowid === newest)
}

export async function prepareChats(client: Client) {
	const { store } = client
	const connection = store.connection
	if (done === connection) {
		return
	}
	done = connection
	await warm.allRead
	const wanted = () => connection === store.connection && document.visibilityState === "visible"
	const slow = slowLine()
	const list = store.roomList.current.filter(entry => !entry.archived)
	const rooms = [
		...list.filter(entry => entry.email).slice(slow ? -SLOW_MAILS : -MAILS),
		...list.filter(entry => !entry.email).slice(slow ? -SLOW_CHATS : -CHATS),
	].map(entry => store.rooms.get(entry.room_id)).filter(room => room !== undefined && lacksNewest(room))
	const got: RoomStateStore[] = []
	const fetchSome = async () => {
		for (let room = rooms.pop(); room && wanted(); room = rooms.pop()) {
			await client.refreshTimeline(room, true)
			if (room.known && !room.stale) {
				got.push(room)
			}
		}
	}
	await Promise.all(slow ? [fetchSome()] : [fetchSome(), fetchSome(), fetchSome()])
	// the names in groups, all in one request
	await Promise.all(got.flatMap(room => [...new Set(room.timelineCache.map(evt => evt?.sender ?? ""))]
		.map(sender => sender && client.requestMemberEvent(room, sender))))
	for (const room of got) {
		await warm.keep(room)
	}
}

/** what came to chats that are not open, before the page is put away */
export function keepChanged(client: Client) {
	for (const room of client.store.rooms.values()) {
		if (room.known && !room.stale
			&& warm.get(room.roomID)?.timeline.at(-1)?.event_rowid !== room.timeline.at(-1)?.event_rowid) {
			warm.keep(room)
		}
	}
}
