// What + opens: a WhatsApp number or a mail address to write to, and the accounts that can be connected, in the words
// of somebody who never heard of rooms and bots. gomuks' own form, with everything Matrix can do, is behind the last
// line. The bots answer in their own chats; here the answer is read, and the chat it speaks of is opened.
import React, { use, useState } from "react"
import Client from "@/api/client.ts"
import { RoomStateStore } from "@/api/statestore"
import { MemDBEvent, MessageEventContent, RoomID, UserID } from "@/api/types"
import { isMobileDevice } from "@/util/ismobile.ts"
import ClientContext from "./ClientContext.ts"
import MainScreenContext from "./MainScreenContext.ts"
import { ModalCloseContext, ModalContext, modals } from "./modal"
import AssistantIcon from "@/icons/asisten.svg?react"

async function until<T>(find: () => T | undefined | null | false, ms: number): Promise<T | undefined> {
	const end = Date.now() + ms
	for (;;) {
		const found = find()
		if (found) {
			return found
		} else if (Date.now() > end) {
			return undefined
		}
		await new Promise(resolve => setTimeout(resolve, 150))
	}
}

const botID = (client: Client, name: string): UserID => `@${name}:${client.userID.slice(client.userID.indexOf(":") + 1)}`

/** the chat with one of HomeSuite's bots, new if there is none */
async function botChat(client: Client, name: string): Promise<RoomStateStore> {
	const bot = botID(client, name)
	const known = client.store.roomList.current.findLast(entry => entry.dm_user_id === bot)
	const room = known && client.store.rooms.get(known.room_id)
	if (room) {
		return room
	}
	const { room_id } = await client.rpc.createRoom({
		preset: "trusted_private_chat", visibility: "private", is_direct: true, invite: [bot],
	})
	const created = await until(() => client.store.rooms.get(room_id), 15_000)
	if (!created) {
		throw new Error("Chat dengan bot tidak bisa dibuat")
	}
	await until(() => created.getStateEvent("m.room.member", bot)?.content.membership === "join", 8_000)
	return created
}

const say = (client: Client, room: RoomStateStore, body: string) => client.sendMessage({
	room_id: room.roomID, text: "", base_content: { msgtype: "m.text", body } as MessageEventContent,
})

