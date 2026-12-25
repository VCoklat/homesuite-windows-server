#!/usr/bin/env python3
"""HomeSuite's changes to TubeHaus' page, applied at build time (like patch_server.py).

TubeHaus always plays the best quality there is. On a phone that is mostly data and battery for detail
the small screen does not show, so phones start with TubeHaus' own "Data saver" on: 480p or less, and
less fetched ahead. Settings > Playback turns it off, and a quality picked in the player still holds for
that video. With the data saver on, the smallest of the formats the device plays equally well is taken
(VP9 or AV1 where its chip decodes them) instead of the largest.

Home opens with the videos that stood there last time, while the new ones are fetched.

Each change names the exact text it replaces, so a TubeHaus version that changed it fails loudly.
Usage: patch_web.py <tubehaus web folder>
"""
import os, sys

FIXES = {
    "y/util.js": [
        ("const DEFAULTS = {\n",
         "// HomeSuite: a phone starts with the data saver on\n"
         "const PHONE = navigator.userAgentData?.mobile || /Android.*Mobile|iPhone|iPod/.test(navigator.userAgent);\n"
         "const DEFAULTS = {\n"),
        ("  dataSaver: false,\n", "  dataSaver: PHONE,\n"),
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
        ("  if (!alive()) return;\n  box.innerHTML = \"\";\n  if (!pool.length) {\n    box.outerHTML = chip === \"recent\"",
         "  if (!alive()) return;\n"
         "  if (chip === \"all\" && pool.length && !incognito.on) local.set(\"hs.home\", pool.slice(0, 24));\n"
         "  if (before.length && pool.length && scrollY > 200) {\n"
         "    // somebody is looking through them already: today's come below\n"
         "    const seen = new Set(before.map((v) => v.id));\n"
         "    pool = pool.filter((v) => !seen.has(v.id));\n"
         "  } else box.innerHTML = \"\";\n"
         "  if (!pool.length && !before.length) {\n    box.outerHTML = chip === \"recent\""),
    ],
    "y/player.js": [
        # from the address that browsers keep (launcher/src/sites.rs)
        ("    s.src = \"/y/lib/shaka-player.compiled.js\";", "    s.src = new URL(\"./lib/shaka-player.compiled.js\", import.meta.url).href;"),
        ("      (this.smooth.get(b.id) || 0) - (this.smooth.get(a.id) || 0) || b.bandwidth - a.bandwidth);",
         "      (this.smooth.get(b.id) || 0) - (this.smooth.get(a.id) || 0) ||\n"
         "      (settings.dataSaver ? (a.videoBandwidth || 0) - (b.videoBandwidth || 0) : 0) || b.bandwidth - a.bandwidth);"),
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


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
