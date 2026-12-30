"""python puzzle-check.py <qjs> <bun>: YouTube's own player solved the way yt-dlp does it, with both runtimes: the same
answer, and how long each takes (first with the player anew, then with what yt-dlp keeps of it)."""
import json, re, subprocess, sys, tempfile, time, urllib.request
import yt_dlp_ejs.yt.solver as solver


def get(url):
    r = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
    return urllib.request.urlopen(r, timeout=60).read().decode()


pid = re.search(r"player\\?/([0-9a-f]{8})", get("https://www.youtube.com/iframe_api")).group(1)
player = get(f"https://www.youtube.com/s/player/{pid}/player_ias.vflset/en_US/base.js")
print("player", pid, len(player) // 1024, "KB")
ASK = [{"type": "n", "challenges": ["ZdZIqFPQK-Ty8wId"]}, {"type": "sig", "challenges": ["".join(map(chr, range(48, 122)))]}]


def solve(runtime, data):
    code = f"""{solver.lib()}
function require(name) {{ const r = (lib?.lib ?? lib)[name]; if (!r) throw `Missing library: ${{name}}`; return r; }}
if (typeof structuredClone !== "function") {{ function structuredClone(x) {{ return JSON.parse(JSON.stringify(x)); }} }}
{solver.core()}
console.log(JSON.stringify(jsc.default({json.dumps(data)})));"""
    with tempfile.NamedTemporaryFile("w", suffix=".js", delete=False, encoding="utf-8") as f:
        f.write(code)
    cmd = [runtime, "--script", f.name] if "qjs" in runtime else [runtime, "run", f.name]
    t = time.time()
    p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", timeout=600)
    if p.returncode:
        sys.exit(f"{runtime}: {p.stderr[-800:]}")
    return json.loads(p.stdout), time.time() - t


said = []
for rt in sys.argv[1:3]:
    first, a = solve(rt, {"type": "player", "player": player, "requests": ASK, "output_preprocessed": True})
    again, b = min((solve(rt, {"type": "preprocessed", "preprocessed_player": first["preprocessed_player"], "requests": ASK}) for _ in range(3)), key=lambda x: x[1])
    print(f"{rt}: {a:.2f} s anew, {b:.2f} s after that")
    if any(r["type"] == "error" for r in again["responses"]):
        sys.exit(f"{rt}: not solved: {str(again)[:400]}")
    said.append(again["responses"])
if said[0] != said[1]:
    sys.exit("the two do not say the same")
print("PUZZLES OK, the same answers")
