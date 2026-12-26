// The call that rings or goes on: a card at the top, so the chats below can be read and written meanwhile.
import { useEffect, useState } from "react"
import type { CallInfo } from "@/api/calls.ts"
import Client from "@/api/client.ts"
import { getRoomAvatarThumbnailURL } from "@/api/media.ts"
import { useEventAsState } from "@/util/eventdispatcher.ts"
import CallEndIcon from "@/icons/call-end.svg?react"
import CallIcon from "@/icons/call.svg?react"
import MicOffIcon from "@/icons/mic-off.svg?react"
import MicIcon from "@/icons/mic.svg?react"
import SpeakerIcon from "@/icons/speaker.svg?react"

const REASONS: Record<string, string> = {
	rejected: "Ditolak",
	rejected_elsewhere: "Ditolak di perangkat lain",
	declined: "Ditolak",
	accepted_elsewhere: "Diangkat di perangkat lain",
	busy: "Sedang menelepon orang lain",
	"no-answer": "Tidak diangkat",
	timeout: "Tidak diangkat",
	microphone: "Mikrofon belum diizinkan. Tekan ikon di kiri alamat halaman ini, lalu izinkan mikrofon.",
	"no-microphone": "Tidak ada mikrofon di perangkat ini",
	"not-connected": "WhatsApp sedang tidak tersambung. Coba lagi sebentar lagi.",
	"no-person": "Chat ini tidak bisa ditelepon",
	sound: "Suaranya tidak bisa tersambung ke PC",
	lost: "Sambungan ke PC terputus",
	unavailable: "PC tidak bisa dihubungi",
}

const twoDigits = (n: number) => String(n).padStart(2, "0")

function length(since: number): string {
	const seconds = Math.max(0, Math.floor((Date.now() - since) / 1000))
	const hours = Math.floor(seconds / 3600)
	return `${hours ? `${hours}:` : ""}${twoDigits(Math.floor(seconds / 60) % 60)}:${twoDigits(seconds % 60)}`
}

function what(call: CallInfo): string {
	switch (call.state) {
	case "calling":
		return "Memanggil…"
	case "ringing":
		if (!call.incoming) {
			return "Berdering…"
		}
		return call.video ? "Telepon video masuk (di sini hanya suara)" : "Telepon WhatsApp masuk"
	case "connecting":
		return "Menyambungkan…"
	case "active":
		if (call.silent) {
			return "Browser menahan suaranya"
		}
		return call.away ? "Menyambungkan lagi…" : length(call.since ?? Date.now())
	case "ended":
		return REASONS[call.reason ?? ""] ?? "Telepon selesai"
	}
}

const CallView = ({ client }: { client: Client }) => {
	const call = useEventAsState(client.calls.current)
	const [, tick] = useState(0)
	const active = call?.state === "active"
	useEffect(() => {
		if (active) {
			const timer = setInterval(() => tick(n => n + 1), 1000)
			return () => clearInterval(timer)
		}
	}, [active])
	if (!call) {
		return null
	}
	const room = client.store.rooms.get(call.roomID)?.meta.current
	const calls = client.calls
	const over = call.state === "ended"
	return <div className={`hs-call ${call.state}`} role="dialog" aria-label="Telepon">
		<img className="avatar" src={getRoomAvatarThumbnailURL(room ?? { room_id: call.roomID })} alt=""/>
		<div className="who" onClick={() => window.mainScreenContext.setActiveRoom(call.roomID)}>
			<b>{room?.name ?? "WhatsApp"}</b>
			<div className="state" role="status">{what(call)}</div>
		</div>
		<div className="buttons">
			{!over && call.taken && <>
				{call.silent && <button className="hear" onClick={() => calls.hear()}>Dengarkan</button>}
				{call.speaker !== undefined && <button
					title={call.speaker ? "Pengeras suara menyala" : "Pengeras suara mati"}
					className={call.speaker ? "on" : ""}
					onClick={() => calls.loud(!call.speaker)}
				><SpeakerIcon/></button>}
				<button
					title={call.muted ? "Nyalakan mikrofon" : "Bisukan mikrofon"}
					className={call.muted ? "on" : ""}
					onClick={() => calls.mute(!call.muted)}
				>{call.muted ? <MicOffIcon/> : <MicIcon/>}</button>
			</>}
			{!over && <button
				className="no" title={call.taken ? "Akhiri" : "Tolak"}
				onClick={() => call.taken ? calls.hangUp() : calls.decline()}
			><CallEndIcon/></button>}
			{!over && !call.taken && <button className="yes" title="Jawab" onClick={() => calls.accept()}><CallIcon/></button>}
			{over && <button className="close" onClick={() => calls.dismiss()}>Tutup</button>}
		</div>
	</div>
}

export default CallView
