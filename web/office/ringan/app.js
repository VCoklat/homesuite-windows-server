// VH Office Ringan: opens Word, Excel and PowerPoint files at once, for reading and for changing what they say. Some 130 KB in all, where
// the full editor brings 70 MB; "Lengkap" hands the same file, with what was changed, to that one.
const $ = (id) => document.getElementById(id), main = $('main');
let doc = null, name = '', handle = null, grid = null, sheet = null, saved = true;

let timer;
const say = (t, ms = 5000) => { clearTimeout(timer); $('say').textContent = t; if (t && ms) timer = setTimeout(() => say(''), ms); };
const state = (t) => { $('state').textContent = t; };
const changed = () => { saved = false; $('save').disabled = false; state('Belum disimpan'); keep(); };

// ---- what is kept here: the hand-over between the two Offices, and a copy of what is not saved yet
const store = (db, work, mode = 'readwrite') => new Promise((ok, fail) => {
  const q = indexedDB.open(db, 1);
  q.onupgradeneeded = () => q.result.createObjectStore('files');
  q.onerror = () => fail(q.error);
  q.onsuccess = () => { const t = q.result.transaction('files', mode), r = work(t.objectStore('files')); t.oncomplete = () => { q.result.close(); ok(r?.result); }; t.onerror = t.onabort = () => { q.result.close(); fail(t.error); }; };
});
const take = async () => { const f = await store('document-handoff', (s) => s.get('pending'), 'readonly'); if (f) await store('document-handoff', (s) => s.delete('pending')); return f; };
let later;
function keep() {
  clearTimeout(later);
  later = setTimeout(async () => { if (saved || !doc) return; try { const b = await doc.save(); await store('hs-ringan', (s) => s.put({ name, at: Date.now(), bytes: b }, 'draf')); } catch { /* no room: it is still on the screen */ } }, 4000);
}
const forget = () => { clearTimeout(later); store('hs-ringan', (s) => s.delete('draf')).catch(() => {}); };

// ---- opening
const kind = (n) => (/\.(docx|docm|dotx|dotm)$/i.test(n) ? 'word' : /\.(xlsx|xlsm|xltx)$/i.test(n) ? 'sheet' : /\.csv$/i.test(n) ? 'csv' : /\.(pptx|pptm|ppsx|potx)$/i.test(n) ? 'show' : null);

async function open(n, bytes, from = null) {
  const k = kind(n);
  bytes = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (!k) return full(n, bytes);
  say(`Membuka ${n}…`, 0);
  try {
    let d;
    if (k === 'word') d = await (await import('./docx.js')).Docx.open(bytes);
    else if (k === 'show') d = await (await import('./pptx.js')).Pptx.open(bytes);
    else { const x = await import('./xlsx.js'); d = k === 'csv' ? await x.fromCsv(decode(bytes)) : await x.Xlsx.open(bytes); }
    doc = d; name = n; handle = from; saved = true; grid?.watch.disconnect(); grid = null;
    document.body.className = k === 'word' ? 'is-word' : k === 'show' ? 'is-show' : 'is-sheet';
    $('name').textContent = document.title = n; $('full').hidden = $('save').hidden = false; $('save').disabled = true; state('');
    main.onscroll = null;
    if (k !== 'sheet' && k !== 'csv') { const p = document.createElement('div'); p.className = k === 'word' ? 'page' : 'deck'; main.replaceChildren(p); await d.render(p); d.listen(changed); main.scrollTop = 0; } else await showBook();
    say('');
  } catch (e) {
    say('');
    home(`${n} tidak bisa dibuka di sini: ${e.message}`, () => full(n, bytes));
  }
}
// a .csv from an older Excel is not UTF-8
const decode = (b) => { try { return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(b); } catch { return new TextDecoder('windows-1252').decode(b); } };

async function full(n = name, bytes = null) {
  if (!bytes) { type(); bytes = new Uint8Array(await (await doc.save()).arrayBuffer()); }
  await store('document-handoff', (s) => s.put({ name: n, type: '', lastModified: Date.now(), bytes }, 'pending'));
  saved = true; forget();
  location.href = '/editor?open=local';
}

