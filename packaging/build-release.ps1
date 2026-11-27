<#
.SYNOPSIS
Packs a built hangar.exe into Hangar's three release assets, named and shaped
as the Tauri release workflow makes them today:

  Hangar_X.Y.Z_x64-setup.exe     the installer (installer.nsi); installed copies update from it
  Hangar_X.Y.Z_x64-portable.exe  the exe itself
  latest.json                    what installed copies read to find updates

.DESCRIPTION
makensis is looked for in this order: -Makensis, $env:MAKENSIS, the copy
Tauri's bundler downloaded (%LOCALAPPDATA%\tauri\NSIS), PATH, Program Files.
Stock NSIS 3 is enough; no plugins are needed.

The exe must report the same version, or installed copies would keep being
offered the update they just installed: if it has a version resource that
says otherwise, this stops.

-ProductName, -Publisher, -Identifier and -StartMenuFolder exist for test
builds that must not touch the real install (see test/test-installer.ps1).

.EXAMPLE
pwsh packaging/build-release.ps1 -Exe app/target/release/hangar.exe -Version 1.2.3
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Version,
    [string] $OutDir = (Join-Path $PSScriptRoot 'out'),
    # The release the assets are attached to; latest.json's url points into it.
    [string] $Tag = "v$Version",
    [string] $Repository = $(if ($env:GITHUB_REPOSITORY) { $env:GITHUB_REPOSITORY } else { 'Yoinky-Prj/Hangar' }),
    # Where the installer is downloaded from, if not that release (local tests).
    [string] $DownloadBaseUrl,
    [string] $Notes = '',
    [string] $PublishedAt = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ"),
    [string] $Icon,
    [string] $Makensis,
    [string] $ProductName = 'Hangar',
    [string] $Publisher = 'Yoinky-Prj',
    [string] $Identifier = 'io.hangar.desktop',
    [string] $StartMenuFolder = $ProductName
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "The version must look like 1.2.3 (got '$Version')." }
$Exe = (Resolve-Path -LiteralPath $Exe).Path

# Same check the release workflow makes for Tauri, which sets the version from the tag.
$exeVersion = (Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion
if ($exeVersion) {
    if ($exeVersion -notmatch "^$([regex]::Escape($Version))(\.0)?([+-].*)?$") {
        throw "$Exe says it is version $exeVersion, not $Version. Build it with the release's version."
    }
} else {
    Write-Warning "$Exe has no version resource, so its version can't be checked against $Version."
}

function Find-Makensis {
    $candidates = @(
        $Makensis
        $env:MAKENSIS
        $(if ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA 'tauri\NSIS\makensis.exe' })
        # Tauri's copy again, when `tauri build` ran from a Store-packaged app
        # (Windows Terminal from the Store, the Claude app): Windows keeps
        # what such an app writes to AppData in the package's own folder.
        $(if ($env:LOCALAPPDATA) {
            Get-ChildItem (Join-Path $env:LOCALAPPDATA 'Packages\*\LocalCache\Local\tauri\NSIS\makensis.exe') -ErrorAction Ignore |
                Select-Object -First 1 -ExpandProperty FullName
        })
        (Get-Command makensis -ErrorAction Ignore | Select-Object -First 1 -ExpandProperty Source)
        $(if (${env:ProgramFiles(x86)}) { Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' })
        $(if ($env:ProgramFiles) { Join-Path $env:ProgramFiles 'NSIS\makensis.exe' })
    )
    foreach ($c in $candidates) {
        if ($c -and (Test-Path -LiteralPath $c -PathType Leaf)) { return (Resolve-Path -LiteralPath $c).Path }
    }
    throw "makensis.exe wasn't found. Pass -Makensis or set MAKENSIS; packaging/README.md says where to get NSIS."
}
$makensisExe = Find-Makensis

if (-not $Icon) {
    $repo = Split-Path $PSScriptRoot -Parent
    $Icon = @('app\assets\app-icon.ico', 'app\icons\icon.ico', 'src-tauri\icons\icon.ico') |
        ForEach-Object { Join-Path $repo $_ } |
        Where-Object { Test-Path -LiteralPath $_ } |
        Select-Object -First 1
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$setupName = "${ProductName}_${Version}_x64-setup.exe"
$portableName = "${ProductName}_${Version}_x64-portable.exe"
$setup = Join-Path $OutDir $setupName
$portable = Join-Path $OutDir $portableName
$latest = Join-Path $OutDir 'latest.json'
Remove-Item -LiteralPath $setup, $portable, $latest -ErrorAction Ignore

$defines = [ordered]@{
    VERSION           = $Version
    MAINBINARYSRCPATH = $Exe
    OUTFILE           = $setup
    PRODUCTNAME       = $ProductName
    MANUFACTURER      = $Publisher
    BUNDLEID          = $Identifier
    STARTMENUFOLDER   = $StartMenuFolder
}
if ($Icon) { $defines.INSTALLERICON = (Resolve-Path -LiteralPath $Icon).Path }
else { Write-Warning 'No icon.ico found: the installer gets NSIS''s default icon.' }

$nsisArgs = @('-INPUTCHARSET', 'UTF8', '-OUTPUTCHARSET', 'UTF8', '-V2')
foreach ($d in $defines.GetEnumerator()) { $nsisArgs += "-D$($d.Key)=$($d.Value)" }
$nsisArgs += (Join-Path $PSScriptRoot 'installer.nsi')

# As Tauri's bundler does: an NSISDIR or NSISCONFDIR from elsewhere would
# point makensis at another NSIS's files.
$saved = @{ NSISDIR = $env:NSISDIR; NSISCONFDIR = $env:NSISCONFDIR }
try {
    Remove-Item Env:NSISDIR, Env:NSISCONFDIR -ErrorAction Ignore
    Write-Host "$makensisExe $($nsisArgs -join ' ')"
    & $makensisExe @nsisArgs
    if ($LASTEXITCODE -ne 0) { throw "makensis failed (exit code $LASTEXITCODE)." }
} finally {
    foreach ($k in $saved.Keys) { if ($null -ne $saved[$k]) { Set-Item "Env:$k" $saved[$k] } }
}
if (-not (Test-Path -LiteralPath $setup)) { throw "The installer wasn't built: $setup" }

Copy-Item -LiteralPath $Exe -Destination $portable

$base = if ($DownloadBaseUrl) { $DownloadBaseUrl.TrimEnd('/') } else { "https://github.com/$Repository/releases/download/$Tag" }
# Installed copies read this from releases/latest/download/latest.json
# (src-tauri/src/updates.rs: struct Latest).
[ordered]@{
    version  = $Version
    notes    = $Notes
    pub_date = $PublishedAt
    url      = "$base/$setupName"
    size     = (Get-Item -LiteralPath $setup).Length
} | ConvertTo-Json | Set-Content -LiteralPath $latest -Encoding utf8NoBOM

Get-Content -LiteralPath $latest | Write-Host
Get-Item -LiteralPath $setup, $portable, $latest
