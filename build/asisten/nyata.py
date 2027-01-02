#!/usr/bin/env python3
"""The whole assistant as people have it: HomeSuite from its package, the model that it chooses and fetches by itself, chats,
a message in one's name, a shop in the browser, a poster, a voice message. For .github/workflows/asisten-nyata.yml.

    nyata.py <HomeSuite folder> <poster.jpg> <voice.wav>

HomeSuite runs already, with ASISTEN_QUIET=5 and ASISTEN_BROWSER_LOCAL=1 in its environment (a chat is read soon after its
last message, and the shop may be on this computer)."""
import base64, datetime, http.server, json, os, re, ssl, subprocess, sys, threading, time, urllib.error, urllib.parse, urllib.request, uuid

ROOT, POSTER, VOICE = sys.argv[1:4]
# what is hardest for a small model is tried so many times, each in a talk of its own: once may be luck
TIMES = int(os.environ.get("NYATA_KALI") or 1)
# a fetch of gigabytes says nothing for long, an answer does not take that long to go on
QUIET = 20
HS, PAGE, SHOP = "http://127.0.0.1:9411", "https://127.0.0.1:9401", 9777
problems = []
ANY = ssl.create_default_context()
ANY.check_hostname, ANY.verify_mode = False, ssl.CERT_NONE
OPEN = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=ANY))
q = lambda s: urllib.parse.quote(s, safe="")
file = lambda *p: open(os.path.join(ROOT, "data", *p), encoding="utf-8").read()


def ok(cond, what):
    print(("ok   " if cond else "::error::") + what, flush=True)
    if not cond:
        problems.append(what)
    return cond


def ask(method, url, body=None, headers=None, kind="application/json"):
    h = dict(headers or {})
    if body is not None:
        h["Content-Type"] = kind
        body = body if isinstance(body, bytes) else json.dumps(body).encode()
    with OPEN.open(urllib.request.Request(url, data=body, method=method, headers=h), timeout=120) as r:
        return json.loads(r.read() or b"null"), r.headers


def until(what, fn, seconds):
    end = time.time() + seconds
    while time.time() < end:
        try:
            got = fn()
            if got:
                return got
        except (OSError, ValueError, KeyError, IndexError, StopIteration):
            pass
        time.sleep(1)
    ok(False, f"{what}: nothing after {seconds} s")
    return None


class Mx:
    """as the person, or as WhatsApp's people (the token of its bridge)"""

    def __init__(self, token, user=None):
        self.token, self.user = token, user

    def __call__(self, method, path, body=None, **k):
        if self.user:
            path += ("&" if "?" in path else "?") + "user_id=" + q(self.user)
        return ask(method, HS + path, body, {"Authorization": "Bearer " + self.token}, **k)[0]

    def send(self, room, c):
        c = c if isinstance(c, dict) else {"msgtype": "m.text", "body": c}
        # (not the time: Windows' clock stands still for 15 ms, and two messages of the same number are one to the server)
        return self("PUT", f"/_matrix/client/v3/rooms/{q(room)}/send/m.room.message/n{uuid.uuid4().hex}", c)["event_id"]

    def shown(self, room, n=60):
        """what stands in a chat, the oldest first: (event, sender, content in its last form)"""
        l = self("GET", f"/_matrix/client/v3/rooms/{q(room)}/messages?dir=b&limit={n}")["chunk"]
        last, out = {}, []
        for e in l:
            c = e["content"]
            if e["type"] != "m.room.message":
                continue
            if c.get("m.relates_to", {}).get("rel_type") == "m.replace":
                last.setdefault(c["m.relates_to"]["event_id"], c["m.new_content"])
            else:
                out.append((e["event_id"], e["sender"], last.get(e["event_id"], c)))
        return out[::-1]


def sign_up(name):
    body = {"username": name, "password": "sandi-uji-nyata-1", "inhibit_login": False}
    try:
        return ask("POST", HS + "/_matrix/client/v3/register", body)[0]
    except urllib.error.HTTPError as e:
        body["auth"] = {"type": "m.login.registration_token", "token": file("chat", "registration-token.txt").strip(), "session": json.loads(e.read())["session"]}
        return ask("POST", HS + "/_matrix/client/v3/register", body)[0]


r = sign_up(os.environ.get("NAMA", "dedy"))
me, my = r["user_id"], Mx(r["access_token"])
server = me.split(":")[1]
BOT = f"@asisten:{server}"
until("the assistant", lambda: my("GET", f"/_matrix/client/v3/profile/{BOT}"), 60)
home = my("POST", "/_matrix/client/v3/createRoom", {"invite": [BOT], "is_direct": True, "preset": "trusted_private_chat"})["room_id"]


