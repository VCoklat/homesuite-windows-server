// WhatsApp calls. The page speaks and listens over WebRTC, with the browser's own echo cancellation; HomeSuite makes
// the call itself with the linked device (build/whatsapp/hscalls on the PC). Nothing is asked and nothing runs until a
// WhatsApp chat with one person is opened, or somebody calls.
import { NonNullCachedEventDispatcher } from "@/util/eventdispatcher.ts"
import { isMobileDevice } from "@/util/ismobile.ts"
import type Client from "./client.ts"
import type { RoomID } from "./types"

export type CallState = "calling" | "ringing" | "connecting" | "active" | "ended"

export interface CallInfo {
	roomID: RoomID
	incoming: boolean
	/** answered or begun on this device */
	taken: boolean
	/** the other person wanted to show a picture too: here there is only sound */
	video: boolean
	state: CallState
	reason?: string
	/** when the talking began (this device's clock) */
	since?: number
	muted: boolean
	/** the connection to HomeSuite is being made again */
	away: boolean
	/** the phone's loudspeaker instead of the earpiece; undefined where it cannot be chosen */
	speaker?: boolean
	/** the browser does not play the other person until something is pressed */
	silent?: boolean
}

interface Said {
	t: "state" | "answer" | "error"
	id?: string
	state?: CallState
	reason?: string
	/** the talking goes on for so long already (ms) */
	for?: number
	video?: boolean
	sdp?: string
}

/** the message about a call, as the bridge writes it */
interface CallNote {
	id: string
	at: number
}

const NOTE = "com.homesuite.call"
const KEPT = "hs_call"
/** nobody lets a phone ring for longer, and clocks differ a little */
const RINGS = 75_000
/** the server keeps a call for so long without its page */
const GIVE_UP = 20_000

/** a sound made here: there is nothing to download, and it can be ended at any moment */
class Tone {
	#audio?: AudioContext
	#timer?: ReturnType<typeof setInterval>

	#beep(at: number, length: number, hertz: number, volume: number) {
		const audio = this.#audio!
		const tone = audio.createOscillator()
		const gain = audio.createGain()
		tone.frequency.value = hertz
		gain.gain.setValueAtTime(0, at)
		gain.gain.linearRampToValueAtTime(volume, at + .02)
		gain.gain.setValueAtTime(volume, at + length - .04)
		gain.gain.linearRampToValueAtTime(0, at + length)
		tone.connect(gain).connect(audio.destination)
		tone.start(at)
		tone.stop(at + length)
	}

	play(kind: "ring" | "wait") {
		this.stop()
		try {
			this.#audio = new AudioContext()
		} catch {
			return
		}
		const round = () => {
			const now = this.#audio!.currentTime + .05
			if (kind === "wait") {
				// what a telephone says while it rings at the other end
				this.#beep(now, 1, 425, .06)
				return
			}
			for (let i = 0; i < 6; i++) {
				this.#beep(now + i * .18, .16, i % 2 ? 880 : 659, .2)
			}
			navigator.vibrate?.([400, 200, 400])
		}
		round()
		this.#timer = setInterval(round, kind === "wait" ? 5000 : 3000)
	}

	stop() {
		clearInterval(this.#timer)
		this.#audio?.close()
		this.#audio = undefined
		navigator.vibrate?.(0)
	}
}

export default class Calls {
	readonly current = new NonNullCachedEventDispatcher<CallInfo | null>(null)
	readonly #can = new Map<RoomID, { at: number, can: Promise<boolean> }>()
	readonly #seen = new Set<string>()
	readonly #tone = new Tone()
	#id = ""
	#ws?: WebSocket
	#pc?: RTCPeerConnection
	#mic?: MediaStream
	#audio?: HTMLAudioElement
	#lostAt = 0
	#again?: ReturnType<typeof setTimeout>
	#gone?: ReturnType<typeof setTimeout>

	constructor(private readonly client: Client) {}

