#!/bin/sh
# HomeSuite starts with this computer, also when nobody signs in, and again if it stops.
set -e
dir=$(cd "$(dirname "$0")" && pwd)
[ "$(id -u)" != 0 ] || { echo "Jalankan sebagai pengguna biasa, bukan root / run it as yourself, not as root"; exit 1; }
unit=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
mkdir -p "$unit"
cat > "$unit/homesuite.service" <<UNIT
[Unit]
Description=HomeSuite Server

[Service]
ExecStart="$dir/HomeSuite-Server" --no-browser
WorkingDirectory=$dir
KillSignal=SIGINT
TimeoutStopSec=60
Restart=always
RestartSec=5

[Install]
WantedBy=default.target
UNIT
loginctl enable-linger "$(id -un)" || echo "Tanpa ini HomeSuite baru menyala setelah Anda masuk: sudo loginctl enable-linger $(id -un)"
systemctl --user daemon-reload
systemctl --user enable --now homesuite.service
echo "HomeSuite menyala bersama komputer ini. Log: $dir/data/logs/homesuite.log"
echo "Mematikan: systemctl --user stop homesuite    Menghapus: ./uninstall-service.sh"
