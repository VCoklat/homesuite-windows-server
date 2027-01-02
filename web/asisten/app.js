// The assistant's page: what it noted, what it remembers, which chats it reads, and which model it uses. Everything
// comes from the PC (launcher/src/asisten/page.rs); what was seen last stays on this device and is shown without a line.
const API = '/_gomuks/asisten/';
const KEEP = 'asisten-terakhir';
const $ = (s, el = document) => el.querySelector(s);
const main = $('#main'), dlg = $('#dlg');

const ICON = {
  hari: 'M4 11l8-7 8 7v9h-5v-6H9v6H4z',
  catatan: 'M8 3v4M16 3v4M4 9h16M5 5h14a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z',
  ingatan: 'M12 4a4 4 0 0 0-7 3 4 4 0 0 0-1 7 4 4 0 0 0 5 5 3 3 0 0 0 3 1zM12 4a4 4 0 0 1 7 3 4 4 0 0 1 1 7 4 4 0 0 1-5 5 3 3 0 0 1-3 1z',
  chat: 'M4 5h16v11H10l-5 4v-4H4z',
  laptop: 'M6 5h12a1 1 0 0 1 1 1v9H5V6a1 1 0 0 1 1-1zM2.5 19h19',
  atur: 'M4 7h9M17 7h3M4 17h3M11 17h9M15 4.5v5M9 14.5v5',
  next: 'M9 5l7 7-7 7',
  check: 'M5 12.5l4.5 4.5L19 7.5',
};
const NAV = [['hari', 'Hari ini'], ['catatan', 'Catatan'], ['ingatan', 'Ingatan'], ['chat', 'Chat'], ['laptop', 'Laptop'], ['atur', 'Atur']];
const KINDS = { jadwal: 'Jadwal', tugas: 'Tugas', tempat: 'Tempat', peluang: 'Lomba & peluang', kerja: 'Kerjaan' };
const ONE = { jadwal: 'jadwal', tugas: 'tugas', tempat: 'tempat', peluang: 'lomba atau peluang' };
const DAYS = ['Min', 'Sen', 'Sel', 'Rab', 'Kam', 'Jum', 'Sab'], DAYS_LONG = ['Minggu', 'Senin', 'Selasa', 'Rabu', 'Kamis', 'Jumat', 'Sabtu'];
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'Mei', 'Jun', 'Jul', 'Agu', 'Sep', 'Okt', 'Nov', 'Des'];
const MONTHS_LONG = ['Januari', 'Februari', 'Maret', 'April', 'Mei', 'Juni', 'Juli', 'Agustus', 'September', 'Oktober', 'November', 'Desember'];

/** an element: h('p', {class: 'x', onclick: f}, 'text', other) */
function h(tag, attrs, ...inside) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs ?? {})) {
    if (v == null || v === false) continue;
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k in e && k !== 'list' && typeof v !== 'string') e[k] = v;
    else e.setAttribute(k, v === true ? '' : v);
  }
  e.append(...inside.flat(9).filter((x) => x != null && x !== false));
  return e;
}
function icon(name) {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg'), p = document.createElementNS(s.namespaceURI, 'path');
  s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('aria-hidden', 'true');
  p.setAttribute('d', ICON[name]);
  s.append(p);
  return s;
}

// ------------------------------------------------------------------------------------------- days
const pad = (n) => String(n).padStart(2, '0');
const iso = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const day = (s) => { const m = /^(\d{4})-(\d\d)-(\d\d)$/.exec(s ?? ''); return m ? new Date(+m[1], m[2] - 1, +m[3]) : null; };
const today = () => day(iso(new Date()));
const apart = (d) => Math.round((d - today()) / 864e5);
const short = (d) => `${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}${d.getFullYear() === new Date().getFullYear() || apart(d) < 180 && apart(d) > 0 ? '' : ' ' + d.getFullYear()}`;
const long = (d) => `${DAYS_LONG[d.getDay()]}, ${d.getDate()} ${MONTHS_LONG[d.getMonth()]} ${d.getFullYear()}`;
function away(d) {
  const n = apart(d);
  return n === 0 ? 'hari ini' : n === 1 ? 'besok' : n === 2 ? 'lusa' : n === -1 ? 'kemarin' : n < 0 ? `${-n} hari lalu` : n < 14 ? `${n} hari lagi` : '';
}
const clock = (t) => t.replace(':', '.');
const ago = (ms) => {
  const d = new Date(ms), n = -apart(day(iso(d)));
  return n === 0 ? `${pad(d.getHours())}.${pad(d.getMinutes())}` : n === 1 ? 'kemarin' : short(d);
};
/** the day that counts for a thing */
const dayOf = (i) => day(i.kind === 'tugas' || i.kind === 'peluang' ? i.due || i.date : i.date);
const over = (i) => { const d = day(i.until_date) ?? dayOf(i); return d && apart(d) < 0; };
const byDay = (a, b) => (dayOf(a) ?? 9e15) - (dayOf(b) ?? 9e15) || (a.time ?? '').localeCompare(b.time ?? '') || b.made - a.made;

// ------------------------------------------------------------------------------------------ the PC
let D = null, off = false, state = 'memuat', find = '', showDone = false, timer;

class Problem extends Error {}
async function api(what, body) {
  let r;
  try {
    r = await fetch(API + what, body === undefined ? { cache: 'no-store' } : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  } catch {
    throw new Problem('tidak ada sambungan');
  }
  if (r.status === 401) throw new Problem('masuk');
  if (r.status === 404) throw new Problem('mati');
  if (r.status >= 500) throw new Problem('menyala');
  const v = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(v.salah ?? 'tidak berhasil');
  return v;
}

async function load(quiet) {
  clearTimeout(timer);
  let next = 60_000;
  try {
    D = await api('semua');
    off = false;
    state = '';
    try { localStorage.setItem(KEEP, JSON.stringify({ at: Date.now(), D })); } catch {}
  } catch (e) {
    if (!(e instanceof Problem)) throw e;
    state = e.message;
    if (state === 'tidak ada sambungan' || state === 'menyala') {
      try {
        const k = JSON.parse(localStorage.getItem(KEEP));
        if (k?.D && !D) D = k.D;
        off = k?.at ?? Date.now();
      } catch {}
      next = state === 'menyala' ? 3000 : 15_000;
    } else {
      D = null;
    }
  }
  if (D?.model.doing || D?.papers?.sense?.fetch.on) next = 1500;
  // somebody writes in a field: it is not taken away
  const busy = quiet && main.contains(document.activeElement) && /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement.tagName);
  if (!busy) draw(quiet);
  if (document.visibilityState === 'visible') timer = setTimeout(() => load(true), next);
}
document.addEventListener('visibilitychange', () => (document.visibilityState === 'visible' ? load(true) : clearTimeout(timer)));
addEventListener('online', () => load(true));

/** sends a change, then shows how things stand */
async function send(what, body, said) {
  try {
    const r = await api(what, body);
    if (said) toast(said);
    await load(true);
    return r;
  } catch (e) {
    toast(e instanceof Problem ? 'Perlu sambungan ke PC. Coba lagi sebentar lagi.' : e.message);
    return null;
  }
}

let toastTimer;
function toast(text, act, run) {
  const t = $('#toast');
  t.replaceChildren(...[h('span', {}, text), act && h('button', { type: 'button', onclick: () => { t.hidden = true; run(); } }, act)].filter(Boolean));
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { t.hidden = true; }, act ? 7000 : 4000);
}

// ------------------------------------------------------------------------------------------- frame
const at = () => location.hash.slice(1) || 'hari';
const part = () => (at() in KINDS ? 'catatan' : at() === 'model' ? 'atur' : NAV.some(([n]) => n === at()) ? at() : 'hari');
addEventListener('hashchange', () => { draw(); main.scrollTop = 0; if (at() === 'model') $('#model')?.scrollIntoView(); });

function draw(quiet) {
  const top = main.scrollTop;
  $('#nav').replaceChildren(...NAV.map(([n, name]) => h('button', { type: 'button', class: n, 'aria-current': (n === part() || n === 'atur' && part() === 'laptop' && !matchMedia('(min-width:860px)').matches) && 'page', onclick: () => { location.hash = n === 'catatan' ? lastKind : n; } }, h('i', {}, icon(n)), h('span', {}, name))));
  const chip = $('#chip'), m = D?.model;
  chip.hidden = !D?.owner;
  if (m) {
    const use = m.choices.find((c) => c.id === m.use), load = [m.state, m.ears.state].find((s) => s.phase === 'mengunduh' && s.size);
    chip.textContent = m.doing ? (load ? `Mengunduh AI ${Math.floor(load.got / load.size * 100)}%` : m.doing)
      : use ? `${use.name}${use.speed ? ` · ${Math.round(use.speed)} token/dtk` : ''}` : 'AI belum siap';
    chip.onclick = () => { location.hash = 'model'; };
  }
  $('#add').hidden = !D?.owner || !!off || !['hari', 'catatan', 'ingatan'].includes(part()) || at() === 'kerja';
  const view = !D ? nothing() : !D.owner ? begin() : { hari: todayView, catatan: notesView, ingatan: memoryView, chat: chatsView, laptop: laptopView, atur: settingsView }[part()]();
  main.replaceChildren(...[off && D && h('p', { class: 'warn' }, state === 'menyala' ? 'Asisten sedang menyala…' : `Tanpa sambungan ke PC. Ini keadaan terakhir (${ago(off)}); mengubah perlu sambungan.`), ...[view].flat()].filter(Boolean));
  if (quiet) main.scrollTop = top;
}

function nothing() {
  const says = {
    memuat: ['Memuat…'],
    masuk: ['Masuk dulu di Chat, lalu kembali ke sini.', h('a', { class: 'btn main', href: '/' }, 'Buka Chat')],
    mati: ['Asisten dimatikan di homesuite.env (ASISTEN_ENABLE=0), atau VH Suite belum diperbarui.'],
    menyala: ['Asisten sedang menyala…'],
  }[state] ?? ['PC tidak menjawab: mati, atau perangkat ini di luar jaringannya.'];
  return h('div', { class: 'empty' }, h('p', {}, says[0]), says[1]);
}

