#!/usr/bin/env python3
"""HomeSuite Server for Windows: chat (WhatsApp over Matrix, WhatsApp-style web app), office,
PDF and a meta search engine, as one portable folder. No Docker, no installs.

The folder this runs from (next to HomeSuite-Server.exe) holds:
    bin/        caddy.exe (web server + local HTTPS), bun.exe (runs the search engine),
                tuwunel.exe (Matrix homeserver), mautrix-whatsapp.exe (WhatsApp bridge)
    apps/       portal/ (start page), chat/ (Cinny, WhatsApp style), office/ (newoffice),
                pdf/ (PdfCraft web), search/ (degoog)
    homesuite.env   your settings (made from homesuite.env.example on first start)
    data/       everything HomeSuite keeps (chats, certificates, search settings, logs)

Every app is served over HTTPS by Caddy with its own local certificate authority, because phones
only install web apps and keep them offline (service workers) on https pages.

Python standard library only, so it builds into one .exe with PyInstaller.
"""
import argparse, os, re, secrets, shutil, socket, subprocess, sys, threading, time, urllib.error, urllib.request, webbrowser

IS_WIN = os.name == "nt"
EXE = ".exe" if IS_WIN else ""
APP = "HomeSuite"

_print_lock = threading.Lock()
_log_file = None


def say(tag, msg):
    line = f"[{tag}] {msg}"
    with _print_lock:
        try:
            print(line, flush=True)
        except UnicodeEncodeError:
            print(line.encode("ascii", "replace").decode(), flush=True)
        if _log_file:
            try:
                _log_file.write(time.strftime("%Y-%m-%d %H:%M:%S ") + line + "\n")
                _log_file.flush()
            except OSError:
                pass


def base_dir(arg):
    if arg:
        return os.path.abspath(arg)
    if getattr(sys, "frozen", False):
        return os.path.dirname(os.path.abspath(sys.executable))
    return os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def read_env_file(path):
    out = {}
    if not os.path.exists(path):
        return out
    with open(path, encoding="utf-8-sig") as f:
        for raw in f:
            line = raw.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            k, v = line.split("=", 1)
            k, v = k.strip(), v.strip()
            if k.lower().startswith("set "):
                k = k[4:].strip()
            if len(v) >= 2 and v[0] == v[-1] and v[0] in "\"'":
                v = v[1:-1]
            elif " #" in v:
                v = v.split(" #", 1)[0].rstrip()
            out[k] = v
    return out


def find_tool(root, name):
    p = os.path.join(root, "bin", name + EXE)
    return p if os.path.exists(p) else shutil.which(name)


def port_busy(port, host="127.0.0.1"):
    import socket
    with socket.socket() as s:
        s.settimeout(0.5)
        return s.connect_ex((host, port)) == 0


class JobObject:
    """Windows: children die with the launcher, even when it is killed from Task Manager."""

    def __init__(self):
        self.h = None
        if not IS_WIN:
            return
        try:
            import ctypes
            from ctypes import wintypes
            k32 = ctypes.WinDLL("kernel32", use_last_error=True)

            class IO_COUNTERS(ctypes.Structure):
                _fields_ = [(n, ctypes.c_ulonglong) for n in (
                    "ReadOperationCount", "WriteOperationCount", "OtherOperationCount",
                    "ReadTransferCount", "WriteTransferCount", "OtherTransferCount")]

            class BASIC(ctypes.Structure):
                _fields_ = [("PerProcessUserTimeLimit", ctypes.c_int64), ("PerJobUserTimeLimit", ctypes.c_int64),
                            ("LimitFlags", wintypes.DWORD), ("MinimumWorkingSetSize", ctypes.c_size_t),
                            ("MaximumWorkingSetSize", ctypes.c_size_t), ("ActiveProcessLimit", wintypes.DWORD),
                            ("Affinity", ctypes.c_size_t), ("PriorityClass", wintypes.DWORD),
                            ("SchedulingClass", wintypes.DWORD)]

            class EXTENDED(ctypes.Structure):
                _fields_ = [("BasicLimitInformation", BASIC), ("IoInfo", IO_COUNTERS),
                            ("ProcessMemoryLimit", ctypes.c_size_t), ("JobMemoryLimit", ctypes.c_size_t),
                            ("PeakProcessMemoryUsed", ctypes.c_size_t), ("PeakJobMemoryUsed", ctypes.c_size_t)]

            k32.CreateJobObjectW.restype = wintypes.HANDLE
            k32.OpenProcess.restype = wintypes.HANDLE
            h = k32.CreateJobObjectW(None, None)
            info = EXTENDED()
            info.BasicLimitInformation.LimitFlags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            if not k32.SetInformationJobObject(h, 9, ctypes.byref(info), ctypes.sizeof(info)):
                raise OSError(ctypes.get_last_error())
            self.k32, self.h = k32, h
        except Exception as e:  # never fatal: without it children are still stopped on a normal exit
            say("launcher", f"job object unavailable ({e}); children stop only on a normal exit")

    def add(self, proc):
        if not self.h:
            return
        try:
            hp = self.k32.OpenProcess(0x0001 | 0x0100, False, proc.pid)  # PROCESS_TERMINATE | SET_QUOTA
            if hp:
                self.k32.AssignProcessToJobObject(self.h, hp)
                self.k32.CloseHandle(hp)
        except Exception:
            pass


