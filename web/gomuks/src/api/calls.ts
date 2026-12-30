// WhatsApp calls. The page speaks and listens over WebRTC, with the browser's own echo cancellation; HomeSuite makes
// the call itself with the linked device (build/whatsapp/hscalls on the PC). Nothing is asked and nothing runs until a
// WhatsApp chat is opened, or somebody calls. Pictures are H.264 all the way, as WhatsApp has them.
import { NonNullCachedEventDispatcher } from "@/util/eventdispatcher.ts"
import { isMobileDevice } from "@/util/ismobile.ts"
import type Client from "./client.ts"
import type { RoomID } from "./types"

export type CallState = "calling" | "ringing" | "connecting" | "active" | "ended"

/** somebody in a call, or who could be */
export interface CallPerson {
	id: string
	name: string
	number?: string
	/** takes part now; otherwise the phone rings, or was not taken */
	here?: boolean
	muted?: boolean
	/** the place of the picture, from 1 */
	slot?: number
	/** so many quarters clockwise and the picture stands upright */
	turn?: number
}

/** the choice of people, before a call to a group or in the middle of one */
export interface CallChoice {
	roomID: RoomID
	/** undefined: to ask one more person to join */
	start?: { video: boolean }
}

export interface CallInfo {
	roomID: RoomID
	incoming: boolean
	/** answered or begun on this device */
	taken: boolean
	/** it began as a video call */
	video: boolean
	group?: boolean
	people?: CallPerson[]
	/** what this device's camera shows, while it is on */
	camera?: MediaStreamTrack
	/** something to say that is no end of the call */
	hint?: string
	state: CallState
	reason?: string
	/** when the talking began (this device's clock) */
	since?: number
	muted: boolean
	/** the connection to HomeSuite is being made again */
	away: boolean
	/** the phone's loudspeaker (or simply louder, where a browser does not let it be chosen); undefined on a computer */
	speaker?: boolean
	/** the browser does not play the other person until something is pressed */
	silent?: boolean
}

interface Said {
	t: "state" | "answer" | "error" | "invited"
	id?: string
	state?: CallState
	reason?: string
	/** the talking goes on for so long already (ms) */
	for?: number
	video?: boolean
	sdp?: string
	group?: boolean
	people?: CallPerson[]
	who?: string
}

export interface CallAnswer {
	can: boolean
	group?: boolean
}

/** the message about a call, as the bridge writes it */
interface CallNote {
	id: string
	at: number
}

declare global {
	interface Window {
		/** in an app made by VH Wrappli: the phone's own loudspeaker ("on", "off", "end") */
		wrappliSpeaker?: { postMessage(what: string): void }
	}
}

const NOTE = "com.homesuite.call"
const KEPT = "hs_call"
/** nobody lets a phone ring for longer, and clocks differ a little */
const RINGS = 75_000
/** the server keeps a call for so long without its page */
const GIVE_UP = 20_000
/** so many pictures at once; the server has as many */
const PLACES = 4
/** enough for a phone's screen, and for a network at home */
const CAMERA_BITS = 700_000
const CAMERA = { width: { ideal: 640 }, height: { ideal: 480 }, frameRate: { ideal: 20, max: 24 } }

