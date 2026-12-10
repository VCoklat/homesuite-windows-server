# Turns on the laptop's Wi-Fi hotspot, also when the laptop has no internet, so phones can reach
# HomeSuite at http://192.168.137.1:9400.
# Windows only offers its Mobile Hotspot on top of a network connection. Without one, a
# "Microsoft KM-TEST Loopback Adapter" (built into Windows) is added once and the hotspot is shared
# from it. Adding that adapter needs administrator rights (Hotspot.cmd asks for them); starting the
# hotspot afterwards does not.
#   Hotspot.ps1            set up if needed, then turn the hotspot on
#   Hotspot.ps1 -Off       turn it off
#   Hotspot.ps1 -Quiet     no pause at the end (used by HomeSuite-Server.exe with HOTSPOT_AUTO=1)
param([switch]$Off, [switch]$Quiet)
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path

function Get-EnvValue($name, $default) {
    $f = Join-Path $here "homesuite.env"
    if (Test-Path $f) {
        foreach ($l in Get-Content $f) {
            if ($l -match "^\s*(set\s+)?$name\s*=\s*(.*)$") {
                $v = $Matches[2].Trim().Trim('"').Trim("'")
                if ($v) { return $v }
            }
        }
    }
    return $default
}

function Wait-Op($op, [Type]$type) {
    # WinRT async calls from PowerShell 5.1
    Add-Type -AssemblyName System.Runtime.WindowsRuntime
    $m = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
        $_.Name -eq "AsTask" -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
    } | Select-Object -First 1
    $t = $m.MakeGenericMethod($type).Invoke($null, @($op))
    $t.Wait(-1) | Out-Null
    return $t.Result
}

$null = [Windows.Networking.Connectivity.NetworkInformation, Windows.Networking.Connectivity, ContentType = WindowsRuntime]
$null = [Windows.Networking.NetworkOperators.NetworkOperatorTetheringManager, Windows.Networking.NetworkOperators, ContentType = WindowsRuntime]
$null = [Windows.Networking.NetworkOperators.NetworkOperatorTetheringAccessPointConfiguration, Windows.Networking.NetworkOperators, ContentType = WindowsRuntime]

function Get-Manager {
    # the connection the hotspot is shared from: the internet one, else any (the loopback adapter)
    $p = [Windows.Networking.Connectivity.NetworkInformation]::GetInternetConnectionProfile()
    if (-not $p) {
        $p = [Windows.Networking.Connectivity.NetworkInformation]::GetConnectionProfiles() |
            Where-Object { $_.ProfileName -and $_.GetNetworkConnectivityLevel() -ne $null } |
            Sort-Object { if ($_.ProfileName -like "*Loopback*" -or $_.ProfileName -like "HomeSuite*") { 0 } else { 1 } } |
            Select-Object -First 1
    }
    if (-not $p) { return $null }
    try { return [Windows.Networking.NetworkOperators.NetworkOperatorTetheringManager]::CreateFromConnectionProfile($p) }
    catch { return $null }
}

