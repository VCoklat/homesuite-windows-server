// Works out a sheet's formulas. What is not known here (a rare function, a name, another file) throws Unknown: the value that
// Excel left in the file is shown then, and Excel works it out anew when the file is opened there.
export class Unknown extends Error {}
export class Err { constructor(t) { this.t = t; } toString() { return this.t; } }

export const colName = (c) => { let s = ''; for (c++; c > 0; c = Math.floor((c - 1) / 26)) s = String.fromCharCode(65 + ((c - 1) % 26)) + s; return s; };
export const colNumber = (s) => [...s].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0) - 1;
export const cellName = (r, c) => colName(c) + (r + 1);
export const cellAt = (a) => { const m = /^\$?([A-Z]{1,3})\$?(\d+)$/.exec(a); return m && [m[2] - 1, colNumber(m[1])]; };

const TOKEN = /\s*(?:("(?:[^"]|"")*")|(\d+(?:\.\d+)?(?:E[+-]?\d+)?|\.\d+)|((?:'(?:[^']|'')+'|[A-Za-z_\u00c0-\uffff][\w.\u00c0-\uffff]*)!)?(\$?[A-Z]{1,3}\$?\d+(?::\$?[A-Z]{1,3}\$?\d+)?(?![\w(])|\$?[A-Z]{1,3}:\$?[A-Z]{1,3}(?![\w(])|\$?\d+:\$?\d+)|(#(?:N\/A|REF!|VALUE!|DIV\/0!|NAME\?|NUM!|NULL!))|(TRUE|FALSE)(?![\w(.])|([A-Za-z_\\][\w.\\]*)(\()?|(<=|>=|<>|[-+*/^&=<>%(),;{}]))/gy;

const parsed = new Map();
export function parse(src) {
  let f = parsed.get(src);
  if (f) return f;
  const l = [];
  TOKEN.lastIndex = 0;
  while (TOKEN.lastIndex < src.length) {
    if (!src.slice(TOKEN.lastIndex).trim()) break;
    const m = TOKEN.exec(src);
    if (!m) throw new Unknown(src);
    if (m[1] != null) l.push({ k: 'v', v: m[1].slice(1, -1).replace(/""/g, '"') });
    else if (m[2] != null) l.push({ k: 'v', v: +m[2] });
    else if (m[4] != null) l.push(range(m[4], m[3]?.slice(0, -1).replace(/^'|'$/g, '').replace(/''/g, "'")));
    else if (m[5]) l.push({ k: 'v', v: new Err(m[5]) });
    else if (m[6]) l.push({ k: 'v', v: m[6] === 'TRUE' });
    else if (m[7]) l.push(m[8] ? { k: 'f', n: m[7].toUpperCase().replace(/^_XLFN\./, '') } : { k: 'n', n: m[7] });
    else l.push({ k: 'o', o: m[9] === ';' ? ',' : m[9] });
  }
  let i = 0;
  const op = (...o) => l[i]?.k === 'o' && o.includes(l[i].o) && l[i++].o;
  const BIN = [['=', '<>', '<', '>', '<=', '>='], ['&'], ['+', '-'], ['*', '/'], ['^']];
  const level = (n) => {
    if (n === BIN.length) return unary();
    let a = level(n + 1);
    for (let o; (o = op(...BIN[n]));) a = { k: 'b', o, a, b: level(n + 1) };
    return a;
  };
  const unary = () => {
    const o = op('-', '+');
    if (o) return { k: 'u', o, a: unary() };
    let a = atom();
    while (op('%')) a = { k: 'b', o: '/', a, b: { k: 'v', v: 100 } };
    return a;
  };
  const atom = () => {
    if (op('(')) { const a = level(0); if (!op(')')) throw new Unknown(src); return a; }
    const t = l[i++];
    if (!t || t.k === 'o') throw new Unknown(src);
    if (t.k === 'f') {
      const args = [];
      if (!op(')')) { for (;;) { args.push(l[i]?.k === 'o' && [',', ')'].includes(l[i].o) ? { k: 'v', v: null } : level(0)); if (op(')')) break; if (!op(',')) throw new Unknown(src); } }
      return { k: 'f', n: t.n, args };
    }
    return t;
  };
  f = level(0);
  if (i < l.length) throw new Unknown(src);
  parsed.set(src, f);
  return f;
}

