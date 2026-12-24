@echo off
rem Puts a backup back. Close HomeSuite first. The current data folder is kept as data.before-restore-...
rem A backup folder is moved into place, so it takes seconds. Drag a folder (or an old .zip) onto
rem this file to restore that one; double-click it to pick from the list.
setlocal
cd /d "%~dp0"
set "SRC=%~1"
if "%SRC%"=="" set "SRC=pick"
HomeSuite-Server.exe --restore "%SRC%"
pause
