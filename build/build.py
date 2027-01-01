#!/usr/bin/env python3
"""Assembles dist/HomeSuite-Server from parts the workflow built (gomuks, newoffice, degoog,
the mautrix bridges, Redlib, yarr, the Rust launcher) plus release downloads (Bun, PdfCraft
web, TubeHaus, Python + yt-dlp, ffmpeg, FileBrowser, Koma).

    python build/build.py --office-dist src-office/dist \
        --degoog-dir src-degoog --whatsapp-exe ... --redlib-exe ... --yarr-exe ... \
        --launcher-exe launcher/target/release/HomeSuite-Server.exe

Any part left out is skipped (the launcher then skips that app). Runs on Windows and Linux;
--platform linux fetches Linux binaries, for a local test run.
"""
import argparse, base64, glob, gzip, hashlib, io, json, os, re, shutil, subprocess, sys, tarfile, tempfile, urllib.request, zipfile, zlib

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
    for attempt in range(4):
        try:
            with urllib.request.urlopen(req, timeout=600) as r:
                return r.read()
        except Exception as e:
            if attempt == 3:
                raise
            print(f"  retry ({e})", flush=True)


def gh_release(repo, tag="latest", pre=False):
    if tag != "latest":
        return json.loads(fetch(f"https://api.github.com/repos/{repo}/releases/tags/{tag}"))
    if not pre:
        return json.loads(fetch(f"https://api.github.com/repos/{repo}/releases/latest"))
    # the newest release, pre-releases included (some projects only publish those)
    return next(r for r in json.loads(fetch(f"https://api.github.com/repos/{repo}/releases?per_page=10")) if not r["draft"])


def chmod_x(p):
    if os.name != "nt":
        os.chmod(p, 0o755)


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
    # one JavaScript runtime for everything: the search engine, TubeHaus' SABR helper and yt-dlp's challenges
    bv = v["BUN"]
    # the baseline build runs on older CPUs too (no AVX2 needed)
    name = "bun-windows-x64-baseline" if win else "bun-linux-x64-baseline"
    blob = fetch(f"https://github.com/oven-sh/bun/releases/download/bun-v{bv}/{name}.zip")
    unzip_member(blob, "bun" + exe, os.path.join(bindir, "bun" + exe))
    chmod_x(os.path.join(bindir, "bun" + exe))
    record["bun"] = bv

    for flag, name, key in ((args.whatsapp_exe, "mautrix-whatsapp", "WHATSAPP"),
                            (args.redlib_exe, "redlib", "REDLIB"), (args.yarr_exe, "yarr", "YARR"),
                            (args.gomuks_exe, "gomuks", "GOMUKS")):
        if flag:
            shutil.copyfile(flag, os.path.join(bindir, name + exe))
            chmod_x(os.path.join(bindir, name + exe))
            record[name] = v[key] + (" + auto full text" if name == "yarr" else "")
    # the other chat bridges: mautrix-<name>.exe, each with its version from UPSTREAM.env
    keys = {"instagram": "META"}
    for f in args.bridge_exe or []:
        name = os.path.splitext(os.path.basename(f))[0]
        key = keys[name.removeprefix("mautrix-")]
        shutil.copyfile(f, os.path.join(bindir, name + exe))
        chmod_x(os.path.join(bindir, name + exe))
        record[name] = v[key].split()[-1]
    if args.launcher_exe:
        shutil.copyfile(args.launcher_exe, os.path.join(out, "HomeSuite-Server" + exe))
        chmod_x(os.path.join(out, "HomeSuite-Server" + exe))


def part_tubehaus(out, v, record):
    """TubeHaus (server + web), patched to run from this folder: yt-dlp from the bundled Python, bun for deno."""
    repo, ref = v["TUBEHAUS"].split()
    tmp = tempfile.mkdtemp(prefix="tubehaus-src-")
    src = os.path.join(tmp, "tubehaus")
    # line endings as upstream has them (git on Windows would turn them into CRLF; the patches match LF)
    git = ["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf", "-c", "advice.detachedHead=false"]
    # a tag, or a commit between two releases
    subprocess.check_call(git + ["init", "--quiet", src])
    subprocess.check_call(git + ["-C", src, "fetch", "--quiet", "--depth", "1", f"https://github.com/{repo}", ref])
    subprocess.check_call(git + ["-C", src, "checkout", "--quiet", "FETCH_HEAD"])
    sha = subprocess.check_output(["git", "-C", src, "rev-parse", "HEAD"], text=True).strip()
    dest = os.path.join(out, "tubehaus")
    for d in ("server", "web"):
        shutil.copytree(os.path.join(src, d), os.path.join(dest, d), ignore=shutil.ignore_patterns("__pycache__", "build", "*.pyc"))
    # the page written once more for TVs with a Chromium before 85: HomeSuite does not serve it
    shutil.rmtree(os.path.join(dest, "web", "old"), ignore_errors=True)
    shutil.copyfile(os.path.join(src, "LICENSE"), os.path.join(dest, "LICENSE-tubehaus.txt"))
    shutil.rmtree(tmp, ignore_errors=True)
    subprocess.check_call([sys.executable, os.path.join(REPO, "build", "tubehaus", "patch_server.py"),
                           os.path.join(dest, "server", "tubehaus_server.py")])
    subprocess.check_call([sys.executable, os.path.join(REPO, "build", "tubehaus", "patch_web.py"), os.path.join(dest, "web")])
    for src_name, dst_name in (("tube.svg", "icon.svg"), ("tube-192.png", "icon-192.png"), ("tube-512.png", "icon-512.png")):
        shutil.copyfile(os.path.join(REPO, "web", "icons", src_name), os.path.join(dest, "web", "y", dst_name))
    copytree(os.path.join(REPO, "extras", "redirect"), os.path.join(out, "redirect"))
    record["tubehaus"] = f"{ref} ({sha[:12]})"


