@echo off
rem A backup for another PC, also for Linux: like Backup.cmd, and with the passwords of your mail accounts, which
rem otherwise only this PC can read. Copy the folder to the new PC and drag it onto Restore.cmd there. Whoever
rem has this folder can read your chats and mail: delete it when you have moved.
cd /d "%~dp0"
HomeSuite-Server.exe --backup-pindah
pause
