@echo off
rem Makes this PC trust HomeSuite's local https certificate (so Chrome/Edge show no warning and
rem the apps can be installed). Needs administrator rights; it asks for them.
setlocal
cd /d "%~dp0"
net session >nul 2>&1
if %errorlevel% neq 0 (
  powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
  exit /b
)
set CERT=%~dp0data\caddy\pki\authorities\local\root.crt
if not exist "%CERT%" (
  echo Start HomeSuite-Server.exe once first: it creates the certificate.
  pause
  exit /b 1
)
certutil -addstore -f Root "%CERT%"
echo.
echo Done. Restart the browser, then open the apps from http://localhost:9400
pause
