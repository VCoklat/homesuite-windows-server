"""python launcher/src/delta-uji.py: makes delta-uji.zip and delta-uji.txt for the test in delta.rs"""
import hashlib, io, os, sys, zipfile
here = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, os.path.join(here, "../../build"))
from deltas import delta
was = b"".join((i * 2654435761 % 2**32).to_bytes(4, "little") for i in range(60000))
now = bytearray(was); now[100000:100004] = b"HALO"; now[150000:150000] = b"something new in the middle"; now = bytes(now[:200000])
old = io.BytesIO()
with zipfile.ZipFile(old, "w") as z: z.writestr("bin/a.exe", was); z.writestr("same.txt", "as it was")
new = {"bin/a.exe": now, "neu.txt": b"new here", "same.txt": b"as it was"}
delta(old.getvalue(), list(new), new.get, os.path.join(here, "delta-uji.zip"))
h = hashlib.sha256()
for f, b in new.items(): h.update(f.encode() + b"\0" + hashlib.sha256(b).digest())
open(os.path.join(here, "delta-uji.txt"), "w").write(h.hexdigest() + "\n")
