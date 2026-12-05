@echo off
rem Turns on the Windows feature the Android emulator needs ("Windows Hypervisor Platform").
rem Needs administrator rights (it asks for them) and a restart of the PC afterwards.
rem Virtualisation must also be on in the BIOS/UEFI (Intel VT-x or AMD-V / SVM); most PCs have it on.
setlocal
net session >nul 2>&1
if %errorlevel% neq 0 (
  powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
  exit /b
)
dism /online /enable-feature /featurename:HypervisorPlatform /all /norestart
echo.
echo Selesai. Restart PC ini, lalu buka Android dari halaman awal HomeSuite (http://localhost:9400).
echo Done. Restart this PC, then open Android from the HomeSuite start page.
pause
