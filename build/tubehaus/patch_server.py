#!/usr/bin/env python3
"""Small Windows fixes to upstream's server/tubehaus_server.py, applied at build time.

Each fix names the exact text it replaces and how often upstream has it, so a new upstream version
that changed those lines fails the build loudly instead of shipping a half-patched server.
Usage: patch_server.py <tubehaus_server.py>
"""
import os, shutil, sys

SERVER_FIXES = [
    # PATH entries are joined with ";" on Windows, not ":"
    ('os.environ.get("PATH", "") + ":/usr/local/bin"',
     'os.environ.get("PATH", "") + os.pathsep + "/usr/local/bin"', 2),
    # /var/tmp is a Linux path: use the system temp folder
    ('env("HT_DOWNLOAD_DIR", "/var/tmp/tubehaus-dl")',
     'env("HT_DOWNLOAD_DIR", os.path.join(__import__("tempfile").gettempdir(), "tubehaus-dl"))', 1),
    ('d = f"/var/tmp/tubehaus-cc-{self.vid}-{self.engine}"',
     'd = os.path.join(__import__("tempfile").gettempdir(), f"tubehaus-cc-{self.vid}-{self.engine}")', 1),
    # yt-dlp as a command line of its own (HT_YTDLP_CMD, JSON): HomeSuite runs it from the Python that
    # runs this server ("python -m yt_dlp --js-runtimes bun:..."), not as a second, self-unpacking .exe
    ('YTDLP = env("HT_YTDLP", "yt-dlp")\n',
     'YTDLP = env("HT_YTDLP", "yt-dlp")\nYTDLP_CMD = __import__("json").loads(env("HT_YTDLP_CMD", "") or "null") or [YTDLP]\n', 1),
    ('[YTDLP] + ', 'YTDLP_CMD + ', 2),
    # the SABR helper on bun: bun has no Deno.*, so a small shim (deno-shim.mjs, beside sabr.mjs) is preloaded
    ('proc = subprocess.Popen([rt, "run", "--allow-all", "--quiet", "--no-lock", os.path.join(SABR_DIR, "sabr.mjs")], env=e,',
     'proc = subprocess.Popen(([rt, "--preload", os.path.join(SABR_DIR, "deno-shim.mjs"), os.path.join(SABR_DIR, "sabr.mjs")] if "bun" in os.path.basename(rt).lower() else [rt, "run", "--allow-all", "--quiet", "--no-lock", os.path.join(SABR_DIR, "sabr.mjs")]), env=e,', 1),
]

def apply(path, fixes):
    with open(path, encoding="utf-8", newline="") as f:
        src = f.read()
    # a Windows checkout may have CRLF line endings (upstream's .gitattributes: text=auto): patch as LF, write back as found
    crlf = "\r\n" in src
    src = src.replace("\r\n", "\n")
    for old, new, count in fixes:
        n = src.count(old)
        if n == 0 and new in src:
            print(f"{path}: already patched: {new[:60]}")
            continue
        if n == 0 or (count is not None and n != count):
            sys.exit(f"{path}: expected {count or 'some'} of {old!r}, found {n}; upstream changed, update build/patch_server.py")
        src = src.replace(old, new)
        print(f"{path}: patched {n}x {old[:60]}")
    if crlf:
        src = src.replace("\n", "\r\n")
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(src)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    apply(sys.argv[1], SERVER_FIXES)
    shutil.copyfile(os.path.join(os.path.dirname(os.path.abspath(__file__)), "deno-shim.mjs"),
                    os.path.join(os.path.dirname(os.path.abspath(sys.argv[1])), "sabr", "deno-shim.mjs"))
