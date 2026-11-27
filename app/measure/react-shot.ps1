# Full-resolution capture of the React kit page (react-kit.html) with headless Chrome (Blink, as
# WebView2; same fonts). Needs `bun run dev` serving the repo on port 1420.
#   pwsh app/measure/react-shot.ps1 -Out react-light.png [-Dark] [-Y 900] [-W 1180 -H 1000]
param([Parameter(Mandatory)][string]$Out, [switch]$Dark, [int]$Y = 0, [int]$W = 1180, [int]$H = 1000)
$ErrorActionPreference = "Stop"
$chrome = "C:\Program Files\Google\Chrome\Application\chrome.exe"
$profile = Join-Path ([System.IO.Path]::GetTempPath()) "hangar-react-shot-profile"
$q = @()
if ($Dark) { $q += "dark" }
if ($Y) { $q += "y=$Y" }
$url = "http://localhost:1420/app/measure/react-kit.html" + $(if ($q) { "?" + ($q -join "&") } else { "" })
$outFull = [System.IO.Path]::GetFullPath($Out)
# prefers-color-scheme follows Windows in Chrome; pin it (Blink: 0 = dark, 1 = light).
$scheme = if ($Dark) { "--blink-settings=preferredColorScheme=0" } else { "--blink-settings=preferredColorScheme=1" }
& $chrome --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 "--user-data-dir=$profile" "--window-size=$W,$H" --virtual-time-budget=4000 $scheme "--screenshot=$outFull" $url 2>$null | Out-Null
Start-Sleep -Milliseconds 300
"$outFull"
