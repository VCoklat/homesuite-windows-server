"""How well are documents found? Belebele (Meta, CC BY-SA 4.0): 900 questions on 488 passages, the same in both languages.
python cari.py buat <dir>: the folders for the launcher's own search; python cari.py nilai <dir>: the scores, also of static
embeddings and of both together"""
import json, os, re, sys, time, urllib.request
import numpy as np
D = sys.argv[2]
def rows(l):
    u = f"https://huggingface.co/datasets/facebook/belebele/resolve/main/data/{l}.jsonl"
    return [json.loads(x) for x in urllib.request.urlopen(u).read().decode().splitlines() if x.strip()]
from collections import Counter
def by_key(l):
    key = lambda r: (r["link"], str(r["question_number"]))
    n = Counter(map(key, l))
    return {key(r): r for r in l if n[key(r)] == 1}
i, e = (by_key(rows(l)) for l in ("ind_Latn", "eng_Latn"))
keys = sorted(set(i) & set(e))
q = [i[k]["question"] for k in keys]
en, pi, pe, gold = {}, [], [], []
for k in keys:
    t = e[k]["flores_passage"]
    if t not in en:
        en[t] = len(en); pi.append(i[k]["flores_passage"]); pe.append(t)
    gold.append(en[t])
if sys.argv[1] == "buat":
    longs = ["\n\n".join(pi[n:n + 12]) for n in range(0, len(pi), 12)]
    mix = [t if n % 2 else pe[n] for n, t in enumerate(pi)]
    for name, l in (("id", pi), ("en", pe), ("campur", mix), ("panjang", longs)):
        os.makedirs(f"{D}/{name}/isi")
        for n, t in enumerate(l): open(f"{D}/{name}/isi/p{n:03}.txt", "w").write(t)
        json.dump(q, open(f"{D}/{name}/tanya.json", "w"))
    print(len(q), "questions,", len(pi), "passages,"); sys.exit()
def score(name, ranks, only=lambda g: True):
    r = np.array([l.index(g) + 1 if g in l else 999 for l, g in zip(ranks, gold) if only(g)])
    print(f"{name:44} first {np.mean(r == 1):6.1%}  in three {np.mean(r <= 3):6.1%}  in five {np.mean(r <= 5):6.1%}", flush=True)
for name in ("id", "en", "campur"):
    print("== passages:", name)
    for w in (0, 1):
        out = []
        for l in json.load(open(f"{D}/{name}/hasil{w}.json")):
            s = []
            for n, _, _ in l:
                n = int(re.sub(r"\D", "", n))
                if n not in s: s.append(n)
            out.append(s)
        W = ["words", "words + meaning"][w]
        if name == "campur":
            score(W + ", answer in Indonesian", out, lambda g: g % 2 == 1)
            score(W + ", answer in English", out, lambda g: g % 2 == 0)
        else: score(W, out)
norm = lambda s: re.sub(r"\s+", " ", s).strip()
for w in (0, 1):
    whole = 0
    for l, g in zip(json.load(open(f"{D}/panjang/hasil{w}.json")), gold):
        text = [norm(t) for _, t, _ in l[:5]]
        parts = [x for x in re.split(r"(?<=[.!?]) ", norm(pi[g])) if len(x) > 25]
        whole += all(any(x[2:-2] in t for t in text) for x in parts)
    print("long documents", w, f"whole {whole / len(gold):.1%}")

import itertools
print("== sweep")
data = {}
for name in ("id", "en", "campur"):
    nr = lambda n: int(re.sub(r"\D", "", n))
    B, S = [], []
    for l in json.load(open(f"{D}/{name}/hasil0.json")):
        s = []
        for n, _, _ in l:
            if nr(n) not in s: s.append(nr(n))
        B.append(s)
    for l in json.load(open(f"{D}/{name}/dekat.json")): S.append([(c, nr(n), e) for c, n, e in l])
    data[name] = B, S
def run(name, k, w, basis, least):
    B, S = data[name]; r = []
    for b, s, g in zip(B, S, gold):
        far = {}; i = 0
        for j, (c, n, e) in enumerate(s):
            if not e: continue
            if c >= least and n not in far: far[n] = 1 / (k + (j if basis == "all" else i))
            i += 1
        pts = {}
        eng = {n for c, n, e in s if e}
        for j, n in enumerate(b): pts[n] = (1 if n in eng else w) / (k + j)
        for n, x in far.items(): pts[n] = pts.get(n, 0) + x
        o = sorted(pts, key=pts.get, reverse=True)
        r.append(o.index(g) + 1 if g in o else 999)
    return np.array(r)
G = np.array(gold); out = []
for k, w, basis, least in itertools.product((3, 10, 30, 60), (1, 1.5, 2, 2.5), ("far", "all"), (0, .3, .4, .5)):
    a, e, c = (run(n, k, w, basis, least) for n in ("id", "en", "campur"))
    row = [np.mean(a == 1), np.mean(a <= 5), np.mean(e <= 5), np.mean(c[G % 2 == 1] == 1), np.mean(c[G % 2 == 1] <= 5), np.mean(c[G % 2 == 0] == 1), np.mean(c[G % 2 == 0] <= 5)]
    out.append((row[1] * 2 + row[4] * 2 + row[6] * 2 + row[2] + row[0] + row[3], k, w, basis, least, row))
out.sort(key=lambda x: -x[0])
print("k w basis least | id@1 id@5 | en@5 | mixed: id@1 id@5 en@1 en@5")
for o in out[:22] + [x for x in out if x[1:5] == (60, 1, "far", 0)]: print(o[1:5], " ".join(f"{x:5.1%}" for x in o[5]))
for n in data:
    c = [next((c for c, m, e in s if m == g), 0) for s, g in zip(data[n][1], gold)]
    print(n, "how near the right one is, tenths:", np.round(np.quantile(c, [.1, .25, .5, .75, .9]), 2), "nearest wrong:", np.round(np.quantile([next(c for c, m, e in s if m != g) for s, g in zip(data[n][1], gold)], [.1, .5, .9]), 2))
