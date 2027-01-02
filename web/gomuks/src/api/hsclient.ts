// HomeSuite's connection between the chat page and its server, for a phone that is taken out, read and put away.
//
// gomuks' own (wsclient.ts) lets the browser close the old connection before it makes a new one. After the phone
// slept nobody is left at the other end to say goodbye, so the browser waits for seconds, and meanwhile a notice
// covered the whole page. Here:
//  - the old connection is let go at once, and a new one is made the moment the page is looked at again;
//  - what was asked while there was no connection waits for the next one instead of failing;
//  - a phone's page that is out of sight for a minute hangs up (the server keeps what it misses);
//  - the sign of life comes every four minutes instead of every 15 seconds. A phone's radio stays awake for about ten
//    seconds after each message, and Tailscale keeps its path open with a packet every three seconds for 45 seconds
//    after the last one: every 15 seconds meant that neither ever slept while a chat was open. A connection that died
//    is noticed when something is asked and nothing comes back.
import { isMobileDevice } from "@/util/ismobile.ts"
import { CancellablePromise } from "@/util/promise.ts"
import RPCClient from "./rpc.ts"
import type { RPCCommand } from "./types"
import { slowLine } from "./line.ts"
import { keepPage } from "./warm.ts"
import { checkUpdate } from "./wsclient.ts"

const PING_INTERVAL = 240_000
const PING_ANSWER = 8_000
/** a page that comes back asks whether the connection still works, for so long */
const WAKE_ANSWER = 2500
/** something was asked and nothing at all came: ask for a sign of life after the first, give up after the second */
const ASKED_ANSWER = 3_000
/** the same on a slow line: an answer that is on its way counts only once all of it is there, and a new connection asks anew */
const SLOW_ANSWER = 12_000
/** a phone's page out of sight for so long hangs up */
const HIDDEN_KEEP = 60_000
/** how long each attempt may take */
const ATTEMPTS = [5_000, 8_000, 15_000, 30_000]
/** the sign-in lasts seven days from its last use */
const RENEW_SIGN_IN = 24 * 60 * 60 * 1000

/** the connection broke while this was asked, and it cannot simply be asked again */
export class ConnectionLostError extends Error {
	constructor() {
		super("Sambungan terputus")
	}
}

/** changes nothing, or may be done twice */
const repeatable = (command: string) => command.startsWith("get_") || command.startsWith("search_")
	|| ["paginate", "mark_read", "resolve_alias", "register_push", "listen_to_device", "set_account_data"].includes(command)

export default class HSClient extends RPCClient {
	#conn: WebSocket | null = null
	#lastMessage = 0
	#lastReceivedEvt = 0
	#listenerID?: number
	#resumeRunID = ""
	#stopped = true
	#failures = 0
	/** the sign-in was refused: only the person can go on */
	#refused = false
	/** how many connections there have been: what was fetched over the present one is up to date */
	connections = 0
	#ping?: ReturnType<typeof setInterval>
	#retry?: ReturnType<typeof setTimeout>
	#guard?: ReturnType<typeof setTimeout>
	#answer?: ReturnType<typeof setTimeout>
	#hide?: ReturnType<typeof setTimeout>
	readonly #asked = new Map<number, { cmd: RPCCommand, sent: boolean }>()

	constructor(readonly addr: string, readonly compress: boolean = false) {
		super()
	}

	get isConnected() {
		return this.#conn?.readyState === WebSocket.OPEN
	}

