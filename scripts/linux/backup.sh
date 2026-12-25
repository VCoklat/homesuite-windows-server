#!/bin/sh
# Makes a backup of all data now, into the folder "backups" (or BACKUP_DIR in homesuite.env).
cd "$(dirname "$0")" && exec ./HomeSuite-Server --backup
