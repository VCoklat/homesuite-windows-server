@echo off
rem Makes a backup of all data now (chat and WhatsApp, manga, RSS, files settings, TubeHaus, ...).
rem The apps pause for a moment. The backup folder goes to the backups folder (or BACKUP_DIR in homesuite.env).
cd /d "%~dp0"
HomeSuite-Server.exe --backup
pause
