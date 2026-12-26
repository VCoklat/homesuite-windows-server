#!/usr/bin/env python3
"""Small Windows fixes to upstream's server (tubehaus_server.py and server/tubehaus/**/*.py), applied at build time.

Each fix names the exact text it replaces and how often upstream has it, so a new upstream version
that changed those lines fails the build loudly instead of shipping a half-patched server.
Counts are summed over every .py file of the server.
Usage: patch_server.py <tubehaus_server.py>
"""
import os, shutil, sys

SERVER_FIXES = [
    # the bundled Python on Windows looks for nothing beside the program that it runs (python3xx._pth)
    ('from tubehaus.app import main\n\nif __name__',
     'import os, sys\nsys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))\nfrom tubehaus.app import main\n\nif __name__', 1),
    # PATH entries are joined with ";" on Windows, not ":"
    ('os.environ.get("PATH", "") + ":/usr/local/bin"',
     'os.environ.get("PATH", "") + os.pathsep + "/usr/local/bin"', 3),
    # /var/tmp is a Linux path: use the system temp folder
    ('env("HT_DOWNLOAD_DIR", "/var/tmp/tubehaus-dl")',
     'env("HT_DOWNLOAD_DIR", os.path.join(__import__("tempfile").gettempdir(), "tubehaus-dl"))', 1),
    ('d = f"/var/tmp/tubehaus-cc-{self.vid}-{self.engine}"',
     'd = os.path.join(__import__("tempfile").gettempdir(), f"tubehaus-cc-{self.vid}-{self.engine}")', 1),
    # yt-dlp as a command line of its own (HT_YTDLP_CMD, JSON): HomeSuite runs it from the Python that
    # runs this server ("python -m yt_dlp --js-runtimes bun:..."), not as a second, self-unpacking .exe
    ('YTDLP = env("HT_YTDLP", "yt-dlp")\n',
     'YTDLP = env("HT_YTDLP", "yt-dlp")\nYTDLP_CMD = __import__("json").loads(env("HT_YTDLP_CMD", "") or "null") or [YTDLP]\n', 1),
    # the modules that run it
    ("PIC, YT, YTDLP, YT_PROXY\n", "PIC, YT, YTDLP, YTDLP_CMD, YT_PROXY\n", 1),
    ("SERVER_DIR, STATE, YT, YTDLP, YT_PROXY, env\n", "SERVER_DIR, STATE, YT, YTDLP, YTDLP_CMD, YT_PROXY, env\n", 1),
    ('[YTDLP] + ', 'YTDLP_CMD + ', 2),
    # the age-restricted fallback looks yt-dlp up on PATH: with HT_YTDLP_CMD it runs that command instead
    ('    if not yt:\n        return None\n    out = subprocess.run([yt] + ',
     '    if not yt and YTDLP_CMD == [YTDLP]:\n        return None\n    out = subprocess.run((YTDLP_CMD if YTDLP_CMD != [YTDLP] else [yt]) + ', 1),
    # the SABR helper on bun: bun has no Deno.*, so a small shim (deno-shim.mjs, beside sabr.mjs) is preloaded
    ('proc = subprocess.Popen([rt, "run", "--allow-all", "--quiet", "--no-lock", *small, os.path.join(SABR_DIR, "sabr.mjs")], env=e,',
     'proc = subprocess.Popen(([rt, "--preload", os.path.join(SABR_DIR, "deno-shim.mjs"), os.path.join(SABR_DIR, "sabr.mjs")] if "bun" in os.path.basename(rt).lower() else [rt, "run", "--allow-all", "--quiet", "--no-lock", *small, os.path.join(SABR_DIR, "sabr.mjs")]), env=e,', 1),
]

def apply(server, fixes):
    files = {}
    for root, _, names in os.walk(os.path.dirname(os.path.abspath(server))):
        for n in names:
            if n.endswith(".py"):
                p = os.path.join(root, n)
                with open(p, encoding="utf-8", newline="") as f:
                    src = f.read()
                # a Windows checkout may have CRLF endings: patch as LF, write back as found
                files[p] = ["\r\n" in src, src.replace("\r\n", "\n")]
    for old, new, count in fixes:
        n = sum(v[1].count(old) for v in files.values())
        if n == 0 and any(new in v[1] for v in files.values()):
            print(f"already patched: {new[:60]}")
            continue
        if n == 0 or (count is not None and n != count):
            sys.exit(f"expected {count or 'some'} of {old!r}, found {n}; upstream changed, update build/tubehaus/patch_server.py")
        for v in files.values():
            v[1] = v[1].replace(old, new)
        print(f"patched {n}x {old[:60]}")
    for p, (crlf, src) in files.items():
        with open(p, "w", encoding="utf-8", newline="") as f:
            f.write(src.replace("\n", "\r\n") if crlf else src)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    apply(sys.argv[1], SERVER_FIXES)
    shutil.copyfile(os.path.join(os.path.dirname(os.path.abspath(__file__)), "deno-shim.mjs"),
                    os.path.join(os.path.dirname(os.path.abspath(sys.argv[1])), "sabr", "deno-shim.mjs"))
