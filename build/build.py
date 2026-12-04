#!/usr/bin/env python3
"""Assembles dist/HomeSuite-Server from parts the workflow built (Cinny, newoffice, degoog,
Tuwunel, mautrix-whatsapp) plus release downloads (Caddy, Bun, PdfCraft web).

    python build/build.py --cinny-dist src-cinny/dist --office-dist src-office/dist \
        --degoog-dir src-degoog --tuwunel-exe ... --whatsapp-exe ...

Any part left out is skipped (the launcher then skips that app). Runs on Windows and Linux;
--platform linux fetches Linux binaries, for a local test run.
"""
import argparse, gzip, hashlib, io, json, os, re, shutil, sys, tarfile, urllib.request, zipfile

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def versions():
    out = {}
    for line in open(os.path.join(REPO, "UPSTREAM.env"), encoding="utf-8"):
        line = line.strip()
        if line and not line.startswith("#") and "=" in line:
            k, v = line.split("=", 1)
            out[k.strip()] = v.strip()
    return out


def fetch(url):
    print(f"  fetch {url}", flush=True)
    req = urllib.request.Request(url, headers={"User-Agent": "homesuite-build"})
    tok = os.environ.get("GITHUB_TOKEN")
    if tok and "api.github.com" in url:
        req.add_header("Authorization", f"Bearer {tok}")
    with urllib.request.urlopen(req, timeout=600) as r:
        return r.read()


def safe_rel(name):
    rel = name.replace("\\", "/")
    if rel.startswith("/") or ".." in rel.split("/") or re.match(r"^[A-Za-z]:", rel):
        sys.exit(f"unsafe path in an archive: {name}")
    return rel


def unzip_member(blob, member_suffix, dest):
    with zipfile.ZipFile(io.BytesIO(blob)) as z:
        for n in z.namelist():
            if n.endswith(member_suffix):
                with z.open(n) as src, open(dest, "wb") as o:
                    shutil.copyfileobj(src, o)
                return
    sys.exit(f"{member_suffix} not found in the archive")


def copytree(src, dst, skip=lambda rel: False):
    for base, dirs, files in os.walk(src):
        rel_base = os.path.relpath(base, src)
        for f in files:
            rel = os.path.normpath(os.path.join(rel_base, f)).replace("\\", "/")
            if skip(rel):
                continue
            d = os.path.join(dst, *rel.split("/"))
            os.makedirs(os.path.dirname(d), exist_ok=True)
            shutil.copyfile(os.path.join(base, f), d)


COMPRESSIBLE = re.compile(r"\.(js|mjs|css|json|html|svg|wasm|txt|map|ttf|otf|ico|xml)$|/fonts/\d+$", re.I)


def precompress(folder, min_size=8 * 1024):
    """(unused in the zip: the launcher does this on the first start, see precompress_apps)"""
    saved = 0
    for base, _, files in os.walk(folder):
        for f in files:
            p = os.path.join(base, f)
            rel = p.replace("\\", "/")
            if f.endswith((".gz", ".br")) or not COMPRESSIBLE.search(rel) or os.path.getsize(p) < min_size:
                continue
            raw = open(p, "rb").read()
            gz = gzip.compress(raw, compresslevel=9, mtime=0)
            if len(gz) < len(raw) * 0.9:
                with open(p + ".gz", "wb") as o:
                    o.write(gz)
                saved += len(raw) - len(gz)
    print(f"  precompressed {folder}: {saved // (1024 * 1024)} MB less to send", flush=True)


def icons(dest, *names):
    os.makedirs(dest, exist_ok=True)
    for n in names:
        for f in os.listdir(os.path.join(REPO, "web", "icons")):
            if f.startswith(n + "-") or f == n + ".svg":
                shutil.copyfile(os.path.join(REPO, "web", "icons", f), os.path.join(dest, f))


