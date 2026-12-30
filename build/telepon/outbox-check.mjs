// Several pictures sent at once go out as single messages: WhatsApp's bridge refuses a gallery. Usage: node outbox-check.mjs <outbox.ts, bundled>
import assert from "node:assert/strict"
globalThis.localStorage ??= {}
const { default: Outbox, apart } = await import(process.argv[2])
const pic = (n) => ({ msgtype: "m.image", body: `${n}.jpg`, filename: `${n}.jpg`, url: `mxc://x/${n}` })
const gallery = { room_id: "!a:b", text: "ini fotonya", mentions: { user_ids: ["@r:b"], room: false }, relates_to: { "m.in_reply_to": { event_id: "$1" } },
	base_content: { msgtype: "dm.filament.gallery", body: "", items: [pic(1), pic(2), pic(3)], itemtypes: [] } }
const l = apart(gallery)
assert.deepEqual(l.map((p) => p.base_content.url), ["mxc://x/1", "mxc://x/2", "mxc://x/3"])
assert.deepEqual(l.map((p) => p.text), ["ini fotonya", "", ""])
assert.deepEqual(l.map((p) => !!p.relates_to), [true, false, false])
const alone = { room_id: "!a:b", text: "hai", base_content: pic(1) }
assert.deepEqual(apart(alone), [alone])
assert.equal(apart({ ...gallery, relates_to: { rel_type: "m.replace", event_id: "$1" } }).length, 1)

// and through the outbox: in their order, and one that is refused does not hold the others up
const went = [], refused = []
const client = { userID: "@me:b", store: { rooms: new Map([["!a:b", { roomID: "!a:b", pendingEvents: [], eventsByRowID: new Map(), eventsByID: new Map(), applyEvent() {}, notifyTimelineSubscribers() {}, removeFailedEvent() {} }]]) },
	handleOutgoingEvent: (evt) => evt.send_error && refused.push(evt.content),
	rpc: { connect: { current: { connected: true } }, sendMessage: async (p) => { if (p.base_content.url.endsWith("2")) throw new Error("no"); went.push(p.base_content.url); return { rowid: went.length, content: {} } } } }
await new Outbox(client).send(gallery)
await new Promise((r) => setTimeout(r, 200))
assert.deepEqual(went, ["mxc://x/1", "mxc://x/3"])
assert.equal(refused[0]?.url, "mxc://x/2")
console.log("ok  several pictures go one by one; a refused one stays to be sent again")
