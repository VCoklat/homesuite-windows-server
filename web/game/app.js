// HomeSuite games. mGBA runs here on the device; the PC keeps the games and how far each one is (launcher/src/games.rs).
// Everything is written on the device first and sent on when the PC can be reached, so playing never waits for a line.
'use strict';
const $ = (s, e = document) => e.querySelector(s);
const el = (tag, props = {}, ...kids) => {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids.filter((k) => k != null));
  return e;
};
const NAMES = { gba: 'Game Boy Advance', gb: 'Game Boy', gbc: 'Game Boy Color' };
const phone = /Android|iPhone|iPad|Mobile/.test(navigator.userAgent);
const guess = () => {
  const u = navigator.userAgent;
  return /iPhone/.test(u) ? 'iPhone' : /Android/.test(u) ? 'HP Android' : /Windows/.test(u) ? 'Laptop Windows' : /Mac/.test(u) ? 'Mac' : 'Laptop Linux';
};
const set = { volume: 100, vibrate: false, saver: false, speed: 3, size: 100, keys: null, buttons: null, device: guess() };
try { Object.assign(set, JSON.parse(localStorage.getItem('game') || '{}')); } catch {}
const remember = () => { try { localStorage.setItem('game', JSON.stringify(set)); } catch {} };
// two phones should not have one name: Android says which model it is
if (set.device === 'HP Android') navigator.userAgentData?.getHighEntropyValues?.(['model']).then(({ model }) => { if (model?.length > 2) { set.device = model; remember(); } }).catch(() => {});

let skew = 0; // the PC's clock against this one: "newer" means the same everywhere
const now = () => Date.now() + skew;
const ago = (t) => {
  const s = (now() - t) / 1000, f = new Intl.RelativeTimeFormat('id', { numeric: 'auto' });
  return s < 60 ? 'baru saja' : s < 3600 ? f.format(-Math.round(s / 60), 'minute') : s < 86400 ? f.format(-Math.round(s / 3600), 'hour')
    : s < 30 * 86400 ? f.format(-Math.round(s / 86400), 'day') : new Date(t).toLocaleDateString('id', { day: 'numeric', month: 'long', year: 'numeric' });
};
const when = (t) => new Date(t).toLocaleString('id', { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
const long = (s) => s < 90 ? 'baru mulai' : s < 5400 ? Math.round(s / 60) + ' menit dimainkan' : (s / 3600).toLocaleString('id', { maximumFractionDigits: 1 }) + ' jam dimainkan';
const mb = (n) => (n / 1048576).toLocaleString('id', { maximumFractionDigits: 1 });
const plain = (n) => n.replace(/\s*[([][^)\]]*[)\]]/g, '').trim() || n; // "Judul (USA, Europe) [!]" > "Judul"

let toasting;
function toast(text, act, label) {
  clearTimeout(toasting);
  const t = $('#toast');
  t.replaceChildren(text, act ? el('button', { textContent: label, onclick: () => { t.hidden = true; act(); } }) : '');
  t.hidden = false;
  toasting = setTimeout(() => { t.hidden = true; }, act ? 7000 : 3500);
}

/** a sheet from below; resolves with what `fill` gives to done(), or undefined when it is closed */
function sheet(fill) {
  const d = $('#sheet');
  return new Promise((ok) => {
    let got;
    const done = (v) => { got = v; d.close(); };
    d.replaceChildren(...fill(done));
    d.onclick = (e) => { if (e.target === d) d.close(); };
    d.onclose = () => ok(got);
    d.showModal();
  });
}
const row = (text, act, extra, cls = '') => el('button', { className: 'row ' + cls, onclick: act }, el('span', {}, text), extra ?? '');
const confirmed = (title, text, yes) => sheet((done) => [el('h2', { textContent: title }), el('p', { className: 'muted', textContent: text }),
  el('div', { className: 'acts' }, el('button', { className: 'btn', textContent: 'Batal', onclick: () => done() }), el('button', { className: 'btn main', textContent: yes, onclick: () => done(true) }))]);
const typed = (title, value, yes = 'Simpan') => sheet((done) => {
  const i = el('input', { type: 'text', value, maxLength: 100, onkeydown: (e) => { if (e.key === 'Enter') done(i.value); } });
  return [el('h2', { textContent: title }), i, el('div', { className: 'acts' }, el('button', { className: 'btn', textContent: 'Batal', onclick: () => done() }), el('button', { className: 'btn main', textContent: yes, onclick: () => done(i.value) }))];
});

// ---------------------------------------------------------------------------------------------- the list
let games = [], here = new Set(), mine = new Map(), online = true, pictures = [];

async function list() {
  let v;
  if (!games.length && (v = await Keep.get('kv', 'list').catch(() => null))) {
    games = v.games;
    await draw();
  }
  try {
    const r = await Sync.ask('list', { ms: 9000 });
    if (!r.ok) throw new Error(r.status);
    v = await r.json();
    skew = v.now - Date.now();
    online = true;
    Keep.set('kv', 'list', v).catch(() => {});
    // new files on the PC are still being read
    if (v.looking) setTimeout(() => { if (!cur) list(); }, 3000);
  } catch {
    online = false;
    v = await Keep.get('kv', 'list').catch(() => null);
  }
  games = v?.games ?? [];
  await draw();
}

