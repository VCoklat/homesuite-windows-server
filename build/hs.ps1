# hs.ps1 start|stop <HomeSuite folder> : for the tests. Stopping is like closing its window, or a power cut.
param([string]$What, [string]$Folder)
$ErrorActionPreference = "Stop"
$file = Join-Path (Split-Path $Folder) "pid.txt"
if ($What -eq "start") {
  (Start-Process (Join-Path $Folder "HomeSuite-Server.exe") -ArgumentList "--no-browser" -WorkingDirectory $Folder -PassThru).Id | Set-Content $file
  return
}
Start-Sleep 5
$p = Get-Process -Id (Get-Content $file)
Stop-Process -Id $p.Id -Force
$p.WaitForExit(60000) | Out-Null
for ($i = 0; $i -lt 30; $i++) {
  $left = Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$Folder\", [StringComparison]::OrdinalIgnoreCase) }
  if (-not $left) { return }
  Start-Sleep 1
}
throw "still running: $($left.Name -join ', ')"