function range(t, sheet) {
  const [a, b] = t.split(':');
  const one = (x) => { const m = /^(\$?)([A-Z]*)(\$?)(\d*)$/.exec(x); return m[2] ? { c: colNumber(m[2]), fc: !!m[1], r: m[4] ? m[4] - 1 : null, fr: !!m[3] } : { c: null, r: m[4] - 1, fr: !!m[1] }; };
  return { k: 'r', sheet, a: one(a), b: b ? one(b) : null };
}

const num = (v) => {
  if (v instanceof Err) throw v;
  if (v == null || v === '') return 0;
  if (typeof v === 'number') return v;
  if (typeof v === 'boolean') return +v;
  const n = Number(String(v).trim());
  if (Number.isNaN(n) || !String(v).trim()) throw new Err('#VALUE!');
  return n;
};
const str = (v) => { if (v instanceof Err) throw v; return v == null ? '' : typeof v === 'boolean' ? (v ? 'TRUE' : 'FALSE') : typeof v === 'number' ? String(+v.toPrecision(15)) : v; };
const yes = (v) => (typeof v === 'string' && /^(true|false)$/i.test(v) ? /^true$/i.test(v) : !!num(v));
const kindOf = (v) => (typeof v === 'number' ? 0 : typeof v === 'string' ? 1 : 2);
function compare(a, b) {
  if (a instanceof Err) throw a;
  if (b instanceof Err) throw b;
  a ??= typeof b === 'string' ? '' : typeof b === 'boolean' ? false : 0; b ??= typeof a === 'string' ? '' : typeof a === 'boolean' ? false : 0;
  if (kindOf(a) !== kindOf(b)) return kindOf(a) - kindOf(b);
  if (typeof a === 'string') { a = a.toLowerCase(); b = b.toLowerCase(); }
  return a < b ? -1 : a > b ? 1 : 0;
}
const round = (n, d, how) => { const p = 10 ** d, x = Math.abs(n) * p, e = +x.toPrecision(15); return Math.sign(n) * how(e) / p; };
/** ">5", "a*", 3: what SUMIF and its like look for */
function wanted(c) {
  if (typeof c !== 'string') return (v) => v != null && compare(v, c) === 0;
  const [, o, t] = /^(<=|>=|<>|=|<|>)?(.*)$/s.exec(c), n = t !== '' && !Number.isNaN(+t) ? +t : null;
  if (n != null) return (v) => (o === '<>' ? v !== n : typeof v === 'number' && { '<': v < n, '>': v > n, '<=': v <= n, '>=': v >= n }[o] || (!o || o === '=') && (v === n || v === t));
  if (o && !['=', '<>'].includes(o)) return (v) => typeof v === 'string' && { '<': compare(v, t) < 0, '>': compare(v, t) > 0, '<=': compare(v, t) <= 0, '>=': compare(v, t) >= 0 }[o];
  const re = new RegExp('^' + t.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/~([*?])|([*?])/g, (_, e, w) => (e ? '\\' + e : w === '*' ? '.*' : '.')) + '$', 'is');
  return (v) => (o === '<>') !== re.test(v == null ? '' : str(v));
}
const DAY = 864e5, EPOCH = Date.UTC(1899, 11, 30);
export const dateOf = (n) => new Date(EPOCH + Math.round(n * 86400) * 1000);
const serial = (y, m, d) => Math.round((Date.UTC(y, m - 1, d) - EPOCH) / DAY);