function home(why = '', instead = null) {
  document.body.className = ''; doc = null; $('name').textContent = document.title = 'VH Office Ringan'; $('full').hidden = $('save').hidden = true; state('');
  const s = document.createElement('div'); s.className = 'start';
  const b = (t, f) => { const e = document.createElement('button'); e.textContent = t; e.onclick = f; return e; }, p = (t, k = 'p') => { const e = document.createElement(k); e.textContent = t; return e; };
  s.append(p('VH Office Ringan', 'h1'), p(why || 'Baca dan ubah Word, Excel, PowerPoint, dan CSV. Untuk mengatur format, gambar, bagan, atau animasi, pakai yang lengkap.'));
  if (instead) s.append(b('Buka di VH Office lengkap', instead));
  s.append(b('📂 Buka berkas', pick), b('📄 Dokumen baru', async () => open('Dokumen.docx', await (await import('./docx.js')).blankDocx())), b('📊 Lembar baru', async () => open('Lembar.xlsx', await (await import('./xlsx.js')).blankXlsx())), b('VH Office lengkap', () => { location.href = '/home'; }));
  main.replaceChildren(s);
  store('hs-ringan', (o) => o.get('draf'), 'readonly').then((d) => { if (d && !doc) s.children[1].after(b(`↺ Lanjutkan ${d.name} yang belum disimpan (${new Date(d.at).toLocaleString('id-ID', { dateStyle: 'medium', timeStyle: 'short' })})`, async () => { await open(d.name, await d.bytes.arrayBuffer()); if (doc) { saved = false; $('save').disabled = false; state('Belum disimpan'); } })); }).catch(() => {});
}

async function pick() {
  if (!('showOpenFilePicker' in window)) return $('pick').click();
  try {
    const [h] = await showOpenFilePicker({ types: [{ description: 'Word, Excel, PowerPoint, CSV', accept: { 'application/octet-stream': ['.docx', '.docm', '.dotx', '.xlsx', '.xlsm', '.xltx', '.csv', '.pptx', '.pptm', '.ppsx', '.potx'] } }] });
    const f = await h.getFile(); await open(f.name, await f.arrayBuffer(), h);
  } catch (e) { if (e.name !== 'AbortError') $('pick').click(); }
}
$('pick').onchange = async (e) => { const f = e.target.files[0]; e.target.value = ''; if (f) await open(f.name, await f.arrayBuffer()); };

// ---- saving: into the file it came from where the browser can, else as a download
async function save() {
  if (!doc) return;
  type();
  $('save').disabled = true; state('Menyimpan…');
  try {
    const b = await doc.save();
    if (handle && (await handle.requestPermission?.({ mode: 'readwrite' })) !== 'denied') { const w = await handle.createWritable(); await w.write(b); await w.close(); state('Tersimpan'); } else {
      const a = document.createElement('a'); a.href = URL.createObjectURL(b); a.download = name; a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 60000); state('Terunduh');
    }
    saved = true; forget();
  } catch (e) { $('save').disabled = false; state('Belum disimpan'); say(`Tidak tersimpan: ${e.message}`); }
}

