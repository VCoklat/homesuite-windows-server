#!/usr/bin/env python3
"""HomeSuite's changes to gomuks' web page, applied at build time (like patch_yarr.py).

WhatsApp-like chat list: filters (All, Unread, Groups, Starred, Archived) above the list, and in a
chat's menu Pin (m.favourite, kept on top), Star (u.starred) and Archive (u.archived, the tag the
HomeSuite Cinny used, so old archives carry over), next to gomuks' own Mute and Mark unread.
Email (the launcher's src/email makes one chat per sender, tagged u.homesuite.email) has a filter of its
own with the number of unread chats, so mails do not push the other chats down. Its messages link to
https://homesuite.invalid/..., which becomes this page's own address: a message cannot know by which name
HomeSuite was opened. A mail as it was sent opens in a window over the page.
The layout (web/gomuks/homesuite.css) is made for phones and laptops: the list over its full width with one
row of filters (each bridge's chats too), your messages on the right without a picture, no technical lines
between them, large enough buttons. The words people see most are Indonesian.
Less data: what the server sends is compressed unless turned off in the settings (gomuks has it off
unless turned on), and the notification sound (150 KB) is fetched when it is first needed.
Each change names the exact text it replaces, so a gomuks version that changed it fails loudly.
Usage: patch_gomuks.py <gomuks source folder>            (the page)
       patch_gomuks.py --server <gomuks source folder>   (the program that serves it)
"""
import os, shutil, sys

HERE = os.path.dirname(os.path.abspath(__file__))

MAIL_SVG = '<svg xmlns="http://www.w3.org/2000/svg" height="24px" viewBox="0 -960 960 960" width="24px" fill="#5f6368"><path d="M160-160q-33 0-56.5-23.5T80-240v-480q0-33 23.5-56.5T160-800h640q33 0 56.5 23.5T880-720v480q0 33-23.5 56.5T800-160H160Zm320-280L160-640v400h640v-400L480-440Zm0-80 320-200H160l320 200ZM160-640v-80 480-400Z"/></svg>\n'
ASISTEN_SVG = '<svg xmlns="http://www.w3.org/2000/svg" height="24px" viewBox="0 0 24 24" width="24px" fill="#5f6368"><path d="M10 3c1 5.2 3.1 7.3 8.3 8.3C13.1 12.3 11 14.4 10 19.600 9 14.4 6.900 12.3 1.700 11.3 6.900 10.3 9 8.200 10 3zm8.500 10.700c.5 2.3 1.4 3.3 3.800 3.800-2.4.5-3.3 1.4-3.800 3.800-.5-2.4-1.4-3.3-3.800-3.800 2.4-.5 3.3-1.500 3.800-3.800z"/></svg>\n'
NOTES_SVG = '<svg xmlns="http://www.w3.org/2000/svg" height="24px" viewBox="0 -960 960 960" width="24px" fill="#5f6368"><path d="m438-240 226-226-58-58-169 169-84-84-57 57 142 142ZM200-80q-33 0-56.5-23.5T120-160v-560q0-33 23.5-56.5T200-800h40v-80h80v80h320v-80h80v80h40q33 0 56.5 23.5T840-720v560q0 33-23.5 56.5T760-80H200Zm0-80h560v-400H200v400Zm0-480h560v-80H200v80Zm0 0v-80 80Z"/></svg>\n'
STAR_SVG = '<svg xmlns="http://www.w3.org/2000/svg" height="24px" viewBox="0 -960 960 960" width="24px" fill="#5f6368"><path d="m354-287 126-76 126 77-33-144 111-96-146-13-58-136-58 135-146 13 111 97-33 143ZM233-120l65-281L80-590l288-25 112-265 112 265 288 25-218 189 65 281-247-149-247 149Z"/></svg>\n'
ARCHIVE_SVG = '<svg xmlns="http://www.w3.org/2000/svg" height="24px" viewBox="0 -960 960 960" width="24px" fill="#5f6368"><path d="m480-240 160-160-56-56-64 64v-168h-80v168l-64-64-56 56 160 160ZM200-640v440h560v-440H200Zm0 520q-33 0-56.5-23.5T120-200v-499q0-14 4.5-27t13.5-24l50-61q11-14 27.5-21.5T250-840h460q18 0 34.5 7.5T772-811l50 61q9 11 13.5 24t4.5 27v499q0 33-23.5 56.5T760-120H200Zm16-600h528l-34-40H250l-34 40Zm264 300Z"/></svg>\n'



def preference(says, contexts, old, new):
    """another default for one of the page's settings (whoever set it already keeps their choice)"""
    def text(value):
        return f"\t\tdescription: \"{says}\",\n\t\tallowedContexts: {contexts},\n\t\tdefaultValue: {value},"
    return text(old), text(new)


