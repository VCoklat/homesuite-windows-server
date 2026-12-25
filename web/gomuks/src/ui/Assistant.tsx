// HomeSuite's assistant (launcher/src/asisten) in the chat page: the way to its notes in the head of its own chat, and
// "Tanya asisten" in the menu of the other chats.
import { use } from "react"
import Client from "@/api/client.ts"
import { RoomStateStore } from "@/api/statestore"
import { UserID } from "@/api/types"
import { useEventAsState } from "@/util/eventdispatcher.ts"
import ClientContext from "./ClientContext.ts"
import MainScreenContext from "./MainScreenContext.ts"
import AssistantIcon from "@/icons/asisten.svg?react"
import NotesIcon from "@/icons/notes.svg?react"

export const isAssistant = (user?: UserID) => !!user?.startsWith("@asisten:")

/** its chat, once there is one */
const assistantRoom = (client: Client): RoomStateStore | undefined => {
	const entry = client.store.roomList.current.findLast(entry => isAssistant(entry.dm_user_id))
	return entry && client.store.rooms.get(entry.room_id)
}

/** in the head of its chat */
export const AssistantButton = ({ room }: { room: RoomStateStore }) =>
	isAssistant(useEventAsState(room.meta).dm_user_id) ? <a
		className="hs-call-button hs-notes-button"
		href="/hs-asisten/"
		title="Jadwal, tugas, ingatan, dan pengaturan"
	><NotesIcon/></a> : null

/** in the menu of a chat: its name stands in the assistant's composer already */
export const AskAssistant = ({ room, close }: { room: RoomStateStore, close: () => void }) => {
	const client = use(ClientContext)!
	const mainScreen = use(MainScreenContext)
	const its = assistantRoom(client)
	if (!its || its === room) {
		return null
	}
	return <button onClick={() => {
		close()
		const name = (room.meta.current.name ?? "").replace(/ \((WA|IG)\)$/, "")
		localStorage.setItem(`draft-${its.roomID}`, JSON.stringify({ text: `Rangkum chat ${name} minggu ini` }))
		// a chat that is open already looks at its draft only when it is opened again
		if (window.activeRoomContext?.store === its) {
			mainScreen.clearActiveRoom()
		}
		setTimeout(() => mainScreen.setActiveRoom(its.roomID), 0)
	}}><AssistantIcon /> Tanya asisten</button>
}
