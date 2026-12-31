// Reads and writes zip files (.docx, .xlsx): the browser's own unpacking where it has it, else the few lines below.
const u16 = (b, i) => b[i] | (b[i + 1] << 8), u32 = (b, i) => (u16(b, i) | (u16(b, i + 2) << 16)) >>> 0;

const through = async (bytes, stream) => new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(stream)).arrayBuffer());

/** RFC 1951, for browsers without DecompressionStream('deflate-raw') (Chromium before 103). */
export function inflate(src, size) {
  let out = new Uint8Array(size || src.length * 4), o = 0, i = 0, bit = 0, n = 0;
  const need = (k) => { while (n < k) { bit |= src[i++] << n; n += 8; } };
  const bits = (k) => { if (!k) return 0; need(k); const v = bit & ((1 << k) - 1); bit >>>= k; n -= k; return v; };
  const room = (k) => { if (o + k > out.length) { const b = new Uint8Array(Math.max(out.length * 2, o + k)); b.set(out); out = b; } };
  const tree = (l) => {
    const count = new Uint16Array(16), at = new Uint16Array(16), sym = new Uint16Array(l.length);
    for (const x of l) count[x]++;
    count[0] = 0;
    for (let k = 1; k < 16; k++) at[k] = at[k - 1] + count[k - 1];
    l.forEach((x, s) => { if (x) sym[at[x]++] = s; });
    return { count, sym };
  };
  const read = (t) => {
    let code = 0, first = 0, index = 0;
    for (let k = 1; k < 16; k++) {
      code |= bits(1);
      const c = t.count[k];
      if (code - c < first) return t.sym[index + code - first];
      index += c; first = (first + c) << 1; code <<= 1;
    }
    throw new Error('berkasnya rusak');
  };
  const LB = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258], LX = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
  const DB = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577], DX = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
  for (let last = 0; !last;) {
    last = bits(1);
    const kind = bits(2);
    if (kind === 0) {
      bit = 0; n = 0;
      const k = u16(src, i); i += 4; room(k); out.set(src.subarray(i, i + k), o); o += k; i += k;
      continue;
    }
    let lit, dist;
    if (kind === 1) {
      lit = tree(Array.from({ length: 288 }, (_, s) => (s < 144 ? 8 : s < 256 ? 9 : s < 280 ? 7 : 8))); dist = tree(Array(30).fill(5));
    } else if (kind === 2) {
      const nl = bits(5) + 257, nd = bits(5) + 1, nc = bits(4) + 4, cl = Array(19).fill(0);
      for (let k = 0; k < nc; k++) cl[[16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15][k]] = bits(3);
      const t = tree(cl), l = [];
      while (l.length < nl + nd) {
        const s = read(t);
        if (s < 16) l.push(s);
        else { const v = s === 16 ? l[l.length - 1] : 0; for (let k = s === 16 ? 3 + bits(2) : s === 17 ? 3 + bits(3) : 11 + bits(7); k--;) l.push(v); }
      }
      lit = tree(l.slice(0, nl)); dist = tree(l.slice(nl));
    } else throw new Error('berkasnya rusak');
    for (;;) {
      const s = read(lit);
      if (s === 256) break;
      if (s < 256) { room(1); out[o++] = s; continue; }
      const k = LB[s - 257] + bits(LX[s - 257]), d = read(dist), back = DB[d] + bits(DX[d]);
      room(k);
      for (let j = 0; j < k; j++, o++) out[o] = out[o - back];
    }
  }
  return out.subarray(0, o);
}

const can = (() => { try { new DecompressionStream('deflate-raw'); return true; } catch { return false; } })();