FIXES = {
    "web/src/api/statestore/main.ts": [
        # Chrome on Android has no notifications of a page itself, only of a worker, and an error here would keep
        # the rest of what the server sent from being shown
        ("\t\tif (window.gomuksDesktop?.getDisableNotifications()) {\n",
         "\t\tif (window.gomuksDesktop?.getDisableNotifications() || isMobileDevice) {\n"),
        ("import { focused } from \"@/util/focus.ts\"\n",
         "import { focused } from \"@/util/focus.ts\"\nimport { isMobileDevice } from \"@/util/ismobile.ts\"\n"),
        ("\tUnreadsSpace,\n} from \"./space.ts\"",
         "\tUnreadsSpace,\n\tGroupsSpace,\n\tEmailSpace,\n\tStarredSpace,\n\tArchivedSpace,\n} from \"./space.ts\""),
        ("\tfavorite_order?: number\n\tlow_priority?: boolean\n}",
         "\tfavorite_order?: number\n\tlow_priority?: boolean\n\tstarred?: boolean\n\tarchived?: boolean\n\temail?: boolean\n}"),
        ("\t\t\tfavorite_order: favoriteTag ? (+favoriteTag.order || 0) : undefined,\n\t\t\tlow_priority: lowPriority,\n",
         "\t\t\tfavorite_order: favoriteTag ? (+favoriteTag.order || 0) : undefined,\n\t\t\tlow_priority: lowPriority,\n"
         "\t\t\tstarred: !!tags?.[\"u.starred\"],\n\t\t\tarchived: !!tags?.[\"u.archived\"],\n"
         "\t\t\temail: !!tags?.[\"u.homesuite.email\"],\n"),
        ("\treadonly unreadsSpace = new UnreadsSpace(this)\n\treadonly pseudoSpaces = [\n\t\tthis.spaceOrphans,\n\t\tthis.directChatsSpace,\n\t\tthis.unreadsSpace,\n\t] as const",
         "\treadonly unreadsSpace = new UnreadsSpace(this)\n\treadonly groupsSpace = new GroupsSpace()\n\treadonly emailSpace = new EmailSpace()\n\treadonly starredSpace = new StarredSpace()\n"
         "\treadonly archivedSpace = new ArchivedSpace()\n\treadonly pseudoSpaces = [\n\t\tthis.spaceOrphans,\n\t\tthis.directChatsSpace,\n"
         "\t\tthis.unreadsSpace,\n\t\tthis.groupsSpace,\n\t\tthis.emailSpace,\n\t\tthis.starredSpace,\n\t\tthis.archivedSpace,\n\t] as const"),
        # an archived chat shows only under Archived, mails not among the other chats
        ("\t\t} else if (this.currentRoomListFilter && !this.currentRoomListFilter.include(entry)) {\n\t\t\treturn false\n\t\t}\n\t\treturn true",
         "\t\t} else if (this.currentRoomListFilter && !this.currentRoomListFilter.include(entry)) {\n\t\t\treturn false\n"
         "\t\t} else if (entry.archived && this.currentRoomListFilter?.id !== \"u.homesuite.archived\" && !this.currentRoomListQuery) {\n"
         "\t\t\treturn false\n"
         "\t\t} else if (entry.email && !this.currentRoomListQuery\n"
         "\t\t\t&& [undefined, this.unreadsSpace.id].includes(this.currentRoomListFilter?.id)) {\n"
         "\t\t\treturn false\n\t\t}\n\t\treturn true"),
        ("\tfindMatchingSpace(room: RoomListEntry): Space | null {\n",
         "\tfindMatchingSpace(room: RoomListEntry): Space | null {\n\t\tif (room.email) {\n\t\t\treturn this.emailSpace\n\t\t}\n"),
        ("\t\tif (!this.currentRoomListFilter && !this.currentRoomListQuery) {\n\t\t\treturn null\n\t\t}\n\t\treturn this.#roomListFilterFunc",
         "\t\treturn this.#roomListFilterFunc"),
        # the browser asks another of its processes for this: 200 ms at the start on a phone, once for each chat
        ("\t\t\t\twindow.Notification?.permission === \"granted\"\n\t\t\t\t&& !focused.current\n\t\t\t\t&& data.notifications\n",
         "\t\t\t\tdata.notifications?.length\n\t\t\t\t&& !focused.current\n\t\t\t\t&& window.Notification?.permission === \"granted\"\n"),
        # what this device keeps (warm.ts): a chat's last messages when it is closed; after a longer absence the messages
        # stay on the screen until the newest have come
        ("import { RoomStateStore } from \"./room.ts\"\n", "import * as warm from \"../warm.ts\"\nimport { RoomStateStore } from \"./room.ts\"\n"),
        ("\tactiveRoomIsPreview: boolean = false\n", "\tactiveRoomIsPreview: boolean = false\n\t/** the number of the present connection (hsclient.ts) */\n\tconnection = 0\n"),
        ("\tset activeRoomID(roomID: RoomID | null) {\n",
         "\tset activeRoomID(roomID: RoomID | null) {\n"
         "\t\tconst left = this.#activeRoomID && this.#activeRoomID !== roomID && this.rooms.get(this.#activeRoomID)\n"
         "\t\tif (left) {\n\t\t\twarm.keep(left)\n\t\t}\n"),
        ("\t\t\tfor (const room of this.rooms.values()) {\n\t\t\t\troom.doGarbageCollection()\n\t\t\t}\n",
         "\t\t\tfor (const room of this.rooms.values()) {\n\t\t\t\troom.goStale()\n\t\t\t}\n"),
        ("\t\t\tconst [de, ds] = room.doGarbageCollection()\n",
         "\t\t\twarm.keep(room)\n\t\t\tconst [de, ds] = room.doGarbageCollection()\n"),
    ],
    # ---- opens at once and connects quickly (web/gomuks/src/api: hsclient.ts, warm.ts, outbox.ts)
    "web/src/api/client.ts": [
        ("import RPCClient, { SendMessageParams } from \"./rpc.ts\"\n",
         "import HSClient from \"./hsclient.ts\"\nimport Outbox from \"./outbox.ts\"\nimport RPCClient, { SendMessageParams } from \"./rpc.ts\"\n"),
        ("import { CancellablePromise } from \"@/util/promise.ts\"\n",
         "import { isMobileDevice } from \"@/util/ismobile.ts\"\nimport { CancellablePromise } from \"@/util/promise.ts\"\n"),
        ("import { getTabsAPI } from \"./tabs.ts\"\n", "import { getTabsAPI } from \"./tabs.ts\"\nimport * as warm from \"./warm.ts\"\n"),
        ("import HSClient from \"./hsclient.ts\"\nimport Outbox from \"./outbox.ts\"\n",
         "import Calls from \"./calls.ts\"\nimport HSClient from \"./hsclient.ts\"\nimport Outbox from \"./outbox.ts\"\n"
         "import { keepChanged, prepareChats } from \"./prepare.ts\"\n"
         "import { answerWorker, tidyNotifications } from \"./push.ts\"\n"),
        ("\treadonly store = new StateStore()\n", "\treadonly store = new StateStore()\n\treadonly outbox = new Outbox(this)\n\treadonly calls = new Calls(this)\n"),
        ("\t\tthis.rpc.connect.listen(() => {\n\t\t\tthis.initComplete.emit(false)\n\t\t\tthis.store.clearTyping()\n\t\t})\n",
         "\t\tthis.rpc.connect.listen(conn => {\n\t\t\tthis.initComplete.emit(false)\n\t\t\tthis.store.clearTyping()\n"
         "\t\t\tif (conn.connected && this.rpc instanceof HSClient) {\n\t\t\t\tthis.store.connection = this.rpc.connections\n"
         "\t\t\t\tthis.outbox.run()\n\t\t\t}\n\t\t})\n"),
        ("\tasync #reallyStart(signal: AbortSignal) {\n",
         "\t/** what this device kept shows while the connection is made */\n"
         "\tasync #startWarm(signal: AbortSignal) {\n"
         "\t\tconst state = warm.lastState()\n"
         "\t\tawait Promise.all([this.store.loadCache(signal), warm.load(history.state?.room_id)])\n"
         "\t\tif (signal.aborted) {\n\t\t\treturn\n\t\t}\n"
         "\t\tif (state && this.store.rooms.size && state.user_id === this.store.userID) {\n"
         "\t\t\tthis.outbox.showAll()\n"
         "\t\t\tthis.syncStatus.emit({ type: \"ok\", error_count: 0 })\n"
         "\t\t\tthis.state.emit(state)\n\t\t}\n"
         "\t\tthis.rpc.start()\n\t\tanswerWorker(this)\n"
         "\t\t// a phone is asked in the settings: a page there cannot notify by itself anyway\n"
         "\t\tif (!isMobileDevice) {\n\t\t\tthis.requestNotificationPermission()\n\t\t}\n\t}\n\n"
         "\t#putAway = () => {\n\t\tif (document.visibilityState !== \"hidden\") {\n\t\t\tthis.#tidySoon()\n\t\t\treturn\n\t\t}\n"
         "\t\tconst active = this.store.rooms.get(this.store.activeRoomID ?? \"\")\n"
         "\t\tif (active) {\n\t\t\twarm.keep(active)\n\t\t}\n"
         "\t\tkeepChanged(this)\n"
         "\t\tthis.store.stateCache?.tryFlush()\n\t}\n\n"
         "\t#tidySoon() {\n\t\tsetTimeout(() => tidyNotifications(this, this.store.activeRoomID as RoomID), 1500)\n\t}\n\n"
         "\t#keepTimer?: ReturnType<typeof setTimeout>\n\n"
         "\t/** a browser that is closed at once leaves no time for it */\n"
         "\t#keepSoon() {\n"
         "\t\tthis.#keepTimer ??= setTimeout(() => {\n"
         "\t\t\tthis.#keepTimer = undefined\n"
         "\t\t\tconst active = this.store.rooms.get(this.store.activeRoomID ?? \"\")\n"
         "\t\t\tif (active) {\n\t\t\t\twarm.keep(active)\n\t\t\t}\n"
         "\t\t}, 2000)\n\t}\n\n"
         "\t/** the messages this device kept at once, the newest as soon as the server answers */\n"
         "\topenChat(room: RoomStateStore) {\n"
         "\t\tconst kept = warm.get(room.roomID)\n"
         "\t\tif (kept) {\n\t\t\troom.restore(kept)\n"
         "\t\t} else if (!room.known) {\n\t\t\twarm.find(room.roomID).then(kept => kept && room.restore(kept))\n\t\t}\n"
         "\t\tthis.#tidySoon()\n"
         "\t\tthis.refreshTimeline(room, !room.known)\n\t}\n\n"
         "\tasync refreshTimeline(room: RoomStateStore, anyway = false): Promise<void> {\n"
         "\t\tif (!(room.stale || anyway) || room.paginating) {\n\t\t\treturn\n\t\t}\n"
         "\t\troom.paginating = true\n"
         "\t\ttry {\n"
         "\t\t\tconst resp = await this.rpc.paginate(room.roomID, 0, 50)\n"
         "\t\t\troom.refresh(resp.events, resp.related_events, resp.receipts, resp.has_more)\n"
         "\t\t} catch (err) {\n\t\t\tconsole.error(\"Failed to load the newest messages in\", room.roomID, err)\n"
         "\t\t} finally {\n\t\t\troom.paginating = false\n\t\t\tthis.#keepSoon()\n\t\t}\n\t}\n\n"
         "\tasync #reallyStart(signal: AbortSignal) {\n"
         "\t\tif (this.rpc instanceof HSClient) {\n\t\t\treturn this.#startWarm(signal)\n\t\t}\n"),
        ("\t\tthis.#gcInterval = setInterval(() => {\n",
         "\t\tdocument.addEventListener(\"visibilitychange\", this.#putAway)\n\t\tthis.#gcInterval = setInterval(() => {\n"),
        ("\t\t\tabort.abort()\n\t\t\tthis.store.closeCache()\n",
         "\t\t\tabort.abort()\n\t\t\tdocument.removeEventListener(\"visibilitychange\", this.#putAway)\n\t\t\tthis.store.closeCache()\n"),
        ("\t\tif (ev.command === \"client_state\") {\n\t\t\tthis.state.emit(ev.data)\n\t\t\tconst userID = ev.data.is_logged_in ? ev.data.user_id : \"\"\n",
         "\t\tif (ev.command === \"client_state\") {\n\t\t\tconst userID = ev.data.is_logged_in ? ev.data.user_id : \"\"\n"
         "\t\t\tif (this.store.rooms.size && ev.data.is_initialized && userID !== this.store.userID) {\n"
         "\t\t\t\t// signed out, or somebody else: nothing of the other's may stay\n"
         "\t\t\t\tthis.rpc.stop()\n"
         "\t\t\t\tPromise.all([warm.forget(), this.store.deleteCache()]).finally(() => location.reload())\n"
         "\t\t\t\treturn\n\t\t\t}\n"
         "\t\t\twarm.rememberState(ev.data)\n"
         "\t\t\tthis.state.emit(ev.data)\n"),
        ("\t\t\tthis.initComplete.emit(true)\n\t\t\tthis.store.stateCache?.tryFlush()\n",
         "\t\t\tthis.initComplete.emit(true)\n\t\t\tthis.store.stateCache?.tryFlush()\n\t\t\tthis.outbox.showAll()\n\t\t\tthis.#tidySoon()\n"
         "\t\t\tthis.calls.resume()\n"
         "\t\t\tthis.calls.look(this.store.roomList.current.slice(-20).map(entry =>\n"
         "\t\t\t\t({ roomID: entry.room_id, content: entry.preview_event?.content })))\n"
         "\t\t\tconst active = this.store.rooms.get(this.store.activeRoomID ?? \"\")\n"
         "\t\t\tif (active?.stale) {\n\t\t\t\tthis.loadRoomStateIfNecessary(active)\n\t\t\t\tthis.refreshTimeline(active)\n\t\t\t}\n"
         "\t\t\tif (this.rpc instanceof HSClient) {\n\t\t\t\tprepareChats(this)\n\t\t\t}\n"),
        ("\t\t\tthis.store.applySync(ev.data)\n",
         "\t\t\tthis.store.applySync(ev.data)\n"
         "\t\t\tfor (const [roomID, room] of Object.entries(ev.data.rooms ?? {})) {\n\t\t\t\tthis.outbox.arrived(room.events ?? [])\n"
         "\t\t\t\tthis.calls.look((room.events ?? []).map(({ content }) => ({ roomID: roomID as RoomID, content })))\n\t\t\t}\n"
         "\t\t\tif (ev.data.rooms?.[this.store.activeRoomID ?? \"\"]) {\n\t\t\t\tthis.#keepSoon()\n\t\t\t}\n"),
        ("\t\t\troom.hasMoreHistory = resp.has_more\n\t\t\troom.applyPagination(resp.events, resp.related_events, resp.receipts)\n\t\t} finally {\n\t\t\troom.paginating = false\n\t\t}\n\t}\n\n\tclearState() {\n",
         "\t\t\troom.hasMoreHistory = resp.has_more\n\t\t\troom.applyPagination(resp.events, resp.related_events, resp.receipts)\n\t\t\tthis.#keepSoon()\n\t\t} finally {\n\t\t\troom.paginating = false\n\t\t}\n\t}\n\n\tclearState() {\n"),
        ("\t\tconst dbEvent = await this.rpc.sendMessage(params)\n",
         "\t\tconst dbEvent = await (this.rpc instanceof HSClient ? this.outbox.send(params) : this.rpc.sendMessage(params))\n"),
        ("\t\tawait this.rpc.logout()\n\t\tthis.clearState()\n\t\tlocalStorage.clear()\n",
         "\t\tawait this.rpc.logout()\n\t\tthis.clearState()\n\t\tawait Promise.all([warm.forget(), this.store.deleteCache()])\n\t\tlocalStorage.clear()\n"),
    ],
    "web/src/api/statestore/room.ts": [
        # what the bot of a chat offers comes before gomuks' own commands
        ("\t\t\tthis.#allCommandsCache = StandardCommands.map(cmd => {\n",
         "\t\t\tthis.#allCommandsCache = roomCommands.concat(StandardCommands.map(cmd => {\n"),
        ("\t\t\t}).concat(FakeCommands, roomCommands)\n", "\t\t\t}), FakeCommands)\n"),
        ("import StandardCommands from \"../types/stdcommands.json\"\n",
         "import StandardCommands from \"../types/stdcommands.json\"\nimport type { KeptChat } from \"../warm.ts\"\n"),
        ("export interface AutocompleteMemberEntry {\n",
         "/** without what applyEvent works out again */\n"
         "function toKeep(evt: MemDBEvent): RawDBEvent {\n"
         "\tconst { last_edit, orig_content, orig_local_content, receipt_flattening, ...rest } = memToRawEvent(evt) as MemDBEvent\n"
         "\treturn rest\n}\n\n"
         "export interface AutocompleteMemberEntry {\n"),
        ("\tconstructor(meta: DBRoom, private parent: StateStore) {\n",
         "\t/** a chat with one person */\n"
         "\tget isDirect(): boolean {\n"
         "\t\treturn Boolean(this.meta.current.dm_user_id || this.accountData.get(\"m.tag\")?.tags?.[\"u.homesuite.email\"])\n"
         "\t}\n\n"
         "\tconstructor(meta: DBRoom, private parent: StateStore) {\n"),
        ("\thidden = false\n\ttombstoned = false\n",
         "\thidden = false\n\ttombstoned = false\n"
         "\t/** messages may be missing after the ones that are here: the newest are fetched when the chat shows */\n\tstale = false\n"
         "\t/** more than what came live is here */\n\tknown = false\n"
         "\t/** the connection over which the newest messages were fetched */\n\tfreshOn = 0\n"),
        ("\t\t// Pagination comes in newest to oldest, timeline is in the opposite order\n",
         "\t\tthis.known = true\n\t\t// Pagination comes in newest to oldest, timeline is in the opposite order\n"),
        ("\tremoveFailedEvent(evt: MemDBEvent) {\n",
         "\t/** what the last messages need to be shown again later (api/warm.ts) */\n"
         "\tkeep(count: number): KeptChat | null {\n"
         "\t\tconst timeline = this.timeline.slice(-count)\n"
         "\t\tif (!timeline.length || !this.known || this.stale) {\n\t\t\treturn null\n\t\t}\n"
         "\t\tconst events = new Map<EventRowID, RawDBEvent>()\n"
         "\t\tconst members = new Map<UserID, RawDBEvent>()\n"
         "\t\tconst receipts: KeptChat[\"receipts\"] = {}\n"
         "\t\tconst add = (evt?: MemDBEvent) => {\n"
         "\t\t\tif (!evt || evt.pending || evt.rowid < 0 || events.has(evt.rowid)) {\n\t\t\t\treturn\n\t\t\t}\n"
         "\t\t\tadd(evt.last_edit)\n"
         "\t\t\tevents.set(evt.rowid, toKeep(evt))\n"
         "\t\t\tconst member = this.getStateEvent(\"m.room.member\", evt.sender)\n"
         "\t\t\tif (member && member.rowid > 0) {\n\t\t\t\tmembers.set(evt.sender, toKeep(member))\n\t\t\t}\n\t\t}\n"
         "\t\tfor (const { event_rowid } of timeline) {\n"
         "\t\t\tconst evt = this.eventsByRowID.get(event_rowid)\n"
         "\t\t\tconst replyTo = evt && getRelatesTo(evt)?.[\"m.in_reply_to\"]?.event_id\n"
         "\t\t\tadd(replyTo ? this.eventsByID.get(replyTo) : undefined)\n"
         "\t\t\tadd(evt)\n"
         "\t\t\tconst read = evt && this.receiptsByEventID.get(evt.event_id)\n"
         "\t\t\tif (evt && read?.length) {\n\t\t\t\treceipts[evt.event_id] = read\n\t\t\t}\n\t\t}\n"
         "\t\treturn {\n\t\t\troom_id: this.roomID,\n\t\t\tat: Date.now(),\n\t\t\ttimeline: timeline.filter(row => events.has(row.event_rowid)),\n"
         "\t\t\tevents: [...events.values()],\n\t\t\tmembers: [...members.values()],\n\t\t\treceipts,\n\t\t}\n\t}\n\n"
         "\trestore(kept: KeptChat) {\n"
         "\t\tif (this.known) {\n\t\t\treturn\n\t\t}\n"
         "\t\tfor (const evt of kept.events) {\n"
         "\t\t\tif (!this.eventsByRowID.has(evt.rowid)) {\n\t\t\t\tthis.applyEvent({ ...evt })\n\t\t\t}\n\t\t}\n"
         "\t\tfor (const evt of kept.members) {\n"
         "\t\t\tif (!this.getStateEvent(\"m.room.member\", evt.state_key!)) {\n\t\t\t\tthis.applyState({ ...evt })\n\t\t\t}\n\t\t}\n"
         "\t\tconst live = new Set(this.timeline.map(row => row.event_rowid))\n"
         "\t\tthis.timeline = [...kept.timeline.filter(row => !live.has(row.event_rowid)), ...this.timeline]\n"
         "\t\tthis.known = this.stale = true\n"
         "\t\tthis.notifyTimelineSubscribers()\n"
         "\t\tfor (const [evtID, receipts] of Object.entries(kept.receipts)) {\n"
         "\t\t\tthis.applyReceipts(receipts.map(receipt => ({ ...receipt })), evtID, false)\n\t\t}\n\t}\n\n"
         "\t/** the connection was away for so long that messages may be missing: what is here stays on the screen meanwhile */\n"
         "\tgoStale() {\n"
         "\t\tif (this.freshOn && this.freshOn === this.parent.connection) {\n\t\t\treturn\n\t\t}\n"
         "\t\tif (!this.known || !this.timeline.length) {\n\t\t\tthis.doGarbageCollection()\n\t\t\treturn\n\t\t}\n"
         "\t\tthis.stale = true\n\t\tthis.stateLoaded = false\n\t\tthis.waitStateLoaded = undefined\n"
         "\t\tthis.fullMembersLoaded = false\n\t\tthis.membersRequested = false\n\t}\n\n"
         "\t/** the newest page took the place of what was here; older ones come again when they are scrolled to */\n"
         "\trefresh(\n\t\tevents: RawDBEvent[],\n\t\trelated: RawDBEvent[] | undefined,\n\t\tallReceipts: Record<EventID, DBReceipt[]>,\n\t\thasMore: boolean,\n\t) {\n"
         "\t\tconst newest = events[0]?.timeline_rowid\n"
         "\t\t// what came live while this was asked\n"
         "\t\tconst live = newest === undefined ? [] : this.timeline.filter(row => row.timeline_rowid > newest)\n"
         "\t\tthis.stale = false\n\t\tthis.freshOn = this.parent.connection\n"
         "\t\tthis.hasMoreHistory = hasMore\n\t\tthis.paginationRequestedForRow = -1\n"
         "\t\tthis.applyPagination(events, related, allReceipts, true)\n"
         "\t\tif (live.length) {\n\t\t\tthis.timeline.push(...live)\n\t\t\tthis.notifyTimelineSubscribers()\n\t\t}\n\t}\n\n"
         "\tremoveFailedEvent(evt: MemDBEvent) {\n"),
        ("\t\tthis.hasMoreHistory = true\n\t\tthis.timeline = []\n", "\t\tthis.hasMoreHistory = true\n\t\tthis.known = this.stale = false\n\t\tthis.timeline = []\n"),
    ],
    "web/src/api/statestore/space.ts": [
        ("export class SpaceEdgeStore extends Space {",
         "export class GroupsSpace extends Space {\n\tid = \"u.homesuite.groups\"\n\n\tinclude(room: RoomListEntry): boolean {\n\t\treturn !room.dm_user_id && !room.email\n\t}\n}\n\n"
         "export class EmailSpace extends Space {\n\tid = \"u.homesuite.email\"\n\n\tinclude(room: RoomListEntry): boolean {\n\t\treturn Boolean(room.email)\n\t}\n}\n\n"
         "export class StarredSpace extends Space {\n\tid = \"u.homesuite.starred\"\n\n\tinclude(room: RoomListEntry): boolean {\n\t\treturn Boolean(room.starred)\n\t}\n}\n\n"
         "export class ArchivedSpace extends Space {\n\tid = \"u.homesuite.archived\"\n\n\tinclude(room: RoomListEntry): boolean {\n\t\treturn Boolean(room.archived)\n\t}\n}\n\n"
         "export class SpaceEdgeStore extends Space {"),
    ],
    "web/src/api/types/preferences/preferences.ts": [
        # compressed messages: opening the chat costs a sixth, each message a tenth
        ("\t\tdescription: \"Whether to enable bandwidth saving features. Refresh to apply changes.\",\n\t\tallowedContexts: globalDeviceSpecific,\n\t\tdefaultValue: false,",
         "\t\tdescription: \"Whether to enable bandwidth saving features. Refresh to apply changes.\",\n\t\tallowedContexts: globalDeviceSpecific,\n\t\tdefaultValue: true,"),
        # what a person expects of a chat: no technical lines ({ "type": "m.reaction" }) between the messages,
        # pictures that show by themselves (on mobile data after a tap), times in the list
        preference("Whether hidden events should be visible in the room timeline.", "anyContext", "true", "false"),
        preference("Whether any membership events should be visible in the room timeline.", "anyContext", "true", "false"),
        preference("Whether profile changes should be visible in the room timeline.", "anyContext", "true", "false"),
        preference("If disabled, images and videos will only be visible after clicking and will not be downloaded automatically. "
                   "This will also disable images in URL previews.", "anyContext", "false", "!onMobileData"),
        ("export type CodeBlockStyle = ",
         "const connection = (navigator as { connection?: { type?: string, saveData?: boolean } }).connection\n"
         "const onMobileData = connection?.type === \"cellular\" || connection?.saveData === true\n\n"
         "export type CodeBlockStyle = "),
        ("\t\tallowedValues: [\"compact\", \"default\", \"spacious\"],\n\t\tdefaultValue: \"default\",",
         "\t\tallowedValues: [\"compact\", \"default\", \"spacious\"],\n\t\tdefaultValue: \"spacious\","),
        ("\t\tdefaultValue: \"$room - gomuks web\",", "\t\tdefaultValue: \"$room\","),
        ("\t\tdefaultValue: \"gomuks web\",", "\t\tdefaultValue: \"VH Chat\","),
        # pinned chats stay on top, as in WhatsApp
        ("\t\tdescription: \"Always keep favorited rooms at the top of the room list, ignoring recent activity.\",\n\t\tallowedContexts: anyGlobalContext,\n\t\tdefaultValue: false,",
         "\t\tdescription: \"Always keep favorited rooms at the top of the room list, ignoring recent activity.\",\n\t\tallowedContexts: anyGlobalContext,\n\t\tdefaultValue: true,"),
    ],
    "web/src/App.tsx": [
        ("function makeRPCClient(): RPCClient {\n",
         "// browsers from before 2022-2023 cannot unpack it\n"
         "function canInflate(): boolean {\n\ttry {\n\t\tnew DecompressionStream(\"deflate-raw\")\n\t\treturn true\n\t} catch {\n\t\treturn false\n\t}\n}\n\n"
         "function makeRPCClient(): RPCClient {\n"),
        ("\treturn new WSClient(\"_gomuks/websocket\", prefs.low_bandwidth ?? false)",
         "\treturn new HSClient(\n\t\t\"_gomuks/websocket\",\n\t\t(prefs.low_bandwidth ?? preferences.low_bandwidth.defaultValue) && canInflate(),\n\t)"),
        ("import RPCClient from \"./api/rpc.ts\"\n", "import HSClient from \"./api/hsclient.ts\"\nimport RPCClient from \"./api/rpc.ts\"\n"),
        ("import WSClient from \"./api/wsclient.ts\"\n", ""),
        ("import ClientContext from \"./ui/ClientContext.ts\"\n",
         "import CallView from \"./ui/CallView.tsx\"\nimport ClientContext from \"./ui/ClientContext.ts\"\nimport ConnectionBar from \"./ui/ConnectionBar.tsx\"\n"),
        # with the chats at hand the connection may come and go: a small line says so, nothing is blocked
        ("\tconst afterConnectError = Boolean(connState?.error && connState.reconnecting && clientState?.is_verified)\n"
         "\tuseEffect(() => {\n\t\tif (afterConnectError) {\n"
         "\t\t\tconst cancelKeys = (evt: KeyboardEvent | MouseEvent) => evt.stopPropagation()\n"
         "\t\t\tdocument.body.addEventListener(\"keydown\", cancelKeys, { capture: true })\n"
         "\t\t\tdocument.body.addEventListener(\"keyup\", cancelKeys, { capture: true })\n"
         "\t\t\tdocument.body.addEventListener(\"click\", cancelKeys, { capture: true })\n"
         "\t\t\treturn () => {\n"
         "\t\t\t\tdocument.body.removeEventListener(\"keydown\", cancelKeys, { capture: true })\n"
         "\t\t\t\tdocument.body.removeEventListener(\"keyup\", cancelKeys, { capture: true })\n"
         "\t\t\t\tdocument.body.removeEventListener(\"click\", cancelKeys, { capture: true })\n"
         "\t\t\t}\n\t\t}\n\t}, [afterConnectError])\n",
         "\tconst afterConnectError = Boolean(clientState?.is_verified)\n"),
        ("\t\t\t\t<MainScreen/>\n\t\t\t</LightboxWrapper>\n\t\t\t{errorOverlay}\n",
         "\t\t\t\t<MainScreen/>\n\t\t\t</LightboxWrapper>\n\t\t\t<ConnectionBar client={client}/>\n\t\t\t<CallView client={client}/>\n"),
    ],
    "web/src/util/sound.ts": [
        ("const sounds = new Map<string, HTMLAudioElement>([\n\t[\"sounds/bright.flac\", new Audio(\"sounds/bright.flac\")],\n])",
         "const sounds = new Map<string, HTMLAudioElement>()"),
    ],
    "web/src/ui/roomlist/FakeSpace.tsx": [
        ("\tcase \"fi.mau.gomuks.space_orphans\":\n\t\treturn [\"Rooms outside spaces\", <TagIcon />]",
         "\tcase \"fi.mau.gomuks.space_orphans\":\n\t\treturn [\"Rooms outside spaces\", <TagIcon />]\n"
         "\tcase \"u.homesuite.groups\":\n\t\treturn [\"Grup\", <GroupIcon />]\n"
         "\tcase \"u.homesuite.email\":\n\t\treturn [\"Email\", <MailIcon />]\n"
         "\tcase \"u.homesuite.starred\":\n\t\treturn [\"Berbintang\", <FavoriteIcon />]\n"
         "\tcase \"u.homesuite.archived\":\n\t\treturn [\"Diarsipkan\", <ArchiveIcon />]"),
        ("import HomeIcon from \"@/icons/home.svg?react\"",
         "import ArchiveIcon from \"@/icons/archive.svg?react\"\nimport FavoriteIcon from \"@/icons/favorite.svg?react\"\n"
         "import GroupIcon from \"@/icons/group.svg?react\"\nimport HomeIcon from \"@/icons/home.svg?react\"\n"
         "import MailIcon from \"@/icons/mail.svg?react\""),
    ],
    "web/src/main.tsx": [
        # the layout for phones and laptops (web/gomuks/homesuite.css)
        ("import \"./index.css\"\n", "import { keepPage } from \"./api/warm.ts\"\nimport \"./index.css\"\nimport \"./homesuite.css\"\n"),
        ("\t\t<App/>\n\t</StrictMode>,\n)\n", "\t\t<App/>\n\t</StrictMode>,\n)\n\n// the page itself from this device the next time\nsetTimeout(keepPage, 5000)\n"),
    ],
    # + asks for a number or an address, and offers the accounts to connect (src/ui/NewChat.tsx)
    "web/src/ui/modal/opener.tsx": [
        ("import CreateRoomView from \"../roomview/CreateRoomView.tsx\"\n",
         "import EasySettings from \"../EasySettings.tsx\"\nimport NewChat from \"../NewChat.tsx\"\n"
         "import CreateRoomView from \"../roomview/CreateRoomView.tsx\"\n"),
        ("export function createRoom(", "export function newChat(): NonNestableModalState {\n"
         "\treturn { dimmed: true, boxed: true, boxClass: \"hs-new-chat-box\", content: <NewChat /> }\n}\n\n"
         "export function easySettings(): NestableModalState {\n"
         "\treturn { dimmed: true, boxed: true, boxClass: \"hs-easy-settings-box\", content: <EasySettings />, nestable: true }\n}\n\n"
         "export function createRoom("),
    ],
    "web/src/ui/roomlist/RoomList.tsx": [
        ("\tconst openCreateRoom = () => {\n\t\topenModal(modals.createRoom())\n",
         "\tconst openCreateRoom = () => {\n\t\topenModal(modals.newChat())\n"),
        ("import React, { use, useCallback, useRef, useState } from \"react\"\n",
         "import React, { JSX, use, useCallback, useEffect, useRef, useState } from \"react\"\n"),
        # the first screen at once, the hundreds below it right after
        ("\tconst roomListFilter = client.store.roomListFilterFunc\n",
         "\tconst roomListFilter = client.store.roomListFilterFunc\n"
         "\tconst [all, setAll] = useState(roomList.length < 60)\n"
         "\tuseEffect(() => {\n\t\tif (!all && roomList.length) {\n\t\t\tconst timer = setTimeout(() => setAll(true), 250)\n"
         "\t\t\treturn () => clearTimeout(timer)\n\t\t}\n\t}, [all, roomList])\n"
         "\tlet shown = 0\n"),
        ("\t\t\t{reverseMap(roomList, room =>\n\t\t\t\t<Entry\n",
         "\t\t\t{reverseMap(all || query || space ? roomList : roomList.slice(-60), room =>\n\t\t\t\t<Entry\n"),
        ("\t\t\t\t\thidden={roomListFilter ? !roomListFilter(room) : false}\n",
         "\t\t\t\t\thidden={roomListFilter ? !roomListFilter(room) : false}\n"
         "\t\t\t\t\tfirst={shown < 14 && (!roomListFilter || roomListFilter(room)) && ++shown > 0}\n"),
        # a menu with a single line in it is a detour
        ("\t\t\t\tonClick={evt => {\n\t\t\t\t\topenNestableModal({\n\t\t\t\t\t\tcontent: <ProfileSwitcher\n",
         "\t\t\t\tonClick={evt => {\n"
         "\t\t\t\t\tif (tabs.length < 2 && !window.gomuksDesktop) {\n"
         "\t\t\t\t\t\topenNestableModal(modals.easySettings())\n\t\t\t\t\t\treturn\n\t\t\t\t\t}\n"
         "\t\t\t\t\topenNestableModal({\n\t\t\t\t\t\tcontent: <ProfileSwitcher\n"),
        # an animation that never ends while the server is off
        ("\t\t\t{initComplete ? null\n", "\t\t\t{initComplete || roomList.length ? null\n"),
        ("import CloseIcon from \"@/icons/close.svg?react\"\n",
         "import ArchiveIcon from \"@/icons/archive.svg?react\"\nimport CloseIcon from \"@/icons/close.svg?react\"\n"
         "import FavoriteIcon from \"@/icons/star.svg?react\"\n"),
        ("\tconst roomListFilter = client.store.roomListFilterFunc\n",
         "\tconst roomListFilter = client.store.roomListFilterFunc\n"
         "\t// the chosen one of the filters stays in sight, also on a small phone\n"
         "\tconst filterRow = useRef<HTMLDivElement>(null)\n"
         "\tuseEffect(() => {\n"
         "\t\tconst row = filterRow.current\n"
         "\t\tconst chosen = row?.querySelector(\"button.active\")?.getBoundingClientRect()\n"
         "\t\tif (row && chosen) {\n"
         "\t\t\trow.scrollLeft += chosen.left - row.getBoundingClientRect().left - (row.clientWidth - chosen.width) / 2\n"
         "\t\t}\n"
         "\t}, [space])\n"
         "\t// how many chats have something new\n"
         "\tconst withNews = (name: string, filter: RoomListFilter) => {\n"
         "\t\tconst count = roomList.filter(room => !room.archived && filter.include(room)\n"
         "\t\t\t&& (room.unread_messages || room.unread_notifications || room.marked_unread)).length\n"
         "\t\treturn count ? `${name} ${count > 99 ? \"99+\" : count}` : name\n"
         "\t}\n"
         "\tconst accounts = spaces\n"
         "\t\t.map(id => ({ id, name: client.store.rooms.get(id)?.meta.current.name ?? \"\" }))\n"
         "\t\t.filter(account => account.name)\n"
         "\t\t.sort((a, b) => +b.name.startsWith(\"WhatsApp\") - +a.name.startsWith(\"WhatsApp\")\n"
         "\t\t\t|| a.name.localeCompare(b.name))\n"
         "\tconst filters: [RoomListFilter | null, string, JSX.Element?][] = [\n"
         "\t\t[null, \"Semua\"],\n"
         "\t\t[client.store.unreadsSpace, \"Belum dibaca\"],\n"
         "\t\t// WhatsApp, Instagram: each bridge keeps its chats in a space, named \"WhatsApp (+62...)\"\n"
         "\t\t...accounts.flatMap(({ id, name }): [RoomListFilter, string][] => {\n"
         "\t\t\tconst filter = client.store.getSpaceStore(id)\n"
         "\t\t\tconst short = name.split(\" (\")[0]\n"
         "\t\t\tconst only = accounts.filter(other => other.name.split(\" (\")[0] === short).length === 1\n"
         "\t\t\treturn filter ? [[filter, withNews(only ? short : name, filter)]] : []\n"
         "\t\t}),\n"
         "\t\t...(roomList.some(room => room.email)\n"
         "\t\t\t? [[client.store.emailSpace, withNews(\"Email\", client.store.emailSpace)] as [RoomListFilter, string]]\n"
         "\t\t\t: []),\n"
         "\t\t[client.store.groupsSpace, \"Grup\"],\n"
         "\t\t[client.store.starredSpace, \"Berbintang\", <FavoriteIcon />],\n"
         "\t\t[client.store.archivedSpace, \"Diarsipkan\", <ArchiveIcon />],\n"
         "\t]\n"),
        ("\t\t<div className=\"room-list\">\n",
         "\t\t<div className=\"room-list\">\n"
         "\t\t\t<div className=\"hs-filters\" ref={filterRow}>\n"
         "\t\t\t\t{filters.map(([f, label, icon]) =>\n"
         "\t\t\t\t\t<button key={f?.id ?? \"\"} className={(space?.id ?? null) === (f?.id ?? null) ? \"active\" : \"\"}\n"
         "\t\t\t\t\t\ttitle={label} onClick={() => mainScreen.setSpace(f)}>{icon}<span>{label}</span></button>)}\n"
         "\t\t\t</div>\n"
         "\t\t\t<PushOffer client={client} />\n"),
        ("import ClientContext from \"../ClientContext.ts\"\n",
         "import ClientContext from \"../ClientContext.ts\"\nimport PushOffer from \"../PushOffer.tsx\"\n"),
    ],
    # browsers offer to translate a page that is in another language than it says
    "web/index.html": [
        ("<html lang=\"en\"", "<html lang=\"id\""), ("<title>gomuks web</title>", "<title>VH Chat</title>"),
    ],
    # the name under the icon when it is installed; a tap on a notification goes to the window that is open
    "web/public/manifest.json": [
        ("\t\"name\": \"gomuks web\",\n\t\"description\": \"A Matrix client written in Go\",\n",
         "\t\"name\": \"VH Chat\",\n\t\"short_name\": \"VH Chat\",\n\t\"id\": \"/\",\n\t\"lang\": \"id\",\n"
         "\t\"description\": \"WhatsApp, Instagram, dan email di server sendiri (VH Suite, dengan gomuks)\",\n"
         "\t\"theme_color\": \"#00a884\",\n\t\"background_color\": \"#ffffff\",\n"
         "\t\"launch_handler\": { \"client_mode\": [\"navigate-existing\", \"auto\"] },\n"),
        # VH Chat's own icon (copied below), which an app on a phone takes from here
        ("\"src\": \"gomuks-maskable.png\",\n\t\t\t\"sizes\": \"1200x1200\"", "\"src\": \"gomuks-maskable.png\",\n\t\t\t\"sizes\": \"512x512\""),
        ("\"src\": \"gomuks.png\",\n\t\t\t\"sizes\": \"880x880\"", "\"src\": \"gomuks.png\",\n\t\t\t\"sizes\": \"512x512\""),
    ],
    "web/vite.config.ts": [
        ("import elementCallPlugin from \"./vite-element-call.ts\"\n",
         "import elementCallPlugin from \"./vite-element-call.ts\"\nimport homesuitePlugin from \"./vite-homesuite.ts\"\n"),
        ("\t\telementCallPlugin,\n", "\t\telementCallPlugin,\n\t\thomesuitePlugin,\n"),
    ],
    "web/src/ui/roomlist/Entry.tsx": [
        # the rows on the first screen are drawn with the list, not after it
        ("\thideAvatar?: boolean\n}", "\thideAvatar?: boolean\n\tfirst?: boolean\n}"),
        ("const Entry = ({ room, isActive, hidden, hideAvatar }: RoomListEntryProps) => {",
         "const Entry = ({ room, isActive, hidden, hideAvatar, first }: RoomListEntryProps) => {"),
        ("\t\t{isVisible ? renderEntry(room, hideAvatar, previewSender) : null}\n",
         "\t\t{isVisible || first ? renderEntry(room, hideAvatar, previewSender) : null}\n"),
        # in a chat with one person their name stands above it already
        ("function getPreviewText(evt?: MemDBEvent, senderMemberEvt?: MemDBEvent | null): [string, JSX.Element | null] {\n",
         "function getPreviewText(\n\troom: RoomListEntry, evt?: MemDBEvent, senderMemberEvt?: MemDBEvent | null,\n"
         "): [string, JSX.Element | null] {\n"),
        ("\t\tconst client = use(ClientContext)!\n\t\tconst displayname = evt.sender === client.userID\n\t\t\t? \"You\"\n",
         "\t\tconst client = use(ClientContext)!\n"
         "\t\tif (evt.sender !== client.userID && (room.dm_user_id || room.email)) {\n"
         "\t\t\treturn [previewText, <>{previewText}</>]\n\t\t}\n"
         "\t\tconst displayname = evt.sender === client.userID\n\t\t\t? \"Anda\"\n"),
        ("getPreviewText(room.preview_event, previewSender)", "getPreviewText(room, room.preview_event, previewSender)"),
    ],
    "web/src/ui/timeline/content/index.ts": [
        # "set the power level for m.room.encryption to 100": for those who show hidden events
        ("\t\tcase \"m.room.power_levels\":\n\t\t\treturn PowerLevelBody\n",
         "\t\tcase \"m.room.power_levels\":\n\t\t\treturn window.client?.store.preferences.show_hidden_events ? PowerLevelBody : HiddenEvent\n"),
    ],
    "web/src/ui/roomview/RoomView.tsx": [
        ("\t\t<div className=\"room-view\" onDragEnter={onDragEnter}>\n",
         "\t\t<div className={`room-view ${room.isDirect ? \"hs-direct\" : \"\"}`} onDragEnter={onDragEnter}>\n"),
    ],
    "web/src/ui/roomview/RoomViewHeader.tsx": [
        ("import MainScreenContext from \"../MainScreenContext.ts\"\n",
         "import { AssistantButton } from \"../Assistant.tsx\"\nimport CallButton from \"../CallButton.tsx\"\n"
         "import MainScreenContext from \"../MainScreenContext.ts\"\n"),
        ("\t\t<div className=\"right-buttons big-screen\">{makeButtons()}</div>\n",
         "\t\t<CallButton room={room}/>\n\t\t<AssistantButton room={room}/>\n"
         "\t\t<div className=\"right-buttons big-screen\">{makeButtons()}</div>\n"),
        ("\t\t\t<button\n\t\t\t\tdata-target-panel=\"widgets\"\n",
         "\t\t\t<button\n\t\t\t\tclassName=\"hs-expert\"\n\t\t\t\tdata-target-panel=\"widgets\"\n"),
        ("\t\t\t<button title=\"Open devtools\" ", "\t\t\t<button className=\"hs-expert\" title=\"Open devtools\" "),
    ],
    "web/src/ui/menu/useSecondaryItems.tsx": [
        ("\t\t<button onClick={onClickViewSource}>", "\t\t<button className=\"hs-expert\" onClick={onClickViewSource}>"),
    ],
    "web/src/ui/composer/MessageComposer.tsx": [
        # phones: + holds everything, and the three that are used most stay in sight
        ("import MoreIcon from \"@/icons/more.svg?react\"\n", "import MoreIcon from \"@/icons/add-circle.svg?react\"\n"),
        ("{!inlineButtons && <button className=\"show-more\" onClick={openButtonsModal}>",
         "{collapseButtons && <button className=\"show-more\" title=\"Lampirkan\" onClick={openButtonsModal}>"),
        ("\t\t\t<button\n\t\t\t\tonClick={openStickerPicker}\n", "\t\t\t<button\n\t\t\t\tclassName=\"hs-more-only\"\n\t\t\t\tonClick={openStickerPicker}\n"),
        ("\t\t\t<button\n\t\t\t\tonClick={openGIFPicker}\n", "\t\t\t<button\n\t\t\t\tclassName=\"hs-more-only\"\n\t\t\t\tonClick={openGIFPicker}\n"),
        ("\t\t\t<button\n\t\t\t\tonClick={openLocationPicker}\n", "\t\t\t<button\n\t\t\t\tclassName=\"hs-more-only\"\n\t\t\t\tonClick={openLocationPicker}\n"),
    ],
    "web/src/ui/MainScreen.tsx": [
        # a mail opened from a notification: the list shows the mails
        ("\t\tif (!space && this.client.store.currentRoomListFilter) {\n"
         "\t\t\tconst roomListEntry = this.client.store.roomListEntries.get(room.roomID)\n"
         "\t\t\tif (roomListEntry && !this.client.store.currentRoomListFilter.include(roomListEntry)) {\n",
         "\t\tif (!space) {\n"
         "\t\t\tconst roomListEntry = this.client.store.roomListEntries.get(room.roomID)\n"
         "\t\t\tconst filter = this.client.store.currentRoomListFilter\n"
         "\t\t\tif (roomListEntry && (filter ? !filter.include(roomListEntry) : roomListEntry.email)) {\n"),
        ("\t\tthis.directSetActiveRoom(room)\n", "\t\tthis.client.openChat(room)\n\t\tthis.directSetActiveRoom(room)\n"),
        # the chat server behind the page: src/ui/ConnectionBar.tsx says when it does not answer
        ("import { SyncLoader } from \"react-spinners\"\n", ""),
        ("import { JSX, RefObject, use, useEffect, useMemo, useReducer, useRef, useState } from \"react\"\n", "import { RefObject, use, useEffect, useMemo, useReducer, useRef, useState } from \"react\"\n"),
        ("import { useEventAsState } from \"@/util/eventdispatcher.ts\"\n", ""),
        ("const SYNC_ERROR_HIDE_DELAY = 30 * 1000\n", ""),
        ("\tconst syncStatus = useEventAsState(client.syncStatus)\n", ""),
        ("\t\t\t\t{syncLoader}\n", ""),
        ("\tlet syncLoader: JSX.Element | null = null\n"
         "\tif (syncStatus.type === \"waiting\") {\n"
         "\t\tsyncLoader = <div className=\"sync-status waiting\">\n"
         "\t\t\t<SyncLoader color=\"var(--primary-color)\"/>\n"
         "\t\t\tWaiting for first sync...\n"
         "\t\t</div>\n"
         "\t} else if (\n"
         "\t\tsyncStatus.type === \"erroring\"\n"
         "\t\t&& (syncStatus.error_count > 2 || (syncStatus.last_sync ?? 0) + SYNC_ERROR_HIDE_DELAY < Date.now())\n"
         "\t) {\n"
         "\t\tsyncLoader = <div className=\"sync-status errored\" title={syncStatus.error}>\n"
         "\t\t\t<SyncLoader color=\"var(--error-color)\"/>\n"
         "\t\t\tSync is failing\n"
         "\t\t</div>\n"
         "\t} else if (syncStatus.type === \"permanently-failed\") {\n"
         "\t\tsyncLoader = <div className=\"sync-status errored\" title={syncStatus.error}>\n"
         "\t\t\tSync failed permanently\n"
         "\t\t</div>\n"
         "\t}\n",
         ""),
        # the chats that this device kept are enough to go on where the person was
        ("\t\tif (client.initComplete.current) {\n\t\t\tinitHandle()\n",
         "\t\tif (client.initComplete.current || client.store.rooms.size) {\n\t\t\tinitHandle()\n"),
    ],
    # what only happened to a one-person chat (its name, its picture) is not a message of it, nor worth a date
    "web/src/ui/timeline/timelineutil.tsx": [
        ("import { HiddenEvent, getBodyType } from \"./content\"\n", "import { HiddenEvent, getBodyType, isSmallEvent } from \"./content\"\n"),
        ("\tprevEventOverride?: MemDBEvent\n", "\tprevEventOverride?: MemDBEvent\n\tdirect?: boolean\n"),
        ("\t{ prevEventOverride }: renderTimelineListParams = {},\n", "\t{ prevEventOverride, direct }: renderTimelineListParams = {},\n"),
        ("\t\t} else if (shouldHide(entry, flattenedPrefs)) {\n",
         "\t\t} else if (shouldHide(entry, flattenedPrefs) || direct && entry.type !== \"m.room.member\"\n"
         "\t\t\t&& isSmallEvent(getBodyType(entry, Boolean(entry.redacted_by && !entry.viewing_redacted)))) {\n"),
    ],
    "web/src/ui/timeline/TimelineEvent.tsx": [
        # that somebody read their own message says nothing
        ("\t\t\t&& roomCtx.store.preferences.display_read_receipts\n\t\t\t&& viewType === \"timeline\"\n",
         "\t\t\t&& roomCtx.store.preferences.display_read_receipts\n\t\t\t&& viewType === \"timeline\"\n"
         "\t\t\t&& (evt.sender === client.userID || !roomCtx.store.isDirect)\n"),
        # the assistant's answers grow while they are written: that is no edit worth telling of
        ("{(viewType !== \"edit-history\" && editEventTS) ? <div\n",
         "{(viewType !== \"edit-history\" && editEventTS && !isAssistant(evt.sender)) ? <div\n"),
        ("import ClientContext from \"../ClientContext.ts\"\n",
         "import { isAssistant } from \"../Assistant.tsx\"\nimport ClientContext from \"../ClientContext.ts\"\n"),
    ],
    "web/src/ui/timeline/TimelineView.tsx": [
        ("{renderTimelineList(\"timeline\", timeline, room.preferences)}",
         "{renderTimelineList(\"timeline\", timeline, room.preferences, { direct: room.isDirect })}"),
        ("\t\t\t&& focused\n\t\t\t&& newestEvent\n", "\t\t\t&& focused\n\t\t\t&& !room.stale\n\t\t\t&& newestEvent\n"),
        ("\t\tif (!topElem || !room.hasMoreHistory) {\n", "\t\tif (!topElem || !room.hasMoreHistory || room.stale) {\n"),
        # older messages come before their end is in sight, once somebody scrolls up
        ("\tconst [isLoadingHistory, setLoadingHistory] = useState(false)\n",
         "\tconst [isLoadingHistory, setLoadingHistory] = useState(false)\n\tconst [lookingBack, setLookingBack] = useState(false)\n"),
        ("\t\troomCtx.scrolledToBottom = timelineView.scrollTop + timelineView.clientHeight + 1 >= timelineView.scrollHeight\n",
         "\t\troomCtx.scrolledToBottom = timelineView.scrollTop + timelineView.clientHeight + 1 >= timelineView.scrollHeight\n"
         "\t\tif (!roomCtx.scrolledToBottom && !lookingBack) {\n\t\t\tsetLookingBack(true)\n\t\t}\n"),
        ("\t\t\tif (entries[0]?.isIntersecting && room.paginationRequestedForRow !== prevOldestTimelineRow.current) {\n",
         "\t\t\tif (\n\t\t\t\tentries[0]?.isIntersecting && !room.paginating\n"
         "\t\t\t\t&& room.paginationRequestedForRow !== prevOldestTimelineRow.current\n\t\t\t) {\n"),
        ("\t\t\trootMargin: \"0px\",\n", "\t\t\trootMargin: lookingBack ? \"400% 0px 0px 0px\" : \"0px\",\n"),
        ("\t}, [room, room.hasMoreHistory, loadHistory, oldestTimelineRow])\n",
         "\t}, [room, room.hasMoreHistory, room.stale, loadHistory, oldestTimelineRow, lookingBack])\n"),
    ],
    "web/src/ui/timeline/content/TextMessageBody.tsx": [
        ("import React from \"react\"\nimport { MessageEventContent } from \"@/api/types\"\n",
         "import React, { use } from \"react\"\nimport { MessageEventContent } from \"@/api/types\"\n"),
        ("import EventContentProps from \"./props.ts\"\n",
         "import { ModalCloseContext } from \"../../modal\"\n"
         "import EventContentProps from \"./props.ts\"\n"
         "import BackIcon from \"@/icons/back.svg?react\"\n\n"
         "// a mail as it was sent (HomeSuite's email part), over the chat\n"
         "const MailView = ({ src }: { src: string }) => {\n"
         "\tconst close = use(ModalCloseContext)\n"
         "\treturn <>\n"
         "\t\t<div className=\"hs-mail-bar\">\n"
         "\t\t\t<button onClick={() => close()}><BackIcon/>Kembali</button>\n"
         "\t\t\t<a href={src} target=\"_blank\" rel=\"noreferrer noopener\">Buka di tab baru</a>\n"
         "\t\t</div>\n"
         "\t\t<iframe src={src} title=\"Email\" />\n"
         "\t</>\n"
         "}\n\n"
         "function openMail(src: string) {\n"
         "\twindow.openNestableModal({\n"
         "\t\tdimmed: true,\n\t\tboxed: true,\n\t\tboxClass: \"hs-mail\",\n\t\tinnerBoxClass: \"hs-mail-inner\",\n"
         "\t\tcontent: <MailView src={src} />,\n"
         "\t})\n"
         "}\n"),
        ("\tconst spoiler = targetElem.closest?.(\"span.hicli-spoiler\")\n",
         "\tconst mail = targetElem.closest?.(\"a\")?.getAttribute(\"href\")\n"
         "\tif (mail?.startsWith(\"/hs-email/surat/\") && !evt.ctrlKey && !evt.metaKey && !evt.shiftKey) {\n"
         "\t\topenMail(mail)\n\t\tevt.preventDefault()\n\t\tevt.stopPropagation()\n\t\treturn\n\t}\n"
         "\tconst spoiler = targetElem.closest?.(\"span.hicli-spoiler\")\n"),
        ("\t\t\tdata-event-sender={eventSenderName}\n\t\t\tdangerouslySetInnerHTML={{ __html: event.local_content.sanitized_html }}\n",
         "\t\t\tdata-event-sender={eventSenderName}\n"
         "\t\t\tdangerouslySetInnerHTML={{\n"
         "\t\t\t\t__html: event.local_content.sanitized_html.replaceAll(\"\\\"https://homesuite.invalid/\", \"\\\"/\"),\n"
         "\t\t\t}}\n"),
    ],
    "web/src/ui/menu/RoomMenu.tsx": [
        ("import UnfavoriteIcon from \"@/icons/unfavorite.svg?react\"", "import UnfavoriteIcon from \"@/icons/star.svg?react\""),
        ("import FavoriteIcon from \"@/icons/favorite.svg?react\"",
         "import ArchiveIcon from \"@/icons/archive.svg?react\"\nimport FavoriteIcon from \"@/icons/star.svg?react\"\n"
         "import PinIcon from \"@/icons/pin.svg?react\"\nimport UnpinIcon from \"@/icons/unpin.svg?react\""),
        ("\t\t{showFavorite ? <TagButton\n\t\t\troom={room}\n\t\t\ttag=\"m.favourite\"\n\t\t\ttaggedElem={<><UnfavoriteIcon /> Unfavorite</>}\n\t\t\tuntaggedElem={<><FavoriteIcon /> Favorite</>}\n\t\t/> : null}",
         "\t\t<TagButton room={room} tag=\"m.favourite\" taggedElem={<><UnpinIcon /> Lepas sematan</>} untaggedElem={<><PinIcon /> Sematkan</>} />\n"
         "\t\t<TagButton room={room} tag=\"u.starred\" taggedElem={<><UnfavoriteIcon /> Hapus bintang</>} untaggedElem={<><FavoriteIcon /> Bintangi</>} />\n"
         "\t\t<TagButton room={room} tag=\"u.archived\" taggedElem={<><ArchiveIcon /> Keluarkan dari arsip</>} untaggedElem={<><ArchiveIcon /> Arsipkan</>} />"),
        ("\tconst showFavorite = client.store.preferences.pin_favorites\n", ""),
        ("RoomMenu.height = 7 * 40", "RoomMenu.height = 10 * 40"),
        ("\treturn <div className=\"context-menu room-list-menu\" style={style} ref={ref}>\n",
         "\treturn <div className=\"context-menu room-list-menu\" style={style} ref={ref}>\n"
         "\t\t<AskAssistant room={room} close={closeModal}/>\n"),
        ("import ClientContext from \"../ClientContext.ts\"\n",
         "import { AskAssistant } from \"../Assistant.tsx\"\nimport ClientContext from \"../ClientContext.ts\"\n"),
        ("\t\t{muted ? \"Unmute\" : \"Mute\"}", "\t\t{muted ? \"Bunyikan\" : \"Bisukan\"}"),
        ("\t\tMark {read ? \"unread\" : \"read\"}", "\t\t{read ? \"Tandai belum dibaca\" : \"Tandai sudah dibaca\"}"),
    ],
}

