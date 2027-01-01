"""Questions that people wrote in Indonesian, and the pages that answer them, for `found_by_meaning` in papers.rs.
python3 soal.py <folder>"""
import json, sys, time, urllib.request as u
import pyarrow.parquet as pq
HF, to = "https://huggingface.co/", sys.argv[1]
def get(path):
    for i in range(4):
        try: return u.urlopen(u.Request(HF + path, headers={"user-agent": "HomeSuite"}), timeout=120).read()
        except Exception:
            if i == 3: raise
            time.sleep(5)
def keep(name, pages, asked):
    json.dump({"pages": pages, "asked": asked}, open(f"{to}/soal-{name}.json", "w"), ensure_ascii=False); print(name, len(pages), "pages", len(asked), "questions")
repo, seen, tydi = "google-research-datasets/tydiqa", {}, []
for p in json.loads(get(f"api/datasets/{repo}/tree/main?recursive=true")):
    if "secondary_task/validation" in p["path"]:
        open("t.parquet", "wb").write(get(f"datasets/{repo}/resolve/main/{p['path']}"))
        tydi += [[x["question"], seen.setdefault(x["context"], len(seen))] for x in pq.read_table("t.parquet").to_pylist() if x["id"].startswith("indonesian")]
keep("tydi", list(seen), tydi)
def belebele(l):
    return {(x["link"], x["question_number"]): x for x in map(json.loads, get(f"datasets/facebook/belebele/resolve/main/data/{l}.jsonl").decode().splitlines())}
a, b = belebele("ind_Latn"), belebele("eng_Latn")
both = [k for k in a if k in b]; of_a, of_b, qa, qb = {}, {}, [], []
for k in both:
    qa.append([a[k]["question"], of_a.setdefault(a[k]["flores_passage"], len(of_a))]); qb.append([a[k]["question"], of_b.setdefault(b[k]["flores_passage"], len(of_b))])
keep("bele-id", list(of_a), qa)
keep("bele-campur", list(of_a) + list(of_b), qa)   # the same in English lies beside it
keep("bele-en", list(of_b) + list(seen), qb)                          # the answer is in English, other pages in Indonesian
