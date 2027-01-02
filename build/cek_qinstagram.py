"""Can Instagram's messages be received by a library in Rust by now? Looks at the newest qinstagram on crates.io: in 0.1.1
the part that receives them (src/realtime) only says NotImplemented. Until it is there, Instagram stays with mautrix-meta
(AGENTS.md). Never fails a build: it only tells."""
import io, json, os, re, sys, tarfile, urllib.request


def get(url):
    return urllib.request.urlopen(urllib.request.Request(url, headers={"user-agent": "homesuite-build (github.com/VCoklat)"}), timeout=30).read()


def look(blob):
    """the files of the part that receives, and how often each says that it is not there yet"""
    with tarfile.open(fileobj=io.BytesIO(blob), mode="r:gz") as t:
        texts = {m.name.split("/", 1)[1]: t.extractfile(m).read().decode("utf-8", "replace") for m in t if m.isfile() and "/src/realtime/" in m.name}
    return {n: len(re.findall(r"NotImplemented|\btodo!|\bunimplemented!", x)) for n, x in texts.items()}


def main():
    try:
        v = json.loads(get("https://crates.io/api/v1/crates/qinstagram"))["crate"]["max_version"]
        parts = look(get(f"https://static.crates.io/crates/qinstagram/qinstagram-{v}.crate"))
    except Exception as e:
        say = f"qinstagram tidak bisa diperiksa: {e}"
    else:
        empty = sum(parts.values())
        say = (f"qinstagram {v}: penerima pesannya masih kosong (NotImplemented {empty}x). Instagram tetap memakai mautrix-meta."
               if empty or not parts else
               f"qinstagram {v}: penerima pesannya SUDAH TERISI. Periksa dan coba di cabang coba-wa-rust (AGENTS.md).")
    print(f"::notice title=Instagram di Rust::{say}" if os.environ.get("GITHUB_ACTIONS") else say)


if __name__ == "__main__":
    sys.exit(main())
