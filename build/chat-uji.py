#!/usr/bin/env python3
"""The chat server of the light version (launcher/src/chat), asked as the chat page and the bridges ask it.

  chat-uji.py HomeSuite-Server mautrix-whatsapp [gomuks [tuwunel]]        (Linux; the real bridge answers on it, the real
                                                                          page reads it, and the old server's chats come over)
"""
import json, os, re, socket, sqlite3, subprocess, sys, tempfile, threading, time, urllib.error, urllib.parse, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SRV, WA, GO, TU = (*map(os.path.abspath, sys.argv[1:]), None, None)[:4]
D = tempfile.mkdtemp(); AS = D + "/appservices"; os.makedirs(AS); os.makedirs(D + "/whatsapp")
open(D + "/server_name.txt", "w").write("home.lan\n")
bad, PW, WORD = 0, "kata-sandi-uji", "undangan-uji"
q = lambda s: urllib.parse.quote(s, safe="")


def port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


HS, BR, OWN, WEB = port(), port(), port(), port()


def ok(what, y, more=""):
    global bad
    bad += not y
    print("ok " if y else "BAD", what, "" if y else str(more)[:600], flush=True)


def mx(m, path, body=None, token=None, raw=False, head=None):
    h = dict(head or {})
    if token: h["Authorization"] = "Bearer " + token
    d = body if isinstance(body, bytes) else None if body is None else json.dumps(body).encode()
    if m in ("POST", "PUT") and d is None: d = b"{}"
    r = urllib.request.Request(f"http://127.0.0.1:{HS}/_matrix{path}", d, h, method=m)
    try:
        with urllib.request.urlopen(r, timeout=70) as x:
            b = x.read(); return (b, x.headers) if raw else json.loads(b)
    except urllib.error.HTTPError as e:
        v = json.loads(e.read() or b"{}"); v["status"] = e.code; return v


def until(f, s=40):
    t = time.time()
    while time.time() - t < s:
        try:
            v = f()
            if v: return v
        except Exception as e: v = e
        time.sleep(.2)
    return None


reg = lambda n, p, bot, users: open(f"{AS}/{n}.yaml", "w").write(
    f"id: {n}\nurl: {'http://127.0.0.1:%d' % p if p else ''}\nas_token: as-{n}-0123456789abcdef\nhs_token: hs-{n}-0123456789abcdef\nsender_localpart: {bot}\nrate_limited: false\nreceive_ephemeral: true\nnamespaces:\n    users:\n"
    + "".join(f"        - regex: '{r}'\n          exclusive: {x}\n" for r, x in users))
reg("email", OWN, "emailbot", [("^@emailbot:home\\.lan$", "true"), ("^@email_.*:home\\.lan$", "true")])
reg("doublepuppet", 0, "puppetx", [("@.*:home\\.lan", "false")])
C = "/client/v3"
conf = D + "/whatsapp/config.yaml"
open(conf, "w").write(f"""homeserver:
    address: http://127.0.0.1:{HS}
    domain: home.lan
appservice:
    address: http://127.0.0.1:{BR}
    hostname: 127.0.0.1
    port: {BR}
database:
    type: sqlite3-fk-wal
    uri: file:{D}/whatsapp/whatsapp.db?_txlock=immediate
bridge:
    permissions:
        home.lan: user
""")
print(subprocess.run([WA, "-g", "-c", conf, "-r", AS + "/whatsapp.yaml"], cwd=D + "/whatsapp", capture_output=True, text=True).stdout[-300:])
got = []


class Own(BaseHTTPRequestHandler):
    down = False
    def do_PUT(self):
        b = json.loads(self.rfile.read(int(self.headers["content-length"])))
        if Own.down: self.send_response(500); self.end_headers(); return
        got.append((self.path, b)); self.send_response(200); self.end_headers(); self.wfile.write(b"{}")
    do_POST = do_PUT
    def log_message(self, *a): pass


threading.Thread(target=ThreadingHTTPServer(("127.0.0.1", OWN), Own).serve_forever, daemon=True).start()