# The words people see most, in Indonesian. gomuks changing one of them stops no build: it stays English
# until this list follows.
# the program that serves the page (Go), built on each system
SERVER = {
    "pkg/gomuks/websocket.go": [
        # the page gives a sign of life every four minutes: more often would keep a phone's radio awake (hsclient.ts)
        ("\tconst RecvTimeout = 60 * time.Second\n", "\tconst RecvTimeout = 10 * time.Minute\n"),
        ("Msg(\"No data received in a minute, closing connection\")", "Msg(\"No data received for too long, closing connection\")"),
    ],
    "pkg/gomuks/push.go": [
        # "201 Created" is what push services answer when all is well
        ("\t\tzerolog.Ctx(ctx).Err(err).Str(\"endpoint\", sub.Endpoint).Msg(\"Failed to send push request\")\n"
         "\t} else if resp.StatusCode != http.StatusOK {\n",
         "\t\tzerolog.Ctx(ctx).Err(err).Str(\"endpoint\", sub.Endpoint).Msg(\"Failed to send push request\")\n"
         "\t} else if resp.StatusCode/100 != 2 {\n"),
    ],
}

WORDS = {
    "web/src/App.tsx": [
        ("\"Waiting for backend to finish initializing\"", "\"Server sedang menyiapkan chat…\""),
        ("\"Waiting for client state...\"", "\"Menyiapkan chat…\""),
        ("\"Connecting to backend...\"", "\"Menyambungkan…\""),
        ("Reconnecting to backend...", "Menyambungkan lagi…"),
    ],
    "web/src/ui/roomlist/RoomList.tsx": [
        ("placeholder=\"Search rooms\"", "placeholder=\"Cari chat\""),
        ("title=\"Create room\"", "title=\"Chat baru\""),
        ("alt=\"Profile switcher\"", "alt=\"Pengaturan\""),
    ],
    "web/src/ui/roomlist/ProfileSwitcher.tsx": [("\t\t\tSettings\n", "\t\t\tPengaturan\n")],
    "web/src/ui/composer/MessageComposer.tsx": [
        ("\"Send a message (encrypted)\" : \"Send a message\"", "\"Tulis pesan (terenkripsi)\" : \"Tulis pesan\""),
        ("title=\"Send message\"", "title=\"Kirim\""),
        ("title=\"Add emoji\"", "title=\"Emoji\""),
        ("?? \"Add sticker attachment\"", "?? \"Stiker\""), ("includeText && \"Sticker\"", "includeText && \"Stiker\""),
        ("?? \"Add gif attachment\"", "?? \"GIF\""),
        ("?? \"Add location\"", "?? \"Lokasi\""), ("includeText && \"Location\"", "includeText && \"Lokasi\""),
        ("?? \"Record voice message\"", "?? \"Pesan suara\""), ("includeText && \"Voice\"", "includeText && \"Pesan suara\""),
        ("?? \"Add file attachment\"", "?? \"Foto, video, atau berkas\""),
        ("includeText && \"File\"", "includeText && \"Foto, video, atau berkas\""),
    ],
    "web/src/ui/timeline/TimelineEvent.tsx": [
        ("(edited at {formatShortTime(editEventTS)})", "(diubah {formatShortTime(editEventTS)})"),
        ("title={`Edited at ${", "title={`Diubah ${"),
    ],
    "web/src/ui/timeline/TimelineView.tsx": [
        ("Loading history...", "Memuat pesan lama…"), ("\"Load more history\"", "\"Muat pesan lama\""),
        ("\"No more history available in this room\"", "\"Awal percakapan\""),
    ],
    "web/src/ui/timeline/content/RoomNameBody.tsx": [
        ("changed the room name from {bidiIsolate(oldName)} to {", "mengganti nama chat dari {bidiIsolate(oldName)} menjadi {"),
        ("<>set the room name to {", "<>menamai chat ini {"),
        ("\"removed the room name\"", "\"menghapus nama chat\""),
    ],
    "web/src/ui/timeline/content/RoomAvatarBody.tsx": [
        ("changed the room avatar from {makeAvatar(oldURL)} to {", "mengganti foto chat dari {makeAvatar(oldURL)} menjadi {"),
        ("<>set the room avatar to {", "<>memasang foto chat {"),
        ("\"removed the room avatar\"", "\"menghapus foto chat\""),
    ],
    "web/src/ui/timeline/content/RedactedBody.tsx": [("<div>Message deleted {", "<div>Pesan dihapus {")],
    "web/src/ui/timeline/content/MediaMessageBody.tsx": [("|| \"Show media\"", "|| \"Tampilkan\"")],
    "web/src/ui/composer/TypingNotifications.tsx": [("{typing.length} users are typing", "{typing.length} orang sedang mengetik"),
        ("{humanJoin(memberNames)} {typing.length === 1 ? \"is\" : \"are\"} typing", "{humanJoin(memberNames)} sedang mengetik")],
    "web/src/ui/menu/usePrimaryItems.tsx": [
        ("names && \"Resend\"", "names && \"Kirim ulang\""), ("title=\"Resend message\"", "title=\"Kirim ulang\""),
        ("names && \"Undo\"", "names && \"Batalkan\""), ("title=\"Undo send\"", "title=\"Batalkan\""),
        ("names && \"React\"", "names && \"Beri reaksi\""), ("names && \"Reply\"", "names && \"Balas\""),
        ("names && \"Open thread\"", "names && \"Buka utas\""), ("names && \"Edit\"", "names && \"Ubah\""),
    ],
    "web/src/ui/menu/useSecondaryItems.tsx": [
        ("names && \"Reactions\"", "names && \"Lihat reaksi\""), ("names && \"Share\"", "names && \"Bagikan\""),
        ("names && \"Unpin message\"", "names && \"Lepas sematan\""), ("names && \"Pin message\"", "names && \"Sematkan\""),
        ("names && \"Report\"", "names && \"Laporkan\""), ("names && \"Remove\"", "names && \"Hapus\""),
        ("names && \"Hide content\"", "names && \"Sembunyikan isi\""), ("names && \"View content\"", "names && \"Lihat isi\""),
        ("title=\"Remove Message\"", "title=\"Hapus pesan\""),
        ("description=\"Permanently remove the content of this event?\"", "description=\"Hapus pesan ini untuk semua orang?\""),
        ("placeholder=\"Reason for removal\"", "placeholder=\"Alasan (boleh kosong)\""),
        ("confirmButton=\"Remove\"", "confirmButton=\"Hapus\""),
    ],
    "web/src/ui/menu/RoomMenu.tsx": [
        ("<UnsetLowPriorityIcon /> Unset low priority", "<UnsetLowPriorityIcon /> Kembalikan ke atas"),
        ("<SetLowPriorityIcon /> Set low priority", "<SetLowPriorityIcon /> Taruh di bawah"),
        ("<ShareIcon /> Share", "<ShareIcon /> Bagikan"), ("<SettingsIcon /> Settings", "<SettingsIcon /> Pengaturan chat"),
        ("<DoorOpenIcon /> Leave room", "<DoorOpenIcon /> Keluar dari chat"),
    ],
    "web/src/ui/roomview/RoomViewHeader.tsx": [
        ("title=\"Pinned Messages\"", "title=\"Pesan tersemat\""), ("titles && \"Pinned Messages\"", "titles && \"Pesan tersemat\""),
        ("title=\"Room Members\"", "title=\"Anggota\""), ("titles && \"Room Members\"", "titles && \"Anggota\""),
        ("title=\"Notification Center\"", "title=\"Notifikasi\""), ("titles && \"Notification Center\"", "titles && \"Notifikasi\""),
        ("title=\"Search\"", "title=\"Cari di chat\""), ("titles && \"Search\"", "titles && \"Cari di chat\""),
        ("title=\"Room Settings\"", "title=\"Pengaturan chat\""), ("titles && \"Room Settings\"", "titles && \"Pengaturan chat\""),
    ],
    "web/src/ui/rightpanel/RightPanel.tsx": [
        ("return \"Pinned Messages\"", "return \"Pesan tersemat\""), ("return \"Notification Center\"", "return \"Notifikasi\""),
        ("return \"Room Members\"", "return \"Anggota\""),
    ],
    "web/src/util/datetime.ts": [
        ("new Intl.DateTimeFormat(\"en-GB\", { dateStyle: \"full\", timeStyle", "new Intl.DateTimeFormat(\"id-ID\", { dateStyle: \"full\", timeStyle"),
        ("new Intl.DateTimeFormat(\"en-GB\", { dateStyle: \"full\" })", "new Intl.DateTimeFormat(\"id-ID\", { dateStyle: \"full\" })"),
        ("[\"Sun\", \"Mon\", \"Tue\", \"Wed\", \"Thu\", \"Fri\", \"Sat\"]", "[\"Min\", \"Sen\", \"Sel\", \"Rab\", \"Kam\", \"Jum\", \"Sab\"]"),
        ("\"May\", \"Jun\", \"Jul\", \"Aug\", \"Sep\", \"Oct\", \"Nov\", \"Dec\"]", "\"Mei\", \"Jun\", \"Jul\", \"Agu\", \"Sep\", \"Okt\", \"Nov\", \"Des\"]"),
        ("`${monthNames[time.getMonth()]} ${time.getDate().toString().padStart(2, \"0\")}`", "`${time.getDate()} ${monthNames[time.getMonth()]}`"),
    ],
}