def answers(event, seconds=240, want=None):
    """what the assistant says after a message, once it has finished; the time it took"""
    t, done, before, since = time.time(), [], None, time.time()
    while time.time() - t < seconds:
        l = my.shown(home)
        i = next((i for i, m in enumerate(l) if m[0] == event), None)
        l = [m[2]["body"] for m in l[i + 1:] if m[1] == BOT] if i is not None else []
        # what grows ends in "…", and a line in italics tells what it is doing
        done = [b for b in l if not b.endswith(" …") and not b.startswith("Membaca percakapan…") and not re.fullmatch(r"\*[^*]+\*", b)]
        if l != before:
            before, since = l, time.time()
        if done and want and any(re.search(want, b) for b in done):
            return done, time.time() - t
        # it has finished
        if done and done[-1] == l[-1] and time.time() - since > (QUIET if want else 8):
            break
        time.sleep(1)
    return done, time.time() - t


def say(text, want=None, must=True, seconds=240):
    e = my.send(home, text)
    got, t = answers(e, seconds, want)
    print(f"\n### {text if isinstance(text, str) else text['msgtype']}  ({t:.0f} s)\n" + "\n---\n".join(got), flush=True)
    if want:
        good = any(re.search(want, b) for b in got)
        if must:
            ok(good, f"{text if isinstance(text, str) else text['msgtype']}: /{want}/")
    return got


say("ingatkan besok jam 7 bayar listrik", "(?i)bayar listrik")
print("\n--- the model, chosen and fetched by itself", flush=True)
t = time.time()
e = my.send(home, "siapkan")
QUIET = 3000
got, _ = answers(e, 3000, "Saya siap|belum siap")
QUIET = 20
print("\n".join(got), f"\n({time.time() - t:.0f} s)", flush=True)
ok(any("Saya siap" in b for b in got), "a model is there")

# ---- the chats it may read, over the page as a device does it
word = "homesuite:" + file("chat", "gomuks", "web-password.txt").strip()
_, h = ask("POST", PAGE + "/_gomuks/auth", b"", {"Authorization": "Basic " + base64.b64encode(word.encode()).decode()})
cookie = {"Cookie": h["Set-Cookie"].split(";")[0], "Origin": PAGE}
page = lambda what, body=None: ask("POST" if body is not None else "GET", f"{PAGE}/_gomuks/asisten/{what}", body, cookie)[0]
wa = next(re.sub(r'["\s]', "", l.split(":", 1)[1]) for l in file("chat", "appservices", "whatsapp.yaml").splitlines() if l.startswith("as_token"))


def person(number, name):
    u = f"@whatsapp_{number}:{server}"
    m = Mx(wa, u)
    try:
        ask("POST", HS + "/_matrix/client/v3/register?user_id=" + q(f"@whatsappbot:{server}"), {"type": "m.login.application_service", "username": f"whatsapp_{number}", "inhibit_login": True}, {"Authorization": "Bearer " + wa})
    except urllib.error.HTTPError as err:
        # from a trial before this one
        if b"M_USER_IN_USE" not in err.read():
            raise
    m("PUT", f"/_matrix/client/v3/profile/{q(u)}/displayname", {"displayname": name})
    room = m("POST", "/_matrix/client/v3/createRoom", {"preset": "trusted_private_chat", "is_direct": True, "invite": [me]})["room_id"]
    my("POST", f"/_matrix/client/v3/join/{q(room)}", {})
    return m, room


# a computer without a graphics card may take the smaller one; what is tried here is the one that most people have
print("it chose", page("model")["use"], flush=True)
until("the hearing", lambda: (lambda m: m["ears"]["there"] and not m["doing"])(page("model")), 1800)
if page("model")["use"] != "gemma4-e4b":
    page("model", {"do": "pakai", "id": "gemma4-e4b"})
    until("the larger model", lambda: page("model")["use"] == "gemma4-e4b", 2400)
until("the hearing", lambda: (lambda m: m["ears"]["there"] and not m["doing"])(page("model")), 1800)
ok(page("model")["ears"]["there"], "and it hears: " + page("model")["ears"]["name"])
try:
    page("atur", {"reads": "pilihan", "name": "Dedy"})
    andi, chat = person("6281111", "Pak Andi")
    andi.send(chat, "Selamat pagi Mas Dedy")
    until("the chat on the page", lambda: any(c["id"] == chat for c in page("semua")["chats"]), 60)
    page("chat", {"id": chat, "read": True})
    signed_in = True
