# Stops HomeSuite Server from starting with Windows and removes its firewall rule. Data stays.
$ErrorActionPreference = "Stop"
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Start-Process powershell -Verb RunAs -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    exit
}
Stop-ScheduledTask -TaskName "HomeSuite Server" -ErrorAction SilentlyContinue
Unregister-ScheduledTask -TaskName "HomeSuite Server" -Confirm:$false -ErrorAction SilentlyContinue
$dir = Split-Path -Parent $PSCommandPath
# only this folder's programs (another copy of HomeSuite or TubeHaus may run the same tools)
Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($dir, [StringComparison]::OrdinalIgnoreCase) } | Stop-Process -Force
Get-NetFirewallRule -DisplayName "HomeSuite Server" -ErrorAction SilentlyContinue | Remove-NetFirewallRule
Write-Host "HomeSuite Server no longer starts with Windows. The data folder is kept."
Read-Host "Press Enter to close"
