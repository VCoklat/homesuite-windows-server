"""Puts Qwen3.5 4B beside our models, for the trial alone: never in a release"""
import json, urllib.request
R = "unsloth/Qwen3.5-4B-GGUF"
l = {f["path"]: f for f in json.load(urllib.request.urlopen(f"https://huggingface.co/api/models/{R}/tree/main"))}
files = "".join(f'("https://huggingface.co/{R}/resolve/main/{n}", {l[n]["size"]}, "{l[n]["lfs"]["oid"]}"),' for n in ("Qwen3.5-4B-UD-Q4_K_XL.gguf", "mmproj-F16.gguf"))
p = "launcher/src/asisten/engine.rs"
s = open(p, encoding="utf-8").read()
a = "pub static PACKS: &[Pack] = &[\n"
assert a in s
s = s.replace(a, a + f'Pack {{ id: "qwen3.5-4b", name: "Qwen3.5 4B", about: "", card: 3100, reads: 2800, ram: 0, asked: true, files: &[{files}] }},\n')
open(p, "w", encoding="utf-8").write(s)
print(files)
