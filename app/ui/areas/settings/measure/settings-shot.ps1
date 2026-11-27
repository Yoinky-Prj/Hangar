# Side-by-side captures of the Settings dialog: the React one (settings-react.html, headless
# Chrome, as app/measure/react-shot.ps1) and the Slint one (a debug build, HANGAR_SETTINGS).
# Both are 1320 x 820, so the dialog sits at the same place in each.
#   pwsh settings-shot.ps1 -React -Query "tab=github&account=device" -Out r.png [-Dark] [-Port 1437]
#   pwsh settings-shot.ps1 -Slint -Exe app/target/debug/hangar.exe -Workspace <dir> -Spec "github,account" -Out s.png [-Dark]
#   pwsh settings-shot.ps1 -Tauri -Exe src-tauri/target/debug/hangar.exe -Workspace <dir> -Clicks "x,y" -Out t.png
# -Clicks "x,y;x,y" clicks (window coordinates) on the window before the capture.
param(
  [switch]$React, [switch]$Slint, [switch]$Tauri,
  [string]$Query = "", [int]$Port = 1437,
  [string]$Exe = "", [string]$Workspace = "", [string]$Spec = "github",
  [string]$Identifier = "io.hangar.desktop.slint-test",
  [string]$Clicks = "", [string]$Keys = "", [string]$After = "",
  [Parameter(Mandatory)][string]$Out, [switch]$Dark,
  [int]$W = 1320, [int]$H = 820, [int]$Wait = 2600,
  # where the window goes (other sessions' test windows sit at 60,60 and their synthetic clicks
  # would land on this one)
  [int]$X = 60, [int]$Y = 60,
  # capture what is on screen (the window must be in front) instead of PrintWindow
  [switch]$Screen
)
$ErrorActionPreference = "Stop"
$outFull = [System.IO.Path]::GetFullPath($Out)
if ($React) {
  $chrome = "C:\Program Files\Google\Chrome\Application\chrome.exe"
  $profile = Join-Path ([System.IO.Path]::GetTempPath()) "hangar-settings-shot-profile"
  $url = "http://localhost:$Port/app/ui/areas/settings/measure/settings-react.html?$Query"
  $scheme = if ($Dark) { "--blink-settings=preferredColorScheme=0" } else { "--blink-settings=preferredColorScheme=1" }
  & $chrome --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 "--user-data-dir=$profile" "--window-size=$W,$H" --virtual-time-budget=5000 $scheme "--screenshot=$outFull" $url 2>$null | Out-Null
  Start-Sleep -Milliseconds 300
  "$outFull"
  return
}
. "$PSScriptRoot\..\..\..\..\measure\win.ps1"
$env:HANGAR_SETTINGS = $Spec
$env:HANGAR_IDENTIFIER = $Identifier
$theme = if ($Dark) { "dark" } else { "light" }
# -Tauri: the real React app (its theme follows Windows); open Settings with -Clicks.
$appArgs = if ($Tauri) { @("--workspace", "`"$Workspace`"") } else { @("--theme", $theme, "--workspace", "`"$Workspace`"") }
$proc = Start-Process $Exe -ArgumentList $appArgs -PassThru
$hw = [IntPtr]::Zero
for ($i = 0; $i -lt 100; $i++) {
  Start-Sleep -Milliseconds 100
  $hw = [W]::Find([uint32]$proc.Id)
  if ($hw -ne [IntPtr]::Zero) { $v = Vis $hw; if (($v.Rt - $v.L) -gt 200) { break } }
}
if ($hw -eq [IntPtr]::Zero) { Stop-Process -Id $proc.Id; throw "window not found" }
Place $hw $X $Y $W $H
Start-Sleep -Milliseconds $Wait
[void][W]::SetForegroundWindow($hw)
if ($Clicks) {
  foreach ($c in $Clicks.Split(";")) {
    $xy = $c.Split(","); Click $hw ([int]$xy[0]) ([int]$xy[1]); Start-Sleep -Milliseconds 350
  }
}
if ($Keys) { Keys $Keys; Start-Sleep -Milliseconds 350 }
# -After "x,y;...": clicks after the keys
if ($After) {
  foreach ($c in $After.Split(";")) {
    $xy = $c.Split(","); Click $hw ([int]$xy[0]) ([int]$xy[1]); Start-Sleep -Milliseconds 350
  }
}
# park the pointer outside the dialog so nothing shows hover
Hover $hw 5 ($H - 5)
Start-Sleep -Milliseconds 400
if ($Screen) {
  $v = Vis $hw
  $bmp = New-Object System.Drawing.Bitmap ($v.Rt - $v.L), ($v.B - $v.T)
  $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($v.L, $v.T, 0, 0, $bmp.Size); $g.Dispose()
  $bmp.Save($outFull, [System.Drawing.Imaging.ImageFormat]::Png); "$outFull (screen)"
} else {
  Shot $hw $outFull
}
Stop-Process -Id $proc.Id