	/** can this chat be called? Asked once in ten minutes at most */
	can(roomID: RoomID): Promise<boolean> {
		const known = this.#can.get(roomID)
		if (known && Date.now() - known.at < 600_000) {
			return known.can
		}
		const can = this.#ask(roomID)
		this.#can.set(roomID, { at: Date.now(), can })
		return can
	}

	async #ask(roomID: RoomID): Promise<boolean> {
		if (!window.isSecureContext || !window.RTCPeerConnection || !navigator.mediaDevices) {
			return false
		}
		try {
			const params = new URLSearchParams({ user: this.client.userID, room: roomID })
			const resp = await fetch(`_gomuks/hs-call/check?${params}`)
			return resp.ok && (await resp.json()).can === true
		} catch {
			this.#can.delete(roomID)
			return false
		}
	}

	get #sameCall() {
		return new URLSearchParams({ user: this.client.userID, id: this.#id })
	}

	#set(change: Partial<CallInfo>) {
		if (this.current.current) {
			this.current.emit({ ...this.current.current, ...change })
		}
	}

	async start(roomID: RoomID) {
		if (this.current.current && this.current.current.state !== "ended") {
			return
		}
		this.#clear()
		this.#allowSound()
		this.current.emit({
			roomID, incoming: false, taken: true, video: false, state: "calling", muted: false, away: false,
		})
		if (await this.#listen()) {
			this.#connect(new URLSearchParams({ user: this.client.userID, room: roomID }))
		}
	}

	/** new messages, or those that the list shows when the page opens: is one of them a call that rings now? */
	look(found: Iterable<{ roomID: RoomID, content: unknown }>) {
		for (const { roomID, content } of found) {
			const note = (content as Record<string, CallNote | undefined> | undefined)?.[NOTE]
			if (!note?.id || this.#seen.has(note.id) || Math.abs(Date.now() - note.at) > RINGS) {
				continue
			}
			this.#seen.add(note.id)
			// the messages come before resume() when the page opens
			this.resume()
			if (this.current.current && this.current.current.state !== "ended") {
				continue
			}
			this.#clear()
			this.#id = note.id
			// it shows and rings when the server says that it still does
			this.#connect(new URLSearchParams({ user: this.client.userID, id: note.id }), roomID)
		}
	}

	/** a page that was opened anew in the middle of a call */
	resume() {
		try {
			const kept = JSON.parse(sessionStorage[KEPT] ?? "null") as { id: string, roomID: RoomID, muted: boolean } | null
			if (kept && !this.current.current) {
				this.#id = kept.id
				this.#seen.add(kept.id)
				this.current.emit({
					roomID: kept.roomID, incoming: false, taken: true, video: false, state: "connecting",
					muted: kept.muted, away: true,
				})
				this.#listen().then(ok => ok && this.#connect(this.#sameCall))
			}
		} catch (err) {
			console.warn("The call cannot be taken up again", err)
		}
	}

	async accept() {
		const call = this.current.current
		if (!call?.incoming || call.taken) {
			return
		}
		this.#tone.stop()
		this.#allowSound()
		this.#set({ taken: true, state: "connecting" })
		if (await this.#listen()) {
			await this.#offer()
			this.#say({ t: "accept" })
		}
	}

	/** Some browsers (Brave on Android) play nothing that was not begun by a press. The call is taken by one, but the sound
	 * comes seconds later: so the player is started within the press, with nothing in it yet, and may go on from there. */
	#allowSound() {
		this.#audio ??= new Audio()
		this.#audio.autoplay = true
		this.#audio.srcObject = new MediaStream()
		this.#audio.play().catch(() => {})
	}

	/** plays the other person; pressed on the card where the browser would not */
	hear() {
		const audio = this.#audio
		if (!audio?.srcObject) {
			return
		}
		audio.muted = false
		audio.volume = 1
		audio.play().then(() => this.#set({ silent: false }), err => {
			// "AbortError": something newer is being played
			if (audio === this.#audio && err instanceof Error && err.name === "NotAllowedError") {
				console.warn("The browser does not play the sound", err)
				this.#set({ silent: true })
				this.#say({ t: "silent" })
			}
		})
	}

	decline() {
		this.#say({ t: "decline" })
		this.#end("declined")
	}

	hangUp() {
		this.#say({ t: "hangup" })
		this.#end("hangup")
	}

	mute(on: boolean) {
		for (const track of this.#mic?.getAudioTracks() ?? []) {
			track.enabled = !on
		}
		this.#say({ t: "mute", on })
		this.#set({ muted: on })
		this.#keep()
	}

	/** phones: the loudspeaker or the earpiece. Chrome shows them as microphones, and the sound follows */
	async loud(on: boolean) {
		const wanted = await this.#ways().then(ways => on ? ways.speaker : ways.ear)
		if (wanted && await this.#listen(wanted)) {
			this.#set({ speaker: on })
			await this.#pc?.getSenders()[0]?.replaceTrack(this.#mic!.getAudioTracks()[0])
		}
	}

	async #ways() {
		const devices = (await navigator.mediaDevices.enumerateDevices()).filter(device => device.kind === "audioinput")
		const called = (what: RegExp) => devices.find(device => what.test(device.label))?.deviceId
		return isMobileDevice ? { speaker: called(/speaker/i), ear: called(/earpiece/i) } : {}
	}

	/** the microphone. False: it may not be used, and the call is over */
	async #listen(device?: string): Promise<boolean> {
		try {
			const before = this.#mic
			this.#mic = await navigator.mediaDevices.getUserMedia({
				audio: {
					echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1,
					...device ? { deviceId: { exact: device } } : {},
				},
			})
			before?.getTracks().forEach(track => track.stop())
			const call = this.current.current
			if (!call || call.state === "ended") {
				this.#mic.getTracks().forEach(track => track.stop())
				return false
			}
			this.#mic.getAudioTracks()[0].enabled = !call.muted
			if (!device) {
				const ways = await this.#ways()
				if (ways.speaker && ways.ear) {
					this.#set({ speaker: this.#mic.getAudioTracks()[0].getSettings().deviceId === ways.speaker })
				}
			}
			return true
		} catch (err) {
			console.warn("No microphone", err)
			this.#say({ t: "hangup" })
			this.#end(err instanceof Error && err.name === "NotFoundError" ? "no-microphone" : "microphone")
			return false
		}
	}

	#say(msg: { t: string, on?: boolean, sdp?: string }) {
		if (this.#ws?.readyState === WebSocket.OPEN) {
			this.#ws.send(JSON.stringify(msg))
		}
	}

	#connect(params: URLSearchParams, ringsIn?: RoomID) {
		const ws = new WebSocket(`_gomuks/hs-call/ws?${params}`)
		this.#ws = ws
		const mine = () => ws === this.#ws
		let opened = false
		ws.onopen = () => {
			opened = true
			this.#lostAt = 0
			if (mine() && this.current.current?.taken) {
				if (this.#pc?.connectionState === "connected") {
					this.#set({ away: false })
					return
				}
				this.#offer().catch(err => console.error("Failed to connect the sound", err))
			}
		}
		ws.onmessage = evt => {
			if (mine()) {
				this.#heard(JSON.parse(evt.data) as Said, ringsIn)
			}
		}
		ws.onclose = () => {
			const call = this.current.current
			if (!mine() || !call || call.state === "ended") {
				return
			}
			this.#lostAt ||= Date.now()
			if (!this.#id || Date.now() - this.#lostAt > GIVE_UP) {
				this.#end(opened ? "lost" : "unavailable")
				return
			}
			this.#set({ away: true })
			this.#again = setTimeout(() => mine() && this.#connect(this.#sameCall), opened ? 100 : 1500)
		}
	}

	#heard(msg: Said, ringsIn?: RoomID) {
		if (msg.t === "answer" && msg.sdp) {
			this.#pc?.setRemoteDescription({ type: "answer", sdp: msg.sdp })
				.catch(err => console.error("Failed to take the answer", err))
		} else if (msg.t === "error") {
			console.warn("The call has no sound:", msg.reason)
		} else if (msg.t === "state" && msg.state) {
			this.#id = msg.id ?? this.#id
			if (msg.state === "ended") {
				this.#end(msg.reason ?? "")
				return
			}
			if (!this.current.current?.taken) {
				if (msg.state !== "ringing") {
					// somebody took it on another page
					this.#end("accepted_elsewhere")
				} else if (this.current.current) {
					this.#set({ away: false })
				} else if (ringsIn) {
					this.current.emit({
						roomID: ringsIn, incoming: true, taken: false, video: msg.video === true, state: "ringing",
						muted: false, away: false,
					})
					this.#tone.play("ring")
				}
				return
			}
			const before = this.current.current?.state
			if (msg.state === before) {
				return
			}
			this.#set({ state: msg.state, since: msg.state === "active" ? Date.now() - (msg.for ?? 0) : undefined })
			if (msg.state === "ringing") {
				this.#tone.play("wait")
			} else {
				this.#tone.stop()
			}
			this.#keep()
		}
	}

	#keep() {
		const call = this.current.current
		if (call?.taken && call.state !== "ended" && this.#id) {
			sessionStorage[KEPT] = JSON.stringify({ id: this.#id, roomID: call.roomID, muted: call.muted })
		}
	}

	/** the way for the sound; the server is found by the addresses in its answer */
	async #offer() {
		this.#pc?.close()
		const pc = new RTCPeerConnection({ bundlePolicy: "max-bundle" })
		this.#pc = pc
		const mine = () => pc === this.#pc && this.current.current?.state !== "ended"
		pc.addTrack(this.#mic!.getAudioTracks()[0], this.#mic!)
		pc.ontrack = evt => {
			this.#audio ??= new Audio()
			this.#audio.autoplay = true
			this.#audio.srcObject = new MediaStream([evt.track])
			this.hear()
		}
		let late: ReturnType<typeof setTimeout> | undefined
		pc.onconnectionstatechange = () => {
			clearTimeout(late)
			if (!mine()) {
				return
			}
			if (pc.connectionState === "connected") {
				this.#set({ away: false })
			} else if (pc.connectionState === "disconnected" || pc.connectionState === "failed") {
				// another network, or a moment without one
				this.#set({ away: true })
				late = setTimeout(() => {
					if (mine() && this.#ws?.readyState === WebSocket.OPEN) {
						this.#offer().catch(err => console.error("Failed to connect the sound again", err))
					}
				}, pc.connectionState === "failed" ? 0 : 2500)
			}
		}
		await pc.setLocalDescription(await pc.createOffer())
		if (mine()) {
			this.#say({ t: "offer", sdp: pc.localDescription!.sdp })
		}
	}

	#end(reason: string) {
		this.#tone.stop()
		const call = this.current.current
		this.#hush()
		if (!call || call.state === "ended") {
			return
		}
		this.#set({ state: "ended", reason, away: false })
		this.#gone = setTimeout(() => this.current.emit(null), call.taken ? 4000 : 0)
	}

	/** puts everything away that a call uses */
	#hush() {
		clearTimeout(this.#again)
		const ws = this.#ws
		this.#ws = undefined
		// what was said last still has to go out
		setTimeout(() => ws?.close(), 300)
		this.#pc?.close()
		this.#pc = undefined
		this.#mic?.getTracks().forEach(track => track.stop())
		this.#mic = undefined
		if (this.#audio) {
			this.#audio.srcObject = null
		}
		this.#id = ""
		this.#lostAt = 0
		delete sessionStorage[KEPT]
	}

	#clear() {
		clearTimeout(this.#gone)
		this.#hush()
		this.current.emit(null)
	}

	dismiss() {
		if (this.current.current?.state === "ended") {
			this.#clear()
		}
	}
}
