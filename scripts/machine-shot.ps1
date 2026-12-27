# Dockio 机侧取证：把真机窗口调到指定逻辑尺寸、切页面、可选摊开确认态，然后截原图。
#
# 这是唯一会动前台窗口的脚本，只在「用户要求机侧原图」时跑：
#   & "scripts\machine-shot.ps1" -ProcessId 1234 -LogicWidth 1280 -LogicHeight 800 -Page "系统清理" -Sidebar -Name 01-cleanup-1280
# 前提：当版安装包已装好（提权安装要用户点 UAC），脚本不负责安装。
#
# 三个必须知道的点：
#   1. Tauri 窗口尺寸按逻辑像素给，脚本乘 GetDpiForWindow/96 后交给 SetWindowPos；本机 200% 缩放，1280 逻辑 = 2560 物理。
#   2. 侧栏展开/收起按钮**只认真实鼠标点击**：WebView2 里这两个按钮走 onClick，UIA InvokePattern 调了没反应（导航 Hyperlink 的 Invoke 倒是有效）。
#   3. 截图框取 DWM 扩展框（DWMWA_EXTENDED_FRAME_BOUNDS），GetWindowRect 会把阴影算进去、右边缘漏出桌面。
param(
  [Parameter(Mandatory = $true)][int]$ProcessId,
  [int]$LogicWidth = 1280,
  [int]$LogicHeight = 800,
  [string]$Page = '',
  [switch]$Sidebar,
  [switch]$Collapse,
  [switch]$Arm,
  [string]$ArmButton = '一键清理',
  [int]$Scroll = 0,
  [int]$ScrollAfter = 0,
  [string[]]$Click = @(),
  [string]$OutDir = 'E:\cargo-target\dockio\tmp\shots',
  [string]$Name = 'shot',
  [switch]$Restore
)

$ErrorActionPreference = 'Stop'
Write-Output ("machine-shot: " + $PSCommandPath)

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
if (-not ('ShotWin32' -as [type])) {
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class ShotWin32 {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, UIntPtr e);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);
}
"@
}
[ShotWin32]::SetProcessDPIAware() | Out-Null

$proc = Get-Process -Id $ProcessId -ErrorAction Stop
$hwnd = $proc.MainWindowHandle
if ($hwnd -eq [IntPtr]::Zero) { throw "进程 $ProcessId 没有主窗口" }
$scale = [ShotWin32]::GetDpiForWindow($hwnd) / 96.0
$wasZoomed = [ShotWin32]::IsZoomed($hwnd)

$before = New-Object ShotWin32+RECT
[ShotWin32]::GetWindowRect($hwnd, [ref]$before) | Out-Null
Write-Output ("进入时窗口: {0},{1} {2}x{3} | DPI 缩放 {4} | 最大化 {5}" -f $before.L, $before.T, ($before.R - $before.L), ($before.B - $before.T), $scale, $wasZoomed)

[ShotWin32]::ShowWindow($hwnd, 9) | Out-Null   # SW_RESTORE
Start-Sleep -Milliseconds 250

$pw = [int]($LogicWidth * $scale)
$ph = [int]($LogicHeight * $scale)
$SWP_NOZORDER = 0x0004
$SWP_SHOWWINDOW = 0x0040
[ShotWin32]::SetWindowPos($hwnd, [IntPtr]::Zero, 80, 80, $pw, $ph, $SWP_NOZORDER -bor $SWP_SHOWWINDOW) | Out-Null
[ShotWin32]::SetForegroundWindow($hwnd) | Out-Null
Start-Sleep -Milliseconds 700

$root = [System.Windows.Automation.AutomationElement]::RootElement
$pcond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
$win = $root.FindFirst([System.Windows.Automation.TreeScope]::Children, $pcond)
if (-not $win) { throw "UIA 找不到窗口" }

function Find-El([string]$name) {
  $c = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $name)
  return $win.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $c)
}

# 导航链接用 UIA Invoke（有效），不发鼠标
function Invoke-ByName([string]$name) {
  $el = Find-El $name
  if (-not $el) { Write-Output "  ! 未找到「$name」"; return $false }
  $pat = $null
  if ($el.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pat)) {
    $pat.Invoke(); Start-Sleep -Milliseconds 700; return $true
  }
  Write-Output "  ! 「$name」不支持 Invoke"; return $false
}

# 侧栏两态按钮、页面主按钮：必须真实点击，Invoke 不生效
# 名字后加 #n 表示同名元素里的第 n 个（1 起），用于「启用/编辑/删除」这类重复按钮
function Click-ByName([string]$name) {
  $nth = 1
  if ($name -match '^(.*)#(\d+)$') { $name = $Matches[1]; $nth = [int]$Matches[2] }
  $el = $null
  if ($nth -le 1) {
    $el = Find-El $name
  } else {
    $c = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $name)
    $list = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $c)
    if ($list.Count -ge $nth) { $el = $list[$nth - 1] }
    $name = "$name#$nth"
  }
  if (-not $el) { Write-Output "  ! 未找到「$name」"; return $false }
  $r = $el.Current.BoundingRectangle
  $cx = [int]($r.X + $r.Width / 2)
  $cy = [int]($r.Y + $r.Height / 2)
  [ShotWin32]::SetCursorPos($cx, $cy) | Out-Null
  Start-Sleep -Milliseconds 150
  [ShotWin32]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)   # LEFTDOWN
  Start-Sleep -Milliseconds 60
  [ShotWin32]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)   # LEFTUP
  Write-Output ("  click 「$name」 @ {0},{1}" -f $cx, $cy)
  Start-Sleep -Milliseconds 700
  return $true
}