class Child:
    def __init__(self, name, cmd, env, cwd, job, health=None, grace=240):
        self.name, self.cmd, self.env, self.cwd, self.job = name, cmd, env, cwd, job
        self.proc = None
        self.stopping = False
        self.restarts = 0
        self.health, self.grace = health, grace  # with a health URL, a hung process is restarted too
        self.started = 0.0

    def start(self):
        flags = subprocess.CREATE_NO_WINDOW if IS_WIN else 0
        self.proc = subprocess.Popen(self.cmd, env=self.env, cwd=self.cwd, stdout=subprocess.PIPE,
                                     stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, creationflags=flags)
        self.job.add(self.proc)
        self.started = time.time()
        threading.Thread(target=self._pump, args=(self.proc,), daemon=True).start()
        if self.health and not getattr(self, "_dog", None):
            self._dog = threading.Thread(target=self._watchdog, daemon=True)
            self._dog.start()

    def _watchdog(self):
        """kills the process when it stops answering (3 checks a minute apart); watch() restarts it"""
        misses = 0
        while not self.stopping:
            time.sleep(60)
            p = self.proc
            if self.stopping or not p or p.poll() is not None or time.time() - self.started < self.grace:
                misses = 0
                continue
            try:
                urllib.request.urlopen(self.health, timeout=20).close()
                misses = 0
            except urllib.error.HTTPError:
                misses = 0  # it answered (401 with a sign-in, ...)
            except Exception:
                misses += 1
                if misses >= 3:
                    say("launcher", f"{self.name} stopped answering; restarting it")
                    misses = 0
                    try:
                        p.kill()
                    except OSError:
                        pass

    def _pump(self, proc):
        for raw in iter(proc.stdout.readline, b""):
            say(self.name, raw.decode("utf-8", "replace").rstrip())

    def watch(self):
        """keeps the process running: restarts it (with a growing pause) when it exits"""
        while not self.stopping:
            code = self.proc.wait()
            if self.stopping:
                return
            if time.time() - self.started > 600:
                self.restarts = 0  # it ran fine for a while: restart quickly again
            self.restarts += 1
            pause = min(60, 2 ** min(self.restarts, 6))
            say("launcher", f"{self.name} exited (code {code}); restarting in {pause}s")
            time.sleep(pause)
            if not self.stopping:
                self.start()

    def stop(self):
        self.stopping = True
        p = self.proc
        if p and p.poll() is None:
            p.terminate()
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                p.kill()



def wait_healthy(url, seconds, any_answer=False):
    """True once url answers 200 (any HTTP answer, even 401/404, with any_answer)"""
    end = time.time() + seconds
    while time.time() < end:
        try:
            with urllib.request.urlopen(url, timeout=3) as r:
                if r.status == 200 or any_answer:
                    return True
        except urllib.error.HTTPError:
            if any_answer:
                return True
        except Exception:
            pass
        time.sleep(1)
    return False




def on(cfg, key, default="1"):
    return str(cfg.get(key, default)).strip().lower() not in ("0", "off", "false", "no", "")


def _toml_str(v):
    return '"' + str(v).replace("\\", "\\\\").replace('"', '\\"') + '"'


