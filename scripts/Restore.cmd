@echo off
rem Puts a backup back, or takes over the data of another HomeSuite folder (also of an older version). Close
rem HomeSuite first. The current data folder is kept as data.before-restore-...
rem Double-click it to pick from what is on this PC, or drag a backup or a HomeSuite folder onto this file.
rem Another HomeSuite folder stays as it is; a backup on the same drive is moved into place.
setlocal
cd /d "%~dp0"
set "SRC=%~1"
if "%SRC%"=="" set "SRC=pick"
HomeSuite-Server.exe --restore "%SRC%"
pause