function begin() {
  return h('div', { class: 'card' },
    h('div', { class: 'in' }, h('p', { class: 'big' }, 'Asisten pribadi di PC Anda'),
      h('p', {}, 'Ia mencatat jadwal, tempat, lomba, dan tugas dari chat yang Anda izinkan, mengingatkan sebelum waktunya, menjawab pertanyaan, dan membuat dokumen. Chat dibaca di PC ini saja.')),
    h('div', { class: 'in' }, h('p', {}, h('b', {}, 'Mulai: '), 'buka Chat, tekan ', h('b', {}, '+'), ', lalu ', h('b', {}, 'Asisten'), '.'),
      h('a', { class: 'btn main', href: '/' }, 'Buka Chat')));
}

// ------------------------------------------------------------------------------------------- notes
let lastKind = 'jadwal';

/** a thing in a list */
function row(i, plain) {
  const d = dayOf(i), done = !!i.state, meta = [];
  const when = [];
  if (i.kind === 'jadwal' || i.kind === 'peluang' && i.date) {
    const s = day(i.date), u = day(i.until_date);
    if (s && !(plain && i.kind === 'jadwal')) when.push(short(s) + (u ? ` – ${short(u)}` : ''));
    if (i.time) when.push(clock(i.time) + (i.until_time ? `–${clock(i.until_time)}` : ''));
  }
  if (when.length) meta.push(h('b', {}, when.join(', ')));
  if (i.due) meta.push(h('b', { class: !done && over(i) && 'late' }, `batas ${short(day(i.due))}`));
  if (d && !done && !plain && away(d)) meta.push(h('span', { class: i.kind === 'tugas' && over(i) && 'late' }, away(d)));
  if (i.every) meta.push(h('span', {}, `tiap ${i.every}`));
  if (i.place && !i.title.toLowerCase().includes(i.place.toLowerCase())) meta.push(h('span', {}, i.place));
  if (i.client) meta.push(h('span', {}, i.client));
  if (i.state === 'batal' || i.state === 'hapus') meta.push(h('span', {}, i.state === 'batal' ? 'dibatalkan' : 'dihapus'));
  else if (i.source?.chat && i.source.event) meta.push(h('span', {}, `dari ${i.source.chat}`));
  const tick = h('button', {
    class: 'do', type: 'button', disabled: !!off, 'aria-label': done ? `Kembalikan: ${i.title}` : `Selesai: ${i.title}`,
    onclick: async () => {
      const to = done ? 'buka' : 'selesai';
      if (await send('catatan', { id: i.id, state: to })) toast(done ? 'Dikembalikan' : 'Selesai 👍', 'Batalkan', () => send('catatan', { id: i.id, state: done ? i.state : 'buka' }));
    },
  }, h('i', {}, done && icon('check')));
  return h('div', { class: `item${done ? ' done' : ''}` }, tick,
    h('button', { class: 'body', type: 'button', onclick: () => edit(i) }, h('span', { class: 't' }, i.title), h('span', { class: 'm' }, meta)));
}
const card = (l, plain) => h('div', { class: 'card' }, l.map((i) => row(i, plain)));

function todayView() {
  const open = D.items.filter((i) => !i.state), n = (i) => { const d = dayOf(i); return d ? apart(d) : null; };
  const on = (k) => open.filter((i) => i.kind === 'jadwal' && n(i) != null && n(i) <= k && apart(day(i.until_date) ?? dayOf(i)) >= k).sort(byDay);
  const parts = [['Hari ini', on(0), true], ['Besok', on(1), true],
    ['Seminggu ke depan', open.filter((i) => i.kind === 'jadwal' && n(i) >= 2 && n(i) <= 7).sort(byDay)],
    ['Batas waktu dekat', open.filter((i) => i.kind !== 'jadwal' && i.kind !== 'tempat' && n(i) >= 0 && n(i) <= 7).sort(byDay)],
    ['Lewat batas', open.filter((i) => i.kind === 'tugas' && n(i) != null && n(i) < 0).sort(byDay)]];
  const hour = new Date().getHours();
  const hello = hour < 11 ? 'Selamat pagi' : hour < 15 ? 'Selamat siang' : hour < 18 ? 'Selamat sore' : 'Selamat malam';
  const out = [h('p', { class: 'big' }, `${hello}${D.person ? `, ${D.person}` : ''}`), h('p', { class: 'sub' }, long(new Date()))];
  if (!D.settings.reads && !open.length) {
    out.push(h('div', { class: 'card' }, h('div', { class: 'in' }, h('p', { style: 'margin-top:0' }, 'Belum ada catatan. Asisten bisa mengisinya sendiri dari chat: pilih dulu chat mana yang boleh ia baca.'),
      h('div', { class: 'acts' }, h('a', { class: 'btn main', href: '#chat' }, 'Pilih chat'), h('a', { class: 'btn', href: '/' }, 'Tulis ke asisten')))));
    return out;
  }
  for (const [name, l, plain] of parts) {
    if (l.length) out.push(h('h2', {}, name), card(l, plain));
    else if (name === 'Hari ini') out.push(h('h2', {}, name), h('div', { class: 'card' }, h('p', { class: 'note' }, 'Tidak ada jadwal hari ini.')));
  }
  const y = iso(new Date(today() - 864e5 / 2)), work = D.work.filter((w) => w.day >= y && !w.state);
  if (work.length) out.push(h('h2', {}, 'Kerjaan'), workCard(work));
  return out;
}

/** a day's work with somebody: to be ticked off, like everything else that is noted */
function workRow(w, named) {
  const done = !!w.state, was = { client: w.client, day: w.day, text: w.text.trim().slice(0, 400) };
  const to = (state) => send('kerja', { ...was, state });
  return h('div', { class: `item work${done ? ' done' : ''}` },
    h('button', { class: 'do', type: 'button', disabled: !!off, 'aria-label': `${done ? 'Kembalikan' : 'Selesai'}: ${w.client} ${short(day(w.day))}`,
      onclick: async () => { if (await to(done ? 'buka' : 'selesai')) toast(done ? 'Dikembalikan' : 'Selesai 👍', 'Batalkan', () => to(done ? 'selesai' : 'buka')); } }, h('i', {}, done && icon('check'))),
    h('div', { class: 'body' }, h('span', { class: 'm' }, named && h('b', {}, w.client), h('span', {}, short(day(w.day)))), h('span', { class: 't' }, w.text),
      done && h('button', { class: 'btn bad', type: 'button', disabled: !!off, onclick: () => { if (confirm('Hapus ringkasan ini?')) to('hapus'); } }, 'Hapus')));
}
const workCard = (l) => h('div', { class: 'card' }, l.map((w) => workRow(w, true)));

function notesView() {
  const kind = at() in KINDS ? at() : lastKind;
  lastKind = kind;
  const open = D.items.filter((i) => !i.state), count = (k) => open.filter((i) => i.kind === k && !(k === 'jadwal' && over(i))).length;
  const chips = h('div', { class: 'chips' }, Object.entries(KINDS).map(([k, name]) => h('button', { type: 'button', 'aria-current': k === kind && 'true', onclick: () => { location.hash = k; } }, name, k !== 'kerja' && count(k) > 0 && h('small', {}, count(k)))));
  if (kind === 'kerja') {
    if (!D.work.length) return [chips, h('p', { class: 'empty' }, 'Belum ada ringkasan. Tandai sebuah chat sebagai ', h('b', {}, 'Kerja'), ' di bagian ', h('a', { href: '#chat' }, 'Chat'), ', lalu tiap hari asisten menulis satu dua kalimat tentang apa yang dibahas di sana.')];
    const by = Map.groupBy ? Map.groupBy(D.work, (w) => w.client) : D.work.reduce((m, w) => m.set(w.client, [...(m.get(w.client) ?? []), w]), new Map());
    const past = D.work.filter((w) => w.state);
    const cards = [...by].flatMap(([client, l]) => {
      const tasks = open.filter((i) => i.client === client).sort(byDay), work = l.filter((w) => !w.state);
      return tasks.length + work.length ? [h('h2', {}, client), h('div', { class: 'card' }, tasks.map((i) => row(i)), work.map((w) => workRow(w)))] : [];
    });
    return [chips, ...cards.length ? cards : [h('p', { class: 'empty' }, 'Semua kerjaan sudah selesai.')],
      ...past.length ? [h('p', {}, h('button', { class: 'btn', type: 'button', onclick: () => { showDone = !showDone; draw(true); } }, showDone ? 'Sembunyikan yang selesai' : `Yang selesai (${past.length})`)), showDone && workCard(past)].filter(Boolean) : []];
  }
  const mine = open.filter((i) => i.kind === kind), out = [chips];
  const now = mine.filter((i) => kind !== 'jadwal' || !over(i)).sort(byDay), past = kind === 'jadwal' ? mine.filter(over).sort(byDay).reverse() : [];
  if (now.length) out.push(card(now));
  else out.push(h('p', { class: 'empty' }, { jadwal: 'Tidak ada jadwal yang akan datang.', tugas: 'Tidak ada tugas.', tempat: 'Belum ada tempat. Kiriman reels atau rekomendasi tempat di chat akan muncul di sini.', peluang: 'Belum ada lomba atau peluang.' }[kind]));
  const done = D.items.filter((i) => i.kind === kind && i.state).sort((a, b) => b.changed - a.changed);
  if (past.length + done.length) {
    out.push(h('p', {}, h('button', { class: 'btn', type: 'button', onclick: () => { showDone = !showDone; draw(true); } }, showDone ? 'Sembunyikan yang lewat dan selesai' : `Yang lewat dan selesai (${past.length + done.length})`)));
    if (showDone) out.push(card([...past, ...done]));
  }
  if (kind === 'jadwal' && now.length) out.push(h('p', { class: 'note' }, h('a', { href: `${API}kalender.ics` }, 'Unduh semua jadwal'), ' untuk Google Calendar atau kalender lain (.ics).'));
  return out;
}

const field = (name, input) => h('label', { class: 'f' }, name, input);
const text = (name, value, more) => h('input', { type: 'text', name, value: value ?? '', autocomplete: 'off', ...more });
/** the address in the chat page that shows a message */
const messageURL = (s) => `/#/uri/${encodeURIComponent(`matrix:roomid/${encodeURIComponent(s.room.slice(1))}/e/${encodeURIComponent(s.event.slice(1))}`)}`;

