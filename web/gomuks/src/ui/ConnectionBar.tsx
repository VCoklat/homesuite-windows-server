// A small line while there is no connection, instead of a notice over the whole page: the chats can be read and written
// meanwhile, what is written goes out by itself later (api/outbox.ts).
import { useEffect, useState } from "react"
import Client from "@/api/client.ts"
import HSClient from "@/api/hsclient.ts"
import type { SyncStatus } from "@/api/types"
import { useEventAsState } from "@/util/eventdispatcher.ts"

/** most connections are back sooner: then there is nothing to say */
const PATIENCE = 1500

/** the page's server is there, but the chat server behind it is not (yet) */
const isBehind = (sync: SyncStatus) => sync.type === "waiting" || sync.type === "permanently-failed"
	|| sync.type === "erroring" && (sync.error_count > 2 || (sync.last_sync ?? 0) + 30_000 < Date.now())

const ConnectionBar = ({ client }: { client: Client }) => {
	const conn = useEventAsState(client.rpc.connect)
	const waiting = useEventAsState(client.outbox.waiting)
	const sync = useEventAsState(client.syncStatus)
	const [late, setLate] = useState(false)
	const lost = !conn?.connected
	const behind = !lost && isBehind(sync) && client.state.current?.is_logged_in
	const trouble = lost || behind
	useEffect(() => {
		if (!trouble) {
			return
		}
		let timer: ReturnType<typeof setTimeout> | undefined
		const watch = () => {
			clearTimeout(timer)
			setLate(false)
			if (document.visibilityState !== "hidden") {
				timer = setTimeout(() => setLate(true), PATIENCE)
			}
		}
		watch()
		document.addEventListener("visibilitychange", watch)
		return () => {
			clearTimeout(timer)
			setLate(false)
			document.removeEventListener("visibilitychange", watch)
		}
	}, [trouble])
	const refused = lost && conn && !conn.reconnecting && conn.error
	if (!trouble || (!refused && !late)) {
		return null
	}
	const what = refused ? "Perlu masuk lagi"
		: behind ? sync.type === "permanently-failed" ? "Akun Chat terputus" : "Menunggu server chat…"
			: navigator.onLine ? "Menyambungkan…" : "Tidak ada internet"
	return <button
		className="hs-connection"
		title={refused ? `${conn.error}` : behind ? sync.error : "Coba sekarang"}
		onClick={() => client.rpc instanceof HSClient && client.rpc.hurry()}
	>
		<span className="dot"/>
		{what}{waiting ? ` · ${waiting} pesan menunggu` : ""}
	</button>
}

export default ConnectionBar
