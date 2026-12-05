#!/usr/bin/env python3
"""Lets the RSS reader (yarr, port 7070) show Redlib pages inline ("Inline webpage" view).

Redlib forbids being framed (X-Frame-Options: DENY, frame-ancestors 'none'). Here framing is allowed
from any http(s) page: Safari does not match host wildcards with ports (http://*:7070), and the
reader may be opened at any address or port.
Usage: patch_redlib.py <redlib source folder>
"""
import os, sys

FIXES = [
    ('\t\t"X-Frame-Options" => "DENY",\n', '', 1),
    ("frame-ancestors 'none';", "frame-ancestors 'self' http: https:;", 1),
]

path = os.path.join(sys.argv[1], "src", "main.rs")
with open(path, encoding="utf-8", newline="") as f:
    src = f.read().replace("\r\n", "\n")
for old, new, count in FIXES:
    n = src.count(old)
    if n != count:
        sys.exit(f"{path}: expected {count} of {old.strip()!r}, found {n}; Redlib changed, update build/patch_redlib.py")
    src = src.replace(old, new)
    print(f"{path}: patched {old.strip()[:60]}")
with open(path, "w", encoding="utf-8", newline="") as f:
    f.write(src)
