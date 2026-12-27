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
    for name, l in (("id", pi), ("en", pe), ("panjang", longs)):
        os.makedirs(f"{D}/{name}/isi")
        for n, t in enumerate(l): open(f"{D}/{name}/isi/p{n:03}.txt", "w").write(t)
        json.dump(q, open(f"{D}/{name}/tanya.json", "w"))
    print(len(q), "questions,", len(pi), "passages,", len(longs), "long documents")
    sys.exit()
def score(name, ranks):
    r = np.array([l.index(g) + 1 if g in l else 999 for l, g in zip(ranks, gold)])
    print(f"{name:44} first {np.mean(r == 1):6.1%}  in five {np.mean(r <= 5):6.1%}  mrr {np.mean(np.where(r < 999, 1 / r, 0)):.3f}", flush=True)
    return r
WAYS = ["as it is", "roots", "roots + overlap", "overlap"]
rust = {}
for name in ("id", "en"):
    print("==", "Indonesian question, passages in", name)
    for w in range(4):
        out = []
        for l in json.load(open(f"{D}/{name}/hasil{w}.json")):
            s = []
            for n, _, _ in l:
                n = int(re.sub(r"\D", "", n))
                if n not in s: s.append(n)
            out.append(s)
        rust[name, w] = out
        score("words: " + WAYS[w], out)
# in long documents: is the passage among what is handed to the model (5 pieces)?
print("== long documents: how much of the passage is within the first 5 pieces")
norm = lambda s: re.sub(r"\s+", " ", s).strip()
for w in range(4):
    whole, got, none = 0, 0, 0
    for l, g in zip(json.load(open(f"{D}/panjang/hasil{w}.json")), gold):
        text = [norm(t) for _, t, _ in l[:5]]
        parts = [x for x in re.split(r"(?<=[.!?]) ", norm(pi[g])) if len(x) > 25]
        have = np.mean([any(x[2:-2] in t for t in text) for x in parts])
        whole += have == 1; got += have; none += have == 0
    n = len(gold); print(f"words: {WAYS[w]:20} whole {whole/n:6.1%}  share {got/n:6.1%}  nothing {none/n:6.1%}")
import resource
from model2vec import StaticModel
for m in ("minishlab/potion-multilingual-128M", "777Radik/potion-multilingual-128M-int8"):
    try:
        t = time.time(); model = StaticModel.from_pretrained(m); up = time.time() - t
        unit = lambda l: (lambda v: v / (np.linalg.norm(v, axis=1, keepdims=True) + 1e-9))(np.asarray(model.encode(l), dtype=np.float32))
        t = time.time(); eq = unit(q); each = (time.time() - t) / len(q) * 1000
        print(f"=== {m}: loaded in {up:.1f} s, {each:.2f} ms a question, memory {resource.getrusage(resource.RUSAGE_SELF).ru_maxrss >> 10} MB")
        for name, l in (("id", pi), ("en", pe)):
            top = np.argsort(-(eq @ unit(l).T), axis=1)[:, :50].tolist()
            score(f"meaning, passages in {name}", top)
            for w in (0, 1):
                both = []
                for a, b in zip(rust[name, w], top):
                    s = {}
                    for x in (a, b):
                        for n, d in enumerate(x): s[d] = s.get(d, 0) + 1 / (60 + n)
                    both.append(sorted(s, key=s.get, reverse=True))
                score(f"both ({WAYS[w]}), passages in {name}", both)
    except Exception as x:
        print("===", m, "BAD", repr(x)[:500])
