// In the head of a WhatsApp chat or group, when HomeSuite can call there.
import { use, useEffect, useState } from "react"
import type { CallAnswer } from "@/api/calls.ts"
import { RoomStateStore } from "@/api/statestore"
import { useEventAsState } from "@/util/eventdispatcher.ts"
import ClientContext from "./ClientContext.ts"
import CallIcon from "@/icons/call.svg?react"
import VideoIcon from "@/icons/video.svg?react"

const CallButton = ({ room }: { room: RoomStateStore }) => {
	const client = use(ClientContext)!
	const call = useEventAsState(client.calls.current)
	const [answer, setAnswer] = useState<CallAnswer>({ can: false })
	const other = useEventAsState(room.meta).dm_user_id
	// a chat with one person of WhatsApp, or a group, whichever network it is on: the PC knows
	const maybe = !other || other.startsWith("@whatsapp_")
	useEffect(() => {
		let here = true
		setAnswer({ can: false })
		if (maybe) {
			client.calls.can(room.roomID).then(answer => here && setAnswer(answer))
		}
		return () => {
			here = false
		}
	}, [client, room, maybe])
	if (!answer.can) {
		return null
	}
	const busy = !!call && call.state !== "ended"
	const start = (video: boolean) => answer.group
		? client.calls.choice.emit({ roomID: room.roomID, start: { video } })
		: client.calls.start(room.roomID, video)
	return <>
		{client.calls.canShow && <button
			className="hs-call-button" title="Telepon video WhatsApp" disabled={busy} onClick={() => start(true)}
		><VideoIcon/></button>}
		<button
			className="hs-call-button" title="Telepon WhatsApp" disabled={busy} onClick={() => start(false)}
		><CallIcon/></button>
	</>
}

export default CallButton
