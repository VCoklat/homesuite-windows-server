// An Excel workbook: shown as a grid of which only what is in sight is drawn, and changed cell by cell in the file itself.
// Charts, pivot tables, conditional colours and macros are not shown here; they stay in the file as they were.
import { Zip } from './zip.js';
import { parse, evaluate, Err, Unknown, cellName, cellAt, colName, colNumber, dateOf } from './formula.js';

const M = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main';
const R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const kids = (e, name) => (e ? [...e.children].filter((c) => c.localName === name) : []);
const kid = (e, name) => (e ? [...e.children].find((c) => c.localName === name) : undefined);
const make = (tag, cls) => { const e = document.createElement(tag); if (cls) e.className = cls; return e; };
const THEME = ['FFFFFF', '000000', 'E7E6E6', '44546A', '4472C4', 'ED7D31', 'A5A5A5', 'FFC000', '5B9BD5', '70AD47', '0563C1', '954F72'];
const INDEXED = ['000000', 'FFFFFF', 'FF0000', '00FF00', '0000FF', 'FFFF00', 'FF00FF', '00FFFF'];
const FORMATS = { 1: '0', 2: '0.00', 3: '#,##0', 4: '#,##0.00', 9: '0%', 10: '0.00%', 11: '0.00E+00', 14: 'dd/mm/yyyy', 15: 'd-mmm-yy', 16: 'd-mmm', 17: 'mmm-yy', 18: 'h:mm AM/PM', 19: 'h:mm:ss AM/PM', 20: 'h:mm', 21: 'h:mm:ss', 22: 'dd/mm/yyyy h:mm', 37: '#,##0', 38: '#,##0', 39: '#,##0.00', 40: '#,##0.00', 44: '#,##0.00', 45: 'mm:ss', 46: '[h]:mm:ss', 49: '@' };
const MONTHS = ['Januari', 'Februari', 'Maret', 'April', 'Mei', 'Juni', 'Juli', 'Agustus', 'September', 'Oktober', 'November', 'Desember'], DAYS = ['Minggu', 'Senin', 'Selasa', 'Rabu', 'Kamis', 'Jumat', 'Sabtu'];

/** A value as its cell's format shows it. Dots for thousands and a comma for decimals, as in Indonesia. */
export function show(v, code) {
  if (v == null) return '';
  if (v instanceof Err) return v.t;
  if (typeof v === 'boolean') return v ? 'TRUE' : 'FALSE';
  if (typeof v !== 'number') return String(v);
  if (!code || /^general$/i.test(code) || code === '@') return String(+v.toPrecision(Math.abs(v) >= 1e11 ? 6 : 11)).replace('.', ',').replace('e+', 'E+');
  const parts = code.split(/;(?=(?:[^"]*"[^"]*")*[^"]*$)/);
  let f = v < 0 && parts[1] ? parts[1] : v === 0 && parts[2] ? parts[2] : parts[0], n = v < 0 && parts[1] ? -v : v;
  f = f.replace(/\[(?:\$([^\]-]*)[^\]]*)\]/g, '"$1"').replace(/\[(?!h+\]|m+\]|s+\])[^\]]*\]/gi, '').replace(/_./g, ' ').replace(/\*./g, '');
  const bare = f.replace(/"[^"]*"|\\./g, '');
  if (/[ymdhs]/i.test(bare)) {
    const d = dateOf(n), pm = /am\/pm/i.test(bare), h = d.getUTCHours();
    let last = '';
    return f.replace(/"([^"]*)"|\\(.)|\[(h+)\]|am\/pm|y+|m+|d+|h+|s+(?:\.0+)?/gi, (t, q, e, H, at) => {
      if (q != null) return q; if (e) return e; if (H) { last = 'h'; return Math.floor(n * 24 + 1e-9); }
      const k = t[0].toLowerCase(), two = (x) => (t.length > 1 ? String(x).padStart(2, '0') : x);
      if (k === 'a') return h < 12 ? 'AM' : 'PM';
      if (k === 'y') return t.length > 2 ? d.getUTCFullYear() : String(d.getUTCFullYear()).slice(-2);
      if (k === 'd') { last = 'd'; return t.length > 2 ? (t.length === 3 ? DAYS[d.getUTCDay()].slice(0, 3) : DAYS[d.getUTCDay()]) : two(d.getUTCDate()); }
      if (k === 'h') { last = 'h'; return two(pm ? h % 12 || 12 : h); }
      if (k === 's') return two(d.getUTCSeconds());
      if (last === 'h' || /^[^a-z]*s/i.test(f.slice(at + t.length))) { last = ''; return two(d.getUTCMinutes()); }
      return t.length > 2 ? (t.length === 3 ? MONTHS[d.getUTCMonth()].slice(0, 3) : MONTHS[d.getUTCMonth()]) : two(d.getUTCMonth() + 1);
    });
  }
  const m = /[#0?](?:[#0?,.]*[#0?])?(?:E\+0+)?,*/i.exec(f.replace(/"[^"]*"|\\./g, (s) => '\u0001'.repeat(s.length)));
  const plain = (s) => s.replace(/"([^"]*)"/g, '$1').replace(/\\(.)/g, '$1');
  if (!m) return plain(f);
  let core = m[0];
  if (bare.includes('%')) n *= 100;
  const back = /,+$/.exec(core); if (back) { n /= 1000 ** back[0].length; core = core.slice(0, -back[0].length); }
  let s;
  if (/E\+/i.test(core)) s = n.toExponential((core.split('.')[1] ?? '').replace(/E.*/i, '').length).toUpperCase().replace(/E([+-])(\d)$/, 'E$10$2').replace('.', ',');
  else {
    const [a, b = ''] = core.split('.'), must = b.replace(/[^0]/g, '').length;
    let [i, d = ''] = Math.abs(+n.toPrecision(15)).toFixed(b.length).split('.');
    while (d.length > must && d.endsWith('0')) d = d.slice(0, -1);
    i = i.padStart(a.replace(/[^0]/g, '').length, '0');
    if (!/0/.test(a) && i === '0') i = '';
    if (a.includes(',')) i = i.replace(/\B(?=(\d{3})+$)/g, '.');
    s = (n < 0 && +(i + '.' + d) ? '-' : '') + i + (d ? ',' + d : '');
  }
  return plain(f.slice(0, m.index)) + s + plain(f.slice(m.index + m[0].length));
}