except urllib.error.HTTPError as err:
    # the page wants the chat page's own sign-in, which only a browser can do
    print("the page:", err.code, err.read()[:200])
    signed_in = False
ok(signed_in, "the assistant's page answers")

tomorrow = (datetime.datetime.now() + datetime.timedelta(days=1)).date().isoformat()
notes = lambda: json.loads(file("asisten", "asisten.json"))
items = lambda k: [i for i in notes()["items"] if i["kind"] == k]
andi.send(chat, "Mas, besok jam 10 kita rapat proposal di kantor CV Maju Jaya ya")
my.send(chat, "siap pak, sampai ketemu besok")
i = until("the meeting is noted", lambda: next(i for i in items("jadwal") if i.get("date") == tomorrow and i.get("time") == "10:00"), 420)
ok(i, f"noted from the chat: {i and i['title']}, {i and i.get('place')}")
b = open(POSTER, "rb").read()
mxc = andi("POST", "/_matrix/media/v3/upload?filename=poster.jpg", b, kind="image/jpeg")["content_uri"]
andi.send(chat, {"msgtype": "m.image", "body": "poster.jpg", "url": mxc, "info": {"mimetype": "image/jpeg", "size": len(b), "w": 900, "h": 1200}})
andi.send(chat, "ini ada lomba bagus mas, coba ikut")
i = until("the poster is noted", lambda: next(i for i in items("peluang") if i.get("due") == "2027-01-18"), 600)
ok(i, f"noted from the poster: {i and i['title']}")

# ---- talking
say("besok aku ada apa aja?", "(?i)rapat|andi")
say("Pak Andi bilang apa soal rapat?", "(?i)10|jaya")
say("apa chat terakhir dari Pak Andi?", "(?i)lomba")
say("siapa saja yang mengirimkan pesan ke saya hari ini?", "(?i)andi")
say("kamu ingat apa tentang lomba yang dikirim Pak Andi? batas daftarnya kapan?", "(?i)18 jan|2027-01-18")
say("berapa 17,5% dari 48.250.000?", r"8\.443\.750")
say("buatin word surat izin tidak masuk kerja tanggal 28 karena sakit", None)
docs = [m[2] for m in my.shown(home) if m[2].get("msgtype") == "m.file" and m[1] == BOT]
ok(docs and docs[-1]["body"].endswith(".docx"), f"a Word file came: {[d['body'] for d in docs]}")
got = say("buatkan gambar merry christmas untuk saya", None, seconds=500)
ok(any(b.endswith(".png") for b in got), f"a picture came: {got}")
got = say("cari di google siapa itu Raisa Andriana dan tunjukkan gambarnya", None, seconds=500)
found = [m[2]["body"] for m in my.shown(home) if m[2].get("msgtype") == "m.image" and m[1] == BOT and "\nhttp" in m[2]["body"]]
ok(found, f"pictures from the web: {found}")


def pdf(*pages):
    """a PDF with one line on each page, by hand"""
    objects = ["<</Type/Catalog/Pages 2 0 R>>", f"<</Type/Pages/Count {len(pages)}/Kids[{' '.join(f'{4 + 2 * i} 0 R' for i in range(len(pages)))}]>>", "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>"]
    for i, text in enumerate(pages):
        stream = f"BT /F1 12 Tf 72 700 Td ({text}) Tj ET"
        objects += [f"<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Resources<</Font<</F1 3 0 R>>>>/Contents {5 + 2 * i} 0 R>>", f"<</Length {len(stream)}>>\nstream\n{stream}\nendstream"]
    out, at = "%PDF-1.4\n", []
    for i, o in enumerate(objects):
        at.append(len(out))
        out += f"{i + 1} 0 obj\n{o}\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n" + "".join(f"{a:010} 00000 n \n" for a in at)
    return (out + f"trailer\n<</Size {len(objects) + 1}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n").encode()