def apply(src, files):
    for rel, fixes in files.items():
        p = os.path.join(src, *rel.split("/"))
        with open(p, encoding="utf-8", newline="") as f:
            text = f.read()
        crlf = "\r\n" in text
        text = text.replace("\r\n", "\n")
        for old, new in fixes:
            n = text.count(old)
            if n == 0 and new and new in text:
                print(f"{rel}: already patched: {new[:50]!r}")
                continue
            if n != 1:
                sys.exit(f"{rel}: expected 1 of {old[:70]!r}, found {n}; gomuks changed, update build/gomuks/patch_gomuks.py")
            text = text.replace(old, new)
        with open(p, "w", encoding="utf-8", newline="") as f:
            f.write(text.replace("\n", "\r\n") if crlf else text)
        print(f"{rel}: patched")


def main(src):
    apply(src, FIXES)
    for rel, words in WORDS.items():
        p = os.path.join(src, *rel.split("/"))
        try:
            with open(p, encoding="utf-8", newline="") as f:
                text = f.read()
        except OSError:
            print(f"{rel}: gone, its words stay as they are")
            continue
        for old, new in words:
            if old not in text:
                print(f"{rel}: {old!r} is not there any more: left as it is")
            text = text.replace(old, new)
        with open(p, "w", encoding="utf-8", newline="") as f:
            f.write(text)
    ours = os.path.join(HERE, "..", "..", "web", "gomuks")
    shutil.copyfile(os.path.join(ours, "homesuite.css"), os.path.join(src, "web", "src", "homesuite.css"))
    shutil.copytree(os.path.join(ours, "src"), os.path.join(src, "web", "src"), dirs_exist_ok=True)
    shutil.copytree(os.path.join(ours, "web"), os.path.join(src, "web"), dirs_exist_ok=True)
    icons = os.path.join(ours, "..", "icons")
    shutil.copyfile(os.path.join(icons, "chat-512.png"), os.path.join(src, "web", "public", "gomuks.png"))
    shutil.copyfile(os.path.join(icons, "chat-maskable-512.png"), os.path.join(src, "web", "public", "gomuks-maskable.png"))
    for name, svg in (("archive", ARCHIVE_SVG), ("mail", MAIL_SVG), ("star", STAR_SVG), ("asisten", ASISTEN_SVG), ("notes", NOTES_SVG)):
        icon = os.path.join(src, "web", "src", "icons", f"{name}.svg")
        if not os.path.exists(icon):
            with open(icon, "w", encoding="utf-8") as f:
                f.write(svg)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--server":
        apply(sys.argv[2], SERVER)
    elif len(sys.argv) == 2:
        main(sys.argv[1])
    else:
        sys.exit(__doc__)