/** What somebody typed: a number (1.250.000 or 12,5 or 10%), a date (31/12/2026), TRUE, a formula, or text. */
export function typed(s) {
  const t = s.trim();
  if (!t) return { v: null };
  if (t[0] === '=' && t.length > 1) return { f: t.slice(1) };
  if (t[0] === "'") return { v: s.slice(s.indexOf("'") + 1) };
  let m = /^(-?)(?:Rp\s?)?(\d{1,3}(?:\.\d{3})+|\d+)(?:,(\d+))?\s*(%?)$/.exec(t);
  if (m && !/^0\d/.test(m[2])) { const n = +(m[1] + m[2].replace(/\./g, '') + '.' + (m[3] ?? 0)); return { v: m[4] ? n / 100 : n }; }
  m = /^-?\d+\.\d+$/.exec(t);
  if (m) return { v: +t };
  m = /^(\d{1,2})[/-](\d{1,2})[/-](\d{4})$/.exec(t);
  if (m && m[1] <= 31 && m[2] <= 12) return { v: Math.round((Date.UTC(m[3], m[2] - 1, m[1]) - Date.UTC(1899, 11, 30)) / 864e5), date: true };
  if (/^(true|false)$/i.test(t)) return { v: /^t/i.test(t) };
  return { v: s };
}

export class Xlsx {
  static TYPE = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';
  dirty = false;
  undo = [];

