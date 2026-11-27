# Helpers for driving a window: find, place, click at visible-window coords, type, capture.
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public static class W {
 public delegate bool P(IntPtr h, IntPtr l);
 [DllImport("user32.dll")] public static extern bool EnumWindows(P p, IntPtr l);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int cx, int cy, uint f);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Rt, B; }
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
 [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out R r, int s);
 public static IntPtr Find(uint pid) { IntPtr f = IntPtr.Zero; long best = 0; EnumWindows((h,l) => { uint p; GetWindowThreadProcessId(h, out p); R r; GetWindowRect(h, out r); long a = (long)(r.Rt-r.L)*(r.B-r.T); if (p==pid && IsWindowVisible(h) && a > best) { f = h; best = a; } return true; }, IntPtr.Zero); return f; } }
"@
[void][W]::SetProcessDPIAware()
function Vis($h) { $v = New-Object W+R; [void][W]::DwmGetWindowAttribute($h, 9, [ref]$v, 16); $v }
function Click($h, $x, $y, [switch]$Double, [switch]$Right) {
  $v = Vis $h; [void][W]::SetCursorPos($v.L + $x, $v.T + $y); Start-Sleep -Milliseconds 80
  $dn = 0x0002; $up = 0x0004; if ($Right) { $dn = 0x0008; $up = 0x0010 }
  [W]::mouse_event($dn, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40; [W]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero)
  if ($Double) { Start-Sleep -Milliseconds 60; [W]::mouse_event($dn, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40; [W]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero) }
}
function Hover($h, $x, $y) { $v = Vis $h; [void][W]::SetCursorPos($v.L + $x, $v.T + $y); [W]::mouse_event(0x0001, 0, 0, 0, [UIntPtr]::Zero) }
function Keys($s) { [System.Windows.Forms.SendKeys]::SendWait($s) }
function Shot($h, $out) {
  $r = New-Object W+R; [void][W]::GetWindowRect($h, [ref]$r); $v = Vis $h
  $bmp = New-Object System.Drawing.Bitmap ($r.Rt - $r.L), ($r.B - $r.T)
  $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc(); [void][W]::PrintWindow($h, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose()
  $c = $bmp.Clone((New-Object System.Drawing.Rectangle ($v.L - $r.L), ($v.T - $r.T), ($v.Rt - $v.L), ($v.B - $v.T)), $bmp.PixelFormat)
  $c.Save($out, [System.Drawing.Imaging.ImageFormat]::Png); "$out  ($($v.Rt - $v.L) x $($v.B - $v.T))"
}
# Place so the *visible* window is at x,y with size w,h (borders: 8 left/right/bottom at 96 dpi).
function Place($h, $x, $y, $w, $hh) {
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, $x, $y, $w, $hh, 0x0004)
  $r = New-Object W+R; [void][W]::GetWindowRect($h, [ref]$r); $v = Vis $h
  $dl = $v.L - $r.L; $dt = $v.T - $r.T; $dr = $r.Rt - $v.Rt; $db = $r.B - $v.B
  [void][W]::SetWindowPos($h, [IntPtr]::Zero, $x - $dl, $y - $dt, $w + $dl + $dr, $hh + $dt + $db, 0x0004)
}