# ---------------------------------------------------------------------------------------- parts
def part_bin(out, v, args, record):
    bindir = os.path.join(out, "bin")
    os.makedirs(bindir, exist_ok=True)
    win = args.platform == "windows"
    exe = ".exe" if win else ""
    cv = v["CADDY"]
    if win:
        blob = fetch(f"https://github.com/caddyserver/caddy/releases/download/v{cv}/caddy_{cv}_windows_amd64.zip")
        unzip_member(blob, "caddy.exe", os.path.join(bindir, "caddy.exe"))
    else:
        blob = fetch(f"https://github.com/caddyserver/caddy/releases/download/v{cv}/caddy_{cv}_linux_amd64.tar.gz")
        with tarfile.open(fileobj=io.BytesIO(blob)) as t:
            with t.extractfile("caddy") as s, open(os.path.join(bindir, "caddy"), "wb") as o:
                shutil.copyfileobj(s, o)
        os.chmod(os.path.join(bindir, "caddy"), 0o755)
    record["caddy"] = cv

    if args.degoog_dir:
        bv = v["BUN"]
        # the baseline build runs on older CPUs too (no AVX2 needed)
        name = "bun-windows-x64-baseline" if win else "bun-linux-x64-baseline"
        blob = fetch(f"https://github.com/oven-sh/bun/releases/download/bun-v{bv}/{name}.zip")
        unzip_member(blob, "bun" + exe, os.path.join(bindir, "bun" + exe))
        if not win:
            os.chmod(os.path.join(bindir, "bun"), 0o755)
        record["bun"] = bv

    for flag, name, key in ((args.tuwunel_exe, "tuwunel", "TUWUNEL"), (args.whatsapp_exe, "mautrix-whatsapp", "WHATSAPP")):
        if flag:
            shutil.copyfile(flag, os.path.join(bindir, name + exe))
            if not win:
                os.chmod(os.path.join(bindir, name), 0o755)
            record[name] = v[key]


def part_portal(out):
    dest = os.path.join(out, "apps", "portal")
    copytree(os.path.join(REPO, "web", "portal"), dest)
    icons(os.path.join(dest, "icons"), "chat", "office", "pdf", "search", "home")


def part_chat(out, v, args, record):
    dest = os.path.join(out, "apps", "chat")
    # source maps are only for debugging; config.json is answered by Caddy
    copytree(args.cinny_dist, dest, skip=lambda r: r.endswith(".map") or r in ("config.json", "netlify.toml"))
    icons(os.path.join(dest, "public", "hs"), "chat")
    record["cinny"] = v["CINNY"] + " + HomeSuite WhatsApp-style patch"


OFFICE_EXTS = {
    "word": ("docx", "doc", "docm", "dotx", "dotm", "dot", "odt", "ott", "fodt", "rtf", "txt", "htm", "html", "mht", "epub", "fb2"),
    "cell": ("xlsx", "xls", "xlsm", "xlsb", "xltx", "xltm", "xlt", "ods", "ots", "fods", "csv"),
    "slide": ("pptx", "ppt", "pptm", "ppsx", "ppsm", "pps", "potx", "potm", "pot", "odp", "otp", "fodp"),
    "pdf": ("pdf", "xps", "oxps", "djvu"),
}
# file_handlers wants MIME type -> extensions; Windows registers the extensions
OFFICE_TYPES = {
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document": [".docx", ".docm", ".dotx", ".dotm"],
    "application/msword": [".doc", ".dot"],
    "application/vnd.oasis.opendocument.text": [".odt", ".ott", ".fodt"],
    "application/rtf": [".rtf"],
    "application/epub+zip": [".epub"],
    "application/x-fictionbook+xml": [".fb2"],
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet": [".xlsx", ".xlsm", ".xlsb", ".xltx", ".xltm"],
    "application/vnd.ms-excel": [".xls", ".xlt"],
    "application/vnd.oasis.opendocument.spreadsheet": [".ods", ".ots", ".fods"],
    "text/csv": [".csv"],
    "application/vnd.openxmlformats-officedocument.presentationml.presentation": [".pptx", ".pptm", ".ppsx", ".ppsm", ".potx", ".potm"],
    "application/vnd.ms-powerpoint": [".ppt", ".pps", ".pot"],
    "application/vnd.oasis.opendocument.presentation": [".odp", ".otp", ".fodp"],
    "application/pdf": [".pdf"],
    "application/vnd.ms-xpsdocument": [".xps", ".oxps"],
    "image/vnd.djvu": [".djvu"],
}
assert sorted(e for v in OFFICE_TYPES.values() for e in v) == sorted("." + e for v in OFFICE_EXTS.values() for e in v if e not in ("txt", "htm", "html", "mht"))

