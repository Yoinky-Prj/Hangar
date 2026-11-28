<#
.SYNOPSIS
Installs, updates and uninstalls test builds of the installer, as an
existing install would meet them, and checks what each step left behind.

.DESCRIPTION
Everything runs under a test identity (product HangarPkgTest, publisher
HangarPkgTestPub, identifier io.hangar.pkgtest) with its own registry keys,
data folders and shortcuts, never Hangar's, and the custom install folder is
under -WorkDir. Everything it installed is removed at the end, pass or fail.

A. A copy installed by Tauri's installer (the template Tauri rendered for
   Hangar, built with the test identity) in a custom folder:
   A1 Tauri installer, silent, into the custom folder
   A2 the in-app update, as hangar-core's updates.rs does it: rename the
      running hangar.exe aside, run the new setup with /S /UPDATE
   A3 the updater's fallback, /P /UPDATE /R, with the app running
   A4 a silent reinstall (/S) over it
   A5 a passive reinstall of the same version (/P), which uninstalls first
   A6 silent uninstall
B. A fresh silent install into the default folder, then uninstall.

Run it from a shell that writes to the real registry and AppData. Store-
packaged shells can be redirected to a private copy: Claude's bash tool is;
pwsh 7 from the Store writes through.

The test apps are briefly visible in A3 (Restart Manager has to close a real
window there).

.PARAMETER Payload
The hangar.exe to package (app\target\release\hangar.exe after `cargo build --release` in
app/). Every copy the installers start runs under the test identifier (HANGAR_IDENTIFIER).

.PARAMETER TauriNsisDir
The folder where `tauri build --bundles nsis` left its rendered installer.nsi
(src-tauri\target\release\nsis\x64 in a checkout from before the cut-over; see
packaging/README.md). Without it, A is skipped.
#>
[CmdletBinding()]
param(
    [string] $Payload,
    [string] $TauriNsisDir,
    [string] $Makensis,
    [string] $WorkDir = (Join-Path ([IO.Path]::GetTempPath()) 'hangar-installer-test'),
    # Only remove what an earlier run of this test left behind.
    [switch] $CleanOnly
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$Product = 'HangarPkgTest'
$Publisher = 'HangarPkgTestPub'
$Id = 'io.hangar.pkgtest'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path

# Never the real install.
if ($Product -eq 'Hangar' -or $Publisher -eq 'Yoinky-Prj' -or $Id -like 'io.hangar.desktop*') { throw 'The test identity must not be Hangar''s.' }

$UninstKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$Product"
$ManuKey = "HKCU:\Software\$Publisher"
$ProductKey = "$ManuKey\$Product"
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$AppData = Join-Path $env:APPDATA $Id
$LocalData = Join-Path $env:LOCALAPPDATA $Id
$EBWebView = Join-Path $LocalData 'EBWebView'
$StartMenuDir = Join-Path ([Environment]::GetFolderPath('Programs')) $Product
$StartMenuLnk = Join-Path $StartMenuDir "$Product.lnk"
$DesktopLnk = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) "$Product.lnk"
$DefaultDir = Join-Path $env:LOCALAPPDATA $Product
$CustomDir = Join-Path $WorkDir "apps\$Product"
foreach ($d in $CustomDir, $DefaultDir) {
    if ($d -like 'D:\Apps\Hangar*' -or $d -eq (Join-Path $env:LOCALAPPDATA 'Hangar')) { throw "Refusing to install into $d." }
}

function Stop-TestProcesses {
    Get-Process -ErrorAction Ignore |
        Where-Object { $_.Path -and ($_.Path -like "$CustomDir\*" -or $_.Path -like "$DefaultDir\*" -or $_.Path -like "$WorkDir\*") } |
        Stop-Process -Force -ErrorAction Ignore
}

function Remove-TestInstall {
    Stop-TestProcesses
    Start-Sleep -Milliseconds 300
    foreach ($k in $UninstKey, $ManuKey) { if (Test-Path $k) { Remove-Item $k -Recurse -Force } }
    Remove-ItemProperty $RunKey -Name $Product -ErrorAction Ignore
    foreach ($p in $StartMenuDir, $DesktopLnk, $AppData, $LocalData, $DefaultDir, $CustomDir) {
        if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
    }
}

function Get-TestLeftovers {
    @($UninstKey, $ManuKey, $StartMenuDir, $DesktopLnk, $AppData, $LocalData, $DefaultDir, $CustomDir) | Where-Object { Test-Path -LiteralPath $_ }
    if ($null -ne (Get-Item $RunKey).GetValue($Product)) { "$RunKey\$Product" }
}

