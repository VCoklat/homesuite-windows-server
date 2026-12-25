# Called by Tailscale-HTTPS.cmd: one "tailscale serve" per HomeSuite app, on the same port number.
param([string]$mode = "on")
$dir = Split-Path -Parent $PSCommandPath
$envFile = Join-Path $dir "homesuite.env"
function Get-EnvValue($name, $default) {
    if (Test-Path $envFile) {
        $l = Get-Content $envFile | Where-Object { $_ -match "^\s*$name\s*=" } | Select-Object -Last 1
        if ($l -and $l -match '=\s*(\S+)') { return $Matches[1] }
    }
    return $default
}
$ts = (Get-Command tailscale -ErrorAction SilentlyContinue).Source
if (-not $ts) { $ts = "$env:ProgramFiles\Tailscale\tailscale.exe" }
if (-not (Test-Path $ts)) { Write-Host "Tailscale is not installed: https://tailscale.com/download/windows"; exit 1 }
if ($mode -eq "off") { & $ts serve reset; Write-Host "Tailscale serve removed."; exit 0 }

$tube = Get-EnvValue "TUBEHAUS_SITE" ":8080"
$tubePort = if ($tube -match ':(\d+)/?$') { [int]$Matches[1] } else { 8080 }
# the https apps (HomeSuite's own certificate, so "https+insecure") and the plain http ones
$https = @("CHAT_PORT=9401", "OFFICE_PORT=9402", "PDF_PORT=9403", "SEARCH_PORT=9404",
           "PLAYER_PORT=9406", "GAME_PORT=9407", "PORTAL_HTTPS_PORT=9408")
$http = @("PORTAL_PORT=9400", "REDLIB_PORT=8484", "RSS_PORT=7070", "FILES_PORT=8585", "MANGA_PORT=4567")
foreach ($e in $https) {
    $k, $d = $e -split "="; $p = [int](Get-EnvValue $k $d)
    & $ts serve --bg "--https=$p" "https+insecure://localhost:$p" | Out-Null
    Write-Host "https :$p  ($k)"
}
foreach ($e in $http + @("TUBEHAUS=$tubePort")) {
    $k, $d = $e -split "="; $p = [int](Get-EnvValue $k $d)
    & $ts serve --bg "--https=$p" "http://localhost:$p" | Out-Null
    Write-Host "https :$p  ($k)"
}
$name = (& $ts status --json | ConvertFrom-Json).Self.DNSName.TrimEnd(".")
Write-Host ""
Write-Host "Done. Open https://${name}:9400 (start page), https://${name}:9401 (Chat), ..."
Write-Host "The first visit of each port takes a few seconds while Tailscale gets the certificate."
