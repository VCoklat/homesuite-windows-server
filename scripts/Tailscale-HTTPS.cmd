@echo off
rem Gives every HomeSuite app an https address with a real certificate through Tailscale:
rem https://<this-pc>.<tailnet>.ts.net:<port>. Devices on your tailnet then need no HomeSuite certificate.
rem First, once, in https://login.tailscale.com/admin/dns: turn on MagicDNS and HTTPS Certificates.
rem Run it again after changing ports in homesuite.env. "Tailscale-HTTPS.cmd off" removes it all.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Tailscale-HTTPS.ps1" %*
pause
