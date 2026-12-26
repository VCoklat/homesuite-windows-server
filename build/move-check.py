#!/usr/bin/env python3
"""Does everything come along? For .github/workflows/pindah.yml.

    move-check.py settings <HomeSuite folder>          writes a homesuite.env as people have it
    move-check.py wait                                 until every app is ready
    move-check.py fill <HomeSuite folder> <notes.json> <name>
                                                       puts something into every app and writes down what
    move-check.py check <HomeSuite folder> <notes.json>
                                                       is it all there, for everyone who was here before?
    move-check.py mail <HomeSuite folder> <pc|b64|none>  how the mail password is kept (none: puts an account there)
Needs only Python and its websockets package. HomeSuite runs on this computer with its usual ports.
"""
import base64, gzip, hashlib, http.server, json, os, re, ssl, sys, threading, time, urllib.error, urllib.parse, urllib.request

MANGA = 4568  # not the usual one: from homesuite.env, which has to come along too
FEED = 9990
PASSWORD = "sandi-uji-pindah-1"
problems = []


def bad(what):
    problems.append(what)
    print("::error::" + what, flush=True)


def ok(cond, what):
    print(("ok   " if cond else "BAD  ") + what, flush=True) if cond else bad(what)
    return cond


ANY = ssl.create_default_context()
ANY.check_hostname, ANY.verify_mode = False, ssl.CERT_NONE


class Off(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a):
        return None


OPEN = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=ANY), Off())


def ask(method, url, body=None, headers=None, raw=False):
    h = dict(headers or {})
    if body is not None and not isinstance(body, bytes):
        body = json.dumps(body).encode()
        h.setdefault("Content-Type", "application/json")
    with OPEN.open(urllib.request.Request(url, data=body, method=method, headers=h), timeout=60) as r:
        got = r.read()
        return (got, r.headers) if raw else json.loads(got or b"null")


def until(what, fn, seconds=60):
    """fn's first answer that is not empty"""
    end, last = time.time() + seconds, None
    while time.time() < end:
        try:
            got = fn()
            if got:
                return got
        except (OSError, ValueError, KeyError, IndexError, TypeError) as e:
            last = e
        time.sleep(1)
    bad(f"{what}: nothing after {seconds} s ({last})")
    return None


def text_of(*path):
    return open(os.path.join(*path), encoding="utf-8").read().strip()


