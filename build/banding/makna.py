"""Which model finds by meaning best in Indonesian? Both as the launcher keeps them (one byte a number, a text's numbers the
plain average of its pieces'), on questions and pages that people wrote. Also: are the files that PACKS names still there?"""
import hashlib, json, re, struct, sys, time, urllib.request as u
import numpy as np
from tokenizers import Tokenizer
HF = "https://huggingface.co/"
def get(url, to=None):
    for i in range(4):
        try:
            b = u.urlopen(u.Request(url, headers={"user-agent": "HomeSuite"}), timeout=120).read()
            break
        except Exception as e:
            if i == 3: raise
            time.sleep(5)
    if to: open(to, "wb").write(b)
    return b
def files(repo):
    try: return {x["path"]: x for x in json.loads(get(f"{HF}api/models/{repo}/tree/main?recursive=true"))}
    except Exception as e: print(repo, "->", e); return {}
print("== files of the candidates")
for repo in ("minishlab/blink-multilingual-64M", "minishlab/blink-multilingual-64M-int8", "nerun/Nemotron-3.5-Bolt-E4B-MTP-Drafter-GGUF", "AtomicChat/NVIDIA-Nemotron-3.5-Bolt-E4B-GGUF", "LiquidAI/LFM3-VL-2B-GGUF"):
    try: i = json.loads(get(f"{HF}api/models/{repo}")); print(repo, i["sha"], i.get("lastModified"), [t for t in i["tags"] if "license" in t])
    except Exception as e: print(repo, e)
    for p, x in files(repo).items():
        if not p.startswith("."): print("  ", p, x["size"], (x.get("lfs") or {}).get("oid", ""))
print("== what PACKS names, and what is there now")
for url, size, sha in re.findall(r'\("(https://huggingface.co/[^"]+)", ([\d_]+), "([0-9a-f]{64})"\)', open("launcher/src/asisten/engine.rs").read()):
    repo, path = re.match(r"https://huggingface.co/([^/]+/[^/]+)/resolve/[^/]+/(.+)", url).groups()
    x = files(repo).get(path)
    print("  ", "same" if x and x["lfs"]["oid"] == sha else f"CHANGED {x and (x['size'], x['lfs']['oid'])}", path)
print("== what a graphics card reads of each (MB): all but the table of words per layer, which stays in the PC's memory")
import struct
def held(url):
    b = u.urlopen(u.Request(url, headers={"user-agent": "HomeSuite", "range": "bytes=0-49999999"}), timeout=300).read(); at = 24; one = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 4, 7: 1, 10: 8, 11: 8, 12: 8}
    nt, nk = struct.unpack_from("<QQ", b, 8); align = 32
    def s():
        nonlocal at; n, = struct.unpack_from("<Q", b, at); at += 8 + n; return b[at - n:at].decode("utf-8", "replace")
    def v(t):
        nonlocal at
        if t == 8: return s()
        if t == 9:
            k, n = struct.unpack_from("<IQ", b, at); at += 12
            if k == 8: [s() for _ in range(n)]
            else: at += one[k] * n
            return
        x = b[at:at + one[t]]; at += one[t]; return int.from_bytes(x, "little")
    for _ in range(nk): k = s(); t, = struct.unpack_from("<I", b, at); at += 4; x = v(t); align = x if k == "general.alignment" else align
    l = []
    for _ in range(nt):
        k = s(); d, = struct.unpack_from("<I", b, at); at += 4 + 8 * d; _, o = struct.unpack_from("<IQ", b, at); at += 12; l.append((o, k))
    l.sort(); return l, (at + align - 1) // align * align
for url, size, _ in re.findall(r'\("(https://huggingface.co/[^"]+)", ([\d_]+), "([0-9a-f]{64})"\)', open("launcher/src/asisten/engine.rs").read()):
    if "E4B" not in url or "mmproj" in url or "mtp" in url.lower(): continue
    try: l, start = held(url); e = [o for o, _ in l][1:] + [int(size) - start]; per = sum(b - o for (o, k), b in zip(l, e) if "per_layer_token_embd" in k); print("  ", url.split("/")[-1], round((int(size) - start) / 1e6), "in all,", round((int(size) - start - per) / 2**20), "MiB read")
    except Exception as x: print("  ", url, repr(x))
print("== which revision still has it")
for repo in sorted(set(re.findall(r"huggingface.co/([^/]+/[^/]+)/resolve/[^/]+/", open("launcher/src/asisten/engine.rs").read()))):
    want = {p: s for p, s in re.findall(rf'{re.escape(repo)}/resolve/[^/]+/([^"]+)", [\d_]+, "([0-9a-f]+)"', open("launcher/src/asisten/engine.rs").read())}
    for c in json.loads(get(f"{HF}api/models/{repo}/commits/main?limit=40")):
        try: l = {x["path"]: (x.get("lfs") or {}).get("oid") for x in json.loads(get(f"{HF}api/models/{repo}/tree/{c['id']}?recursive=true"))}
        except Exception as e: continue
        if all(l.get(p) == s for p, s in want.items()): print("  ", repo, c["id"], c["date"], c["title"]); break
    else: print("  ", repo, "no revision has all of them")
