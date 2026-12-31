"""python banding.py <manga|cari> <folder>: what is there now beside what could come, on this machine: how soon each answers,
how much memory it holds, and what it finds. (Koma for the manga server, RustXNG for the search.)"""
import io, json, os, subprocess, sys, time, urllib.parse, urllib.request
import psutil
sys.stdout.reconfigure(encoding='utf-8', errors='replace')
what, F = sys.argv[1], os.path.abspath(sys.argv[2])


def get(url, wait=40, data=None):
    r = urllib.request.Request(url, data=data and json.dumps(data).encode(), headers={"Content-Type": "application/json", "User-Agent": "Mozilla/5.0", "Accept-Language": "id"})
    with urllib.request.urlopen(r, timeout=wait) as a:
        return a.status, a.read()


def start(name, cmd, url, env=None, cwd=None):
    t = time.time()
    log = open(f"{name}.log", "wb")
    p = subprocess.Popen(cmd, env={**os.environ, **(env or {})}, cwd=cwd, stdout=log, stderr=log)
    while True:
        try:
            get(url, 3); break
        except Exception as e:
            if p.poll() is not None or time.time() - t > 180:
                print(f"{name}: did not start ({e})"); print(open(f"{name}.log", errors="replace").read()[-2500:]); return p, None
            time.sleep(.05)
    print(f"{name}: answers after {time.time() - t:.2f} s", flush=True)
    return p, time.time() - t


def held(p):
    l = [p.pid] + [c.pid for c in psutil.Process(p.pid).children(recursive=True)]
    return sum(psutil.Process(i).memory_info().rss for i in l) >> 20


def stop(p):
    for c in psutil.Process(p.pid).children(recursive=True): c.kill()
    p.kill(); p.wait()


if what == "manga":
    old, new = os.path.join(F, "data-old"), os.path.join(F, "data-new")
    S = "-Dsuwayomi.tachidesk.config.server."
    java, jar, koma = sys.argv[3:6]
    for name, cmd, port, d in (("suwayomi", [java, "-Xmx1536m", "-XX:+UseSerialGC", "-XX:TieredStopAtLevel=1"], 9424, old), ("koma", [koma], 9425, new)):
        os.makedirs(d, exist_ok=True)
        flags = [S + f"port={port}", S + "ip=127.0.0.1", S + f"rootDir={d}", S + "systemTrayEnabled=false", S + "initialOpenInBrowserEnabled=false", S + "webUIChannel=BUNDLED", S + "kcefEnabled=false"]
        p, ok = start(name, cmd + flags + (["-jar", jar] if name == "suwayomi" else []), f"http://127.0.0.1:{port}/api/graphql?query=%7BaboutServer%7Bname%7D%7D" if name == "koma" else f"http://127.0.0.1:{port}/api/v1/settings/about")
        if ok is None: continue
        time.sleep(20); q = lambda s: json.loads(get(f"http://127.0.0.1:{port}/api/graphql", data={"query": s})[1])
        print(f"{name}: {held(p)} MB after 20 s;", q("{aboutServer{name version}}"))
        for path in ("/", "/api/v1/settings/about", "/api/opds/v1.2"):
            try: c, b = get(f"http://127.0.0.1:{port}{path}"); print(f"  {path}: {c}, {len(b)} bytes {b[:90]!r}")
            except Exception as e: print(f"  {path}: {e}")
        print("  data:", sorted(os.listdir(d))[:20])
        # the library of the old one, brought over with its backup as the launcher does it
        if name == "suwayomi":
            print("  ", q('mutation{createCategory(input:{name:"Uji pindah"}){category{id name}}}'))
            u = q("mutation{createBackup(input:{}){url}}"); print("  ", u)
            open("lama.tachibk", "wb").write(get(f"http://127.0.0.1:{port}{u['data']['createBackup']['url']}")[1])
        else:
            L = "hs-koleksi-manga-7f3a"
            body = b"".join(f'--{L}\r\nContent-Disposition: form-data; name="{n}"\r\n\r\n{w}\r\n'.encode() for n, w in (("operations", '{"query":"mutation($b:Upload!){restoreBackup(input:{backup:$b}){id}}","variables":{"b":null}}'), ("map", '{"0":["variables.b"]}')))
            body += f'--{L}\r\nContent-Disposition: form-data; name="0"; filename="lama.tachibk"\r\nContent-Type: application/octet-stream\r\n\r\n'.encode() + open("lama.tachibk", "rb").read() + f"\r\n--{L}--\r\n".encode()
            r = urllib.request.Request(f"http://127.0.0.1:{port}/api/graphql", data=body, headers={"Content-Type": f"multipart/form-data; boundary={L}"})
            print("  ", urllib.request.urlopen(r, timeout=60).read()[:300]); time.sleep(5)
            c = q("{categories{nodes{name}}}"); print("  ", c)
            if "Uji pindah" not in str(c): sys.exit("the old library did not come over")
        stop(p)
else:
    Q = ["harga emas hari ini", "resep rendang padang", "cara membuat paspor online 2026", "jadwal sholat bandung", "berita gempa terbaru", "laptop bekas gtx 980m driver", "rumah sakit terdekat jakarta selatan", "mixue menu", "tokio rust runtime", "syarat perpanjang sim c"]
    bun, app, xng = sys.argv[3:6]
    both = (("degoog", [bun, "run", "src/server/index.ts"], 9414, "/readyz", "/api/search?q=", {"DEGOOG_PORT": "9414", "DEGOOG_BIND_ADDRESS": "127.0.0.1", "DEGOOG_DATA_DIR": os.path.join(F, "degoog"), "DEGOOG_DEFAULT_SEARCH_LANGUAGE": "id", "NODE_ENV": "production"}, app),
            ("rustxng", [xng, "--port", "9415"], 9415, "/healthz", "/search?format=json&language=id&q=", {}, F))
    for name, cmd, port, up, ask, env, cwd in both:
        # the engines HomeSuite puts there, and Startpage, which shows Google's results
        seed = os.path.join(F, "degoog", "engines"); os.makedirs(seed, exist_ok=True)
        if name == "degoog":
            import shutil
            for e in ("google", "startpage", "bing", "brave", "duckduckgo"): shutil.copytree(os.path.join(F, "dgx", "engines", e), os.path.join(seed, e), dirs_exist_ok=True)
        p, ok = start(name, cmd, f"http://127.0.0.1:{port}{up}", env, cwd)
        if ok is None: continue
        time.sleep(5); print(f"{name}: {held(p)} MB before the first question")
        n = took = none = 0
        for q in Q:
            t = time.time()
            try: v = json.loads(get(f"http://127.0.0.1:{port}{ask}{urllib.parse.quote(q)}")[1])
            except Exception as e: print("  ", q, "->", e); none += 1; continue
            l, dt = v.get("results") or [], time.time() - t
            n += len(l); took += dt; none += not l
            by = sorted({e for r in l for e in (r.get("engines") or [r.get("source") or r.get("engine") or "?"]) if e})
            print(f"  {q}: {len(l)} in {dt:.1f} s from {by[:8]}")
            for r in l[:4]: print(f"     {r.get('title', '')[:70]} | {r.get('url', '')[:90]}")
            if v.get("engineTimings"): print("     each:", [(x.get("name"), x.get("resultCount"), x.get("status") or x.get("error")) for x in v["engineTimings"]])
            if v.get("unresponsive_engines"): print("     silent:", str(v["unresponsive_engines"])[:300])
        print(f"== {name}: {n / len(Q):.1f} results each, {took / len(Q):.2f} s each, {none} without any, {held(p)} MB after")
        stop(p)