const picture = (g) => {
  const p = mine.get(g.id);
  if (p?.shot && (p.dirty || p.rev === g.progress?.rev || !g.progress)) {
    const u = URL.createObjectURL(p.shot);
    pictures.push(u);
    return u;
  }
  return g.progress?.shot && online ? Sync.url(`shot/${g.id}?${g.progress.rev}`) : null;
};
const latest = (g) => {
  const p = mine.get(g.id);
  return p && (p.dirty || !g.progress) && p.time ? p : g.progress;
};

async function draw() {
  here = new Set(await Keep.keys('rom').catch(() => []));
  mine = new Map((await Keep.all('progress').catch(() => [])).map((p) => [p.id, p]));
  const old = pictures;
  pictures = [];
  games.sort((a, b) => (latest(b)?.time ?? 0) - (latest(a)?.time ?? 0) || plain(a.name).localeCompare(plain(b.name), 'id'));
  $('#line').hidden = online;
  $('#grid').className = games.length ? '' : 'empty';
  $('#grid').replaceChildren(...(games.length ? games.map(card) : [
    el('p', { textContent: online ? 'Belum ada game.' : 'PC belum bisa dihubungi.' }),
    el('p', { className: 'muted', textContent: 'Tambahkan file .gba, .gb, .gbc, atau .zip milik Anda: tekan "+ Tambah", seret ke sini, atau salin ke folder data\\games\\ROM di PC.' }),
  ]));
  old.forEach(URL.revokeObjectURL);
}

function card(g) {
  const l = latest(g), src = picture(g), off = g.gone || (!online && !here.has(g.id));
  const name = plain(g.name);
  let hue = 0;
  for (const c of g.id.slice(0, 6)) hue = (hue * 16 + parseInt(c, 16)) % 360;
  const pic = src ? el('img', { className: 'pic', src, alt: '', loading: 'lazy' }) : el('span', { className: 'pic tile', textContent: name, style: `background:linear-gradient(135deg,hsl(${hue} 45% 32%),hsl(${(hue + 50) % 360} 50% 18%))` });
  const sub = el('span', { className: 'sub' }, g.gone ? 'File game tidak ada lagi di PC' : l?.time ? `${ago(l.time)} di ${l.device || 'PC'}` : NAMES[g.system] ?? '');
  if (here.has(g.id)) sub.append(' · ', el('b', { textContent: 'di perangkat ini' }));
  const c = el('article', { className: 'game' + (off ? ' off' : '') },
    el('button', { onclick: () => (g.gone ? options(g) : off ? toast('Game ini belum ada di perangkat ini, dan PC belum bisa dihubungi') : play(g)) }, pic, el('span', { className: 'info' }, el('span', { className: 'name', textContent: name }), sub)),
    el('button', { className: 'more', textContent: '⋮', ariaLabel: 'Pilihan untuk ' + name, onclick: () => options(g) }));
  c.oncontextmenu = (e) => { e.preventDefault(); options(g); };
  return c;
}

async function options(g) {
  const act = await sheet((done) => [
    el('h2', { textContent: plain(g.name) }),
    el('p', { className: 'muted', textContent: [NAMES[g.system], g.size && mb(g.size) + ' MB', latest(g)?.time && long(latest(g).seconds)].filter(Boolean).join(' · ') }),
    g.gone ? null : here.has(g.id) ? row('Hapus dari perangkat ini', () => done('unkeep')) : row('Simpan di perangkat ini', () => done('keep'), el('span', { className: 'muted', textContent: 'untuk main tanpa sambungan' })),
    latest(g)?.time ? row('Simpanan lama', () => done('old')) : null,
    latest(g)?.save ? row('Unduh simpanan (.sav)', () => done('export')) : null,
    g.gone ? null : row('Masukkan simpanan (.sav)', () => done('import')),
    row('Ganti nama', () => done('name')),
    latest(g)?.time ? row('Mulai dari nol', () => done('zero')) : null,
    g.own ? row('Hapus game dari PC', () => done('remove'), null, 'bad') : null,
  ].filter(Boolean));
  if (act) await ({ keep: keepHere, unkeep, old: oldOnes, export: exportSave, import: importSave, name: rename, zero, remove })[act](g).catch(failed);
}
const failed = (e) => { console.error(e); toast(navigator.onLine && online ? 'Tidak berhasil: ' + (e.message || e) : 'PC belum bisa dihubungi'); };

async function keepHere(g) {
  await romOf(g, (part) => toast(`Mengambil ${plain(g.name)}: ${Math.round(part * 100)}%`));
  await current(g); // its progress too
  toast(plain(g.name) + ' ada di perangkat ini');
  draw();
}
async function unkeep(g) { await Keep.del('rom', g.id); draw(); }
async function rename(g) {
  const name = await typed('Ganti nama', plain(g.name));
  if (name == null) return;
  await Sync.ask(`name/${g.id}?name=${encodeURIComponent(name)}`, { method: 'POST' });
  list();
}
async function remove(g) {
  if (!(await confirmed('Hapus game?', 'File gamenya dipindah ke data\\games\\Dihapus di PC. Simpanannya tetap ada, dan dipakai lagi kalau gamenya ditambahkan lagi.', 'Hapus'))) return;
  await Sync.ask('rom/' + g.id, { method: 'DELETE' });
  await Keep.del('rom', g.id);
  list();
}

// ------------------------------------------------------------------------------------------- the games' files
async function add(files) {
  const ids = [], bad = [];
  let n = 0;
  for (const f of files) {
    toast(`Menambahkan ${++n} dari ${files.length}: ${f.name}`);
    try {
      const r = await Sync.ask('rom?name=' + encodeURIComponent(f.name), { method: 'PUT', body: f, ms: 1800000 });
      if (!r.ok) throw new Error(await r.text());
      const got = await r.json();
      ids.push(...got.ids);
      bad.push(...got.refused);
    } catch (e) { failed(e); return list(); }
  }
  await list();
  toast(bad.length ? `Bukan game yang dikenal: ${bad.slice(0, 3).join(', ')}` : ids.length === 1 ? 'Game ditambahkan' : ids.length + ' game ditambahkan');
  return ids;
}

