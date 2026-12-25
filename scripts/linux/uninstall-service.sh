#!/bin/sh
# HomeSuite no longer starts by itself. Data stays.
systemctl --user disable --now homesuite.service
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/homesuite.service"
systemctl --user daemon-reload
