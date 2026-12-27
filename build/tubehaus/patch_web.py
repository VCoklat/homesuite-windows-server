#!/usr/bin/env python3
"""HomeSuite's changes to TubeHaus' page, applied at build time (like patch_server.py).

TubeHaus always plays the best quality there is. On a phone that is mostly data and battery for detail
the small screen does not show, so phones start with TubeHaus' own "Data saver" on: 480p or less, and
less fetched ahead; so do tablets. Settings > Playback turns it off, and a quality picked in the player still holds for
that video. With the data saver on, the smallest of the formats the device plays equally well is taken
(VP9 or AV1 where its chip decodes them) instead of the largest.

A line that cannot carry the quality gets the best one that it can, until it is fast again; one picked in the
player's menu is left alone.

Home opens with the videos that stood there last time, while the new ones are fetched.

Each change names the exact text it replaces, so a TubeHaus version that changed it fails loudly.
Usage: patch_web.py <tubehaus web folder>
"""
import os, sys

LINE = """\
  // ---- HomeSuite: a line that cannot carry the quality (1 Mbit/s on the way) gets the best one that it can, instead
  // of a wheel every few seconds. The one wished for comes back when the line allows.
  // the first pieces, before it is known what each quality needs
  lineCap() {
    const s = lineSpeed();
    return !s ? Infinity : s < 5e5 ? 240 : s < 9e5 ? 360 : s < 2e6 ? 480 : s < 5e6 ? 720 : Infinity;
  }
  // six pieces side by side fill a fast line; on a slow one the first comes as late as the sixth
  lineAhead(line = lineSpeed()) {
    const n = TV_DEVICE ? 2 : line && line < 5e6 ? 1 : 6;
    if (this.sp.getConfiguration().streaming.segmentPrefetchLimit !== n) this.sp.configure("streaming.segmentPrefetchLimit", n);
  }
  carried(h, line = lineSpeed()) {
    if (!line || this.live) return h;
    const fits = this.heights().filter((t) => Q(t) <= h);
    const t = fits.find((t) => this.pickHeight(Q(t)).bandwidth <= line * 0.85) || fits[fits.length - 1];
    return t ? Q(t) : h;
  }
  lineWatch() {
    clearInterval(this.lineT);
    let short = 0, room = 0;
    this.lineT = setInterval(() => {
      const v = this.video, cur = !this.native && !this.live && this.info && this.wishH != null && !this.byHand && this.curTrack();
      const line = cur && !v.paused && !v.seeking && lineSpeed();
      if (!line) { short = room = 0; return; }
      this.lineAhead(line);
      let ahead = 0;
      for (let i = 0; i < v.buffered.length; i++)
        if (v.buffered.start(i) <= v.currentTime + 0.2) ahead = Math.max(ahead, v.buffered.end(i) - v.currentTime);
      const h = this.carried(this.wishH, line);
      if (h < Q(cur) && ahead < 10) {
        room = 0;
        if (++short >= 2 || v.readyState < 3) { short = 0; this.lineTo(h); }
        return;
      }
      short = 0;
      // up one step at a time, with plenty of room for it
      const next = this.heights().filter((t) => Q(t) > Q(cur) && Q(t) <= this.wishH).pop();
      room = next && ahead > 15 && this.pickHeight(Q(next)).bandwidth <= line * 0.65 ? room + 1 : 0;
      if (room >= 4) { room = 0; this.lineTo(Q(next)); }
    }, 2000);
  }
  lineTo(h) {
    const t = this.pickHeight(h);
    if (!t) return;
    this.lockH = h;
    this.fitBuffer(t);
    this.sp.selectVariantTrack(t, false);   // what has come already is played first
    this.syncQualityLabel();
  }
"""