# Fonts kept offline: what blank documents use (PowerPoint's theme names DengXian, served by Noto Sans SC) and
# the faces standing in for the usual Office fonts. Any other font still loads, and is kept, once a document uses it.
OFFICE_PACK_FAMILIES = ("Arial", "Times New Roman", "Courier New", "Calibri", "Carlito", "Caladea", "Georgia", "Verdana",
                        "Trebuchet MS", "Comic Sans MS", "Impact", "Open Sans", "Noto Sans", "OpenSymbol", "Noto Sans SC")
EDITOR_LANGS = ("en", "id")


def trim_office(dest):
    """Leave out what HomeSuite never loads: Internet Explorer builds, the Visio viewer, the phone and embed apps
    (phones get the desktop editor), 40+ editor languages, the desktop app's PNG twins of the font sprites."""
    gone = 0

    def rm(p):
        nonlocal gone
        if os.path.isdir(p):
            for b, _, fs in os.walk(p):
                gone += sum(os.path.getsize(os.path.join(b, f)) for f in fs)
            shutil.rmtree(p)
        elif os.path.isfile(p):
            gone += os.path.getsize(p)
            os.remove(p)

    for rel in ("sdkjs/visio", "web-apps/apps/visioeditor", "web-apps/vendor/monaco/monaco-for-ie",
                "sdkjs/pdf/src/engine/drawingfile_native.js", "embed-demo.html", "llms.txt", "es", "fr", "it",
                "es.html", "fr.html", "it.html"):
        rm(os.path.join(dest, *rel.split("/")))
    for base, dirs, files in os.walk(dest, topdown=True):
        rel = os.path.relpath(base, dest).replace("\\", "/")
        for d in list(dirs):
            if d == "ie" or (rel.startswith("web-apps/apps/") and rel.count("/") == 2 and d in ("mobile", "embed")):
                rm(os.path.join(base, d))
                dirs.remove(d)
        for f in files:
            p = os.path.join(base, f)
            if rel.endswith("/locale") and f.endswith(".json") and f[:-5] not in EDITOR_LANGS:
                rm(p)
            elif rel == "sdkjs/common/Images" and f.endswith(".png") and os.path.exists(p + ".bin"):
                rm(p)
    print(f"  office: left out {gone // (1024 * 1024)} MB that HomeSuite never loads", flush=True)


def write_office_pack(dest):
    """offline-pack.json: what the service worker fetches in the background so every editor opens offline."""
    files = ["/", "/home", "/editor", "/history", "/manifest.json"]
    # the pages' own bundles, followed import by import; the opt-in AI panel (6 MB, online only) stays out
    adir = os.path.join(dest, "assets")
    ref = re.compile(r"([A-Za-z0-9_.-]+\.[A-Za-z0-9_-]{8}\.(?:js|css|woff2))")
    shell, todo = set(), []
    for page in ("index.html", "home.html", "editor.html", "history.html"):
        if os.path.exists(os.path.join(dest, page)):
            todo += ref.findall(open(os.path.join(dest, page), encoding="utf-8").read())
    while todo:
        a = todo.pop()
        if a in shell or a.startswith("agent-plugin") or not os.path.isfile(os.path.join(adir, a)):
            continue
        shell.add(a)
        if a.endswith((".js", ".css")):
            todo += ref.findall(open(os.path.join(adir, a), encoding="utf-8", errors="replace").read())
    for base, _, fs in os.walk(dest):
        rel = os.path.relpath(base, dest).replace("\\", "/")
        top = rel.split("/")[0]
        for f in fs:
            path = "/" + (f if rel == "." else rel + "/" + f)
            if f.endswith((".gz", ".map", ".md", ".txt")) or f == ".precompressed":
                continue
            if rel == ".":
                if f.endswith((".js", ".json")) and f not in ("sw.js", "document_editor_service_worker.js", "offline-pack.json"):
                    files.append(path)
                continue
            if top == "assets" and f not in shell:
                continue
            if top in ("assets", "img", "libs", "hs"):
                files.append(path)
            elif top in ("sdkjs", "web-apps"):
                # the macro editor, help and the biggest-screen theme previews load only when asked for
                if "/monaco/" in path or "/help/" in path or f == "cmap.bin" or re.search(r"@(3\.5|4|4\.5|5)x\.", f):
                    continue
                files.append(path)
    catalog = open(os.path.join(dest, "sdkjs", "common", "AllFonts.js"), encoding="utf-8-sig").read()
    names = json.loads(re.search(r'__fonts_files"\] = (\[.*?\]);', catalog, re.S).group(1))
    found = set()
    for fam, nums in re.findall(r'\["([^"]+)",([-0-9,]+)\]', re.search(r'__fonts_infos"\] = \[(.*?)\];', catalog, re.S).group(1)):
        if fam in OFFICE_PACK_FAMILIES:
            found.add(fam)
            nums = [int(x) for x in nums.split(",")]
            files += ["/fonts/" + names[nums[i]] for i in (0, 2, 4, 6) if i < len(nums) and nums[i] >= 0]
    if found != set(OFFICE_PACK_FAMILIES):
        sys.exit(f"font catalog changed, not found: {sorted(set(OFFICE_PACK_FAMILIES) - found)}")
    size = sum(os.path.getsize(os.path.join(dest, *p.strip("/").split("/"))) for p in files
               if os.path.isfile(os.path.join(dest, *p.strip("/").split("/"))))
    with open(os.path.join(dest, "offline-pack.json"), "w", encoding="utf-8") as o:
        json.dump({"files": sorted(set(files))}, o, separators=(",", ":"))
    print(f"  office: offline pack of {len(files)} files, {size // (1024 * 1024)} MB", flush=True)


