@echo off
rem Turns on the laptop's Wi-Fi hotspot, also without internet, so phones reach HomeSuite at
rem http://192.168.137.1:9400. Name and password: HOTSPOT_SSID and HOTSPOT_PASSWORD in homesuite.env.
rem It asks for administrator rights: the first time without any network it adds a loopback adapter.
rem "Hotspot.cmd -Off" turns it off. HOTSPOT_AUTO=1 in homesuite.env turns it on at every start.
fltmc >nul 2>&1 || (
  powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -ArgumentList '%*' -Verb RunAs"
  exit /b
)
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Hotspot.ps1" %*
