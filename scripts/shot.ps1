param([string]$out)
# Captures only the Dpad window's own pixels (PrintWindow), never what is
# on the screen around or in front of it. No focus change, no input.
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  public struct RECT { public int L, T, R, B; }
}
"@
[W]::SetProcessDPIAware() | Out-Null
$ids = @(Get-Process dpad -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.Id })
if (-not $ids) { "no window"; return }
$script:best = [IntPtr]::Zero; $script:area = 0
[W]::EnumWindows({ param($h, $l)
  $id = [uint32]0; [W]::GetWindowThreadProcessId($h, [ref]$id) | Out-Null
  if ($ids -contains $id -and [W]::IsWindowVisible($h)) {
    $rr = New-Object W+RECT; [W]::GetWindowRect($h, [ref]$rr) | Out-Null
    $a = ($rr.R - $rr.L) * ($rr.B - $rr.T)
    if ($a -gt $script:area) { $script:area = $a; $script:best = $h }
  }
  $true }, [IntPtr]::Zero) | Out-Null
$h = $script:best
$r = New-Object W+RECT
[W]::GetWindowRect($h, [ref]$r) | Out-Null
$w = $r.R - $r.L; $hh = $r.B - $r.T
$bmp = New-Object System.Drawing.Bitmap $w, $hh
$g = [System.Drawing.Graphics]::FromImage($bmp)
$dc = $g.GetHdc()
$ok = [W]::PrintWindow($h, $dc, 2)  # PW_RENDERFULLCONTENT: works for GPU-drawn content
$g.ReleaseHdc($dc)
$bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
"window: ${w}x${hh} captured: $ok"