def part_office(out, v, args, record):
    dest = os.path.join(out, "apps", "office")
    copytree(args.office_dist, dest, skip=lambda r: r in ("_headers", "_redirects", "sitemap.xml", "robots.txt"))
    icons(os.path.join(dest, "hs"), "office")
    # no visitor statistics from your own server, and no logo fetched from the internet
    stats = re.compile(r'<script[^>]*src="https://stats\.inled\.es/[^"]*"[^>]*>\s*</script>')
    changed = 0
    for base, _, files in os.walk(dest):
        for f in files:
            if not f.endswith(".html"):
                continue
            p = os.path.join(base, f)
            s = open(p, encoding="utf-8").read()
            s2 = stats.sub("", s).replace("https://hosted.inled.es/cdn/insuite.svg", "/hs/office.svg")
            if s2 != s:
                open(p, "w", encoding="utf-8").write(s2)
                changed += 1
    print(f"  office: cleaned {changed} pages", flush=True)
    trim_office(dest)
    write_office_pack(dest)
    mpath = os.path.join(dest, "manifest.json")
    m = json.load(open(mpath, encoding="utf-8"))
    m.update(name="HomeSuite Office", short_name="Office", id="/", start_url="/home", scope="/",
             theme_color="#2b6cd8", icons=[
                 {"src": "/hs/office-192.png", "sizes": "192x192", "type": "image/png"},
                 {"src": "/hs/office-512.png", "sizes": "512x512", "type": "image/png"},
                 {"src": "/hs/office-maskable-512.png", "sizes": "512x512", "type": "image/png", "purpose": "maskable"}],
             # installed on a PC, the app can be picked as the default for these files ("Open with")
             file_handlers=[{"action": "/editor?open=launch", "accept": OFFICE_TYPES}],
             launch_handler={"client_mode": "focus-existing"})
    json.dump(m, open(mpath, "w", encoding="utf-8"), ensure_ascii=False, indent=2)
    record["newoffice"] = v["NEWOFFICE"]


def part_pdf(out, v, record):
    pv = v["PDFCRAFT"]
    dest = os.path.join(out, "apps", "pdf")
    blob = fetch(f"https://github.com/storytold/pdfcraft/releases/download/v{pv}/pdfcraft-web-{pv}.zip")
    with zipfile.ZipFile(io.BytesIO(blob)) as z:
        for n in z.namelist():
            if n.endswith("/"):
                continue
            rel = safe_rel(n.split("/", 1)[1] if "/" in n else n)
            if rel in ("_headers", ".htaccess"):
                continue
            d = os.path.join(dest, *rel.split("/"))
            os.makedirs(os.path.dirname(d), exist_ok=True)
            with z.open(n) as s, open(d, "wb") as o:
                shutil.copyfileobj(s, o)
    pwa = os.path.join(REPO, "web", "pwa", "pdf")
    icons(os.path.join(dest, "hs"), "pdf")
    shutil.copyfile(os.path.join(pwa, "manifest.webmanifest"), os.path.join(dest, "manifest.webmanifest"))
    idx = os.path.join(dest, "index.html")
    html = open(idx, encoding="utf-8").read()
    if "</head>" not in html:
        sys.exit("PdfCraft index.html has no </head>; the PWA patch needs updating")
    html = html.replace("</head>", open(os.path.join(pwa, "register.html"), encoding="utf-8").read() + "  </head>", 1)
    open(idx, "w", encoding="utf-8").write(html)
    # offline: the page, its scripts and WebAssembly; the OCR models stay on demand (cached when used)
    files = []
    for base, _, fs in os.walk(dest):
        for f in fs:
            rel = "/" + os.path.relpath(os.path.join(base, f), dest).replace("\\", "/")
            if rel.startswith(("/models/", "/licenses/")) or rel.endswith((".md", ".gz", "LICENSE-MIT", "LICENSE-APACHE", "NOTICE")) or rel == "/sw.js":
                continue
            files.append(rel)
    files.sort()
    ver = hashlib.sha256("".join(f"{f}:{os.path.getsize(os.path.join(dest, f[1:]))}" for f in files).encode()).hexdigest()[:12]
    sw = open(os.path.join(pwa, "sw.js"), encoding="utf-8").read()
    sw = sw.replace("'__VERSION__'", json.dumps(ver)).replace("__PRECACHE__", json.dumps(files, indent=1))
    open(os.path.join(dest, "sw.js"), "w", encoding="utf-8").write(sw)
    record["pdfcraft"] = pv


