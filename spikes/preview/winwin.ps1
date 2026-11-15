# Acts on the WSLg (RAIL) window with the given title from the Windows side, as a user would.
# WSLg appends " (<distribution>)" to the title.
param([string]$title, [string]$action, [int]$x = 0, [int]$y = 0, [string]$out = "")
Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class W {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int hh, uint f);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  public struct RECT { public int L, T, R, B; }
}
"@
$found = [IntPtr]::Zero
[W]::EnumWindows({ param($h, $l)
  $sb = New-Object System.Text.StringBuilder 256
  [void][W]::GetWindowText($h, $sb, 256)
  if ($sb.ToString().StartsWith($title + " (") -and [W]::IsWindowVisible($h)) { $script:found = $h; return $false }
  return $true }, [IntPtr]::Zero) | Out-Null
if ($found -eq [IntPtr]::Zero) { "no window"; exit 1 }
switch ($action) {
  "move" { [void][W]::SetWindowPos($found, [IntPtr]::Zero, $x, $y, 0, 0, 0x0015) }  # NOSIZE|NOZORDER|NOACTIVATE
  "size" { [void][W]::SetWindowPos($found, [IntPtr]::Zero, 0, 0, $x, $y, 0x0016) }  # NOMOVE|NOZORDER|NOACTIVATE
  # Captures the client area ($x, $y from its top-left corner, size of the X window) 25 times
  # back to back, while something else resizes the window.
  "burst" {
    Add-Type -AssemblyName System.Drawing
    $r0 = New-Object W+RECT
    [void][W]::GetWindowRect($found, [ref]$r0)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    for ($i = 1; $i -le 25; $i++) {
      $b = New-Object System.Drawing.Bitmap 1400, 900
      $g = [System.Drawing.Graphics]::FromImage($b)
      $g.CopyFromScreen($r0.L + $x, $r0.T + $y, 0, 0, $b.Size)
      $b.Save("$out-$i.png", [System.Drawing.Imaging.ImageFormat]::Png)
      $g.Dispose(); $b.Dispose()
    }
    "burst of 25 in $($sw.ElapsedMilliseconds) ms"
  }
  "minimize" { [void][W]::ShowWindow($found, 6) }
  "restore" { [void][W]::ShowWindow($found, 9) }
  "front" { [void][W]::SetForegroundWindow($found) }
}
$r = New-Object W+RECT
[void][W]::GetWindowRect($found, [ref]$r)
"hwnd=$found iconic=$([W]::IsIconic($found)) rect=$($r.L),$($r.T),$($r.R),$($r.B)"
