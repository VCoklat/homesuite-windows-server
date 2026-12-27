#!/usr/bin/env python3
"""HomeSuite's changes to mautrix-whatsapp, applied at build time (like patch_gomuks.py): WhatsApp calls from the chat.

  hscalls/              what the chat page talks to: the call and its sound (WebRTC on the page's side)
  connector_calls.go    the bridge's own login as the line that calls
  meowcaller/           the call library (MIT, https://github.com/purpshell/meowcaller), in the version that
                        https://github.com/BERNARDO31P/mautrix-whatsapp-call fitted to the official whatsmeow

Without HOMESUITE_CALLS in its environment the bridge is exactly what it was: nothing listens, nothing is hooked in.
Each change names the exact text it replaces, so a bridge version that changed it fails loudly.
Usage: patch_whatsapp.py <mautrix-whatsapp source folder>, then: go mod tidy
"""
import os, re, shutil, sys

HERE = os.path.dirname(os.path.abspath(__file__))

FIXES = {
    "pkg/connector/connector.go": [
        ("func (wa *WhatsAppConnector) Start(ctx context.Context) error {\n",
         "func (wa *WhatsAppConnector) Start(ctx context.Context) error {\n\thscalls.Get(wa.Bridge.Log)\n"),
        ("\t\"go.mau.fi/mautrix-whatsapp/pkg/connector/wadb\"\n",
         "\t\"go.mau.fi/mautrix-whatsapp/pkg/connector/wadb\"\n\t\"go.mau.fi/mautrix-whatsapp/pkg/hscalls\"\n"),
    ],
    "pkg/connector/client.go": [
        # before the login connects: the library takes the answers to calls out of the connection
        ("\t\tw.Client.UseRetryMessageStore = wa.Config.UseWhatsAppRetryStore\n",
         "\t\tw.Client.UseRetryMessageStore = wa.Config.UseWhatsAppRetryStore\n\t\tw.attachCalls()\n"),
    ],
    "pkg/connector/handlewhatsapp.go": [
        ("\t\tConvertMessageFunc: convertCallStart,\n",
         "\t\tConvertMessageFunc: withCall(id, !group.IsEmpty(), ts),\n"),
    ],
}

GO = (1, 27, 4)

NEEDS = """
require (
	github.com/coder/websocket v1.8.15
	github.com/pion/ice/v4 v4.4.8
	github.com/pion/interceptor v0.1.51
	github.com/pion/rtcp v1.2.16
	github.com/pion/rtp v1.10.6
	github.com/pion/webrtc/v4 v4.2.26
	github.com/purpshell/meowcaller v0.0.0
	github.com/thesyncim/gopus v0.2.11
)

replace github.com/purpshell/meowcaller => ./hs-meowcaller
"""


def read(path):
    """git on Windows may have made its line ends of its own"""
    with open(path, encoding="utf-8", newline="") as f:
        return f.read().replace("\r\n", "\n")


def main(src):
    for rel, fixes in FIXES.items():
        p = os.path.join(src, *rel.split("/"))
        s = read(p)
        for old, new in fixes:
            if s.count(old) != 1:
                sys.exit(f"{rel}: expected exactly once, found {s.count(old)} times:\n{old}")
            s = s.replace(old, new)
        with open(p, "w", encoding="utf-8", newline="") as f:
            f.write(s)
        print(f"{rel}: patched")
    shutil.copytree(os.path.join(HERE, "hscalls"), os.path.join(src, "pkg", "hscalls"), dirs_exist_ok=True)
    shutil.copytree(os.path.join(HERE, "meowcaller"), os.path.join(src, "hs-meowcaller"), dirs_exist_ok=True)
    for name in ("connector_calls.go", "connector_calls_test.go"):
        shutil.copyfile(os.path.join(HERE, name), os.path.join(src, "pkg", "connector", name.replace("connector_", "hs")))
    p = os.path.join(src, "go.mod")
    s = read(p)
    # gopus asks for this version of Go
    s, n = re.subn(r"(?m)^go (\d+)\.(\d+)(?:\.(\d+))?$",
                   lambda m: "go %d.%d.%d" % max(GO, tuple(int(x or 0) for x in m.groups())), s, count=1)
    if not n:
        sys.exit("go.mod: no Go version found")
    with open(p, "w", encoding="utf-8", newline="") as f:
        f.write(s + NEEDS)
    print("go.mod: calls added")


if __name__ == "__main__":
    main(sys.argv[1])