/** a game's file, from this device or in pieces from the PC (it goes on where it stopped) */
async function romOf(g, tell) {
  const kept = await Keep.get('rom', g.id);
  if (kept) {
    Keep.set('rom', g.id, { ...kept, used: Date.now() }).catch(() => {});
    return new Uint8Array(await kept.file.arrayBuffer());
  }
  const PIECE = 1 << 20, count = Math.ceil(g.size / PIECE), key = 'part:' + g.id;
  const parts = (await Keep.get('kv', key).catch(() => null)) ?? [];
  let bytes = parts.reduce((s, p) => s + p.size, 0);
  while (parts.length < count) {
    const r = await Sync.ask(`rom/${g.id}/${parts.length}`, { ms: 120000 });
    if (!r.ok) throw new Error('game ini tidak bisa diambil dari PC');
    const got = [], from = r.body.getReader();
    for (let x; !(x = await from.read()).done;) { got.push(x.value); bytes += x.value.length; tell?.(bytes / g.size, bytes); }
    parts.push(new Blob(got));
    if (count > 1) await Keep.set('kv', key, parts).catch(() => {});
  }
  const file = new Blob(parts);
  if (file.size !== g.size) { await Keep.del('kv', key); throw new Error('unduhannya tidak utuh, coba lagi'); }
  await room(g.id, file);
  await Keep.del('kv', key).catch(() => {});
  navigator.storage?.persist?.().catch(() => {});
  return new Uint8Array(await file.arrayBuffer());
}

/** keeps a game here; when there is no room, the ones not played for longest make some */
async function room(id, file) {
  for (;;) {
    try { return await Keep.set('rom', id, { id, file, used: Date.now() }); } catch (e) {
      const old = (await Keep.all('rom')).filter((r) => r.id !== id).sort((a, b) => a.used - b.used)[0];
      if (!old) return console.warn('no room for the game', e);
      await Keep.del('rom', old.id);
    }
  }
}

// ---------------------------------------------------------------------------------------------- progress
const ALIKE = (p, m) => p && m && p.rev === m.rev;

/** how far this game is, whichever device it was: asks the PC, and when both went on, the person */
async function current(g) {
  await keeping.catch(() => {});
  await Sync.settle(g.id);
  let p = await Keep.get('progress', g.id), there;
  try {
    // a PC that is off never answers: known already, then only a moment to see whether it is back
    const r = await Sync.ask('moment/' + g.id, { ms: online ? 4000 : 1200 });
    there = r.ok ? await r.json() : r.status === 404 ? null : undefined;
  } catch { there = undefined; }
  online = there !== undefined;
  if (!online) return p;
  if (!there) {
    // the PC knows nothing of it, for example after an older backup was put back
    if (p?.time && !p.dirty) await Keep.set('progress', g.id, (p = { ...p, dirty: true, rev: '' }));
    if (p?.dirty) later(g.id);
    return p;
  }
  if (p?.dirty) {
    if (!p.clash && ALIKE(p, there)) { later(g.id); return p; }
    return choose(g, p, there);
  }
  return ALIKE(p, there) ? p : (await Sync.pull(g.id).catch(() => null)) ?? p;
}

async function choose(g, p, there) {
  const shot = p.shot && URL.createObjectURL(p.shot);
  const side = (head, m, src, done, v) => el('button', { onclick: () => done(v) },
    src ? el('img', { src, alt: '' }) : el('span', { className: 'none' }),
    el('span', {}, el('b', { textContent: head }), el('br'), `${m.device}, ${when(m.time)}`, el('br'), long(m.seconds)));
  let pick;
  while (!pick) {
    pick = await sheet((done) => [
      el('h2', { textContent: 'Lanjut dari yang mana?' }),
      el('p', { className: 'muted', textContent: `${plain(g.name)} sama-sama maju di dua perangkat. Yang tidak dipilih tetap ada di "Simpanan lama".` }),
      el('div', { className: 'pick' }, side('Perangkat ini', p, shot, done, 'mine'), side('Dari PC', there, there.shot && Sync.url(`shot/${g.id}?${there.rev}`), done, 'theirs')),
    ]);
  }
  if (shot) URL.revokeObjectURL(shot);
  // either way this device's goes to the PC, and what it replaces is kept there
  if ((await Sync.push(g.id, true)) !== 'sent') throw new Error('sambungan ke PC terputus');
  if (pick === 'mine') return Keep.get('progress', g.id);
  const old = await (await Sync.ask('lama/' + g.id)).json();
  const back = old.find((o) => o.moment.rev === there.rev);
  if (back) await Sync.ask(`lama/${g.id}/${encodeURIComponent(back.name)}`, { method: 'POST' });
  return Sync.pull(g.id);
}

/** sends progress on, now or when the line is back (then also with the page closed) */
async function later(id) {
  const r = await Sync.push(id).catch(() => 'away');
  if (r === 'away') afterwards();
  if (cur?.g.id === id) {
    $('#sent').textContent = r === 'sent' || r === 'same' ? 'tersimpan di PC' : r === 'clash' ? '' : 'tersimpan di sini';
    // played on another device meanwhile, with this one left open
    if (r === 'clash' && cur.running) reopen();
  }
  return r;
}

