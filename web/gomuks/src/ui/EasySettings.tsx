// The settings most people look for, in plain words. gomuks' own window, with all the others, is behind the last line.
import { JSX, use, useEffect, useState } from "react"
import { getAvatarThumbnailURL } from "@/api/media.ts"
import { PushState, pushState, setPush } from "@/api/push.ts"
import { usePreferences } from "@/api/statestore"
import { PreferenceContext, Preferences } from "@/api/types/preferences"
import * as warm from "@/api/warm.ts"
import { useEventAsState } from "@/util/eventdispatcher.ts"
import { getDisplayname } from "@/util/validation.ts"
import ClientContext from "./ClientContext.ts"
import { ModalCloseContext, ModalContext, NestableModalContext, modals } from "./modal"
import Toggle from "./util/Toggle.tsx"

const brave = "brave" in navigator

const PUSH_HINTS: Record<PushState, string> = {
	on: "HP tidak perlu menjaga sambungan, jadi baterainya hemat.",
	off: "Pesan baru muncul sebagai notifikasi walau browser ditutup.",
	blocked: "Diblokir untuk halaman ini. Tekan ikon di kiri alamat > Izin > Notifikasi, lalu izinkan.",
	impossible: "Perlu alamat https dengan sertifikat yang dipercaya (Tailscale atau sertifikat HomeSuite).",
}
const PUSH_REFUSED = brave
	? "Brave menolak. Buka Setelan Brave > Privasi, nyalakan \"Gunakan layanan Google untuk pesan push\", lalu coba lagi."
	: "Browser menolak. Coba lagi, atau buka Chat dengan Chrome."

interface RowProps {
	name: string
	hint?: string
	children: JSX.Element
}

const Row = ({ name, hint, children }: RowProps) => <label className="row">
	<span className="name">{name}</span>
	{hint ? <span className="hint">{hint}</span> : null}
	{children}
</label>

const EasySettings = () => {
	const client = use(ClientContext)!
	const openModal = use(ModalContext)
	const openNestableModal = use(NestableModalContext)
	const close = use(ModalCloseContext)
	const profile = useEventAsState(client.profile)
	const [push, showPush] = useState<PushState | "busy" | "refused">("off")
	usePreferences(client.store, null)
	const prefs = client.store.preferences
	useEffect(() => {
		pushState(client).then(showPush)
	}, [client])

	const onPush = (on: boolean) => {
		showPush("busy")
		setPush(client, on).then(
			now => showPush(on && now === "off" ? "refused" : now),
			err => {
				console.error("Failed to change notifications", err)
				showPush("refused")
			},
		)
	}
	const set = (context: PreferenceContext, key: keyof Preferences, value: boolean) => {
		if (context === PreferenceContext.Device) {
			(client.store.localPreferenceCache[key] as boolean) = value
		} else {
			// what was set for this device alone would win
			delete client.store.localPreferenceCache[key]
			client.rpc.setAccountData("fi.mau.gomuks.preferences", { ...client.store.serverPreferenceCache, [key]: value })
		}
	}
	const forget = async () => {
		if (!window.confirm("Hapus semua pesan dan sandi yang tersimpan di perangkat ini? Akun Chat dan pesan di PC tetap ada.")) {
			return
		}
		await warm.forgetDevice(client)
		location.replace("/hs-lupakan")
	}
	const account = PreferenceContext.Account
	const device = PreferenceContext.Device
	return <div className="hs-easy-settings">
		<div className="person">
			<img className="avatar" src={getAvatarThumbnailURL(client.userID, profile)} alt=""/>
			<div>
				<b>{getDisplayname(client.userID, profile)}</b>
				<div className="hint">{client.userID}</div>
			</div>
		</div>
		<Row
			name="Notifikasi di perangkat ini"
			hint={push === "busy" ? "Sebentar…" : push === "refused" ? PUSH_REFUSED : PUSH_HINTS[push]}
		>
			<Toggle
				checked={push === "on"}
				disabled={push === "busy" || push === "impossible"}
				onChange={evt => onPush(evt.target.checked)}
			/>
		</Row>
		<Row name="Foto langsung tampil" hint="Bila tidak, foto diunduh setelah diketuk.">
			<select value={String(client.store.localPreferenceCache.show_media_previews ?? "")} onChange={evt => {
				if (evt.target.value) {
					set(device, "show_media_previews", evt.target.value === "true")
				} else {
					delete client.store.localPreferenceCache.show_media_previews
				}
			}}>
				<option value="">Hanya di Wi-Fi</option>
				<option value="true">Selalu</option>
				<option value="false">Tidak</option>
			</select>
		</Row>
		<Row name="Tombol Enter mengirim pesan" hint="Mati: Enter membuat baris baru.">
			<Toggle checked={!prefs.ctrl_enter_send} onChange={evt => set(device, "ctrl_enter_send", !evt.target.checked)}/>
		</Row>
		<Row name="Beri tahu orang bahwa pesannya sudah saya baca">
			<Toggle checked={prefs.send_read_receipts} onChange={evt => set(account, "send_read_receipts", evt.target.checked)}/>
		</Row>
		<Row name="Beri tahu orang saat saya mengetik">
			<Toggle
				checked={prefs.send_typing_notifications}
				onChange={evt => set(account, "send_typing_notifications", evt.target.checked)}
			/>
		</Row>
		<button className="line" onClick={() => {
			close()
			openModal(modals.newChat())
		}}>Sambungkan WhatsApp, Instagram, atau email…</button>
		<button className="line" onClick={() => openNestableModal(modals.settings())}>Pengaturan lengkap…</button>
		<button className="line danger" onClick={forget}>Hapus Chat dari perangkat ini…</button>
	</div>
}

export default EasySettings
