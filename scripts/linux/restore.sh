#!/bin/sh
# Puts a backup back, or takes over the data of another HomeSuite folder. Stop HomeSuite first.
#   ./restore.sh                      pick from what is on this computer
#   ./restore.sh /media/usb/HomeSuite-backup-20261225_0300-pindah
from=pick
[ -z "$1" ] || from=$(realpath "$1") || exit 1
cd "$(dirname "$0")" && exec ./HomeSuite-Server --restore "$from"