const afterwards = () => navigator.serviceWorker?.ready.then((r) => r.sync?.register('simpanan')).catch(() => {});

async function change(g, p) {
  const was = await Keep.get('progress', g.id);
  await Keep.set('progress', g.id, { id: g.id, rev: was?.rev ?? '', save: null, state: null, shot: null, seconds: 0, ...p, time: now(), device: set.device, dirty: true, stamp: Math.random(), clash: null });
  const r = await Sync.push(g.id, true);
  if (r === 'away') later(g.id);
  return r;
}
async function zero(g) {
  if (!(await confirmed('Mulai dari nol?', 'Permainan sekarang dipindah ke "Simpanan lama" dan bisa dikembalikan.', 'Mulai dari nol'))) return;
  await current(g);
  await change(g, {});
  toast('Game mulai dari nol');
  list();
}
async function exportSave(g) {
  const p = await current(g);
  if (!p?.save) return toast('Game ini belum punya simpanan');
  const u = URL.createObjectURL(new Blob([p.save]));
  el('a', { href: u, download: g.name + '.sav' }).click();
  setTimeout(() => URL.revokeObjectURL(u), 60000);
}
async function importSave(g) {
  const f = await new Promise((ok) => {
    const i = el('input', { type: 'file', accept: '.sav,.srm,application/octet-stream', onchange: () => ok(i.files[0]), oncancel: () => ok() });
    i.click();
  });
  if (!f) return;
  if (!f.size || f.size > 300000) return toast('Ini bukan simpanan game');
  await current(g);
  await change(g, { save: new Uint8Array(await f.arrayBuffer()) });
  toast('Simpanan dimasukkan. Yang sebelumnya ada di "Simpanan lama"');
  list();
}
async function oldOnes(g) {
  await later(g.id);
  const all = await (await Sync.ask('lama/' + g.id)).json();
  const pick = await sheet((done) => [
    el('h2', { textContent: 'Simpanan lama' }),
    el('p', { className: 'muted', textContent: all.length ? 'Pilih yang mau dipakai lagi. Yang sekarang ikut disimpan di sini.' : 'Belum ada. Setiap kali perangkat lain melanjutkan, yang sebelumnya disimpan di sini (20 terakhir).' }),
    ...all.map((o) => el('button', { className: 'row', onclick: () => done(o) },
      el('span', {}, when(o.moment.time), el('br'), el('small', { className: 'muted', textContent: `${o.moment.device} · ${long(o.moment.seconds)}` })),
      o.moment.shot ? el('img', { className: 'thumb', alt: '', src: Sync.url(`shot/${g.id}/lama/${encodeURIComponent(o.name)}`) }) : '')),
  ]);
  if (!pick) return;
  const r = await Sync.ask(`lama/${g.id}/${encodeURIComponent(pick.name)}`, { method: 'POST' });
  if (!r.ok) throw new Error('tidak ada lagi');
  await Sync.pull(g.id);
  toast('Simpanan ' + when(pick.moment.time) + ' dipakai lagi');
  list();
}

// ---------------------------------------------------------------------------------------------- playing
let cur = null, M = null, starting = null;

function emulator() {
  return (starting ??= (async () => {
    if (!self.crossOriginIsolated) throw Object.assign(new Error(self === top ? 'browser ini belum mengizinkannya. Buka halaman ini lewat https (sertifikat HomeSuite atau Tailscale) di Chrome, Brave, Edge, atau Firefox' : 'browser ini hanya mengizinkannya di tab sendiri'), { alone: self !== top });
    const { default: make } = await import(new URL('mgba/mgba.wrapper.js', document.baseURI));
    const m = await make({ canvas: $('#canvas'), print: () => {}, printErr: () => {} });
    // its files live in memory: keeping them is done here
    for (const d of ['/data', '/data/games', '/data/saves', '/data/states', '/data/cheats', '/data/patches', '/data/screenshots', '/autosave']) m.FS.mkdir(d);
    m.toggleInput(false);
    return (M = m);
  })().catch((e) => { starting = null; throw e; }));
}

function settings() {
  M.setCoreSettings({
    rewindEnable: false, autoSaveStateEnable: false, restoreAutoSaveStateOnLoad: true, threadedVideo: false, allowOpposingDirections: false,
    timestepSync: true, videoSync: false, audioSync: false, frameSkip: set.saver ? 1 : 0, audioBufferSize: phone ? 2048 : 1024,
  });
  M.setVolume(set.volume / 100);
  pace();
}
/** a game makes 60 pictures a second (30 when saving power): a screen of 120 or 144 needs no more drawing for that */
let hz = 0;
function pace() {
  const draw = () => { if (cur?.loaded) M.setMainLoopTiming(1, Math.max(1, Math.floor(hz / 58)) * (set.saver ? 2 : 1)); };
  if (hz) return draw();
  const t = [];
  const look = (x) => {
    if (t.push(x) < 24) return requestAnimationFrame(look);
    const steps = t.slice(1).map((v, i) => v - t[i]).sort((a, b) => a - b);
    hz = Math.min(360, 1000 / Math.max(2, steps[steps.length >> 1]));
    draw();
  };
  requestAnimationFrame(look);
}

function message(text, act, part) {
  const m = $('#msg');
  m.hidden = !text;
  m.replaceChildren(el('div', { textContent: text ?? '' }), part == null ? '' : el('progress', { max: 1, value: part }), act ? el('button', { className: 'btn main', textContent: act[0], onclick: act[1] }) : '');
}