def _yaml_str(v):
    return '"' + str(v).replace("\\", "\\\\").replace('"', '\\"') + '"'


def fwd(p):
    return p.replace("\\", "/")


def local_addresses():
    """this PC's name and its IPv4 addresses (LAN, Tailscale, ...), for the https certificate"""
    names = {"localhost", "127.0.0.1"}
    host = socket.gethostname()
    if host:
        names.add(host.lower())
    try:
        for info in socket.getaddrinfo(host, None, socket.AF_INET):
            names.add(info[4][0])
    except OSError:
        pass
    # the address used for the default route (works even when the name lookup above does not)
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.connect(("10.255.255.255", 1))
            names.add(s.getsockname()[0])
    except OSError:
        pass
    if IS_WIN:
        try:
            out = subprocess.run(["ipconfig"], capture_output=True, text=True, timeout=10,
                                 creationflags=subprocess.CREATE_NO_WINDOW).stdout
            for ip in re.findall(r"IPv4[^:]*:\s*([0-9.]+)", out):
                names.add(ip)
        except Exception:
            pass
    return sorted(n for n in names if n and not n.startswith("169.254."))


# ----------------------------------------------------------------------------- chat
def chat(root, cfg, data, job):
    """WhatsApp over Matrix: Tuwunel + mautrix-whatsapp. Returns (children, caddy_vars)."""
    hs_exe = os.path.join(root, "bin", "tuwunel" + EXE)
    wa_exe = os.path.join(root, "bin", "mautrix-whatsapp" + EXE)
    if not on(cfg, "CHAT_ENABLE") or not os.path.exists(hs_exe) or not os.path.isdir(os.path.join(root, "apps", "chat")):
        return [], None
    hport = int(cfg.get("CHAT_HS_PORT") or "9411")
    bport = int(cfg.get("CHAT_BRIDGE_PORT") or "9412")
    for p, what in ((hport, "CHAT_HS_PORT"), (bport, "CHAT_BRIDGE_PORT")):
        if port_busy(p):
            say("launcher", f"port {p} is already in use: chat skipped; set {what} in homesuite.env")
            return [], None

    cdir = os.path.join(data, "chat")
    hsdir = os.path.join(cdir, "homeserver")
    asdir = os.path.join(cdir, "appservices")
    wadir = os.path.join(cdir, "whatsapp")
    for d in (hsdir, asdir, wadir):
        os.makedirs(d, exist_ok=True)

    name_file = os.path.join(cdir, "server_name.txt")
    if os.path.exists(name_file):
        server_name = open(name_file, encoding="utf-8").read().strip()
        if cfg.get("CHAT_SERVER_NAME") and cfg["CHAT_SERVER_NAME"] != server_name:
            say("launcher", f"CHAT_SERVER_NAME is ignored: this chat server is already {server_name}")
    else:
        server_name = (cfg.get("CHAT_SERVER_NAME") or "home.lan").strip().lower()
        if not re.fullmatch(r"[a-z0-9.-]+(:\d+)?", server_name):
            say("launcher", f"CHAT_SERVER_NAME {server_name!r} is not a valid name: chat skipped")
            return [], None
        with open(name_file, "w", encoding="utf-8") as f:
            f.write(server_name + "\n")
    token_file = os.path.join(cdir, "registration-token.txt")
    if not os.path.exists(token_file):
        with open(token_file, "w", encoding="utf-8") as f:
            f.write(secrets.token_urlsafe(18) + "\n")
    token = cfg.get("CHAT_REGISTRATION_TOKEN") or open(token_file, encoding="utf-8").read().strip()
    registration = on(cfg, "CHAT_REGISTRATION")

    # ---- the bridge: its config is made once (the bridge fills in every default), then it is yours
    have_bridge = os.path.exists(wa_exe)
    wa_cfg = os.path.join(wadir, "config.yaml")
    wa_reg = os.path.join(asdir, "whatsapp.yaml")
    benv = dict(os.environ)
    benv["PATH"] = os.pathsep.join([os.path.join(root, "bin"), os.environ.get("PATH", "")])
    if have_bridge and not os.path.exists(wa_cfg):
        backfill = int(cfg.get("CHAT_BACKFILL") or "50")
        with open(wa_cfg, "w", encoding="utf-8") as f:
            f.write(f"""homeserver:
    address: http://127.0.0.1:{hport}
    domain: {_yaml_str(server_name)}
appservice:
    address: http://127.0.0.1:{bport}
    hostname: 127.0.0.1
    port: {bport}
database:
    type: sqlite3-fk-wal
    uri: file:whatsapp.db?_txlock=immediate
bridge:
    permissions:
        {_yaml_str(server_name)}: admin
# rooms stay unencrypted on your own server: the web app only shows them, and search works
encryption:
    allow: false
backfill:
    enabled: {"true" if backfill > 0 else "false"}
    max_initial_messages: {max(backfill, 0)}
    max_catchup_messages: 500
logging:
    min_level: info
    writers:
        - type: stdout
          format: pretty
""")
    if have_bridge and not os.path.exists(wa_reg):
        code = subprocess.call([wa_exe, "-g", "-c", wa_cfg, "-r", wa_reg], cwd=wadir, env=benv,
                               stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT,
                               creationflags=subprocess.CREATE_NO_WINDOW if IS_WIN else 0)
        if code != 0 or not os.path.exists(wa_reg):
            say("launcher", f"mautrix-whatsapp could not make its registration (code {code}): WhatsApp skipped")
            have_bridge = False

    # ---- double puppeting: WhatsApp chats join your account by themselves, and messages you send
    # from the phone show as yours
    dp_reg = os.path.join(asdir, "doublepuppet.yaml")
    if have_bridge:
        try:
            if not os.path.exists(dp_reg):
                with open(dp_reg, "w", encoding="utf-8") as f:
                    f.write(f"""id: doublepuppet
url:
as_token: {secrets.token_urlsafe(32)}
hs_token: {secrets.token_urlsafe(32)}
sender_localpart: {secrets.token_hex(12)}
rate_limited: false
namespaces:
    users:
        - regex: '@.*:{re.escape(server_name)}'
          exclusive: false
""")
            dp_token = re.search(r"^as_token:\s*(\S+)", open(dp_reg, encoding="utf-8").read(), re.M).group(1)
            want = f"as_token:{dp_token}"
            lines = open(wa_cfg, encoding="utf-8").read().split("\n")
            if not any(want in l for l in lines):
                start = next(i for i, l in enumerate(lines) if l.rstrip() == "double_puppet:")
                sec = next(i for i in range(start + 1, len(lines)) if lines[i].rstrip() == "    secrets:")
                end = sec + 1
                while end < len(lines) and (lines[end].startswith("        ") or not lines[end].strip()):
                    end += 1
                lines[sec + 1:end] = [f"        {_yaml_str(server_name)}: {_yaml_str(want)}", ""]
                with open(wa_cfg, "w", encoding="utf-8") as f:
                    f.write("\n".join(lines))
        except (StopIteration, AttributeError, OSError) as e:
            say("launcher", f"double puppeting not set up ({e}); accept the WhatsApp chats as invites instead")

    # ---- the homeserver: written fresh each start; add your own settings in data\chat\tuwunel-extra.toml
    hs_cfg = os.path.join(cdir, "tuwunel.toml")
    cache_mb = int(cfg.get("CHAT_CACHE_MB") or "64")
    with open(hs_cfg, "w", encoding="utf-8") as f:
        f.write(f"""# made by {APP}-Server.exe at every start; put changes in tuwunel-extra.toml next to it
[global]
server_name = {_toml_str(server_name)}
database_path = {_toml_str(hsdir)}
appservice_dir = {_toml_str(asdir)}

[global.http.listen]
address = ["127.0.0.1"]
port = {hport}

[global.federation]
enable = false

[global.registration]
enable = {"true" if registration else "false"}
token = {_toml_str(token)}
displayname_suffix = ""

[global.encryption]
allow = false

[global.presence]
allow_local = false
allow_incoming = false
allow_outgoing = false

[global.media.url_preview]
domain_explicit_allowlist = []

[global.cache]
capacity_modifier = 0.25

[global.rocksdb]
cache_capacity_mb = {cache_mb}
write_buffer_capacity_mb = 16
direct_io = false

[global.logging]
filter = "info"
colors = false
""")
    hs_cmd = [hs_exe, "-c", hs_cfg]
    extra_cfg = os.path.join(cdir, "tuwunel-extra.toml")
    if os.path.exists(extra_cfg):
        hs_cmd += ["-c", extra_cfg]
    henv = dict(os.environ)
    henv["RUST_LOG_STYLE"] = "never"
    kids = [Child("matrix", hs_cmd, henv, cdir, job, health=f"http://127.0.0.1:{hport}/_matrix/client/versions")]
    if have_bridge:
        kids.append(Child("whatsapp", [wa_exe, "-c", wa_cfg, "-r", wa_reg, "--no-update"], benv, wadir, job))
    say("launcher", f"chat: sign up as @<name>:{server_name}; "
                    + (f"sign-up token: {token}" if registration else "sign-up is off (CHAT_REGISTRATION=0)"))
    if have_bridge:
        say("launcher", f"chat: then message @whatsappbot:{server_name} with \"login qr\" and scan it in "
                        "WhatsApp > Linked devices")
    return kids, {"CHAT_HS": f"127.0.0.1:{hport}"}


