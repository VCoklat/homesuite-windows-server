// In the head of a WhatsApp chat with one person, when HomeSuite can call them.
import { use, useEffect, useState } from "react"
import { RoomStateStore } from "@/api/statestore"
import { useEventAsState } from "@/util/eventdispatcher.ts"
import ClientContext from "./ClientContext.ts"
import CallIcon from "@/icons/call.svg?react"

const CallButton = ({ room }: { room: RoomStateStore }) => {
	const client = use(ClientContext)!
	const call = useEventAsState(client.calls.current)
	const [can, setCan] = useState(false)
	const person = useEventAsState(room.meta).dm_user_id?.startsWith("@whatsapp_")
	useEffect(() => {
		let here = true
		if (person) {
			client.calls.can(room.roomID).then(can => here && setCan(can))
		}
		return () => {
			here = false
		}
	}, [client, room, person])
	return can ? <button
		className="hs-call-button"
		title="Telepon WhatsApp"
		disabled={!!call && call.state !== "ended"}
		onClick={() => client.calls.start(room.roomID)}
	><CallIcon/></button> : null
}

export default CallButton
