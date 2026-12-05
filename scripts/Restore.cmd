@echo off
rem Puts a backup back. Close HomeSuite first. The current data folder is kept as data.before-restore-...
setlocal
cd /d "%~dp0"
set "ZIP=%~1"
if not "%ZIP%"=="" goto run
for /f "usebackq delims=" %%f in (`powershell -NoProfile -STA -Command "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = 'Pilih file backup HomeSuite'; $d.Filter = 'Backup HomeSuite (*.zip)|*.zip'; if (Test-Path backups) { $d.InitialDirectory = (Resolve-Path backups).Path }; if ($d.ShowDialog() -eq 'OK') { $d.FileName }"`) do set "ZIP=%%f"
if "%ZIP%"=="" (
  echo Tidak ada file yang dipilih.
  pause
  exit /b 1
)
:run
HomeSuite-Server.exe --restore "%ZIP%"
pause
