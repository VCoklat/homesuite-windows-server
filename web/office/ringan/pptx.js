// A PowerPoint file: every slide as it looks, its text changed where it stands, slides copied, moved and taken out, and shown
// over the whole screen. Animations, charts, SmartArt, sound and notes are not shown here; they stay in the file as they were.
import { Zip } from './zip.js';

const A = 'http://schemas.openxmlformats.org/drawingml/2006/main', P = 'http://schemas.openxmlformats.org/presentationml/2006/main';
const R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const kids = (e, name) => (e ? [...e.children].filter((c) => c.localName === name) : []);
const kid = (e, name) => (e ? [...e.children].find((c) => c.localName === name) : undefined);
const at = (e, ...path) => path.reduce((x, n) => kid(x, n), e);
const make = (tag, cls) => { const e = document.createElement(tag); if (cls) e.className = cls; return e; };
const num = (e, a) => (e?.hasAttribute(a) ? +e.getAttribute(a) : null);
const PX = 9525; // EMU in a pixel

const up = (from, to) => (to.startsWith('/') ? to.slice(1) : new URL(to, 'http://x/' + from).pathname.slice(1));
const relsOf = (path) => path.replace(/([^/]*)$/, '_rels/$1.rels');

export class Pptx {
  static TYPE = 'application/vnd.openxmlformats-officedocument.presentationml.presentation';
  dirty = false;