# ------------------------------------------------------------------------------------------- the apps
class Chat:
    HS = "http://127.0.0.1:9411"

    def mx(self, method, path, body=None, token=None, raw=False, headers=None):
        h = dict(headers or {})
        if token:
            h["Authorization"] = "Bearer " + token
        return ask(method, self.HS + path, body, h, raw)

    def fill(self, root, n, name):
        body = {"username": name, "password": PASSWORD, "inhibit_login": False}
        try:
            r = self.mx("POST", "/_matrix/client/v3/register", body)
        except urllib.error.HTTPError as e:
            body["auth"] = {"type": "m.login.registration_token", "token": text_of(root, "data/chat/registration-token.txt"),
                            "session": json.loads(e.read())["session"]}
            r = self.mx("POST", "/_matrix/client/v3/register", body)
        n["user"], n["token"] = r["user_id"], r["access_token"]
        t = n["token"]
        n["room"] = self.mx("POST", "/_matrix/client/v3/createRoom", {"name": "Uji pindah é 漢字", "preset": "private_chat"}, t)["room_id"]
        for i in range(30):
            self.mx("PUT", f"/_matrix/client/v3/rooms/{urllib.parse.quote(n['room'])}/send/m.room.message/{name}{i}",
                    {"msgtype": "m.text", "body": f"pesan {i} dari {name} 👍"}, t)
        blob = os.urandom(300_000)
        n["blob"] = hashlib.sha256(blob).hexdigest()
        n["mxc"] = self.mx("POST", "/_matrix/media/v3/upload?filename=foto.bin", blob, t, headers={"Content-Type": "application/octet-stream"})["content_uri"]
        self.mx("PUT", f"/_matrix/client/v3/rooms/{urllib.parse.quote(n['room'])}/send/m.room.message/{name}foto",
                {"msgtype": "m.file", "body": "foto.bin", "url": n["mxc"]}, t)
        self.mx("PUT", f"/_matrix/client/v3/user/{urllib.parse.quote(n['user'])}/rooms/{urllib.parse.quote(n['room'])}/tags/m.favourite", {"order": 0.5}, t)
        server = n["user"].split(":", 1)[1]
        n["bots"] = {}
        for bot in ("whatsappbot", "instagrambot"):
            until(bot, lambda: self.mx("GET", f"/_matrix/client/v3/profile/@{bot}:{server}", token=t), 120)
            n["bots"][bot] = self.mx("POST", "/_matrix/client/v3/createRoom", {"invite": [f"@{bot}:{server}"], "is_direct": True, "preset": "trusted_private_chat"}, t)["room_id"]
            self.answers(n, bot)

    def answers(self, n, bot):
        """the bridge hears and answers: its registration, its database and the chat server agree"""
        room, t = urllib.parse.quote(n["bots"][bot]), n["token"]
        since = int(time.time() * 1000) - 5000
        until(f"@{bot} joins", lambda: any(m.startswith("@" + bot) for m in self.mx("GET", f"/_matrix/client/v3/rooms/{room}/joined_members", token=t)["joined"]), 90)
        self.mx("PUT", f"/_matrix/client/v3/rooms/{room}/send/m.room.message/help{time.time()}", {"msgtype": "m.text", "body": "help"}, t)

        def heard():
            got = self.mx("GET", f"/_matrix/client/v3/rooms/{room}/messages?dir=b&limit=20", token=t)["chunk"]
            return any(e["sender"].startswith("@" + bot) and e["origin_server_ts"] >= since and e["type"] == "m.room.message" for e in got)

        ok(until(f"@{bot} answers", heard, 60), f"@{bot} answers")

    def check(self, root, n):
        ok(self.mx("GET", "/_matrix/client/v3/account/whoami", token=n["token"])["user_id"] == n["user"], f"chat: {n['user']} is still signed in")
        r = self.mx("POST", "/_matrix/client/v3/login", {"type": "m.login.password", "identifier": {"type": "m.id.user", "user": n["user"]}, "password": PASSWORD})
        t = r["access_token"]
        got, at = [], ""
        while True:
            d = self.mx("GET", f"/_matrix/client/v3/rooms/{urllib.parse.quote(n['room'])}/messages?dir=b&limit=50{at}", token=t)
            got += [e["content"].get("body") for e in d["chunk"] if e["type"] == "m.room.message"]
            if not d.get("end") or not d["chunk"]:
                break
            at = "&from=" + d["end"]
        name = n["user"][1:].split(":")[0]
        ok(got == ["foto.bin"] + [f"pesan {i} dari {name} 👍" for i in range(29, -1, -1)], f"chat: all messages, in order ({len(got)})")
        blob, _ = self.mx("GET", "/_matrix/client/v1/media/download/" + n["mxc"][6:], token=t, raw=True)
        ok(hashlib.sha256(blob).hexdigest() == n["blob"], "chat: the file that was sent")
        tags = self.mx("GET", f"/_matrix/client/v3/user/{urllib.parse.quote(n['user'])}/rooms/{urllib.parse.quote(n['room'])}/tags", token=t)
        ok("m.favourite" in tags["tags"], "chat: pinned")
        for bot in n["bots"]:
            self.answers(n, bot)


class Page:
    """the chat page (gomuks) keeps its own sign-in"""

    def talk(self, root, command=None):
        from websockets.sync.client import connect

        user = "homesuite:" + text_of(root, "data/chat/gomuks/web-password.txt")
        _, h = ask("POST", "https://127.0.0.1:9401/_gomuks/auth", b"", {"Authorization": "Basic " + base64.b64encode(user.encode()).decode()}, raw=True)
        cookie = h["Set-Cookie"].split(";")[0]
        with connect("wss://127.0.0.1:9401/_gomuks/websocket", ssl=ANY, additional_headers={"Cookie": cookie}, origin="https://127.0.0.1:9401",
                     proxy=None, max_size=None) as ws:
            state, end = None, time.time() + 40
            if command:
                ws.send(json.dumps({"command": command[0], "request_id": 1, "data": command[1]}))
            while time.time() < end:
                try:
                    m = json.loads(ws.recv(timeout=5))
                except TimeoutError:
                    continue
                if m.get("command") == "client_state":
                    state = m["data"]
                    if not command or state.get("is_logged_in"):
                        return state
                if m.get("command") == "error" and m.get("request_id") == 1:
                    return {"error": m["data"]}
            return state

    def fill(self, root, n, name):
        if n.get("page_done"):
            return
        s = self.talk(root, ("login", {"homeserver_url": Chat.HS, "username": name, "password": PASSWORD}))
        n["page"] = n["user"]
        ok(s and s.get("is_logged_in") and s.get("user_id") == n["user"], f"chat page: signed in ({s})")

    def check(self, root, n):
        if "page" in n:
            s = until("chat page", lambda: self.talk(root))
            ok(s and s.get("is_logged_in") and s.get("user_id") == n["page"], f"chat page: still signed in as {n['page']}")