function edit(i) {
  const fresh = !i.id;
  let kind = i.kind;
  const box = h('div'), form = h('form', { method: 'dialog' });
  const values = () => Object.fromEntries([...new FormData(form)].map(([k, v]) => [k, String(v).trim()]));
  const fields = (v) => {
    const date = (name, title) => field(title, h('input', { type: 'date', name, value: v[name] ?? '' })), time = (name, title) => field(title, h('input', { type: 'time', name, value: v[name] ?? '' }));
    const l = [field('Judul', text('title', v.title, { required: true, maxlength: 200 }))];
    if (kind === 'jadwal') {
      l.push(h('div', { class: 'two' }, date('date', 'Tanggal'), time('time', 'Jam'), date('until_date', 'Sampai tanggal'), time('until_time', 'Sampai jam')),
        h('div', { class: 'two' },
          field('Ingatkan', h('select', { name: 'exact' }, h('option', { value: '', selected: !v.exact }, `Sebelumnya (${beforeWords()})`), h('option', { value: '1', selected: !!v.exact }, 'Tepat di jam itu'))),
          field('Berulang', h('select', { name: 'every' }, [['', 'Tidak'], ['hari', 'Tiap hari'], ['minggu', 'Tiap minggu'], ['bulan', 'Tiap bulan']].map(([a, b]) => h('option', { value: a, selected: (v.every ?? '') === a }, b))))));
    }
    if (kind === 'tugas') l.push(h('div', { class: 'two' }, date('due', 'Batas waktu (boleh kosong)'), field('Klien', text('client', v.client))));
    if (kind === 'peluang') l.push(h('div', { class: 'two' }, date('due', 'Batas daftar'), date('date', 'Tanggal acara (boleh kosong)')));
    if (kind !== 'tugas') l.push(field('Tempat', text('place', v.place)));
    if (kind !== 'peluang') l.push(field(kind === 'tempat' ? 'Dengan' : 'Siapa', text('who', v.who)));
    l.push(field('Tautan', h('input', { type: 'url', name: 'link', value: v.link ?? '', autocomplete: 'off', placeholder: 'https://' })), field('Keterangan', h('textarea', { name: 'note' }, v.note ?? '')));
    box.replaceChildren(...l);
  };
  const s = i.source;
  form.append(h('h2', {}, fresh ? 'Tambah catatan' : 'Ubah catatan'),
    field('Jenis', h('select', { onchange: (e) => { const v = { ...i, ...values() }; kind = e.target.value; fields(v); } }, Object.entries(ONE).map(([k, n]) => h('option', { value: k, selected: k === kind }, n[0].toUpperCase() + n.slice(1))))), box,
    s?.text && h('p', { class: 'quote' }, h('b', {}, `${s.who === 'Saya' ? 'Anda' : s.who} di ${s.chat}, ${ago(s.at)}`), s.text),
    h('div', { class: 'links' }, s?.event && h('a', { href: messageURL(s) }, 'Buka di chat'), i.link && h('a', { href: i.link, target: '_blank', rel: 'noopener' }, 'Buka tautan'),
      i.place && h('a', { href: `https://www.google.com/maps/search/?api=1&query=${encodeURIComponent(i.place.length > 14 ? i.place : `${i.title} ${i.place}`)}`, target: '_blank', rel: 'noopener' }, 'Buka peta'),
      !fresh && dayOf(i) && h('a', { href: `${API}kalender.ics?id=${i.id}` }, 'Ke kalender HP')),
    h('div', { class: 'acts' }, !fresh && h('button', { class: 'btn bad', type: 'button', disabled: !!off, onclick: async () => { dlg.close(); if (await send('catatan', { id: i.id, state: 'hapus' })) toast('Dihapus', 'Batalkan', () => send('catatan', { id: i.id, state: i.state || 'buka' })); } }, 'Hapus'),
      h('span', { class: 'sp' }), h('button', { class: 'btn', type: 'button', onclick: () => dlg.close() }, 'Batal'), h('button', { class: 'btn main', disabled: !!off }, 'Simpan')));
  fields(i);
  form.addEventListener('submit', async (e) => {
    e.preventDefault();
    const v = values();
    const r = await send('catatan', { ...v, exact: v.exact === '1', id: i.id ?? '', kind }, fresh ? 'Ditambahkan' : 'Disimpan');
    if (r) dlg.close();
  });
  show(form, fresh && '[name=title]');
}
function show(inside, focus) {
  dlg.replaceChildren(inside);
  dlg.showModal();
  dlg.scrollTop = 0;
  // the keyboard of a phone comes only when somebody is about to write
  if (focus && matchMedia('(pointer:fine)').matches) $(focus, dlg)?.focus();
  else document.activeElement?.blur();
}
dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
$('#add').addEventListener('click', () => {
  if (part() === 'ingatan') remember({});
  else edit({ kind: at() in ONE ? at() : 'jadwal', date: part() === 'hari' ? iso(new Date()) : '' });
});

// ------------------------------------------------------------------------------------------ memory
function memoryView() {
  const l = [...D.memory].reverse().filter((m) => m.text.toLowerCase().includes(find.toLowerCase()));
  const topic = text('topik', '', { placeholder: 'Topik, misalnya dasar fotografi', 'aria-label': 'Topik untuk dipelajari' });
  const study = async (e) => { const b = e.target; b.disabled = true; b.textContent = 'Belajar…'; const r = await send('pelajaran', { topik: topic.value }); b.disabled = false; b.textContent = 'Pelajari'; if (r) toast(`${r.kept.length} catatan disimpan`); };
  const learnt = [h('h2', {}, 'Yang dipelajari dari AI online'), h('div', { class: 'card' },
    h('p', { class: 'note' }, 'Dipakai lagi kalau pertanyaannya cocok. AI online bisa keliru, jadi hapus yang salah.'),
    D.helper ? h('div', { class: 'in' }, h('div', { class: 'two', style: 'grid-template-columns:1fr auto;gap:8px' }, topic, h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: (e) => topic.value.trim() && study(e) }, 'Pelajari'))) : h('p', { class: 'note' }, 'Pilih dulu AI online yang membantu di Atur.'),
    [...(D.lessons ?? [])].reverse().slice(0, 100).map((x) => h('details', { class: 'in' }, h('summary', {}, x.about), h('p', { style: 'white-space:pre-wrap' }, x.text), h('p', { class: 'note' }, `${x.from} · ${ago(x.at)}`), h('button', { class: 'btn bad', type: 'button', disabled: !!off, onclick: () => send('pelajaran', { id: x.id }, 'Dihapus') }, 'Hapus'))))];
  const ways = [h('h2', {}, 'Cara Anda membalas'), h('div', { class: 'card' },
    h('p', { class: 'note' }, !D.settings.styles ? 'Dimatikan di Atur.' : 'Diamati dari chat pribadi yang boleh dibaca, dan dipakai waktu asisten menulis pesan untuk Anda. Bisa keliru: tekan untuk mengubah atau menghapus.'),
    [...(D.ways ?? [])].sort((a, b) => b.at - a.at).map((w) => h('div', { class: 'item nodo' }, h('button', { class: 'body', type: 'button', onclick: () => way(w) }, h('span', {}, h('b', {}, w.name), ` (${w.net})`), h('span', { class: 'm' }, h('span', {}, [w.topics && `Bahasan: ${w.topics}`, w.style && `Gaya: ${w.style}`].filter(Boolean).join(' · ')))))),
    D.settings.styles && !(D.ways ?? []).length && h('p', { class: 'note' }, 'Belum ada. Pilih dulu chat yang boleh dibaca di Chat, lalu biarkan laptop dicas sebentar.'))];
  return [h('p', { class: 'big' }, 'Yang saya ingat tentang Anda'),
    h('p', { class: 'sub' }, 'Hanya yang Anda katakan sendiri ke asisten. Tersimpan di PC ini dan ikut di backup. Tekan untuk mengubah atau menghapus.'),
    D.memory.length > 8 && h('p', {}, h('input', { type: 'search', placeholder: 'Cari', 'aria-label': 'Cari ingatan', value: find, oninput: (e) => { find = e.target.value; const v = memoryView(); main.children[3].replaceWith(v[3]); } })),
    l.length ? h('div', { class: 'card' }, l.map((m) => h('div', { class: 'item nodo' }, h('button', { class: 'body', type: 'button', onclick: () => remember(m) }, h('span', {}, m.text), h('span', { class: 'm' }, h('span', {}, `${m.from === 'kamu' ? 'Anda minta diingat' : 'dari obrolan'} · ${ago(m.at)}`)))))) : h('p', { class: 'empty' }, D.memory.length ? 'Tidak ada yang cocok.' : 'Belum ada. Tulis ke asisten: "ingat ya, aku tidak suka kopi asam".'), ...ways, ...learnt].filter(Boolean);
}
function way(w) {
  const topics = h('textarea', { name: 'topics', maxlength: 300 }, w.topics), style = h('textarea', { name: 'style', maxlength: 400 }, w.style);
  const form = h('form', { method: 'dialog', onsubmit: async (e) => { e.preventDefault(); if (await send('gaya', { id: w.room, topics: topics.value.trim(), style: style.value.trim() }, 'Disimpan')) dlg.close(); } },
    h('h2', {}, w.name), field('Yang biasa dibahas', topics), field('Cara Anda membalas', style),
    h('div', { class: 'acts' }, h('button', { class: 'btn bad', type: 'button', disabled: !!off, onclick: async () => { if (await send('gaya', { id: w.room, off: true }, 'Dihapus, dan tidak dipelajari lagi')) dlg.close(); } }, 'Hapus'),
      h('span', { class: 'sp' }), h('button', { class: 'btn', type: 'button', onclick: () => dlg.close() }, 'Batal'), h('button', { class: 'btn main', disabled: !!off }, 'Simpan')));
  show(form, 'textarea');
}
function remember(m) {
  const t = h('textarea', { name: 'text', required: true, maxlength: 400 }, m.text ?? '');
  const form = h('form', { method: 'dialog', onsubmit: async (e) => { e.preventDefault(); if (await send('ingatan', { id: m.id ?? '', text: t.value.trim() }, 'Disimpan')) dlg.close(); } },
    h('h2', {}, m.id ? 'Ubah ingatan' : 'Ingat ini'), field('Satu kalimat', t),
    h('div', { class: 'acts' }, m.id && h('button', { class: 'btn bad', type: 'button', disabled: !!off, onclick: async () => { dlg.close(); if (await send('ingatan', { id: m.id, text: '' })) toast('Dilupakan', 'Batalkan', () => send('ingatan', { text: m.text })); } }, 'Lupakan'),
      h('span', { class: 'sp' }), h('button', { class: 'btn', type: 'button', onclick: () => dlg.close() }, 'Batal'), h('button', { class: 'btn main', disabled: !!off }, 'Simpan')));
  show(form, 'textarea');
}