async function play(g) {
  const me = (cur = { g, seconds: 0, since: 0, running: false });
  if (!history.state?.play) history.pushState({ play: g.id }, '');
  $('#home').hidden = true;
  $('#play').hidden = false;
  $('#play').classList.toggle('gb', g.system !== 'gba');
  $('#title').textContent = plain(g.name);
  $('#sent').textContent = '';
  message('Menyiapkan…');
  fit();
  try {
    const m = emulator();
    m.catch(() => {});
    const file = await romOf(g, (part, bytes) => cur === me && message(`Mengambil game dari PC: ${mb(bytes)} dari ${mb(g.size)} MB. Hanya sekali di perangkat ini.`, null, part));
    if (cur !== me) return;
    message('Menyiapkan…');
    const p = await current(g);
    await m;
    if (cur !== me) return;
    const state = p?.state;
    start(me, file, p?.save, state);
    me.seconds = p?.seconds ?? 0;
    // who had it last, when that was not here just now
    if (state && (p.device !== set.device || now() - p.time > 60000)) toast(`Dilanjutkan dari ${p.device}, ${ago(p.time)}`, restart, 'Dari layar judul');
  } catch (e) {
    console.error(e);
    if (cur === me) message('Tidak bisa dibuka: ' + (e.message || e), e.alone ? ['Buka di tab sendiri', () => open(location.href, '_blank')] : ['Ke daftar', leave]);
  }
}

function start(me, file, save, state) {
  const { FS } = M, at = `/data/games/${me.g.id}.${me.g.system}`, sav = `/data/saves/${me.g.id}.sav`;
  FS.writeFile(at, file);
  // put back by the emulator as the game begins
  for (const [f, b] of [[sav, save], [`/autosave/${me.g.id}_auto.ss`, state]]) if (b) FS.writeFile(f, b); else if (FS.analyzePath(f).exists) FS.unlink(f);
  settings();
  if (!M.loadGame(at)) throw new Error('file ini bukan game yang bisa dimainkan');
  FS.unlink(at); // it is in the emulator's memory now
  // these belong to the game that is loaded, so they are given again for each; and as new functions, because the
  // emulator loses one that it had before
  M.addCoreCallbacks({ saveDataUpdatedCallback: () => savedInGame(), coreCrashedCallback: () => message('Game ini berhenti karena kesalahan.', ['Ke daftar', leave]) });
  me.file = file;
  me.loaded = true;
  settings();
  message();
  fit();
  resume();
}

async function restart() {
  if (!cur?.loaded) return;
  await keep(true); // where it was goes to the PC first
  const save = (await Keep.get('progress', cur.g.id))?.save;
  M.quitGame();
  start(cur, cur.file, save, null);
}

/** opens the game again: from where it is now, whichever device that was */
function reopen() {
  const me = cur;
  pause();
  clearTimeout(soon);
  if (me.loaded) M.quitGame();
  play(me.g);
}
/** back at a game that was left open: it may have been played elsewhere since */
async function elsewhere() {
  const me = cur;
  await keeping.catch(() => {});
  const p = await Sync.settled(me.g.id), r = await Sync.ask('moment/' + me.g.id, { ms: 4000 }).catch(() => null);
  if (!r?.ok) return;
  const there = await r.json();
  if (cur === me && me.running && !ALIKE(p, there)) reopen();
}

let awake = null;
/** the screen stays on while someone plays: five minutes without a button and it may go off */
function stayAwake() {
  if (!cur || awake || !navigator.wakeLock) return;
  awake = navigator.wakeLock.request('screen').then((l) => { l.onrelease = () => { awake = null; }; if (!cur?.running) l.release(); return l; }, () => { awake = null; });
}
const letSleep = () => awake?.then((l) => l?.release()).catch(() => {});
const sound = (what) => M.SDL2?.audioContext?.[what]?.().catch(() => {});
function resume() {
  if (!cur?.loaded || cur.running || document.hidden || $('#sheet').open) return;
  M.resumeGame();
  sound('resume');
  M.setFastForwardMultiplier(cur.fast ? set.speed : 1);
  Object.assign(cur, { running: true, since: performance.now(), pressed: performance.now() });
  stayAwake();
  watchPads();
}
function pause() {
  if (!cur?.running) return;
  M.pauseGame();
  sound('suspend');
  let_go();
  Object.assign(cur, { running: false, seconds: played() });
  letSleep();
}
const played = () => cur.seconds + (cur.running ? (performance.now() - cur.since) / 1000 : 0);

/** puts down where the game is. At once, since the page may be closing; then it goes to the PC (`send`) */
let keeping = Promise.resolve();
function keep(whole, send = true) {
  const me = cur;
  if (!me?.loaded) return keeping;
  const state = whole && M.forceAutoSaveState() ? M.getAutoSaveState()?.data ?? null : null;
  if (whole && !state) return keeping; // it had not begun yet: what is kept is still right
  const id = me.g.id, there = Keep.now('kv', 'now:' + id, { id, time: now(), seconds: played(), device: set.device, save: M.getSave(), state });
  if (send) $('#sent').textContent = 'menyimpan…';
  return (keeping = keeping.catch(() => {}).then(() => there).then(async () => {
    if (!send) return;
    await Sync.settle(id);
    later(id);
  }));
}
let soon;
function savedInGame() {
  clearTimeout(soon);
  soon = setTimeout(() => { if (cur?.running) keep(false); }, 1500);
}