# ----------------------------------------------------------------------------- search
def search(root, cfg, data, job):
    """degoog (a search engine aggregator) run by bun.exe; Caddy puts https in front of it."""
    bun = os.path.join(root, "bin", "bun" + EXE)
    app = os.path.join(root, "apps", "search")
    if not on(cfg, "SEARCH_ENABLE") or not os.path.exists(bun) or not os.path.isdir(app):
        return [], None
    port = int(cfg.get("SEARCH_INTERNAL_PORT") or "9414")
    if port_busy(port):
        say("launcher", f"port {port} is already in use: search skipped; set SEARCH_INTERNAL_PORT")
        return [], None
    sdir = os.path.join(data, "search")
    os.makedirs(sdir, exist_ok=True)
    pw = cfg.get("SEARCH_SETTINGS_PASSWORD", "").strip()
    pw_file = os.path.join(sdir, "settings-password.txt")
    if not pw:
        if not os.path.exists(pw_file):
            with open(pw_file, "w", encoding="utf-8") as f:
                f.write(secrets.token_urlsafe(12) + "\n")
        pw = open(pw_file, encoding="utf-8").read().strip()
    env = dict(os.environ)
    env.update(DEGOOG_PORT=str(port), DEGOOG_BIND_ADDRESS="127.0.0.1", DEGOOG_DATA_DIR=sdir,
               DEGOOG_SETTINGS_PASSWORDS=pw, DEGOOG_DEFAULT_SEARCH_LANGUAGE=cfg.get("SEARCH_LANGUAGE") or "id",
               NODE_ENV="production", NO_COLOR="1", BUN_RUNTIME_TRANSPILER_CACHE_PATH=os.path.join(sdir, "cache"))
    for k, v in cfg.items():
        if k.startswith("DEGOOG_"):
            env[k] = v
    say("launcher", f"search: settings page /settings, password: {pw}")
    return [Child("search", [bun, "run", "src/server/index.ts"], env, app, job,
                  health=f"http://127.0.0.1:{port}/readyz")], {"SEARCH_BACKEND": f"127.0.0.1:{port}"}