const FN = {
  SUM: (_, ...a) => nums(a).reduce((s, x) => s + x, 0), PRODUCT: (_, ...a) => nums(a).reduce((s, x) => s * x, 1),
  AVERAGE: (_, ...a) => { const l = nums(a); if (!l.length) throw new Err('#DIV/0!'); return l.reduce((s, x) => s + x, 0) / l.length; },
  MIN: (_, ...a) => { const l = nums(a); return l.length ? l.reduce((s, x) => Math.min(s, x)) : 0; }, MAX: (_, ...a) => { const l = nums(a); return l.length ? l.reduce((s, x) => Math.max(s, x)) : 0; },
  COUNT: (_, ...a) => a.flatMap(flat).filter((v) => typeof v === 'number').length, COUNTA: (_, ...a) => a.flatMap(flat).filter((v) => v != null).length, COUNTBLANK: (_, a) => flat(a).filter((v) => v == null || v === '').length,
  MEDIAN: (_, ...a) => { const l = nums(a).sort((x, y) => x - y), n = l.length; if (!n) throw new Err('#NUM!'); return n % 2 ? l[(n - 1) / 2] : (l[n / 2 - 1] + l[n / 2]) / 2; },
  STDEV: (_, ...a) => Math.sqrt(vari(nums(a), 1)), VAR: (_, ...a) => vari(nums(a), 1), STDEVP: (_, ...a) => Math.sqrt(vari(nums(a), 0)), VARP: (_, ...a) => vari(nums(a), 0),
  LARGE: (_, a, k) => nums([a]).sort((x, y) => y - x)[num(one(k)) - 1] ?? bad('#NUM!'), SMALL: (_, a, k) => nums([a]).sort((x, y) => x - y)[num(one(k)) - 1] ?? bad('#NUM!'),
  RANK: (_, v, a, o) => { const x = num(one(v)), l = nums([a]); if (!l.includes(x)) throw new Err('#N/A'); return 1 + l.filter((y) => (num(one(o ?? 0)) ? y < x : y > x)).length; },
  ROUND: (_, n, d) => round(num(one(n)), num(one(d)), Math.round), ROUNDUP: (_, n, d) => round(num(one(n)), num(one(d)), Math.ceil), ROUNDDOWN: (_, n, d) => round(num(one(n)), num(one(d)), Math.floor), TRUNC: (_, n, d) => round(num(one(n)), num(one(d ?? 0)), Math.floor),
  ABS: (_, n) => Math.abs(num(one(n))), INT: (_, n) => Math.floor(num(one(n))), SQRT: (_, n) => { const x = num(one(n)); return x < 0 ? bad('#NUM!') : Math.sqrt(x); }, POWER: (_, a, b) => num(one(a)) ** num(one(b)), EXP: (_, n) => Math.exp(num(one(n))), LN: (_, n) => Math.log(num(one(n))), LOG10: (_, n) => Math.log10(num(one(n))), LOG: (_, n, b) => Math.log(num(one(n))) / Math.log(num(one(b ?? 10))), PI: () => Math.PI, SIGN: (_, n) => Math.sign(num(one(n))),
  MOD: (_, a, b) => { const x = num(one(a)), y = num(one(b)); return y ? x - y * Math.floor(x / y) : bad('#DIV/0!'); },
  AND: (_, ...a) => a.flatMap(flat).filter((v) => v != null).every(yes), OR: (_, ...a) => a.flatMap(flat).filter((v) => v != null).some(yes), NOT: (_, a) => !yes(one(a)), TRUE: () => true, FALSE: () => false,
  LEN: (_, a) => str(one(a)).length, LEFT: (_, a, n) => str(one(a)).slice(0, num(one(n ?? 1))), RIGHT: (_, a, n) => { const s = str(one(a)), k = num(one(n ?? 1)); return k ? s.slice(-k) : ''; }, MID: (_, a, b, n) => str(one(a)).substr(num(one(b)) - 1, num(one(n))),
  UPPER: (_, a) => str(one(a)).toUpperCase(), LOWER: (_, a) => str(one(a)).toLowerCase(), PROPER: (_, a) => str(one(a)).toLowerCase().replace(/\p{L}+/gu, (w) => w[0].toUpperCase() + w.slice(1)), TRIM: (_, a) => str(one(a)).trim().replace(/ +/g, ' '), VALUE: (_, a) => num(one(a)), T: (_, a) => (typeof one(a) === 'string' ? one(a) : ''), N: (_, a) => (typeof one(a) === 'string' ? 0 : num(one(a))),
  CONCATENATE: (_, ...a) => a.map((x) => str(one(x))).join(''), CONCAT: (_, ...a) => a.flatMap(flat).map(str).join(''), TEXTJOIN: (_, d, e, ...a) => a.flatMap(flat).map(str).filter((s) => s || !yes(one(e))).join(str(one(d))), REPT: (_, a, n) => str(one(a)).repeat(num(one(n))),
  SUBSTITUTE: (_, a, b, c, n) => { const s = str(one(a)), x = str(one(b)), y = str(one(c)); if (n == null) return x ? s.split(x).join(y) : s; let k = 0; return s.split(x).reduce((p, q) => p + (++k === num(one(n)) ? y : x) + q); },
  FIND: (_, a, b, n) => { const i = str(one(b)).indexOf(str(one(a)), num(one(n ?? 1)) - 1); return i < 0 ? bad('#VALUE!') : i + 1; }, SEARCH: (_, a, b, n) => { const i = str(one(b)).toLowerCase().indexOf(str(one(a)).toLowerCase(), num(one(n ?? 1)) - 1); return i < 0 ? bad('#VALUE!') : i + 1; },
  ISBLANK: (_, a) => one(a) == null, ISNUMBER: (_, a) => typeof one(a) === 'number', ISTEXT: (_, a) => typeof one(a) === 'string',
  SUMIF: (_, a, c, s) => pick(a, one(c), s ?? a).filter((v) => typeof v === 'number').reduce((x, y) => x + y, 0), COUNTIF: (_, a, c) => { const w = wanted(one(c)); return flat(a).filter(w).length; },
  AVERAGEIF: (_, a, c, s) => { const l = pick(a, one(c), s ?? a).filter((v) => typeof v === 'number'); return l.length ? l.reduce((x, y) => x + y, 0) / l.length : bad('#DIV/0!'); },
  SUMIFS: (_, s, ...c) => many(s, c).filter((v) => typeof v === 'number').reduce((x, y) => x + y, 0), COUNTIFS: (_, ...c) => many(c[0], c).length, AVERAGEIFS: (_, s, ...c) => { const l = many(s, c).filter((v) => typeof v === 'number'); return l.length ? l.reduce((x, y) => x + y, 0) / l.length : bad('#DIV/0!'); },
  SUMPRODUCT: (_, ...a) => { const l = a.map(flat); return l[0].reduce((s, _v, i) => s + l.reduce((p, x) => p * (typeof x[i] === 'number' ? x[i] : 0), 1), 0); },
  VLOOKUP: (_, v, t, c, near) => look(one(v), t.map((r) => r[0]), near == null || yes(one(near)), (i) => t[i][num(one(c)) - 1]),
  HLOOKUP: (_, v, t, r, near) => look(one(v), t[0], near == null || yes(one(near)), (i) => t[num(one(r)) - 1]?.[i]),
  XLOOKUP: (_, v, a, b, none) => { try { return look(one(v), flat(a), false, (i) => flat(b)[i]); } catch (e) { if (none != null) return one(none); throw e; } },
  MATCH: (_, v, a, k) => { const n = k == null ? 1 : num(one(k)); if (n < 0) throw new Unknown('MATCH'); return look(one(v), flat(a), n > 0, (i) => i + 1); },
  INDEX: (_, t, r, c) => { let y = num(one(r)), x = c == null ? null : num(one(c)); if (x == null) { if (t.length === 1) { x = y; y = 1; } else x = 1; } if (!x || !y) throw new Unknown('INDEX'); return t[y - 1] && x <= t[0].length ? t[y - 1][x - 1] ?? null : bad('#REF!'); },
  DATE: (_, y, m, d) => serial(num(one(y)), num(one(m)), num(one(d))), YEAR: (_, n) => dateOf(num(one(n))).getUTCFullYear(), MONTH: (_, n) => dateOf(num(one(n))).getUTCMonth() + 1, DAY: (_, n) => dateOf(num(one(n))).getUTCDate(), WEEKDAY: (_, n, k) => { const d = dateOf(num(one(n))).getUTCDay(); return num(one(k ?? 1)) === 2 ? d || 7 : d + 1; },
  TODAY: () => { const d = new Date(); return serial(d.getFullYear(), d.getMonth() + 1, d.getDate()); }, NOW: () => { const d = new Date(); return serial(d.getFullYear(), d.getMonth() + 1, d.getDate()) + (d.getHours() * 60 + d.getMinutes()) / 1440; },
  EDATE: (_, n, m) => { const d = dateOf(num(one(n))), y = d.getUTCFullYear(), k = d.getUTCMonth() + num(one(m)); return serial(y, k + 1, Math.min(d.getUTCDate(), new Date(Date.UTC(y, k + 1, 0)).getUTCDate())); }, EOMONTH: (_, n, m) => { const d = dateOf(num(one(n))); return serial(d.getUTCFullYear(), d.getUTCMonth() + num(one(m)) + 2, 0); },
  ROW: (c, _a, node) => (node ? node.a.r + 1 + (node.a.fr ? 0 : c.dr) : c.r + 1), COLUMN: (c, _a, node) => (node ? node.a.c + 1 + (node.a.fc ? 0 : c.dc) : c.c + 1), ROWS: (_, a) => a.length, COLUMNS: (_, a) => a[0].length,
};
FN['STDEV.S'] = FN.STDEV; FN['STDEV.P'] = FN.STDEVP; FN['VAR.S'] = FN.VAR; FN['VAR.P'] = FN.VARP; FN['RANK.EQ'] = FN.RANK;
const bad = (t) => { throw new Err(t); };
const flat = (a) => (Array.isArray(a) ? a.flat() : [a]);
const one = (a) => { if (!Array.isArray(a)) return a; if (a.length === 1 && a[0].length === 1) return a[0][0]; throw new Unknown('a range'); };
/** from ranges only what is a number; what was written in the formula itself counts as one */
const nums = (l) => l.flatMap((a) => (Array.isArray(a) ? a.flat().filter((v) => { if (v instanceof Err) throw v; return typeof v === 'number'; }) : a == null ? [0] : [num(a)]));
const vari = (l, less) => { if (l.length <= less) throw new Err('#DIV/0!'); const m = l.reduce((s, x) => s + x, 0) / l.length; return l.reduce((s, x) => s + (x - m) ** 2, 0) / (l.length - less); };
const pick = (a, c, s) => { const w = wanted(c), l = flat(a), v = flat(s); if (l.length !== v.length) throw new Unknown('SUMIF'); return v.filter((_, i) => w(l[i])); };
const many = (s, c) => { const v = flat(s), k = []; for (let i = 0; i < c.length; i += 2) k.push([flat(c[i]), wanted(one(c[i + 1]))]); return v.filter((_, i) => k.every(([l, w]) => w(l[i]))); };
function look(v, l, near, got) {
  if (v instanceof Err) throw v;
  let at = -1;
  if (near) { for (let i = 0; i < l.length; i++) if (l[i] != null && kindOf(l[i]) === kindOf(v) && compare(l[i], v) <= 0) at = i; } else { const w = typeof v === 'string' ? wanted(v.replace(/^[<>=]/, '~$&').replace(/^~/, '=')) : (x) => x != null && compare(x, v) === 0; at = l.findIndex(w); }
  if (at < 0) throw new Err('#N/A');
  return got(at) ?? bad('#REF!');
}

