#!/usr/bin/env python3
"""What somebody with one of the last releases needs to get the new one: only what differs inside each changed program.

    python build/deltas.py <owner/repo> dist/HomeSuite-Server dist/components

Reads dist/components/components.json. For each of the last releases and each part that changed since, the part as it was is
fetched from that release, and delta-<part>-<old hash>.zip is made of it: patches for what was there, whole files for what is
new. A part's entry then tells of them ("deltas"); older launchers do not look at that and fetch the whole part. The launcher
(launcher/src/delta.rs) only uses what it has built from them if the part's hash is right, else it fetches the whole part.
"""
import hashlib, io, json, os, struct, sys, urllib.request, zipfile
from concurrent.futures import ThreadPoolExecutor

import brotli, bsdiff4.core

RELEASES = 3
LARGEST = 60 << 20  # a part larger than this, packed, changes in many files at once and is rarely the same inside


def get(url):
    h = {"User-Agent": "homesuite-build"}
    if "api.github.com" in url and os.environ.get("GITHUB_TOKEN"):
        h["Authorization"] = "Bearer " + os.environ["GITHUB_TOKEN"]
    for left in (2, 1, 0):
        try:
            return urllib.request.urlopen(urllib.request.Request(url, headers=h), timeout=300).read()
        except OSError:
            if not left:
                raise


def patch(old, new):
    """bsdiff's three parts, the differences last: they are as long as the file and mostly nothing"""
    control, diff, extra = bsdiff4.core.diff(old, new)
    head = struct.pack("<QQQ", len(control), len(extra), len(diff))
    return brotli.compress(head + control + extra + diff, quality=9, lgwin=24)


def delta(old_zip, files, read, out):
    """`files`: the part's files in the order of its hash"""
    old = zipfile.ZipFile(io.BytesIO(old_zip))
    there = set(old.namelist())
    what = []
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for i, f in enumerate(files):
            new = read(f)
            was = old.read(f) if f in there else None
            if was == new:
                what.append({"path": f, "how": "same"})
                continue
            p = patch(was, new) if was and len(new) > 4096 else None
            if p is not None and len(p) < len(new) // 2:
                z.writestr(zipfile.ZipInfo(f"{i}.patch"), p)
                what.append({"path": f, "how": "patch", "size": len(new)})
            else:
                z.writestr(zipfile.ZipInfo(f"{i}.file"), new, zipfile.ZIP_DEFLATED)
                what.append({"path": f, "how": "whole"})
        z.writestr("delta.json", json.dumps(what))


def main():
    repo, root, outdir = sys.argv[1:4]
    told = os.path.join(outdir, "components.json")
    doc = json.load(open(told, encoding="utf-8"))
    rel = [r for r in json.loads(get(f"https://api.github.com/repos/{repo}/releases?per_page=20")) if not (r["prerelease"] or r["draft"])]
    work, seen = [], set()
    for r in rel[:RELEASES]:
        at = {a["name"]: a["browser_download_url"] for a in r["assets"]}
        if "components.json" not in at:
            continue
        was = {c["name"]: c for c in json.loads(get(at["components.json"]))["components"]}
        for c in doc["components"]:
            o = was.get(c["name"])
            if o and o["hash"] != c["hash"] and (c["name"], o["hash"]) not in seen and o["asset"] in at and max(o["size"], c["size"]) <= LARGEST:
                seen.add((c["name"], o["hash"]))
                work.append((r["tag_name"], c, o, at[o["asset"]]))

    def one(job):
        tag, c, o, url = job
        b = get(url)
        if hashlib.sha256(b).hexdigest() != o["sha256"]:
            return print(f"{c['name']} of {tag}: not what its release says, left out", flush=True)
        name = f"delta-{c['name']}-{o['hash'][:12]}.zip"
        path = os.path.join(outdir, name)
        with zipfile.ZipFile(os.path.join(outdir, c["asset"])) as z:
            files = z.namelist()  # as components.py wrote them: in the order of the hash
        delta(b, files, lambda f: open(os.path.join(root, *f.split("/")), "rb").read(), path)
        size = os.path.getsize(path)
        print(f"{c['name']:10} from {tag}: {size / 1e6:.2f} MB instead of {c['size'] / 1e6:.1f}", flush=True)
        if size > c["size"] * 0.7:
            os.remove(path)  # the whole part is hardly larger, and simpler
            return
        c.setdefault("deltas", []).append({"from": o["hash"], "asset": name, "size": size, "sha256": hashlib.sha256(open(path, "rb").read()).hexdigest()})

    # (two at once: a program of 85 MB takes about 1.5 GB to compare)
    with ThreadPoolExecutor(2) as pool:
        list(pool.map(one, work))
    for d in (root, outdir):
        open(os.path.join(d, "components.json"), "w", encoding="utf-8").write(json.dumps(doc, indent=1))


if __name__ == "__main__":
    main()