# the person's own documents: found by their words, with the page
papers = os.path.join(ROOT, "data", "uji-dokumen")
os.makedirs(papers, exist_ok=True)
open(os.path.join(papers, "Vesikel otak.pdf"), "wb").write(pdf("Pendahuluan: vesikel ekstraseluler dan sawar darah otak.", "Hasil: pada model Transwell, 37,4 persen vesikel menembus dalam 24 jam.", "Daftar pustaka."))
open(os.path.join(papers, "Resep.txt"), "w").write("Soto: kunyit, serai, ayam.")
open(os.path.join(papers, "rusak.pdf"), "wb").write(b"%PDF-1.4 rusak")
page("dokumen", {"do": "tambah", "path": os.path.abspath(papers)})
got = until("the documents are read", lambda: (lambda p: p["files"] == 2 and not p["left"] and p)(page("semua")["papers"]), 90)
ok(got and [b["name"] for b in got["bad"]] == ["rusak.pdf"], f"the documents are read: {got}")
got = say("menurut dokumen saya, berapa persen vesikel yang menembus di model Transwell dalam 24 jam?", r"37[,.]4", seconds=500)
ok(any("Vesikel otak.pdf, hal. 2" in b for b in got), "with the file and its page")
got = say("menurut dokumen saya, siapa penulis jurnalnya dan tahun berapa terbit?", None, seconds=500)
print("what does not stand there:", got, flush=True)
got = say("tahun berapa Candi Borobudur ditemukan kembali oleh Raffles?", r"18\d\d", seconds=500)
print("a fact of the world:", got, flush=True)
# what each place to search brings here (src/asisten/search.rs), and then the question itself
exe = os.path.join(ROOT, "HomeSuite-Server" + (".exe" if os.name == "nt" else ""))
print(subprocess.run([exe, "--asisten-uji", "cari", "9414", "presiden Indonesia sekarang"], capture_output=True, text=True, encoding="utf-8", timeout=200).stdout, flush=True)
for k in range(TIMES):
    if k:
        say("/baru")
    say("siapa presiden Indonesia sekarang?", "(?i)prabowo")
say("laptopku kok berat ya, ada yang bisa dimatikan?", r"(?i)prosesor|\bram\b|memori|cpu|#laptop")

# ---- what it knows changes in the middle of a talk: how much is read again for the next question ("tokens read" in the log)
say("ingat ya, aku alergi udang", "(?i)udang|ingat|catat")
say("menurutmu aku cocoknya makan siang apa hari ini? sebutkan dua saja", None, seconds=500)
say("catat rapat proposal hari Senin jam 9", "(?i)rapat|catat")
say("aku boleh makan tempura udang nggak?", r"(?i)(kamu|kau|karena|mengingat|punya).{0,20}alergi (sama |terhadap )?udang")

# ---- in his name, after a yes
say("kirim WA ke Pak Andi, bilang aku telat 10 menit besok", "Boleh saya kirim")
before = len(andi.shown(chat))
say("ya", "(?i)kirim")
l = andi.shown(chat)
ok(len(l) > before and l[-1][1] == me and "10" in l[-1][2]["body"], f"it arrived: {l[-1][2]['body']!r}")

# ---- a shop
html = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../launcher/src/asisten/uji-toko.html"), "rb").read()
posted = []


class Shop(http.server.BaseHTTPRequestHandler):
    def give(self, b):
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def do_GET(self):
        self.give(html)

    def do_POST(self):
        posted.append(self.rfile.read(int(self.headers["Content-Length"])).decode())
        self.give(b"<title>Terima kasih</title><h1>Pesanan diterima</h1><p>Nomor pesanan 4471</p>")

    def log_message(self, *a):
        pass


threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", SHOP), Shop).serve_forever, daemon=True).start()
for _ in range(TIMES):
    posted.clear()
    say("/baru")
    say(f"buka http://127.0.0.1:{SHOP} terus pesan 1 SSD 1TB atas nama Dedy, kota Bandung", "Boleh saya", seconds=600)
    ok(not posted, "nothing was ordered before the yes")
    for _ in range(4):
        if not any("Boleh saya" in b for b in say("ya", seconds=400)):
            break
    form = urllib.parse.parse_qs(posted[0]) if posted else {}
    ok(len(posted) == 1 and form.get("nama") == ["Dedy"] and form.get("kota") == ["Bandung"] and "sandi" not in form, f"ordered once, and without a password: {posted}")

# ---- a voice message
b = open(VOICE, "rb").read()
mxc = my("POST", "/_matrix/media/v3/upload?filename=suara.wav", b, kind="audio/wav")["content_uri"]
say({"msgtype": "m.audio", "body": "suara.wav", "url": mxc, "info": {"mimetype": "audio/wav", "size": len(b)}, "org.matrix.msc3245.voice": {}}, "🎤", seconds=400)

st = page("model") if signed_in else {}
print("\n", json.dumps({k: st.get("state", {}).get(k) for k in ("model", "device", "speeds", "no_card")}, ensure_ascii=False))
sys.exit(f"{len(problems)} problems: {problems}" if problems else 0)
