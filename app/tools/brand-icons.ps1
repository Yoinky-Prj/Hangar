# Renders the app icon (assets/app-icon.svg) for the window chrome's brand: ui/shell/brand/app-icon-<n>.png,
# one bitmap per size and display scale (TopBar: 28 px at 100-300 %, TitleBar: 16 px at 100-300 %).
# The software renderer samples a bitmap drawn at another size (soft when enlarged, jagged when
# shrunk), and an SVG source would be rasterized again on every frame, so each scale gets its own
# pre-rendered bitmap. Headless Chrome (Skia) rasterizes the SVG at each exact size.
#   pwsh app/tools/brand-icons.ps1
param([string]$Chrome = "C:\Program Files\Google\Chrome\Application\chrome.exe")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$app = Split-Path $PSScriptRoot -Parent
$out = Join-Path $app "ui\shell\brand"
$sizes = 16, 20, 24, 28, 32, 35, 36, 40, 42, 48, 49, 56, 63, 70, 84
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("hangar-brand-" + [guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
  Copy-Item (Join-Path $app "assets\app-icon.svg") "$tmp\app-icon.svg"
  $imgs = ""; $x = 0
  foreach ($s in $sizes) { $imgs += "<img src='app-icon.svg' width='$s' height='$s' style='position:absolute;top:0;left:${x}px'>"; $x += $s + 4 }
  Set-Content "$tmp\sheet.html" "<!doctype html><html><body style='margin:0;background:transparent'>$imgs</body></html>"
  & $Chrome --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 --user-data-dir="$tmp\profile" `
    --default-background-color=00000000 --window-size="$($x),100" --screenshot="$tmp\sheet.png" "file:///$($tmp -replace '\\','/')/sheet.html" 2>$null | Out-Null
  $sheet = [System.Drawing.Bitmap]::FromFile("$tmp\sheet.png")
  $x = 0
  foreach ($s in $sizes) {
    $bmp = New-Object System.Drawing.Bitmap $s, $s, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    for ($j = 0; $j -lt $s; $j++) { for ($i = 0; $i -lt $s; $i++) { $bmp.SetPixel($i, $j, $sheet.GetPixel($x + $i, $j)) } }
    $bmp.Save((Join-Path $out "app-icon-$s.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    $x += $s + 4
  }
  $sheet.Dispose()
  "wrote $($sizes.Count) bitmaps to $out"
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