def part_search(out, v, args, record):
    dest = os.path.join(out, "apps", "search")
    src = args.degoog_dir
    keep = ("src/", "node_modules/", "package.json", "tsconfig.json", "bunfig.toml", "LICENSE", "third-party/")
    copytree(src, dest, skip=lambda r: not r.startswith(keep) or r.startswith("src/") and "/__tests__/" in r)
    sw = os.path.join(dest, "src", "public", "sw.js")
    s = open(sw, encoding="utf-8").read()
    if "HomeSuite" not in s:
        s += open(os.path.join(REPO, "web", "pwa", "search", "sw-offline.js"), encoding="utf-8").read()
        open(sw, "w", encoding="utf-8").write(s)
    man = os.path.join(dest, "src", "public", "favicon", "site.webmanifest")
    m = json.load(open(man, encoding="utf-8"))
    m.update(short_name="Cari", id="/")
    json.dump(m, open(man, "w", encoding="utf-8"), indent=2)
    record["degoog"] = v["DEGOOG"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.join(REPO, "dist", "HomeSuite-Server"))
    ap.add_argument("--platform", choices=("windows", "linux"), default="windows" if os.name == "nt" else "linux")
    ap.add_argument("--cinny-dist")
    ap.add_argument("--office-dist")
    ap.add_argument("--degoog-dir", help="degoog checkout after bun install --production and bun run build")
    ap.add_argument("--tuwunel-exe")
    ap.add_argument("--whatsapp-exe")
    ap.add_argument("--no-pdf", action="store_true")
    args = ap.parse_args()

    v = versions()
    out = os.path.abspath(args.out)
    if os.path.exists(out):
        shutil.rmtree(out)
    os.makedirs(out)
    record = {}
    print("bin", flush=True)
    part_bin(out, v, args, record)
    print("portal", flush=True)
    part_portal(out)
    if args.cinny_dist:
        print("chat", flush=True)
        part_chat(out, v, args, record)
    if args.office_dist:
        print("office", flush=True)
        part_office(out, v, args, record)
    if not args.no_pdf:
        print("pdf", flush=True)
        part_pdf(out, v, record)
    if args.degoog_dir:
        print("search", flush=True)
        part_search(out, v, args, record)

    shutil.copyfile(os.path.join(REPO, "homesuite.env.example"), os.path.join(out, "homesuite.env.example"))
    shutil.copyfile(os.path.join(REPO, "docs", "BACA-SAYA.txt"), os.path.join(out, "BACA-SAYA.txt"))
    for f in os.listdir(os.path.join(REPO, "scripts")):
        shutil.copyfile(os.path.join(REPO, "scripts", f), os.path.join(out, f))
    copytree(os.path.join(REPO, "docs", "licenses"), os.path.join(out, "LICENSES"))
    with open(os.path.join(out, "VERSIONS.txt"), "w", encoding="utf-8") as f:
        f.write(f"HomeSuite Server {open(os.path.join(REPO, 'RELEASE_VERSION')).read().strip()}\n")
        for k, val in record.items():
            f.write(f"{k}: {val}\n")
    print("done:", out)


if __name__ == "__main__":
    main()
