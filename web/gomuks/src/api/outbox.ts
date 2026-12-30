// Messages that are not sent yet. They show in the chat at once and go out as soon as there is a connection, also when
// the page was closed in between. Each carries a number of its own (ID), by which a message that was on its way when
// the connection broke is found again in the chat instead of being sent twice.
import { NonNullCachedEventDispatcher } from "@/util/eventdispatcher.ts"
import type Client from "./client.ts"
import { ConnectionLostError } from "./hsclient.ts"
import type { SendMessageParams } from "./rpc.ts"
import type { RoomStateStore } from "./statestore"
import type { EventRowID, MemDBEvent, RawDBEvent } from "./types"

const ID = "homesuite.id"
const KEY = "hs_outbox"

interface Waiting {
	id: string
	row: EventRowID
	at: number
	params: SendMessageParams
	/** it may have arrived already */
	tried?: boolean
}

/** a gallery as single messages; anything else as it is */
export function apart(params: SendMessageParams): SendMessageParams[] {
	const all = params.base_content
	if (!all || (all.msgtype !== "dm.filament.gallery" && all.msgtype !== "m.gallery")
		|| params.relates_to?.rel_type === "m.replace") {
		return [params]
	}
	const items = all.items ?? all.itemtypes ?? []
	if (!items.length) {
		return [params]
	}
	// a thread goes on with all of them; an answer to a message is only the first
	const thread = params.relates_to?.rel_type === "m.thread" ? params.relates_to : undefined
	return items.map((item, i) => ({
		...params,
		base_content: item,
		...i ? {
			text: "",
			mentions: { user_ids: [], room: false },
			url_previews: undefined,
			relates_to: thread,
		} : {},
	}))
}

export default class Outbox {
	#list: Waiting[] = []
	#busy = false
	readonly #answers = new Map<string, { resolve: (evt: RawDBEvent | null) => void, reject: (err: unknown) => void }>()
	readonly waiting = new NonNullCachedEventDispatcher(0)

	constructor(private readonly client: Client) {
		try {
			this.#list = JSON.parse(localStorage[KEY] ?? "[]")
			for (const item of this.#list) {
				item.tried = true
			}
		} catch {
			delete localStorage[KEY]
		}
		this.waiting.current = this.#list.length
	}

	#save() {
		if (this.#list.length) {
			localStorage[KEY] = JSON.stringify(this.#list)
		} else {
			delete localStorage[KEY]
		}
		this.waiting.emit(this.#list.length)
	}

	/** Several pictures at once: the bridges to WhatsApp and Instagram do not know the "gallery" that the message box makes
	 * of them ("unsupported message type"). Each goes as a message of its own; the words and the reply stay with the first. */
	send(params: SendMessageParams): Promise<RawDBEvent | null> {
		const [first, ...others] = apart(params)
		const sent = new Promise<RawDBEvent | null>((resolve, reject) => {
			this.#answers.set(this.#add(first), { resolve, reject })
		})
		// without somebody who waits for it, one that is refused stays in the chat by itself, to be sent again alone
		others.forEach(one => this.#add(one))
		this.run()
		return sent
	}

	#add(params: SendMessageParams): string {
		const id = crypto.randomUUID()
		const at = Date.now()
		const row = -(at * 100 + this.#list.length % 100)
		const item = { id, at, row, params: { ...params, extra: { ...params.extra, [ID]: id } } }
		this.#list.push(item)
		this.#save()
		this.#show(item)
		return id
	}

	/** the messages that wait, in their chats: after a start, or when the list of chats was read anew */
	showAll() {
		this.#list.forEach(item => this.#show(item))
	}

	#show({ id, row, at, params }: Waiting) {
		const room = this.client.store.rooms.get(params.room_id)
		// a correction shows when it is there; a command is not a message
		const rel = params.relates_to
		if (!room || room.eventsByRowID.has(row) || rel?.rel_type === "m.replace"
			|| params.text.startsWith("/") || (!params.text && !params.base_content)) {
			return
		}
		const text = params.text || params.base_content?.body || ""
		room.pendingEvents.push(row)
		room.applyEvent({
			rowid: row,
			timeline_rowid: 0,
			room_id: room.roomID,
			event_id: `~${id}`,
			sender: this.client.userID,
			type: "m.room.message",
			timestamp: at,
			content: {
				msgtype: "m.text",
				...params.base_content,
				body: text,
				...(rel ? { "m.relates_to": rel } : {}),
			},
			local_content: { was_plaintext: true },
			unsigned: {},
			unread_type: 0,
		}, true)
		room.notifyTimelineSubscribers()
	}

	#gone(item: Waiting, room?: RoomStateStore) {
		this.#list = this.#list.filter(other => other !== item)
		this.#save()
		const shown = room?.eventsByRowID.get(item.row)
		if (room && shown) {
			room.removeFailedEvent(shown)
			room.eventsByRowID.delete(shown.rowid)
			room.eventsByID.delete(shown.event_id)
		}
	}