/** the browser's way to pack H.264 as WhatsApp does; none: no pictures here */
const h264 = () => (window.RTCRtpReceiver?.getCapabilities?.("video")?.codecs ?? []).filter(codec =>
	/h264/i.test(codec.mimeType) && /packetization-mode=1/.test(codec.sdpFmtpLine ?? "")
	&& /profile-level-id=42/i.test(codec.sdpFmtpLine ?? ""))
	// what the PC sends stands first
	.sort((a, b) => Number(/42e01f/i.test(b.sdpFmtpLine ?? "")) - Number(/42e01f/i.test(a.sdpFmtpLine ?? "")))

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
	readonly choice = new NonNullCachedEventDispatcher<CallChoice | null>(null)
	/** what the places show, in their order */
	readonly pictures: MediaStreamTrack[] = []
	readonly canShow = h264().length > 0
	readonly #can = new Map<RoomID, { at: number, can: Promise<CallAnswer> }>()
	#facing: "user" | "environment" = "user"
	#hint?: ReturnType<typeof setTimeout>
	readonly #seen = new Set<string>()
	readonly #tone = new Tone()
	#id = ""
	#ws?: WebSocket
	#pc?: RTCPeerConnection
	#mic?: MediaStream
	#audio?: HTMLAudioElement
	/** the person said where the sound is to come from */
	#chose = false
	/** made within a press, or it stays silent */
	#louder?: AudioContext
	#strong?: { nodes: AudioNode[], look: AnalyserNode }
	#lostAt = 0
	#again?: ReturnType<typeof setTimeout>
	#gone?: ReturnType<typeof setTimeout>

	constructor(private readonly client: Client) {}

	/** can this chat be called? Asked once in ten minutes at most */
	can(roomID: RoomID): Promise<CallAnswer> {
		const known = this.#can.get(roomID)
		if (known && Date.now() - known.at < 600_000) {
			return known.can
		}
		const can = this.#ask(roomID)
		this.#can.set(roomID, { at: Date.now(), can })
		return can
	}

	async #ask(roomID: RoomID): Promise<CallAnswer> {
		if (!window.isSecureContext || !window.RTCPeerConnection || !navigator.mediaDevices) {
			return { can: false }
		}
		try {
			const params = new URLSearchParams({ user: this.client.userID, room: roomID })
			const resp = await fetch(`_gomuks/hs-call/check?${params}`)
			return resp.ok ? await resp.json() as CallAnswer : { can: false }
		} catch {
			this.#can.delete(roomID)
			return { can: false }
		}
	}

	/** who can be called in this group, or asked to join */
	async people(roomID: RoomID, all: boolean): Promise<CallPerson[]> {
		const params = new URLSearchParams({ user: this.client.userID, room: roomID, ...all ? { all: "1" } : {} })
		const resp = await fetch(`_gomuks/hs-call/people?${params}`)
		if (!resp.ok) {
			throw new Error(resp.statusText)
		}
		return await resp.json()
	}

	get #sameCall() {
		return new URLSearchParams({ user: this.client.userID, id: this.#id })
	}

	#set(change: Partial<CallInfo>) {
		if (this.current.current) {
			this.current.emit({ ...this.current.current, ...change })
		}
	}

	#tellHint(hint: string) {
		clearTimeout(this.#hint)
		this.#set({ hint })
		this.#hint = setTimeout(() => this.#set({ hint: undefined }), 6000)
	}

	/** who: people of a group */
	async start(roomID: RoomID, video = false, who: string[] = []) {
		if (this.current.current && this.current.current.state !== "ended") {
			return
		}
		this.#clear()
		this.#allowSound()
		this.current.emit({
			roomID, incoming: false, taken: true, video, state: "calling", muted: false, away: false,
		})
		if (await this.#listen()) {
			const camera = video && await this.#look()
			this.#connect(new URLSearchParams({
				user: this.client.userID, room: roomID,
				...camera ? { video: "1" } : {}, ...who.length ? { who: who.join(",") } : {},
			}))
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

	async accept(video = false) {
		const call = this.current.current
		if (!call?.incoming || call.taken) {
			return
		}
		this.#tone.stop()
		this.#allowSound()
		this.#set({ taken: true, state: "connecting" })
		if (await this.#listen()) {
			const camera = video && await this.#look()
			await this.#offer()
			this.#say({ t: "accept", on: !!camera })
		}
	}

	/** Some browsers (Brave on Android) play nothing that was not begun by a press. The call is taken by one, but the sound
	 * comes seconds later: so the player is started within the press, with nothing in it yet, and may go on from there. */
	#allowSound() {
		this.#audio ??= new Audio()
		this.#audio.autoplay = true
		this.#audio.srcObject = new MediaStream()
		this.#audio.play().catch(() => {})
		try {
			this.#louder ??= new AudioContext()
			// begun within the press, which some browsers want, and still again until it is needed: it would cost battery
			const louder = this.#louder
			louder.resume().then(() => this.#strong ? undefined : louder.suspend()).catch(() => {})
		} catch {
			// an old browser: as loud as it is
		}
	}

	/** Three times as loud, by the page itself. For phones whose browser names no loudspeaker, where the sound comes out of
	 * the earpiece or stays faint. The player goes on muted: Chrome gives a page nothing of a call that is not played */
	#boost(on: boolean) {
		const audio = this.#audio, louder = this.#louder
		this.#strong?.nodes.forEach(node => node.disconnect())
		this.#strong = undefined
		const stream = audio?.srcObject as MediaStream | null | undefined
		if (on && audio && louder && stream?.getAudioTracks().length) {
			louder.resume().catch(() => {})
			const from = louder.createMediaStreamSource(stream), gain = louder.createGain()
			const limit = louder.createDynamicsCompressor(), look = louder.createAnalyser()
			gain.gain.value = 3
			from.connect(gain).connect(limit).connect(look).connect(louder.destination)
			this.#strong = { nodes: [from, gain, limit, look], look }
		} else if (louder?.state === "running") {
			// not closed: a browser gives a page only a few of them, and the next call uses it again
			louder.suspend().catch(() => {})
		}
		// only once it really runs: better faint than nothing
		const quiet = () => {
			if (audio) {
				audio.muted = !!this.#strong && louder?.state === "running"
			}
		}
		quiet()
		setTimeout(quiet, 500)
	}

	/** how loud the stronger way is just now, 0 to 1; for the report and the tests */
	get strength(): number {
		if (!this.#strong) {
			return 0
		}
		const wave = new Float32Array(this.#strong.look.fftSize)
		this.#strong.look.getFloatTimeDomainData(wave)
		return wave.reduce((most, x) => Math.max(most, Math.abs(x)), 0)
	}

	/** plays the other person; pressed on the card where the browser would not */
	hear() {
		const audio = this.#audio
		if (!audio?.srcObject) {
			return
		}
		audio.muted = !!this.#strong && this.#louder?.state === "running"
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

	/** the camera on or off, in the middle of a call too */
	async show(on: boolean) {
		if (on && !await this.#look()) {
			return
		} else if (!on) {
			this.#blind()
		}
		this.#say({ t: "camera", on })
	}

	/** phones: the camera on the other side */
	async flip() {
		this.#facing = this.#facing === "user" ? "environment" : "user"
		await this.#look()
	}

	/** opens the camera. False: it may not be used, and the call goes on without */
	async #look(): Promise<boolean> {
		if (!this.canShow) {
			this.#tellHint("Browser ini tidak bisa mengirim video")
			return false
		}
		// most phones open one camera at a time
		this.current.current?.camera?.stop()
		try {
			const stream = await navigator.mediaDevices.getUserMedia({ video: { ...CAMERA, facingMode: this.#facing } })
			const track = stream.getVideoTracks()[0]
			const call = this.current.current
			if (!call || call.state === "ended") {
				track.stop()
				return false
			}
			track.contentHint = "motion"
			this.#set({ camera: track })
			await this.#eye()?.replaceTrack(track)
			await this.#aloud()
			// opening a camera may stop what plays (Safari), or lead it elsewhere
			if (call.state === "active") {
				this.hear()
			}
			return true
		} catch (err) {
			console.warn("No camera", err)
			this.#blind()
			this.#tellHint("Kamera belum diizinkan atau sedang dipakai")
			return false
		}
	}

	#blind() {
		this.current.current?.camera?.stop()
		this.#set({ camera: undefined })
		this.#eye()?.replaceTrack(null).catch(() => {})
	}

	#eye() {
		return this.#pc?.getTransceivers().find(way => way.receiver.track.kind === "video")?.sender
	}

	get mirrored() {
		return this.#facing === "user"
	}

	invite(person: CallPerson) {
		this.#say({ t: "invite", who: person.id })
		this.#tellHint(`Mengundang ${person.name}…`)
	}

	/** phones: the loudspeaker or the earpiece. Chrome shows them as microphones, and the sound follows */
	async loud(on: boolean, chosen = true) {
		this.#chose ||= chosen
		if (chosen && on) {
			this.#louder?.resume().catch(() => {})
		}
		let found = false
		if (window.wrappliSpeaker) {
			window.wrappliSpeaker.postMessage(on ? "on" : "off")
			found = true
		} else {
			const wanted = await this.#ways().then(ways => on ? ways.speaker : ways.ear)
			if (wanted && await this.#listen(wanted)) {
				await this.#pc?.getSenders()[0]?.replaceTrack(this.#mic!.getAudioTracks()[0])
				found = true
			}
		}
		if (chosen) {
			this.#boost(on)
		}
		if (found || chosen) {
			this.#set({ speaker: on })
			this.hear()
		}
		if (chosen) {
			this.#report(1500)
		}
	}

	/** With a picture the phone is held in front of the face, where the earpiece is not heard: the loudspeaker, as WhatsApp
	 * itself does, unless something is worn or the person chose. A phone's browser takes the earpiece by itself */
	async #aloud() {
		if (!isMobileDevice || this.current.current?.speaker !== false || this.#chose) {
			return
		}
		const devices = await navigator.mediaDevices.enumerateDevices()
		if (!devices.some(device => /headset|headphone|bluetooth|airpods|usb/i.test(device.label))) {
			await this.loud(true, false)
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
			if (!device && isMobileDevice && call.speaker === undefined) {
				this.#set({ speaker: false })
			}
			if (!device) {
				const ways = await this.#ways()
				if (ways.speaker && ways.ear) {
					this.#set({ speaker: this.#mic.getAudioTracks()[0].getSettings().deviceId === ways.speaker })
				}
			}
			return true
		} catch (err) {
			console.warn("No microphone", err)
			if (device) {
				// another one was wanted: the call goes on with the one it has
				return false
			}
			this.#say({ t: "hangup" })
			this.#end(err instanceof Error && err.name === "NotFoundError" ? "no-microphone" : "microphone")
			return false
		}
	}

	#looked?: RTCPeerConnection

	#say(msg: { t: string, on?: boolean, sdp?: string, who?: string }) {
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
		} else if (msg.t === "invited") {
			if (msg.reason) {
				this.#tellHint("Tidak bisa diundang. Coba lagi, atau undang dari HP.")
			}
		} else if (msg.t === "error" && msg.reason === "camera") {
			this.#blind()
			this.#tellHint("Video belum bisa dinyalakan di panggilan ini")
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
						muted: false, away: false, group: msg.group, people: msg.people,
					})
					this.#tone.play("ring")
				}
				return
			}
			this.#set({ group: msg.group, people: msg.people })
			if (msg.people?.some(person => person.slot)) {
				this.#lookAtPictures()
			}
			const before = this.current.current?.state
			if (msg.state === before) {
				return
			}
			if (msg.state === "active") {
				this.#lookAtPictures()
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

	/** tells the PC's log whether the browser plays and draws what it is sent: twice per connection */
	#lookAtPictures() {
		const pc = this.#pc
		if (!pc || this.#looked === pc) {
			return
		}
		this.#looked = pc
		this.#report(4000)
		this.#report(12000)
	}

	#report(wait: number) {
		const pc = this.#pc
		const look = async () => {
			if (!pc || pc !== this.#pc || this.current.current?.state === "ended") {
				return
			}
			let drawn = 0
			const told: string[] = []
			for (const stat of (await pc.getStats()).values()) {
				if (stat.type === "inbound-rtp" && stat.kind === "audio") {
					const audio = this.#audio, call = this.current.current
					const late = 1000 * (stat.jitterBufferDelay ?? 0) / Math.max(1, stat.jitterBufferEmittedCount ?? 0)
					told.unshift([
						`sound: ${stat.packetsReceived ?? 0} packets, ${stat.packetsLost ?? 0} lost`,
						`energy ${(stat.totalAudioEnergy ?? 0).toFixed(3)}, level now ${(stat.audioLevel ?? 0).toFixed(3)}`,
						`${late.toFixed(0)} ms behind`,
						`${!audio || audio.paused ? "NOT playing" : "playing"} ${audio?.currentTime.toFixed(1) ?? 0} s${audio?.muted ? ", muted" : ""}`,
						this.#strong ? `stronger (${this.#louder?.state}, ${this.strength.toFixed(3)})` : "as it is",
						call?.speaker === undefined ? "a computer" : call.speaker ? "loudspeaker" : "not loudspeaker",
						window.wrappliSpeaker ? "Wrappli" : `ways ${Object.values(await this.#ways()).filter(way => way).length}`,
					].join(", "))
				}
				if (stat.type === "inbound-rtp" && stat.kind === "video" && stat.packetsReceived) {
					drawn += stat.framesDecoded ?? 0
					told.push(`${stat.packetsReceived} packets, ${stat.framesDecoded ?? 0} drawn, ${stat.frameWidth ?? 0}x${stat.frameHeight ?? 0}, ${stat.pliCount ?? 0} asked, ${stat.decoderImplementation ?? "?"}`)
				}
			}
			this.#say({ t: "seen", on: drawn > 0, who: told.join("; ") || "nothing came" })
		}
		setTimeout(() => look().catch(console.error), wait)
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
		this.pictures.length = 0
		if (this.canShow) {
			// the places are there from the beginning: a camera that goes on needs no new agreement
			const codecs = h264()
			for (let i = 0; i < PLACES; i++) {
				const way = pc.addTransceiver("video", i === 0
					? { direction: "sendrecv", sendEncodings: [{ maxBitrate: CAMERA_BITS }] }
					: { direction: "recvonly" })
				way.setCodecPreferences(codecs)
				this.pictures.push(way.receiver.track)
			}
			await this.#eye()?.replaceTrack(this.current.current?.camera ?? null)
		}
		pc.ontrack = evt => {
			if (evt.track.kind !== "audio") {
				return
			}
			this.#audio ??= new Audio()
			this.#audio.autoplay = true
			this.#audio.srcObject = new MediaStream([evt.track])
			if (this.#strong) {
				this.#boost(true)
			}
			// something else took the sound for a moment (a camera, another app): it goes on
			this.#audio.onpause = () => setTimeout(() => mine() && this.#audio?.paused && this.hear(), 300)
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
		this.#set({ state: "ended", reason, away: false, camera: undefined, people: undefined, hint: undefined })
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
		this.current.current?.camera?.stop()
		this.#facing = "user"
		this.choice.emit(null)
		if (this.#audio) {
			this.#boost(false)
			window.wrappliSpeaker?.postMessage("end")
			this.#audio.onpause = null
			this.#audio.srcObject = null
		}
		this.#id = ""
		this.#chose = false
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
