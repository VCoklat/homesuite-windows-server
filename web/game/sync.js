// What the game page and its service worker share: the device's own copies of games and progress, and how progress
// gets to the PC and back. Everything is written here first; the PC follows as soon as it can be reached.
const Keep = (() => {
  let open = null, ready = null;
  const db = () => (open ??= new Promise((ok, no) => {
    const r = indexedDB.open('hs-game', 1);
    r.onupgradeneeded = () => { for (const s of ['rom', 'progress', 'kv']) r.result.createObjectStore(s); };
    r.onsuccess = () => { r.result.onclose = () => { open = ready = null; }; ok((ready = r.result)); };
    r.onerror = () => { open = null; no(r.error); };
  }));
  const run = async (store, mode, fn) => {
    const t = (await db()).transaction(store, mode);
    const got = fn(t.objectStore(store));
    return new Promise((ok, no) => { t.oncomplete = () => ok(got?.result); t.onerror = t.onabort = () => no(t.error); });
  };
  return {
    get: (s, k) => run(s, 'readonly', (o) => o.get(k)),
    keys: (s) => run(s, 'readonly', (o) => o.getAllKeys()),
    all: (s) => run(s, 'readonly', (o) => o.getAll()),
    set: (s, k, v) => run(s, 'readwrite', (o) => o.put(v, k)),
    del: (s, k) => run(s, 'readwrite', (o) => o.delete(k)),
    /** without waiting for anything: also from a page that is being closed */
    now(s, k, v) {
      if (!ready) return db().then(() => this.now(s, k, v));
      const t = ready.transaction(s, 'readwrite');
      t.objectStore(s).put(v, k);
      t.commit?.();
      return new Promise((ok, no) => { t.oncomplete = ok; t.onerror = t.onabort = () => no(t.error); });
    },
  };
})();

const through = async (b, s) => new Uint8Array(await new Response(new Blob([b]).stream().pipeThrough(s)).arrayBuffer());
const pack = (b) => through(b, new CompressionStream('gzip'));
const unpack = (b) => through(b, new DecompressionStream('gzip'));

// a moment as mGBA keeps it is a picture of the screen (PNG) with the rest in chunks of its own
async function pictureOf(state) {
  try {
    const i = await createImageBitmap(new Blob([state], { type: 'image/png' })), c = new OffscreenCanvas(i.width, i.height);
    c.getContext('2d').drawImage(i, 0, 0);
    return await c.convertToBlob({ type: 'image/webp', quality: 0.85 });
  } catch { return null; }
}
/** the game's save as it is at that moment ("gbAx", kind 2): its file is written a little later than the game saves */
async function saveOf(state, file) {
  const v = new DataView(state.buffer, state.byteOffset, state.byteLength);
  try {
    for (let i = 8, n; i + 12 < state.length; i += n + 12) {
      n = v.getUint32(i);
      if (v.getUint32(i + 4) !== 0x67624178 || v.getUint32(i + 8, true) !== 2) continue;
      const got = await through(state.subarray(i + 16, i + 8 + n), new DecompressionStream('deflate'));
      if (!(file?.length > got.length)) return got;
      const all = file.slice(); // behind it is the clock that some games have
      all.set(got);
      return all;
    }
  } catch (e) { console.warn(e); }
  return file;
}

