# Crop a region from two screenshots (React and Slint) and stack them, magnified, for a
# side-by-side check of one widget group.
#   pwsh app/measure/compare.ps1 -A react.png -AX 150 -AY 70 -B slint.png -BX 150 -BY 150 -W 720 -H 60 -Out cmp.png [-Zoom 2]
param(
  [Parameter(Mandatory)][string]$A, [int]$AX, [int]$AY,
  [Parameter(Mandatory)][string]$B, [int]$BX, [int]$BY,
  [int]$W = 600, [int]$H = 100, [int]$Zoom = 2,
  [Parameter(Mandatory)][string]$Out
)
Add-Type -AssemblyName System.Drawing
$ia = [System.Drawing.Image]::FromFile([System.IO.Path]::GetFullPath($A))
$ib = [System.Drawing.Image]::FromFile([System.IO.Path]::GetFullPath($B))
$gap = 6
$bmp = New-Object System.Drawing.Bitmap ($W * $Zoom), (2 * $H * $Zoom + $gap)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::NearestNeighbor
$g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::Half
$g.Clear([System.Drawing.Color]::Magenta)
$g.DrawImage($ia, (New-Object System.Drawing.Rectangle 0, 0, ($W * $Zoom), ($H * $Zoom)), (New-Object System.Drawing.Rectangle $AX, $AY, $W, $H), [System.Drawing.GraphicsUnit]::Pixel)
$g.DrawImage($ib, (New-Object System.Drawing.Rectangle 0, ($H * $Zoom + $gap), ($W * $Zoom), ($H * $Zoom)), (New-Object System.Drawing.Rectangle $BX, $BY, $W, $H), [System.Drawing.GraphicsUnit]::Pixel)
$g.Dispose(); $ia.Dispose(); $ib.Dispose()
$bmp.Save([System.IO.Path]::GetFullPath($Out), [System.Drawing.Imaging.ImageFormat]::Png)
"$Out (top: A, bottom: B)"