print("== texts")
def fleurs(l):
    out = {}
    for r in get(f"{HF}datasets/google/fleurs/resolve/main/data/{l}/dev.tsv").decode().splitlines():
        c = r.split("\t"); out.setdefault(c[0], c[2])
    return out
a, b = fleurs("id_id"), fleurs("en_us"); both = sorted(set(a) & set(b)); print("sentences in both languages:", len(both))
q, pages, right = [], [], []
seen = {}
import pyarrow.parquet as pq
repo = "google-research-datasets/tydiqa"
for p in json.loads(get(f"{HF}api/datasets/{repo}/tree/main?recursive=true")):
    if p["path"].endswith(".parquet"): print("  ", p["path"], p["size"])
    if "secondary_task/validation" in p["path"]:
        get(f"{HF}datasets/{repo}/resolve/main/{p['path']}", "t.parquet")
        for x in pq.read_table("t.parquet").to_pylist():
            if x["id"].startswith("indonesian"):
                n = seen.setdefault(x["context"], len(seen)); q.append(x["question"]); right.append(n)
pages = list(seen); print("questions:", len(q), "pages:", len(pages))
def model(repo):
    tok = Tokenizer.from_str(get(f"{HF}{repo}/resolve/main/tokenizer.json", "t.json").decode());
    j = json.load(open("t.json")); print(repo, "tokenizer:", j["model"]["type"], {k: v for k, v in j["model"].items() if k != "vocab"}, "\n  normalizer", json.dumps(j["normalizer"])[:900], "\n  pre", json.dumps(j["pre_tokenizer"])[:600], "\n  post", json.dumps(j["post_processor"])[:300], "\n  added", [t["content"] for t in j["added_tokens"]][:20])
    raw = get(f"{HF}{repo}/resolve/main/model.safetensors"); n = struct.unpack("<Q", raw[:8])[0]; h = json.loads(raw[8:8+n]); print("  tensors", h, "config", get(f"{HF}{repo}/resolve/main/config.json").decode()[:600])
    print("  model.safetensors", len(raw), hashlib.sha256(raw).hexdigest(), "tokenizer.json", hashlib.sha256(open("t.json", "rb").read()).hexdigest())
    e = h["embeddings"]; s, t = e["data_offsets"]; m = np.frombuffer(raw[8+n+s:8+n+t], {"F32": np.float32, "I8": np.int8}[e["dtype"]]).reshape(e["shape"]).astype(np.float32)
    if e["dtype"] == "F32":
        by = np.maximum(np.abs(m).max(1, keepdims=True), 1e-9) / 127; m = np.round(m / by) * by
    unk = {tok.token_to_id(x) for x in ("[UNK]", "<unk>", "[PAD]", "<pad>")}
    def of(l):
        out = np.zeros((len(l), 256), np.float32)
        for i, x in enumerate(l):
            w = [k for k in tok.encode(x, add_special_tokens=False).ids if k not in unk]
            if w: out[i] = m[w].sum(0)
        return out / np.maximum(np.linalg.norm(out, axis=1, keepdims=True), 1e-9)
    for x in ("Berapa ukuran eksosom pada penelitian ini?", "The extracellular vesicles crossed the blood–brain barrier (BBB) at 37 °C.", "IFNγ dan TGF-β1 meningkat 2,5× — ﬁbroblas CaCO₃ naïve", "kafé ＡＢＣ １２３ ½ ™ é", "細胞外小胞 です。", "İstanbul ΣΑΣ Straße don't a\u00adb x\u200by 😀 안녕"):
        k = tok.encode(x, add_special_tokens=False); print("REF", json.dumps([x, k.ids, k.tokens, [round(float(v), 5) for v in of([x])[0][:3]]], ensure_ascii=False))
    return of
def score(name, qv, pv, right):
    s = qv @ pv.T; r = np.array([(s[i] > s[i, g]).sum() + 1 for i, g in enumerate(right)])
    print(f"  {name}: first {np.mean(r == 1):.1%}, among five {np.mean(r <= 5):.1%}, MRR {np.mean(1 / r):.3f}")
for repo in ("minishlab/potion-multilingual-128M", "minishlab/blink-multilingual-64M", "minishlab/blink-multilingual-64M-int8"):
    of = model(repo); n = list(range(len(both)))
    A, B = of([a[k] for k in both]), of([b[k] for k in both])
    score("Indonesian sentence -> the same in English", A, B, n); score("English -> Indonesian", B, A, n)
    score("Indonesian question -> Indonesian page (TyDi QA)", of(q), of(pages), right)