  static async open(bytes) {
    const d = new Pptx();
    d.zip = Zip.open(bytes); d.urls = [];
    const main = [...(await d.zip.xml('_rels/.rels')).documentElement.children].find((r) => /\/officeDocument$/.test(r.getAttribute('Type')));
    d.path = main.getAttribute('Target').replace(/^\//, '');
    d.book = await d.zip.xml(d.path);
    if (d.book?.documentElement.localName !== 'presentation') throw new Error('Isi presentasinya tidak ditemukan.');
    d.relDoc = await d.zip.xml(relsOf(d.path));
    d.rels = d.links(d.relDoc, d.path);
    const size = kid(d.book.documentElement, 'sldSz');
    d.w = +size.getAttribute('cx') / PX; d.h = +size.getAttribute('cy') / PX;
    d.parts = {};
    d.slides = [];
    for (const s of kids(kid(d.book.documentElement, 'sldIdLst'), 'sldId')) { const r = d.rels[s.getAttributeNS(R, 'id')]; if (r) d.slides.push({ id: s, ...(await d.part(r.to)) }); }
    if (!d.slides.length) throw new Error('Presentasinya kosong.');
    return d;
  }

  links(doc, path) { const l = {}; for (const r of doc?.documentElement.children ?? []) l[r.getAttribute('Id')] = { type: r.getAttribute('Type').split('/').pop(), to: r.getAttribute('TargetMode') === 'External' ? null : up(path, r.getAttribute('Target')), url: r.getAttribute('Target') }; return l; }

  /** a slide, its layout, its master or its colours, each read once */
  async part(path) {
    if (this.parts[path]) return this.parts[path];
    const p = { path, doc: await this.zip.xml(path) };
    this.parts[path] = p;
    p.rels = this.links(await this.zip.xml(relsOf(path)), path);
    const above = Object.values(p.rels).find((r) => r.type === { sld: 'slideLayout', sldLayout: 'slideMaster', sldMaster: 'theme' }[p.doc.documentElement.localName]);
    if (above) p.up = await this.part(above.to);
    return p;
  }

  // ---- colours

  chain(s) { const l = []; for (let p = s; p; p = p.up) l.push(p); return l; }
  scheme(s, name) {
    const l = this.chain(s), theme = l[l.length - 1].doc, map = kid(l.find((p) => p.doc.documentElement.localName === 'sldMaster')?.doc.documentElement, 'clrMap');
    name = map?.getAttribute(name) ?? name;
    const c = at(theme.documentElement, 'themeElements', 'clrScheme', name)?.firstElementChild;
    return c?.getAttribute('lastClr') ?? (/^[0-9a-f]{6}$/i.test(c?.getAttribute('val')) ? c.getAttribute('val') : '000000');
  }
  colour(s, e, ph) {
    const c = e && [...e.children].find((x) => /Clr$/.test(x.localName));
    if (!c) return null;
    let v = c.localName === 'srgbClr' ? c.getAttribute('val') : c.localName === 'sysClr' ? c.getAttribute('lastClr') ?? '000000' : c.localName === 'schemeClr' ? (c.getAttribute('val') === 'phClr' ? ph ?? '000000' : this.scheme(s, c.getAttribute('val'))) : c.localName === 'prstClr' ? { white: 'FFFFFF', black: '000000', red: 'FF0000', blue: '0000FF', green: '008000', yellow: 'FFFF00' }[c.getAttribute('val')] ?? '808080' : '808080';
    let [r, g, b] = [0, 2, 4].map((i) => parseInt(v.substr(i, 2), 16) / 255), alpha = 1;
    for (const m of c.children) {
      const k = +m.getAttribute('val') / 1e5;
      if (m.localName === 'alpha') alpha = k;
      else if (m.localName === 'tint') [r, g, b] = [r, g, b].map((x) => x * k + 1 - k);
      else if (m.localName === 'shade') [r, g, b] = [r, g, b].map((x) => x * k);
      else if (m.localName === 'lumMod' || m.localName === 'lumOff') {
        const hi = Math.max(r, g, b), lo = Math.min(r, g, b); let l = (hi + lo) / 2, h = 0; const d = hi - lo, sat = d ? d / (1 - Math.abs(2 * l - 1)) : 0;
        if (d) h = hi === r ? ((g - b) / d + 6) % 6 : hi === g ? (b - r) / d + 2 : (r - g) / d + 4;
        l = Math.max(0, Math.min(1, m.localName === 'lumMod' ? l * k : l + k));
        const q = (1 - Math.abs(2 * l - 1)) * sat, x = q * (1 - Math.abs((h % 2) - 1)), z = l - q / 2;
        [r, g, b] = [[q, x, 0], [x, q, 0], [0, q, x], [0, x, q], [x, 0, q], [q, 0, x]][Math.floor(h) % 6].map((y) => y + z);
      }
    }
    return `rgba(${[r, g, b].map((x) => Math.round(x * 255))},${alpha})`;
  }
  /** the fill among an element's children: css for `background`, '' for none, null where it says nothing */
  async fill(s, e, ph) {
    for (const f of e?.children ?? []) {
      if (f.localName === 'noFill') return '';
      if (f.localName === 'solidFill') return this.colour(s, f, ph);
      if (f.localName === 'gradFill') { const l = kids(kid(f, 'gsLst'), 'gs').map((g) => `${this.colour(s, g, ph)} ${+g.getAttribute('pos') / 1000}%`); return `linear-gradient(${90 + (num(kid(f, 'lin'), 'ang') ?? 5400000) / 60000}deg, ${l})`; }
      if (f.localName === 'blipFill') { const u = await this.image(s, kid(f, 'blip')); return u ? `center/100% 100% no-repeat url("${u}")` : null; }
      if (f.localName === 'pattFill') return this.colour(s, kid(f, 'bgClr'), ph);
    }
    return null;
  }
  async image(s, blip) {
    const r = s.rels[blip?.getAttributeNS(R, 'embed')];
    if (!r?.to) return null;
    this.pictures ??= {};
    return (this.pictures[r.to] ??= (async () => {
      const kind = { png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', svg: 'image/svg+xml', webp: 'image/webp', bmp: 'image/bmp' }[r.to.split('.').pop().toLowerCase()], b = kind && (await this.zip.bytes(r.to));
      if (!b) return null;
      const u = URL.createObjectURL(new Blob([b], { type: kind })); this.urls.push(u); return u;
    })());
  }

  // ---- a slide

  async slide(s) {
    const box = make('div', 'slide');
    box.style.width = this.w + 'px'; box.style.height = this.h + 'px';
    const l = this.chain(s).filter((p) => p.doc.documentElement.localName !== 'theme');
    for (const p of l) {
      const bg = at(p.doc.documentElement, 'cSld', 'bg'); if (!bg) continue;
      const pr = kid(bg, 'bgPr'), ref = kid(bg, 'bgRef');
      box.style.background = (pr ? await this.fill(p, pr) : this.colour(p, ref)) || '#fff';
      break;
    }
    // what master and layout draw themselves: their own pictures and shapes, not the empty places for text
    const hidden = (p) => p.doc.documentElement.getAttribute('showMasterSp') === '0';
    const drawn = l.length > 2 && !hidden(s) ? (hidden(l[1]) ? [l[1]] : [l[2], l[1]]) : [];
    for (const p of drawn) await this.tree(p, at(p.doc.documentElement, 'cSld', 'spTree'), box, false);
    await this.tree(s, at(s.doc.documentElement, 'cSld', 'spTree'), box, true);
    return box;
  }

  async tree(s, tree, box, own) {
    for (const e of tree?.children ?? []) {
      const ph = [...e.children].map((c) => at(c, 'nvPr', 'ph')).find(Boolean);
      if (ph && !own) continue;
      const got = await this.shape(s, e, ph, own);
      if (got) box.append(got);
    }
  }

  /** The place on layout and master that a placeholder takes its size and letters from. */
  places(s, ph) {
    if (!ph) return [];
    const type = ph.getAttribute('type') ?? 'body', idx = ph.getAttribute('idx'), same = { ctrTitle: 'title', subTitle: 'body' };
    return this.chain(s).slice(1).filter((p) => p.doc.documentElement.localName !== 'theme').map((p) => {
      const l = [...p.doc.getElementsByTagNameNS(P, 'ph')], t = (x) => x.getAttribute('type') ?? 'body';
      const hit = (idx && p.doc.documentElement.localName === 'sldLayout' && l.find((x) => x.getAttribute('idx') === idx)) || l.find((x) => t(x) === type) || l.find((x) => t(x) === (same[type] ?? type)) || (/^(obj|tbl|pic|chart|dgm|media)$/.test(type) || idx ? l.find((x) => t(x) === 'body') : null);
      return hit?.closest('sp, pic') ?? hit?.parentElement.parentElement.parentElement;
    }).filter(Boolean);
  }

  place(x, e) {
    const o = kid(x, 'off'), z = kid(x, 'ext'), turn = (num(x, 'rot') ?? 0) / 60000;
    Object.assign(e.style, { left: +o.getAttribute('x') / PX + 'px', top: +o.getAttribute('y') / PX + 'px', width: +z.getAttribute('cx') / PX + 'px', height: +z.getAttribute('cy') / PX + 'px' });
    const flip = `${x.getAttribute('flipH') === '1' ? ' scaleX(-1)' : ''}${x.getAttribute('flipV') === '1' ? ' scaleY(-1)' : ''}`;
    if (turn || flip) e.style.transform = `rotate(${turn}deg)${flip}`;
    return flip;
  }

  async shape(s, e, ph, own) {
    if (e.localName === 'AlternateContent') { const c = kid(e, 'Fallback')?.firstElementChild ?? kid(e, 'Choice')?.firstElementChild; return c ? this.shape(s, c, null, own) : null; }
    if (!['sp', 'pic', 'grpSp', 'graphicFrame', 'cxnSp'].includes(e.localName)) return null;
    const from = this.places(s, ph), pr = kid(e, 'spPr') ?? kid(e, 'grpSpPr'), box = make('div', 'shape');
    if (kid(e.firstElementChild, 'cNvPr')?.getAttribute('hidden') === '1') return null;
    const x = kid(pr, 'xfrm') ?? kid(e, 'xfrm') ?? from.map((p) => at(p, 'spPr', 'xfrm')).find(Boolean);
    if (!x || !kid(x, 'off')) return null;
    const flip = this.place(x, box);
    if (e.localName === 'grpSp') {
      const o = kid(x, 'chOff'), z = kid(x, 'chExt'), in_ = make('div', 'group');
      if (o && z) in_.style.transform = `scale(${kid(x, 'ext').getAttribute('cx') / (+z.getAttribute('cx') || 1)}, ${kid(x, 'ext').getAttribute('cy') / (+z.getAttribute('cy') || 1)}) translate(${-o.getAttribute('x') / PX}px, ${-o.getAttribute('y') / PX}px)`;
      await this.tree(s, e, in_, own); box.append(in_); return box;
    }
    if (e.localName === 'graphicFrame') {
      const t = [...e.getElementsByTagNameNS(A, 'tbl')][0];
      if (t) box.append(await this.table(s, t, own)); else { box.classList.add('other'); box.textContent = 'Bagan atau diagram: lihat di VH Office lengkap'; }
      return box;
    }
    const style = kid(e, 'style'), geom = kid(pr, 'prstGeom')?.getAttribute('prst') ?? (kid(pr, 'custGeom') ? 'custom' : from.map((p) => at(p, 'spPr', 'prstGeom')?.getAttribute('prst')).find(Boolean) ?? 'rect');
    const ref = kid(style, 'fillRef');
    let fill = await this.fill(s, pr);
    if (fill == null) for (const p of from) if ((fill = await this.fill(s, kid(p, 'spPr'))) != null) break;
    if (fill == null && ref && ref.getAttribute('idx') !== '0') fill = this.colour(s, ref);
    const ln = kid(pr, 'ln'), lref = kid(style, 'lnRef');
    const line = ln && kid(ln, 'noFill') ? null : (ln && this.colour(s, kid(ln, 'solidFill'))) ?? (lref && lref.getAttribute('idx') !== '0' ? this.colour(s, lref) : null), thick = Math.max((num(ln, 'w') ?? 9525) / PX, 1);
    if (e.localName === 'pic') {
      const u = await this.image(s, at(e, 'blipFill', 'blip')), crop = at(e, 'blipFill', 'srcRect');
      if (u) { const i = make('img'); i.src = u; i.draggable = false; const c = (k) => (num(crop, k) ?? 0) / 1e5, w = 1 - c('l') - c('r'), h = 1 - c('t') - c('b'); Object.assign(i.style, { width: 100 / w + '%', height: 100 / h + '%', left: -100 * c('l') / w + '%', top: -100 * c('t') / h + '%' }); box.append(i); box.classList.add('pic'); } else { box.classList.add('other'); box.textContent = 'Gambar: lihat di VH Office lengkap'; }
    } else if (e.localName === 'cxnSp' || geom === 'line' || /^(straight|bent|curved)Connector/.test(geom)) {
      const w = parseFloat(box.style.width), h = parseFloat(box.style.height);
      box.innerHTML = `<svg width="${w || 1}" height="${h || 1}" overflow="visible"><line x1="0" y1="0" x2="${w}" y2="${h}"/></svg>`;
      box.querySelector('line').setAttribute('style', `stroke:${line ?? '#666'};stroke-width:${thick}`);
      return box;
    } else {
      const poly = { triangle: '50% 0,100% 100%,0 100%', rtTriangle: '0 0,100% 100%,0 100%', diamond: '50% 0,100% 50%,50% 100%,0 50%', rightArrow: '0 25%,65% 25%,65% 0,100% 50%,65% 100%,65% 75%,0 75%', leftArrow: '100% 25%,35% 25%,35% 0,0 50%,35% 100%,35% 75%,100% 75%', downArrow: '25% 0,75% 0,75% 65%,100% 65%,50% 100%,0 65%,25% 65%', upArrow: '25% 100%,75% 100%,75% 35%,100% 35%,50% 0,0 35%,25% 35%', homePlate: '0 0,75% 0,100% 50%,75% 100%,0 100%', chevron: '0 0,75% 0,100% 50%,75% 100%,0 100%,25% 50%', parallelogram: '25% 0,100% 0,75% 100%,0 100%', hexagon: '25% 0,75% 0,100% 50%,75% 100%,25% 100%,0 50%', pentagon: '50% 0,100% 38%,82% 100%,18% 100%,0 38%' }[geom];
      const b = make('div', 'back');
      if (fill) b.style.background = fill;
      if (line) b.style.border = `${thick}px solid ${line}`;
      if (/ellipse|oval/.test(geom)) b.style.borderRadius = '50%';
      else if (/round/i.test(geom)) b.style.borderRadius = Math.min(parseFloat(box.style.width), parseFloat(box.style.height)) * (+(at(pr, 'prstGeom', 'avLst')?.firstElementChild?.getAttribute('fmla')?.split(' ')[1] ?? 16667) / 1e5) + 'px';
      if (poly) b.style.clipPath = `polygon(${poly})`;
      if (fill || line) box.append(b);
    }
    const body = kid(e, 'txBody');
    if (body) { const t = this.text(s, body, from, ph, own, kid(style, 'fontRef')); if (flip) t.style.transform = flip; box.append(t); }
    return box;
  }

  text(s, body, from, ph, own, font) {
    const out = make('div', 'text'), prs = [kid(body, 'bodyPr'), ...from.map((p) => at(p, 'txBody', 'bodyPr'))], of = (a) => prs.map((p) => p?.getAttribute(a)).find((v) => v != null);
    const inset = (a, d) => (of(a) ?? d) / PX + 'px';
    out.style.padding = `${inset('tIns', 45720)} ${inset('rIns', 91440)} ${inset('bIns', 45720)} ${inset('lIns', 91440)}`;
    out.style.justifyContent = { ctr: 'center', b: 'flex-end' }[of('anchor')] ?? 'flex-start';
    if (of('wrap') === 'none') out.classList.add('one');
    const small = (num(kid(kid(body, 'bodyPr'), 'normAutofit'), 'fontScale') ?? 1e5) / 1e5;
    const master = this.chain(s).find((p) => p.doc.documentElement.localName === 'sldMaster')?.doc.documentElement, type = ph?.getAttribute('type') ?? (ph ? 'body' : null);
    const styles = kid(kid(master, 'txStyles'), /title/i.test(type) && type !== 'subTitle' ? 'titleStyle' : ph && !/^(dt|ftr|sldNum)$/.test(type) ? 'bodyStyle' : 'otherStyle');
    const base = kid(this.book.documentElement, 'defaultTextStyle');
    const lists = [base, styles, ...from.slice().reverse().map((p) => at(p, 'txBody', 'lstStyle')), kid(body, 'lstStyle')];
    const ctx = { s, lists, small, own, font: font && this.colour(s, font), n: {} };
    for (const p of kids(body, 'p')) out.append(this.paragraph(p, ctx));
    return out;
  }

  paragraph(p, ctx) {
    const { s, lists, small, own } = ctx, pPr = kid(p, 'pPr'), lvl = num(pPr, 'lvl') ?? 0, prs = [...lists.map((l) => kid(l, `lvl${lvl + 1}pPr`)), pPr].filter(Boolean);
    const last = (f) => { for (let i = prs.length; i--;) { const v = f(prs[i]); if (v != null) return v; } return null; };
    const e = make('p');
    e._p = p; e._ctx = ctx;
    const defs = prs.map((x) => kid(x, 'defRPr')).filter(Boolean);
    Object.assign(e.style, this.letters(s, [...defs], small, ctx.font));
    e.style.textAlign = { ctr: 'center', r: 'right', just: 'justify' }[last((x) => x.getAttribute('algn'))] ?? 'left';
    const ml = last((x) => num(x, 'marL')) ?? 0, ind = last((x) => num(x, 'indent')) ?? 0;
    if (ml) e.style.paddingLeft = ml / PX + 'px';
    if (ind) e.style.textIndent = ind / PX + 'px';
    const gap = (n) => last((x) => { const g = kid(x, n), a = num(kid(g, 'spcPts'), 'val'), b = num(kid(g, 'spcPct'), 'val'); return a != null ? a / 75 + 'px' : b != null ? b / 1e5 + 'em' : null; });
    e.style.marginTop = gap('spcBef') ?? '0';
    const ls = last((x) => num(at(x, 'lnSpc', 'spcPct'), 'val')); e.style.lineHeight = (1.2 * (ls ?? 1e5) / 1e5).toFixed(2);
    const dot = last((x) => { if (kid(x, 'buNone')) return ''; const c = kid(x, 'buChar'), a = kid(x, 'buAutoNum'); return c ? c.getAttribute('char') : a ? a : null; });
    const runs = [...p.children].some((r) => ['r', 'fld'].includes(r.localName));
    if (dot && runs) {
      const m = make('span', 'mark'); m.contentEditable = 'false';
      if (typeof dot === 'string') m.textContent = /[\uf000-\uf0ff]/.test(dot) || ['Ø', '§', 'ü', 'v', 'q'].includes(dot) ? '•' : dot;
      else { ctx.n[lvl] = (ctx.n[lvl] ?? (num(dot, 'startAt') ?? 1) - 1) + 1; const k = dot.getAttribute('type'), n = ctx.n[lvl]; m.textContent = (/^alpha/.test(k) ? String.fromCharCode((/Uc/.test(k) ? 64 : 96) + n) : n) + (/ParenR|ParenBoth/.test(k) ? ')' : '.'); }
      if (ind < 0) m.style.minWidth = -ind / PX + 'px';
      e.append(m);
    }
    for (const r of p.children) {
      if (r.localName === 'br') { e.append(make('br')); continue; }
      if (r.localName !== 'r' && r.localName !== 'fld') continue;
      const t = kid(r, 't'), x = make('span');
      if (!t) continue;
      Object.assign(x.style, this.letters(s, [kid(r, 'rPr')], small));
      if (at(r, 'rPr', 'hlinkClick')) x.style.textDecoration = 'underline';
      x.textContent = t.textContent;
      if (r.localName === 'fld') x.contentEditable = 'false'; else { x.dataset.t = ''; x._t = t; }
      e.append(x);
    }
    if (!runs) e.append(make('br'));
    if (own) { e.contentEditable = 'true'; e.spellcheck = false; }
    return e;
  }

  letters(s, l, small, colour) {
    const c = colour ? { color: colour } : {};
    for (const r of l) {
      if (!r) continue;
      if (r.hasAttribute('sz')) c.fontSize = +r.getAttribute('sz') / 75 * small + 'px';
      if (r.hasAttribute('b')) c.fontWeight = /^(1|true)$/.test(r.getAttribute('b')) ? '700' : '400';
      if (r.hasAttribute('i')) c.fontStyle = /^(1|true)$/.test(r.getAttribute('i')) ? 'italic' : 'normal';
      if (r.hasAttribute('u')) c.textDecoration = r.getAttribute('u') === 'none' ? 'none' : 'underline';
      if (r.getAttribute('cap') === 'all') c.textTransform = 'uppercase';
      const col = this.colour(s, kid(r, 'solidFill')); if (col) c.color = col;
      const f = kid(r, 'latin')?.getAttribute('typeface');
      if (f) { const l2 = this.chain(s), name = f[0] === '+' ? at(l2[l2.length - 1].doc.documentElement, 'themeElements', 'fontScheme', f.startsWith('+mj') ? 'majorFont' : 'minorFont', 'latin')?.getAttribute('typeface') : f; c.fontFamily = `"${name}", Carlito, Arimo, Arial, sans-serif`; }
    }
    return c;
  }

  async table(s, t, own) {
    const e = make('table'), grid = kids(kid(t, 'tblGrid'), 'gridCol').map((g) => +g.getAttribute('w') / PX), cg = make('colgroup');
    for (const w of grid) { const c = make('col'); c.style.width = w + 'px'; cg.append(c); }
    e.append(cg); e.style.width = grid.reduce((a, b) => a + b, 0) + 'px';
    const pr = kid(t, 'tblPr'), first = pr?.getAttribute('firstRow') === '1', band = pr?.getAttribute('bandRow') === '1', styled = !!kid(pr, 'tableStyleId');
    let i = 0;
    for (const r of kids(t, 'tr')) {
      const tr = make('tr'); tr.style.height = +r.getAttribute('h') / PX + 'px';
      for (const c of kids(r, 'tc')) {
        if (c.getAttribute('hMerge') === '1' || c.getAttribute('vMerge') === '1') continue;
        const td = make('td'), cp = kid(c, 'tcPr');
        td.colSpan = num(c, 'gridSpan') ?? 1; td.rowSpan = num(c, 'rowSpan') ?? 1;
        const f = await this.fill(s, cp), head = first && i === 0;
        td.style.background = f ?? (styled ? (head ? '#' + this.scheme(s, 'accent1') : band && i % 2 === 1 ? '#' + this.scheme(s, 'accent1') + '33' : '#' + this.scheme(s, 'accent1') + '18') : '');
        td.style.verticalAlign = { ctr: 'middle', b: 'bottom' }[cp?.getAttribute('anchor')] ?? 'top';
        const ctx = { s, lists: [kid(this.book.documentElement, 'defaultTextStyle')], small: 1, own, n: {}, font: styled && head ? '#fff' : null };
        for (const p of kids(kid(c, 'txBody'), 'p')) { const q = this.paragraph(p, ctx); if (styled && head) q.style.fontWeight = '700'; td.append(q); }
        tr.append(td);
      }
      e.append(tr); i++;
    }
    return e;
  }

  // ---- the page: all slides under one another, drawn as they come into sight

  async render(root) {
    this.root = root; root.replaceChildren();
    this.see?.disconnect();
    this.see = new IntersectionObserver((l) => l.forEach((x) => { if (x.isIntersecting && !x.target.firstElementChild) this.draw(x.target); }), { root: root.parentElement, rootMargin: '800px 0px' });
    this.fit = () => { const w = Math.min(root.clientWidth - (root.clientWidth > 720 ? 48 : 0), 1000); root.style.setProperty('--fit', w / this.w); root.style.setProperty('--w', w + 'px'); root.style.setProperty('--h', w * this.h / this.w + 'px'); };
    this.fit(); this.sized?.disconnect(); this.sized = new ResizeObserver(this.fit); this.sized.observe(root);
    this.slides.forEach((s, i) => root.append(this.frame(s, i)));
  }
  frame(s, i) { const f = make('section', 'frame'); f.dataset.n = i + 1; f._s = s; s.frame = f; this.see.observe(f); f.addEventListener('pointerdown', () => this.choose(s), true); f.addEventListener('focusin', () => this.choose(s)); return f; }
  async draw(f) { const n = await this.slide(f._s); f.replaceChildren(n); }
  choose(s) { this.now = s; for (const x of this.slides) x.frame.toggleAttribute('data-now', x === s); }
  renumber() { this.slides.forEach((s, i) => { s.frame.dataset.n = i + 1; }); }

  // ---- changes to the text: as in docx.js, with DrawingML's names

  el(name) { return document.implementation.createDocument(null, null).createElementNS(A, 'a:' + name); }
  texts(p) { return kids(p, 'r').map((r) => kid(r, 't')).filter(Boolean); }
  touch(e) { e._ctx.s.changed = true; this.dirty = true; }

  sync(e) {
    if (!e?._p) return;
    const walk = document.createTreeWalker(e, NodeFilter.SHOW_TEXT), seen = new Map(), loose = [];
    let last = null;
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      if (n.parentElement.closest('[contenteditable=false]')) continue;
      const s = n.parentElement.closest('[data-t]');
      if (s) { seen.set(s._t, (seen.get(s._t) ?? '') + n.data); last = s._t; } else if (n.data) { if (last) seen.set(last, seen.get(last) + n.data); else loose.push(n.data); }
    }
    if (loose.length) {
      const first = seen.keys().next().value;
      if (first) seen.set(first, loose.join('') + seen.get(first));
      else { const t = this.texts(e._p).pop() ?? this.addRun(e._p); seen.set(t, loose.join('')); }
    }
    for (const t of this.texts(e._p)) { const v = (seen.get(t) ?? '').replace(/\u200b/g, ''); if (t.textContent !== v) { t.textContent = v; this.touch(e); } }
  }
  /** an empty run at the end, with the letters that the paragraph keeps for what is typed there */
  addRun(p) {
    const r = p.ownerDocument.createElementNS(A, 'a:r'), t = p.ownerDocument.createElementNS(A, 'a:t'), end = kid(p, 'endParaRPr');
    if (end) { const pr = p.ownerDocument.createElementNS(A, 'a:rPr'); for (const a of end.attributes) pr.setAttribute(a.name, a.value); for (const c of end.children) pr.append(c.cloneNode(true)); r.append(pr); }
    r.append(t); p.insertBefore(r, end ?? null); return t;
  }
  offset(e, node, n) { const r = document.createRange(); r.setStart(e, 0); r.setEnd(node, n); const f = r.cloneContents(); f.querySelectorAll('[contenteditable=false]').forEach((x) => x.remove()); return f.textContent.replace(/\u200b/g, '').length; }
  caret(e, n) {
    const l = [...e.querySelectorAll('[data-t]')], sel = getSelection();
    for (const s of l) { const k = s.textContent.length; if (n <= k) { sel.collapse(s.firstChild ?? s, s.firstChild ? n : 0); return; } n -= k; }
    e.focus(); sel.selectAllChildren(e); sel.collapseToEnd();
  }
  redraw(e) { const had = { ...e._ctx.n }, n = this.paragraph(e._p, { ...e._ctx, n: {} }); e._ctx.n = had; n._ctx = e._ctx; const m = n.querySelector(':scope > .mark'), w = e.querySelector(':scope > .mark'); if (m && w) m.textContent = w.textContent; e.replaceWith(n); return n; }
  cutRun(p, at_) {
    for (const t of this.texts(p)) {
      const s = t.textContent;
      if (at_ > 0 && at_ < s.length) { const r = t.parentElement, b = r.cloneNode(true); kid(b, 't').textContent = s.slice(at_); t.textContent = s.slice(0, at_); r.after(b); return; }
      at_ -= s.length; if (at_ <= 0) return;
    }
  }
  split(e, at_) {
    this.sync(e);
    const p = e._p, q = p.cloneNode(false), pPr = kid(p, 'pPr'), end = kid(p, 'endParaRPr');
    this.cutRun(p, at_);
    if (pPr) q.append(pPr.cloneNode(true));
    let n = 0; const move = [];
    for (const c of [...p.children]) { if (c === pPr || c === end) continue; if (n >= at_) move.push(c); n += c.localName === 'r' ? kid(c, 't')?.textContent.length ?? 0 : 0; }
    const lastRun = kids(p, 'r').pop();
    move.forEach((c) => q.append(c));
    if (end) q.append(end.cloneNode(true)); else if (!move.length && lastRun) { const x = p.ownerDocument.createElementNS(A, 'a:endParaRPr'), pr = kid(lastRun, 'rPr'); if (pr) { for (const a of pr.attributes) x.setAttribute(a.name, a.value); for (const c of pr.children) if (c.localName !== 'hlinkClick') x.append(c.cloneNode(true)); } q.append(x); }
    p.after(q); this.touch(e);
    const a = this.redraw(e), b = this.paragraph(q, e._ctx); a.after(b); this.caret(b, 0);
  }
  join(e) {
    const b = e.previousElementSibling;
    if (!b?._p) return false;
    this.sync(e); this.sync(b);
    const n = this.texts(b._p).reduce((s, t) => s + t.textContent.length, 0), end = kid(b._p, 'endParaRPr');
    for (const c of [...e._p.children]) if (c.localName !== 'pPr' && c.localName !== 'endParaRPr') b._p.insertBefore(c, end ?? null);
    e._p.remove(); e.remove(); this.touch(b); this.caret(this.redraw(b), n); return true;
  }
  style(name) {
    const sel = getSelection(); if (!sel.rangeCount || sel.isCollapsed) return false;
    const r = sel.getRangeAt(0), l = [...this.root.querySelectorAll('p')].filter((e) => e._p && e.isContentEditable && r.intersectsNode(e));
    const parts = l.map((e) => {
      this.sync(e);
      const long = this.texts(e._p).reduce((s, t) => s + t.textContent.length, 0), a = e.contains(r.startContainer) ? this.offset(e, r.startContainer, r.startOffset) : 0, b = e.contains(r.endContainer) ? this.offset(e, r.endContainer, r.endOffset) : long;
      this.cutRun(e._p, a); this.cutRun(e._p, b);
      let n = 0; const runs = []; for (const t of this.texts(e._p)) { const k = t.textContent.length; if (k && n >= a && n + k <= b) runs.push(t.parentElement); n += k; }
      return { e, a, b, runs };
    });
    const all = parts.flatMap((p) => p.runs); if (!all.length) return false;
    const is = (x) => { const v = kid(x, 'rPr')?.getAttribute(name); return name === 'u' ? !!v && v !== 'none' : v === '1' || v === 'true'; }, set = !all.every(is);
    for (const x of all) { let pr = kid(x, 'rPr'); if (!pr) { pr = x.ownerDocument.createElementNS(A, 'a:rPr'); x.prepend(pr); } pr.setAttribute(name, name === 'u' ? (set ? 'sng' : 'none') : set ? '1' : '0'); }
    const drawn = parts.map((p) => { this.touch(p.e); return { ...p, e: this.redraw(p.e) }; }), range = document.createRange();
    const pos = (e, n) => { for (const s of e.querySelectorAll('[data-t]')) { if (n <= s.textContent.length) return [s.firstChild ?? s, s.firstChild ? n : 0]; n -= s.textContent.length; } return [e, e.childNodes.length]; };
    range.setStart(...pos(drawn[0].e, drawn[0].a)); range.setEnd(...pos(drawn[drawn.length - 1].e, drawn[drawn.length - 1].b)); sel.removeAllRanges(); sel.addRange(range); return true;
  }

  listen(changed) {
    const here = (n) => { const e = (n?.nodeType === 1 ? n : n?.parentElement)?.closest('p'); return e?._p ? e : null; };
    this.root.addEventListener('beforeinput', (ev) => {
      const sel = getSelection(), e = sel.rangeCount && here(sel.anchorNode); if (!e) return;
      if (here(sel.focusNode) !== e) { ev.preventDefault(); return; }
      const r = sel.getRangeAt(0), pos = () => this.offset(e, sel.anchorNode, sel.anchorOffset);
      if (ev.inputType === 'insertParagraph' || ev.inputType === 'insertLineBreak') { ev.preventDefault(); if (!sel.isCollapsed) r.deleteContents(); this.split(e, pos()); changed(); } else if (ev.inputType === 'deleteContentBackward' && sel.isCollapsed && pos() === 0) { ev.preventDefault(); if (this.join(e)) changed(); } else if (/^format/.test(ev.inputType)) { ev.preventDefault(); const n = { formatBold: 'b', formatItalic: 'i', formatUnderline: 'u' }[ev.inputType]; if (n && this.style(n)) changed(); } else if (/^insertFrom(Paste|Drop)$/.test(ev.inputType)) {
        ev.preventDefault();
        const lines = (ev.dataTransfer?.getData('text/plain') ?? '').replace(/\r/g, '').replace(/\n+$/, '').split('\n');
        if (!sel.isCollapsed) r.deleteContents();
        this.sync(e); let now = e, n = pos();
        lines.forEach((line, i) => {
          if (i) { this.split(now, n); now = here(getSelection().anchorNode); n = 0; }
          const t = this.texts(now._p); if (!t.length) t.push(this.addRun(now._p));
          let k = 0, m = n; while (k < t.length - 1 && m > t[k].textContent.length) m -= t[k++].textContent.length;
          t[k].textContent = t[k].textContent.slice(0, m) + line + t[k].textContent.slice(m); n += line.length; this.touch(now); now = this.redraw(now); this.caret(now, n);
        });
        changed();
      }
    });
    this.root.addEventListener('input', () => { const e = here(getSelection().anchorNode); if (e) { this.sync(e); if (e._ctx.s.changed) changed(); } });
  }

  // ---- slides

  move(by) {
    const i = this.slides.indexOf(this.now), j = i + by; if (i < 0 || j < 0 || j >= this.slides.length) return false;
    const a = this.slides[i], b = this.slides[j];
    if (by < 0) { b.id.before(a.id); b.frame.before(a.frame); } else { b.id.after(a.id); b.frame.after(a.frame); }
    this.slides.splice(i, 1); this.slides.splice(j, 0, a); this.order = this.dirty = true; this.renumber(); a.frame.scrollIntoView({ block: 'center' }); return true;
  }
  remove() {
    const i = this.slides.indexOf(this.now); if (i < 0 || this.slides.length < 2) return false;
    const [s] = this.slides.splice(i, 1), id = s.id.getAttributeNS(R, 'id');
    s.id.remove(); s.frame.remove(); [...this.relDoc.documentElement.children].find((r) => r.getAttribute('Id') === id)?.remove();
    // the file itself goes too, unless another slide still names it
    this.gone = [...(this.gone ?? []), s.path]; this.order = this.dirty = true; this.renumber(); this.choose(this.slides[Math.min(i, this.slides.length - 1)]); return true;
  }
  async copy() {
    const s = this.now; if (!s) return false;
    let n = 1; while (this.zip.has(`ppt/slides/slide${n}.xml`) || this.slides.some((x) => x.path === `ppt/slides/slide${n}.xml`)) n++;
    const path = `ppt/slides/slide${n}.xml`, rel = await this.zip.xml(relsOf(s.path));
    // the notes belong to the other one
    for (const r of [...(rel?.documentElement.children ?? [])]) if (/\/(notesSlide|comments)$/.test(r.getAttribute('Type'))) r.remove();
    if (rel) this.zip.setXml(relsOf(path), rel);
    const doc = document.implementation.createDocument(null, null); doc.append(doc.importNode(s.doc.documentElement, true));
    this.zip.setXml(path, doc);
    const ids = kids(kid(this.book.documentElement, 'sldIdLst'), 'sldId').map((x) => +x.getAttribute('id')), all = [...this.relDoc.documentElement.children].map((r) => r.getAttribute('Id'));
    let k = 1; while (all.includes('rId' + k)) k++;
    const r = this.relDoc.createElementNS('http://schemas.openxmlformats.org/package/2006/relationships', 'Relationship');
    r.setAttribute('Id', 'rId' + k); r.setAttribute('Type', R + '/slide'); r.setAttribute('Target', `/${path}`); this.relDoc.documentElement.append(r);
    const id = s.id.cloneNode(true); id.setAttribute('id', Math.max(255, ...ids) + 1); id.setAttributeNS(R, 'r:id', 'rId' + k); s.id.after(id);
    this.added = [...(this.added ?? []), path];
    const p = { id, path, doc, rels: { ...s.rels }, up: s.up, changed: true };
    this.parts[path] = p; this.slides.splice(this.slides.indexOf(s) + 1, 0, p); s.frame.after(this.frame(p, 0)); this.order = this.dirty = true; this.renumber(); this.choose(p); p.frame.scrollIntoView({ block: 'center' }); return true;
  }

  // ---- over the whole screen

  async play() {
    let i = Math.max(0, this.slides.indexOf(this.now));
    const over = make('div', 'play'); document.body.append(over); over.tabIndex = -1; over.focus();
    const show = async () => { const n = await this.slide(this.slides[i]); n.querySelectorAll('[contenteditable=true]').forEach((x) => { x.contentEditable = 'false'; }); const k = Math.min(over.clientWidth / this.w, over.clientHeight / this.h); n.style.transform = `translate(${(over.clientWidth - this.w * k) / 2}px, ${(over.clientHeight - this.h * k) / 2}px) scale(${k})`; over.replaceChildren(n); };
    const end = () => { over.remove(); removeEventListener('keydown', key, true); removeEventListener('resize', show); document.removeEventListener('fullscreenchange', left); if (document.fullscreenElement) document.exitFullscreen(); this.choose(this.slides[i]); this.slides[i].frame.scrollIntoView({ block: 'center' }); };
    const go = (d) => { const j = i + d; if (j >= this.slides.length) return end(); if (j >= 0) { i = j; show(); } };
    const key = (e) => { const d = { ArrowRight: 1, ArrowDown: 1, PageDown: 1, ' ': 1, Enter: 1, ArrowLeft: -1, ArrowUp: -1, PageUp: -1, Backspace: -1 }[e.key]; e.stopPropagation(); if (d) { e.preventDefault(); go(d); } else if (e.key === 'Escape') end(); };
    const left = () => { if (!document.fullscreenElement) end(); };
    addEventListener('keydown', key, true); addEventListener('resize', show);
    over.onclick = (e) => go(e.clientX < innerWidth * 0.3 ? -1 : 1);
    try { await over.requestFullscreen(); document.addEventListener('fullscreenchange', left); } catch { /* it covers the page all the same */ }
    show();
  }

  async save() {
    this.root?.querySelectorAll('p').forEach((e) => { if (e.isContentEditable) this.sync(e); });
    for (const s of this.slides) if (s.changed) this.zip.setXml(s.path, s.doc);
    if (this.order) {
      const types = await this.zip.xml('[Content_Types].xml'), root = types.documentElement;
      for (const p of this.gone ?? []) if (!this.slides.some((s) => s.path === p)) { this.zip.drop(p); this.zip.drop(relsOf(p)); [...root.children].filter((e) => e.getAttribute('PartName') === '/' + p).forEach((e) => e.remove()); }
      for (const p of this.added ?? []) if (this.slides.some((s) => s.path === p) && ![...root.children].some((e) => e.getAttribute('PartName') === '/' + p)) { const o = types.createElementNS('http://schemas.openxmlformats.org/package/2006/content-types', 'Override'); o.setAttribute('PartName', '/' + p); o.setAttribute('ContentType', 'application/vnd.openxmlformats-officedocument.presentationml.slide+xml'); root.append(o); }
      // sections name slides by number: those that are gone would make PowerPoint repair the file
      const left = new Set(this.slides.map((s) => s.id.getAttribute('id')));
      for (const e of [...this.book.getElementsByTagName('*')].filter((x) => x.localName === 'sldId' && x.parentElement.parentElement?.localName === 'section')) if (!left.has(e.getAttribute('id'))) e.remove();
      this.zip.setXml('[Content_Types].xml', types); this.zip.setXml(this.path, this.book); this.zip.setXml(relsOf(this.path), this.relDoc);
    }
    return this.zip.save(Pptx.TYPE);
  }
}
