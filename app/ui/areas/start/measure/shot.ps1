# Capture one scene of react-start.html with headless Chrome (Blink, as WebView2; same fonts)
# at the app's window size. Needs a dev server for the repo (bun run dev: port 1420).
#   pwsh app/ui/areas/start/measure/shot.ps1 -Scene landing -Out react.png [-Dark] [-W 1320 -H 820] [-Port 1420]
param(
  [Parameter(Mandatory)][string]$Scene,
  [Parameter(Mandatory)][string]$Out,
  [switch]$Dark,
  [int]$W = 1320, [int]$H = 820,
  [int]$Port = 1420,
  [string]$Extra = ""
)
$ErrorActionPreference = "Stop"
$chrome = "C:\Program Files\Google\Chrome\Application\chrome.exe"
$profile = Join-Path ([System.IO.Path]::GetTempPath()) "hangar-react-start-profile"
$url = "http://localhost:$Port/app/ui/areas/start/measure/react-start.html?scene=$Scene$Extra"
$outFull = [System.IO.Path]::GetFullPath($Out)
# prefers-color-scheme follows Windows in Chrome; pin it (Blink: 0 = dark, 1 = light).
$scheme = if ($Dark) { "--blink-settings=preferredColorScheme=0" } else { "--blink-settings=preferredColorScheme=1" }
& $chrome --headless=new --disable-gpu --force-device-scale-factor=1 "--user-data-dir=$profile" "--window-size=$W,$H" --virtual-time-budget=5000 $scheme "--screenshot=$outFull" $url 2>$null | Out-Null
Start-Sleep -Milliseconds 300
"$outFull"