	start() {
		if (!this.#stopped) {
			return
		}
		this.#stopped = false
		window.addEventListener("focus", this.#wake)
		window.addEventListener("pageshow", this.#wake)
		window.addEventListener("online", this.#wake)
		document.addEventListener("resume", this.#wake)
		document.addEventListener("visibilitychange", this.#onVisibility)
		if (this.#signedIn) {
			this.#connect()
		} else {
			this.#signInAndConnect()
		}
	}

	stop() {
		this.#stopped = true
		window.removeEventListener("focus", this.#wake)
		window.removeEventListener("pageshow", this.#wake)
		window.removeEventListener("online", this.#wake)
		document.removeEventListener("resume", this.#wake)
		document.removeEventListener("visibilitychange", this.#onVisibility)
		clearTimeout(this.#hide)
		this.#letGo()
		this.#rejectAll(() => true)
	}

	/** the person does not want to wait for the next attempt */
	hurry = () => {
		if (this.#refused) {
			this.#refused = false
			this.#signInAndConnect()
		} else {
			this.#wake()
		}
	}

	/** someone looks at the page, or the network is back: is the connection still there? */
	#wake = () => {
		if (this.#stopped || this.#refused || document.visibilityState === "hidden") {
			return
		}
		clearTimeout(this.#hide)
		if (this.isConnected) {
			if (Date.now() - this.#lastMessage > 15_000) {
				this.#sendPing(slowLine() ? ASKED_ANSWER * 2 : WAKE_ANSWER)
			}
		} else if (!this.#conn) {
			this.#failures = 0
			this.#connect()
		}
	}

	#onVisibility = () => {
		clearTimeout(this.#hide)
		if (document.visibilityState !== "hidden") {
			this.#wake()
		} else if (isMobileDevice) {
			this.#hide = setTimeout(() => {
				this.#letGo()
				this.#status(false, true, null)
			}, HIDDEN_KEEP)
		}
	}

	get #signedIn(): boolean {
		return Date.now() - (+localStorage.hs_signed_in || 0) < 6 * RENEW_SIGN_IN
	}

	async doAuth(signal?: AbortSignal): Promise<void> {
		await super.doAuth(signal)
		localStorage.hs_signed_in = Date.now()
	}

	#signInAndConnect() {
		this.#status(false, true, this.connect.current?.error ?? null)
		const signal = AbortSignal.timeout(ATTEMPTS[Math.min(this.#failures, ATTEMPTS.length - 1)])
		this.doAuth(signal).then(
			() => this.#connect(),
			err => {
				const errStr = err instanceof Error ? err.message : String(err)
				if (errStr.includes("Authentication failed")) {
					delete localStorage.hs_signed_in
					this.#refused = true
					this.#status(false, false, errStr)
				} else {
					this.#again(errStr)
				}
			},
		)
	}

	#connect() {
		if (this.#stopped || this.#conn) {
			return
		}
		clearTimeout(this.#retry)
		this.#retry = undefined
		if (this.connect.current?.connected !== false || !this.connect.current.reconnecting) {
			this.#status(false, true, this.connect.current?.error ?? null)
		}
		const params = new URLSearchParams()
		if (this.#lastReceivedEvt && this.#resumeRunID) {
			params.set("run_id", this.#resumeRunID)
			params.set("last_received_event", this.#lastReceivedEvt.toString())
			if (this.#listenerID) {
				params.set("prev_listener_id", this.#listenerID.toString())
			}
		}
		const serverTS = this.getCachedServerTimestamp?.()
		if (serverTS) {
			params.set("last_server_ts", serverTS.toString())
		}
		if (this.compress) {
			params.set("compress", "1")
		}
		const conn = new WebSocket(`${this.addr}?${params}`)
		this.#conn = conn
		this.#lastMessage = Date.now()
		conn.binaryType = "arraybuffer"
		const mine = () => conn === this.#conn
		let opened = false
		const unpack = this.compress ? this.#unpacker(mine) : null
		conn.onmessage = ev => ev.data instanceof ArrayBuffer ? unpack?.(ev.data) : this.#read(ev.data)
		conn.onopen = () => {
			clearTimeout(this.#guard)
			opened = true
			this.connections++
			this.#failures = 0
			this.#ping = setInterval(() => this.#sendPing(PING_ANSWER), PING_INTERVAL)
			this.#status(true, false, null)
			for (const asked of this.#asked.values()) {
				this.#ask(asked)
			}
			setTimeout(() => {
				if (mine() && Date.now() - (+localStorage.hs_signed_in || 0) > RENEW_SIGN_IN) {
					this.doAuth().catch(err => console.warn("Failed to renew sign-in", err))
				}
			}, 20_000)
		}
		conn.onclose = ev => {
			if (mine()) {
				this.#lost(`${ev.code} ${ev.reason}`.trim(), opened)
			}
		}
		this.#guard = setTimeout(() => this.#lost("no answer", false), ATTEMPTS[Math.min(this.#failures, ATTEMPTS.length - 1)])
	}

	/** each message holds one or more lines of JSON, packed in one stream over the whole connection */
	#unpacker(mine: () => boolean) {
		const stream = new DecompressionStream("deflate-raw")
		const writer = stream.writable.getWriter()
		const reader = stream.readable.pipeThrough(new TextDecoderStream()).getReader()
		const read = async () => {
			let rest = ""
			while (mine()) {
				const { value, done } = await reader.read()
				if (done) {
					break
				}
				const lines = (rest + value).split("\n")
				rest = lines.pop()!
				for (const line of lines) {
					if (line && mine()) {
						this.#read(line)
					}
				}
			}
		}
		read().catch(err => {
			if (mine()) {
				console.error("Failed to unpack messages", err)
				this.#lost("unreadable")
			}
		})
		return (data: ArrayBuffer) => {
			// a connection that is let go leaves the stream unfinished: nothing to report
			writer.write(new Uint8Array(data)).catch(() => {})
		}
	}

	#read(json: string) {
		this.#lastMessage = Date.now()
		clearTimeout(this.#answer)
		this.#answer = undefined
		const parsed = JSON.parse(json) as RPCCommand
		if (parsed.request_id < 0) {
			this.#lastReceivedEvt = parsed.request_id
		} else if (parsed.command === "run_id") {
			if (this.#resumeRunID && this.#resumeRunID !== parsed.data.run_id) {
				// the server was started again, maybe after an update
				setTimeout(keepPage, 5000)
			}
			this.#resumeRunID = parsed.data.run_id
			this.#listenerID = parsed.data.listener_id
			window.vapidPublicKey = parsed.data.vapid_key
			checkUpdate(parsed.data.etag)
		} else if (parsed.command === "response" || parsed.command === "error") {
			this.#asked.delete(parsed.request_id)
		}
		this.onCommand(parsed)
	}

	send(data: RPCCommand) {
		this.#conn?.send(JSON.stringify(data))
	}

	#sendPing(answer: number) {
		if (!this.isConnected) {
			return
		}
		this.send({
			command: "ping",
			data: { last_received_id: this.#lastReceivedEvt },
			request_id: this.nextRequestID,
		})
		clearTimeout(this.#answer)
		this.#answer = setTimeout(() => this.#lost("no answer"), answer)
	}

	#ask(asked: { cmd: RPCCommand, sent: boolean }) {
		if (asked.sent || !this.isConnected) {
			return
		}
		asked.sent = true
		this.send(asked.cmd)
		this.#answer ??= setTimeout(() => this.#sendPing(slowLine() ? SLOW_ANSWER : ASKED_ANSWER), ASKED_ANSWER)
	}

	request<Req, Resp>(command: string, data: Req): CancellablePromise<Resp> {
		if (command === "set_typing" && !this.isConnected) {
			return new CancellablePromise(resolve => resolve(undefined as Resp), () => {})
		}
		const request_id = this.nextRequestID
		return new CancellablePromise<Resp>((resolve, reject) => {
			this.pendingRequests.set(request_id, { resolve: resolve as (value: unknown) => void, reject })
			const asked = { cmd: { command, request_id, data } as RPCCommand, sent: false }
			this.#asked.set(request_id, asked)
			this.#ask(asked)
		}, reason => {
			if (this.#asked.get(request_id)?.sent) {
				this.cancelRequest(request_id, reason)
			} else {
				this.#rejectAll(id => id === request_id)
			}
		})
	}

	#rejectAll(which: (id: number) => boolean) {
		for (const id of [...this.#asked.keys()]) {
			if (which(id)) {
				this.#asked.delete(id)
				const pending = this.pendingRequests.get(id)
				this.pendingRequests.delete(id)
				pending?.reject(new ConnectionLostError())
			}
		}
	}

	/** without waiting for a goodbye */
	#letGo() {
		const conn = this.#conn
		this.#conn = null
		clearTimeout(this.#guard)
		clearTimeout(this.#retry)
		clearTimeout(this.#answer)
		clearInterval(this.#ping)
		this.#retry = this.#answer = undefined
		if (conn) {
			conn.onmessage = conn.onopen = conn.onclose = null
			conn.close()
		}
		// what may be asked again waits for the next connection
		this.#rejectAll(id => {
			const asked = this.#asked.get(id)!
			if (asked.sent && !repeatable(asked.cmd.command)) {
				return true
			}
			asked.sent = false
			return false
		})
	}

	#lost(reason: string, opened = true) {
		console.warn("Connection lost:", reason)
		this.#letGo()
		this.#again(reason, opened)
	}

	#again(reason: string, opened = false) {
		if (this.#stopped) {
			return
		}
		this.#failures++
		this.#status(false, true, reason)
		if (document.visibilityState === "hidden" && isMobileDevice) {
			// when it is looked at again
			return
		}
		// quickly at first, then ever less often: a server that is off costs the phone little
		const wait = this.#failures === 1 ? 0 : Math.min(250 * 2 ** (this.#failures - 2), 60_000)
		clearTimeout(this.#retry)
		this.#retry = setTimeout(() => {
			this.#retry = undefined
			// a connection that never opened: a refused sign-in looks like any other failure from here
			if (opened) {
				this.#connect()
			} else {
				this.#signInAndConnect()
			}
		}, navigator.onLine ? wait : Math.max(wait, 15_000))
	}

	#status(connected: boolean, reconnecting: boolean, error: string | null) {
		this.connect.emit({ connected, reconnecting, error })
	}
}