def part_python(out, v, args, record):
    """Python (the embeddable zip: a plain folder, nothing installed) with yt-dlp in it. yt-dlp runs as
    python -m yt_dlp, so there is no second Python inside a yt-dlp.exe."""
    if args.platform != "windows":
        print("  python: Windows only (a Linux test uses the system Python)", flush=True)
        return
    pv = v["PYTHON"]
    pdir = os.path.join(out, "python")
    with zipfile.ZipFile(io.BytesIO(fetch(f"https://www.python.org/ftp/python/{pv}/python-{pv}-embed-amd64.zip"))) as z:
        z.extractall(pdir)
    site = os.path.join(pdir, "Lib", "site-packages")
    major_minor = "".join(pv.split(".")[:2])
    # wheels for the bundled Python and Windows, whatever Python and system run this build
    subprocess.check_call([sys.executable, "-m", "pip", "install", "--quiet", "--disable-pip-version-check", "--no-compile",
                           "--target", site, "--platform", "win_amd64", "--python-version", pv.rsplit(".", 1)[0],
                           "--implementation", "cp", "--only-binary=:all:", args.ytdlp_spec])
    # Pip makes the programs in bin anew each time, with the time in them, and lists their checksums. They are not taken along
    # (below), so their lines go too: else this part looked new in every update.
    for f in glob.glob(os.path.join(site, "*.dist-info", "RECORD")):
        lines = sorted(l for l in open(f, encoding="utf-8", newline="").read().splitlines() if not re.match(r"(\.\./)+(bin|Scripts|share)/|bin/", l.strip('"')))
        with open(f, "w", encoding="utf-8", newline="\n") as o:
            o.write("\n".join(lines) + "\n")
    for junk in glob.glob(os.path.join(site, "bin")) + glob.glob(os.path.join(site, "share")) + glob.glob(os.path.join(site, "**", "__pycache__"), recursive=True):
        shutil.rmtree(junk, ignore_errors=True)
    pth = os.path.join(pdir, f"python{major_minor}._pth")
    lines = open(pth, encoding="utf-8").read().splitlines()
    if "Lib\\site-packages" not in lines:
        lines.insert(1, "Lib\\site-packages")
    open(pth, "w", encoding="utf-8").write("\n".join(lines) + "\n")
    ver = [d for d in os.listdir(site) if re.match(r"yt_dlp-.*\.dist-info$", d)]
    record["python"] = pv
    record["yt-dlp"] = ver[0][7:-10] if ver else args.ytdlp_spec


def ffmpeg_archive(kind):
    """The newest build. Its files are gone for some minutes each day while they are replaced: the newest dated
    release has the same ones under another name."""
    try:
        return fetch("https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-" + kind)
    except Exception as e:
        print(f"  ffmpeg: the newest is not there ({e}), so a dated one", flush=True)
    for r in json.loads(fetch("https://api.github.com/repos/BtbN/FFmpeg-Builds/releases?per_page=10")):
        for a in r["assets"]:
            if r["tag_name"].startswith("autobuild-") and a["name"].startswith("ffmpeg-N-") and a["name"].endswith("-" + kind):
                return fetch(a["browser_download_url"])
    raise SystemExit("no ffmpeg build found")


def part_ffmpeg(out, record, args):
    """ffmpeg: TubeHaus' HD saves, FileBrowser's previews and the player's conversions. The "shared" build keeps
    the codecs in DLLs that ffmpeg.exe and ffprobe.exe share (150 MB less than two static exes)."""
    bindir = os.path.join(out, "bin")
    if args.platform != "windows":
        import tarfile
        blob = ffmpeg_archive("linux64-gpl.tar.xz")
        with tarfile.open(fileobj=io.BytesIO(blob), mode="r:xz") as t:
            for m in t.getmembers():
                if m.isfile() and m.name.split("/")[-2:-1] == ["bin"] and os.path.basename(m.name) in ("ffmpeg", "ffprobe"):
                    with t.extractfile(m) as src, open(os.path.join(bindir, os.path.basename(m.name)), "wb") as o:
                        shutil.copyfileobj(src, o)
                    chmod_x(os.path.join(bindir, os.path.basename(m.name)))
        record["ffmpeg"] = "BtbN master-latest linux64-gpl"
        return
    # a build of our own (build/ffmpeg/build.sh): a fifth of the size, with every reader and only the writers in use
    if args.ffmpeg_zip:
        with zipfile.ZipFile(args.ffmpeg_zip) as z:
            z.extractall(bindir)
            got = set(z.namelist())
        if not {"ffmpeg.exe", "ffprobe.exe"} <= got:
            sys.exit(f"{args.ffmpeg_zip}: got {sorted(got)}")
        record["ffmpeg"] = "8.0.1, small (build/ffmpeg/build.sh)"
        return
    with zipfile.ZipFile(io.BytesIO(ffmpeg_archive("win64-gpl-shared.zip"))) as z:
        got = set()
        for m in z.infolist():
            parts = m.filename.split("/")
            b = parts[-1]
            if len(parts) >= 2 and parts[-2] == "bin" and (b in ("ffmpeg.exe", "ffprobe.exe") or b.lower().endswith(".dll")):
                with z.open(m) as src, open(os.path.join(bindir, b), "wb") as o:
                    shutil.copyfileobj(src, o)
                got.add(b)
    if not {"ffmpeg.exe", "ffprobe.exe"} <= got or not any(g.startswith("avcodec") for g in got):
        sys.exit(f"ffmpeg shared zip: missing exes or DLLs, got {sorted(got)}")
    record["ffmpeg"] = "BtbN master-latest win64-gpl-shared"


UPX = ("https://github.com/upx/upx/releases/download/v5.0.2/upx-5.0.2-win64.zip", "1cff6d6ee01c404d4a1ae56003056bd4cfa28d0a5cea1d0950daaf872a4facc9")


def without_upx(blob):
    """FileBrowser comes packed with UPX: it unpacks itself into memory at each start, all of it, and Windows can give none
    of that back. Unpacked here the download is as large as before, and only what is used stays in memory."""
    if b"UPX!" not in blob[:4096]:
        return blob
    z = fetch(UPX[0])
    if hashlib.sha256(z).hexdigest() != UPX[1]:
        sys.exit("upx: not the file that was expected")
    d = tempfile.mkdtemp()
    tool, f = os.path.join(d, "upx.exe"), os.path.join(d, "fb.exe")
    unzip_member(z, "upx.exe", tool)
    with open(f, "wb") as o:
        o.write(blob)
    subprocess.check_call([tool, "-q", "-d", f])
    plain = open(f, "rb").read()
    print(f"  files: unpacked, {len(blob) >> 20} MB -> {len(plain) >> 20} MB on the disk", flush=True)
    return plain


