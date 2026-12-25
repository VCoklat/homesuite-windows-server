// Once, on a phone: messages can be announced while the browser is closed.
import { useEffect, useState } from "react"
import Client from "@/api/client.ts"
import { pushState, setPush } from "@/api/push.ts"
import { isMobileDevice } from "@/util/ismobile.ts"
import CloseIcon from "@/icons/close.svg?react"

const PushOffer = ({ client }: { client: Client }) => {
	const [show, setShow] = useState(false)
	useEffect(() => {
		if (!isMobileDevice || localStorage.hs_push_offer) {
			return
		}
		pushState(client).then(state => setShow(state === "off"), () => {})
	}, [client])
	const done = () => {
		localStorage.hs_push_offer = "seen"
		setShow(false)
	}
	return show ? <div className="hs-offer">
		<span>Dapat notifikasi pesan baru walau Chat ditutup?</span>
		<button className="yes" onClick={() => {
			done()
			setPush(client, true).then(state => {
				if (state !== "on") {
					window.alert("Browser menolak. Penjelasannya ada di Pengaturan (foto profil Anda).")
				}
			}, err => console.error("Failed to turn on notifications", err))
		}}>Nyalakan</button>
		<button className="no" title="Tidak" onClick={done}><CloseIcon/></button>
	</div> : null
}

export default PushOffer