class Rss:
    URL = "http://127.0.0.1:7070"

    def fill(self, root, n, name):
        feed = f"http://127.0.0.1:{FEED}/{name}.xml"
        ask("POST", self.URL + "/api/feeds", {"url": feed})
        items = until("RSS items", lambda: [i for i in ask("GET", self.URL + "/api/items")["list"] if name in i["title"]])
        ask("PUT", f"{self.URL}/api/items/{items[0]['id']}", {"status": "starred"})
        n["rss"] = [name, items[0]["title"]]

    def check(self, root, n):
        ok(any(n["rss"][0] in f["title"] for f in ask("GET", self.URL + "/api/feeds")), "RSS: the feed")
        ok(any(i["title"] == n["rss"][1] for i in ask("GET", self.URL + "/api/items?status=starred")["list"]), "RSS: the starred item")


class Files:
    URL = "http://127.0.0.1:8585"

    def sign_in(self, user, password):
        got, _ = ask("POST", f"{self.URL}/api/auth/login?username={user}", b"", {"X-Password": urllib.parse.quote(password)}, raw=True)
        return {"Authorization": "Bearer " + got.decode().strip(), "X-Password": urllib.parse.quote(password)}

    def fill(self, root, n, name):
        n["files"] = text_of(root, "data/files/admin-password.txt")
        ask("POST", self.URL + "/api/users", {"which": [], "data": {"username": name, "password": PASSWORD, "loginMethod": "password", "permissions": {}}},
            self.sign_in("admin", n["files"]), raw=True)
        self.sign_in(name, PASSWORD)
        n["files_user"] = name

    def check(self, root, n):
        ok(bool(self.sign_in("admin", n["files"])), "Files: the admin password")
        ok(bool(self.sign_in(n["files_user"], PASSWORD)), "Files: the other person")


class Manga:
    URL = f"http://127.0.0.1:{MANGA}"
    TITLE = "Uji Pindah Judul Panjang"

    def gql(self, q, **v):
        r = ask("POST", self.URL + "/api/graphql", {"query": q, "variables": v})
        if r.get("errors"):
            raise ValueError(str(r["errors"])[:300])
        return r["data"]

    def fill(self, root, n, name):
        title = f"{self.TITLE} {name}"
        for page in (1, 2):
            p = os.path.join(root, "data", "manga", "local", title, "Bab 1 awal", f"{page:03}.jpg")
            os.makedirs(os.path.dirname(p), exist_ok=True)
            open(p, "wb").write(JPEG)
        self.gql("mutation($n:String!){createCategory(input:{name:$n}){category{id}}}", n=name)
        self.gql("mutation{setSettings(input:{settings:{autoDownloadNewChaptersLimit:7}}){settings{autoDownloadNewChaptersLimit}}}")
        got = until("local manga", lambda: [m for m in self.gql("mutation{fetchSourceManga(input:{source:\"0\",type:LATEST,page:1}){mangas{id title}}}")["fetchSourceManga"]["mangas"] if m["title"] == title])
        i = got[0]["id"]
        self.gql("mutation($i:Int!){updateManga(input:{id:$i,patch:{inLibrary:true}}){manga{id}}}", i=i)
        ch = self.gql("mutation($i:Int!){fetchChapters(input:{mangaId:$i}){chapters{id}}}", i=i)["fetchChapters"]["chapters"][0]["id"]
        self.gql("mutation($c:Int!){updateChapter(input:{id:$c,patch:{isRead:true,lastPageRead:1}}){chapter{id}}}", c=ch)
        n["manga"] = [name, title]

    def check(self, root, n):
        name, title = n["manga"]
        ok(name in [c["name"] for c in self.gql("{categories{nodes{name}}}")["categories"]["nodes"]], "Manga: the category")
        ok(self.gql("{settings{autoDownloadNewChaptersLimit}}")["settings"]["autoDownloadNewChaptersLimit"] == 7, "Manga: the settings, on the port of homesuite.env")
        m = [m for m in self.gql("{mangas(condition:{inLibrary:true}){nodes{id title chapters{nodes{id isRead}}}}}")["mangas"]["nodes"] if m["title"] == title]
        if ok(m and m[0]["chapters"]["nodes"][0]["isRead"], "Manga: in the library, and read"):
            pages = self.gql("mutation($c:Int!){fetchChapterPages(input:{chapterId:$c}){pages}}", c=m[0]["chapters"]["nodes"][0]["id"])["fetchChapterPages"]["pages"]
            page, _ = ask("GET", self.URL + pages[1], raw=True)
            ok(len(pages) == 2 and page[:3] == JPEG[:3], "Manga: its pages")
            # HomeSuite has it look for covers again once it runs in another folder
            ok(until("cover", lambda: ask("GET", f"{self.URL}/api/v1/manga/{m[0]['id']}/thumbnail", raw=True)[0][:3] == JPEG[:3]), "Manga: its cover")