// ------------------------------------------------------------------------------------------- chats
const toggle = (name, on, change) => h('span', { class: 'switch' }, h('input', { type: 'checkbox', role: 'switch', 'aria-label': name, checked: !!on, disabled: !!off, onchange: (e) => change(e.target.checked) }), h('i'));

function chatsView() {
  const s = D.settings;
  const way = (v, title, about) => h('label', {}, h('input', { type: 'radio', name: 'reads', value: v, checked: s.reads === v, disabled: !!off, onchange: () => send('atur', { reads: v }) }), h('span', {}, h('b', {}, title), h('small', {}, about)));
  const out = [h('p', { class: 'big' }, 'Chat yang dibaca'), h('p', { class: 'sub' }, 'Dari chat yang dibaca, asisten mencatat jadwal, tempat, lomba, dan tugas. Dibaca oleh AI di PC ini saja, tidak pernah oleh AI online. Pengirimnya tidak diberi tahu apa pun.'),
    h('div', { class: 'card pick' }, way('', 'Tidak ada', 'Asisten hanya menjawab kalau Anda menulis kepadanya.'), way('pilihan', 'Yang saya pilih', 'Nyalakan satu per satu di bawah.'), way('semua', 'Semua chat', 'Kecuali yang Anda matikan di bawah.'))];
  if (!s.reads) return out;
  out.push(h('p', {}, h('input', { type: 'search', placeholder: 'Cari chat', 'aria-label': 'Cari chat', value: find, oninput: (e) => { find = e.target.value; main.lastChild.replaceWith(chatCard()); } })));
  function chatCard() {
    const l = D.chats.filter((c) => c.name.toLowerCase().includes(find.toLowerCase()));
    // the ones that are read first
    const reads = (c) => c.read ?? s.reads === 'semua';
    l.sort((a, b) => reads(b) - reads(a) || b.last - a.last);
    if (!l.length) return h('p', { class: 'empty' }, D.chats.length ? 'Tidak ada yang cocok.' : 'Daftar chat sedang dibaca…');
    return h('div', { class: 'card' }, l.slice(0, 300).map((c) => h('div', { class: 'row' },
      h('div', { class: 'g' }, h('b', {}, c.name), h('small', {}, [c.net || 'Matrix', c.group && 'grup', c.last && ago(c.last)].filter(Boolean).join(' · '))),
      reads(c) && h('select', { 'aria-label': `Jenis chat ${c.name}`, disabled: !!off, onchange: (e) => kindOf(c, e.target.value) }, [['', 'Biasa'], ['pasangan', 'Pasangan'], ['kerja', c.kind === 'kerja' && c.client ? `Kerja: ${c.client}` : 'Kerja']].map(([v, n]) => h('option', { value: v, selected: c.kind === v }, n))),
      toggle(`Baca ${c.name}`, reads(c), (on) => send('chat', { id: c.id, read: on })))));
  }
  out.push(h('p', { class: 'note' }, h('b', {}, 'Pasangan'), ': tempat yang ia kirim masuk ke wishlist kencan. ', h('b', {}, 'Kerja'), ': dirangkum tiap hari per klien.'), chatCard());
  return out;
}
function kindOf(c, kind) {
  if (kind !== 'kerja') return send('chat', { id: c.id, kind, client: '' });
  const t = text('client', c.client || c.name, { maxlength: 60 });
  const form = h('form', { method: 'dialog', onsubmit: async (e) => { e.preventDefault(); dlg.close(); await send('chat', { id: c.id, kind, client: t.value.trim() }, 'Disimpan'); } }, h('h2', {}, 'Chat kerja'), field('Nama klien atau proyek', t),
    h('p', { class: 'note' }, 'Beberapa chat dengan nama klien yang sama dirangkum bersama.'),
    h('div', { class: 'acts' }, h('span', { class: 'sp' }), h('button', { class: 'btn', type: 'button', onclick: () => { dlg.close(); draw(true); } }, 'Batal'), h('button', { class: 'btn main' }, 'Simpan')));
  show(form, 'input');
}

// ----------------------------------------------------------------------------------------- the PC itself
let L = null, lapAsked = 0, lapSeen = 0, lapDoing = '';
async function lookAtPC(anew) {
  lapAsked = Date.now();
  if (anew) lapDoing = 'baru';
  try {
    L = await api(anew ? 'laptop?baru' : 'laptop');
    lapSeen = Date.now();
  } catch (e) {
    if (!(e instanceof Problem)) toast(e.message);
  }
  lapDoing = '';
  if (part() === 'laptop') draw(true);
}
/** changes one thing; on Windows somebody may have to allow it on the screen of the PC */
async function onPC(body, key, said) {
  lapDoing = key;
  draw(true);
  try {
    L = await api('laptop', body);
    lapSeen = Date.now();
    if (said) toast(said);
  } catch (e) {
    toast(e instanceof Problem ? 'Perlu sambungan ke PC. Coba lagi sebentar lagi.' : e.message);
  }
  lapDoing = '';
  draw(true);
}
// the closer look takes the PC some seconds: the page is there before it
let deepSeen = null, deepAsked = 0;
async function lookCloser(anew) {
  deepAsked = Date.now();
  try {
    deepSeen = await api(anew ? 'laptop?rinci-baru' : 'laptop?rinci');
  } catch (e) {
    if (!(e instanceof Problem)) toast(e.message);
  }
  if (part() === 'laptop') draw(true);
}
const comma = (n) => String(Math.round(n * 10) / 10).replace('.', ',');
const TO = { mati: 'Matikan', manual: 'Hanya saat perlu', nyala: 'Nyalakan', otomatis: 'Nyalakan' };

// programs whose names tell nothing
const IS = { 'dwm.exe': 'Tampilan layar Windows', 'pythonw.exe': 'Program Python di latar belakang', 'python.exe': 'Program Python', 'msedgewebview2.exe': 'Mesin web Edge, dipakai aplikasi lain', 'explorer.exe': 'File Explorer dan taskbar', 'msmpeng.exe': 'Microsoft Defender', 'calc.exe': 'Kalkulator' };

function laptopView() {
  if (!off && Date.now() - lapAsked > 20_000 && !lapDoing) lookAtPC();
  if (!L) return [h('p', { class: 'big' }, 'Laptop'), h('p', { class: 'empty' }, off ? 'Perlu sambungan ke PC.' : 'Memeriksa apa saja yang jalan… beberapa detik.')];
  const f = L.facts, busy = !!lapDoing || !!off, asks = L.windows && !L.admin;
  const out = [h('p', { class: 'big' }, f.os), h('p', { class: 'sub' }, [
    f.battery && `Baterai masih ${f.battery.health}% dari waktu baru${f.battery.cycles ? `, ${f.battery.cycles} siklus` : ''}`, f.plan_name && `rencana daya: ${f.plan_name}`,
  ].filter(Boolean).join(' · '))];
  const most = Math.max(200, ...L.rows.map((r) => r.ram)), gigs = (mb) => comma(mb / 1024);
  out.push(h('h2', {}, 'Yang jalan sekarang'), h('p', { class: 'note' }, [
    L.used && L.ram && `Program memakai sekitar ${gigs(L.used)} dari ${gigs(L.ram)} GB RAM`, `dilihat ${clock(new Date(lapSeen).toTimeString().slice(0, 5))}`, 'yang sudah ditutup tidak ditampilkan',
  ].filter(Boolean).join(' · ')), h('div', { class: 'card' }, L.rows.slice(0, 8).map((r) => h('div', { class: 'use' },
    h('div', { class: 'top' }, h('span', {}, r.key === 'HomeSuite' ? 'VH Suite' : IS[r.title.toLowerCase()] ?? r.title), h('span', { class: 'note' }, `${L.timed ? `${comma(r.cpu)}% · ` : ''}${r.ram} MB`)),
    IS[r.title.toLowerCase()] && h('div', { class: 'note' }, r.title),
    r.odd && h('div', { class: 'note', style: 'color:var(--bad)' }, `Namanya seperti bagian Windows, tapi letaknya di ${r.odd}. Bisa jadi program jahat: periksa dengan Windows Security.`),
    h('i', { style: `width:${Math.max(1, Math.round(100 * r.ram / most))}%` })))));
  const can = L.advice.filter((a) => !a.told), told = L.advice.filter((a) => a.told);
  const one = (a) => h('div', { class: 'in tip' },
    h('div', { class: 'top' }, h('b', {}, a.title), a.cost && h('span', { class: 'note' }, a.cost)),
    h('div', {}, a.what, a.why && ` ${a.why}`),
    a.loses && h('div', { class: 'note' }, a.loses.startsWith('Tidak') ? a.loses : `Yang hilang: ${a.loses[0].toLowerCase()}${a.loses.slice(1)}`),
    h('div', { class: 'acts' }, !a.told && h('button', { class: 'btn', type: 'button', disabled: busy, onclick: () => onPC({ do: 'ubah', id: a.id, to: a.to }, a.id, 'Sudah. Bisa dikembalikan di bawah.') },
      lapDoing === a.id ? (asks && !a.id.startsWith('mulai:HKEY_USERS') ? 'Tekan Ya di layar laptop…' : 'Sebentar…') : a.id.startsWith('daya:') ? 'Pakai Balanced' : TO[a.to] ?? 'Ubah'),
    h('button', { class: 'btn plain', type: 'button', disabled: busy, onclick: () => onPC({ do: 'biarkan', id: a.id }, 'x') }, a.told ? 'Mengerti' : 'Biarkan')));
  const safe = can.filter((a) => a.safe), think = can.filter((a) => !a.safe);
  if (safe.length) out.push(h('h2', {}, 'Bisa dimatikan, tidak ada yang terasa hilang'), h('div', { class: 'card' }, safe.map(one)));
  if (think.length) out.push(h('h2', {}, 'Bisa dimatikan kalau tidak dipakai'), h('div', { class: 'card' }, think.map(one)));
  if (told.length) out.push(h('h2', {}, 'Perlu dilihat'), h('div', { class: 'card' }, told.map(one)));
  if (!can.length && !told.length) out.push(h('div', { class: 'card' }, h('p', { class: 'note' }, 'Tidak ada yang perlu dimatikan.')));
  else if (asks) out.push(h('p', { class: 'note' }, 'Untuk layanan, Windows meminta izin di layar laptop: tekan Ya di sana.'));
  out.push(...closerView(busy));
  if (L.starters.length) out.push(h('h2', {}, L.windows ? 'Ikut menyala bersama Windows' : 'Ikut menyala bersama desktop'), h('div', { class: 'card' }, L.starters.map((s) => h('div', { class: 'row' },
    h('div', { class: 'g' }, h('b', {}, s.title), h('small', {}, [s.keep && 'dilindungi', s.opened && `terakhir dibuka ${ago(s.opened * 1000)}`].filter(Boolean).join(' · '))),
    h('span', { class: 'switch' }, h('input', { type: 'checkbox', role: 'switch', 'aria-label': `${s.title} ikut menyala`, checked: s.on, disabled: busy || s.keep && s.on, onchange: (e) => onPC({ do: 'ubah', id: s.id, to: e.target.checked ? 'nyala' : 'mati' }, s.id) }), h('i'))))));
  if (L.changes.length) out.push(h('h2', {}, 'Yang sudah diubah'), h('div', { class: 'card' }, L.changes.map((c) => h('div', { class: 'row' },
    h('div', { class: 'g' }, h('b', {}, c.title), h('small', {}, `${ago(c.at * 1000)} · ${c.id.startsWith('daya:') ? 'rencana daya diganti' : `${c.was} → ${c.now}`}`)),
    c.undone ? h('span', { class: 'note' }, 'dikembalikan') : h('button', { class: 'btn', type: 'button', disabled: busy, onclick: () => onPC({ do: 'kembalikan', id: c.id, at: c.at }, `k${c.at}${c.id}`, 'Dikembalikan') }, lapDoing === `k${c.at}${c.id}` ? 'Sebentar…' : 'Kembalikan')))));
  out.push(h('div', { class: 'acts', style: 'margin:18px auto 0' }, h('button', { class: 'btn', type: 'button', disabled: busy, onclick: () => { lookAtPC(true); lookCloser(true); draw(true); } }, lapDoing === 'baru' ? 'Memeriksa…' : 'Periksa ulang'), h('a', { class: 'btn', href: '/' }, 'Tanya asisten')),
    h('p', { class: 'note' }, 'Pemakaian diamati di laptop ini saja. Catatan 14 hari hanya dipakai untuk memberi saran, tidak ditampilkan. Yang dibutuhkan Windows, jaringan, suara, keamanan, dan VH Suite dilindungi. Tidak ada yang berubah sebelum Anda menekan tombolnya.'));
  return out;
}

