@echo off
rem Downloads only the parts that changed in the newest release. Close HomeSuite first. Data is not touched.
cd /d "%~dp0"
HomeSuite-Server.exe --update
pause
