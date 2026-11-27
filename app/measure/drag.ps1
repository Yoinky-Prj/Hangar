# Left-edge drag of the window (out 300 px, in 400 px, then out/in 400 px fast), recorded at 60 fps.
# Places the window at 700,220 1100x650 like the main session did for the WebView2 app.
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Out, [string]$Renderer = "")
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\win.ps1"
if ($Renderer) { $env:HANGAR_RENDERER = $Renderer } else { Remove-Item Env:HANGAR_RENDERER -ErrorAction SilentlyContinue }
$proc = Start-Process $Exe -PassThru
Start-Sleep 3
$h = [W]::Find([uint32]$proc.Id)
if ($h -eq [IntPtr]::Zero) { throw "window not found" }
[void][W]::SetWindowPos($h, [IntPtr](-1), 700, 220, 1100, 650, 0x0000)   # topmost while recording
[void][W]::SetForegroundWindow($h)
Start-Sleep 1
$vis = Vis $h
"visible window: $($vis.L),$($vis.T) - $($vis.Rt),$($vis.B)"
$ff = "C:\Users\Yoink\AppData\Local\Microsoft\WinGet\Packages\Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe\ffmpeg-8.1.2-full_build\bin\ffmpeg.exe"
$rec = Start-Process $ff -ArgumentList "-v error -y -f lavfi -i ddagrab=output_idx=0:framerate=60:offset_x=250:offset_y=180:video_size=1600x740,hwdownload,format=bgra -t 5.5 -c:v libx264 -preset ultrafast -crf 18 -pix_fmt yuv420p `"$Out`"" -PassThru -WindowStyle Hidden
Start-Sleep -Milliseconds 900
$x = $vis.L - 3; $y = [int](($vis.T + $vis.B) / 2)
[void][W]::SetCursorPos($x, $y); Start-Sleep -Milliseconds 150
[W]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 120
for ($i = 1; $i -le 25; $i++) { [void][W]::SetCursorPos($x - 12 * $i, $y); [W]::mouse_event(0x0001, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 16 }
Start-Sleep -Milliseconds 200
for ($i = 1; $i -le 25; $i++) { [void][W]::SetCursorPos($x - 300 + 16 * $i, $y); [W]::mouse_event(0x0001, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 16 }
Start-Sleep -Milliseconds 200
for ($i = 1; $i -le 10; $i++) { [void][W]::SetCursorPos($x + 100 - 40 * $i, $y); [W]::mouse_event(0x0001, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 16 }
for ($i = 1; $i -le 10; $i++) { [void][W]::SetCursorPos($x - 300 + 40 * $i, $y); [W]::mouse_event(0x0001, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 16 }
[W]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
$rec.WaitForExit()
$after = Vis $h
"after drag: $($after.L),$($after.T) - $($after.Rt),$($after.B)"
Stop-Process -Id $proc.Id
"recorded: $Out"