const unfolded = new Set();   // stays so when the page is drawn anew
const HEALTH = { Healthy: 'sehat', Warning: 'mulai bermasalah', Unhealthy: 'rusak' };
function closerView(busy) {
  if (!off && Date.now() - deepAsked > 60_000 && !lapDoing) lookCloser();
  const D = deepSeen;
  if (!D) return off ? [] : [h('h2', {}, 'Isi laptop'), h('div', { class: 'card' }, h('p', { class: 'note' }, 'Memeriksa perangkat, driver, dan perlindungan… beberapa detik.'))];
  const gigs = (mb) => `${comma(mb / 1024)} GB`, out = [];
  const row = (title, small, side) => h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, title), small && h('small', {}, small)), side && h('span', { class: 'note' }, side));
  if (D.warn.length) out.push(h('h2', {}, 'Perlu dilihat di perangkatnya'), h('div', { class: 'card' }, D.warn.map((w) => h('div', { class: 'in tip' },
    h('div', { class: 'top' }, h('b', {}, w.title)), h('div', {}, w.what),
    h('div', { class: 'acts' }, h('button', { class: 'btn plain', type: 'button', disabled: busy, onclick: () => { D.warn = D.warn.filter((x) => x !== w); onPC({ do: 'biarkan', id: w.id }, 'x'); } }, 'Mengerti'))))));
  const m = D.memory, sticks = D.sticks.map((s) => s.mb ? `${s.slot}: ${gigs(s.mb)} ${s.kind}${s.speed ? ` ${s.speed} MT/s` : ''}${s.maker ? `, ${s.maker}` : ''}` : `${s.slot}: kosong`).join(' · ');
  out.push(h('h2', {}, 'Isi laptop'), h('div', { class: 'card' },
    row(D.cpu || 'Prosesor', `${D.cores} inti logis`),
    D.gpus.map((g, i) => h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, g.name), h('small', {}, [g.mb && gigs(g.mb), g.driver && `driver ${g.driver}`, g.date, g.heat > 0 && `${g.heat}°C sekarang`].filter(Boolean).join(' · ')),
      D.drivers[i].what && h('small', {}, D.drivers[i].what)), D.drivers[i].at && h('a', { class: 'btn', href: D.drivers[i].at, target: '_blank', rel: 'noopener' }, 'Driver resmi'))),
    row(`RAM ${gigs(m.total)}`, sticks, `${gigs(m.free)} bebas`),
    m.limit > 0 && row('Memori yang dipesan program', `batasnya ${gigs(m.limit)}; dipegang driver ${gigs(m.drivers)}`, gigs(m.promised)),
    D.disks.map((d) => row(d.name || 'Disk', [d.kind !== 'Unspecified' && d.kind, d.size && gigs(d.size / 1048576), HEALTH[d.health] && `kondisi ${HEALTH[d.health]}`].filter(Boolean).join(' · '))),
    D.drives.map((d) => row(`Disk ${d.name}`, `dari ${gigs(d.total / 1048576)}`, `${gigs(d.free / 1048576)} bebas`)),
    D.windows && h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'File sementara'), h('small', {}, `sekitar ${gigs(D.temp)}. Pembersih Windows terbuka di layar laptop; VH Suite tidak menghapus apa pun.`)),
      h('button', { class: 'btn', type: 'button', disabled: busy, onclick: () => onPC({ do: 'bersihkan' }, 'x', 'Terbuka di layar laptop') }, 'Buka pembersih'))));
  if (!D.windows) return out;
  const g = D.guard;
  out.push(h('h2', {}, 'Perlindungan'), h('div', { class: 'card' }, g.others.length ? row(g.others.join(', '), 'antivirus yang aktif') : !g.known ? h('p', { class: 'note' }, 'Status antivirus tidak bisa dibaca.')
    : row(`Microsoft Defender ${g.on && g.live ? 'nyala' : 'mati'}`, [g.list_days != null && `daftar virus ${g.list_days ? `${g.list_days} hari lalu` : 'hari ini'}`, g.scan_days != null ? `diperiksa ${g.scan_days ? `${g.scan_days} hari lalu` : 'hari ini'}` : 'belum pernah diperiksa'].filter(Boolean).join(' · '))));
  if (D.talks.length) out.push(h('h2', {}, 'Tersambung ke jaringan'), h('p', { class: 'note' }, 'Saat ini saja, hanya sambungan TCP. Daftar ini tidak dikirim ke mana pun.'), h('div', { class: 'card' }, D.talks.slice(0, 15).map((t) => h('details', { class: 'in', open: unfolded.has(t.title), ontoggle: (e) => unfolded[e.target.open ? 'add' : 'delete'](t.title) },
    h('summary', {}, h('b', {}, t.title), ` · ${t.out ? `${t.out} ke internet` : 'tidak ke internet'}`, t.odd && h('span', { style: 'color:var(--bad)' }, ' · perlu dicek')),
    t.odd && h('div', { class: 'note' }, `Alasannya: ${t.odd.join('; ')}. Belum tentu berbahaya: periksa dengan Windows Security.`),
    t.to.length > 0 && h('div', { class: 'note' }, `Ke: ${t.to.join(', ')}`),
    t.open.length > 0 && h('div', { class: 'note' }, `Bisa dihubungi dari jaringan lewat port ${t.open.slice(0, 12).join(', ')}`)))));
  return out;
}

// ----------------------------------------------------------------------------------------- its browser
let B = null, browserAsked = 0;
async function lookAtBrowser() {
  browserAsked = Date.now();
  try { B = await api('browser'); } catch (e) { if (!(e instanceof Problem)) toast(e.message); }
  if (part() === 'atur') draw(true);
}
async function onBrowser(body, said) {
  try {
    await api('browser', body);
    if (said) toast(said);
  } catch (e) {
    toast(e instanceof Problem ? 'Perlu sambungan ke PC. Coba lagi sebentar lagi.' : e.message);
  }
  lookAtBrowser();
}
function browserCard() {
  if (!off && Date.now() - browserAsked > 55_000) lookAtBrowser();
  const name = (p) => ({ 'brave.exe': 'Brave', 'chrome.exe': 'Chrome', 'msedge.exe': 'Edge', 'vivaldi.exe': 'Vivaldi' }[p.split(/[\\/]/).pop().toLowerCase()] ?? p.split(/[\\/]/).pop());
  const path = text('path', B?.own, { placeholder: 'D:\\Brave-Origin-Portable', 'aria-label': 'Folder atau file browser' });
  return h('div', { class: 'card' },
    h('div', { class: 'in' }, h('b', {}, B ? (B.found.length ? `Dipakai: ${name(B.found[0])}` : 'Tidak ada browser yang ditemukan') : 'Browser'), B?.found[0] && h('div', { class: 'note' }, B.found[0]),
      h('div', { class: 'note' }, 'Asisten memakainya untuk halaman yang harus diklik atau diisi, dengan profil sendiri, terpisah dari browser Anda. Sebelum mengirim, membeli, atau menghapus, ia bertanya dulu di chat. Kata sandi tidak pernah ia isi.'),
      B?.found.length > 0 && h('div', { class: 'acts', style: 'margin-top:12px' }, B.shown
        ? h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => onBrowser({ do: 'tutup' }, 'Ditutup') }, 'Tutup jendelanya')
        : h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => onBrowser({ do: 'tampil' }, 'Terbuka di layar laptop') }, 'Buka jendelanya di laptop'))),
    h('div', { class: 'in' }, h('div', { class: 'note' }, 'Perlu masuk ke sebuah situs? Buka jendelanya di laptop, masuk sendiri sekali, lalu tutup. Untuk browser portabel, tulis foldernya:'),
      h('div', { class: 'two', style: 'grid-template-columns:1fr auto;gap:8px;margin-top:8px' }, path, h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => onBrowser({ do: 'pakai', path: path.value.trim() }, 'Disimpan') }, 'Pakai'))));
}