def part_tools(out, v, args, record):
    """yarr (when the workflow did not build it), FileBrowser, Koma, whisper.cpp (optional)."""
    bindir = os.path.join(out, "bin")
    win = args.platform == "windows"
    exe = ".exe" if win else ""
    if not args.yarr_exe and win:
        repo, tag = v["YARR"].split()
        with zipfile.ZipFile(io.BytesIO(fetch(f"https://github.com/{repo}/releases/download/{tag}/yarr_windows_amd64.zip"))) as z:
            names = [m for m in z.namelist() if os.path.basename(m) in ("yarr", "yarr.exe")]
            with z.open(names[0]) as src, open(os.path.join(bindir, "yarr.exe"), "wb") as o:
                shutil.copyfileobj(src, o)
        record["yarr"] = tag

    repo, tag = v["FILEBROWSER"].split()
    if win:
        with open(os.path.join(bindir, "filebrowser.exe"), "wb") as f:
            f.write(without_upx(fetch(f"https://github.com/{repo}/releases/download/{tag}/filebrowser.exe")))
    else:
        # the asset is a plain binary or a .tar.gz, by release: take what this one has
        a = next((a for a in gh_release(repo, tag)["assets"] if "linux-amd64" in a["name"] and not a["name"].endswith((".sha256", ".txt"))), None)
        if not a:
            sys.exit(f"FileBrowser {tag}: no linux-amd64 asset")
        blob = fetch(a["browser_download_url"])
        if a["name"].endswith(".tar.gz"):
            import tarfile
            with tarfile.open(fileobj=io.BytesIO(blob)) as t:
                m = next(m for m in t.getmembers() if os.path.basename(m.name) == "filebrowser")
                blob = t.extractfile(m).read()
        with open(os.path.join(bindir, "filebrowser"), "wb") as o:
            o.write(blob)
        chmod_x(os.path.join(bindir, "filebrowser"))
    record["filebrowser"] = tag
    # its icons, 3.8 MB in every weight and size: the one weight it uses is an eighth of that (the launcher sends this)
    font = fetch(f"https://raw.githubusercontent.com/{repo}/{tag}/frontend/public/fonts/material-symbols.woff2")
    light = lighter_font(font, GRAD=0, opsz=24, wght=400)
    os.makedirs(os.path.join(out, "apps", "files"), exist_ok=True)
    with open(os.path.join(out, "apps", "files", "material-symbols.woff2"), "wb") as o:
        o.write(light)
    print(f"  files: icons {len(font) >> 10} KB -> {len(light) >> 10} KB", flush=True)

    if not args.no_manga:
        # Koma: the manga server in Rust, with Suwayomi's page and addresses
        repo, tag = v["KOMA"].split()
        kind = "x86_64-pc-windows-msvc.zip" if win else "x86_64-unknown-linux-gnu.tar.gz"
        blob = io.BytesIO(fetch(f"https://github.com/{repo}/releases/download/{tag}/koma-server-{tag}-{kind}"))
        if win:
            with zipfile.ZipFile(blob) as z:
                files = {os.path.basename(m): z.read(m) for m in z.namelist() if not m.endswith("/")}
        else:
            import tarfile
            with tarfile.open(fileobj=blob, mode="r:gz") as tar:
                files = {os.path.basename(m.name): tar.extractfile(m).read() for m in tar.getmembers() if m.isfile()}
        for name, to in (("koma-server" + exe, "koma-server" + exe), ("LICENSE", "LICENSE-koma.txt")):
            with open(os.path.join(bindir, to), "wb") as o:
                o.write(files[name])
        chmod_x(os.path.join(bindir, "koma-server" + exe))
        record["koma"] = tag

    if args.with_whisper and win:
        rel = gh_release("ggml-org/whisper.cpp")
        blob = fetch(f"https://github.com/ggml-org/whisper.cpp/releases/download/{rel['tag_name']}/whisper-bin-x64.zip")
        wdir = os.path.join(bindir, "whisper")
        os.makedirs(wdir, exist_ok=True)
        with zipfile.ZipFile(io.BytesIO(blob)) as z:
            names = [m for m in z.namelist() if os.path.basename(m) == "whisper-cli.exe"]
            if not names:
                sys.exit("whisper-cli.exe not in whisper-bin-x64.zip")
            folder = os.path.dirname(names[0])
            for m in z.infolist():
                if os.path.dirname(m.filename) == folder and not m.is_dir():
                    with z.open(m) as s_, open(os.path.join(wdir, os.path.basename(m.filename)), "wb") as o:
                        shutil.copyfileobj(s_, o)
        with open(os.path.join(wdir, "ggml-base-q5_1.bin"), "wb") as f:
            f.write(fetch("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin"))
        record["whisper.cpp"] = rel["tag_name"]


def finish_worker(path, kept_first=False, **values):
    """Fills in a service worker's __NAME__ places and web/pwa/silent.js. What comes out must really be a worker that
    answers offline: once this wrote an empty file, and the player could not be opened with the server off.
    `kept_first`: one that answers from what it kept, and so never waits for a server that is switched off."""
    s = open(path, encoding="utf-8").read()
    if not kept_first:
        values["/* __SILENT__ */"] = open(os.path.join(REPO, "web", "pwa", "silent.js"), encoding="utf-8").read()
    for place, value in values.items():
        place = place if place.startswith("/*") else f"__{place}__"
        if s.count(place) != 1:
            sys.exit(f"{path}: expected one {place}, found {s.count(place)}")
        s = s.replace(place, value)
    if "respondWith(" not in s or not kept_first and "hsServerOr(" not in s:
        sys.exit(f"{path}: does not answer offline")
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(s)


def part_player(out):
    dest = os.path.join(out, "apps", "player")
    copytree(os.path.join(REPO, "web", "player"), dest)
    icons(os.path.join(dest, "hs"), "player")
    ver = hashlib.sha256(open(os.path.join(dest, "index.html"), "rb").read()).hexdigest()[:12]
    finish_worker(os.path.join(dest, "sw.js"), VERSION=ver)


def part_game(out, v, record):
    """the games' page with mGBA, which runs in the browser; launcher/src/games.rs keeps games and progress"""
    mv = v["MGBA_WASM"]
    dest = os.path.join(out, "apps", "game")
    copytree(os.path.join(REPO, "web", "game"), dest)
    icons(os.path.join(dest, "hs"), "game")
    about = json.loads(fetch(f"https://registry.npmjs.org/@thenick775/mgba-wasm/{mv}"))["dist"]
    blob = fetch(about["tarball"])
    if about["integrity"] != "sha512-" + base64.b64encode(hashlib.sha512(blob).digest()).decode():
        sys.exit("mgba-wasm: the package is not what npm says it is")
    os.makedirs(os.path.join(dest, "mgba"))
    with tarfile.open(fileobj=io.BytesIO(blob)) as t:
        for f in ("mgba.wrapper.js", "mgba.js", "mgba.wasm", "mgba.data"):
            with open(os.path.join(dest, "mgba", f), "wb") as o:
                o.write(t.extractfile("package/dist/" + f).read())
    h = hashlib.sha256()
    for f in ("index.html", "app.js", "sync.js", "sw.js", "manifest.webmanifest"):
        h.update(open(os.path.join(dest, f), "rb").read())
    ver = h.hexdigest()[:12]
    p = os.path.join(dest, "sw.js")
    s = open(p, encoding="utf-8").read()
    if "__VERSION__" not in s or "__EMULATOR__" not in s:
        sys.exit(f"{p}: has no place for its version")
    with open(p, "w", encoding="utf-8", newline="\n") as o:
        o.write(s.replace("__VERSION__", ver).replace("__EMULATOR__", mv))
    record["mgba-wasm"] = mv