function Add-Loopback {
    $have = Get-PnpDevice -Class Net -ErrorAction SilentlyContinue | Where-Object { $_.FriendlyName -like "*KM-TEST Loopback*" }
    if ($have) { return }
    $admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    if (-not $admin) { throw "no network connection: run Hotspot.cmd as administrator once (it adds a loopback adapter)" }
    Write-Host "Adding the Microsoft Loopback Adapter (once)..."
    Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class HsLoop {
  [StructLayout(LayoutKind.Sequential)] public struct SP_DEVINFO_DATA { public int cbSize; public Guid ClassGuid; public int DevInst; public IntPtr Reserved; }
  [DllImport("setupapi.dll", SetLastError=true)] static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid g, IntPtr h);
  [DllImport("setupapi.dll", SetLastError=true, CharSet=CharSet.Unicode)] static extern bool SetupDiCreateDeviceInfoW(IntPtr s, string name, ref Guid g, string desc, IntPtr h, int flags, ref SP_DEVINFO_DATA d);
  [DllImport("setupapi.dll", SetLastError=true, CharSet=CharSet.Unicode)] static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr s, ref SP_DEVINFO_DATA d, int prop, byte[] buf, int size);
  [DllImport("setupapi.dll", SetLastError=true)] static extern bool SetupDiCallClassInstaller(int fn, IntPtr s, ref SP_DEVINFO_DATA d);
  [DllImport("newdev.dll", SetLastError=true, CharSet=CharSet.Unicode)] static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr h, string hwid, string inf, int flags, out bool reboot);
  public static void Add(string inf) {
    Guid net = new Guid("4d36e972-e325-11ce-bfc1-08002be10318");
    IntPtr s = SetupDiCreateDeviceInfoList(ref net, IntPtr.Zero);
    SP_DEVINFO_DATA d = new SP_DEVINFO_DATA(); d.cbSize = Marshal.SizeOf(d);
    if (!SetupDiCreateDeviceInfoW(s, "Net", ref net, null, IntPtr.Zero, 1, ref d)) throw new Exception("create " + Marshal.GetLastWin32Error());
    byte[] id = System.Text.Encoding.Unicode.GetBytes("*msloop\0\0");
    if (!SetupDiSetDeviceRegistryPropertyW(s, ref d, 1, id, id.Length)) throw new Exception("hwid " + Marshal.GetLastWin32Error());
    if (!SetupDiCallClassInstaller(0x19, s, ref d)) throw new Exception("register " + Marshal.GetLastWin32Error());
    bool reboot;
    if (!UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, "*msloop", inf, 1, out reboot)) throw new Exception("driver " + Marshal.GetLastWin32Error());
  }
}
"@
    [HsLoop]::Add((Join-Path $env:windir "inf\netloop.inf"))
    Start-Sleep 5
    $a = Get-NetAdapter | Where-Object { $_.InterfaceDescription -like "*KM-TEST Loopback*" } | Select-Object -First 1
    if ($a) {
        Rename-NetAdapter -Name $a.Name -NewName "HomeSuite" -ErrorAction SilentlyContinue
        New-NetIPAddress -InterfaceAlias "HomeSuite" -IPAddress 10.254.254.1 -PrefixLength 24 -ErrorAction SilentlyContinue | Out-Null
    }
    Start-Sleep 5
}

try {
    $m = Get-Manager
    if ($Off) {
        if ($m) { $r = Wait-Op ($m.StopTetheringAsync()) ([Windows.Networking.NetworkOperators.NetworkOperatorTetheringOperationResult]); Write-Host "Hotspot off ($($r.Status))" }
    } else {
        if (-not $m) { Add-Loopback; $m = Get-Manager }
        if (-not $m) { throw "Windows offers no connection to share the hotspot from" }
        $ssid = Get-EnvValue "HOTSPOT_SSID" "HomeSuite"
        $pw = Get-EnvValue "HOTSPOT_PASSWORD" "homesuite123"
        if ($pw.Length -lt 8) { throw "HOTSPOT_PASSWORD needs at least 8 characters" }
        $c = $m.GetCurrentAccessPointConfiguration()
        if ($c.Ssid -ne $ssid -or $c.Passphrase -ne $pw) {
            $c.Ssid = $ssid; $c.Passphrase = $pw
            $t = $m.ConfigureAccessPointAsync($c)
            Add-Type -AssemblyName System.Runtime.WindowsRuntime
            $am = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq "AsTask" -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq "IAsyncAction" } | Select-Object -First 1
            $am.Invoke($null, @($t)).Wait(-1) | Out-Null
        }
        if ($m.TetheringOperationalState -ne 1) {
            $r = Wait-Op ($m.StartTetheringAsync()) ([Windows.Networking.NetworkOperators.NetworkOperatorTetheringOperationResult])
            if ($r.Status -ne 0) { throw "Windows did not start the hotspot: $($r.Status) $($r.AdditionalErrorMessage)" }
        }
        # the hotspot's network counts as "Public": without this, Windows Firewall keeps phones out
        $exe = Join-Path (Split-Path $PSScriptRoot -Parent) "HomeSuite-Server.exe"
        if (-not (Test-Path $exe)) { $exe = Join-Path $PSScriptRoot "HomeSuite-Server.exe" }
        if (-not (Get-NetFirewallRule -DisplayName "HomeSuite Server (all networks)" -ErrorAction SilentlyContinue)) {
            New-NetFirewallRule -DisplayName "HomeSuite Server (all networks)" -Direction Inbound -Program $exe -Action Allow -Profile Any | Out-Null
        }
        Write-Host "Hotspot on: Wi-Fi `"$ssid`", password `"$pw`""
        $ip = (Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -like "192.168.137.*" } | Select-Object -First 1).IPAddress
        if (-not $ip) { $ip = "192.168.137.1" }
        Write-Host "On the phone, join it and open http://${ip}:$(Get-EnvValue 'PORTAL_PORT' '9400')"
    }
} catch {
    Write-Host "Hotspot: $($_.Exception.Message)"
    if (-not $Quiet) { pause }
    exit 1
}
if (-not $Quiet) { pause }