/** `ctx`: { get(sheet, r, c), size(sheet) -> [rows, cols], r, c, dr, dc } — dr, dc: how far from where the formula was written */
export function evaluate(node, ctx) {
  const cells = (n) => {
    const at = (p, k, f, d) => (p[k] == null ? null : p[k] + (p[f] ? 0 : d));
    const [rows, cols] = ctx.size(n.sheet);
    const a = [at(n.a, 'r', 'fr', ctx.dr) ?? 0, at(n.a, 'c', 'fc', ctx.dc) ?? 0], b = n.b ? [at(n.b, 'r', 'fr', ctx.dr) ?? rows - 1, at(n.b, 'c', 'fc', ctx.dc) ?? cols - 1] : a;
    const r0 = Math.min(a[0], b[0]), r1 = Math.max(a[0], b[0]), c0 = Math.min(a[1], b[1]), c1 = Math.max(a[1], b[1]);
    if (r0 < 0 || c0 < 0) throw new Err('#REF!');
    if ((r1 - r0 + 1) * (c1 - c0 + 1) > 400000) throw new Unknown('too much');
    const out = [];
    for (let r = r0; r <= r1; r++) { const l = []; for (let c = c0; c <= c1; c++) l.push(ctx.get(n.sheet, r, c)); out.push(l); }
    return out;
  };
  const go = (n) => {
    switch (n.k) {
      case 'v': return n.v;
      case 'r': return cells(n);
      case 'u': { const v = num(one(go(n.a))); return n.o === '-' ? -v : v; }
      case 'b': {
        const a = one(go(n.a)), b = one(go(n.b));
        switch (n.o) {
          case '&': return str(a) + str(b);
          case '+': return num(a) + num(b); case '-': return num(a) - num(b); case '*': return num(a) * num(b);
          case '/': return num(b) === 0 ? (num(a), bad('#DIV/0!')) : num(a) / num(b);
          case '^': return num(a) ** num(b);
          default: { const c = compare(a, b); return { '=': c === 0, '<>': c !== 0, '<': c < 0, '>': c > 0, '<=': c <= 0, '>=': c >= 0 }[n.o]; }
        }
      }
      case 'f': {
        const x = n.args;
        if (n.n === 'IF') return yes(one(go(x[0]))) ? (x[1] ? one(go(x[1])) ?? 0 : true) : x[2] ? one(go(x[2])) ?? 0 : false;
        if (n.n === 'IFS') { for (let i = 0; i < x.length; i += 2) if (yes(one(go(x[i])))) return one(go(x[i + 1])); throw new Err('#N/A'); }
        const failed = (a) => { try { const v = one(go(a)); return v instanceof Err ? v : null; } catch (e) { if (e instanceof Err) return e; throw e; } };
        if (n.n === 'IFERROR') return failed(x[0]) ? one(go(x[1])) ?? '' : one(go(x[0]));
        if (n.n === 'IFNA') return failed(x[0])?.t === '#N/A' ? one(go(x[1])) ?? '' : one(go(x[0]));
        if (n.n === 'ISERROR') return !!failed(x[0]);
        if (n.n === 'ISNA') return failed(x[0])?.t === '#N/A';
        const f = FN[n.n];
        if (!f) throw new Unknown(n.n);
        if (n.n === 'ROW' || n.n === 'COLUMN') return f(ctx, null, x[0]?.k === 'r' ? x[0] : null);
        return f(ctx, ...x.map((a) => go(a) ?? undefined));
      }
      default: throw new Unknown(n.n);
    }
  };
  try { const v = one(go(node)); return typeof v === 'number' && !Number.isFinite(v) ? new Err('#NUM!') : v ?? 0; } catch (e) { if (e instanceof Err) return e; throw e; }
}