if ($Sidebar) { Click-ByName '展开侧栏' | Out-Null }
if ($Collapse) { Click-ByName '收起侧栏' | Out-Null }
if ($Page) { Invoke-ByName $Page | Out-Null; Start-Sleep -Milliseconds 900 }

function Get-Frame([IntPtr]$h) {
  $r = New-Object ShotWin32+RECT
  $hr = [ShotWin32]::DwmGetWindowAttribute($h, 9, [ref]$r, 16)   # DWMWA_EXTENDED_FRAME_BOUNDS
  if ($hr -ne 0) { [ShotWin32]::GetWindowRect($h, [ref]$r) | Out-Null }
  # 高缩放下 DWM 框与真实绘制会差几像素，右/下边缘会漏出桌面图标。
  # 四周各内缩一点：切掉的是圆角与边框，肉眼看不出来，但桌面残条必须干净。
  $inset = [int]([math]::Round(5 * $scale))
  if (($r.R - $r.L) -gt 2 * $inset) { $r.L += $inset; $r.T += $inset; $r.R -= $inset; $r.B -= $inset }
  return $r
}

[IO.Directory]::CreateDirectory($OutDir) | Out-Null
$png = Join-Path $OutDir ($Name + '.png')

# 页面内滚动：真鼠标滚轮，落在窗口中心，否则 WebView2 收不到
function Scroll-By([int]$notches) {
  if ($notches -eq 0) { return }
  $frame = Get-Frame $hwnd
  $cx = [int](($frame.L + $frame.R) / 2)
  $cy = [int](($frame.T + $frame.B) / 2)
  [ShotWin32]::SetCursorPos($cx, $cy) | Out-Null
  Start-Sleep -Milliseconds 120
  $dir = if ($notches -gt 0) { [uint32]4294967176 } else { [uint32]120 }   # -120 的 uint32 表示
  for ($i = 0; $i -lt [math]::Abs($notches); $i++) {
    [ShotWin32]::mouse_event(0x0800, 0, 0, $dir, [UIntPtr]::Zero)   # MOUSEEVENTF_WHEEL
    Start-Sleep -Milliseconds 90
  }
  Start-Sleep -Milliseconds 500
  Write-Output ("  scroll {0} 格" -f $notches)
}

if ($Scroll -ne 0) { Scroll-By $Scroll }
foreach ($c in $Click) { if ($c) { Click-ByName $c | Out-Null; Start-Sleep -Milliseconds 500 } }
if ($ScrollAfter -ne 0) { Scroll-By $ScrollAfter }
if ($Arm) { Click-ByName $ArmButton | Out-Null; Start-Sleep -Milliseconds 800 }

# 截图与几何同帧：抓屏前后各取一次扩展框，一致才落盘
$ok = $false
for ($i = 1; $i -le 3; $i++) {
  $r = Get-Frame $hwnd
  $w = $r.R - $r.L; $h = $r.B - $r.T
  $bmp = New-Object System.Drawing.Bitmap($w, $h)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($r.L, $r.T, 0, 0, (New-Object System.Drawing.Size($w, $h)))
  $g.Dispose()
  $r2 = Get-Frame $hwnd
  if ($r2.L -eq $r.L -and $r2.T -eq $r.T -and ($r2.R - $r2.L) -eq $w -and ($r2.B - $r2.T) -eq $h) {
    $bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose(); $ok = $true; break
  }
  Write-Output ("  第 {0} 次抓屏时窗口几何变了，重抓" -f $i)
  $bmp.Dispose(); Start-Sleep -Milliseconds 300
}
if (-not $ok) { throw "三次都没抓到稳定几何" }

$fi = Get-Item -LiteralPath $png
Write-Output ("逻辑 {0}x{1} → 物理 {2}x{3} | 帧 {4},{5} | PNG {6:N0} B → {7}" -f $LogicWidth, $LogicHeight, $w, $h, $r.L, $r.T, $fi.Length, $png)

if ($Restore) {
  [ShotWin32]::SetWindowPos($hwnd, [IntPtr]::Zero, $before.L, $before.T, ($before.R - $before.L), ($before.B - $before.T), $SWP_NOZORDER -bor $SWP_SHOWWINDOW) | Out-Null
  if ($wasZoomed) { [ShotWin32]::ShowWindow($hwnd, 3) | Out-Null }
  Write-Output "已恢复窗口尺寸"
}
