#!/usr/bin/env python3
"""TubeHaus' SABR helper on bun, against YouTube itself: does it start, make its token and bring a video's bytes?

That it starts and knows every Deno.* it uses is a must. YouTube often turns away computers in data centres, so
what it answers is only shown (with --strict it counts as well).
Usage: sabr-check.py <bun> <folder with sabr.mjs, patched> [--chrome <path or nothing>] [--strict]
"""
import json, os, re, subprocess, sys, tempfile, threading, time, urllib.parse, urllib.request

bun, folder = sys.argv[1], os.path.abspath(sys.argv[2])
chrome = sys.argv[sys.argv.index("--chrome") + 1] if "--chrome" in sys.argv else None
PORT = 3933
VIDEOS = ["jNQXAC9IVRw", "aqz-KE-bpKQ"]

used = set()
for n in ("sabr.mjs", "botguard.mjs", "bgproc.mjs"):
    used |= set(re.findall(r"\bDeno\.(\w+)", open(os.path.join(folder, n), encoding="utf-8").read()))
shim = os.path.join(folder, "deno-shim.mjs")
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
    t = os.path.join(tmp, "names.mjs")
    open(t, "w").write(f"console.log(JSON.stringify({json.dumps(sorted(used))}.filter((k) => Deno[k] === undefined)))")
    out = subprocess.run([bun, "--preload", shim, t], capture_output=True, text=True, timeout=60)
    missing = json.loads(out.stdout or "null")
    print("Deno.* used:", len(used), "missing:", missing, out.stderr[:500])
    if missing != []:
        sys.exit("the shim lacks something the helper uses: add it to build/tubehaus/deno-shim.mjs")

    env = dict(os.environ, HT_SABR_PORT=str(PORT), HT_SABR_DIR=os.path.join(tmp, "sabr").replace("\\", "/"))
    if chrome is not None:
        env["HT_SABR_CHROME"] = chrome
    flags = ["--smol"] if "--smol" in sys.argv else []
    p = subprocess.Popen([bun, *flags, "--preload", shim, os.path.join(folder, "sabr.mjs")], env=env, text=True,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
    threading.Thread(target=lambda: [print("  ", l.rstrip()[:300], flush=True) for l in p.stdout], daemon=True).start()

    def get(path, wait=120, **head):
        r = urllib.request.Request(f"http://127.0.0.1:{PORT}{path}", headers=head)
        with urllib.request.urlopen(r, timeout=wait) as a:
            return a.read()

    ok = None
    try:
        for i in range(120):
            time.sleep(1)
            if p.poll() is not None:
                sys.exit(f"the helper ended ({p.returncode})")
            try:
                ok = json.loads(get("/health", 5))
            except OSError:
                continue
            if ok["minter"]:
                break
        if ok is None:
            sys.exit("the helper does not answer")
        print("a token maker:", ok["minter"], "after", i + 1, "s")
        came = False
        for v in VIDEOS:
            try:
                a = json.loads(get(f"/prepare?v={v}"))
                f = [x for x in a.get("streamingData", a).get("adaptiveFormats", []) if x.get("url")]
                print(v, a.get("playabilityStatus", {}).get("status"), a.get("playabilityStatus", {}).get("reason", ""), len(f), "formats", list(a)[:12])
                for x in f[:1] + f[-1:]:
                    u = urllib.parse.urlsplit(x["url"])
                    b = get(f"{u.path}?{u.query}", 90, Range="bytes=0-600000")
                    print("  ", x.get("mimeType"), len(b), "bytes", b[:12])
                    came = came or len(b) > 50000
            except Exception as e:
                print(v, "not:", repr(e)[:300])
        print("token", ok["minter"], "video", came)
        try:
            import psutil
            time.sleep(20); q = psutil.Process(p.pid); l = [q] + q.children(recursive=True); c = sum(q.cpu_times()[:2])
            print("MEMORY", flags, sum(x.memory_info().rss for x in l) >> 20, "MB in", len(l), "processes,", f"{c:.1f} s of processor")
        except ImportError:
            pass
        if "--strict" in sys.argv and not (ok["minter"] and came):
            sys.exit("no video came")
    finally:
        p.kill()
        p.wait()