// ---------------------------------------------------------------------------------------- settings
const beforeWords = () => { const n = D.settings.before; return n ? (n % 60 ? `${n} menit` : `${n / 60} jam`) : 'malam sebelumnya'; };
const size = (n) => (n >= 1e9 ? `${(n / 1e9).toFixed(1).replace('.', ',')} GB` : `${Math.round(n / 1e6)} MB`);

// what was typed and is not saved yet stays while the page draws itself anew
let promptTyped = null;
function settingsView() {
  const s = D.settings, m = D.model, use = m.choices.find((c) => c.id === m.use);
  const out = [h('h2', {}, 'Asisten'), h('div', { class: 'card' },
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Nama panggilan Anda')), h('input', { type: 'text', 'aria-label': 'Nama panggilan', value: s.name, placeholder: 'Nama', maxlength: 40, disabled: !!off, onchange: (e) => send('atur', { name: e.target.value }, 'Disimpan') })),
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Ringkasan pagi'), h('small', {}, 'Hanya dikirim kalau ada isinya.')), s.morning && h('input', { type: 'time', 'aria-label': 'Jam ringkasan pagi', value: s.morning, disabled: !!off, onchange: (e) => e.target.value && send('atur', { morning: e.target.value }, 'Disimpan') }), toggle('Ringkasan pagi', s.morning, (on) => send('atur', { morning: on ? '06:30' : '' }))),
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Ingatkan sebelum jadwal'), h('small', {}, 'Selain malam sebelumnya, pukul 19.00.')), h('select', { 'aria-label': 'Ingatkan sebelum jadwal', disabled: !!off, onchange: (e) => send('atur', { before: +e.target.value }, 'Disimpan') }, [[0, 'Tidak'], [15, '15 menit'], [30, '30 menit'], [60, '1 jam'], [120, '2 jam'], [180, '3 jam']].map(([v, n]) => h('option', { value: String(v), selected: s.before === v }, n)))),
    s.morning && h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Yang belum dibalas'), h('small', {}, 'Di ringkasan pagi: chat dan email baru yang menunggu jawaban, dari chat yang dibaca asisten.')), toggle('Yang belum dibalas', s.waits, (on) => send('atur', { waits: on }))),
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Periksa sebelum menjawab'), h('small', {}, 'Nama, tanggal, dan angka dicocokkan dengan sumbernya. Jawaban sedikit lebih lambat.')), toggle('Periksa sebelum menjawab', s.checks, (on) => send('atur', { checks: on }))),
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Beri tahu yang dicatat'), h('small', {}, 'Pesan kecil tanpa bunyi di obrolan asisten; balas "hapus" kalau salah.')), toggle('Beri tahu yang dicatat', s.tells, (on) => send('atur', { tells: on }))),
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Saran balasan pesan masuk'), h('small', {}, 'Kalau mati, saran hanya dibuat saat Anda minta, misalnya: saran balasan untuk Rina. Kalau nyala, tiga usulan muncul sendiri untuk WhatsApp dan Instagram pribadi (bukan grup), kira-kira setengah menit setelah pesan terakhir. Syaratnya: chat itu boleh dibaca asisten, laptop sedang dicas, dan pesannya memang menunggu jawaban. Muncul di obrolan asisten; tidak ada yang terkirim tanpa Anda.')), toggle('Saran balasan pesan masuk', s.suggests, (on) => send('atur', { suggests: on }))),
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Pelajari cara saya membalas'), h('small', {}, 'Dari chat pribadi yang boleh dibaca: apa yang biasa dibahas dan gaya Anda ke tiap orang, supaya pesan yang ditulis asisten terdengar seperti Anda. Dikerjakan di laptop ini saat dicas dan sedang senggang. Lihat dan hapus di Ingatan.')), toggle('Pelajari cara saya membalas', s.styles, (on) => send('atur', { styles: on }))),
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Tanda di pesan WhatsApp'), h('small', {}, 'Di bawah setiap pesan WhatsApp yang dikirim asisten tertulis: dikirim oleh VHAI assistant.')), toggle('Tanda di pesan WhatsApp', s.signs, (on) => send('atur', { signs: on }))),
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Berpikir dulu'), h('small', {}, 'Untuk model E2B dan model lain yang menulis 35 token/detik ke atas saat laptop dicas: menimbang sebentar sebelum menjawab dan sebelum mencatat dari chat. Lebih teliti, tapi jawaban datang beberapa detik lebih lama.')), toggle('Berpikir dulu', s.thinks, (on) => send('atur', { thinks: on }))),
    h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Buka foto, suara, dan video'), h('small', {}, 'Di chat yang dibaca: poster acara, pesan suara, reels. Kalau mati, hanya tulisannya yang dibaca.')), toggle('Buka foto, suara, dan video', s.opens, (on) => send('atur', { opens: on }))),
    h('a', { class: 'row', href: '#laptop' }, h('div', { class: 'g' }, h('b', {}, 'Periksa laptop'), h('small', {}, 'Apa yang jalan, berapa yang dipakai, dan apa yang bisa dimatikan.')), icon('next')))];
  // the person's own words to the model
  const own = h('textarea', { rows: '5', maxlength: '4000', disabled: !!off, 'aria-label': 'System prompt', placeholder: 'Contoh: Jawab singkat dalam poin. Panggil aku Mas. Kalau soal kode, sertakan contohnya.', oninput: (e) => { promptTyped = e.target.value; } }, promptTyped ?? s.prompt ?? '');
  out.push(h('h2', {}, 'System prompt'), h('div', { class: 'card' }, h('div', { class: 'in' },
    h('div', { class: 'note' }, 'Petunjuk Anda untuk asisten: gaya, peran, cara menjawab. Berlaku mulai pesan berikutnya di semua obrolan, juga di grup dan AI online, jadi jangan tulis rahasia di sini. Kosongkan untuk kembali seperti semula.'),
    h('div', { style: 'margin-top:8px' }, own),
    h('div', { class: 'acts', style: 'margin-top:12px' }, h('button', { class: 'btn main', type: 'button', disabled: !!off, onclick: async () => { const t = own.value; promptTyped = null; if (!await send('atur', { prompt: t }, 'Disimpan')) promptTyped = t; } }, 'Simpan')))));
  // the model on this PC
  const busy = !!m.doing, hearing = busy && m.ears.state.phase === 'mengunduh', st = hearing ? m.ears.state : m.state;
  out.push(h('h2', { id: 'model' }, 'AI di laptop ini'));
  const rows = [];
  if (!m.there) rows.push(h('p', {}, 'Mesin AI (bin\\llama) tidak ada di folder HomeSuite. Jalankan Update.cmd sekali lagi. Tanpa itu pengingat, jadwal, dan ingatan tetap jalan, dan AI online tetap bisa dipakai.'));
  else if (busy) {
    const got = st.phase === 'mengunduh' && st.size;
    // what is used already goes on meanwhile
    if (use && hearing) rows.push(h('div', { class: 'in' }, h('b', {}, `Dipakai: ${use.name}`), h('div', { class: 'note' }, m.state.device ? `di ${m.state.device}` : 'menyala saat dibutuhkan')));
    rows.push(h('div', { class: 'in' }, h('b', {}, m.doing), got && h('span', { class: 'note' }, ` ${size(st.got)} dari ${size(st.size)}`), h('progress', got ? { max: st.size, value: st.got } : {}),
      got && h('button', { class: 'btn bad', type: 'button', onclick: () => send('model', { do: 'berhenti' }) }, 'Hentikan')));
  } else {
    rows.push(h('div', { class: 'in' }, use ? [h('b', {}, `Dipakai: ${use.name}`), h('div', { class: 'note' }, [use.speed && `${String(use.speed).replace('.', ',')} token per detik`, st.device && `di ${st.device}`].filter(Boolean).join(' ') || 'menyala saat dibutuhkan')] : h('span', {}, 'Belum ada model. Asisten bisa mencari sendiri yang paling pintar dan masih cepat (15 token per detik atau lebih) di laptop ini. Unduhannya beberapa GB, sekali saja.'),
      m.down && h('div', { class: 'note', role: 'status', style: 'color:var(--bad)' }, 'AI-nya berhenti. Tekan "Jalankan ulang AI", atau tulis pesan di obrolan: ia menyala lagi sendiri.'),
      st.why && h('div', { class: 'note', style: 'color:var(--bad)' }, st.why),
      m.state.no_card && h('div', { class: 'note' }, `Kartu grafis tidak dipakai (${m.state.no_card}), jadi lebih lambat. Sesudah memperbarui driver kartu grafis, tekan "Pilihkan otomatis" untuk mencobanya lagi.`),
      h('div', { class: 'acts', style: 'margin-top:12px' }, use && h('button', { class: `btn${m.down ? ' main' : ''}`, type: 'button', disabled: !!off, onclick: async (e) => { const b = e.target; b.disabled = true; b.textContent = 'Menjalankan ulang…'; const r = await send('model', { do: 'ulang' }); if (r) toast(r.said); b.disabled = false; b.textContent = 'Jalankan ulang AI'; } }, 'Jalankan ulang AI'), use?.ways > 1 && !m.state.no_card && h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => send('model', { do: 'pakai', id: use.id }, 'Baik, saya coba beberapa setelan. Bisa belasan menit.') }, 'Cari setelan tercepat'), use && !(use.ways > 1) && !m.state.no_card && !m.cuda && h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => send('model', { do: 'percepat' }, 'Baik, saya coba beberapa setelan. Beberapa menit.') }, 'Cari setelan tercepat'), h('button', { class: `btn${use ? '' : ' main'}`, type: 'button', disabled: !!off, onclick: () => send('model', { do: 'cari' }, 'Baik, saya periksa laptopnya.') }, 'Pilihkan otomatis')),
      m.state.trials?.length > 0 && h('details', { style: 'margin-top:10px' }, h('summary', { class: 'note' }, 'Hasil ukur terakhir di laptop ini'), m.state.trials.map((t) => h('div', { class: 'note' }, t)))));
    if (use && m.cuda) rows.push(h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Percepat kartu NVIDIA lama ini'), h('small', {}, `Mesin CUDA biasanya membaca pertanyaan jauh lebih cepat di kartu seperti ini. Unduh ${size(m.cuda)}, sekali saja, lalu diukur di laptop Anda. Kalau ternyata tidak lebih cepat, dihapus lagi dan tetap memakai Vulkan.`)),
      h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => send('model', { do: 'percepat', cuda: true }, 'Baik, saya unduh lalu ukur. Bisa belasan menit.') }, 'Unduh dan ukur')));
  }
  for (const c of m.there ? m.choices : []) {
    rows.push(h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, c.name), h('small', {}, [c.about, c.size && size(c.size), c.speed && `${String(c.speed).replace('.', ',')} token/dtk di sini`].filter(Boolean).join(' · '))),
      c.here && !c.own && c.id !== m.use && h('button', { class: 'btn bad', type: 'button', disabled: busy || !!off, onclick: () => send('model', { do: 'hapus', id: c.id }, 'Dihapus dari laptop') }, 'Hapus'),
      c.id === m.use ? h('span', { class: 'note' }, 'dipakai') : h('button', { class: 'btn', type: 'button', disabled: busy || !!off, onclick: () => send('model', { do: 'pakai', id: c.id }) }, c.here ? 'Pakai' : 'Unduh')));
  }
  if (m.there) {
    rows.push(h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Pendengaran'), h('small', {}, m.ears.there ? `Pesan suara dan suara di video menjadi tulisan, oleh ${m.ears.name} di laptop ini.` : m.ears.own ? 'Model yang dipakai bisa mendengar sendiri.' : `Belum dipasang. Pesan suara dan suara di video menjadi tulisan, di laptop ini (${m.ears.name}, ${size(m.ears.size)}, sekali saja).`)),
      m.ears.there ? h('button', { class: 'btn bad', type: 'button', disabled: busy || !!off, onclick: () => send('model', { do: 'tuli' }, 'Dihapus dari laptop') }, 'Hapus') : !m.ears.own && h('button', { class: 'btn', type: 'button', disabled: busy || !!off, onclick: () => send('model', { do: 'dengar' }) }, 'Unduh')));
  }
  if (m.there) {
    const path = text('path', m.models, { placeholder: 'D:\\Model', 'aria-label': 'Folder model sendiri' });
    const use = async () => { const r = await send('model', { do: 'folder', path: path.value }); if (r) toast(r.found ? `${r.found} model ditemukan${r.found > 1 ? '. Tekan "Pakai" di model yang Anda mau' : ''}` : 'Folder tidak dipakai lagi'); };
    rows.push(h('div', { class: 'in' }, h('b', {}, 'Model yang Anda unduh sendiri'), h('div', { class: 'note' }, 'Tulis folder di PC ini yang berisi file .gguf (subfolder ikut dicari), atau satu file .gguf. Filenya dipakai di tempatnya, tidak disalin.'),
      h('div', { class: 'two', style: 'grid-template-columns:1fr auto;gap:8px;margin-top:8px' }, path, h('button', { class: 'btn', type: 'button', disabled: busy || !!off, onclick: use }, 'Cari'))));
  }
  out.push(h('div', { class: 'card' }, rows), m.battery && h('p', { class: 'note' }, 'Laptop sedang memakai baterai: chat dibaca nanti, waktu dicas. Pertanyaan tetap dijawab.'), m.there && h('p', { class: 'note' }, 'Hanya format .gguf yang jalan, bukan .safetensors. Bisa juga ditaruh di ', h('code', {}, m.folder), '. File mmproj di sebelahnya membuat model bisa melihat gambar.'));
  out.push(h('h2', {}, 'Browser untuk asisten'), browserCard());
  // services on the internet
  const helps = D.online.find((o) => o.id === D.helper);
  out.push(h('h2', {}, 'AI online'), h('div', { class: 'card' },
    h('p', { class: 'note' }, 'AI online bisa membantu AI di laptop ini: mencari di Google dan menjawab yang sulit. Yang dikirim hanya kata yang dicari, pertanyaan umum Anda, dan pertanyaan yang menyambungnya. Pertanyaan tentang chat, jadwal, catatan, dan diri Anda dijawab di laptop ini. Obrolan utuh hanya ke sana kalau Anda alihkan dengan /online. Jawabannya ditandai ☁.'),
    D.online.length > 0 && h('div', { class: 'in' }, field('Yang membantu AI lokal', h('select', { disabled: !!off, onchange: (e) => send('bantuan', { helper: e.target.value }, 'Disimpan') }, h('option', { value: '', selected: !helps }, 'Tidak ada'), D.online.map((o) => h('option', { value: o.id, selected: o.id === D.helper }, o.name))))),
    helps && h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Pertanyaan umum dijawab AI online'), h('small', {}, 'Jawabannya diberikan apa adanya, tidak ditulis ulang oleh AI kecil di laptop. Kalau mati, AI online hanya ditanya saat AI lokal ragu.')), toggle('Pertanyaan umum dijawab AI online', D.direct, (on) => send('bantuan', { direct: on }))),
    helps && h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Mencari di web lewat AI online'), h('small', {}, helps.searches ? 'Google AI Studio mencari dengan Google. Kalau gagal atau jatahnya habis, dipakai pencarian biasa.' : `${helps.name} tidak bisa mencari di web. Pakai Google AI Studio atau OpenRouter.`)), toggle('Mencari di web lewat AI online', D.web_online && helps.searches, (on) => send('bantuan', { web: on }))),
    helps?.searches && D.web_online && D.no_search && h('div', { class: 'in' }, h('p', { class: 'note', role: 'status' }, h('b', {}, `${helps.name} menolak pencarian terakhir, jadi dipakai mesin pencari VH Suite. `), D.no_search)),
    helps && h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Simpan yang dipelajari'), h('small', {}, 'Jawaban AI online untuk soal sulit disimpan di PC ini dan dipakai lagi. Daftarnya di Ingatan.')), toggle('Simpan yang dipelajari', D.learns, (on) => send('bantuan', { learns: on }))),
    D.online.map((o) => h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, o.name), h('small', {}, `${o.model} · ${o.knows ? 'boleh melihat catatan dan ingatan' : 'tidak tahu catatan dan ingatan'}`)), h('button', { class: 'btn', type: 'button', onclick: () => online(o) }, 'Ubah'), h('button', { class: 'btn bad', type: 'button', disabled: !!off, onclick: () => { if (confirm(`Hapus ${o.name}? Kunci API-nya ikut terhapus dari PC ini.`)) send('online', { id: o.id, hapus: true }, 'Dihapus'); } }, 'Hapus'))),
    h('div', { class: 'in' }, h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => online({}) }, '+ Tambah AI online'))));
  out.push(h('h2', { id: 'layanan' }, 'Layanan tersambung'), h('div', { class: 'card' },
    h('p', { class: 'note' }, 'Canva, Notion, dan layanan lain yang punya server MCP. Sebut namanya di obrolan, misalnya "cari desain undangan di Canva". Yang mengubah sesuatu di sana selalu ditanyakan dulu.'),
    (D.links ?? []).map((l) => h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, l.name), h('small', {}, `${l.tools} alat · ${new URL(l.url).host}`)), h('button', { class: 'btn', type: 'button', onclick: () => link(l) }, 'Ubah'), toggle(l.name, !l.off, (on) => send('koneksi', { do: 'nyala', id: l.id, on })))),
    h('div', { class: 'in' }, h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => link({}) }, '+ Sambungkan layanan'))));
  const folder = text('skill', '', { placeholder: 'D:\\Skill\\laporan atau laporan.zip', 'aria-label': 'Folder atau file skill' });
  const put = async (what) => { const r = await send('skill', what); if (r) toast(`Terpasang: ${r.names.join(', ')}`); };
  const file = h('input', { type: 'file', accept: '.zip,.skill,.md', hidden: true, onchange: (e) => {
    const f = e.target.files[0];
    if (!f) return;
    if (f.size > 20 << 20) { toast('Paling besar 20 MB'); return; }
    const r = new FileReader();
    r.onload = () => put({ do: 'file', data: r.result.split(',')[1] ?? '' });
    r.readAsDataURL(f);
  } });
  // folders with documents of one's own
  const where = text('dokumen', '', { placeholder: 'D:\\Kuliah\\Jurnal', 'aria-label': 'Folder dokumen' }), P = D.papers ?? { files: 0, bad: [], left: 0 }, M = P.sense, mb = (n) => `${Math.round(n / 1e6)} MB`;
  out.push(h('h2', { id: 'dokumen' }, 'Dokumen saya'), h('div', { class: 'card' },
    h('p', { class: 'note' }, 'Folder di PC ini berisi jurnal, tesis, materi, atau catatan (PDF, Word, PowerPoint, Excel, teks). Tanyakan isinya di obrolan, misalnya "menurut jurnal saya, berapa ukuran eksosom?". Jawabannya menyebut file dan halamannya. Filenya hanya dibaca, di tempatnya.'),
    (s.papers ?? []).map((f) => h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, f)), h('button', { class: 'btn bad', type: 'button', disabled: !!off, onclick: () => send('dokumen', { do: 'hapus', path: f }, 'Folder tidak dipakai lagi') }, 'Lepas'))),
    (s.papers ?? []).length > 0 && h('p', { class: 'note' }, P.left ? `Sedang dibaca: ${P.left} file lagi` : `${P.files} dokumen siap ditanya`,
      P.bad.length > 0 && h('details', {}, h('summary', {}, `${P.bad.length} tidak bisa dibaca`), P.bad.map((b) => h('div', {}, `${b.name}: ${b.why}`)))),
    M && (s.papers ?? []).length > 0 && h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, 'Cari lintas bahasa'), h('small', {}, M.fetch.on ? `Mengunduh: ${mb(M.fetch.got)} dari ${mb(M.size)}` : s.meanings && M.there ? 'Menyala. Dokumen berbahasa Inggris ikut dicari berdasarkan maknanya.' : s.meanings && M.fetch.why ? `Belum bisa diunduh: ${M.fetch.why}. Matikan lalu nyalakan untuk mencoba lagi.` : `Pertanyaan bahasa Indonesia juga menemukan jurnal bahasa Inggris yang maknanya sama. Mengunduh ${mb(M.size)} sekali. Semuanya tetap di PC ini.`)), toggle('Cari lintas bahasa', s.meanings, (on) => send('dokumen', { do: 'makna', on }, on ? 'Menyala. Modelnya disiapkan.' : 'Dimatikan'))),
    h('div', { class: 'in' }, h('div', { class: 'two', style: 'grid-template-columns:1fr auto;gap:8px' }, where, h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => where.value.trim() && send('dokumen', { do: 'tambah', path: where.value }, 'Ditambahkan. Isinya mulai dibaca.') }, 'Tambah')))));
  out.push(h('h2', { id: 'skill' }, 'Skill'), h('div', { class: 'card' },
    h('p', { class: 'note' }, 'Panduan kerja berisi SKILL.md, format yang sama dengan skill Claude. Asisten membacanya kalau pekerjaannya cocok, atau tulis "pakai skill" dan namanya. Skrip di dalamnya tidak dijalankan. Pasang hanya dari sumber yang Anda percaya.'),
    (D.skills ?? []).filter((k) => k.ours).map((k) => h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, k.name), h('small', {}, `${k.about} · bawaan`)), toggle(k.name, k.on, (on) => send('skill', { do: 'nyala', id: k.name, on })))),
    (D.skills ?? []).filter((k) => !k.ours).map((k) => h('div', { class: 'row' }, h('div', { class: 'g' }, h('b', {}, k.name), h('small', {}, k.about.length > 160 ? `${k.about.slice(0, 160)}…` : k.about)), h('button', { class: 'btn bad', type: 'button', disabled: !!off, onclick: () => { if (confirm(`Hapus skill ${k.name}?`)) send('skill', { do: 'hapus', id: k.id }, 'Dihapus'); } }, 'Hapus'))),
    h('div', { class: 'in' }, file, h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => file.click() }, 'Pilih file (.zip, .skill, .md)'),
      h('div', { class: 'two', style: 'grid-template-columns:1fr auto;gap:8px;margin-top:12px' }, folder, h('button', { class: 'btn', type: 'button', disabled: !!off, onclick: () => folder.value.trim() && put({ do: 'folder', path: folder.value }) }, 'Pasang')))));
  return out.filter(Boolean);
}