# ----------------------------------------------------------------------------- caddy
SITE_COMMON = """	encode zstd gzip
	header {
		-Server
		X-Content-Type-Options nosniff
		Referrer-Policy same-origin
	}
"""


def caddyfile(root, data, cfg, hosts, ports, chat_vars, search_vars):
    apps = os.path.join(root, "apps")
    lan = on(cfg, "HOMESUITE_LAN")
    bind = "" if lan else "\n\tdefault_bind 127.0.0.1"

    def sites(port):
        return ", ".join(f"https://{h}:{port}" for h in hosts)

    default_sni = next((h for h in hosts if re.fullmatch(r"\d+\.\d+\.\d+\.\d+", h) and h != "127.0.0.1"), "localhost")
    out = [f"""# made by {APP}-Server.exe at every start (changes here are lost; use homesuite.env)
{{
	admin off
	persist_config off
	skip_install_trust
	local_certs
	auto_https disable_redirects
	default_sni {default_sni}
	storage file_system "{fwd(os.path.join(data, 'caddy'))}"
	pki {{
		ca local {{
			name "{APP} Local CA"
			root_cn "{APP} Local Root"
		}}
	}}
{bind}
	log {{
		output stderr
		level WARN
	}}
}}

# ---- start page (plain http so a phone can fetch the certificate before trusting it)
http://:{ports['portal']} {{
	encode zstd gzip
	handle /homesuite-ca.crt {{
		root * "{fwd(os.path.join(data, 'caddy', 'pki', 'authorities', 'local'))}"
		rewrite * /root.crt
		header Content-Type application/x-x509-ca-cert
		header Content-Disposition "attachment; filename=homesuite-ca.crt"
		file_server
	}}
	handle /ports.json {{
		header Content-Type application/json
		header Cache-Control no-store
		respond `\\{{"chat":{ports['chat'] if chat_vars else 0},"office":{ports['office'] if ports.get('office_on') else 0},"pdf":{ports['pdf'] if ports.get('pdf_on') else 0},"search":{ports['search'] if search_vars else 0}\\}}`
	}}
	handle {{
		root * "{fwd(os.path.join(apps, 'portal'))}"
		file_server
	}}
}}
"""]

    if chat_vars:
        out.append(f"""# ---- chat: the web app (Cinny, WhatsApp style) and the Matrix homeserver on one port
{sites(ports['chat'])} {{
{SITE_COMMON}
	@matrix path /_matrix/* /_tuwunel/*
	handle @matrix {{
		request_body {{
			max_size 200MB
		}}
		reverse_proxy {chat_vars['CHAT_HS']} {{
			flush_interval -1
		}}
	}}
	handle /.well-known/matrix/client {{
		header Content-Type application/json
		header Access-Control-Allow-Origin *
		respond `\\{{"m.homeserver":\\{{"base_url":"https://{{http.request.hostport}}"\\}}\\}}`
	}}
	handle /config.json {{
		header Content-Type application/json
		header Cache-Control no-store
		respond `\\{{"defaultHomeserver":0,"homeserverList":["https://{{http.request.hostport}}"],"allowCustomHomeservers":false,"featuredCommunities":\\{{"openAsDefault":false,"spaces":[],"rooms":[],"servers":[]\\}},"hashRouter":\\{{"enabled":false,"basename":"/"\\}}\\}}`
	}}
	handle {{
		root * "{fwd(os.path.join(apps, 'chat'))}"
		@sw path /sw.js /index.html /manifest.json
		header @sw Cache-Control no-cache
		@static path /assets/*
		header @static Cache-Control "public, max-age=31536000, immutable"
		try_files {{path}} /index.html
		file_server {{
			precompressed gzip
		}}
	}}
}}
""")

    if ports.get("office_on"):
        out.append(f"""# ---- office (newoffice: OnlyOffice in the browser, files never leave the device)
{sites(ports['office'])} {{
{SITE_COMMON}
	root * "{fwd(os.path.join(apps, 'office'))}"
	header Cache-Control no-cache
	@hashed path /assets/* /fonts/*
	header @hashed Cache-Control "public, max-age=31536000, immutable"
	@fonts path /fonts/*
	header @fonts Content-Type font/ttf
	# the spell checker bypasses the service worker, so the browser's own cache keeps it for offline use
	@spell path /sdkjs/common/spell/*
	header @spell Cache-Control "public, max-age=2592000"
	@x2t path /sdkjs/common/wasm/x2t/x2t.wasm.br
	header @x2t {{
		Content-Encoding br
		Content-Type application/wasm
		Cache-Control "public, max-age=31536000, immutable"
	}}
	try_files {{path}} {{path}}.html {{path}}/index.html
	file_server {{
		precompressed gzip
	}}
	handle_errors 404 {{
		rewrite * /404.html
		file_server
	}}
}}
""")

    if ports.get("pdf_on"):
        out.append(f"""# ---- PDF (PdfCraft, Rust + WebAssembly in the browser)
{sites(ports['pdf'])} {{
{SITE_COMMON}
	root * "{fwd(os.path.join(apps, 'pdf'))}"
	header Cross-Origin-Opener-Policy same-origin
	header Cache-Control no-cache
	@wasm path *.wasm
	header @wasm Content-Type application/wasm
	@hashed path_regexp hashed -[0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f]+(_bg)?\\.(js|wasm)$
	header @hashed Cache-Control "public, max-age=31536000, immutable"
	file_server {{
		precompressed gzip
	}}
}}
""")

    if search_vars:
        out.append(f"""# ---- search (degoog)
{sites(ports['search'])} {{
{SITE_COMMON}
	reverse_proxy {search_vars['SEARCH_BACKEND']} {{
		header_up X-Forwarded-Proto https
	}}
}}
""")
    return "\n".join(out)


