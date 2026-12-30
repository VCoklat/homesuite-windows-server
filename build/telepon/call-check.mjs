// A call that comes in is taken in Chrome, and the other person must be heard: with the browser's strictest rule about
// sound that begins by itself, as Brave on Android has it. The other person here is an echo (hscalls/echo.go).
// Usage: node call-check.mjs <the call server> <calls.ts, bundled to define window.Calls> [the word "old": only tell]
import { spawn } from "node:child_process"
import dgram from "node:dgram"
import fs from "node:fs"
import http from "node:http"
import { chromium } from "playwright"

const [, , program, bundle, old] = process.argv
const PORT = 9519, INNER = 9520, PAGE = 9521
const server = spawn(program, { stdio: "inherit", env: { ...process.env, HOMESUITE_CALLS: `127.0.0.1:${PORT}`, HOMESUITE_CALLS_SOUND: String(INNER), HOMESUITE_CALLS_ECHO: "saya" } })
// what the launcher does (calls.rs): packets to the page's port go on to the server
const ways = new Map(), out = dgram.createSocket("udp4")
out.on("message", (p, from) => {
	const key = `${from.address}:${from.port}`
	if (!ways.has(key)) {
		const way = dgram.createSocket("udp4")
		way.on("message", (b) => out.send(b, from.port, from.address))
		ways.set(key, way)
	}
	ways.get(key).send(p, INNER, "127.0.0.1")
})
out.bind(PORT, "127.0.0.1")
const js = fs.readFileSync(bundle)
http.createServer((req, res) => {
	if (req.url === "/calls.js") return res.setHeader("content-type", "text/javascript"), res.end(js)
	res.setHeader("content-type", "text/html")
	res.end(`<button id=yes>Jawab</button><script>
		const W = WebSocket; window.WebSocket = class extends W { constructor(u) { super(String(u).replace("_gomuks/", "ws://127.0.0.1:${PORT}/")) } }; window.WebSocket.OPEN = 1
		window.players = []; const A = Audio; window.Audio = function () { const a = new A(); players.push(a); return a }
		window.links = []; const P = RTCPeerConnection; window.RTCPeerConnection = class extends P { constructor(c) { super(c); links.push(this) } }
	</script><script type=module src=/calls.js></script><script type=module>
		window.calls = new Calls({ userID: "saya" })
		yes.onclick = () => calls.accept()
	</script>`)
}).listen(PAGE, "127.0.0.1")