const Sync = (() => {
  const url = (p) => new URL('hs-game/' + p, self.registration?.scope ?? document.baseURI).href;
  const ask = async (p, o = {}) => {
    const stop = new AbortController(), t = setTimeout(() => stop.abort(), o.ms ?? 20000);
    try {
      return await fetch(url(p), { cache: 'no-store', ...o, headers: { 'x-hs': '1', ...o.headers }, signal: stop.signal });
    } finally { clearTimeout(t); }
  };
  // a line of JSON, then the parts
  const body = async (p) => {
    const parts = [];
    if (p.save?.length) parts.push(['save', await pack(p.save)]);
    if (p.state?.length) parts.push(['state', p.state]);
    if (p.shot?.size) parts.push(['shot', new Uint8Array(await p.shot.arrayBuffer())]);
    const head = { time: Math.round(p.time), device: p.device, seconds: Math.round(p.seconds), parts: parts.map(([n, b]) => [n, b.length]) };
    return new Blob([JSON.stringify(head) + '\n', ...parts.map((x) => x[1])]);
  };
  const read = async (b) => {
    const end = b.indexOf(10), head = JSON.parse(new TextDecoder().decode(b.subarray(0, end)));
    let at = end + 1;
    const got = {};
    for (const [n, size] of head.parts) { got[n] = b.slice(at, at + size); at += size; }
    return { head, save: got.save ? await unpack(got.save) : null, state: got.state ?? null };
  };
  /** the PC's name for what is in a progress (Games::put): so this device knows its own again */
  const revOf = async (p) => {
    const parts = [p.save, p.state].flatMap((b) => [new BigUint64Array([BigInt(b?.length ?? 0)]), b ?? new Uint8Array()]);
    const sum = new Uint8Array(await crypto.subtle.digest('SHA-256', await new Blob(parts).arrayBuffer()));
    return [...sum.subarray(0, 8)].map((x) => x.toString(16).padStart(2, '0')).join('');
  };
  const busy = new Map();

  /** what the page put down in a hurry ("now:<game>") becomes this device's progress */
  async function settle(id) {
    const key = 'now:' + id, n = await Keep.get('kv', key);
    if (!n) return;
    const was = await Keep.get('progress', id);
    if (!(was?.time >= n.time)) {
      // saved in the game: the moment kept before that is older now
      const save = n.state ? await saveOf(n.state, n.save) : n.save, shot = (n.state && (await pictureOf(n.state))) ?? was?.shot ?? null;
      await Keep.set('progress', id, { ...n, rev: was?.rev ?? '', mine: was?.mine, clash: (was?.dirty && was.clash) || null, save, shot, dirty: true, stamp: n.time });
    }
    if ((await Keep.get('kv', key))?.time === n.time) await Keep.del('kv', key);
  }

  /** this device's progress to the PC. 'same' | 'sent' | 'clash' (another device went on meanwhile) | 'away' */
  async function push(id, force) {
    while (busy.has(id)) await busy.get(id);
    const doing = (async function send(again) {
      const p = await Keep.get('progress', id);
      if (!p?.dirty) return 'same';
      if (p.clash && !force) return 'clash';
      const b = await body(p), rev = await revOf(p);
      if (!p.mine?.includes(rev)) await Keep.set('progress', id, { ...p, mine: [...(p.mine ?? []).slice(-15), rev] });
      let r;
      try {
        r = await ask(`progress/${id}?base=${p.rev ?? ''}${force ? '&force' : ''}`, { method: 'PUT', body: b, keepalive: b.size < 60000, ms: 60000 });
      } catch { return 'away'; }
      if (r.status !== 200 && r.status !== 409) return 'away';
      const m = await r.json(), now = await Keep.get('progress', id);
      if (r.status === 409) {
        if (now.stamp !== p.stamp) return 'same'; // played on meanwhile: that one follows
        // the service worker was quicker with one of this device's own: this one goes on from there
        const own = now.mine?.includes(m.rev);
        await Keep.set('progress', id, own ? { ...now, rev: m.rev } : { ...now, clash: m });
        return own && !again ? send(true) : 'clash';
      }
      // played on while it was being sent: that part is still to be sent
      await Keep.set('progress', id, { ...now, rev: m.rev, clash: null, dirty: now.stamp !== p.stamp });
      return 'sent';
    })();
    busy.set(id, doing.catch(() => {}).then(() => busy.delete(id)));
    return doing;
  }

  /** this device's progress once nothing is on its way any more */
  async function settled(id) {
    while (busy.has(id)) await busy.get(id);
    return Keep.get('progress', id);
  }

  /** the PC's progress onto this device */
  async function pull(id) {
    const r = await ask('progress/' + id, { ms: 60000 });
    if (!r.ok) return null;
    const { head, save, state } = await read(new Uint8Array(await r.arrayBuffer()));
    const s = head.shot ? await ask(`shot/${id}?${head.rev}`, { ms: 30000 }).catch(() => null) : null;
    const p = { id, rev: head.rev, time: head.time, device: head.device, seconds: head.seconds, save, state, shot: s?.ok ? await s.blob() : null, dirty: false, stamp: 0 };
    await Keep.set('progress', id, p);
    return p;
  }

  /** a state saved by hand under a number */
  async function pushSlot(id, n) {
    const key = `slot:${id}:${n}`, p = await Keep.get('kv', key);
    if (!p?.dirty) return true;
    const r = await ask(`slot/${id}/${n}`, { method: 'PUT', body: await body(p), ms: 60000 }).catch(() => null);
    if (!r?.ok) return false;
    const now = await Keep.get('kv', key);
    if (now?.time === p.time) await Keep.set('kv', key, { ...now, dirty: false });
    return true;
  }

  async function pushAll() {
    let left = 0;
    for (const k of await Keep.keys('kv')) if (String(k).startsWith('now:')) await settle(k.slice(4));
    for (const p of await Keep.all('progress')) if (p.dirty && !p.clash && (await push(p.id)) === 'away') left++;
    for (const k of await Keep.keys('kv')) {
      const [kind, id, n] = String(k).split(':');
      if (kind === 'slot' && !(await pushSlot(id, n))) left++;
    }
    return left;
  }
  return { url, ask, body, push, pull, settle, settled, pushSlot, pushAll };
})();