	/** a message of ours that came with the others */
	arrived(events: Iterable<RawDBEvent | MemDBEvent>) {
		if (!this.#list.length) {
			return
		}
		for (const evt of events) {
			const id = ((evt as RawDBEvent).decrypted ?? evt.content)?.[ID]
			const item = id && this.#list.find(other => other.id === id)
			if (item) {
				this.#gone(item, this.client.store.rooms.get(item.params.room_id))
			}
		}
	}

	async #arrivedBefore(item: Waiting): Promise<boolean> {
		const { events } = await this.client.rpc.paginate(item.params.room_id, 0, 50)
		this.arrived(events)
		return !this.#list.includes(item)
	}

	run = async () => {
		if (this.#busy) {
			return
		}
		this.#busy = true
		try {
			while (this.#list.length && this.client.rpc.connect.current?.connected) {
				await this.#next(this.#list[0])
			}
		} catch (err) {
			// the next connection goes on
			if (!(err instanceof ConnectionLostError)) {
				console.error("Failed to send the waiting messages", err)
			}
		} finally {
			this.#busy = false
		}
	}

	async #next(item: Waiting) {
		const answer = this.#answers.get(item.id)
		if (item.tried && await this.#arrivedBefore(item)) {
			this.#answers.delete(item.id)
			answer?.resolve(null)
			return
		}
		item.tried = true
		this.#save()
		let evt: RawDBEvent | null
		try {
			evt = await this.client.rpc.sendMessage(item.params)
		} catch (err) {
			if (err instanceof ConnectionLostError) {
				throw err
			}
			// refused by the server: the message box shows it with the reason, to be corrected and sent again
			const room = this.client.store.rooms.get(item.params.room_id)
			this.#gone(item, room)
			this.#answers.delete(item.id)
			if (answer) {
				answer.reject(err)
			} else if (room) {
				this.#refused(item, room, err)
			}
			return
		}
		const room = this.client.store.rooms.get(item.params.room_id)
		if (evt && room) {
			this.client.handleOutgoingEvent(evt, room)
		}
		this.#gone(item, room)
		this.#answers.delete(item.id)
		answer?.resolve(evt)
	}

	#refused(item: Waiting, room: RoomStateStore, err: unknown) {
		this.client.handleOutgoingEvent({
			rowid: item.row,
			timeline_rowid: 0,
			room_id: room.roomID,
			event_id: `~gomuks-internal-fe-${item.at}`,
			sender: this.client.userID,
			type: "m.room.message",
			timestamp: item.at,
			content: { msgtype: "m.text", ...item.params.base_content, body: item.params.text || item.params.base_content?.body || "" },
			local_content: { was_plaintext: true },
			unsigned: {},
			send_error: `${err}`,
			transaction_id: "meow",
			unread_type: 0,
		}, room)
	}
}