let bad = 0
const ok = (is, what) => { console.log(is ? "ok " : "NOT", what); bad += is ? 0 : 1 }
const wait = (ms) => new Promise((r) => setTimeout(r, ms))
await wait(1500)
const browser = await chromium.launch({ channel: process.env.CHANNEL || undefined, args: ["--autoplay-policy=user-gesture-required", "--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"], ignoreDefaultArgs: ["--mute-audio"] })
const page = await browser.newPage()
await page.context().grantPermissions(["microphone"], { origin: `http://127.0.0.1:${PAGE}` })
page.on("console", (m) => console.log("   page:", m.text().slice(0, 200)))
await page.goto(`http://127.0.0.1:${PAGE}/`)
await page.waitForFunction(() => window.calls)
const note = await (await fetch(`http://127.0.0.1:${PORT}/hs-call/ring-me`)).json()
await page.evaluate((note) => calls.look([{ roomID: "!a:b", content: { "com.homesuite.call": note } }]), note)
await page.waitForFunction(() => calls.current.current?.state === "ringing", null, { timeout: 10000 })
// longer than a press counts for what comes after it
await page.click("#yes")
await page.waitForFunction(() => calls.current.current?.state === "active", null, { timeout: 15000 })
await wait(6000)
const told = await page.evaluate(async () => {
	const a = players.at(-1), at = a?.currentTime
	await new Promise((r) => setTimeout(r, 1500))
	let heard = {}
	for (const s of (await links.at(-1).getStats()).values()) if (s.type === "inbound-rtp") heard = { packets: s.packetsReceived, energy: s.totalAudioEnergy }
	return { paused: a?.paused, moved: a ? a.currentTime - at : 0, heard, silent: calls.current.current?.silent }
})
console.log(told)
const plays = !told.paused && told.moved > 1
if (old) console.log("the old page", plays ? "is heard here too" : "is not heard")
else {
	ok(told.heard.packets > 10 && told.heard.energy > 0, "the other person's sound comes")
	ok(plays && !told.silent, "and is played")
	// where the browser holds it back all the same, the card offers a button, and that one plays
	const again = await page.evaluate(async () => {
		const a = players.at(-1), play = a.play
		a.pause()
		a.play = () => Promise.reject(new DOMException("no", "NotAllowedError"))
		calls.hear()
		await new Promise((r) => setTimeout(r, 200))
		const held = calls.current.current.silent
		a.play = play
		calls.hear()
		await new Promise((r) => setTimeout(r, 500))
		return held === true && calls.current.current.silent === false && !a.paused
	})
	ok(again, "held back, it says so, and a press plays it")
}
if (!old) {
	await page.evaluate(() => calls.hangUp())
	await wait(5000)
	// a group, with pictures: everybody there gives ours back
	if (await page.evaluate(() => calls.canShow)) {
		const state = () => page.evaluate(() => { const c = calls.current.current; return c && { state: c.state, group: c.group, camera: !!c.camera, people: c.people, hint: c.hint } })
		const frames = (slot) => page.evaluate(async (slot) => {
			const v = document.createElement("video")
			v.muted = true
			v.srcObject = new MediaStream([calls.pictures[slot - 1]])
			v.play().catch(() => {})
			await new Promise((r) => setTimeout(r, 2500))
			const canvas = new OffscreenCanvas(32, 32), c = canvas.getContext("2d")
			if (v.videoWidth) c.drawImage(v, 0, 0, 32, 32)
			const colors = new Set(new Uint32Array(c.getImageData(0, 0, 32, 32).data.buffer)).size
			return { size: `${v.videoWidth}x${v.videoHeight}`, frames: v.getVideoPlaybackQuality().totalVideoFrames, colors }
		}, slot)
		await page.evaluate(() => calls.start("!grup1:x", true, ["budi", "cici"]))
		await page.waitForFunction(() => calls.current.current?.people?.filter((p) => p.slot).length === 3, null, { timeout: 20000 }).catch(() => {})
		console.log(JSON.stringify(await state()))
		const seen = (await state()).people.filter((p) => p.slot)
		ok((await state()).group && seen.some((p) => p.id === "budi") && seen.some((p) => p.id === "cici"), "a group call with the pictures of those in it")
		for (const p of seen) {
			const f = await frames(p.slot)
			ok(f.frames > 10 && f.colors > 3, `${p.name}'s picture moves: ${JSON.stringify(f)}`)
		}
		await page.evaluate(() => calls.show(false))
		await wait(1500)
		ok(!(await state()).camera && !(await state()).people.some((p) => p.slot), "the camera off: the pictures go")
		await page.evaluate(() => calls.show(true))
		await page.waitForFunction(() => calls.current.current?.people?.some((p) => p.slot), null, { timeout: 10000 }).catch(() => {})
		const back = (await state()).people.find((p) => p.slot)
		ok(back && (await frames(back.slot)).frames > 10, "and on again")
		// another network: the call goes on, with its pictures
		await page.evaluate(() => links.at(-1).close())
		await page.evaluate(() => calls.loud(true).catch(() => {}))
		await page.evaluate(() => calls.hangUp())
		await wait(5000)
		// one with a single person, who asks for a picture; then somebody joins
		const video = await (await fetch(`http://127.0.0.1:${PORT}/hs-call/ring-me?video`)).json()
		await page.evaluate((note) => calls.look([{ roomID: "!a:b", content: { "com.homesuite.call": note } }]), video)
		await page.waitForFunction(() => calls.current.current?.state === "ringing" && calls.current.current.video, null, { timeout: 10000 })
		await page.evaluate(() => calls.accept(true))
		await page.waitForFunction(() => calls.current.current?.people?.some((p) => p.slot), null, { timeout: 15000 }).catch(() => {})
		const one = (await state()).people?.find((p) => p.slot)
		ok(one && !(await state()).group && (await frames(one.slot)).frames > 10, "a video call that came in, taken with a picture")
		// and heard, while the pictures go on: not only at the beginning
		await wait(3000)
		const sound = () => page.evaluate(async () => {
			const a = players.at(-1), at = a.currentTime
			const heard = async () => { for (const s of (await links.at(-1).getStats()).values()) if (s.type === "inbound-rtp" && s.kind === "audio") return { packets: s.packetsReceived, energy: s.totalAudioEnergy } }
			const before = await heard()
			await new Promise((r) => setTimeout(r, 3000))
			const after = await heard()
			return { paused: a.paused, moved: a.currentTime - at, packets: after.packets - before.packets, energy: after.energy - before.energy }
		})
		const good = (s) => !s.paused && s.moved > 2 && s.packets > 5 && s.energy > 0
		let s = await sound()
		ok(good(s), `the other person is heard in a video call: ${JSON.stringify(s)}`)
		await page.evaluate(() => calls.show(false))
		await page.evaluate(() => calls.show(true))
		await page.evaluate(() => players.at(-1).pause())
		await wait(1500)
		s = await sound()
		ok(good(s), `and after the camera went off and on, and something held the sound: ${JSON.stringify(s)}`)
		// a phone whose browser names no loudspeaker: the page makes it louder itself, and goes back
		const strong = () => page.evaluate(async () => {
			let most = 0
			for (let i = 0; i < 40; i++) {
				most = Math.max(most, calls.strength)
				await new Promise((r) => setTimeout(r, 50))
			}
			return { strength: most, muted: players.at(-1).muted, speaker: calls.current.current.speaker }
		})
		await page.evaluate(() => calls.loud(true))
		await wait(1000)
		let loud = await strong()
		ok(loud.strength > .01 && loud.muted && loud.speaker, `the loudspeaker button makes it louder: ${JSON.stringify(loud)}`)
		await page.evaluate(() => calls.loud(false))
		await wait(1000)
		loud = await strong()
		s = await sound()
		ok(good(s) && !loud.muted && loud.strength === 0 && loud.speaker === false, `and it can be turned off again: ${JSON.stringify(loud)}`)
		// an app of VH Wrappli has the phone's own
		const asked = await page.evaluate(async () => {
			const l = []
			window.wrappliSpeaker = { postMessage: (what) => l.push(what) }
			await calls.loud(true)
			await calls.loud(false)
			return l.join(" ")
		})
		ok(asked === "on off", "in an app of VH Wrappli the phone's own loudspeaker is asked for")
		await page.evaluate(() => delete window.wrappliSpeaker)
		await page.evaluate(() => calls.invite({ id: "budi", name: "Budi" }))
		await page.waitForFunction(() => calls.current.current?.group, null, { timeout: 5000 }).catch(() => {})
		ok((await state()).group && (await state()).people.some((p) => p.id === "budi"), "somebody was asked to join, and did")
	} else ok(false, "this browser has no H.264")
}
await browser.close()
server.kill()
process.exit(bad ? 1 : 0)