# ----------------------------------------------------------------------------- precompression
_COMPRESSIBLE = re.compile(r"\.(js|mjs|css|json|html|svg|wasm|txt|ttf|otf|ico|xml|webmanifest)$|[/\\]fonts[/\\]\d+$", re.I)


def precompress_apps(root):
    """once per app version, in the background at low priority: writes file.gz next to each larger
    file, which Caddy then sends as is (precompressed gzip). The editors are 100+ MB, so this saves
    the PC from compressing them again for every phone, and the zip download stays smaller."""
    import gzip
    try:
        if IS_WIN:
            import ctypes
            ctypes.windll.kernel32.SetThreadPriority(ctypes.windll.kernel32.GetCurrentThread(), -15)  # idle
    except Exception:
        pass
    apps = os.path.join(root, "apps")
    stamp_src = os.path.join(root, "VERSIONS.txt")
    stamp = open(stamp_src, encoding="utf-8").read() if os.path.exists(stamp_src) else ""
    for app in ("chat", "pdf", "office"):
        d = os.path.join(apps, app)
        marker = os.path.join(d, ".precompressed")
        if not os.path.isdir(d) or (os.path.exists(marker) and open(marker, encoding="utf-8").read() == stamp):
            continue
        saved = 0
        try:
            for base, _, files in os.walk(d):
                for f in files:
                    p = os.path.join(base, f)
                    if f.endswith((".gz", ".br")) or not _COMPRESSIBLE.search(p) or os.path.getsize(p) < 8192:
                        continue
                    if os.path.exists(p + ".gz") and os.path.getmtime(p + ".gz") >= os.path.getmtime(p):
                        continue
                    raw = open(p, "rb").read()
                    gz = gzip.compress(raw, compresslevel=6, mtime=0)
                    if len(gz) < len(raw) * 0.9:
                        with open(p + ".gz.tmp", "wb") as o:
                            o.write(gz)
                        os.replace(p + ".gz.tmp", p + ".gz")
                        saved += len(raw) - len(gz)
            with open(marker, "w", encoding="utf-8") as m:
                m.write(stamp)
            say("launcher", f"{app}: prepared compressed copies ({saved // 1048576} MB less to send)")
        except OSError as e:
            say("launcher", f"{app}: compressed copies not made ({e}); pages are compressed on the fly")