const linked = (evt: MemDBEvent): RoomID | undefined => {
	const text = evt.content.formatted_body ?? evt.content.body
	const link = typeof text === "string" && text.match(/matrix\.to\/#\/((?:!|%21)[^?")\s<]+)/)
	return link ? decodeURIComponent(link[1]) as RoomID : undefined
}

/** asks a bot to open a chat with somebody: the chat, or the bot's reason why not */
async function start(client: Client, name: string, command: string): Promise<{ chat?: RoomStateStore, reason?: string }> {
	const room = await botChat(client, name)
	const bot = botID(client, name)
	const before = new Set(room.timelineCache.map(evt => evt?.event_id))
	const answers = () => room.timelineCache.filter(evt =>
		evt && evt.sender === bot && evt.type === "m.room.message" && !before.has(evt.event_id)) as MemDBEvent[]
	await say(client, room, command)
	const answer = await until(answers, 30_000) && (await until(() => answers().find(linked), 1_500) ?? answers().at(-1))
	if (!answer) {
		return { reason: "Tidak ada jawaban. Coba lagi sebentar lagi." }
	}
	const roomID = linked(answer)
	const chat = roomID && await until(() => client.store.rooms.get(roomID), 10_000)
	return chat ? { chat } : { reason: String(answer.content.body ?? "") }
}

/** 0812… is a number in Indonesia */
function toNumber(text: string): string | null {
	const digits = text.replace(/[\s().\-/]/g, "").replace(/^00/, "+").replace(/^0/, "+62").replace(/^(?=\d)/, "+")
	return /^\+[1-9]\d{6,14}$/.test(digits) ? digits : null
}

const isAddress = (text: string) => /^[^\s@,;<>"]+@[^\s@,;<>"]+\.[^\s@,;<>".]+$/.test(text)

const inWords = (reason: string) => {
	if (/logged in/i.test(reason)) {
		return "WhatsApp belum disambungkan. Tekan WhatsApp di bawah ini."
	} else if (/not on whatsapp/i.test(reason)) {
		return "Nomor ini tidak terdaftar di WhatsApp."
	}
	return reason
}

interface Account {
	bot: string
	/** how the names of the people behind it begin (a mail chat has a mark of its own) */
	people?: string
	name: string
	hint: string
	command: string
	color: string
}

const ACCOUNTS: Account[] = [
	// a phone cannot scan its own screen: it gets a code to type instead
	{ bot: "whatsappbot", people: "@whatsapp_", name: "WhatsApp", hint: isMobileDevice ? "dengan kode, atau QR lewat laptop" : "pindai QR dengan HP",
		command: isMobileDevice ? "login phone" : "login qr", color: "#25d366" },
	{ bot: "instagrambot", people: "@instagram_", name: "Instagram", hint: "pesan (DM)", command: "login android", color: "#d62976" },
	{ bot: "emailbot", name: "Email", hint: "Gmail, Yahoo, dan lainnya", command: "login", color: "#4285f4" },
]

const NewChat = () => {
	const client = use(ClientContext)!
	const mainScreen = use(MainScreenContext)
	const openModal = use(ModalContext)
	const close = use(ModalCloseContext)
	const [text, setText] = useState("")
	const [busy, setBusy] = useState("")
	const [reason, setReason] = useState("")

	// one that brought chats needs no sign-in: its bot's chat is opened as it is
	const isConnected = (account: Account) =>
		client.store.roomList.current.some(entry => account.people ? entry.dm_user_id?.startsWith(account.people) : entry.email)
	const run = (what: string, work: () => Promise<RoomID | undefined>) => {
		setBusy(what)
		setReason("")
		work().then(roomID => {
			if (roomID) {
				close()
				mainScreen.setActiveRoom(roomID)
			}
		}, err => setReason(err instanceof Error ? err.message : String(err))).finally(() => setBusy(""))
	}
	const onSubmit = (evt: React.FormEvent) => {
		evt.preventDefault()
		const to = text.trim().replace(/^mailto:/i, "")
		const number = toNumber(to)
		if (!number && !isAddress(to)) {
			setReason("Tulis nomor WhatsApp (contoh: 0812 3456 7890) atau alamat email.")
			return
		}
		run("start", async () => {
			const { chat, reason } = number
				? await start(client, "whatsappbot", `start-chat ${number}`)
				: await start(client, "emailbot", `tulis ${to}`)
			setReason(inWords(reason ?? ""))
			return chat?.roomID
		})
	}
	const assistant = () => run("asisten", async () => (await botChat(client, "asisten")).roomID)
	const connect = (account: Account) => run(account.bot, async () => {
		const room = await botChat(client, account.bot)
		if (!isConnected(account)) {
			await say(client, room, account.command)
		}
		return room.roomID
	})
	return <div className="hs-new-chat">
		<h3>Chat baru</h3>
		<form onSubmit={onSubmit}>
			<input
				autoFocus={!isMobileDevice}
				value={text}
				onChange={evt => setText(evt.target.value)}
				placeholder="Nomor WA atau email"
				aria-label="Nomor WhatsApp atau alamat email"
				autoCapitalize="off"
				autoComplete="off"
				spellCheck={false}
			/>
			<button type="submit" disabled={!text.trim() || !!busy}>{busy === "start" ? "Membuka…" : "Mulai"}</button>
		</form>
		<div className={reason ? "reason" : "hint"} role="status">{reason || "Nomor 08… dibaca sebagai nomor Indonesia. Negara lain: awali dengan +"}</div>
		<button className="account" disabled={!!busy} onClick={assistant}>
			<span className="mark" style={{ backgroundColor: "#0f766e" }}><AssistantIcon/></span>
			<span className="name">Asisten</span>
			<span className="hint">{busy === "asisten" ? "membuka…" : "AI di PC Anda: tanya, catat, ingatkan"}</span>
		</button>
		<h4>Sambungkan akun</h4>
		{ACCOUNTS.map(account => <button
			key={account.bot} className="account" disabled={!!busy} onClick={() => connect(account)}
		>
			<span className="mark" style={{ backgroundColor: account.color }}>{account.name[0]}</span>
			<span className="name">{account.name}</span>
			<span className="hint">{busy === account.bot ? "membuka…" : isConnected(account) ? "tersambung · buka botnya" : account.hint}</span>
		</button>)}
		<button className="more" onClick={() => {
			close()
			openModal(modals.createRoom())
		}}>Grup atau ruang Matrix…</button>
	</div>
}

export default NewChat
