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

