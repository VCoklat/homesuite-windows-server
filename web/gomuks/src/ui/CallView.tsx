// The call that rings or goes on: a card at the top, so the chats below can be read and written meanwhile.
import { useEffect, useRef, useState } from "react"
import type { CallInfo } from "@/api/calls.ts"
import Client from "@/api/client.ts"
import { getRoomAvatarThumbnailURL } from "@/api/media.ts"
import { useEventAsState } from "@/util/eventdispatcher.ts"
import { isMobileDevice } from "@/util/ismobile.ts"
import CallPeople from "./CallPeople.tsx"
import AddIcon from "@/icons/person-add-call.svg?react"
import CallEndIcon from "@/icons/call-end.svg?react"
import CallIcon from "@/icons/call.svg?react"
import MicOffIcon from "@/icons/mic-off.svg?react"
import MicIcon from "@/icons/mic.svg?react"
import SpeakerIcon from "@/icons/speaker.svg?react"
import FlipIcon from "@/icons/flip-camera.svg?react"
import VideoOffIcon from "@/icons/video-off.svg?react"
import VideoIcon from "@/icons/video.svg?react"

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
	offer_failed: "WhatsApp menolak panggilannya",
	relay: "Suara WhatsApp tidak tersambung. Coba telepon lagi, atau angkat di HP.",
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
		return `Telepon ${call.video ? "video " : ""}${call.group ? "grup " : ""}masuk`
	case "connecting":
		return "Menyambungkan…"
	case "active":
		if (call.hint) {
			return call.hint
		}
		if (call.silent) {
			return "Browser menahan suaranya"
		}
		return call.away ? "Menyambungkan lagi…" : length(call.since ?? Date.now())
	case "ended":
		return REASONS[call.reason ?? ""] ?? "Telepon selesai"
	}
}

/** one picture; WhatsApp sends it as the phone was held, and says how to turn it */
const Picture = ({ track, id, name, turn = 0, own, mirrored }: {
	track: MediaStreamTrack, id?: string, name: string, turn?: number, own?: boolean, mirrored?: boolean,
}) => {
	// some phones say it wrongly: the person turns the picture, and it stays so for whoever it is
	const key = `hs-turn-${id}`
	const [more, setMore] = useState(() => id ? Number(localStorage[key]) || 0 : 0)
	const turned = () => {
		const next = (more + 1) % 4
		setMore(next)
		if (next) {
			localStorage[key] = next
		} else {
			delete localStorage[key]
		}
	}
	const video = useRef<HTMLVideoElement>(null)
	useEffect(() => {
		if (video.current) {
			video.current.srcObject = new MediaStream([track])
			video.current.play().catch(() => {})
		}
	}, [track])
	return <figure className={`turn${(turn + more) % 4}${own ? " own" : ""}${mirrored ? " mirrored" : ""}`}>
		<video ref={video} muted autoPlay playsInline/>
		<figcaption>{name}</figcaption>
		{id && <button className="turn" title="Putar gambar" onClick={turned}>Putar</button>}
	</figure>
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
	const choice = useEventAsState(client.calls.choice)
	const [small, setSmall] = useState(false)
	if (!call) {
		return choice && <CallPeople client={client} choice={choice}/>
	}
	const room = client.store.rooms.get(call.roomID)?.meta.current
	const calls = client.calls
	const over = call.state === "ended"
	const people = call.people ?? []
	const seen = over ? [] : people.filter(person => person.slot && calls.pictures[person.slot - 1])
	const pictures = !small && (seen.length > 0 || !!call.camera)
	const phone = isMobileDevice
	return <div className={`hs-call ${call.state}${pictures ? " pictures" : ""}`} role="dialog" aria-label="Telepon">
		{choice && <CallPeople client={client} choice={choice}/>}
		{pictures && <div className={`gallery of${seen.length}`}>
			{seen.map(person => <Picture
				key={person.id} id={person.id} track={calls.pictures[person.slot! - 1]} turn={person.turn}
				name={person.name || (room?.name ?? "")}
			/>)}
			{call.camera && <Picture track={call.camera} name="Anda" own mirrored={calls.mirrored}/>}
		</div>}
		{!over && call.group && call.taken && <div className="people">
			{people.map(person => <span key={person.id} className={person.here ? "here" : ""}>
				{person.name}{person.here ? "" : " (memanggil)"}
			</span>)}
		</div>}
		<img className="avatar" src={getRoomAvatarThumbnailURL(room ?? { room_id: call.roomID })} alt=""/>
		<div className="who" onClick={() => window.mainScreenContext.setActiveRoom(call.roomID)}>
			<b>{room?.name ?? "WhatsApp"}</b>
			<div className="state" role="status">{what(call)}</div>
		</div>
		<div className="buttons">
			{!over && call.taken && <>
				{(seen.length > 0 || call.camera) && <button className="small" onClick={() => setSmall(!small)}>
					{small ? "Lihat" : "Kecilkan"}</button>}
				{call.silent && <button className="hear" onClick={() => calls.hear()}>Dengarkan</button>}
				{call.speaker !== undefined && <button
					title={call.speaker ? "Pengeras suara menyala" : "Pengeras suara mati"}
					aria-pressed={call.speaker}
					className={call.speaker ? "on" : ""}
					onClick={() => calls.loud(!call.speaker)}
				><SpeakerIcon/></button>}
				<button
					title={call.muted ? "Nyalakan mikrofon" : "Bisukan mikrofon"}
					className={call.muted ? "on" : ""}
					onClick={() => calls.mute(!call.muted)}
				>{call.muted ? <MicOffIcon/> : <MicIcon/>}</button>
				{calls.canShow && <button
					title={call.camera ? "Matikan kamera" : "Nyalakan kamera"}
					className={call.camera ? "on" : ""}
					onClick={() => calls.show(!call.camera)}
				>{call.camera ? <VideoIcon/> : <VideoOffIcon/>}</button>}
				{call.camera && phone && <button title="Ganti kamera" onClick={() => calls.flip()}><FlipIcon/></button>}
				{call.state === "active" && <button
					title="Undang orang lain" onClick={() => calls.choice.emit({ roomID: call.roomID })}
				><AddIcon/></button>}
			</>}
			{!over && <button
				className="no" title={call.taken ? "Akhiri" : "Tolak"}
				onClick={() => call.taken ? calls.hangUp() : calls.decline()}
			><CallEndIcon/></button>}
			{!over && !call.taken && call.video && calls.canShow && <button
				className="yes" title="Jawab dengan video" onClick={() => calls.accept(true)}
			><VideoIcon/></button>}
			{!over && !call.taken && <button className="yes" title="Jawab" onClick={() => calls.accept()}><CallIcon/></button>}
			{over && <button className="close" onClick={() => calls.dismiss()}>Tutup</button>}
		</div>
	</div>
}

export default CallView