# ----------------------------------------------------------------------------- main
def main():
    global _log_file
    ap = argparse.ArgumentParser(description=f"{APP} Server for Windows")
    ap.add_argument("--root", help="the HomeSuite-Server folder (default: next to this program)")
    ap.add_argument("--no-browser", action="store_true", help="don't open the browser once it is up")
    ap.add_argument("--exit-after-healthy", action="store_true", help="stop once everything is up (build check)")
    args = ap.parse_args()

    root = base_dir(args.root)
    os.chdir(root)
    env_path = os.path.join(root, "homesuite.env")
    example = os.path.join(root, "homesuite.env.example")
    if not os.path.exists(env_path) and os.path.exists(example):
        shutil.copyfile(example, env_path)
    cfg = read_env_file(env_path)
    for k, v in os.environ.items():  # the real environment wins
        if k in cfg or k.startswith(("CHAT_", "OFFICE_", "PDF_", "SEARCH_", "PORTAL_", "HOMESUITE_", "DEGOOG_")):
            cfg[k] = v

    data = os.path.abspath(cfg.get("HOMESUITE_DATA") or os.path.join(root, "data"))
    os.makedirs(os.path.join(data, "logs"), exist_ok=True)
    _log_file = open(os.path.join(data, "logs", "homesuite.log"), "a", encoding="utf-8")
    say("launcher", f"{APP} Server for Windows, folder {root}")

    caddy = find_tool(root, "caddy")
    if not caddy:
        say("launcher", "bin\\caddy.exe is missing: unpack the whole zip again")
        return 2

    ports = {
        "portal": int(cfg.get("PORTAL_PORT") or "9400"),
        "chat": int(cfg.get("CHAT_PORT") or "9401"),
        "office": int(cfg.get("OFFICE_PORT") or "9402"),
        "pdf": int(cfg.get("PDF_PORT") or "9403"),
        "search": int(cfg.get("SEARCH_PORT") or "9404"),
    }
    for name, p in ports.items():
        if port_busy(p):
            say("launcher", f"port {p} ({name}) is already in use: is {APP} already running? "
                            f"(or change {name.upper()}_PORT in homesuite.env)")
            return 1
    ports["office_on"] = on(cfg, "OFFICE_ENABLE") and os.path.isdir(os.path.join(root, "apps", "office"))
    ports["pdf_on"] = on(cfg, "PDF_ENABLE") and os.path.isdir(os.path.join(root, "apps", "pdf"))

    hosts = local_addresses()
    for h in (cfg.get("HOMESUITE_HOSTS") or "").replace(",", " ").split():
        if h and h.lower() not in hosts:
            hosts.append(h.lower())
    if not on(cfg, "HOMESUITE_LAN"):
        hosts = ["localhost", "127.0.0.1"]

    job = JobObject()
    chat_kids, chat_vars = chat(root, cfg, data, job)
    search_kids, search_vars = search(root, cfg, data, job)

    cpath = os.path.join(data, "Caddyfile")
    with open(cpath, "w", encoding="utf-8") as f:
        f.write(caddyfile(root, data, cfg, hosts, ports, chat_vars, search_vars))
    cenv = dict(os.environ)
    cenv.update(XDG_DATA_HOME=os.path.join(data, "caddy"), XDG_CONFIG_HOME=os.path.join(data, "caddy"))
    children = chat_kids + search_kids + [
        Child("caddy", [caddy, "run", "--config", cpath, "--adapter", "caddyfile"], cenv, root, job)]

    for c in children:
        c.start()
        threading.Thread(target=c.watch, daemon=True).start()
    if not args.exit_after_healthy:
        threading.Thread(target=precompress_apps, args=(root,), daemon=True).start()

    code = 0
    ok = wait_healthy(f"http://127.0.0.1:{ports['portal']}/ports.json", 60)
    lines = []
    shown = "localhost"
    lan_ip = next((h for h in hosts if re.fullmatch(r"\d+\.\d+\.\d+\.\d+", h) and h != "127.0.0.1"), None)
    checks = []
    if chat_vars:
        checks.append(("Chat (WhatsApp)", ports["chat"], f"http://{chat_vars['CHAT_HS']}/_matrix/client/versions"))
    if ports["office_on"]:
        checks.append(("Office", ports["office"], None))
    if ports["pdf_on"]:
        checks.append(("PDF", ports["pdf"], None))
    if search_vars:
        checks.append(("Search", ports["search"], f"http://{search_vars['SEARCH_BACKEND']}/readyz"))
    for label, port, health in checks:
        up = wait_healthy(health, 90, any_answer=True) if health else True
        lines.append(f"{label}: https://{shown}:{port}" + ("" if up else "  (not answering yet, see its lines above)"))
        if not up:
            code = 1
    if ok:
        say("launcher", "=" * 64)
        say("launcher", f"{APP} is up. Start page: http://localhost:{ports['portal']}"
                        + (f"  (other devices: http://{lan_ip}:{ports['portal']})" if lan_ip else ""))
        for l in lines:
            say("launcher", l)
        say("launcher", "Phones: open the start page, install the certificate once, then add each app")
        say("launcher", "to the home screen. Close this window (or press Ctrl+C) to stop.")
        say("launcher", "=" * 64)
        if not args.no_browser and not args.exit_after_healthy and on(cfg, "HOMESUITE_OPEN_BROWSER"):
            try:
                webbrowser.open(f"http://localhost:{ports['portal']}")
            except Exception:
                pass
    else:
        say("launcher", "the start page is not answering after 60s; see the lines above")
        code = 1

    try:
        if args.exit_after_healthy:
            return code
        while True:
            time.sleep(1)
    except KeyboardInterrupt:
        say("launcher", "stopping")
    finally:
        for c in reversed(children):
            c.stop()
    return code


if __name__ == "__main__":
    sys.exit(main() or 0)