const PLACES = [
  { name: 'Canva', url: 'https://mcp.canva.com/mcp', help: 'Kalau Canva menolak HomeSuite: buat aplikasi di canva.com/developers/apps, buka Outside Canva, nyalakan Canva MCP, tambahkan Redirect URL di bawah, lalu isi Client ID dan Client Secret dengan alamat https://api.canva.com/connect/v1/mcp.' },
  { name: 'Notion', url: 'https://mcp.notion.com/mcp' },
  { name: 'Linear', url: 'https://mcp.linear.app/mcp' },
  { name: '', url: '', help: 'Alamat server MCP jarak jauh, diawali https://.' },
];
function link(l) {
  const url = h('input', { type: 'url', name: 'url', required: true, value: l.url ?? PLACES[0].url }), name = text('name', l.name ?? PLACES[0].name, { required: true });
  const about = h('p', { class: 'note' }), next = h('div', {});
  const pick = (p) => { about.textContent = p?.help ?? ''; };
  pick(PLACES.find((p) => p.url === url.value) ?? PLACES[0]);
  const go = h('button', { class: 'btn main', disabled: !!off }, 'Sambungkan');
  const paste = text('balik', '', { placeholder: `${D.back}?code=…`, 'aria-label': 'Alamat sesudah masuk' });
  const form = h('form', { method: 'dialog', autocomplete: 'off', onsubmit: async (e) => {
    e.preventDefault();
    go.disabled = true;
    const v = Object.fromEntries(new FormData(form));
    const r = await send('koneksi', { do: 'tambah', id: l.id ?? '', name: v.name, url: v.url, client: v.client, secret: v.secret, key: v.key });
    go.disabled = false;
    if (r?.ready) { dlg.close(); toast(`Tersambung (${r.tools} alat)`); }
    // the address comes from the service: only a web page is opened
    if (r?.open && /^https?:\/\//.test(r.open)) next.replaceChildren(h('p', {}, h('a', { class: 'btn main', href: r.open, target: '_blank', rel: 'noopener noreferrer' }, `Masuk ke ${v.name}`)),
      h('p', { class: 'note' }, 'Buka di browser PC VH Suite, lalu tutup jendela ini sesudah tertulis tersambung. Dari HP atau PC lain, halaman terakhirnya tidak akan terbuka: salin alamatnya ke sini.'),
      h('div', { class: 'two', style: 'grid-template-columns:1fr auto;gap:8px' }, paste, h('button', { class: 'btn', type: 'button', onclick: async () => { const x = await send('koneksi', { do: 'kode', path: paste.value }); if (x) { dlg.close(); toast(x.said); } } }, 'Kirim')));
  } }, h('h2', {}, l.id ? 'Sambungkan ulang' : 'Sambungkan layanan'),
    !l.id && field('Layanan', h('select', { onchange: (e) => { const p = PLACES[e.target.value]; url.value = p.url; name.value = p.name; pick(p); } }, PLACES.map((p, n) => h('option', { value: String(n) }, p.name || 'Lainnya (server MCP)')))),
    field('Nama', name), field('Alamat', url), about,
    h('details', {}, h('summary', {}, 'Client ID atau kunci (hanya kalau diminta)'), field('Client ID', text('client', '', { placeholder: l.client ? 'tersimpan' : '' })), field('Client Secret', h('input', { type: 'password', name: 'secret', autocomplete: 'off' })), field('Atau kunci akses langsung', h('input', { type: 'password', name: 'key', autocomplete: 'off' })), h('p', { class: 'note' }, 'Redirect URL: ', h('code', {}, D.back))),
    next,
    h('div', { class: 'acts' }, l.id && h('button', { class: 'btn bad', type: 'button', onclick: () => { dlg.close(); send('koneksi', { do: 'hapus', id: l.id }, 'Dilepas'); } }, 'Lepas'), h('span', { class: 'sp' }), h('button', { class: 'btn', type: 'button', onclick: () => { dlg.close(); load(true); } }, 'Tutup'), go));
  show(form);
}

