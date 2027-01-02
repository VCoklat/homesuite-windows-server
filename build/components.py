#!/usr/bin/env python3
"""Splits a finished HomeSuite folder into parts for updates that fetch only what changed.

    python build/components.py dist/HomeSuite-Server dist/components

Writes components.json into the folder (so a fresh install knows what it has) and into the output folder,
next to one component-<name>.zip per part. HomeSuite-Server.exe --update compares the hashes with the
folder's own components.json and downloads only the parts that differ.
"""
import hashlib, json, os, re, sys, zipfile
from concurrent.futures import ThreadPoolExecutor

# part -> paths in the folder (a folder counts as a whole). Checked in order; the first match wins.
PARTS = [
    ("launcher", [r"HomeSuite-Server(\.exe)?"]),
    ("portal", [r"apps/portal"]),
    ("chat", [r"bin/mautrix-[a-z]+(\.exe)?"]),
    ("chat-web", [r"bin/gomuks(\.exe)?"]),
    ("office", [r"apps/office"]),
    ("pdf", [r"apps/pdf"]),
    ("player", [r"apps/player"]),
    ("game", [r"apps/game"]),
    ("asisten", [r"apps/asisten"]),
    ("ai", [r"bin/llama"]),
    ("search", [r"apps/search"]),
    ("bun", [r"bin/bun(\.exe)?"]),
    ("tubehaus", [r"tubehaus", r"redirect"]),
    # yt-dlp changes often (YouTube changes often): its packages are their own part
    ("yt-dlp", [r"python/Lib"]),
    ("python", [r"python/.*"]),
    ("ffmpeg", [r"bin/ff(mpeg|probe)(\.exe)?", r"bin/[^/]+\.dll", r"bin/LICENSE-ffmpeg\.txt"]),
    ("reddit", [r"bin/redlib(\.exe)?"]),
    ("rss", [r"bin/yarr(\.exe)?"]),
    ("files", [r"bin/filebrowser(\.exe)?", r"apps/files"]),
    ("manga", [r"bin/koma-server(\.exe)?", r"bin/LICENSE-koma\.txt"]),
    ("whisper", [r"bin/whisper"]),
    ("docs", [r"[^/]+\.(txt|cmd|ps1|example|md)", r"LICENSES"]),
]
# Parts that came after 0.8.1. An update adds nothing that a folder never had (the Lite packages of before 0.14.6 had no manga
# reader on purpose), so each of these brings a file along that every folder has: for the update it is there already.
LATER = {"game": "Hotspot.cmd", "asisten": "Hotspot.cmd", "ai": "Hotspot.cmd"}
SKIP = re.compile(r"^(data|backups|homesuite\.env|components\.json|\.update)$|\.gz$|/\.precompressed$|(^|/)__pycache__/")


def entries(root):
    """the paths parts are made of: top-level files, and the first level inside apps/, bin/ and python/"""
    out = []
    for name in sorted(os.listdir(root)):
        p = os.path.join(root, name)
        if SKIP.search(name):
            continue
        if name in ("apps", "bin", "python") and os.path.isdir(p):
            out += [f"{name}/{n}" for n in sorted(os.listdir(p))]
        else:
            out.append(name)
    return out


def files_of(root, rel):
    p = os.path.join(root, *rel.split("/"))
    if os.path.isfile(p):
        return [rel]
    got = []
    for base, _, fs in os.walk(p):
        for f in fs:
            r = os.path.relpath(os.path.join(base, f), root).replace("\\", "/")
            if not SKIP.search(r):
                got.append(r)
    return sorted(got)


PACKED = re.compile(r"\.(br|gz|zip|png|jpe?g|webp|avif|woff2?|docx|xlsx|pptx|mp4|webm|7z)$", re.I)


def main():
    root, outdir = sys.argv[1], sys.argv[2]
    os.makedirs(outdir, exist_ok=True)
    version = open(os.path.join(root, "VERSIONS.txt"), encoding="utf-8").readline().split()[-1]
    groups = {}
    for rel in entries(root):
        part = next((n for n, pats in PARTS if any(re.fullmatch(pt, rel) for pt in pats)), None)
        if not part:
            sys.exit(f"{rel}: in no part (add it to PARTS in build/components.py)")
        groups.setdefault(part, []).append(rel)
    for part, known in LATER.items():
        if part in groups and os.path.isfile(os.path.join(root, known)):
            groups[part].append(known)
    def pack(name):
        paths = groups[name]
        files = [f for rel in paths for f in files_of(root, rel)]
        h = hashlib.sha256()
        for f in files:
            h.update(f.encode() + b"\0" + hashlib.sha256(open(os.path.join(root, *f.split("/")), "rb").read()).digest())
        asset = f"component-{name}.zip"
        zpath = os.path.join(outdir, asset)
        with zipfile.ZipFile(zpath, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as z:
            for f in files:
                # what is packed already gets no smaller, and opens sooner as it is
                z.write(os.path.join(root, *f.split("/")), f, zipfile.ZIP_STORED if PACKED.search(f) else None)
        print(f"{name:10} {len(files):6} files  {os.path.getsize(zpath) >> 20:5} MB  {h.hexdigest()[:12]}  {', '.join(paths)[:90]}", flush=True)
        return {"name": name, "paths": paths, "hash": h.hexdigest(), "asset": asset, "size": os.path.getsize(zpath),
                "sha256": hashlib.sha256(open(zpath, "rb").read()).hexdigest()}

    # several at once: zlib works outside Python's lock
    with ThreadPoolExecutor(os.cpu_count() or 2) as pool:
        comps = list(pool.map(pack, [n for n, _ in PARTS if groups.get(n)]))
    doc = json.dumps({"version": version, "components": comps}, indent=1)
    # what somebody with the version before fetches: a part that looks new without being so costs 1 Mbps lines minutes
    if len(sys.argv) > 3 and os.path.isfile(sys.argv[3]):
        old = {c["name"]: c["hash"] for c in json.load(open(sys.argv[3], encoding="utf-8"))["components"]}
        new = [c for c in comps if old.get(c["name"]) != c["hash"]]
        print(f"update from the release before: {sum(c['size'] for c in new) / 1e6:.1f} MB,", ", ".join(f"{c['name']} {c['size'] / 1e6:.1f}" for c in new))
    for d in (root, outdir):
        open(os.path.join(d, "components.json"), "w", encoding="utf-8").write(doc)


if __name__ == "__main__":
    main()
