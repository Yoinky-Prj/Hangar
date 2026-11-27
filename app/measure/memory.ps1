# Launches an app fresh, times the first frame showing the blue Add project button, and sums
# working set / private bytes over the app and all its child processes (e.g. WebView2) at 3 s
# and 10 s. Closes it with WM_CLOSE afterwards. Run once per exe; -Runs repeats.
param([Parameter(Mandatory)][string]$Exe, [int]$Runs = 3, [string]$Renderer = "")
. "$PSScriptRoot\win.ps1"
if ($Renderer) { $env:HANGAR_RENDERER = $Renderer } else { Remove-Item Env:HANGAR_RENDERER -ErrorAction SilentlyContinue }

function Tree([int]$root) {
  $all = Get-CimInstance Win32_Process
  $ids = @($root); $added = $true
  while ($added) {
    $added = $false
    foreach ($p in $all) { if ($ids -contains $p.ParentProcessId -and -not ($ids -contains $p.ProcessId)) { $ids += $p.ProcessId; $added = $true } }
  }
  $procs = $ids | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue } | Where-Object { $_ }
  [pscustomobject]@{
    N = $procs.Count
    WS = ($procs | Measure-Object WorkingSet64 -Sum).Sum / 1MB
    Priv = ($procs | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB
    Ids = $ids
  }
}

for ($n = 1; $n -le $Runs; $n++) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process $Exe -PassThru
  $first = $null
  while ($sw.ElapsedMilliseconds -lt 15000 -and -not $first) {
    $h = [W]::Find([uint32]$p.Id)
    if ($h -ne [IntPtr]::Zero) {
      $r = New-Object W+R; [void][W]::GetWindowRect($h, [ref]$r); $v = Vis $h
      if (($r.Rt - $r.L) -ge 200 -and ($r.B - $r.T) -ge 120 -and $v.L -ge $r.L -and $v.T -ge $r.T) {
        $bmp = New-Object System.Drawing.Bitmap ($r.Rt - $r.L), ($r.B - $r.T)
        $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc(); [void][W]::PrintWindow($h, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose()
        try { $c = $bmp.GetPixel(($v.L - $r.L) + 130, ($v.T - $r.T) + 56) } catch { $c = [System.Drawing.Color]::Black }
        $bmp.Dispose()
        if ($c.B -gt 190 -and $c.R -lt 120 -and $c.G -gt 80 -and $c.G -lt 190) { $first = $sw.ElapsedMilliseconds }
      }
    }
    if (-not $first) { Start-Sleep -Milliseconds 10 }
  }
  while ($sw.ElapsedMilliseconds -lt 3000) { Start-Sleep -Milliseconds 20 }
  $t3 = Tree $p.Id
  while ($sw.ElapsedMilliseconds -lt 10000) { Start-Sleep -Milliseconds 50 }
  $t10 = Tree $p.Id
  "run {0}: first frame {1} ms | 3 s: {2} proc, WS {3:N1} MB, private {4:N1} MB | 10 s: {5} proc, WS {6:N1} MB, private {7:N1} MB" -f $n, $first, $t3.N, $t3.WS, $t3.Priv, $t10.N, $t10.WS, $t10.Priv
  [void]$p.CloseMainWindow()
  $deadline = [Diagnostics.Stopwatch]::StartNew()
  while ($deadline.ElapsedMilliseconds -lt 15000 -and ($t10.Ids | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue })) { Start-Sleep -Milliseconds 200 }
  $left = $t10.Ids | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }
  if ($left) { "  still running after close: $($left.Count) process(es); stopping"; $left | Stop-Process -ErrorAction SilentlyContinue }
  Start-Sleep -Seconds 2
}