let table;
function crc32(b) {
  table ??= Uint32Array.from({ length: 256 }, (_, c) => { for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
  let c = ~0;
  for (let i = 0; i < b.length; i++) c = table[(c ^ b[i]) & 255] ^ (c >>> 8);
  return ~c >>> 0;
}

export class Zip {
  /** name -> { method, crc, size, packed } or, once changed, { data } */
  parts = new Map();

  static open(bytes) {
    const z = new Zip();
    let e = bytes.length - 22;
    while (e >= 0 && u32(bytes, e) !== 0x06054b50) e--;
    if (e < 0) throw new Error(bytes[0] === 0xd0 && bytes[1] === 0xcf ? 'Berkas ini terkunci kata sandi atau berformat lama (.doc/.xls). Buka di VH Office lengkap.' : 'Berkas ini bukan dokumen Office.');
    const name = new TextDecoder();
    for (let k = u16(bytes, e + 10), p = u32(bytes, e + 16); k--;) {
      const nl = u16(bytes, p + 28), size = u32(bytes, p + 20), at = u32(bytes, p + 42);
      const from = at + 30 + u16(bytes, at + 26) + u16(bytes, at + 28);
      z.parts.set(name.decode(bytes.subarray(p + 46, p + 46 + nl)), { method: u16(bytes, p + 10), crc: u32(bytes, p + 16), size: u32(bytes, p + 24), packed: bytes.subarray(from, from + size) });
      p += 46 + nl + u16(bytes, p + 30) + u16(bytes, p + 32);
    }
    return z;
  }

  has(name) { return this.parts.has(name); }

  async bytes(name) {
    const p = this.parts.get(name);
    if (!p) return null;
    if (p.data) return p.data;
    if (p.method === 0) return p.packed;
    return can ? through(p.packed, new DecompressionStream('deflate-raw')) : inflate(p.packed, p.size);
  }

  async xml(name) {
    const b = await this.bytes(name);
    if (!b) return null;
    const d = new DOMParser().parseFromString(new TextDecoder().decode(b).replace(/^\uFEFF/, ''), 'application/xml');
    if (d.querySelector('parsererror')) throw new Error(`bagian ${name} rusak`);
    return d;
  }

  set(name, data) { this.parts.set(name, { data: typeof data === 'string' ? new TextEncoder().encode(data) : data }); }
  setXml(name, doc) {
    const s = new XMLSerializer().serializeToString(doc).replace(/^<\?xml[^>]*\?>\s*/, '');
    this.set(name, '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n' + s);
  }
  drop(name) { this.parts.delete(name); }

  /** What was not changed goes back as it came, packed. */
  async save(type) {
    const out = [], list = [], enc = new TextEncoder();
    let at = 0;
    const head = (sig, n) => { const v = new DataView(new ArrayBuffer(n)); v.setUint32(0, sig, true); return v; };
    for (const [name, p] of this.parts) {
      let { method, crc, size, packed } = p;
      if (p.data) {
        crc = crc32(p.data); size = p.data.length; method = 0; packed = p.data;
        if (can) { const d = await through(p.data, new CompressionStream('deflate-raw')); if (d.length < size) { method = 8; packed = d; } }
      }
      const n = enc.encode(name), l = head(0x04034b50, 30), c = head(0x02014b50, 46);
      for (const [v, o] of [[l, 4], [c, 6]]) {
        v.setUint16(o, 20, true); v.setUint16(o + 2, 0x800, true); v.setUint16(o + 4, method, true); v.setUint32(o + 6, 0x21 << 16, true);
        v.setUint32(o + 10, crc, true); v.setUint32(o + 14, packed.length, true); v.setUint32(o + 18, size, true); v.setUint16(o + 22, n.length, true);
      }
      c.setUint16(4, 20, true); c.setUint32(42, at, true);
      out.push(l.buffer, n, packed); list.push(c.buffer, n);
      at += 30 + n.length + packed.length;
    }
    const size = list.reduce((s, x) => s + x.byteLength, 0), e = head(0x06054b50, 22);
    e.setUint16(8, this.parts.size, true); e.setUint16(10, this.parts.size, true); e.setUint32(12, size, true); e.setUint32(16, at, true);
    return new Blob([...out, ...list, e.buffer], { type });
  }
}