const SERVICES = [
  { name: 'Google AI Studio', url: 'https://generativelanguage.googleapis.com/v1beta/openai', model: 'gemini-helium, gemma-4-31b-it', keys: 'https://aistudio.google.com/apikey' },
  { name: 'OpenRouter', url: 'https://openrouter.ai/api/v1', model: 'google/gemma-4-26b-a4b-it:free', keys: 'https://openrouter.ai/settings/keys' },
  { name: 'Groq', url: 'https://api.groq.com/openai/v1', model: '', keys: 'https://console.groq.com/keys' },
  { name: 'Lainnya (format OpenAI)', url: '', model: '' },
];
function online(o) {
  const url = h('input', { type: 'url', name: 'url', required: true, value: o.url ?? SERVICES[0].url }), model = text('model', o.model ?? SERVICES[0].model, { required: true }), name = text('name', o.name ?? SERVICES[0].name);
  const where = h('p', { class: 'note' });
  const pick = (s) => { where.replaceChildren(...(s?.keys ? ['Kunci API dibuat di ', h('a', { href: s.keys, target: '_blank', rel: 'noopener' }, new URL(s.keys).host), '.'] : [])); };
  pick(SERVICES.find((s) => s.url === url.value));
  const go = h('button', { class: 'btn main', disabled: !!off }, 'Simpan dan coba');
  const form = h('form', { method: 'dialog', autocomplete: 'off', onsubmit: async (e) => {
    e.preventDefault();
    go.disabled = true;
    go.textContent = 'Mencoba…';
    const v = Object.fromEntries(new FormData(form));
    const r = await send('online', { id: o.id ?? '', url: v.url, model: v.model, name: v.name, key: v.kunci, knows: v.knows === 'on', helps: v.helps === 'on' }, 'Tersambung');
    go.disabled = false;
    go.textContent = 'Simpan dan coba';
    if (r) dlg.close();
  } }, h('h2', {}, o.id ? 'Ubah AI online' : 'Tambah AI online'),
    !o.id && field('Layanan', h('select', { onchange: (e) => { const s = SERVICES[e.target.value]; url.value = s.url; model.value = s.model; name.value = s.url ? s.name : ''; pick(s); } }, SERVICES.map((s, n) => h('option', { value: String(n) }, s.name)))),
    field('Alamat', url), field('Model', model), h('p', { class: 'note' }, 'Boleh beberapa, dipisah koma. Kalau yang pertama gagal atau jatahnya habis, dicoba yang berikutnya.'), field('Kunci API', h('input', { type: 'password', name: 'kunci', autocomplete: 'off', placeholder: o.key ? 'tersimpan; isi hanya untuk mengganti' : '' })), where, field('Nama', name),
    h('div', { class: 'row', style: 'padding:14px 0 0' }, h('div', { class: 'g' }, h('b', {}, 'Boleh melihat catatan dan ingatan'), h('small', {}, 'Kalau mati, ia hanya melihat obrolan itu sendiri. Layanan gratis bisa memakai isi obrolan untuk melatih modelnya, jadi jangan dipakai untuk hal rahasia.')), h('span', { class: 'switch' }, h('input', { type: 'checkbox', role: 'switch', name: 'knows', 'aria-label': 'Boleh melihat catatan dan ingatan', checked: !!o.knows }), h('i'))),
    h('div', { class: 'row', style: 'padding:14px 0 0' }, h('div', { class: 'g' }, h('b', {}, 'Membantu AI lokal'), h('small', {}, 'AI lokal mencari di web lewat ia dan bertanya kepadanya kalau soalnya sulit.')), h('span', { class: 'switch' }, h('input', { type: 'checkbox', role: 'switch', name: 'helps', 'aria-label': 'Membantu AI lokal', checked: o.id ? D.helper === o.id : !D.helper }), h('i'))),
    h('div', { class: 'acts' }, o.id && h('button', { class: 'btn bad', type: 'button', disabled: !!off, onclick: () => { dlg.close(); send('online', { id: o.id, hapus: true }, 'Dihapus'); } }, 'Hapus'), h('span', { class: 'sp' }), h('button', { class: 'btn', type: 'button', onclick: () => dlg.close() }, 'Batal'), go));
  show(form);
}

load().then(() => { if (at() === 'model') $('#model')?.scrollIntoView(); });
if (location.protocol === 'https:' && 'serviceWorker' in navigator) navigator.serviceWorker.register('./sw.js').catch(() => {});