async function leave() {
  const me = cur;
  if (!me) return;
  if (history.state?.play) return history.back(); // comes here again through popstate
  pause();
  clearTimeout(soon);
  const kept = keep(true);
  cur = null;
  if (me.loaded) M.quitGame();
  $('#play').hidden = true;
  $('#home').hidden = false;
  document.exitFullscreen?.().catch(() => {});
  await kept.catch(failed);
  await draw();
  list();
}

// what the picture may take, in whole steps when that loses little
function fit() {
  if ($('#play').hidden) return;
  const touch = matchMedia('(any-pointer: coarse)').matches;
  $('#play').classList.toggle('nopad', !touch || !!cur?.keys);
  $('#pad').style.setProperty('--s', set.size / 100);
  const gba = cur?.g.system === 'gba', w = gba ? 240 : 160, h = gba ? 160 : 144, box = $('#screen'), wide = innerWidth >= innerHeight, pad = !$('#play').classList.contains('nopad');
  const W = innerWidth, H = wide ? innerHeight : pad ? Math.min(innerHeight * 0.56, innerHeight - 48 - 280 * (set.size / 100)) : innerHeight - 48;
  let s = Math.min(W / w, H / h);
  const whole = Math.floor(s * devicePixelRatio) / devicePixelRatio;
  if (whole / s > 0.9) s = whole;
  Object.assign($('#canvas').style, { width: w * s + 'px', height: h * s + 'px' });
  box.style.minHeight = wide ? '' : h * s + 'px';
}
addEventListener('resize', fit);