METER = """
// HomeSuite: how fast the line is, in bits a second: what came lately, by the time in which something was coming (sound
// and picture come side by side, so one alone tells half of it). 0: not known.
const pieces = [];
try {
  new PerformanceObserver((list) => {
    for (const e of list.getEntries())
      if (e.transferSize > 8000 && e.responseEnd > e.responseStart) pieces.push([e.responseStart, e.responseEnd, e.transferSize]);
    pieces.splice(0, pieces.length - 60);
  }).observe({ type: "resource", buffered: true });
} catch { }
function lineSpeed() {
  let bytes = 0;
  const spans = [], now = performance.now();
  for (let i = pieces.length - 1; i >= 0 && bytes < 8e5 && pieces[i][1] > now - 9e4; i--) { bytes += pieces[i][2]; spans.push(pieces[i]); }
  if (bytes < 1e5) {   // a new page: from the last ten minutes
    try { const [s, at] = JSON.parse(localStorage.getItem("hs.line")); return Date.now() - at < 6e5 ? s : 0; } catch { return 0; }
  }
  let busy = 0, end = 0;
  for (const [from, to] of spans.sort((a, b) => a[0] - b[0])) { busy += Math.max(0, to - Math.max(from, end)); end = Math.max(end, to); }
  const s = Math.round((bytes * 8000) / Math.max(busy, 1));
  try { localStorage.setItem("hs.line", JSON.stringify([s, Date.now()])); } catch { }
  return s;
}
"""

# what is blurred is drawn anew with every step of scrolling; phones, tablets and old laptops stutter
LITE = """
/* HomeSuite: without blur (hs-lite, see util.js) */
.hs-lite *, .hs-lite *::before, .hs-lite *::after { -webkit-backdrop-filter: none !important; backdrop-filter: none !important; }
.hs-lite #mast, .hs-lite .chips, .hs-lite #bnav, .hs-lite #mbar { background: var(--bg) !important; }
.hs-lite #ambient, .hs-lite .mf-bg, .hs-lite .pl-hero::before, .hs-lite .m-head::before { filter: none !important; background-image: none !important; }
.hs-lite #ambient { display: none !important; }
"""