def start():
    p = subprocess.Popen([SRV, "--chat", D, str(HS), "5"], env={**os.environ, "HOMESUITE_CHAT_WORD": WORD}, stdout=open(D + "/log", "a"), stderr=subprocess.STDOUT)
    until(lambda: mx("GET", "/client/versions")["versions"]); return p


srv = start()
# ---- accounts
r = mx("POST", C + "/register", {"username": "budi", "password": PW})
ok("asks for the word", r["status"] == 401 and r["session"])
body = {"username": "budi", "password": PW, "auth": {"type": "m.login.registration_token", "token": "salah", "session": r["session"]}}
ok("a wrong word", mx("POST", C + "/register", body)["status"] == 401)
body["auth"]["token"] = WORD
r = mx("POST", C + "/register", body); B, budi = r.get("access_token"), r.get("user_id"); ok("an account", budi == "@budi:home.lan" and B, r)
ok("once only", mx("POST", C + "/register", body).get("errcode") == "M_USER_IN_USE")
ok("not a bridge's name", mx("POST", C + "/register", {**body, "username": "email_x"}).get("errcode") == "M_EXCLUSIVE")
r = mx("POST", C + "/register", {**body, "username": "ani"}); A, ani = r["access_token"], r["user_id"]
r = mx("POST", C + "/login", {"type": "m.login.password", "identifier": {"type": "m.id.user", "user": "budi"}, "password": PW}); ok("signs in", r.get("user_id") == budi and r["device_id"], r); B2 = r["access_token"]
ok("not with a wrong password", mx("POST", C + "/login", {"type": "m.login.password", "identifier": {"type": "m.id.user", "user": "budi"}, "password": "x"})["status"] == 403)
ok("not without a sign-in", mx("GET", C + "/sync")["status"] == 401 and mx("GET", C + "/joined_rooms", token="abc")["errcode"] == "M_UNKNOWN_TOKEN")
# ---- a room, and who may what
R = mx("POST", C + "/createRoom", {"name": "Uji é 漢字", "preset": "private_chat", "invite": [ani]}, B)["room_id"]; rr = f"{C}/rooms/{q(R)}"
s = mx("GET", C + "/sync", token=B); j = s["rooms"]["join"][R]
ok("first sync", [e["type"] for e in j["timeline"]["events"]][:2] == ["m.room.create", "m.room.member"] and j["summary"]["m.invited_member_count"] == 1 and any(e["type"] == "m.push_rules" for e in s["account_data"]["events"]), s)
ok("asked in", R in mx("GET", C + "/sync", token=A)["rooms"]["invite"])
ok("not in yet", mx("PUT", rr + "/send/m.room.message/1", {"body": "x"}, A)["status"] == 403 and mx("GET", rr + "/messages?dir=b", token=A)["status"] == 403)
late = []; threading.Thread(target=lambda: late.append((mx("GET", f"{C}/sync?since={s['next_batch']}&timeout=30000", token=B), time.time()))).start(); time.sleep(.3); t0 = time.time()
ok("joins", mx("POST", f"{C}/join/{q(R)}", {}, A).get("room_id") == R); time.sleep(.3)
ok("told at once", late and late[0][1] - t0 < .2 and late[0][0]["rooms"]["join"][R]["timeline"]["events"][0]["state_key"] == ani, late)
at = late[0][0]["next_batch"]
for i in range(30): e = mx("PUT", f"{rr}/send/m.room.message/m{i}", {"msgtype": "m.text", "body": f"pesan {i} 👍"}, B)["event_id"]
ok("sent twice is once", mx("PUT", f"{rr}/send/m.room.message/m29", {"msgtype": "m.text", "body": "lain"}, B)["event_id"] == e)
f = q(json.dumps({"room": {"timeline": {"limit": 10, "types": ["m.room.message"]}}}))
j = mx("GET", f"{C}/sync?since={at}&filter={f}", token=B)["rooms"]["join"][R]["timeline"]
ok("the last ten", len(j["events"]) == 10 and j["limited"] and j["events"][-1]["unsigned"]["transaction_id"] == "m29", j)
m = mx("GET", f"{rr}/messages?dir=b&limit=100&from={j['prev_batch']}", token=B); ok("and those before", [x["content"].get("body") for x in m["chunk"]][:20] == [f"pesan {i} 👍" for i in range(19, -1, -1)] and "end" not in m, m)
ok("no power", mx("PUT", rr + "/state/m.room.name/", {"name": "x"}, A)["status"] == 403 and mx("PUT", f"{rr}/redact/{q(e)}/r0", {}, A)["status"] == 403 and mx("POST", rr + "/kick", {"user_id": budi}, A)["status"] == 403)
mx("POST", f"{rr}/receipt/m.read/{q(e)}", {}, A); s = mx("GET", C + "/sync", token=B); ok("read", s["rooms"]["join"][R]["ephemeral"]["events"][0]["content"][e]["m.read"].get(ani), s["rooms"]["join"][R]["ephemeral"])
mx("PUT", f"{rr}/typing/{q(ani)}", {"typing": True, "timeout": 5000}, A); x = mx("GET", f"{C}/sync?since={s['next_batch']}", token=B); ok("types", x["rooms"]["join"][R]["ephemeral"]["events"][0]["content"]["user_ids"] == [ani], x)
mx("PUT", f"{rr}/send/m.reaction/a1", {"m.relates_to": {"rel_type": "m.annotation", "event_id": e, "key": "👍"}}, A); ok("relations", len(mx("GET", f"/client/v1/rooms/{q(R)}/relations/{q(e)}/m.annotation", token=B)["chunk"]) == 1)
mx("PUT", f"{rr}/redact/{q(e)}/r1", {"reason": "salah"}, B); x = mx("GET", f"{rr}/event/{q(e)}", token=B); ok("taken back", x["content"] == {} and x["unsigned"]["redacted_because"], x)
ok("a new name", mx("PUT", f"{C}/profile/{q(ani)}/displayname", {"displayname": "Ani Baru"}, A) == {} and mx("GET", rr + "/joined_members", token=B)["joined"][ani]["display_name"] == "Ani Baru" and mx("PUT", f"{C}/profile/{q(ani)}/displayname", {"displayname": "x"}, B)["status"] == 403)
x = mx("POST", C + "/search", {"search_categories": {"room_events": {"search_term": "PESAN 17", "order_by": "recent", "filter": {"limit": 5, "types": ["m.room.message"]}, "event_context": {"before_limit": 1, "after_limit": 1, "include_profile": True}}}}, B)["search_categories"]["room_events"]["results"]
ok("search", len(x) == 1 and x[0]["context"]["events_before"][0]["content"]["body"] == "pesan 16 👍" and x[0]["context"]["profile_info"][budi], x)
mx("PUT", f"{C}/user/{q(budi)}/rooms/{q(R)}/tags/m.favourite", {"order": .5}, B); ok("pinned", mx("GET", f"{C}/user/{q(budi)}/rooms/{q(R)}/tags", token=B)["tags"] == {"m.favourite": {"order": .5}} and mx("GET", f"{C}/user/{q(budi)}/rooms/{q(R)}/tags", token=A)["status"] == 403)
mx("PUT", f"{C}/pushrules/global/room/{q(R)}", {"actions": []}, B); ok("muted", mx("GET", f"{C}/pushrules/global/room/{q(R)}", token=B).get("actions") == [] and mx("GET", C + "/pushrules/", token=B).get("global") is not None or mx("GET", C + "/pushrules", token=B).get("global"))
# ---- files
blob = os.urandom(300000); u = mx("POST", "/media/v3/upload?filename=" + q("foto é.jpg"), blob, B, head={"Content-Type": "image/jpeg"})["content_uri"]
x, h = mx("GET", "/client/v1/media/download/" + u[6:], token=A, raw=True); ok("a file", x == blob and h["content-type"] == "image/jpeg" and h["content-disposition"].startswith("inline"), dict(h))
x, h = mx("GET", "/client/v1/media/download/" + u[6:], token=A, raw=True, head={"Range": "bytes=10-19"}); ok("a piece of it", x == blob[10:20])
u2 = mx("POST", "/media/v3/upload", b"<script>1</script>", B, head={"Content-Type": "text/html"})["content_uri"]; x, h = mx("GET", "/client/v1/media/download/" + u2[6:], token=A, raw=True); ok("a page is not shown", h["content-disposition"].startswith("attachment") and "sandbox" in h["content-security-policy"])
ok("not without a sign-in", mx("GET", "/client/v1/media/download/" + u[6:])["status"] == 401); ok("too large", mx("POST", "/media/v3/upload", bytes(6 << 20), B).get("errcode") == "M_TOO_LARGE")
ok("no way out", mx("GET", "/client/v1/media/download/home.lan/" + q("../chat.db"), token=B)["status"] == 404)
# ---- a helper of our own (as the email part is)
E, P = "as-email-0123456789abcdef", "as-doublepuppet-0123456789abcdef"; g = "@email_a=40b.id:home.lan"; as_ = lambda u: "user_id=" + q(u)
ok("its user", mx("POST", f"{C}/register?{as_(g)}", {"type": "m.login.application_service", "username": "email_a=40b.id", "inhibit_login": True}, E).get("user_id") == g and mx("POST", f"{C}/register?{as_(budi)}", {"type": "m.login.application_service", "username": "xx"}, E)["errcode"] == "M_EXCLUSIVE")
ok("nobody else's", mx("GET", f"{C}/joined_rooms?{as_(budi)}", token=E)["status"] == 403)
S = mx("POST", f"{C}/createRoom?{as_(g)}", {"preset": "trusted_private_chat", "is_direct": True, "invite": [budi], "name": "Surat"}, E)["room_id"]
ok("the person joins by its hand", mx("POST", f"{C}/join/{q(S)}?{as_(budi)}", {}, P).get("room_id") == S)
x = mx("PUT", f"{C}/rooms/{q(S)}/send/m.room.message/t1?ts=1700000000000&{as_(g)}", {"msgtype": "m.text", "body": "dari surat"}, E)["event_id"]
ok("with its own time", mx("GET", f"{C}/rooms/{q(S)}/event/{q(x)}", token=B)["origin_server_ts"] == 1700000000000)
Own.down = True; mx("PUT", f"{C}/rooms/{q(S)}/send/m.room.message/b1", {"msgtype": "m.text", "body": "balasan"}, B); mx("POST", f"{C}/rooms/{q(S)}/receipt/m.read/{q(x)}", {}, B); time.sleep(1.5); Own.down = False
ok("handed on, also after it was away", until(lambda: any(e["content"].get("body") == "balasan" for _, b in got for e in b["events"]) and any(e["type"] == "m.receipt" and e["content"][x]["m.read"].get(budi) for _, b in got for e in b.get("ephemeral", []))), got[-2:])
ok("only its own rooms", not any(e["room_id"] == R for _, b in got for e in b["events"]))
# ---- the real bridge
wa = subprocess.Popen([WA, "-c", conf, "-r", AS + "/whatsapp.yaml", "--no-update"], cwd=D + "/whatsapp", stdout=open(D + "/wa.log", "w"), stderr=subprocess.STDOUT)
bot = "@whatsappbot:home.lan"
W = mx("POST", C + "/createRoom", {"invite": [bot], "is_direct": True, "preset": "trusted_private_chat"}, B)["room_id"]
ok("the bridge joins", until(lambda: bot in mx("GET", f"{C}/rooms/{q(W)}/joined_members", token=B)["joined"], 60), open(D + "/wa.log").read()[-1500:])
mx("PUT", f"{C}/rooms/{q(W)}/send/m.room.message/h1", {"msgtype": "m.text", "body": "help"}, B)
ok("and answers", until(lambda: any(e["sender"] == bot and e["type"] == "m.room.message" for e in mx("GET", f"{C}/rooms/{q(W)}/messages?dir=b&limit=20", token=B)["chunk"]), 30), open(D + "/wa.log").read()[-1500:])
# ---- stopped and started; what it costs
last = mx("GET", C + "/sync", token=B)["next_batch"]; srv.kill(); srv.wait(); srv = start()
mx("PUT", rr + "/send/m.room.message/z", {"msgtype": "m.text", "body": "sesudah"}, A); x = mx("GET", f"{C}/sync?since={last}&timeout=3000", token=B)
ok("nothing is lost", x["rooms"]["join"][R]["timeline"]["events"][-1]["content"]["body"] == "sesudah", x)
t = time.time(); n = 2000
for i in range(n // 4): mx("PUT", f"{rr}/send/m.room.message/c{i}", {"msgtype": "m.text", "body": "cepat " + "x" * 100}, B)
rate = (time.time() - t) / (n // 4) * 1000; rss = int(re.search(r"VmRSS:\s+(\d+)", open(f"/proc/{srv.pid}/status").read())[1]) / 1024
ok(f"a message takes {rate:.1f} ms, the program {rss:.0f} MB", rate < 15 and rss < 60)
# ---- the chat page
import base64, hashlib
n, heard = [0], []


def page(d):
    import bcrypt, websocket
    c = d + "/gomuks/config/config.yaml"
    if not os.path.exists(c):
        os.makedirs(os.path.dirname(c)); h = bcrypt.hashpw(b"p", bcrypt.gensalt(4)).decode()
        open(c, "w").write(f"web:\n    listen_address: 127.0.0.1:{WEB}\n    username: u\n    password_hash: '{h}'\n    origin_patterns: ['*']\n")
    p = subprocess.Popen([GO], env={**os.environ, "GOMUKS_ROOT": d + "/gomuks"}, stdout=open(d + "/go.log", "a"), stderr=subprocess.STDOUT)
    def auth():
        r = urllib.request.Request(f"http://127.0.0.1:{WEB}/_gomuks/auth", b"", {"Authorization": "Basic " + base64.b64encode(b"u:p").decode()}, method="POST")
        return urllib.request.urlopen(r).headers["set-cookie"].split(";")[0]
    heard.clear(); c = until(auth)
    return p, websocket.create_connection(f"ws://127.0.0.1:{WEB}/_gomuks/websocket", cookie=c, timeout=40)


def rpc(w, cmd, data):
    n[0] += 1; w.send(json.dumps({"command": cmd, "request_id": n[0], "data": data}))
    while True:
        m = json.loads(w.recv())
        if m.get("request_id") == n[0] and m["command"] in ("response", "error"): return m
        heard.append(m)


def hear(w, f, s=20):
    import websocket
    t = time.time(); w.settimeout(1); i = 0
    while time.time() - t < s:
        while i < len(heard):
            if f(heard[i]): w.settimeout(40); return heard[i]
            i += 1
        try: heard.append(json.loads(w.recv()))
        except websocket.WebSocketTimeoutException: pass
    w.settimeout(40)


def keys(w):
    r = rpc(w, "generate_recovery_key", {})
    return rpc(w, "reset_encryption", {**r["data"], "password": PW}) if r["command"] == "response" else r


if GO:
    p, w = page(D)
    r = rpc(w, "login", {"homeserver_url": f"http://127.0.0.1:{HS}", "username": "budi", "password": PW}); ok("the page signs in", r["command"] == "response", r)
    r = keys(w); ok("its keys", r["command"] == "response", r)
    ok("it has the rooms", hear(w, lambda m: m["command"] == "sync_complete" and R in (m["data"].get("rooms") or {})), open(D + "/go.log").read()[-1500:])
    r = rpc(w, "paginate", {"room_id": R, "max_timeline_id": 0, "limit": 50}); ok("and their messages", r["command"] == "response" and len(r["data"]["events"]) == 50, r)
    r = rpc(w, "send_message", {"room_id": R, "text": "dari halaman"}); ok("it writes", until(lambda: any(e["content"].get("body") == "dari halaman" for e in mx("GET", rr + "/messages?dir=b&limit=5", token=A)["chunk"])), r)
    mx("PUT", rr + "/send/m.room.message/hal", {"msgtype": "m.text", "body": "ke halaman"}, A); ok("and hears", hear(w, lambda m: "ke halaman" in json.dumps(m)))
    p.kill(); p.wait(); p, w = page(D); s = hear(w, lambda m: m["command"] == "client_state"); ok("still signed in", s and s["data"]["is_logged_in"] and s["data"]["is_verified"], s); p.kill()
wa.kill()
# ---- chats of 0.13.0
if TU:
    srv.kill(); srv.wait(); D0, D = D, tempfile.mkdtemp(); AS = D + "/appservices"
    subprocess.run(["cp", "-r", D0 + "/appservices", D0 + "/server_name.txt", D]); os.makedirs(D + "/homeserver"); os.makedirs(D + "/whatsapp")
    c = open(conf).read().replace(D0, D); conf = D + "/whatsapp/config.yaml"; open(conf, "w").write(c)
    open(D + "/t.toml", "w").write(f'[global]\nserver_name = "home.lan"\ndatabase_path = "{D}/homeserver"\nappservice_dir = "{AS}"\n[global.http.listen]\naddress = ["127.0.0.1"]\nport = {HS}\n[global.federation]\nenable = false\n[global.registration]\nenable = true\ntoken = "{WORD}"\n[global.encryption]\nallow = false\n')
    old = subprocess.Popen([TU, "-c", D + "/t.toml"], stdout=open(D + "/old.log", "w"), stderr=subprocess.STDOUT); until(lambda: mx("GET", "/client/versions")["versions"])
    def new(u):
        r = mx("POST", C + "/register", {"username": u, "password": PW}); body = {"username": u, "password": PW, "auth": {"type": "m.login.registration_token", "token": WORD, "session": r["session"]}}
        return mx("POST", C + "/register", body)["access_token"]
    B, A = new("budi"), new("ani")
    wab = lambda: subprocess.Popen([WA, "-c", conf, "-r", AS + "/whatsapp.yaml", "--no-update"], cwd=D + "/whatsapp", stdout=open(D + "/wa.log", "a"), stderr=subprocess.STDOUT)
    wa = wab(); W = until(lambda: mx("GET", f"{C}/profile/{q(bot)}", token=B).get("displayname") and mx("POST", C + "/createRoom", {"invite": [bot], "is_direct": True, "preset": "trusted_private_chat"}, B)["room_id"])
    until(lambda: bot in mx("GET", f"{C}/rooms/{q(W)}/joined_members", token=B)["joined"], 60)
    R = mx("POST", C + "/createRoom", {"name": "Lama", "preset": "private_chat", "invite": [ani]}, B)["room_id"]; rr = f"{C}/rooms/{q(R)}"; mx("POST", f"{C}/join/{q(R)}", {}, A)
    for i in range(30): mx("PUT", f"{rr}/send/m.room.message/l{i}", {"msgtype": "m.text", "body": f"lama {i}"}, A if i % 2 else B)
    pics = {}
    for name, kind in [("foto liburan.jpg", "image/jpeg"), ("laporan é.pdf", "application/pdf"), ("suara.ogg", "audio/ogg; codecs=opus"), ("", "image/png"), ("a:b?.txt", "text/plain")]:
        b = os.urandom(5000); u = mx("POST", "/media/v3/upload" + (f"?filename={q(name)}" if name else ""), b, B, head={"Content-Type": kind})["content_uri"]; pics[u] = (b, name)
        mx("PUT", f"{rr}/send/m.room.message/{q('f' + name)}", {"msgtype": "m.file", "body": name or "gambar", "url": u, "info": {"mimetype": kind}}, B)
    mx("PUT", f"{C}/user/{q(budi)}/rooms/{q(R)}/tags/m.favourite", {"order": .5}, B)
    p, w = page(D); r = rpc(w, "login", {"homeserver_url": f"http://127.0.0.1:{HS}", "username": "budi", "password": PW}); r = keys(w); ok("the old version: the page", r["command"] == "response", r)
    hear(w, lambda m: m["command"] == "sync_complete" and R in (m["data"].get("rooms") or {})); time.sleep(2)
    t = time.time()
    for i in range(300): mx("PUT", f"{C}/rooms/{q(W)}/send/m.dummy/c{i}", {"x": "y" * 100}, B)
    cost = lambda x: (int(re.search(r"VmRSS:\s+(\d+)", open(f"/proc/{x.pid}/status").read())[1]) // 1024, sum(map(int, open(f"/proc/{x.pid}/stat").read().rsplit(")", 1)[1].split()[11:13])))
    print(f"     the old server: {(time.time() - t) / .3:.1f} ms a message, {cost(old)[0]} MB, {cost(old)[1] / 100:.1f} s of processor")
    for x in (p, wa): x.terminate(); x.wait()
    old.terminate(); old.wait()
    def swap(): c = sqlite3.connect(D + "/gomuks/data/gomuks.db"); return c.execute("SELECT access_token FROM account").fetchone()[0], c.execute("SELECT count(*) FROM event").fetchone()[0]
    G, had = swap(); srv = start(); print(open(D + "/log").read())
    ok("the page's sign-in counts here", mx("GET", C + "/account/whoami", token=G).get("user_id") == budi)
    m = [e for e in mx("GET", rr + "/messages?dir=b&limit=100", token=G)["chunk"] if e["type"] == "m.room.message"]; ok("all messages, in order", [e["content"]["body"] for e in m][5:] == [f"lama {i}" for i in range(29, -1, -1)], [e["content"]["body"] for e in m])
    for u, (b, name) in pics.items(): x = mx("GET", "/client/v1/media/download/" + u[6:], token=G, raw=True); ok(f"the file {name!r}", isinstance(x, tuple) and x[0] == b, x)
    ok("pinned", "m.favourite" in mx("GET", f"{C}/user/{q(budi)}/rooms/{q(R)}/tags", token=G)["tags"]); ok("who is in it", set(mx("GET", rr + "/joined_members", token=G)["joined"]) == {budi, ani})
    wa = wab(); mx("PUT", f"{C}/rooms/{q(W)}/send/m.room.message/h9", {"msgtype": "m.text", "body": "help"}, G); t = time.time() * 1000 - 3000
    ok("the bridge goes on in its room", until(lambda: any(e["sender"] == bot and e["type"] == "m.room.message" and e["origin_server_ts"] > t for e in mx("GET", f"{C}/rooms/{q(W)}/messages?dir=b&limit=20", token=G)["chunk"]), 40), open(D + "/wa.log").read()[-1500:])
    p, w = page(D); s = hear(w, lambda m: m["command"] == "client_state"); ok("the page is still signed in", s and s["data"]["is_logged_in"] and s["data"]["is_verified"], (s, open(D + "/go.log").read()[-1500:]))
    r = rpc(w, "track_user_devices", {"user_id": budi}); ok("and knows itself", r["command"] == "response" and r["data"]["devices"][0]["trust_state"] in ("verified", "cross-signed-verified", "cross-signed-tofu"), r)
    mx("PUT", rr + "/send/m.room.message/baru", {"msgtype": "m.text", "body": "baru di sini"}, G); ok("and hears what is new", hear(w, lambda m: "baru di sini" in json.dumps(m)), open(D + "/go.log").read()[-1500:])
    time.sleep(1); ok("nothing twice", swap()[1] < had + 20, (had, swap()[1])); p.kill()
print(open(D + "/log").read()[-1500:]); [x.kill() for x in (srv, wa)]
c = sqlite3.connect(D + "/simpan/chat.db"); ok("the file is whole", c.execute("PRAGMA integrity_check").fetchone()[0] == "ok")
sys.exit(bad > 0)