# what llama-server needs of llama.cpp's packages; of the processor's variants all but those for servers (it picks one)
ENGINE = re.compile(r"^(?!llama(\.exe)?$)(lib)?(llama-server(-impl)?|llama-common|llama|mtmd|ggml|ggml-base|ggml-vulkan|omp|"
                    r"ggml-cpu-(x64|sse42|sandybridge|ivybridge|piledriver|haswell|skylakex|icelake|alderlake|zen4))"
                    r"(\.exe|\.dll|\.so(\.\d+)*)?$|^LICENSE")


def part_asisten(out, v, args, record):
    """the assistant's page, and llama.cpp, which runs its model (launcher/src/asisten; the model itself is fetched on
    the PC, by the choice of the one who uses it)"""
    dest = os.path.join(out, "apps", "asisten")
    copytree(os.path.join(REPO, "web", "asisten"), dest)
    icons(os.path.join(dest, "hs"), "asisten")
    h = hashlib.sha256()
    for f in sorted(os.listdir(dest)):
        if os.path.isfile(os.path.join(dest, f)):
            h.update(open(os.path.join(dest, f), "rb").read())
    for f in ("index.html", "sw.js"):
        p = os.path.join(dest, f)
        s = open(p, encoding="utf-8").read()
        if "__VERSION__" not in s:
            sys.exit(f"{p}: has no place for its version")
        with open(p, "w", encoding="utf-8", newline="\n") as o:
            o.write(s.replace("__VERSION__", h.hexdigest()[:12]))
    tag, win = v["LLAMACPP"], args.platform == "windows"
    name = f"llama-{tag}-bin-" + ("win-vulkan-x64.zip" if win else "ubuntu-vulkan-x64.tar.gz")
    blob = fetch(f"https://github.com/ggml-org/llama.cpp/releases/download/{tag}/{name}")
    to = os.path.join(out, "bin", "llama")
    os.makedirs(to)
    if win:
        with zipfile.ZipFile(io.BytesIO(blob)) as z:
            for n in z.namelist():
                if ENGINE.match(n):
                    with z.open(n) as src, open(os.path.join(to, n), "wb") as o:
                        shutil.copyfileobj(src, o)
        # Microsoft's C++ runtime beside it: a slim Windows may not have it
        for f in args.vcredist or []:
            shutil.copyfile(f, os.path.join(to, os.path.basename(f).lower()))
    else:
        with tarfile.open(fileobj=io.BytesIO(blob)) as t:
            files = {os.path.basename(m.name): m for m in t.getmembers() if not m.isdir()}
            for n, m in files.items():
                # libllama.so.1 > libllama.so.1.2.0: one file, under the name the programs ask for
                if not ENGINE.match(n) or n.startswith("lib") and n.endswith(".so") and m.issym():
                    continue
                real = m
                while real.issym():
                    real = files[os.path.basename(real.linkname)]
                if not m.issym() and any(x.issym() and os.path.basename(x.linkname) == n for x in files.values()):
                    continue
                with open(os.path.join(to, n), "wb") as o:
                    o.write(t.extractfile(real).read())
                chmod_x(os.path.join(to, n))
    server = os.path.join(to, "llama-server" + (".exe" if win else ""))
    if not os.path.isfile(server):
        sys.exit(f"{name}: no llama-server in it")
    record["llama.cpp"] = tag
    # the engine for NVIDIA's cards of 2014 to 2016: only where to get it, for a PC that has one (engine.rs, `Cuda`)
    if win and args.cuda_zip:
        b = open(args.cuda_zip, "rb").read()
        patch = b"".join(open(p, "rb").read().replace(b"\r\n", b"\n") for p in sorted(glob.glob(os.path.join(REPO, "patches", "llama", "*.patch"))))
        size, sum_ = v["CUDART"].split()
        # (the launcher puts its own version there: with it in this file, 20 MB of engine looked new in every update)
        at = "https://github.com/{}/releases/download/v{{versi}}/{}".format(
            os.environ.get("GITHUB_REPOSITORY", "VCoklat/homesuite-windows-server"), os.path.basename(args.cuda_zip))
        with open(os.path.join(to, "cuda.json"), "w", encoding="utf-8", newline="\n") as o:
            json.dump({"version": f"{tag}-{hashlib.sha256(patch).hexdigest()[:8]}",
                       "engine": {"url": at, "size": len(b), "sum": hashlib.sha256(b).hexdigest()},
                       "runtime": {"url": f"https://github.com/ggml-org/llama.cpp/releases/download/{tag}/cudart-llama-bin-win-cuda-12.4-x64.zip",
                                   "size": int(size), "sum": sum_}}, o, indent=1)


def part_portal(out):
    dest = os.path.join(out, "apps", "portal")
    copytree(os.path.join(REPO, "web", "portal"), dest)
    icons(os.path.join(dest, "icons"), "chat", "office", "pdf", "search", "home", "player", "game", "asisten", "tube", "reddit", "rss", "files", "manga")
    files = {}
    for base, _, fs in os.walk(dest):
        for f in fs:
            p = os.path.join(base, f)
            rel = "/" + os.path.relpath(p, dest).replace("\\", "/")
            # of the pictures, those the pages show (the others are for installing)
            if rel != "/sw.js" and (not rel.startswith("/icons/") or rel.endswith(".svg") or rel == "/icons/home-192.png"):
                files["/" + rel[1:].removesuffix("index.html")] = hashlib.sha256(open(p, "rb").read()).hexdigest()
    finish_worker(os.path.join(dest, "sw.js"), FILES=json.dumps(sorted([*files, "/ports.json"]), indent=1),
                  VERSION=hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()[:12])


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
    # .pdf belongs to PdfCraft (the PDF app), so Windows offers one HomeSuite app for PDFs
    "application/vnd.ms-xpsdocument": [".xps", ".oxps"],
    "image/vnd.djvu": [".djvu"],
}
assert sorted(e for v in OFFICE_TYPES.values() for e in v) == sorted("." + e for v in OFFICE_EXTS.values() for e in v if e not in ("txt", "htm", "html", "mht", "pdf"))

# Fonts kept offline: what blank documents use (PowerPoint's theme names DengXian, served by Noto Sans SC) and
# the faces standing in for the usual Office fonts. Any other font still loads, and is kept, once a document uses it.
OFFICE_PACK_FAMILIES = ("Arial", "Times New Roman", "Courier New", "Calibri", "Carlito", "Caladea", "Georgia", "Verdana",
                        "Trebuchet MS", "Comic Sans MS", "Impact", "Open Sans", "Noto Sans", "OpenSymbol", "Noto Sans SC")