FIXES = {
    "y/util.js": [
        ("const DEFAULTS = {\n",
         "// HomeSuite: a phone or a tablet starts with the data saver on; a television does not\n"
         "const TV = /TubeHausTV|HomeTubeTV|Android TV|GoogleTV|Google TV|AFT[A-Z]|BRAVIA|SMART-TV|SmartTV|HbbTV|Tizen|Web0S|webOS|TV Bro|Puffin.*TV|CrKey|AndroidTV/i.test(navigator.userAgent);\n"
         "const TOUCH = !!globalThis.matchMedia?.(\"(pointer: coarse)\").matches;\n"
         "const PHONE = !TV && (navigator.userAgentData?.mobile || IPAD || /Android|Tablet|Silk|Kindle|iPhone|iPod/i.test(navigator.userAgent) || TOUCH);\n"
         "// few cores or little memory: nothing blurred, and no format that only its processor could unpack\n"
         "export const WEAK = (navigator.hardwareConcurrency || 8) <= 4 || (navigator.deviceMemory || 8) <= 4;\n"
         "if (PHONE || TV || WEAK) document.documentElement.classList.add(\"hs-lite\");\n"
         "const DEFAULTS = {\n"),
        ("  dataSaver: false,\n", "  dataSaver: PHONE,\n"),
        ("export let SERVER_MAX_H = Infinity;", "export let SERVER_MAX_FPS = 30;\nexport let SERVER_MAX_H = Infinity;"),
        ("    SERVER_MAX_H = +h.max_height || Infinity;", "    SERVER_MAX_H = +h.max_height || Infinity;\n    SERVER_MAX_FPS = +h.max_fps || Infinity;"),
        # any change kept the whole list of settings, so "off" there says nothing: once, phones used before start
        # with it on too, unless a quality was chosen
        ("// nothing set in this browser yet: the server's defaults",
         "try {\n"
         "  if (PHONE && localStorage.getItem(\"yt.phoneSaver\") == null) {\n"
         "    if (SET.dataSaver === false && (SET.quality ?? \"auto\") === \"auto\") { delete SET.dataSaver; localStorage.setItem(\"yt.settings\", JSON.stringify(SET)); }\n"
         "    localStorage.setItem(\"yt.phoneSaver\", \"1\");\n"
         "  }\n"
         "} catch { }\n"
         "// nothing set in this browser yet: the server's defaults"),
    ],
    "y/pages.js": [
        # Home shows what stood there last time until today's videos have come (YouTube's answers take seconds)
        ("  box.innerHTML = skel();\n  await state.libReady;\n  const later = [];",
         "  const before = chip === \"all\" && !incognito.on ? remember(local.get(\"hs.home\", [])) : [];\n"
         "  box.innerHTML = before.map((v) => card(v)).join(\"\") || skel();\n"
         "  await state.libReady;\n  const later = [];"),
        ("  if (!alive()) return;\n  box.innerHTML = \"\";\n  if (!pool.length) {\n    if (chip === \"all\" && settings.recLanguages",
         "  if (!alive()) return;\n"
         "  if (chip === \"all\" && pool.length && !incognito.on) local.set(\"hs.home\", pool.slice(0, 24));\n"
         "  if (before.length && pool.length && scrollY > 200) {\n"
         "    // somebody is looking through them already: today's come below\n"
         "    const seen = new Set(before.map((v) => v.id));\n"
         "    pool = pool.filter((v) => !seen.has(v.id));\n"
         "  } else box.innerHTML = \"\";\n"
         "  if (!pool.length && !before.length) {\n    if (chip === \"all\" && settings.recLanguages"),
    ],
    "y/player.js": [
        # no more pictures a second than the server allows (HT_MAX_FPS), on every way to a track. Videos come so from the
        # server; this is for live ones, whose list is YouTube's own. Where there is nothing slower, the slowest.
        ("SERVER_MAX_H, PUBLIC,", "SERVER_MAX_H, SERVER_MAX_FPS, WEAK, PUBLIC,"),
        ("  tracks() {\n", "  calm(all) {\n"
         "    const fps = (t) => Math.round(t.frameRate || 0);\n"
         "    const most = Math.max(SERVER_MAX_FPS, Math.min(...all.map(fps)));\n"
         "    return all.filter((t) => fps(t) <= most);\n"
         "  }\n"
         "  tracks() {\n"),
        ("    return all.filter((t) => !a || audioKey(t) === audioKey(a));", "    return this.calm(all.filter((t) => !a || audioKey(t) === audioKey(a)));"),
        ("    const ts = this.sp.getVariantTracks().filter((t) => audioKey(t) === key);\n    if (!ts.length) return;",
         "    const ts = this.calm(this.sp.getVariantTracks().filter((t) => audioKey(t) === key));\n    if (!ts.length) return;"),
        ("tall ? { maxHeight: Infinity, maxWidth: cap } : { maxHeight: cap, maxWidth: Infinity } } });",
         "{ maxFrameRate: SERVER_MAX_FPS, ...(tall ? { maxHeight: Infinity, maxWidth: cap } : { maxHeight: cap, maxWidth: Infinity }) } } });"),
        # a slow device: only what may be played is asked about, and not for long
        ("    await Promise.all(this.tracks().filter((t) => t.videoCodec && t.height).map(async (t) => {",
         "    const slow = new Promise((r) => setTimeout(r, 1500)), cap = this.capHeight();\n"
         "    const some = this.tracks().filter((t) => t.videoCodec && t.height && Q(t) <= cap);\n"
         "    await Promise.race([slow, Promise.all((some.length ? some : this.tracks()).map(async (t) => {"),
        ("(r.powerEfficient ? 1 : 0));\n      } catch { }\n    }));",
         "(r.powerEfficient ? 1 : WEAK && /av01/.test(t.videoCodec) ? -3 : 0));\n      } catch { }\n    }))]);"),
        # a server far away may take longer than ten seconds to begin
        ("timeout: 30000, stallTimeout: 10000, connectionTimeout: 10000 }", "timeout: 30000, stallTimeout: 20000, connectionTimeout: 20000 }"),
        # from the address that browsers keep (launcher/src/sites.rs)
        ("    s.src = \"/y/lib/shaka-player.compiled.js?v=4.16.51\";", "    s.src = new URL(\"./lib/shaka-player.compiled.js\", import.meta.url).href;"),
        # from TubeHaus after 3.1.1 (cffde0f): it starts with the sound that is picked right after; another codec then
        # opened the MediaSource again, and a video could stay at 0:00
        ("import { $t, LANG, LANGS, LOCALE } from \"./i18n.js\";\n",
         "// sound codecs, the best first (surround where the device plays it); AAC comes after them\n"
         "const SOUND = [\"ec-3\", \"ac-3\", \"opus\"];\n"
         "const soundRank = (t) => { const i = SOUND.indexOf(t.audioCodec); return i < 0 ? SOUND.length : i; };\n"
         "import { $t, LANG, LANGS, LOCALE } from \"./i18n.js\";\n"),
        ("    try { this.sp.configure(\"preferredDecodingAttributes\", [\"smooth\", \"powerEfficient\"]); } catch { }\n",
         "    try { this.sp.configure(\"preferredDecodingAttributes\", [\"smooth\", \"powerEfficient\"]); } catch { }\n"
         "    this.sp.configure(\"preferredAudioCodecs\", SOUND);\n"),
        ("(a.videoCodec === cur?.videoCodec)) || fps(b) - fps(a) || b.bandwidth - a.bandwidth)[0];",
         "(a.videoCodec === cur?.videoCodec)) || fps(b) - fps(a) || soundRank(a) - soundRank(b) || b.bandwidth - a.bandwidth)[0];"),
        ("      (this.smooth.get(b.id) || 0) - (this.smooth.get(a.id) || 0) || b.bandwidth - a.bandwidth);",
         "      (this.smooth.get(b.id) || 0) - (this.smooth.get(a.id) || 0) || soundRank(a) - soundRank(b) ||\n"
         "      (settings.dataSaver ? (a.videoBandwidth || 0) - (b.videoBandwidth || 0) : 0) || b.bandwidth - a.bandwidth);"),
        # a slow line
        ("import { installDashCapabilities } from \"./dash-capabilities.js\";\n", "import { installDashCapabilities } from \"./dash-capabilities.js\";\n" + METER),
        ("    this.lockH = null;\n    // a reload (onError)", "    this.lockH = this.wishH = null;\n    this.byHand = false;\n    // a reload (onError)"),
        ("      this.sp.configure(\"abr.restrictions.maxHeight\", this.live ? Infinity : this.capHeight());",
         "      this.sp.configure(\"abr.restrictions.maxFrameRate\", SERVER_MAX_FPS);\n"
         "      this.sp.configure(\"abr.restrictions.maxHeight\", this.live ? Infinity : Math.min(this.capHeight(), this.lineCap()));\n"
         "      this.lineAhead();"),
        ("    this.setQuality(h);\n  }\n  dropWatch() {", "    this.wishH = h;\n    this.setQuality(this.carried(h));\n  }\n" + LINE + "  dropWatch() {"),
        # a quality that this device cannot decode is not wished for again
        ("            else if (lower) this.setQuality(Q(lower));", "            else if (lower) this.setQuality(this.wishH = Q(lower));"),
        ("    this.dropWatch();\n    this.setupCaptions();", "    this.dropWatch();\n    this.lineWatch();\n    this.setupCaptions();"),
        ("    if (a === \"quality\") { this.setQuality(+val);", "    if (a === \"quality\") { this.byHand = true; this.setQuality(+val);"),
    ],
}


