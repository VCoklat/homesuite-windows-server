// Who is called in a group, or asked to join a call that goes on.
import { useEffect, useRef, useState } from "react"
import type { CallChoice, CallPerson } from "@/api/calls.ts"
import Client from "@/api/client.ts"

/** WhatsApp takes no more in one call, this side included */
const MOST = 31

/** 0812… is a number in Indonesia */
function byNumber(text: string): CallPerson | null {
	const digits = text.replace(/[\s().+-]/g, "").replace(/^00/, "").replace(/^0/, "62")
	return /^[1-9]\d{8,14}$/.test(digits) ? { id: `${digits}@s.whatsapp.net`, name: `+${digits}` } : null
}

const CallPeople = ({ client, choice }: { client: Client, choice: CallChoice }) => {
	const [people, setPeople] = useState<CallPerson[] | null>(null)
	const [failed, setFailed] = useState(false)
	const [chosen, setChosen] = useState<Set<string>>(new Set())
	const [search, setSearch] = useState("")
	const box = useRef<HTMLDialogElement>(null)
	const calls = client.calls
	const { roomID, start } = choice
	const close = () => calls.choice.emit(null)
	useEffect(() => {
		box.current?.showModal()
		let here = true
		calls.people(roomID, !start).then(list => {
			if (here) {
				setPeople(list)
				// a small group is called as a whole, as WhatsApp does it
				if (start && list.length <= 8) {
					setChosen(new Set(list.map(person => person.id)))
				}
			}
		}, () => here && setFailed(true))
		return () => {
			here = false
		}
	}, [calls, roomID, start])
	const there = new Set(calls.current.current?.people?.filter(person => person.here).map(person => person.id))
	const wanted = search.trim().toLowerCase()
	const found = (people ?? []).filter(person => !there.has(person.id)
		&& (person.name.toLowerCase().includes(wanted) || person.number?.includes(wanted.replace(/^0/, ""))))
	const number = !start && byNumber(search)
	const shown = number && !found.length ? [number] : found.slice(0, 200)
	const toggle = (person: CallPerson) => {
		if (!start) {
			calls.invite(person)
			close()
			return
		}
		const next = new Set(chosen)
		if (!next.delete(person.id) && next.size < MOST) {
			next.add(person.id)
		}
		setChosen(next)
	}
	return <dialog ref={box} className="hs-call-people" onClose={close} onClick={evt => evt.target === box.current && close()}>
		<h3>{start ? (start.video ? "Telepon video grup" : "Telepon grup") : "Undang ke panggilan"}</h3>
		<input
			type="search" value={search} onChange={evt => setSearch(evt.target.value)}
			placeholder={start ? "Cari nama" : "Cari nama, atau tulis nomor WhatsApp"}
		/>
		<div className="list">
			{shown.map(person => <label key={person.id}>
				{start
					? <input type="checkbox" checked={chosen.has(person.id)} onChange={() => toggle(person)}/>
					: <button onClick={() => toggle(person)}>Undang</button>}
				<span><b>{person.name}</b>{person.number && person.number !== person.name && <small>{person.number}</small>}</span>
			</label>)}
			{!shown.length && <p>{failed ? "Daftarnya tidak bisa diambil dari WhatsApp."
				: people ? "Tidak ada yang cocok." : "Memuat…"}</p>}
		</div>
		<div className="buttons">
			<button onClick={close}>Batal</button>
			{start && <button className="yes" disabled={!chosen.size} onClick={() => {
				close()
				calls.start(roomID, start.video, chosen.size === people?.length ? [] : [...chosen])
			}}>Telepon {chosen.size || ""}</button>}
		</div>
	</dialog>
}

export default CallPeople