# The faces the editor puts in for fonts it does not ship (Cambria -> Caladea, Tahoma and Segoe UI -> DejaVu Sans,
# Consolas -> DejaVu Sans Mono, Arial Narrow -> Liberation Sans Narrow, Symbol and Wingdings -> Symbola/OpenSymbol, ...),
# so documents that use them also open offline with the right look. Kept if the catalog has them.
OFFICE_PACK_EXTRA = ("Arial Black", "Andale Mono", "DejaVu Sans", "DejaVu Sans Condensed", "DejaVu Sans Mono", "DejaVu Serif",
                     "Liberation Sans", "Liberation Serif", "Liberation Mono", "Liberation Sans Narrow", "Open Sans Light",
                     "Open Sans Semibold", "Open Sans Extrabold", "Ubuntu", "Symbola", "Webdings", "Noto Naskh Arabic",
                     "Noto Sans Hebrew", "Noto Emoji")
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


def blank_documents(dest):
    """New documents start the way Word's and PowerPoint's do: Calibri, English names, A4. The editors bring Chinese
    templates (font 等线, justified text, slide layouts called 标题幻灯片), which besides made the first opening of any new
    document fetch two Chinese fonts, 10 of its 18 MB.

    web/office/blank-*.txt are web/office/blank.docx and blank.pptx in the editors' own format (made once with the
    editors' converter: AscCommon.x2t.convertToBin in an open editor, then "DOCY;v5;<length>;<base64>")."""
    for app, name in (("documenteditor", "docx"), ("presentationeditor", "pptx")):
        text = open(os.path.join(REPO, "web", "office", f"blank-{name}.txt"), encoding="ascii").read().strip()
        p = os.path.join(dest, "web-apps", "apps", app, "main", "app.js")
        s = open(p, encoding="utf-8", newline="").read()
        s, n = re.subn(r'binary:"%s;v\d+;\d+;[A-Za-z0-9+/=]*"' % text[:4], lambda _: f'binary:"{text}"', s)
        if n != 1:
            sys.exit(f"{p}: {n} blank documents found, not 1; blank_documents needs updating")
        with open(p, "w", encoding="utf-8", newline="") as o:
            o.write(s)
    # Calibri is shown with Carlito, whose bold and italic are there but were not used for it: Word files broke their
    # lines in other places than in Word
    p = os.path.join(dest, "sdkjs", "common", "AllFonts.js")
    s = open(p, encoding="utf-8", newline="").read()
    all_four = re.search(r'\["Carlito",([-0-9,]+)\]', s).group(1)
    s, n = re.subn(r'\["Calibri",([-0-9,]+)\]', f'["Calibri",{all_four}]', s)
    if n != 1 or "-1" in all_four:
        sys.exit(f"{p}: the font catalog changed; blank_documents needs updating")
    with open(p, "w", encoding="utf-8", newline="") as o:
        o.write(s)


# what an editor asks for first, in this order; the rest of the offline pack follows
OFFICE_FIRST = [re.compile(r) for r in (
    r"/$|/(home|editor|history|manifest\.json|hs-receive)$|/[^/]+\.js(on)?$", r"/assets/", r"/(hs|img|libs)/",
    r"/web-apps/apps/(documenteditor|spreadsheeteditor|presentationeditor|pdfeditor)/main/(index\.html|app\.js|code\.js|resources/css/|locale/)",
    r"/sdkjs/(word|cell|slide|pdf)/", r"/sdkjs/common/(AllFonts\.js|libfont/|wasm/|hash/|zlib/|Images/)", r"/web-apps/vendor/",
    r"/fonts/", r"/web-apps/")]