def main(web):
    for rel, fixes in FIXES.items():
        p = os.path.join(web, *rel.split("/"))
        with open(p, encoding="utf-8", newline="") as f:
            text = f.read()
        crlf = "\r\n" in text
        text = text.replace("\r\n", "\n")
        for old, new in fixes:
            if new in text:
                print(f"{rel}: already patched: {old[:50]!r}")
                continue
            n = text.count(old)
            if n != 1:
                sys.exit(f"{rel}: expected 1 of {old[:70]!r}, found {n}; upstream changed, update build/tubehaus/patch_web.py")
            text = text.replace(old, new)
        with open(p, "w", encoding="utf-8", newline="") as f:
            f.write(text.replace("\n", "\r\n") if crlf else text)
        print(f"{rel}: patched")
    # last in the sheet, so that it holds against all before
    p = os.path.join(web, "y", "app.css")
    with open(p, encoding="utf-8", newline="") as f:
        text = f.read()
    for word in ("--glass:", "#mbar", ".mf-bg", ".pl-hero::before", ".m-head::before"):
        if word not in text:
            sys.exit(f"y/app.css: no {word}; upstream changed, update build/tubehaus/patch_web.py")
    if LITE not in text:
        with open(p, "a", encoding="utf-8", newline="") as f:
            f.write(LITE)
    print("y/app.css: patched")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
