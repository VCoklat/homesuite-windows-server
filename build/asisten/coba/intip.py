import json, hashlib, struct, urllib.request, urllib.error
R="minishlab/potion-multilingual-128M"
api=json.load(urllib.request.urlopen(f"https://huggingface.co/api/models/{R}?blobs=true"))
print("SHA", api["sha"], api.get("cardData",{}).get("license"))
for s in api["siblings"]: print(s["rfilename"], s.get("size"), (s.get("lfs") or {}).get("sha256"))
def get(n): return urllib.request.urlopen(f"https://huggingface.co/{R}/resolve/{api['sha']}/{n}").read()
for n in ("config.json","modules.json"):
    try: print(n, get(n).decode())
    except Exception as e: print(n, e)
t=get("tokenizer.json"); print("tokenizer sha", hashlib.sha256(t).hexdigest(), len(t))
j=json.loads(t); v=j["model"].pop("vocab")
if j.get("normalizer"): 
    s=json.dumps(j["normalizer"]); print("normalizer", s[:600], len(s))
    j["normalizer"]=None
print(json.dumps(j)[:3000]); print(type(v), len(v), (v if isinstance(v,list) else list(v.items()))[:12], (v if isinstance(v,list) else list(v.items()))[-5:])
m=get("model.safetensors"); n=struct.unpack("<Q",m[:8])[0]; print("tensors", m[8:8+n].decode()[:800], "sha", hashlib.sha256(m).hexdigest(), len(m))
from model2vec import StaticModel
s=StaticModel.from_pretrained(R)
print("unk", getattr(s,"unk_token_id",None), "normalize", s.normalize, "median", getattr(s,"median_token_length",None), s.weights is not None, s.token_mapping is not None)
import inspect; print(inspect.getsource(StaticModel.tokenize)); print(inspect.getsource(StaticModel._encode_batch)); print(inspect.getsource(StaticModel.encode)[-2500:])
T=["Berapa ukuran eksosom pada penelitian ini?","The extracellular vesicles crossed the blood–brain barrier (BBB) at 37 °C.","IFNγ dan TGF-β1 meningkat 2,5× — ﬁbroblas CaCO₃ naïve","  Dua   spasi\nbaris baru ","kafé ＡＢＣ １２３ ½ ™ é","細胞外小胞"]
for x in T:
    e=s.tokenizer.encode(x,add_special_tokens=False); v=s.encode([x])[0]
    print(json.dumps([x,e.tokens,e.ids,[round(float(a),5) for a in v[:6]]],ensure_ascii=False))
