#!/bin/sh
# A backup for another computer, also for Windows: with the passwords of your mail accounts. Copy the folder there
# and give it to restore.sh (Windows: drag it onto Restore.cmd). Delete it when you have moved.
cd "$(dirname "$0")" && exec ./HomeSuite-Server --backup-pindah