// ---- a workbook
let editing = false;
async function showBook() {
  const { Grid } = await import('./xlsx.js');
  main.replaceChildren();
  grid = new Grid(doc, main, (edit) => { type(); fill(); if (edit) begin(); });
  $('tabs').replaceChildren(...doc.sheets.map((s) => { const b = document.createElement('button'); b.textContent = s.name; b.onclick = () => { type(); go(s); }; return b; }));
  go(doc.sheets[0]);
}
function go(s) { sheet = s; doc.sheets.forEach((x, i) => $('tabs').children[i].toggleAttribute('aria-current', x === s)); grid.sheet(s); fill(); }
let was = [0, 0];
function fill() { was = [...grid.at]; const [r, c] = was; $('where').textContent = colName(c) + (r + 1); $('line').value = doc.written(sheet, r, c); editing = false; }
const colName = (c) => { let s = ''; for (c++; c > 0; c = Math.floor((c - 1) / 26)) s = String.fromCharCode(65 + ((c - 1) % 26)) + s; return s; };
const begin = () => { $('line').focus(); editing = true; };
/** what stands in the box goes into the cell it belongs to */
function type() {
  if (!grid || !editing) return true;
  editing = false;
  try { if (doc.put(sheet, ...was, $('line').value)) { changed(); grid.grow(); } return true; } catch { say('Rumus itu belum benar, jadi tidak dipakai.'); $('line').value = doc.written(sheet, ...was); return false; }
}
$('line').oninput = () => { editing = true; };
$('line').onblur = () => { if (type()) $('line').value = grid ? doc.written(sheet, ...was) : ''; };
$('line').onkeydown = (e) => {
  const step = { Enter: [e.shiftKey ? -1 : 1, 0], Tab: [0, e.shiftKey ? -1 : 1] }[e.key];
  if (step) { e.preventDefault(); if (type()) { const [r, c] = was; grid.pick(r + step[0], c + step[1]); if (!matchMedia('(pointer:coarse)').matches) $('line').blur(); } } else if (e.key === 'Escape') { editing = false; fill(); $('line').blur(); }
};
document.addEventListener('keydown', (e) => {
  const cmd = e.ctrlKey || e.metaKey, k = e.key.toLowerCase();
  if (cmd && k === 's') { e.preventDefault(); save(); return; }
  if (e.key === 'F5' && doc?.play) { e.preventDefault(); doc.play(); return; }
  if (!grid || document.activeElement === $('line')) return;
  const move = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1], PageDown: [20, 0], PageUp: [-20, 0], Enter: [1, 0], Tab: [0, e.shiftKey ? -1 : 1] }[e.key];
  if (cmd && k === 'z') { e.preventDefault(); undo(); } else if (cmd && k === 'c') { navigator.clipboard?.writeText(doc.shown(sheet, ...grid.at)); } else if (move) { e.preventDefault(); grid.pick(grid.at[0] + move[0], grid.at[1] + move[1]); } else if (e.key === 'F2') begin();
  else if (e.key === 'Delete' || e.key === 'Backspace') { $('line').value = ''; editing = true; type(); } else if (e.key.length === 1 && !cmd && !e.altKey) { $('line').value = ''; begin(); }
});
document.addEventListener('paste', (e) => {
  if (!grid || (document.activeElement === $('line') && editing)) return;
  const rows = e.clipboardData.getData('text/plain').replace(/\r/g, '').replace(/\n$/, '').split('\n').map((l) => l.split('\t'));
  if (rows.length === 1 && rows[0].length === 1 && document.activeElement === $('line')) return;
  e.preventDefault();
  const [r, c] = grid.at; let n = 0;
  rows.forEach((l, i) => l.forEach((t, j) => { try { n += doc.put(sheet, r + i, c + j, t); } catch { n += doc.put(sheet, r + i, c + j, "'" + t); } }));
  if (n) { changed(); grid.grow(); fill(); }
});
function undo() { const l = doc.back(); if (!l) return; if (l[0] !== sheet) go(l[0]); changed(); grid.pick(l[1], l[2]); }

for (const b of document.querySelectorAll('[data-do]')) {
  b.onpointerdown = (e) => e.preventDefault(); // what is selected stays selected
  b.onclick = () => { const d = b.dataset.do;
    if (d === 'undo') undo(); else if (d === 'play') doc.play(); else if (d === 'copy') doc.copy().then((y) => (y ? changed() : say('Ketuk dulu slidenya.'))); else if (d === 'up' || d === 'down') { if (doc.move(d === 'up' ? -1 : 1)) changed(); else if (!doc.now) say('Ketuk dulu slidenya.'); } else if (d === 'del') { if (!doc.now) say('Ketuk dulu slidenya.'); else if (confirm('Hapus slide ini?')) { if (doc.remove()) changed(); else say('Slide terakhir tidak bisa dihapus.'); } } else if (doc.style(b.dataset.do)) changed(); else say('Pilih dulu tulisannya.'); };
}
$('save').onclick = save; $('full').onclick = () => full();
$('home').onclick = () => { type(); if (saved || confirm('Perubahan belum disimpan. Tetap tutup? Salinannya masih bisa dilanjutkan dari halaman depan.')) home(); };
addEventListener('beforeunload', (e) => { if (!saved) e.preventDefault(); });
main.ondragover = (e) => e.preventDefault();
main.ondrop = async (e) => { const f = e.dataTransfer?.files[0]; if (f) { e.preventDefault(); if (saved || confirm('Perubahan belum disimpan. Buka berkas lain?')) open(f.name, await f.arrayBuffer()); } };

home();
if (new URLSearchParams(location.search).get('open') === 'local') { history.replaceState(null, '', location.pathname); take().then((f) => { if (f) open(f.name, f.bytes ?? f); }).catch((e) => say(e.message)); }
window.launchQueue?.setConsumer(async (l) => { const h = l.files[0]; if (h) { const f = await h.getFile(); open(f.name, await f.arrayBuffer(), h); } });
if ('serviceWorker' in navigator) navigator.serviceWorker.register('sw.js').catch(() => {});