class Tube:
    URL = "http://127.0.0.1:8080"

    def fill(self, root, n, name):
        code = os.path.join(root, "data", "tubehaus", "setup-code.txt")
        if os.path.exists(code):
            _, h = ask("POST", self.URL + "/api/p/server/setup", {"code": text_of(code), "mode": "solo", "username": "pindah", "password": PASSWORD}, raw=True)
            c = h["Set-Cookie"].split(";")[0]
        else:
            c = self.sign_in()
        n["tube"] = ask("POST", self.URL + "/api/p/yt/pl/new", {"title": f"Daftar {name}"}, {"Cookie": c})["id"]
        n["tube_cookie"] = c

    def sign_in(self):
        _, h = ask("POST", self.URL + "/api/p/auth/login", {"username": "pindah", "password": PASSWORD}, raw=True)
        return h["Set-Cookie"].split(";")[0]

    def check(self, root, n):
        for how, c in (("a device that was signed in", n["tube_cookie"]), ("the password", self.sign_in())):
            ok(n["tube"] in json.dumps(ask("GET", self.URL + "/api/p/yt/lib", headers={"Cookie": c})), f"TubeHaus: the playlist, with {how}")


class Search:
    def fill(self, root, n, name):
        n["search"] = text_of(root, "data/search/settings-password.txt")

    def check(self, root, n):
        ok(text_of(root, "data/search/settings-password.txt") == n["search"], "Cari: its password")
        ok(b"<html" in ask("GET", "https://127.0.0.1:9404/", raw=True)[0].lower(), "Cari: opens")


class Game:
    """there since 0.9.0: a folder of before has none to fill"""
    URL = "https://127.0.0.1:9407/hs-game/"

    def fill(self, root, n, name):
        if not ask("GET", "http://127.0.0.1:9400/ports.json").get("game"):
            return
        h = {"x-hs": "1"}
        rom = bytearray(os.urandom(1_500_000))
        rom[0xB2] = 0x96  # what tells a Game Boy Advance game
        g = ask("PUT", f"{self.URL}rom?name=Petualangan%20{name}.gba", bytes(rom), h)["ids"][0]
        save, state = os.urandom(32768), os.urandom(60000)
        parts = [("save", gzip.compress(save)), ("state", state)]
        head = json.dumps({"time": int(time.time() * 1000), "device": "HP " + name, "seconds": 61, "parts": [[k, len(b)] for k, b in parts]})
        ask("PUT", f"{self.URL}progress/{g}?base=", head.encode() + b"\n" + b"".join(b for _, b in parts), h)
        n["game"] = [g, "HP " + name] + [hashlib.sha256(b).hexdigest() for b in (rom, save, state)]

    def check(self, root, n):
        if "game" not in n:
            return
        g, device, rom, save, state = n["game"]
        it = until("the games", lambda: [x for x in ask("GET", self.URL + "list")["games"] if x["id"] == g and not x.get("gone")])[0]
        ok(it["progress"]["device"] == device and it["progress"]["seconds"] == 61, "Game: listed, with who played it last")
        got = b"".join(ask("GET", f"{self.URL}rom/{g}/{i}", raw=True)[0] for i in range(2))
        ok(hashlib.sha256(got).hexdigest() == rom, "Game: the game itself")
        b, _ = ask("GET", self.URL + "progress/" + g, raw=True)
        head, b = b.split(b"\n", 1)
        parts = {}
        for k, size in json.loads(head)["parts"]:
            parts[k], b = b[:size], b[size:]
        ok(hashlib.sha256(gzip.decompress(parts["save"])).hexdigest() == save and hashlib.sha256(parts["state"]).hexdigest() == state, "Game: the save, and the place where it was left")


