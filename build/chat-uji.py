#!/usr/bin/env python3
"""The chat server of the light version (launcher/src/chat), asked as the chat page and the bridges ask it.

  chat-uji.py HomeSuite-Server mautrix-whatsapp [gomuks]        (Linux; the real bridge answers on it)
"""
import json, os, re, socket, sqlite3, subprocess, sys, tempfile, threading, time, urllib.error, urllib.parse, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SRV, WA, GO = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), sys.argv[3] if len(sys.argv) > 3 else None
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
if GO:
    os.makedirs(D + "/gomuks/config")
    open(D + "/gomuks/config/config.yaml", "w").write(f"web:\n    listen_address: 127.0.0.1:{WEB}\n    username: u\n    password_hash: {json.dumps(subprocess.check_output([sys.executable, '-c', 'import bcrypt;print(bcrypt.hashpw(b\"p\",bcrypt.gensalt(4)).decode())'], text=True).strip())}\n    origin_patterns: ['*']\n")
    import base64, websocket
    def page():
        p = subprocess.Popen([GO], env={**os.environ, "GOMUKS_ROOT": D + "/gomuks"}, stdout=open(D + "/go.log", "a"), stderr=subprocess.STDOUT)
        def auth():
            r = urllib.request.Request(f"http://127.0.0.1:{WEB}/_gomuks/auth", b"", {"Authorization": "Basic " + base64.b64encode(b"u:p").decode()}, method="POST")
            return urllib.request.urlopen(r).headers["set-cookie"].split(";")[0]
        w = websocket.create_connection(f"ws://127.0.0.1:{WEB}/_gomuks/websocket", cookie=until(auth), timeout=40); return p, w
    n = [0]; heard = []
    def rpc(w, cmd, data):
        n[0] += 1; w.send(json.dumps({"command": cmd, "request_id": n[0], "data": data}))
        while True:
            m = json.loads(w.recv())
            if m.get("request_id") == n[0] and m["command"] in ("response", "error"): return m
            heard.append(m)
    def hear(w, f, s=30):
        t = time.time()
        while time.time() - t < s:
            for m in heard:
                if f(m): return m
            heard.append(json.loads(w.recv()))
    p, w = page()
    r = rpc(w, "login", {"homeserver_url": f"http://127.0.0.1:{HS}", "username": "budi", "password": PW}); ok("the page signs in", r["command"] == "response", r)
    r = rpc(w, "reset_encryption" if "reset" in sys.argv else "generate_recovery_key" if "gen" in sys.argv else "verify", {"recovery_key": ""}); print("     keys:", str(r)[:300])
    print(open(D + "/go.log").read()[-1500:]); p.kill()
print(open(D + "/log").read()[-1500:]); [x.kill() for x in (srv, wa)]
c = sqlite3.connect(D + "/simpan/chat.db"); ok("the file is whole", c.execute("PRAGMA integrity_check").fetchone()[0] == "ok")
sys.exit(bad > 0)
