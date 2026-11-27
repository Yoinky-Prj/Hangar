# (PowerShell variables ignore case: the handle is $hw so it never clobbers -H.)
# Launch an exe, wait for its window, optionally place it, screenshot the visible window, close it.
#   pwsh app/measure/shot.ps1 -Exe app/target/release/hangar.exe -Out shot.png [-AppArgs "--gallery"] [-W 1320 -H 820]
param(
  [Parameter(Mandatory)][string]$Exe,
  [Parameter(Mandatory)][string]$Out,
  [string]$AppArgs = "",
  [int]$W = 0, [int]$H = 0,
  [int]$Wait = 2500,
  [switch]$Keep
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\win.ps1"
$proc = if ($AppArgs) { Start-Process $Exe -ArgumentList $AppArgs -PassThru } else { Start-Process $Exe -PassThru }
$hw = [IntPtr]::Zero
# Wait for a real window (winit can briefly show a tiny one first).
for ($i = 0; $i -lt 80; $i++) {
  Start-Sleep -Milliseconds 100
  $hw = [W]::Find([uint32]$proc.Id)
  if ($hw -ne [IntPtr]::Zero) { $v = Vis $hw; if (($v.Rt - $v.L) -gt 200) { break } }
}
if ($hw -eq [IntPtr]::Zero) { Stop-Process -Id $proc.Id; throw "window not found" }
if ($W -gt 0) { Place $hw 60 60 $W $H }
Start-Sleep -Milliseconds $Wait
Shot $hw $Out
if (-not $Keep) { Stop-Process -Id $proc.Id }