  static async open(bytes) {
    const x = new Xlsx();
    x.zip = Zip.open(bytes);
    const rels = await x.zip.xml('_rels/.rels');
    x.path = ([...rels.documentElement.children].find((r) => /\/officeDocument$/.test(r.getAttribute('Type')))?.getAttribute('Target') ?? 'xl/workbook.xml').replace(/^\//, '');
    x.dir = x.path.replace(/[^/]*$/, '');
    x.book = await x.zip.xml(x.path);
    if (!x.book || x.book.documentElement.localName !== 'workbook') throw new Error('Isi lembar kerjanya tidak ditemukan.');
    const to = {}, r = await x.zip.xml(x.path.replace(/([^/]*)$/, '_rels/$1.rels'));
    for (const e of r.documentElement.children) to[e.getAttribute('Id')] = e.getAttribute('Target').startsWith('/') ? e.getAttribute('Target').slice(1) : x.dir + e.getAttribute('Target');
    const ss = await x.zip.xml(x.dir + 'sharedStrings.xml');
    const text = (e) => [...e.getElementsByTagNameNS(M, 't')].filter((t) => t.parentElement.localName !== 'rPh').map((t) => t.textContent).join('');
    x.text = text;
    x.strings = ss ? kids(ss.documentElement, 'si').map(text) : [];
    x.readStyles(await x.zip.xml(x.dir + 'styles.xml'));
    x.sheets = [];
    for (const s of kids(kid(x.book.documentElement, 'sheets'), 'sheet')) {
      if (/hidden/i.test(s.getAttribute('state') ?? '')) continue;
      x.sheets.push({ name: s.getAttribute('name'), path: to[s.getAttributeNS(R, 'id')] });
    }
    x.sheets = x.sheets.filter((s) => x.zip.has(s.path) && !/chartsheets/.test(s.path));
    if (!x.sheets.length) throw new Error('Tidak ada lembar yang bisa ditampilkan.');
    // formulas look into other sheets too
    await Promise.all(x.sheets.map((s) => x.readSheet(s)));
    return x;
  }

  readStyles(d) {
    this.looks = [];
    if (!d) return;
    const root = d.documentElement, formats = { ...FORMATS };
    for (const f of kids(kid(root, 'numFmts'), 'numFmt')) formats[f.getAttribute('numFmtId')] = f.getAttribute('formatCode');
    const colour = (c) => {
      if (!c || c.getAttribute('auto')) return '';
      const rgb = c.getAttribute('rgb')?.slice(-6) ?? THEME[c.getAttribute('theme')] ?? INDEXED[c.getAttribute('indexed') % 8], t = +(c.getAttribute('tint') ?? 0);
      if (!rgb || +c.getAttribute('indexed') === 64) return '';
      const l = [0, 2, 4].map((i) => parseInt(rgb.substr(i, 2), 16)).map((v) => Math.round(t < 0 ? v * (1 + t) : v + (255 - v) * t));
      return `rgb(${l})`;
    };
    const fonts = kids(kid(root, 'fonts'), 'font').map((f) => {
      const is = (n) => { const e = kid(f, n); return e && e.getAttribute('val') !== '0'; }, c = {};
      if (is('b')) c.fontWeight = '700'; if (is('i')) c.fontStyle = 'italic';
      const deco = [is('u') && 'underline', is('strike') && 'line-through'].filter(Boolean).join(' '); if (deco) c.textDecoration = deco;
      const col = colour(kid(f, 'color')); if (col && col !== 'rgb(0,0,0)') c.color = col;
      const sz = +kid(f, 'sz')?.getAttribute('val'); if (sz && sz !== 11) c.fontSize = sz + 'pt';
      return c;
    });
    const fills = kids(kid(root, 'fills'), 'fill').map((f) => { const p = kid(f, 'patternFill'), k = p?.getAttribute('patternType'); return !k || k === 'none' || k === 'gray125' ? '' : colour(kid(p, 'fgColor')); });
    const borders = kids(kid(root, 'borders'), 'border').map((b) => { const c = {}; for (const [n, p] of [['left', 'Left'], ['right', 'Right'], ['top', 'Top'], ['bottom', 'Bottom']]) { const e = kid(b, n), s = e?.getAttribute('style'); if (s) c['border' + p] = `${/medium|thick|double/.test(s) ? 2 : 1}px ${/dash|dot/i.test(s) ? 'dashed' : 'solid'} ${colour(kid(e, 'color')) || '#222'}`; } return c; });
    this.looks = kids(kid(root, 'cellXfs'), 'xf').map((x) => {
      const css = { ...fonts[x.getAttribute('fontId')], ...borders[x.getAttribute('borderId')] }, fill = fills[x.getAttribute('fillId')], a = kid(x, 'alignment');
      if (fill) { css.background = fill; css.color ??= '#111'; }
      const h = a?.getAttribute('horizontal'); if (h && h !== 'general') css.justifyContent = { center: 'center', centerContinuous: 'center', right: 'flex-end' }[h] ?? 'flex-start';
      const v = a?.getAttribute('vertical'); css.alignItems = { center: 'center', top: 'flex-start' }[v] ?? 'flex-end';
      if (a?.getAttribute('wrapText') === '1') css.whiteSpace = 'pre-wrap';
      return { css, format: formats[x.getAttribute('numFmtId')] };
    });
  }

  async readSheet(s) {
    const d = (s.doc = await this.zip.xml(s.path)), root = d.documentElement;
    s.cells = new Map(); s.shared = {}; s.rows = 0; s.cols = 0; s.rowEl = new Map();
    const f = kid(root, 'sheetFormatPr');
    s.high = +(f?.getAttribute('defaultRowHeight') ?? 15) * 4 / 3; s.wide = Math.round(+(f?.getAttribute('defaultColWidth') ?? 8.43) * 7 + 5);
    s.w = {}; s.h = {};
    for (const c of kids(kid(root, 'cols'), 'col')) for (let i = +c.getAttribute('min'); i <= Math.min(+c.getAttribute('max'), 1000); i++) s.w[i - 1] = c.getAttribute('hidden') === '1' ? 0 : Math.round(+(c.getAttribute('width') ?? 8.43) * 7 + 5);
    let r = -1;
    for (const row of kids(kid(root, 'sheetData'), 'row')) {
      r = row.hasAttribute('r') ? +row.getAttribute('r') - 1 : r + 1;
      s.rowEl.set(r, row);
      if (row.getAttribute('hidden') === '1') s.h[r] = 0; else if (row.hasAttribute('ht')) s.h[r] = +row.getAttribute('ht') * 4 / 3;
      let c = -1;
      for (const e of row.children) {
        const at = e.getAttribute('r'); c = at ? cellAt(at)[1] : c + 1;
        const cell = this.readCell(s, e, r, c);
        s.cells.set(r * 16384 + c, cell);
        if (cell.v != null || cell.f) { s.rows = Math.max(s.rows, r + 1); s.cols = Math.max(s.cols, c + 1); }
      }
    }
    s.merged = kids(kid(root, 'mergeCells'), 'mergeCell').map((m) => { const [a, b] = m.getAttribute('ref').split(':').map(cellAt); return b ? [...a, ...b] : null; }).filter(Boolean);
    const p = kid(kid(kid(root, 'sheetViews'), 'sheetView'), 'pane');
    s.freeze = p?.getAttribute('state') === 'frozen' ? [Math.min(+(p.getAttribute('ySplit') ?? 0), 20), Math.min(+(p.getAttribute('xSplit') ?? 0), 10)] : [0, 0];
  }

  readCell(s, e, r, c) {
    const t = e.getAttribute('t'), v = kid(e, 'v')?.textContent, f = kid(e, 'f'), cell = { e, s: +(e.getAttribute('s') ?? 0) };
    if (t === 'inlineStr') cell.v = this.text(kid(e, 'is'));
    else if (v == null) cell.v = null;
    else cell.v = t === 's' ? this.strings[v] ?? '' : t === 'b' ? v === '1' : t === 'e' ? new Err(v) : t === 'str' || t === 'd' ? v : +v;
    if (f) {
      cell.kept = cell.v;
      if (f.getAttribute('t') === 'shared') {
        const si = f.getAttribute('si');
        if (f.textContent) { s.shared[si] = { f: f.textContent, r, c }; cell.f = f.textContent; cell.r0 = r; cell.c0 = c; } else if (s.shared[si]) { const m = s.shared[si]; cell.f = m.f; cell.r0 = m.r; cell.c0 = m.c; }
      } else if (f.textContent) { cell.f = f.textContent; cell.array = f.getAttribute('t') === 'array' || f.getAttribute('t') === 'dataTable'; }
    }
    return cell;
  }

  // ---- values

  value(s, r, c) {
    const x = s.cells.get(r * 16384 + c);
    if (!x) return null;
    if (!x.f || !this.dirty || x.when === this.when) return x.v;
    if (x.busy) return new Err('#REF!');
    x.busy = true;
    try {
      if (x.array) throw new Unknown('array');
      x.v = evaluate(parse(x.f), { r, c, dr: r - (x.r0 ?? r), dc: c - (x.c0 ?? c), size: (n) => { const t = n ? this.named(n) : s; return [t.rows, t.cols]; }, get: (n, y, z) => this.value(n ? this.named(n) : s, y, z) });
    } catch (e) { if (!(e instanceof Unknown || e instanceof RangeError)) throw e; x.v = x.kept ?? null; } finally { x.busy = false; }
    x.when = this.when;
    return x.v;
  }
  named(n) { const s = this.sheets.find((x) => x.name.toLowerCase() === n.toLowerCase()); if (!s) throw new Unknown(n); return s; }

  shown(s, r, c) { const x = s.cells.get(r * 16384 + c); return x ? show(this.value(s, r, c), this.looks[x.s]?.format) : ''; }

  /** What to write in the box above for a cell. A formula that is shared among cells is told as this one's own. */
  written(s, r, c) {
    const x = s.cells.get(r * 16384 + c);
    if (!x) return '';
    if (x.f) return '=' + shift(x.f, r - (x.r0 ?? r), c - (x.c0 ?? c));
    if (typeof x.v === 'number') { const f = this.looks[x.s]?.format; return f && /[ymd]/i.test(f.replace(/"[^"]*"|\[[^\]]*\]|\\./g, '')) ? show(x.v, x.v % 1 ? 'dd/mm/yyyy h:mm' : 'dd/mm/yyyy') : String(+x.v.toPrecision(15)).replace('.', ','); }
    if (typeof x.v === 'string' && typeof typed(x.v).v !== 'string') return "'" + x.v;
    return show(x.v);
  }

  put(s, r, c, text, keep = true) {
    const was = this.written(s, r, c);
    if (was === text) return false;
    const now = typed(text);
    if (now.f) {
      // names of functions and cells in capitals, and a comma between arguments, as the file has them
      now.f = now.f.replace(/"[^"]*"|'[^']*'!|[^"']+/g, (p) => (/^["']/.test(p) ? p : p.replace(/;/g, ',').replace(/\b[a-z][\w.]*(?=\()/gi, (m) => m.toUpperCase()).replace(/(^|[^\w!.])(\$?[a-z]{1,3}\$?\d+)(?![\w(])/gi, (_, q, m) => q + m.toUpperCase())));
      parse(now.f);
    }
    if (keep) this.undo.push([s, r, c, was]);
    // the others that share its formula get one of their own first
    this.unshare(s);
    let x = s.cells.get(r * 16384 + c);
    if (!x) { x = { e: this.newCell(s, r, c), s: 0 }; x.s = +(x.e.getAttribute('s') ?? 0); s.cells.set(r * 16384 + c, x); }
    const e = x.e, d = s.doc;
    for (const n of [...e.children]) if (n.localName !== 'extLst') n.remove();
    e.removeAttribute('t'); e.removeAttribute('cm'); e.removeAttribute('vm');
    delete x.f; delete x.r0; delete x.c0; delete x.kept; x.array = false;
    if (now.f) {
      x.f = now.f;
      const f = d.createElementNS(M, 'f'); f.textContent = x.f; e.append(f); x.v = null;
    } else {
      x.v = now.v;
      if (typeof x.v === 'string') { e.setAttribute('t', 'inlineStr'); const i = d.createElementNS(M, 'is'), t = d.createElementNS(M, 't'); t.textContent = x.v; if (/^\s|\s$|\n/.test(x.v)) t.setAttributeNS('http://www.w3.org/XML/1998/namespace', 'xml:space', 'preserve'); i.append(t); e.append(i); }
      else if (x.v != null) { if (typeof x.v === 'boolean') e.setAttribute('t', 'b'); const v = d.createElementNS(M, 'v'); v.textContent = String(+x.v); e.append(v); }
      if (now.date && !/[ymd]/i.test(this.looks[x.s]?.format ?? '')) this.asDate(x);
    }
    s.rows = Math.max(s.rows, r + 1); s.cols = Math.max(s.cols, c + 1);
    s.changed = true; this.dirty = true; this.when = (this.when ?? 0) + 1;
    return true;
  }

  /** A look like the cell's own, that shows a date. */
  asDate(x) { this.dates ??= {}; this.dates[x.s] ??= this.looks.push({ css: this.looks[x.s]?.css ?? {}, format: FORMATS[14], from: x.s }) - 1; x.s = this.dates[x.s]; x.e.setAttribute('s', x.s); }

  unshare(s) {
    if (s.unshared) return;
    s.unshared = true;
    for (const [k, x] of s.cells) {
      if (x.r0 == null) continue;
      const r = Math.floor(k / 16384), c = k % 16384, f = kid(x.e, 'f');
      x.f = shift(x.f, r - x.r0, c - x.c0); delete x.r0; delete x.c0;
      f.textContent = x.f; for (const a of ['t', 'si', 'ref']) f.removeAttribute(a);
    }
  }

  newCell(s, r, c) {
    const d = s.doc, data = kid(d.documentElement, 'sheetData');
    let row = s.rowEl.get(r);
    if (!row) { row = d.createElementNS(M, 'row'); row.setAttribute('r', r + 1); const next = kids(data, 'row').find((x) => +x.getAttribute('r') > r + 1); data.insertBefore(row, next ?? null); s.rowEl.set(r, row); }
    row.removeAttribute('spans');
    const e = d.createElementNS(M, 'c'); e.setAttribute('r', cellName(r, c));
    const look = row.getAttribute('customFormat') === '1' ? row.getAttribute('s') : null; if (look) e.setAttribute('s', look);
    row.insertBefore(e, [...row.children].find((x) => cellAt(x.getAttribute('r') ?? 'A1')[1] > c) ?? null);
    return e;
  }

  back() { const l = this.undo.pop(); if (l) this.put(l[0], l[1], l[2], l[3], false); return l; }

  async save() {
    if (this.dirty) {
      for (const s of this.sheets) {
        for (const [k, x] of s.cells) if (x.f && !x.array) {
          // what was worked out here goes along, for programs that do not work out themselves
          const v = this.value(s, Math.floor(k / 16384), k % 16384);
          let n = kid(x.e, 'v'); if (v == null) { n?.remove(); continue; }
          if (!n) { n = s.doc.createElementNS(M, 'v'); x.e.append(n); }
          n.textContent = v instanceof Err ? v.t : typeof v === 'boolean' ? String(+v) : String(v);
          const t = v instanceof Err ? 'e' : typeof v === 'boolean' ? 'b' : typeof v === 'string' ? 'str' : null;
          if (t) x.e.setAttribute('t', t); else x.e.removeAttribute('t');
        }
        kid(s.doc.documentElement, 'dimension')?.setAttribute('ref', `A1:${cellName(Math.max(s.rows - 1, 0), Math.max(s.cols - 1, 0))}`);
        this.zip.setXml(s.path, s.doc);
      }
      if (this.dates) {
        const st = await this.zip.xml(this.dir + 'styles.xml'), l = kid(st.documentElement, 'cellXfs');
        for (let i = kids(l, 'xf').length; i < this.looks.length; i++) { const n = kids(l, 'xf')[this.looks[i].from].cloneNode(true); n.setAttribute('numFmtId', '14'); n.setAttribute('applyNumberFormat', '1'); l.append(n); }
        l.setAttribute('count', kids(l, 'xf').length); this.zip.setXml(this.dir + 'styles.xml', st);
      }
      // Excel works everything out anew, and makes its list of what comes first again
      const root = this.book.documentElement;
      let p = kid(root, 'calcPr');
      if (!p) { p = this.book.createElementNS(M, 'calcPr'); const next = [...root.children].find((x) => ['oleSize', 'customWorkbookViews', 'pivotCaches', 'smartTagPr', 'smartTagTypes', 'webPublishing', 'fileRecoveryPr', 'webPublishObjects', 'extLst'].includes(x.localName)); root.insertBefore(p, next ?? null); }
      p.setAttribute('fullCalcOnLoad', '1');
      this.zip.setXml(this.path, this.book);
      if (this.zip.has(this.dir + 'calcChain.xml')) {
        this.zip.drop(this.dir + 'calcChain.xml');
        for (const n of ['[Content_Types].xml', this.path.replace(/([^/]*)$/, '_rels/$1.rels')]) { const d = await this.zip.xml(n); [...d.documentElement.children].filter((e) => /calcChain\.xml$/.test(e.getAttribute('PartName') ?? e.getAttribute('Target') ?? '')).forEach((e) => e.remove()); this.zip.setXml(n, d); }
      }
    }
    return this.zip.save(Xlsx.TYPE);
  }
}

/** A formula as it reads so many rows and columns further. */
export function shift(f, dr, dc) {
  if (!dr && !dc) return f;
  return f.replace(/"(?:[^"]|"")*"|'(?:[^']|'')+'!|(\$?)([A-Z]{1,3})(\$?)(\d+)(?![\w(])|\b(\$?)([A-Z]{1,3}):(\$?)([A-Z]{1,3})\b(?![\w(])/g, (t, a, c, b, r, a1, c1, a2, c2, at) => {
    if (/[\w.]/.test(f[at - 1] ?? '') && c) return t;
    if (c) return a + (a ? c : colName(colNumber(c) + dc)) + b + (b ? r : +r + dr);
    if (c1) return a1 + (a1 ? c1 : colName(colNumber(c1) + dc)) + ':' + a2 + (a2 ? c2 : colName(colNumber(c2) + dc));
    return t;
  });
}