// ---------------------------------------------------------------------------------------------- buttons
const KEYS = { ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right', KeyX: 'A', KeyZ: 'B', KeyA: 'L', KeyS: 'R', Enter: 'Start', Backspace: 'Select', Space: 'fast' };
// a gamepad's buttons by their place: the right one is A, the lower one B
const BUTTONS = { 1: 'A', 0: 'B', 3: 'A', 2: 'B', 4: 'L', 5: 'R', 6: 'L', 7: 'fast', 8: 'Select', 9: 'Start', 12: 'Up', 13: 'Down', 14: 'Left', 15: 'Right' };
const held = new Map(); // where it is pressed > which buttons
function press(from, names) {
  const before = new Set([...held.values()].flat());
  names.length ? held.set(from, names) : held.delete(from);
  const after = new Set([...held.values()].flat());
  for (const k of after) if (!before.has(k)) down(k);
  for (const k of before) if (!after.has(k)) up(k);
}
function let_go() { for (const from of [...held.keys()]) press(from, []); }
const drawn = (k) => $(`#pad [data-k="${k}"]`);
function down(k) {
  if (k === 'fast') return faster(true);
  if (cur?.running) {
    M.buttonPress(k);
    cur.touched = true;
    cur.pressed = performance.now();
    if (!awake) stayAwake();
  }
  drawn(k)?.classList.add('on');
}
function up(k) {
  if (k === 'fast') return faster(false);
  if (M) M.buttonUnpress(k);
  drawn(k)?.classList.remove('on');
}
function faster(on) {
  if (!cur) return;
  cur.fast = on;
  $('#fast').classList.toggle('on', on);
  if (cur.running) M.setFastForwardMultiplier(on ? set.speed : 1);
}

addEventListener('keydown', (e) => {
  if (!cur || $('#sheet').open || e.ctrlKey || e.altKey || e.metaKey) return;
  if (e.code === 'Escape') { e.preventDefault(); return menu(); }
  const k = (set.keys ?? KEYS)[e.code];
  if (!k) return;
  e.preventDefault();
  if (!cur.keys && !phone) { cur.keys = true; fit(); }
  if (!e.repeat) press('key:' + e.code, [k]);
});
addEventListener('keyup', (e) => press('key:' + e.code, []));
addEventListener('blur', let_go);

// fingers: each one presses what is under it, also when it slides from one to the next
function under(x, y) {
  const at = (q) => { const r = $(q).getBoundingClientRect(); return r.width ? [x - r.left - r.width / 2, y - r.top - r.height / 2, r.width / 2, r.height / 2] : null; };
  const [cx, cy, cr] = at('#cross'), far = Math.hypot(cx, cy);
  if (far < cr * 1.45) {
    if (far < cr * 0.2) return [];
    const a = Math.atan2(cy, cx) / (Math.PI / 4), n = (Math.round(a) + 8) % 8; // eight directions, from the right clockwise
    return [['Right'], ['Right', 'Down'], ['Down'], ['Down', 'Left'], ['Left'], ['Left', 'Up'], ['Up'], ['Up', 'Right']][n];
  }
  const got = [];
  for (const [q, k] of [['#kA', 'A'], ['#kB', 'B']]) { const [dx, dy, r] = at(q); if (Math.hypot(dx, dy) < r * 1.32) got.push(k); }
  if (got.length) return got;
  for (const [q, k] of [['#kL', 'L'], ['#kR', 'R'], ['#kSelect', 'Select'], ['#kStart', 'Start']]) { const b = at(q); if (b && Math.abs(b[0]) < b[2] + 8 && Math.abs(b[1]) < b[3] + 8) return [k]; }
  return got;
}
const fingers = (e) => {
  e.preventDefault();
  if (cur?.keys) { cur.keys = false; fit(); }
  for (const t of e.changedTouches) {
    const names = under(t.clientX, t.clientY), was = held.get('t' + t.identifier) ?? [];
    if (names.join() === was.join()) continue;
    if (set.vibrate && names.some((n) => !was.includes(n))) navigator.vibrate?.(9);
    press('t' + t.identifier, names);
  }
};
const lifted = (e) => { e.preventDefault(); for (const t of e.changedTouches) press('t' + t.identifier, []); };
$('#pad').addEventListener('touchstart', fingers, { passive: false });
$('#pad').addEventListener('touchmove', fingers, { passive: false });
$('#pad').addEventListener('touchend', lifted, { passive: false });
$('#pad').addEventListener('touchcancel', lifted, { passive: false });
$('#pad').addEventListener('mousedown', (e) => { press('mouse', under(e.clientX, e.clientY)); addEventListener('mouseup', () => press('mouse', []), { once: true }); });

// a gamepad is looked at only while one is there
let polling = false;
const pads = () => [...(navigator.getGamepads?.() ?? [])].filter((p) => p?.connected);
function watchPads() {
  if (polling || !cur?.running || !pads().length) return;
  polling = true;
  const look = () => {
    const all = pads();
    if (!cur?.running || !all.length) { polling = false; press('pad', []); return; }
    const map = set.buttons ?? BUTTONS, names = new Set();
    for (const p of all) {
      p.buttons.forEach((b, i) => { if (b.pressed && map[i]) names.add(map[i]); });
      const [x = 0, y = 0] = p.axes;
      if (x < -0.5) names.add('Left'); if (x > 0.5) names.add('Right'); if (y < -0.5) names.add('Up'); if (y > 0.5) names.add('Down');
    }
    if (names.size && !cur.keys) { cur.keys = true; fit(); }
    const n = [...names];
    if (n.join() !== (held.get('pad') ?? []).join()) press('pad', n);
    requestAnimationFrame(look);
  };
  requestAnimationFrame(look);
}
addEventListener('gamepadconnected', watchPads);

// ---------------------------------------------------------------------------------------------- the menu
async function menu() {
  if (!cur?.loaded || $('#sheet').open) return;
  const me = cur;
  pause();
  keep(true); // the PC has it while the menu is open
  const slots = { ...(games.find((g) => g.id === me.g.id) ?? me.g).slots };
  for (const n of ['1', '2', '3']) {
    const s = await Keep.get('kv', `slot:${me.g.id}:${n}`).catch(() => null);
    if (s && !(slots[n]?.time > s.time)) slots[n] = s;
  }
  const range = (key, min, max, step, after) => el('input', { type: 'range', min, max, step, value: set[key], oninput: (e) => { set[key] = +e.target.value; remember(); after?.(); } });
  const check = (key, after) => el('input', { type: 'checkbox', checked: set[key], onchange: (e) => { set[key] = e.target.checked; remember(); after?.(); } });
  const line = (text, ctl) => el('label', { className: 'row' }, el('span', {}, text), ctl);
  const act = await sheet((done) => [
    el('h2', { textContent: plain(me.g.name) }),
    row('Lanjut main', () => done()),
    ...['1', '2', '3'].map((n) => el('div', { className: 'row' },
      el('span', {}, 'Simpan cepat ' + n, el('br'), el('small', { className: 'muted', textContent: slots[n] ? `${when(slots[n].time)}, ${slots[n].device}` : 'kosong' })),
      slots[n] ? el('button', { className: 'btn', textContent: 'Muat', onclick: () => done(['load', n]) }) : '',
      el('button', { className: 'btn', textContent: 'Simpan', onclick: () => done(['save', n]) }))),
    line('Suara', range('volume', 0, 100, 5, () => { M.setVolume(set.volume / 100); })),
    line('Kecepatan tombol cepat', el('select', { className: 'btn', onchange: (e) => { set.speed = +e.target.value; remember(); } }, ...[2, 3, 4, 6].map((n) => el('option', { value: n, textContent: n + '×', selected: n === set.speed })))),
    line('Hemat baterai (gambar 30 per detik)', check('saver', settings)),
    matchMedia('(any-pointer: coarse)').matches ? line('Ukuran tombol', range('size', 70, 140, 5, fit)) : null,
    navigator.vibrate && phone ? line('Getar saat ditekan', check('vibrate')) : null,
    document.fullscreenEnabled ? row('Layar penuh', () => done(['full'])) : null,
    row('Tombol keyboard dan gamepad', () => done(['keys'])),
    row('Nama perangkat ini', () => done(['device']), el('span', { className: 'muted', textContent: set.device })),
    row('Ulang dari layar judul', () => done(['reset'])),
    row('Simpan dan ke daftar', () => done(['leave'])),
  ].filter(Boolean));
  if (cur !== me) return;
  try { await ({ load: loadSlot, save: saveSlot, full, keys: mapping, device: named, reset: restart, leave })[act?.[0]]?.(act[1]); } catch (e) { failed(e); }
  resume();
}
async function full() { await (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen({ navigationUI: 'hide' })); }
async function named() {
  const n = await typed('Nama perangkat ini', set.device);
  if (n?.trim()) { set.device = n.trim(); remember(); }
}
async function saveSlot(n) {
  const id = cur.g.id;
  if (!M.saveState(+n)) throw new Error('keadaan game tidak bisa disimpan');
  const state = M.FS.readFile(`/data/states/${id}.ss${n}`);
  await Keep.set('kv', `slot:${id}:${n}`, { state, shot: await pictureOf(state), time: now(), device: set.device, seconds: played(), dirty: true });
  const there = await Sync.pushSlot(id, n);
  if (!there) afterwards();
  toast(`Tersimpan di nomor ${n}` + (there ? '' : ', di perangkat ini dulu: PC belum bisa dihubungi'));
}
async function loadSlot(n) {
  const id = cur.g.id, kept = await Keep.get('kv', `slot:${id}:${n}`), there = (games.find((x) => x.id === id) ?? cur.g).slots?.[n];
  let state = kept && (!there || kept.time >= there.time) ? kept.state : null;
  if (!state) {
    const r = await Sync.ask(`slot/${id}/${n}`, { ms: 60000 });
    if (!r.ok) throw new Error('tidak ada');
    state = new Uint8Array(await r.arrayBuffer());
  }
  M.FS.writeFile(`/data/states/${id}.ss${n}`, state);
  if (!M.loadState(+n)) throw new Error('keadaan ini tidak bisa dibuka');
  toast(`Nomor ${n} dibuka`);
}

/** which key and which gamepad button does what; press one to change it */
async function mapping() {
  const WHAT = { Up: 'Atas', Down: 'Bawah', Left: 'Kiri', Right: 'Kanan', A: 'A', B: 'B', L: 'L', R: 'R', Start: 'Start', Select: 'Select', fast: 'Percepat (tahan)' };
  const nice = (c) => c.replace(/^Key|^Digit/, '').replace(/^Arrow/, 'Panah ').replace('Panah Up', '↑').replace('Panah Down', '↓').replace('Panah Left', '←').replace('Panah Right', '→');
  let stop = () => {};
  await sheet((done) => {
    const body = el('div');
    const show = (wait) => {
      const keys = set.keys ?? KEYS, buttons = set.buttons ?? BUTTONS;
      const of = (m, k, f) => Object.entries(m).filter(([, v]) => v === k).map(([c]) => f(c)).join(', ') || '–';
      body.replaceChildren(...Object.entries(WHAT).map(([k, t]) => row(t, () => hear(k), el('span', { className: 'muted', textContent: wait === k ? 'tekan tombolnya…' : `${of(keys, k, nice)}  ·  gamepad ${of(buttons, k, String)}` }))));
    };
    const hear = (k) => {
      stop();
      show(k);
      const key = (e) => {
        e.preventDefault(); e.stopPropagation();
        if (e.code !== 'Escape') { const m = Object.fromEntries(Object.entries(set.keys ?? KEYS).filter(([c, v]) => v !== k && c !== e.code)); set.keys = { ...m, [e.code]: k }; remember(); }
        stop(); show();
      };
      const before = new Set(pads().flatMap((p) => p.buttons.map((b, i) => (b.pressed ? i : -1))));
      const t = setInterval(() => {
        for (const p of pads()) {
          const i = p.buttons.findIndex((b, i) => b.pressed && !before.has(i));
          if (i >= 0) { const m = Object.fromEntries(Object.entries(set.buttons ?? BUTTONS).filter(([c, v]) => v !== k && +c !== i)); set.buttons = { ...m, [i]: k }; remember(); stop(); show(); return; }
        }
      }, 60);
      stop = () => { removeEventListener('keydown', key, true); clearInterval(t); };
      addEventListener('keydown', key, true);
    };
    show();
    return [el('h2', { textContent: 'Tombol keyboard dan gamepad' }), el('p', { className: 'muted', textContent: 'Tekan satu baris, lalu tombol yang mau dipakai.' }), body,
      el('div', { className: 'acts' }, el('button', { className: 'btn', textContent: 'Kembalikan bawaan', onclick: () => { set.keys = set.buttons = null; remember(); show(); } }), el('button', { className: 'btn main', textContent: 'Selesai', onclick: () => done() }))];
  });
  stop();
}

// ---------------------------------------------------------------------------------------------- the page
$('#add').onclick = () => $('#files').click();
$('#files').onchange = (e) => { const f = [...e.target.files]; e.target.value = ''; if (f.length) add(f); };
$('#back').onclick = () => leave();
$('#menu').onclick = menu;
$('#fast').onclick = () => { if (cur?.loaded) faster(!cur.fast); };
addEventListener('popstate', () => { if (cur) leave(); });
addEventListener('dragover', (e) => { e.preventDefault(); if (!cur) document.body.classList.add('drop'); });
addEventListener('dragleave', (e) => { if (!e.relatedTarget) document.body.classList.remove('drop'); });
addEventListener('drop', (e) => { e.preventDefault(); document.body.classList.remove('drop'); if (!cur && e.dataTransfer.files.length) add([...e.dataTransfer.files]); });
// left for a moment, or closed: kept and sent at once, so the next device goes on from here
function putAway() {
  if (!cur?.running) return;
  pause();
  afterwards();
  keep(true);
}
addEventListener('pagehide', putAway);
// and every two minutes, on this device only, in case it goes out all of a sudden
setInterval(() => {
  if (!cur?.running) return;
  if (cur.touched) { cur.touched = false; keep(true, false); }
  if (performance.now() - cur.pressed > 300000) letSleep();
}, 120000);
document.addEventListener('visibilitychange', () => {
  if (document.hidden) putAway(); else if (cur) { resume(); if (cur.running) elsewhere(); } else { Sync.pushAll().catch(() => {}); list(); }
});
addEventListener('online', () => { Sync.pushAll().catch(() => {}); if (!cur) list(); });
if ('launchQueue' in window) launchQueue.setConsumer(async (l) => {
  if (!l.files?.length) return;
  const ids = await add(await Promise.all(l.files.map((h) => h.getFile())));
  const g = games.find((x) => x.id === ids?.[0]);
  if (g) play(g);
});
if (history.state?.play) history.replaceState(null, '');
navigator.serviceWorker?.register('sw.js').catch(() => {});
list().then(() => Sync.pushAll()).catch(() => {});