class Assistant:
    """there since 0.10.0, and it belongs to one person: whoever greets it first"""

    def write(self, n, room, text, want):
        """the answer to it that holds a word; what is tried here needs no model"""
        t, r = n["token"], urllib.parse.quote(room)
        since = int(time.time() * 1000) - 2000
        self.mx("PUT", f"/_matrix/client/v3/rooms/{r}/send/m.room.message/as{time.time()}", {"msgtype": "m.text", "body": text}, t)

        def heard():
            got = self.mx("GET", f"/_matrix/client/v3/rooms/{r}/messages?dir=b&limit=10", token=t)["chunk"]
            return any(e["sender"].startswith("@asisten:") and e["origin_server_ts"] >= since and want in e["content"].get("body", "") for e in got)

        return ok(until(f"the assistant answers to: {text}", heard, 40), f"assistant: {text}")

    HS, mx = Chat.HS, Chat.mx

    def fill(self, root, n, name):
        if not os.path.exists(os.path.join(root, "data/chat/appservices/asisten.yaml")):
            return
        file = os.path.join(root, "data/asisten/asisten.json")
        if os.path.exists(file) and json.load(open(file, encoding="utf-8")).get("settings", {}).get("owner"):
            return
        bot = "@asisten:" + n["user"].split(":", 1)[1]
        until(bot, lambda: self.mx("GET", f"/_matrix/client/v3/profile/{bot}", token=n["token"]), 60)
        n["asisten"] = self.mx("POST", "/_matrix/client/v3/createRoom", {"invite": [bot], "is_direct": True, "preset": "trusted_private_chat"}, n["token"])["room_id"]
        until("the assistant joins", lambda: bot in self.mx("GET", f"/_matrix/client/v3/rooms/{urllib.parse.quote(n['asisten'])}/joined_members", token=n["token"])["joined"], 40)
        self.write(n, n["asisten"], "ingatkan tanggal 30 november 2027 jam 9 bayar pajak uji", "ajak uji")
        self.write(n, n["asisten"], "ingat ya, kode pindahku 4711", "4711")

    def check(self, root, n):
        if "asisten" not in n:
            return
        d = json.load(open(os.path.join(root, "data/asisten/asisten.json"), encoding="utf-8"))
        ok(any("4711" in m["text"] for m in d["memory"]), "assistant: what it remembers")
        ok(any(i["date"] == "2027-11-30" for i in d["items"]), "assistant: the reminder")
        self.write(n, n["asisten"], "jadwal", "ajak uji")


class Rest:
    def fill(self, root, n, name):
        n["ca"] = hashlib.sha256(open(os.path.join(root, "data/caddy/pki/authorities/local/root.crt"), "rb").read()).hexdigest()

    def check(self, root, n):
        ca = os.path.join(root, "data/caddy/pki/authorities/local/root.crt")
        ok(hashlib.sha256(open(ca, "rb").read()).hexdigest() == n["ca"], "the certificate that the devices trust")
        ctx = ssl.create_default_context(cafile=ca)
        ctx.verify_flags &= ~getattr(ssl, "VERIFY_X509_STRICT", 0)
        with urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=ctx)).open("https://localhost:9402/", timeout=60) as r:
            ok(r.status == 200, "Office opens with it")
        env = text_of(root, "homesuite.env")
        ok(f"\nMANGA_PORT={MANGA}" in "\n" + env, "homesuite.env came along")
        ok(not re.search(r"^BACKUP_DIR=" + ("/" if os.name == "nt" else "[A-Z]:"), env, re.M), "no folder of the other system in it")