if ($CleanOnly) { Remove-TestInstall; Write-Host 'Removed the test install.'; return }
$left = @(Get-TestLeftovers)
if ($left) { throw "An earlier run left these; run with -CleanOnly first:`n$($left -join "`n")" }

# ---------------------------------------------------------------- helpers ---

$script:failures = 0
function Check($ok, [string] $what) {
    if ([bool]$ok) { Write-Host "  ok    $what" -ForegroundColor Green }
    else { Write-Host "  FAIL  $what" -ForegroundColor Red; $script:failures++ }
}

# Runs an exe and returns its exit code (Start-Process -Wait would also wait
# for anything it starts, such as the app after /R).
function Invoke-Exe([string] $file, [string] $arguments) {
    $p = [Diagnostics.Process]::Start([Diagnostics.ProcessStartInfo]::new($file, $arguments))
    $p.WaitForExit()
    $p.ExitCode
}

function Get-Entry {
    $e = [ordered]@{}
    $k = Get-Item $UninstKey -ErrorAction Ignore
    if ($k) { foreach ($n in $k.GetValueNames()) { $e[$n] = $k.GetValue($n) } }
    $e
}

function Get-RegDefault([string] $key) {
    $k = Get-Item $key -ErrorAction Ignore
    if ($k) { $k.GetValue('') }
}

function Get-LnkTarget([string] $lnk) { (New-Object -ComObject WScript.Shell).CreateShortcut($lnk).TargetPath }
function Get-LnkAppId([string] $lnk) {
    (New-Object -ComObject Shell.Application).NameSpace((Split-Path $lnk)).ParseName((Split-Path $lnk -Leaf)).ExtendedProperty('System.AppUserModel.ID')
}

function Check-Shortcuts([string] $dir, [string] $label) {
    foreach ($lnk in $StartMenuLnk, $DesktopLnk) {
        $ok = Test-Path -LiteralPath $lnk
        Check $ok "$label shortcut $lnk exists"
        if ($ok) {
            Check ((Get-LnkTarget $lnk) -eq "$dir\hangar.exe") "  ...points at $dir\hangar.exe"
            Check ((Get-LnkAppId $lnk) -eq $Id) "  ...has AppUserModelID $Id"
        }
    }
}

function Check-Installed([string] $dir, [string] $version, [string] $exeHash) {
    $e = Get-Entry
    Check ($e['DisplayVersion'] -eq $version) "DisplayVersion $version (is $($e['DisplayVersion']))"
    Check ($e['InstallLocation'] -eq "`"$dir`"") 'InstallLocation is the install folder'
    Check ($e['UninstallString'] -eq "`"$dir\uninstall.exe`"") 'UninstallString'
    Check ((Get-RegDefault $ProductKey) -eq $dir) "HKCU\Software\$Publisher\$Product = $dir"
    Check ((Get-FileHash "$dir\hangar.exe").Hash -eq $exeHash) 'hangar.exe is the expected payload'
    Check (Test-Path "$dir\uninstall.exe") 'uninstall.exe next to it (the app''s "installed" test)'
}

# Holds EBWebView\lockfile the way a running WebView2 does: no delete sharing.
function Lock-WebView2Data {
    New-Item -ItemType Directory -Force (Join-Path $EBWebView 'Default\Cache') | Out-Null
    Set-Content (Join-Path $EBWebView 'Default\Cache\data_0') 'cache'
    [IO.File]::Open((Join-Path $EBWebView 'lockfile'), 'OpenOrCreate', 'ReadWrite', 'Read')
}

# The uninstaller copies itself to %TEMP% and returns at once; wait for the copy.
function Wait-Uninstalled([string] $dir) {
    $until = (Get-Date).AddSeconds(60)
    while ((Test-Path $UninstKey) -or (Test-Path -LiteralPath $dir)) {
        if ((Get-Date) -gt $until) { break }
        Start-Sleep -Milliseconds 250
    }
    Start-Sleep -Milliseconds 500
}

# ------------------------------------------------------------------ build ---

if (-not $Payload) { throw 'Pass -Payload: the hangar.exe to package (app\target\release\hangar.exe after cargo build --release in app/).' }
$Payload = (Resolve-Path -LiteralPath $Payload).Path
# The app takes its identity from HANGAR_IDENTIFIER: a copy an installer starts (/R, the finish
# page) inherits this, so it never uses Hangar's settings, sign-in or single-instance lock.
$env:HANGAR_IDENTIFIER = $Id
$payloadHash = (Get-FileHash $Payload).Hash

New-Item -ItemType Directory -Force $WorkDir | Out-Null
$build = Join-Path $WorkDir 'build'
if (Test-Path $build) { Remove-Item $build -Recurse -Force }
New-Item -ItemType Directory $build | Out-Null

Write-Host "Building into $build"
$common = @{ Exe = $Payload; ProductName = $Product; Publisher = $Publisher; Identifier = $Id; StartMenuFolder = $Product }
if ($Makensis) { $common.Makensis = $Makensis }
$setups = @{}
foreach ($v in '0.2.0', '0.3.0') {
    $out = Join-Path $build "slint-$v"
    & (Join-Path $repo 'packaging\build-release.ps1') @common -Version $v -OutDir $out -Notes "Test $v" -WarningAction SilentlyContinue | Out-Null
    $setups[$v] = Join-Path $out "${Product}_${v}_x64-setup.exe"
    $latest = Get-Content (Join-Path $out 'latest.json') -Raw | ConvertFrom-Json
    Check ($latest.version -eq $v -and $latest.size -eq (Get-Item $setups[$v]).Length -and
        $latest.url -eq "https://github.com/Yoinky-Prj/Hangar/releases/download/v$v/${Product}_${v}_x64-setup.exe" -and
        $latest.notes -eq "Test $v" -and $latest.pub_date) "latest.json for $v"
    Check (Test-Path (Join-Path $out "${Product}_${v}_x64-portable.exe")) "portable exe for $v"
}

# The Tauri-era hangar.exe: something that runs, without a window, until killed.
$standIn = Join-Path $build 'tauri-era\hangar.exe'
New-Item -ItemType Directory (Split-Path $standIn) | Out-Null
$cs = 'public static class P { public static void Main(string[] a) { System.Threading.Thread.Sleep(a.Length > 0 ? int.Parse(a[0]) : 120000); } }'
$ps = "Add-Type -TypeDefinition '$cs' -OutputAssembly '$standIn' -OutputType WindowsApplication"
& "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -EncodedCommand ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($ps)))
if (-not (Test-Path $standIn)) { throw 'Could not build the stand-in exe.' }
$standInHash = (Get-FileHash $standIn).Hash

$tauriSetup = $null
if ($TauriNsisDir) {
    $nsisExe = if ($Makensis) { $Makensis } else {
        @((Join-Path $env:LOCALAPPDATA 'tauri\NSIS\makensis.exe')) + @(Get-ChildItem (Join-Path $env:LOCALAPPDATA 'Packages\*\LocalCache\Local\tauri\NSIS\makensis.exe') -ErrorAction Ignore | ForEach-Object FullName) |
            Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    if (-not $nsisExe) { throw 'Tauri''s makensis.exe (with nsis_tauri_utils.dll) is needed for the Tauri installer: pass -Makensis.' }
    $tauriDir = Join-Path $build 'tauri-0.1.0'
    New-Item -ItemType Directory $tauriDir | Out-Null
    Copy-Item (Join-Path $TauriNsisDir '*.nsh') $tauriDir
    $tauriSetup = Join-Path $tauriDir "${Product}_0.1.0_x64-setup.exe"
    $icon = Join-Path $repo 'app\assets\app-icon.ico'
    $values = @{
        MANUFACTURER = $Publisher; PRODUCTNAME = $Product; BUNDLEID = $Id; STARTMENUFOLDER = $Product
        VERSION = '0.1.0'; VERSIONWITHBUILD = '0.1.0.0'; MAINBINARYSRCPATH = $standIn; OUTFILE = $tauriSetup
        INSTALLERICON = $(if (Test-Path $icon) { $icon } else { '' })
        ADDITIONALPLUGINSPATH = (Join-Path (Split-Path $nsisExe) 'Plugins\x86-unicode\additional')
    }
    $nsi = Get-Content (Join-Path $TauriNsisDir 'installer.nsi') | ForEach-Object {
        if ($_ -match '^!define (\w+) "' -and $values.ContainsKey($Matches[1])) { "!define $($Matches[1]) `"$($values[$Matches[1]])`"" }
        elseif ($_ -match '^\s*!include "(.+\\English\.nsh)"$') { "  !include `"$tauriDir\English.nsh`"" }
        else { $_ }
    }
    Set-Content (Join-Path $tauriDir 'installer.nsi') $nsi -Encoding utf8BOM
    Push-Location $tauriDir
    try { & $nsisExe -INPUTCHARSET UTF8 -OUTPUTCHARSET UTF8 -V2 installer.nsi; if ($LASTEXITCODE) { throw 'makensis failed on Tauri''s template.' } }
    finally { Pop-Location }
}

# ------------------------------------------------------------------ tests ---

$lock = $null
try {
    if ($tauriSetup) {
        Write-Host "`nA1. Tauri's installer, silent, into $CustomDir"
        Check ((Invoke-Exe $tauriSetup "/S /D=$CustomDir") -eq 0) 'exit code 0'
        Check-Installed $CustomDir '0.1.0' $standInHash
        Check-Shortcuts $CustomDir 'Tauri''s'
        $tauriEntry = Get-Entry
        $tauriUninstaller = (Get-FileHash "$CustomDir\uninstall.exe").Hash
        $menuWritten = (Get-Item $StartMenuLnk).LastWriteTimeUtc
        New-Item -ItemType Directory -Force $AppData | Out-Null
        Set-Content (Join-Path $AppData 'settings.json') '{"test":true}'
        $lock = Lock-WebView2Data

        Write-Host "`nA2. In-app update from the Tauri version (rename, /S /UPDATE), WebView2 still running"
        $exe = "$CustomDir\hangar.exe"
        $old = Start-Process $exe -ArgumentList 120000 -PassThru
        Start-Sleep -Milliseconds 500
        Rename-Item $exe 'hangar.exe.old'
        $t = [Diagnostics.Stopwatch]::StartNew()
        $code = Invoke-Exe $setups['0.2.0'] '/S /UPDATE'
        $t.Stop()
        Check ($code -eq 0) 'exit code 0 (the updater checks it)'
        Check (Test-Path $exe) 'hangar.exe is back (the updater checks it)'
        Check (-not $old.HasExited) 'the running old version was left running'
        Check ($t.Elapsed.TotalSeconds -lt 4) "no wait for WebView2 in update mode ($([int]$t.Elapsed.TotalMilliseconds) ms)"
        Check-Installed $CustomDir '0.2.0' $payloadHash
        Check ((Get-FileHash "$CustomDir\uninstall.exe").Hash -ne $tauriUninstaller) 'uninstall.exe replaced by the new one'
        $e = Get-Entry
        $names = (@($e.Keys) | Sort-Object) -join ', '
        Check ($names -eq ((@($tauriEntry.Keys) | Sort-Object) -join ', ')) "same uninstall values as Tauri's: $names"
        foreach ($n in $tauriEntry.Keys) {
            if ($n -in 'DisplayVersion', 'EstimatedSize') { continue }
            Check ("$($e[$n])" -eq "$($tauriEntry[$n])") "  $n unchanged ($($e[$n]))"
        }
        Check ((Get-Item $StartMenuLnk).LastWriteTimeUtc -eq $menuWritten) 'shortcuts left as they were'
        Check-Shortcuts $CustomDir 'kept'
        Check (Test-Path (Join-Path $EBWebView 'Default\Cache\data_0')) 'WebView2 data in use: left whole'
        Check (Test-Path (Join-Path $AppData 'settings.json')) 'settings kept'
        # The new version's part (finish_update): the old one exits, its exe goes.
        $old | Stop-Process -Force; $old.WaitForExit()
        Remove-Item "$exe.old"
        Check (-not (Test-Path "$exe.old")) 'hangar.exe.old removable once the old version exited'

        Write-Host "`nA3. Updater's fallback (/P /UPDATE /R) with the app running"
        $running = Start-Process $exe -PassThru
        Start-Sleep -Seconds 2
        Check (-not $running.HasExited) 'the 0.2.0 app is running'
        Check ((Invoke-Exe $setups['0.3.0'] '/P /UPDATE /R') -eq 0) 'exit code 0'
        Start-Sleep -Seconds 1
        Check ($running.HasExited) 'Restart Manager closed the running app'
        $restarted = @(Get-Process -ErrorAction Ignore | Where-Object { $_.Path -eq $exe })
        Check ($restarted.Count -eq 1) '/R started the new version'
        $restarted | Stop-Process -Force
        Check-Installed $CustomDir '0.3.0' $payloadHash
        Check (Test-Path (Join-Path $EBWebView 'Default\Cache\data_0')) 'WebView2 data in use: left whole'
        $lock.Dispose(); $lock = $null

        Write-Host "`nA4. Silent reinstall over it (/S, not an update), WebView2 gone, an old exe left over"
        Set-Content "$exe.old" 'left by an update'
        Remove-Item $DesktopLnk
        Check ((Invoke-Exe $setups['0.3.0'] '/S') -eq 0) 'exit code 0'
        Check-Installed $CustomDir '0.3.0' $payloadHash
        Check (-not (Test-Path "$exe.old")) 'leftover hangar.exe.old deleted'
        Check (-not (Test-Path $EBWebView)) 'WebView2 data deleted'
        Check (-not (Test-Path $LocalData)) "$LocalData deleted (it was empty)"
        Check-Shortcuts $CustomDir 're-created'
        Check (Test-Path (Join-Path $AppData 'settings.json')) 'settings kept'

        # Passive, the reinstall page reads both radio buttons as unchecked, so
        # for the same version it takes "uninstall first" (as Tauri's does):
        # the installed uninstall.exe runs in place, then the install.
        Write-Host "`nA5. Passive reinstall of the same version (/P): uninstalls first"
        # Only the uninstaller removes an autostart entry: proof that it ran.
        Set-ItemProperty $RunKey -Name $Product -Value "`"$CustomDir\hangar.exe`""
        Check ((Invoke-Exe $setups['0.3.0'] '/P') -eq 0) 'exit code 0'
        Check-Installed $CustomDir '0.3.0' $payloadHash
        Check ($null -eq (Get-Item $RunKey).GetValue($Product)) 'the installed uninstaller ran (it removed the autostart entry)'
        Check-Shortcuts $CustomDir 're-created'
        Check (Test-Path (Join-Path $AppData 'settings.json')) 'settings kept'

        Write-Host "`nA6. Silent uninstall"
        $null = Lock-WebView2Data | ForEach-Object { $_.Dispose() }  # a profile nothing uses
        Check ((Invoke-Exe "$CustomDir\uninstall.exe" '/S') -eq 0) 'exit code 0'
        Wait-Uninstalled $CustomDir
        Check (-not (Test-Path -LiteralPath $CustomDir)) 'install folder gone'
        Check (-not (Test-Path $UninstKey)) 'uninstall entry gone'
        Check (-not (Test-Path $StartMenuDir)) 'Start menu folder gone'
        Check (-not (Test-Path $DesktopLnk)) 'desktop shortcut gone'
        Check (-not (Test-Path $LocalData)) 'WebView2 data gone'
        Check (Test-Path (Join-Path $AppData 'settings.json')) 'settings kept (only "Delete the application data" removes them, as with Tauri)'
        Check ((Get-RegDefault $ProductKey) -eq $CustomDir) 'last install folder kept (as with Tauri)'
        Remove-TestInstall
    } else {
        Write-Warning 'No -TauriNsisDir: skipping the tests that start from a Tauri-installed copy.'
    }

    Write-Host "`nB1. Fresh silent install into the default folder, a WebView2 profile in use"
    $lock = Lock-WebView2Data
    $t = [Diagnostics.Stopwatch]::StartNew()
    Check ((Invoke-Exe $setups['0.2.0'] '/S') -eq 0) 'exit code 0'
    $t.Stop()
    Check-Installed $DefaultDir '0.2.0' $payloadHash
    Check-Shortcuts $DefaultDir 'new'
    Check (Test-Path (Join-Path $EBWebView 'Default\Cache\data_0')) 'WebView2 data in use: left whole'
    Check ($t.Elapsed.TotalSeconds -ge 4.5) "waited for WebView2 to let go first ($([int]$t.Elapsed.TotalMilliseconds) ms)"
    $lock.Dispose(); $lock = $null

    Write-Host "`nB2. Silent uninstall"
    Check ((Invoke-Exe "$DefaultDir\uninstall.exe" '/S') -eq 0) 'exit code 0'
    Wait-Uninstalled $DefaultDir
    Check (-not (Test-Path -LiteralPath $DefaultDir)) 'install folder gone'
    Check (-not (Test-Path $UninstKey)) 'uninstall entry gone'
    Check (-not (Test-Path $StartMenuDir) -and -not (Test-Path $DesktopLnk)) 'shortcuts gone'
    Check (-not (Test-Path $LocalData)) 'WebView2 data gone'
} finally {
    if ($lock) { $lock.Dispose() }
    Remove-TestInstall
    $left = @(Get-TestLeftovers)
    Check ($left.Count -eq 0) "nothing of the test install left$(if ($left) { ': ' + ($left -join ', ') })"
}

Write-Host ''
if ($script:failures) { Write-Host "$script:failures check(s) failed." -ForegroundColor Red; exit 1 }
Write-Host 'All checks passed.' -ForegroundColor Green
