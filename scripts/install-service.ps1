# Runs HomeSuite Server when Windows starts (before anyone signs in), lets other devices on the
# network reach it, and makes this PC trust its https certificate.
# Right-click > "Run with PowerShell" (it asks for administrator rights).
$ErrorActionPreference = "Stop"
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Start-Process powershell -Verb RunAs -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    exit
}
$dir = Split-Path -Parent $PSCommandPath
$exe = Join-Path $dir "HomeSuite-Server.exe"
if (-not (Test-Path $exe)) { throw "HomeSuite-Server.exe not found next to this script" }

$envFile = Join-Path $dir "homesuite.env"
function Get-EnvValue($name, $default) {
    if (Test-Path $envFile) {
        $l = Get-Content $envFile | Where-Object { $_ -match "^\s*$name\s*=" } | Select-Object -Last 1
        if ($l -and $l -match '=\s*(\S+)') { return $Matches[1] }
    }
    return $default
}
$ports = @([int](Get-EnvValue "PORTAL_PORT" "9400"), [int](Get-EnvValue "CHAT_PORT" "9401"),
           [int](Get-EnvValue "OFFICE_PORT" "9402"), [int](Get-EnvValue "PDF_PORT" "9403"),
           [int](Get-EnvValue "SEARCH_PORT" "9404"))

$action = New-ScheduledTaskAction -Execute $exe -Argument "--no-browser" -WorkingDirectory $dir
$trigger = New-ScheduledTaskTrigger -AtStartup
$principal = New-ScheduledTaskPrincipal -UserId "SYSTEM" -LogonType ServiceAccount -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
    -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1)
Register-ScheduledTask -TaskName "HomeSuite Server" -Action $action -Trigger $trigger -Principal $principal `
    -Settings $settings -Force | Out-Null

Get-NetFirewallRule -DisplayName "HomeSuite Server" -ErrorAction SilentlyContinue | Remove-NetFirewallRule
New-NetFirewallRule -DisplayName "HomeSuite Server" -Direction Inbound -Protocol TCP -LocalPort $ports -Action Allow | Out-Null

Start-ScheduledTask -TaskName "HomeSuite Server"
# trust the local certificate on this PC (made at the first start)
$cert = Join-Path $dir "data\caddy\pki\authorities\local\root.crt"
for ($i = 0; $i -lt 30 -and -not (Test-Path $cert); $i++) { Start-Sleep 1 }
if (Test-Path $cert) { certutil -addstore -f Root $cert | Out-Null; Write-Host "This PC now trusts the HomeSuite certificate." }
Write-Host "HomeSuite Server now starts with Windows (ports $($ports -join ', ')). Logs: $dir\data\logs\homesuite.log"
Read-Host "Press Enter to close"