APPS = [Chat(), Page(), Rss(), Files(), Manga(), Tube(), Search(), Game(), Assistant(), Rest()]

# 1x1, grey
JPEG = base64.b64decode(
    "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAP//////////////////////////////////////////////////////////////////////////////////////wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AKp//2Q==")


def feeds():
    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            name = self.path.strip("/").removesuffix(".xml")
            items = "".join(f"<item><title>{name} berita {i}</title><link>http://127.0.0.1:{FEED}/{name}/{i}</link><guid>{name}{i}</guid>"
                            f"<pubDate>Fri, 0{i} Jan 2027 10:00:00 GMT</pubDate><description>isi {i}</description></item>" for i in range(1, 4))
            b = f'<?xml version="1.0" encoding="utf-8"?><rss version="2.0"><channel><title>Kabar {name}</title><link>http://127.0.0.1:{FEED}/</link>{items}</channel></rss>'.encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/rss+xml")
            self.send_header("Content-Length", str(len(b)))
            self.end_headers()
            self.wfile.write(b)

        def log_message(self, *a):
            pass

    s = http.server.ThreadingHTTPServer(("127.0.0.1", FEED), H)
    threading.Thread(target=s.serve_forever, daemon=True).start()


def main():
    what, args = sys.argv[1], sys.argv[2:]
    if what == "settings":
        backup = os.path.join(os.path.dirname(os.path.abspath(args[0])), "cadangan")
        with open(os.path.join(args[0], "homesuite.env"), "w", encoding="utf-8") as f:
            f.write(f"# uji\nHOMESUITE_OPEN_BROWSER=0\nREDLIB_ENABLE=0\nMANGA_PORT={MANGA}\nRSS_ALLOW_LOCAL=127.0.0.1:{FEED}\nBACKUP_SCHEDULE=off\nBACKUP_DIR={backup}\n")
        return
    if what == "wait":
        def ready():
            apps = ask("GET", "http://127.0.0.1:9400/status.json")["apps"]
            return apps and all(a["state"] == "ready" for a in apps) and " ".join(a["name"] for a in apps)
        print("ready:", until("every app ready", ready, 420))
    elif what in ("fill", "check"):
        root, file = args[0], args[1]
        notes = json.load(open(file, encoding="utf-8")) if os.path.exists(file) else []
        feeds()
        if what == "fill":
            n = {}
            for a in APPS:
                # one person uses the chat page: the first
                if isinstance(a, Page) and any("page" in x for x in notes):
                    continue
                a.fill(root, n, args[2])
                print("filled", type(a).__name__, flush=True)
            notes.append(n)
            json.dump(notes, open(file, "w", encoding="utf-8"), indent=1)
        else:
            for n in notes:
                print(f"--- {n['user']}")
                for a in APPS:
                    try:
                        a.check(root, n)
                    except Exception as e:
                        body = e.read()[:300] if isinstance(e, urllib.error.HTTPError) else ""
                        bad(f"{type(a).__name__}: {type(e).__name__} {e} {body}")
    elif what == "mail":
        file = os.path.join(args[0], "data", "chat", "email", "email.json")
        if args[1] == "none":
            os.makedirs(os.path.dirname(file), exist_ok=True)
            account = {"id": "uji", "owner": "@pindah:home.lan", "email": "uji@example.org", "secret": "b64:" + base64.b64encode(PASSWORD.encode()).decode(),
                       "imap": ["127.0.0.1", 9], "smtp": ["127.0.0.1", 9]}
            json.dump({"accounts": {"uji": account}}, open(file, "w", encoding="utf-8"))
        else:
            secret = json.load(open(file, encoding="utf-8"))["accounts"]["uji"]["secret"]
            ok(secret.startswith(args[1] + ":"), f"mail: the password is kept as {args[1]} ({secret[:4]}…)")
            if args[1] == "b64":
                ok(base64.b64decode(secret[4:]).decode() == PASSWORD, "mail: and it is the right one")
    else:
        sys.exit(__doc__)
    if problems:
        sys.exit(f"{len(problems)} problems")


if __name__ == "__main__":
    main()
