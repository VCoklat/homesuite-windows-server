// A Word document, shown and changed where it stands: every piece of text on the page belongs to the <w:t> it came from, and
// only that is written back. What is not shown here (headers, footnotes, comments, macros) stays in the file as it was.
import { Zip } from './zip.js';

const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
const R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const kids = (e, name) => (e ? [...e.children].filter((c) => c.localName === name) : []);
const kid = (e, name) => (e ? [...e.children].find((c) => c.localName === name) : undefined);
const val = (e, a = 'val') => (e ? e.getAttributeNS(W, a) ?? e.getAttribute('w:' + a) : null);
const on = (e) => !!e && !['0', 'false', 'off', 'none'].includes(val(e) ?? '1');
const pt = (twips) => `${(+twips / 20).toFixed(2)}pt`;
const make = (tag, cls) => { const e = document.createElement(tag); if (cls) e.className = cls; return e; };

export class Docx {
  static TYPE = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';

  static async open(bytes) {
    const d = new Docx();
    d.zip = Zip.open(bytes);
    const rels = await d.zip.xml('_rels/.rels');
    const main = [...rels.documentElement.children].find((r) => /\/officeDocument$/.test(r.getAttribute('Type')));
    d.path = (main?.getAttribute('Target') ?? 'word/document.xml').replace(/^\//, '');
    d.dir = d.path.replace(/[^/]*$/, '');
    d.doc = await d.zip.xml(d.path);
    if (!d.doc) throw new Error('Isi dokumennya tidak ditemukan.');
    d.styles = {};
    const st = await d.zip.xml(d.dir + 'styles.xml');
    if (st) {
      for (const s of kids(st.documentElement, 'style')) {
        d.styles[val(s, 'styleId')] = s;
        if (val(s, 'type') === 'paragraph' && val(s, 'default') === '1') d.normal = s;
      }
      d.defaults = kid(st.documentElement, 'docDefaults');
    }
    d.numbers = await d.zip.xml(d.dir + 'numbering.xml');
    d.rels = {};
    const r = await d.zip.xml(d.path.replace(/([^/]*)$/, '_rels/$1.rels'));
    for (const x of r?.documentElement.children ?? []) d.rels[x.getAttribute('Id')] = { to: x.getAttribute('Target'), out: x.getAttribute('TargetMode') === 'External' };
    d.dirty = false;
    return d;
  }

  // ---- looks

  chain(id) { const l = []; for (let s = this.styles[id]; s && l.length < 12; s = this.styles[val(kid(s, 'basedOn'))]) l.unshift(s); return l; }

  runCss(props) {
    const css = {}, deco = {};
    for (const p of props) {
      if (!p) continue;
      for (const x of p.children) {
        const v = val(x);
        switch (x.localName) {
          case 'b': css.fontWeight = on(x) ? '700' : '400'; break;
          case 'i': css.fontStyle = on(x) ? 'italic' : 'normal'; break;
          case 'u': deco.u = on(x); break;
          case 'strike': case 'dstrike': deco.s = on(x); break;
          case 'color': css.color = /^[0-9a-f]{6}$/i.test(v) ? '#' + v : ''; break;
          case 'sz': css.fontSize = +v / 2 + 'pt'; break;
          case 'highlight': css.background = v === 'none' ? '' : v.replace(/^dark(\w)/, (_, c) => 'dark' + c.toLowerCase()).toLowerCase(); break;
          case 'shd': { const f = val(x, 'fill'); if (/^[0-9a-f]{6}$/i.test(f)) css.background = '#' + f; break; }
          case 'vertAlign': css.verticalAlign = v === 'superscript' ? 'super' : v === 'subscript' ? 'sub' : ''; css.scale = v !== 'baseline'; break;
          case 'rFonts': { const f = val(x, 'ascii') ?? val(x, 'hAnsi'); if (f) css.fontFamily = `"${f}", ${/times|cambria|georgia|garamond|serif/i.test(f) ? 'Tinos, "Times New Roman", serif' : /mono|courier|consol/i.test(f) ? 'monospace' : 'Carlito, Arimo, Arial, sans-serif'}`; break; }
          case 'caps': css.textTransform = on(x) ? 'uppercase' : ''; break;
          case 'smallCaps': css.fontVariant = on(x) ? 'small-caps' : ''; break;
          case 'vanish': css.display = on(x) ? 'none' : ''; break;
        }
      }
    }
    css.textDecoration = [deco.u && 'underline', deco.s && 'line-through'].filter(Boolean).join(' ');
    if (css.scale) css.fontSize = css.fontSize ? `calc(${css.fontSize} * .65)` : '.65em';
    delete css.scale;
    return css;
  }

  parCss(props) {
    const css = {};
    for (const p of props) {
      if (!p) continue;
      for (const x of p.children) {
        if (x.localName === 'jc') css.textAlign = { center: 'center', right: 'right', end: 'right', both: 'justify', distribute: 'justify' }[val(x)] ?? 'left';
        else if (x.localName === 'ind') {
          const g = (...a) => a.map((k) => val(x, k)).find((v) => v != null);
          const l = g('left', 'start'), r = g('right', 'end'), f = g('firstLine'), h = g('hanging');
          if (l != null) css.marginLeft = pt(l);
          if (r != null) css.marginRight = pt(r);
          if (f != null) css.textIndent = pt(f);
          if (h != null) css.textIndent = pt(-h);
        } else if (x.localName === 'spacing') {
          const b = val(x, 'before'), a = val(x, 'after'), l = val(x, 'line'), rule = val(x, 'lineRule');
          if (b != null) css.marginTop = pt(b);
          if (a != null) css.marginBottom = pt(a);
          if (l != null) css.lineHeight = rule === 'exact' || rule === 'atLeast' ? pt(l) : (+l / 240 * 1.17).toFixed(2);
        } else if (x.localName === 'shd' && /^[0-9a-f]{6}$/i.test(val(x, 'fill'))) css.background = '#' + val(x, 'fill');
        else if (x.localName === 'pageBreakBefore' && on(x)) css.breakBefore = 'page';
      }
    }
    return css;
  }

  // ---- lists: the number or dot before a paragraph

  level(p, chain) {
    const n = [kid(p, 'pPr'), ...chain.map((s) => kid(s, 'pPr')).reverse()].map((x) => kid(x, 'numPr')).find(Boolean);
    const id = val(kid(n, 'numId')), l = +(val(kid(n, 'ilvl')) ?? 0);
    if (!id || id === '0' || !this.numbers) return null;
    const num = kids(this.numbers.documentElement, 'num').find((x) => val(x, 'numId') === id);
    const abs = val(kid(num, 'abstractNumId'));
    const a = kids(this.numbers.documentElement, 'abstractNum').find((x) => val(x, 'abstractNumId') === abs);
    const lvl = kids(a, 'lvl').find((x) => +val(x, 'ilvl') === l);
    return lvl && { abs, l, lvl, all: kids(a, 'lvl') };
  }

  mark(n) {
    const c = (this.counts[n.abs] ??= []), start = (k) => +(val(kid(n.all.find((x) => +val(x, 'ilvl') === k), 'start')) ?? 1);
    c[n.l] = (c[n.l] ?? start(n.l) - 1) + 1;
    c.length = n.l + 1;
    const say = (k) => {
      const v = c[k] ?? start(k), f = val(kid(n.all.find((x) => +val(x, 'ilvl') === k), 'numFmt'));
      const letter = (x) => { let s = ''; for (; x > 0; x = Math.floor((x - 1) / 26)) s = String.fromCharCode(97 + ((x - 1) % 26)) + s; return s; };
      const roman = (x) => [[1000, 'm'], [900, 'cm'], [500, 'd'], [400, 'cd'], [100, 'c'], [90, 'xc'], [50, 'l'], [40, 'xl'], [10, 'x'], [9, 'ix'], [5, 'v'], [4, 'iv'], [1, 'i']].reduce((s, [w, t]) => { while (x >= w) { s += t; x -= w; } return s; }, '');
      return f === 'lowerLetter' ? letter(v) : f === 'upperLetter' ? letter(v).toUpperCase() : f === 'lowerRoman' ? roman(v) : f === 'upperRoman' ? roman(v).toUpperCase() : f === 'decimalZero' ? String(v).padStart(2, '0') : String(v);
    };
    if (val(kid(n.lvl, 'numFmt')) === 'bullet') return ['•', '◦', '▪'][n.l % 3];
    return (val(kid(n.lvl, 'lvlText')) ?? '').replace(/%(\d)/g, (_, k) => say(k - 1));
  }

  // ---- the page

  async render(root) {
    this.root = root;
    this.counts = {};
    this.urls?.forEach(URL.revokeObjectURL);
    this.urls = [];
    this.waiting = [];
    root.replaceChildren();
    const body = kid(this.doc.documentElement, 'body');
    const size = kid(kid(body, 'sectPr'), 'pgSz'), edge = kid(kid(body, 'sectPr'), 'pgMar');
    root.style.setProperty('--wide', size ? pt(val(size, 'w')) : '595pt');
    root.style.setProperty('--edge', edge ? `${pt(val(edge, 'top'))} ${pt(val(edge, 'right'))} ${pt(val(edge, 'bottom'))} ${pt(val(edge, 'left'))}` : '72pt');
    this.blocks(body, root);
    await Promise.all(this.waiting);
  }

  blocks(from, to) {
    for (const e of from.children) {
      if (e.localName === 'p') to.append(this.paragraph(e));
      else if (e.localName === 'tbl') to.append(this.table(e));
      else if (e.localName === 'sdt') this.blocks(kid(e, 'sdtContent') ?? e, to);
      else if (e.localName === 'ins' || e.localName === 'customXml') this.blocks(e, to);
    }
  }

  paragraph(p) {
    const pPr = kid(p, 'pPr'), id = val(kid(pPr, 'pStyle')), chain = id && this.styles[id] ? this.chain(id) : this.normal ? this.chain(val(this.normal, 'styleId')) : [];
    const top = chain[chain.length - 1], heading = [kid(pPr, 'outlineLvl'), ...chain.map((s) => kid(kid(s, 'pPr'), 'outlineLvl')).reverse()].find(Boolean);
    const lvl = heading ? +val(heading) : 9;
    const e = make(lvl < 6 ? `h${lvl + 1}` : 'p');
    const list = this.level(p, chain);
    Object.assign(e.style, this.parCss([kid(kid(this.defaults, 'pPrDefault'), 'pPr'), ...chain.map((s) => kid(s, 'pPr')), list && kid(list.lvl, 'pPr'), pPr]));
    e._p = p;
    e.contentEditable = 'true';
    e.spellcheck = false;
    const base = [kid(kid(this.defaults, 'rPrDefault'), 'rPr'), ...chain.map((s) => kid(s, 'rPr'))];
    Object.assign(e.style, this.runCss(base));
    if (list) { const m = make('span', 'mark'); m.contentEditable = 'false'; m.textContent = this.mark(list); e.append(m); e.classList.add('li'); }
    this.runs(p, e, []);
    if (!e.querySelector('[data-t]')) e.append(make('br'));
    if (top) e.dataset.style = val(kid(top, 'name')) ?? '';
    return e;
  }

  runs(from, to, link) {
    for (const r of from.children) {
      switch (r.localName) {
        case 'r': this.run(r, to); break;
        case 'hyperlink': {
          const a = make('a'), rel = this.rels[r.getAttributeNS(R, 'id')];
          if (rel?.out && /^(https?|mailto):/i.test(rel.to)) { a.href = rel.to; a.target = '_blank'; a.rel = 'noopener noreferrer'; }
          this.runs(r, a, link); to.append(a); break;
        }
        case 'ins': case 'smartTag': case 'fldSimple': case 'customXml': case 'moveTo': this.runs(r, to, link); break;
        case 'sdt': this.runs(kid(r, 'sdtContent') ?? r, to, link); break;
        case 'oMath': case 'oMathPara': { const m = make('span', 'math'); m.contentEditable = 'false'; m.textContent = r.textContent; to.append(m); break; }
      }
    }
  }

  run(r, to) {
    const rPr = kid(r, 'rPr'), sid = val(kid(rPr, 'rStyle'));
    const css = this.runCss([...(sid ? this.chain(sid).map((s) => kid(s, 'rPr')) : []), rPr]);
    const put = (n) => { Object.assign(n.style, css); to.append(n); return n; };
    const fixed = (t, cls) => { const s = put(make('span', cls)); s.contentEditable = 'false'; s.textContent = t; };
    for (const x of r.children) {
      switch (x.localName) {
        case 't': { const s = put(make('span')); s.dataset.t = ''; s._t = x; s.textContent = x.textContent; break; }
        case 'tab': fixed('\t', 'tab'); break;
        case 'br': case 'cr': if (val(x, 'type') === 'page') { const b = put(make('span', 'pagebreak')); b.contentEditable = 'false'; } else to.append(make('br')); break;
        case 'noBreakHyphen': fixed('\u2011'); break;
        case 'footnoteReference': case 'endnoteReference': { fixed(val(x, 'id'), 'note'); break; }
        case 'sym': { const c = parseInt(val(x, 'char'), 16); fixed(String.fromCharCode(c >= 0xf000 ? c - 0xf000 : c)); break; }
        case 'drawing': case 'pict': case 'object': this.picture(x, to); break;
        case 'AlternateContent': { const c = kid(x, 'Choice') ?? kid(x, 'Fallback'), d = c && [...c.children].find((k) => k.localName === 'drawing' || k.localName === 'pict'); if (d) this.picture(d, to); break; }
      }
    }
  }

  picture(d, to) {
    const all = [...d.getElementsByTagName('*')], blip = all.find((x) => x.localName === 'blip' || x.localName === 'imagedata'), ext = all.find((x) => x.localName === 'extent');
    const rel = this.rels[blip?.getAttributeNS(R, 'embed') ?? blip?.getAttributeNS(R, 'id')];
    if (!rel || rel.out) {
      const box = all.find((x) => x.localName === 'txbxContent');
      if (box) { const b = make('span', 'box'); b.contentEditable = 'false'; b.textContent = kids(box, 'p').map((p) => p.textContent).join('\n'); to.append(b); }
      return;
    }
    const img = make('img');
    img.alt = all.find((x) => x.localName === 'docPr')?.getAttribute('descr') ?? '';
    if (ext) img.style.width = +ext.getAttribute('cx') / 12700 + 'pt';
    const path = rel.to.startsWith('/') ? rel.to.slice(1) : new URL(rel.to, 'http://x/' + this.dir).pathname.slice(1);
    const kind = { png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', svg: 'image/svg+xml', webp: 'image/webp', bmp: 'image/bmp' }[path.split('.').pop().toLowerCase()];
    if (!kind) { const s = make('span', 'box'); s.contentEditable = 'false'; s.textContent = '[gambar: buka di VH Office lengkap]'; to.append(s); return; }
    this.waiting.push(this.zip.bytes(path).then((b) => { if (b) { const u = URL.createObjectURL(new Blob([b], { type: kind })); this.urls.push(u); img.src = u; } }));
    to.append(img);
  }

  table(t) {
    const e = make('table'), body = make('tbody'), grid = kids(kid(t, 'tblGrid'), 'gridCol').map((g) => +val(g, 'w'));
    if (grid.length) { const cg = make('colgroup'), sum = grid.reduce((a, b) => a + b, 0) || 1; for (const g of grid) { const c = make('col'); c.style.width = (g / sum * 100).toFixed(2) + '%'; cg.append(c); } e.append(cg); }
    const open = {};
    for (const r of kids(t, 'tr')) {
      const tr = make('tr');
      let col = 0;
      for (const c of kids(r, 'tc')) {
        const pr = kid(c, 'tcPr'), span = +(val(kid(pr, 'gridSpan')) ?? 1), v = kid(pr, 'vMerge');
        if (v && val(v) !== 'restart') { if (open[col]) open[col].rowSpan++; col += span; continue; }
        const td = make('td');
        if (span > 1) td.colSpan = span;
        open[col] = v ? td : null;
        const fill = val(kid(pr, 'shd'), 'fill');
        if (/^[0-9a-f]{6}$/i.test(fill)) td.style.background = '#' + fill;
        this.blocks(c, td);
        tr.append(td); col += span;
      }
      body.append(tr);
    }
    e.append(body);
    return e;
  }

  // ---- changes

  el(name) { return this.doc.createElementNS(W, 'w:' + name); }
  write(t, s) { t.textContent = s; if (/^\s|\s$/.test(s)) t.setAttributeNS('http://www.w3.org/XML/1998/namespace', 'xml:space', 'preserve'); }

  /** What stands on the page now, into the file's own pieces. */
  sync(e) {
    if (!e?._p) return;
    const walk = document.createTreeWalker(e, NodeFilter.SHOW_TEXT), seen = new Map();
    let last = null;
    const loose = [];
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      const up = n.parentElement;
      if (up.closest('[contenteditable=false]')) continue;
      const s = up.closest('[data-t]');
      if (s) { seen.set(s._t, (seen.get(s._t) ?? '') + n.data); last = s._t; } else if (n.data) { if (last) seen.set(last, seen.get(last) + n.data); else loose.push(n.data); }
    }
    if (loose.length) {
      const first = seen.keys().next().value;
      if (first) seen.set(first, loose.join('') + seen.get(first));
      else if (this.texts(e._p).length) seen.set(this.texts(e._p).pop(), loose.join(''));
      else { const r = this.el('r'), t = this.el('t'); const m = kid(kid(e._p, 'pPr'), 'rPr'); if (m) { const c = this.el('rPr'); for (const x of m.children) c.append(x.cloneNode(true)); r.append(c); } r.append(t); e._p.append(r); seen.set(t, loose.join('')); }
    }
    for (const t of this.texts(e._p)) { const s = (seen.get(t) ?? '').replace(/\u200b/g, ''); if (t.textContent !== s) { this.write(t, s); this.dirty = true; } }
  }

  texts(p) { return [...p.getElementsByTagNameNS(W, 't')].filter((t) => { for (let u = t.parentElement; u !== p; u = u.parentElement) if (['del', 'p', 'txbxContent'].includes(u.localName)) return false; return true; }); }

  /** Where the caret is, in letters from the paragraph's beginning. */
  offset(e, node, at) {
    let n = 0;
    const r = document.createRange();
    r.setStart(e, 0); r.setEnd(node, at);
    const f = r.cloneContents();
    f.querySelectorAll('[contenteditable=false]').forEach((x) => x.remove());
    n = f.textContent.replace(/\u200b/g, '').length;
    return n;
  }

  caret(e, at) {
    const l = [...e.querySelectorAll('[data-t]')], sel = getSelection();
    for (const s of l) {
      const n = s.textContent.length;
      if (at <= n && (n || s === l[l.length - 1])) { sel.collapse(s.firstChild ?? s, s.firstChild ? at : 0); return; }
      at -= n;
    }
    e.focus(); sel.selectAllChildren(e); sel.collapseToEnd();
  }

  redraw(e) {
    const had = JSON.stringify(this.counts), n = this.paragraph(e._p);
    this.counts = JSON.parse(had);
    // its number was counted already
    const m = n.querySelector(':scope > .mark'), was = e.querySelector(':scope > .mark');
    if (m && was) m.textContent = was.textContent;
    e.replaceWith(n);
    return n;
  }

  /** Cuts the run that holds letter `at` in two, so that a piece can be treated on its own. */
  cutRun(p, at) {
    for (const t of this.texts(p)) {
      const s = t.textContent;
      if (at > 0 && at < s.length) {
        const r = t.parentElement, b = r.cloneNode(false), pr = kid(r, 'rPr');
        if (pr) b.append(pr.cloneNode(true));
        const t2 = this.el('t'); this.write(t2, s.slice(at)); this.write(t, s.slice(0, at)); b.append(t2);
        while (t.nextSibling) b.append(t.nextSibling);
        r.after(b);
        return;
      }
      at -= s.length;
      if (at <= 0) return;
    }
  }

  /** Enter: what is behind the caret goes into a paragraph of its own. */
  split(e, at) {
    this.sync(e);
    const p = e._p;
    this.cutRun(p, at);
    const q = p.cloneNode(false), pPr = kid(p, 'pPr');
    if (pPr) { const c = pPr.cloneNode(true); kid(c, 'sectPr')?.remove(); q.append(c); }
    let n = 0;
    const move = [];
    for (const c of [...p.children]) {
      if (c.localName === 'pPr') continue;
      const l = this.texts(p).filter((t) => c.contains(t)).reduce((s, t) => s + t.textContent.length, 0);
      if (n >= at && (l || move.length || at > 0 || n > 0)) move.push(c);
      n += l;
    }
    if (at === 0) move.splice(0, move.length, ...[...p.children].filter((c) => c.localName !== 'pPr'));
    move.forEach((c) => q.append(c));
    // after a heading comes plain text
    if (e.matches('h1,h2,h3,h4,h5,h6') && !move.length) kid(kid(q, 'pPr'), 'pStyle')?.remove();
    p.after(q);
    this.dirty = true;
    const a = this.redraw(e), b = this.paragraph(q);
    a.after(b);
    this.caret(b, 0);
  }

  /** Backspace at the beginning: joined to the paragraph before. */
  join(e) {
    const before = e.previousElementSibling;
    if (!before?._p || before._p.parentElement !== e._p.parentElement) return false;
    this.sync(e); this.sync(before);
    const at = this.texts(before._p).reduce((s, t) => s + t.textContent.length, 0);
    for (const c of [...e._p.children]) if (c.localName !== 'pPr') before._p.append(c);
    e._p.remove(); e.remove();
    this.dirty = true;
    this.caret(this.redraw(before), at);
    return true;
  }

  /** b, i or u on what is selected, in one or more paragraphs. */
  style(name) {
    const sel = getSelection();
    if (!sel.rangeCount || sel.isCollapsed) return false;
    const r = sel.getRangeAt(0), l = [...this.root.querySelectorAll('p,h1,h2,h3,h4,h5,h6')].filter((e) => e._p && r.intersectsNode(e));
    const parts = l.map((e) => {
      this.sync(e);
      const long = this.texts(e._p).reduce((s, t) => s + t.textContent.length, 0);
      const a = e.contains(r.startContainer) ? this.offset(e, r.startContainer, r.startOffset) : 0, b = e.contains(r.endContainer) ? this.offset(e, r.endContainer, r.endOffset) : long;
      this.cutRun(e._p, a); this.cutRun(e._p, b);
      let n = 0;
      const runs = [];
      for (const t of this.texts(e._p)) { const k = t.textContent.length; if (k && n >= a && n + k <= b) runs.push(t.parentElement); n += k; }
      return { e, a, b, runs };
    });
    const all = parts.flatMap((p) => p.runs);
    if (!all.length) return false;
    const set = !all.every((x) => on(kid(kid(x, 'rPr'), name)));
    const ORDER = ['rStyle', 'rFonts', 'b', 'bCs', 'i', 'iCs', 'caps', 'smallCaps', 'strike', 'dstrike', 'outline', 'shadow', 'emboss', 'imprint', 'noProof', 'snapToGrid', 'vanish', 'webHidden', 'color', 'spacing', 'w', 'kern', 'position', 'sz', 'szCs', 'highlight', 'u'];
    for (const x of all) {
      let pr = kid(x, 'rPr');
      if (!pr) { pr = this.el('rPr'); x.prepend(pr); }
      kid(pr, name)?.remove();
      const n = this.el(name);
      if (name === 'u') n.setAttributeNS(W, 'w:val', set ? 'single' : 'none'); else if (!set) n.setAttributeNS(W, 'w:val', '0');
      // the order that Word insists on
      const next = [...pr.children].find((c) => { const i = ORDER.indexOf(c.localName); return i < 0 || i > ORDER.indexOf(name); });
      pr.insertBefore(n, next ?? null);
    }
    this.dirty = true;
    const drawn = parts.map((p) => ({ ...p, e: this.redraw(p.e) })), range = document.createRange();
    const at = (e, n) => { for (const s of e.querySelectorAll('[data-t]')) { if (n <= s.textContent.length) return [s.firstChild ?? s, s.firstChild ? n : 0]; n -= s.textContent.length; } return [e, e.childNodes.length]; };
    range.setStart(...at(drawn[0].e, drawn[0].a)); range.setEnd(...at(drawn[drawn.length - 1].e, drawn[drawn.length - 1].b));
    sel.removeAllRanges(); sel.addRange(range);
    return true;
  }

  listen(changed) {
    const here = (n) => { const e = (n.nodeType === 1 ? n : n.parentElement)?.closest('p,h1,h2,h3,h4,h5,h6'); return e?._p ? e : null; };
    this.root.addEventListener('beforeinput', (ev) => {
      const sel = getSelection(), e = sel.rangeCount && here(sel.anchorNode);
      if (!e) return;
      const one = here(sel.focusNode) === e, r = sel.getRangeAt(0);
      if (!one && ev.inputType !== 'historyUndo') { ev.preventDefault(); return; }
      if (ev.inputType === 'insertParagraph' || ev.inputType === 'insertLineBreak') {
        ev.preventDefault();
        if (!sel.isCollapsed) r.deleteContents();
        this.split(e, this.offset(e, sel.anchorNode, sel.anchorOffset)); changed();
      } else if (ev.inputType === 'deleteContentBackward' && sel.isCollapsed && this.offset(e, sel.anchorNode, sel.anchorOffset) === 0) {
        ev.preventDefault();
        if (this.join(e)) changed();
      } else if (/^format/.test(ev.inputType)) {
        ev.preventDefault();
        const n = { formatBold: 'b', formatItalic: 'i', formatUnderline: 'u' }[ev.inputType];
        if (n && this.style(n)) changed();
      } else if (ev.inputType === 'insertFromPaste' || ev.inputType === 'insertFromDrop') {
        ev.preventDefault();
        const lines = (ev.dataTransfer?.getData('text/plain') ?? '').replace(/\r/g, '').replace(/\n+$/, '').split('\n');
        if (!sel.isCollapsed) r.deleteContents();
        this.sync(e);
        let now = e, at = this.offset(e, sel.anchorNode, sel.anchorOffset);
        lines.forEach((line, i) => {
          if (i) { this.split(now, at); now = here(getSelection().anchorNode); at = 0; }
          const t = this.texts(now._p);
          if (!t.length) { const run = this.el('r'), x = this.el('t'); run.append(x); now._p.append(run); t.push(x); }
          let n = at, k = 0;
          while (k < t.length - 1 && n > t[k].textContent.length) n -= t[k++].textContent.length;
          this.write(t[k], t[k].textContent.slice(0, n) + line + t[k].textContent.slice(n));
          at += line.length; now = this.redraw(now); this.caret(now, at);
        });
        this.dirty = true; changed();
      }
    });
    this.root.addEventListener('input', (ev) => { const sel = getSelection(), e = sel.rangeCount && here(sel.anchorNode); if (e) { this.sync(e); if (this.dirty) changed(); } });
  }

  async save() {
    this.root?.querySelectorAll('p,h1,h2,h3,h4,h5,h6').forEach((e) => this.sync(e));
    if (this.dirty) this.zip.setXml(this.path, this.doc);
    return this.zip.save(Docx.TYPE);
  }
}

/** An empty document, as small as Word takes it. */
export async function blankDocx() {
  const z = new Zip(), x = (s) => '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n' + s;
  z.set('[Content_Types].xml', x('<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>'));
  z.set('_rels/.rels', x(`<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${R}/officeDocument" Target="word/document.xml"/></Relationships>`));
  z.set('word/_rels/document.xml.rels', x(`<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${R}/styles" Target="styles.xml"/></Relationships>`));
  z.set('word/styles.xml', x(`<w:styles xmlns:w="${W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:lang w:val="id-ID"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>`));
  z.set('word/document.xml', x(`<w:document xmlns:w="${W}"><w:body><w:p/><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>`));
  return new Uint8Array(await (await z.save('')).arrayBuffer());
}