/** The same grid for a .csv: read into a workbook, and written back as text. */
export async function fromCsv(text) {
  const first = text.split('\n', 1)[0], sep = [';', '\t', ','].map((s) => [first.split(s).length, s]).sort((a, b) => b[0] - a[0])[0][1];
  const x = await Xlsx.open(await blankXlsx()), s = x.sheets[0];
  x.csv = sep; x.eol = /\r\n/.test(text) ? '\r\n' : '\n'; x.bom = text.startsWith('\ufeff');
  let r = 0, c = 0, v = '', q = false;
  const end = () => { if (v !== '') { const n = v.trim() !== '' && /^-?(?:0|[1-9]\d{0,14})(?:\.\d+)?$/.test(v) ? +v : v; s.cells.set(r * 16384 + c, { e: null, s: 0, v: n, raw: v }); s.rows = Math.max(s.rows, r + 1); s.cols = Math.max(s.cols, c + 1); } v = ''; };
  text = text.replace(/^\ufeff/, '');
  for (let i = 0; i < text.length; i++) {
    const h = text[i];
    if (q) { if (h === '"') { if (text[i + 1] === '"') { v += '"'; i++; } else q = false; } else v += h; } else if (h === '"' && v === '') q = true;
    else if (h === sep) { end(); c++; } else if (h === '\n') { end(); r++; c = 0; } else if (h !== '\r') v += h;
  }
  end();
  x.put = (s2, r2, c2, t, keep = true) => {
    const was = x.written(s2, r2, c2); if (was === t) return false; if (keep) x.undo.push([s2, r2, c2, was]);
    const n = typed(t); if (n.f || n.v == null || n.date) n.v = t; s2.cells.set(r2 * 16384 + c2, { e: null, s: 0, v: n.v, raw: typeof n.v === 'number' ? String(n.v) : n.v });
    s2.rows = Math.max(s2.rows, r2 + 1); s2.cols = Math.max(s2.cols, c2 + 1); x.dirty = true; return true;
  };
  x.save = async () => {
    const l = [];
    for (let i = 0; i < s.rows; i++) { const row = []; for (let k = 0; k < s.cols; k++) { const t = s.cells.get(i * 16384 + k)?.raw ?? ''; row.push(/["\n\r]/.test(t) || t.includes(sep) ? '"' + t.replace(/"/g, '""') + '"' : t); } l.push(row.join(sep)); }
    return new Blob([(x.bom ? '\ufeff' : '') + l.join(x.eol) + x.eol], { type: 'text/csv' });
  };
  return x;
}

export async function blankXlsx() {
  const z = new Zip(), x = (s) => '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n' + s, P = 'http://schemas.openxmlformats.org/package/2006';
  z.set('[Content_Types].xml', x(`<Types xmlns="${P}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${Xlsx.TYPE}.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>`));
  z.set('_rels/.rels', x(`<Relationships xmlns="${P}/relationships"><Relationship Id="rId1" Type="${R}/officeDocument" Target="xl/workbook.xml"/></Relationships>`));
  z.set('xl/_rels/workbook.xml.rels', x(`<Relationships xmlns="${P}/relationships"><Relationship Id="rId1" Type="${R}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${R}/styles" Target="styles.xml"/></Relationships>`));
  z.set('xl/workbook.xml', x(`<workbook xmlns="${M}" xmlns:r="${R}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>`));
  z.set('xl/styles.xml', x(`<styleSheet xmlns="${M}"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs></styleSheet>`));
  z.set('xl/worksheets/sheet1.xml', x(`<worksheet xmlns="${M}"><sheetData/></worksheet>`));
  return new Uint8Array(await (await z.save('')).arrayBuffer());
}

/** Draws a sheet into `box`: only the cells in sight, and the ones that were frozen. */
export class Grid {
  constructor(book, box, picked) {
    this.book = book; this.box = box; this.picked = picked; this.at = [0, 0];
    this.inner = make('div', 'cells'); this.box.replaceChildren(this.inner);
    this.box.onscroll = () => { this.soon ||= requestAnimationFrame(() => { this.soon = 0; this.draw(); }); };
    this.watch = new ResizeObserver(() => this.draw()); this.watch.observe(box);
    this.inner.onclick = (e) => { const c = e.target.closest('[data-r]'); if (c) this.pick(+c.dataset.r, +c.dataset.c); };
    this.inner.ondblclick = (e) => { if (e.target.closest('[data-r]')) picked(true); };
  }
  sheet(s) {
    this.s = s; this.at = [0, 0];
    this.nr = Math.max(s.rows + 30, 60); this.nc = Math.max(s.cols + 6, 14);
    this.measure(); this.box.scrollTo(0, 0); this.draw(true); this.picked();
  }
  measure() {
    const { s } = this;
    this.y = new Float64Array(this.nr + 1); for (let r = 0; r < this.nr; r++) this.y[r + 1] = this.y[r] + (s.h[r] ?? s.high);
    this.x = new Float64Array(this.nc + 1); for (let c = 0; c < this.nc; c++) this.x[c + 1] = this.x[c] + (s.w[c] ?? s.wide);
    this.inner.style.width = this.x[this.nc] + 48 + 'px'; this.inner.style.height = this.y[this.nr] + 24 + 'px';
    this.over = new Map(); this.span = new Map();
    for (const m of s.merged) { this.span.set(m[0] * 16384 + m[1], m); if ((m[2] - m[0]) * (m[3] - m[1]) < 5000) for (let r = m[0]; r <= m[2]; r++) for (let c = m[1]; c <= m[3]; c++) if (r !== m[0] || c !== m[1]) this.over.set(r * 16384 + c, m); }
  }
  find(l, v) { let a = 0, b = l.length - 1; while (a < b) { const m = (a + b) >> 1; if (l[m + 1] <= v) a = m + 1; else b = m; } return a; }
  draw() {
    const { box, s, x, y } = this;
    if (!s) return;
    const top = box.scrollTop, left = box.scrollLeft, [fr, fc] = s.freeze, r0 = Math.max(this.find(y, top) - 2, 0), r1 = Math.min(this.find(y, top + box.clientHeight) + 3, this.nr), c0 = Math.max(this.find(x, left) - 1, 0), c1 = Math.min(this.find(x, left + box.clientWidth) + 2, this.nc);
    const l = [], cell = (r, c, sy, sx) => {
      const k = r * 16384 + c, m = this.span.get(k);
      if (this.over.has(k) || y[r + 1] === y[r] || x[c + 1] === x[c]) return;
      const cl = s.cells.get(k), e = make('div', 'c'), look = cl && this.book.looks[cl.s], b = m ?? [r, c, r, c];
      e.dataset.r = r; e.dataset.c = c;
      e.style.cssText = `left:${x[c] + 48 + (sx ? left : 0)}px;top:${y[r] + 24 + (sy ? top : 0)}px;width:${x[Math.min(b[3] + 1, this.nc)] - x[c]}px;height:${y[Math.min(b[2] + 1, this.nr)] - y[r]}px`;
      if (look) Object.assign(e.style, look.css);
      if (cl) { const v = this.book.value(s, r, c); if (v != null) { e.textContent = this.book.shown(s, r, c); if (!look?.css.justifyContent) e.style.justifyContent = typeof v === 'number' ? 'flex-end' : typeof v === 'string' ? 'flex-start' : 'center'; if (typeof v === 'number') { e.classList.add('n'); if (!look?.css.whiteSpace) this.fits(e, c, b, look); } else if (!m && !look?.css.whiteSpace && !s.cells.get(k + 1)?.v) e.classList.add('spill'); } }
      if (sx || sy) e.classList.add(sx && sy ? 'f2' : 'f1');
      if (r === this.at[0] && c === this.at[1]) e.classList.add('at');
      l.push(e);
    };
    const rows = [], cols = [];
    for (let r = r0; r < r1; r++) rows.push(r); for (let c = c0; c < c1; c++) cols.push(c);
    // merged ones that begin above or left of what is in sight
    for (const m of s.merged) if ((m[0] < r0 || m[1] < c0) && m[2] >= r0 && m[0] < r1 && m[3] >= c0 && m[1] < c1) cell(m[0], m[1]);
    for (const r of rows) if (r >= fr) for (const c of cols) if (c >= fc) cell(r, c);
    for (let r = 0; r < fr; r++) for (const c of cols) if (c >= fc) cell(r, c, true);
    for (const r of rows) if (r >= fr) for (let c = 0; c < fc; c++) cell(r, c, false, true);
    for (let r = 0; r < fr; r++) for (let c = 0; c < fc; c++) cell(r, c, true, true);
    const head = (t, cls, css) => { const e = make('div', 'h ' + cls); e.textContent = t; e.style.cssText = css; l.push(e); };
    for (const c of new Set([...cols, ...Array(fc).keys()])) if (x[c + 1] > x[c]) head(colName(c), (c < fc ? 'fz' : '') + (c === this.at[1] ? ' on' : ''), `left:${x[c] + 48 + (c < fc ? left : 0)}px;top:${top}px;width:${x[c + 1] - x[c]}px;height:24px`);
    for (const r of new Set([...rows, ...Array(fr).keys()])) if (y[r + 1] > y[r]) head(r + 1, (r < fr ? 'fz' : '') + (r === this.at[0] ? ' on' : ''), `left:${left}px;top:${y[r] + 24 + (r < fr ? top : 0)}px;width:48px;height:${y[r + 1] - y[r]}px`);
    head('', 'corner', `left:${left}px;top:${top}px;width:48px;height:24px`);
    this.inner.replaceChildren(...l);
  }
  /** A number that is cut off reads as another number: its column gets wider, or it is not shown, as in Excel. */
  fits(e, c, b, look) {
    this.pen ??= document.createElement('canvas').getContext('2d');
    this.pen.font = `${look?.css.fontWeight ?? 400} ${look?.css.fontSize ?? '11pt'} Carlito, Arimo, Arial, sans-serif`;
    const need = Math.ceil(this.pen.measureText(e.textContent).width) + 8;
    if (need <= this.x[Math.min(b[3] + 1, this.nc)] - this.x[c]) return;
    if (this.s.w[c] == null && need < 300) { this.s.w[c] = need; this.wider ||= requestAnimationFrame(() => { this.wider = 0; this.measure(); this.draw(); }); } else e.textContent = '###';
  }
  pick(r, c) {
    const m = this.over.get(r * 16384 + c); if (m) [r, c] = m;
    this.at = [Math.max(0, Math.min(r, this.nr - 1)), Math.max(0, Math.min(c, this.nc - 1))]; [r, c] = this.at;
    const { box, x, y, s } = this, ft = y[s.freeze[0]], fl = x[s.freeze[1]];
    if (r >= s.freeze[0]) { if (y[r] < box.scrollTop + ft) box.scrollTop = y[r] - ft; else if (y[r + 1] + 24 > box.scrollTop + box.clientHeight) box.scrollTop = y[r + 1] + 24 - box.clientHeight; }
    if (c >= s.freeze[1]) { if (x[c] < box.scrollLeft + fl) box.scrollLeft = x[c] - fl; else if (x[c + 1] + 48 > box.scrollLeft + box.clientWidth) box.scrollLeft = x[c + 1] + 48 - box.clientWidth; }
    this.draw(); this.picked();
  }
  grow() { const { s } = this; if (s.rows + 10 > this.nr || s.cols + 3 > this.nc) { this.nr = Math.max(this.nr, s.rows + 30); this.nc = Math.max(this.nc, s.cols + 6); this.measure(); } this.draw(); }
}