def write_office_pack(dest):
    """offline-files.json: what the service worker fetches in the background so every editor opens offline."""
    files = ["/", "/home", "/editor", "/history", "/manifest.json", "/hs-receive"]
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
            if f.endswith((".gz", ".map", ".md", ".txt")) or f == ".precompressed" or f.endswith(".br") and f[:-3] in fs:
                continue
            if rel == ".":
                if f.endswith((".js", ".json")) and f not in ("sw.js", "document_editor_service_worker.js", "offline-pack.json", "offline-files.json"):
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
        if fam in OFFICE_PACK_FAMILIES or fam in OFFICE_PACK_EXTRA:
            found.add(fam)
            nums = [int(x) for x in nums.split(",")]
            files += ["/fonts/" + names[nums[i]] for i in (0, 2, 4, 6) if i < len(nums) and nums[i] >= 0]
    if not set(OFFICE_PACK_FAMILIES) <= found:
        sys.exit(f"font catalog changed, not found: {sorted(set(OFFICE_PACK_FAMILIES) - found)}")
    if set(OFFICE_PACK_EXTRA) - found:
        print(f"  office: not in the font catalog (left out): {sorted(set(OFFICE_PACK_EXTRA) - found)}", flush=True)
    # [path, hash of the content, bytes on the line (about)]: the worker fetches a file anew only when its content changed
    listed, size = [], 0
    for path in set(files):
        p = os.path.join(dest, *path.strip("/").split("/"))
        if path == "/" or not os.path.isfile(p):
            listed.append([path, "", 0])
            continue
        data = open(p, "rb").read()
        line = len(data)
        if line > 8192 and not path.endswith((".png", ".br", ".woff2", ".gif", ".jpg", ".cur")):
            line = min(line, len(zlib.compress(data, 6)) * 86 // 100)  # sent as brotli, a little smaller than this
        size += line
        listed.append([path, hashlib.sha256(data).hexdigest()[:16], line])
    listed.sort(key=lambda f: (next((i for i, r in enumerate(OFFICE_FIRST) if r.match(f[0])), 99), f[0]))
    with open(os.path.join(dest, "offline-files.json"), "w", encoding="utf-8") as o:
        json.dump({"files": listed}, o, separators=(",", ":"))
    # the worker of HomeSuite 0.8.7 and older, still at work on a device when this version is first opened, reads plain
    # names here: nothing more for it to do
    with open(os.path.join(dest, "offline-pack.json"), "w", encoding="utf-8") as o:
        o.write('{"files":[]}')
    print(f"  office: offline pack of {len(listed)} files, {size // (1024 * 1024)} MB on the line", flush=True)


def stamp_wasm(dest):
    """The converter of the editors (x2t.wasm.br, 7 MB) is kept by browsers for a year, but its address was always the same: after
    an update of newoffice they would have gone on with the old one. Its address names its content now."""
    d = os.path.join(dest, "sdkjs", "common", "wasm", "x2t")
    tag = hashlib.sha256(open(os.path.join(d, "x2t.wasm.br"), "rb").read()).hexdigest()[:12]
    for f, places in (("x2t_helper.js", 1), ("x2t.worker.js", 1)):
        p = os.path.join(d, f)
        s = open(p, encoding="utf-8", newline="").read()
        s, n = re.subn(r"x2t\.wasm\.br(?=['\"])", f"x2t.wasm.br?v={tag}", s)
        if n != places:
            sys.exit(f"{p}: names the converter {n} times, not {places}; stamp_wasm needs updating")
        with open(p, "w", encoding="utf-8", newline="") as o:
            o.write(s)
    print(f"  office: the converter's address is x2t.wasm.br?v={tag}", flush=True)


FAR = 1_200_000  # bytes


def far_fonts(dest, outdir):
    """Large fonts that the offline pack has not got (Korean, Japanese, Tibetan, handwritten Chinese, ...: 23 files, 125 of the
    362 MB) stay out of the package. office-fonts.bin beside the release holds them one after the other, and the launcher
    fetches the one that a document asks for, once (launcher/src/fonts.rs); fonts-far.json says where each of them lies."""
    d = os.path.join(dest, "fonts")
    near = {p for p, _, _ in json.load(open(os.path.join(dest, "offline-files.json"), encoding="utf-8"))["files"]}
    l = sorted((f for f in os.listdir(d) if os.path.getsize(os.path.join(d, f)) > FAR and "/fonts/" + f not in near), key=int)
    # shown in place of one that cannot be fetched now: it has Chinese, Japanese and Latin letters
    catalog = open(os.path.join(dest, "sdkjs", "common", "AllFonts.js"), encoding="utf-8-sig").read()
    names = json.loads(re.search(r'__fonts_files"\] = (\[.*?\]);', catalog, re.S).group(1))
    near_one = names[int(re.search(r'\["Noto Sans SC",(\d+)', catalog).group(1))]
    if "/fonts/" + near_one not in near:
        sys.exit("far_fonts: Noto Sans SC is not in the offline pack")
    packed = brotli_all([os.path.join(d, f) for f in l])
    os.makedirs(outdir, exist_ok=True)
    at, where = 0, {}
    with open(os.path.join(outdir, "office-fonts.bin"), "wb") as o:
        for f, q in zip(l, packed):
            o.write(q)
            where[f] = [at, len(q), hashlib.sha256(q).hexdigest()]
            at += len(q)
            os.remove(os.path.join(d, f))
    with open(os.path.join(dest, "fonts-far.json"), "w", encoding="utf-8") as o:
        json.dump({"near": near_one, "fonts": where}, o, separators=(",", ":"))
    print(f"  office: {len(l)} large fonts are fetched when a document asks for them, {at >> 20} MB", flush=True)


def not_kept(path):
    """A font that stands in for one that could not be fetched (sites.rs, no-store) is not for the worker to keep: it would stay."""
    s = open(path, encoding="utf-8").read()
    a = "networkResponse.status === 200 && networkResponse.type === 'basic') {"
    if s.count(a) < 1:
        sys.exit(f"{path}: keeps its files in another way; not_kept needs updating")
    s = s.replace(a, a.replace(") {", " && networkResponse.headers.get('cache-control') !== 'no-store') {"))
    with open(path, "w", encoding="utf-8", newline="\n") as o:
        o.write(s)


def only_packed(dest):
    """Each larger file of the editors is there once, packed with brotli, as it is sent: no second copy on the disk, and no
    minutes of work for the PC after each update. Pages stay as they are (the launcher reads them)."""
    l = []
    for base, _, fs in os.walk(dest):
        for f in fs:
            p = os.path.join(base, f)
            if os.path.getsize(p) >= 2048 and not f.endswith(".html") and re.search(r"\.(js|mjs|css|json|svg|wasm|txt|ttf|otf|ico|xml|bin|data)$|/fonts/\d+$", p.replace("\\", "/"), re.I) \
                    and os.path.dirname(p) != dest:
                l.append(p)
    l.sort()
    was = now = 0
    for p, q in zip(l, brotli_all(l)):
        n = os.path.getsize(p)
        if len(q) < n * 0.9:
            with open(p + ".br", "wb") as o:
                o.write(q)
            os.remove(p)
            was += n
            now += len(q)
    print(f"  office: kept packed only, {was >> 20} MB -> {now >> 20} MB", flush=True)


def part_office(out, v, args, record):
    dest = os.path.join(out, "apps", "office")
    copytree(args.office_dist, dest, skip=lambda r: r in ("_headers", "_redirects", "sitemap.xml", "robots.txt"))
    icons(os.path.join(dest, "hs"), "office")
    # the light Office of 0.14.0 is gone: what still leads there goes on to the editors, with what was not saved yet
    copytree(os.path.join(REPO, "web", "office", "ringan"), os.path.join(dest, "ringan"))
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
    # The editors register a worker of their own, an empty one, in place of the one that keeps Office working offline:
    # after one document, the app could not be opened with the server off. They no longer do; and pages of an older
    # version, still kept on a device, get the real one under that name.
    own = re.compile(r"\s*<script>\s*\+function registerServiceWorker\(\).*?</script>", re.S)
    left = 0
    for base, _, files in os.walk(os.path.join(dest, "web-apps")):
        for f in files:
            if f.endswith(".html"):
                p = os.path.join(base, f)
                s = open(p, encoding="utf-8").read()
                s2, n = own.subn("", s)
                if "serviceWorker.register(" in s2:
                    sys.exit(f"{p}: still registers a service worker; part_office needs updating")
                if n:
                    with open(p, "w", encoding="utf-8", newline="") as o:
                        o.write(s2)
                    left += n
    print(f"  office: {left} editor pages registered an empty service worker, taken out", flush=True)
    with open(os.path.join(dest, "document_editor_service_worker.js"), "w", encoding="utf-8") as o:
        o.write('// HomeSuite: what older pages of the editors ask for; the same worker as the rest of Office\nimportScripts("/sw.js");\n')
    finish_worker(os.path.join(dest, "sw.js"))
    not_kept(os.path.join(dest, "sw.js"))
    blank_documents(dest)
    stamp_wasm(dest)
    write_office_pack(dest)
    far_fonts(dest, os.path.join(os.path.dirname(os.path.abspath(out)), "components"))
    mpath = os.path.join(dest, "manifest.json")
    m = json.load(open(mpath, encoding="utf-8"))
    m.update(name="VH Office", short_name="VH Office", id="/", start_url="/home", scope="/",
             theme_color="#2b6cd8", icons=[
                 {"src": "/hs/office-192.png", "sizes": "192x192", "type": "image/png"},
                 {"src": "/hs/office-512.png", "sizes": "512x512", "type": "image/png"},
                 {"src": "/hs/office-maskable-512.png", "sizes": "512x512", "type": "image/png", "purpose": "maskable"}],
             # installed on a PC, the app can be picked as the default for these files ("Open with")
             file_handlers=[{"action": "/editor?open=launch", "accept": OFFICE_TYPES}],
             launch_handler={"client_mode": "focus-existing"})
    json.dump(m, open(mpath, "w", encoding="utf-8"), ensure_ascii=False, indent=2)
    only_packed(dest)
    record["newoffice"] = v["NEWOFFICE"]


def need(module):
    """a Python package that only the build uses: this machine's, or fetched for it"""
    import importlib
    try:
        return importlib.import_module(module)
    except ImportError:
        there = tempfile.mkdtemp()
        subprocess.check_call([sys.executable, "-m", "pip", "install", "--quiet", "--disable-pip-version-check",
                               "--target", there, "brotli==1.2.0", "fonttools==4.67.0"])
        sys.path.insert(0, there)
        importlib.invalidate_caches()
        return importlib.import_module(module)


LATIN = "U+0020-024F,U+02B0-036F,U+1E00-1EFF,U+2000-209F,U+20A0-20CF,U+2100-214F,U+2190-21FF,U+2212-2265,U+25A0-25FF,U+FB00-FB06,U+FFFD"


def lighter_font(data, latin=False, **axes):
    """a .woff2 without the scripts that nobody here reads, and with `axes` held at one value"""
    need("brotli")
    need("fontTools")
    from fontTools import subset
    from fontTools.ttLib import TTFont
    from fontTools.varLib import instancer
    # (without the date of the build in it: the same font, the same bytes)
    f = TTFont(io.BytesIO(data), recalcTimestamp=False)
    if axes:
        f = instancer.instantiateVariableFont(f, axes)
    plain = io.BytesIO()
    f.flavor = None
    f.save(plain)
    f = TTFont(io.BytesIO(plain.getvalue()), recalcTimestamp=False)
    if latin:
        o = subset.Options()
        o.hinting = False
        o.notdef_outline = True
        s = subset.Subsetter(o)
        s.populate(unicodes=[c for r in LATIN.split(",") for lo, hi in [(r[2:].split("-") * 2)[:2]] for c in range(int(lo, 16), int(hi, 16) + 1)])
        s.subset(f)
    out = io.BytesIO()
    f.flavor = "woff2"
    f.save(out)
    return out.getvalue()


def brotli_all(paths):
    """each of these files packed, as small as it gets. What an earlier build packed already is taken from there."""
    brotli = need("brotli")
    from concurrent.futures import ThreadPoolExecutor
    kept = os.environ.get("HOMESUITE_BUILD_CACHE")

    def one(path):
        raw = open(path, "rb").read()
        f = kept and os.path.join(kept, hashlib.sha256(raw).hexdigest() + ".q11w24.br")
        if f and os.path.exists(f):
            q = open(f, "rb").read()
            try:
                if brotli.decompress(q) == raw:
                    return q
            except brotli.error:
                pass
        q = brotli.compress(raw, quality=11, lgwin=24)
        if f:
            os.makedirs(kept, exist_ok=True)
            with open(f, "wb") as o:
                o.write(q)
        return q
    with ThreadPoolExecutor(os.cpu_count() or 2) as pool:
        return list(pool.map(one, paths))


def split_program(path, size=8 << 20):
    """<path> becomes <path>.0.br, <path>.1.br, ...; gives [[bytes, bytes on the line], ...]"""
    brotli = need("brotli")
    from concurrent.futures import ThreadPoolExecutor
    data = open(path, "rb").read()
    parts = [data[i:i + size] for i in range(0, len(data), size)]
    kept = os.environ.get("HOMESUITE_BUILD_CACHE")  # a minute and a half, for the same bytes each time

    def pack(p):
        f = kept and os.path.join(kept, hashlib.sha256(p).hexdigest() + ".q11w23.br")
        if f and os.path.exists(f):
            q = open(f, "rb").read()
            if brotli.decompress(q) == p:
                return q
        q = brotli.compress(p, quality=11, lgwin=23)
        if f:
            os.makedirs(kept, exist_ok=True)
            with open(f, "wb") as o:
                o.write(q)
        return q
    with ThreadPoolExecutor(os.cpu_count() or 2) as pool:  # brotli lets go of Python's lock while it works
        packed = list(pool.map(pack, parts))
    for i, p in enumerate(packed):
        with open(f"{path}.{i}.br", "wb") as o:
            o.write(p)
    os.remove(path)
    print(f"  pdf: the program in {len(parts)} parts, {len(data) >> 20} MB, {sum(map(len, packed)) >> 20} MB on the line", flush=True)
    return [[len(p), len(q)] for p, q in zip(parts, packed)]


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
    # The program (116 MB) goes out in parts, packed as tightly as brotli can: 20 MB instead of 27, and a line that
    # breaks does not start anew. The page puts them together (hsProgram in register.html).
    program = re.search(r"module_or_path: '(\./(pdfcraft-web-[0-9a-f]+_bg\.wasm))'", html)
    html, preloads = re.subn(r'<link rel="preload" href="\./pdfcraft-web-[0-9a-f]+_bg\.wasm"[^>]*>', "", html)
    if not program or preloads != 1:
        sys.exit("PdfCraft's index.html loads its program in another way now; part_pdf needs updating")
    wasm = os.path.join(dest, program.group(2))
    sizes = split_program(wasm)
    html = html.replace(program.group(0), f"module_or_path: hsProgram('{program.group(1)}', {json.dumps(sizes, separators=(',', ':'))})")
    html = html.replace("</head>", open(os.path.join(pwa, "register.html"), encoding="utf-8").read() + "  </head>", 1)
    open(idx, "w", encoding="utf-8").write(html)
    # offline: the page and its scripts; the OCR models stay on demand (cached when used)
    files, contents = [], hashlib.sha256()
    for base, _, fs in os.walk(dest):
        for f in fs:
            rel = "/" + os.path.relpath(os.path.join(base, f), dest).replace("\\", "/")
            if rel.startswith(("/models/", "/licenses/")) or rel.endswith((".md", ".gz", ".br", "LICENSE-MIT", "LICENSE-APACHE", "NOTICE")) or rel == "/sw.js":
                continue
            files.append(rel)
    files.sort()
    for f in files:
        contents.update(f.encode() + b"\0" + hashlib.sha256(open(os.path.join(dest, f[1:]), "rb").read()).digest())
    files.append("/hs-receive")  # the launcher's: takes the files that the HomeSuite app hands over
    shutil.copyfile(os.path.join(pwa, "sw.js"), os.path.join(dest, "sw.js"))
    finish_worker(os.path.join(dest, "sw.js"), kept_first=True, VERSION=contents.hexdigest()[:12], PRECACHE=json.dumps(files, indent=1),
                  PROGRAM=json.dumps(["/" + program.group(2), len(sizes)]))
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
        finish_worker(sw)
    # a megabyte of letters in every script came before the page was drawn, and until then its text could not be seen
    theme = os.path.join(dest, "src", "public", "themes", "degoog-theme")
    css = open(os.path.join(theme, "style.css"), encoding="utf-8").read()
    was = now = 0
    for face in re.findall(r"@font-face \{[^}]*\}", css):
        rel = re.search(r'url\("(fonts/[^"]+\.woff2)"\)', face)
        if not rel:
            sys.exit("Cari's fonts are declared in another way now; part_search needs updating")
        p = os.path.join(theme, *rel.group(1).split("/"))
        data = open(p, "rb").read()
        light = lighter_font(data, latin=True, **({"opsz": 14} if "opsz" in rel.group(1) else {}))
        was, now = was + len(data), now + len(light)
        with open(p, "wb") as o:
            o.write(light)
        css = css.replace(face, face.replace("font-display: block;", "font-display: swap;").replace("}", f"  unicode-range: {LATIN};\n}}"))
    if not was:
        sys.exit("Cari has no fonts of its own any more; part_search needs updating")
    with open(os.path.join(theme, "style.css"), "w", encoding="utf-8", newline="\n") as o:
        o.write(css)
    print(f"  search: fonts {was >> 10} KB -> {now >> 10} KB", flush=True)
    man = os.path.join(dest, "src", "public", "favicon", "site.webmanifest")
    m = json.load(open(man, encoding="utf-8"))
    m.update(short_name="Cari", id="/")
    json.dump(m, open(man, "w", encoding="utf-8"), indent=2)
    record["degoog"] = v["DEGOOG"]
    # put into data\search by the launcher: HomeSuite's own plugin (!yt/!r/!m, links into TubeHaus and
    # Redlib), and the engines of Google and Startpage so Google's results show from the first search
    seed = os.path.join(dest, "homesuite-seed")
    copytree(os.path.join(REPO, "web", "search-plugin"), os.path.join(seed, "plugins", "homesuite"))
    repo, ref = v["DEGOOG_EXT"].split()
    ext = os.path.join(out, "..", "degoog-ext-src")
    if not os.path.isdir(ext):
        subprocess.check_call(["git", "-c", "advice.detachedHead=false", "clone", "--quiet", f"https://github.com/{repo}", ext])
        subprocess.check_call(["git", "-C", ext, "checkout", "--quiet", ref])
    # Startpage shows Google's results and answers where Google itself turns a program away (10 of 10 on 2026-12-31)
    for e in ("google", "google-images", "google-videos", "startpage", "startpage-images"):
        copytree(os.path.join(ext, "engines", e), os.path.join(seed, "engines", e), skip=lambda r: r.startswith("screenshots/"))
    record["degoog-extensions"] = f"{repo} {ref[:12]} (google, startpage)"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.join(REPO, "dist", "HomeSuite-Server"))
    ap.add_argument("--platform", choices=("windows", "linux"), default="windows" if os.name == "nt" else "linux")
    ap.add_argument("--office-dist")
    ap.add_argument("--ffmpeg-zip", help="the small FFmpeg for Windows of build/ffmpeg/build.sh")
    ap.add_argument("--cuda-zip", help="llama.cpp's CUDA part for Maxwell cards (the job \"cuda\"), published beside the release")
    ap.add_argument("--degoog-dir", help="degoog checkout after bun install --production and bun run build")
    ap.add_argument("--whatsapp-exe")
    ap.add_argument("--bridge-exe", action="append", help="another mautrix bridge (mautrix-instagram.exe); repeatable")
    ap.add_argument("--redlib-exe")
    ap.add_argument("--gomuks-exe", help="gomuks (the chat's web client, built by the workflow)")
    ap.add_argument("--yarr-exe", help="yarr built with build/tubehaus/patch_yarr.py (else the plain release)")
    ap.add_argument("--launcher-exe", help="the Rust launcher (cargo build --release in launcher/)")
    ap.add_argument("--ytdlp-spec", default="yt-dlp[default]", help="pip requirement for yt-dlp")
    ap.add_argument("--vcredist", action="append", help="msvcp140.dll and the like, for llama.cpp on Windows; repeatable")
    ap.add_argument("--no-pdf", action="store_true")
    ap.add_argument("--no-tubehaus", action="store_true")
    ap.add_argument("--no-manga", action="store_true", help="leave Suwayomi out (about 100 MB)")
    ap.add_argument("--with-whisper", action="store_true", help="whisper.cpp for TubeHaus' live captions")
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
    if args.office_dist:
        print("office", flush=True)
        part_office(out, v, args, record)
    if not args.no_pdf:
        print("pdf", flush=True)
        part_pdf(out, v, record)
    if args.degoog_dir:
        print("search", flush=True)
        part_search(out, v, args, record)
    print("player", flush=True)
    part_player(out)
    print("game", flush=True)
    part_game(out, v, record)
    print("asisten", flush=True)
    part_asisten(out, v, args, record)
    print("ffmpeg", flush=True)
    part_ffmpeg(out, record, args)
    if not args.no_tubehaus:
        print("tubehaus", flush=True)
        part_tubehaus(out, v, record)
        print("python + yt-dlp", flush=True)
        part_python(out, v, args, record)
    print("tools", flush=True)
    part_tools(out, v, args, record)

    shutil.copyfile(os.path.join(REPO, "homesuite.env.example"), os.path.join(out, "homesuite.env.example"))
    shutil.copyfile(os.path.join(REPO, "docs", "BACA-SAYA.txt"), os.path.join(out, "BACA-SAYA.txt"))
    scripts = os.path.join(REPO, "scripts") if args.platform == "windows" else os.path.join(REPO, "scripts", "linux")
    for f in os.listdir(scripts):
        if os.path.isfile(os.path.join(scripts, f)):
            shutil.copy(os.path.join(scripts, f), os.path.join(out, f))
    copytree(os.path.join(REPO, "docs", "licenses"), os.path.join(out, "LICENSES"))
    with open(os.path.join(out, "VERSIONS.txt"), "w", encoding="utf-8") as f:
        # the weekly rebuild names itself (0.8.2-weekly.20261228) so the updater says which one you have
        release = os.environ.get("HOMESUITE_VERSION") or open(os.path.join(REPO, "RELEASE_VERSION")).read().strip()
        f.write(f"HomeSuite Server {release}\n")
        for k, val in record.items():
            f.write(f"{k}: {val}\n")
    print("done:", out)


if __name__ == "__main__":
    main()
