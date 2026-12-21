# -----------------------------------------------------------------------------
# test_scroll_capture_all_modes_e2e.ps1 — 长截图 4 模式（纵向自动/纵向手动/横向/全向）实机 E2E 门禁 (#383)
# -----------------------------------------------------------------------------
# @t3k-e2e-id: scroll-capture-all-modes
# @t3k-e2e-tier: release
# @t3k-e2e-order: 44
# @t3k-e2e-depends: Tools3000, Tools3000Core, Plugin_Capture
# @t3k-e2e-paths: src/capture/ScrollCapture.h, src/capture/ScrollCapture.cpp, src/capture/ScrollPanCanvas.h, src/capture/ScrollCaptureOverlay.cpp, src/capture/CaptureInputCommands.cpp, scripts/test_scroll_capture_all_modes_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 纵向自动、纵向手动(回归0帧P0)、横向与带固定吸顶栏/悬浮控件干扰的2D全向长截图实机 E2E
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = ""
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 长截图全 4 模式 (纵向自动 / 纵向手动 / 横向 / 全向) 实机 E2E 门禁 " -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan

$ProjectRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $c1 = Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"
    $c2 = Join-Path $ProjectRoot "build\bin\Release\Tools3000.exe"
    if (Test-Path -LiteralPath $c1) { $ExePath = $c1 }
    elseif (Test-Path -LiteralPath $c2) { $ExePath = $c2 }
    else { throw "[ERROR] 未找到 Tools3000.exe，请先编译 Release。" }
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
Write-Host "[INFO] 待测程序: $ExePath" -ForegroundColor Gray

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

$winFormsRefs = @(
    [System.Windows.Forms.Form].Assembly.Location,
    [System.Drawing.Bitmap].Assembly.Location,
    [System.Drawing.Point].Assembly.Location,
    [System.ComponentModel.Component].Assembly.Location,
    "System.Threading.Thread"
) + ([AppDomain]::CurrentDomain.GetAssemblies() |
    Where-Object { -not $_.IsDynamic -and -not [string]::IsNullOrWhiteSpace($_.Location) -and ($_.GetName().Name -like "System.Private.Windows.*" -or $_.GetName().Name -like "System.Drawing*") } |
    ForEach-Object { $_.Location }) | Select-Object -Unique

Add-Type -ReferencedAssemblies $winFormsRefs @"
using System;
using System.Text;
using System.Drawing;
using System.Windows.Forms;
using System.Runtime.InteropServices;
using System.Threading;

public sealed class ScrollTargetCanvasForm : Form {
    public int OffsetX = 0;
    public int OffsetY = 0;
    private readonly Bitmap _doc;

    protected override bool ShowWithoutActivation { get { return true; } }

    protected override CreateParams CreateParams {
        get {
            CreateParams cp = base.CreateParams;
            cp.ExStyle |= 0x00000008; // WS_EX_TOPMOST（避免后台进程 Form.Show 触发 Foreground Lock 剥离置顶）
            return cp;
        }
    }

    public ScrollTargetCanvasForm() {
        DoubleBuffered = true;
        FormBorderStyle = FormBorderStyle.None;
        StartPosition = FormStartPosition.Manual;
        Bounds = new Rectangle(180, 120, 620, 440);
        Text = "Tools3000_ScrollTargetCanvas";

        // 构造 1600x1600 高纹理 2D 网格文档（含唯一编号色块与文字行，绝无重复纯白区）
        _doc = new Bitmap(1600, 1600);
        using (var g = Graphics.FromImage(_doc)) {
            g.Clear(Color.FromArgb(248, 250, 253));
            using (var gridPen = new Pen(Color.FromArgb(212, 220, 232), 1))
            using (var font = new Font("Consolas", 13f, FontStyle.Bold))
            using (var textBrush = new SolidBrush(Color.FromArgb(28, 34, 46))) {
                for (int y = 0; y < 1600; y += 44) g.DrawLine(gridPen, 0, y, 1600, y);
                for (int x = 0; x < 1600; x += 120) g.DrawLine(gridPen, x, 0, x, 1600);
                for (int r = 0; r < 34; r++) {
                    for (int c = 0; c < 12; c++) {
                        int px = c * 130 + 12;
                        int py = r * 44 + 8;
                        int hash = (r * 37 + c * 91) % 210;
                        using (var chip = new SolidBrush(Color.FromArgb((hash * 3) % 200 + 30, (hash * 5) % 200 + 30, (hash * 7) % 200 + 30))) {
                            g.FillRectangle(chip, px, py, 20, 24);
                        }
                        g.DrawString(string.Format("R{0:D2}C{1:D2}", r, c), font, textBrush, px + 26, py + 2);
                    }
                }
            }
        }
    }

    public void ResetScroll() {
        OffsetX = 0;
        OffsetY = 0;
        Invalidate();
        Update();
    }

    public void PanBy(int dx, int dy) {
        OffsetX = Math.Max(0, Math.Min(920, OffsetX + dx));
        OffsetY = Math.Max(0, Math.Min(1100, OffsetY + dy));
        Invalidate();
        Update();
    }

    protected override void OnMouseWheel(MouseEventArgs e) {
        base.OnMouseWheel(e);
        int step = (e.Delta < 0) ? 110 : -110;
        PanBy(0, step);
    }

    protected override void OnPaint(PaintEventArgs e) {
        var g = e.Graphics;
        g.DrawImage(_doc, new Rectangle(0, 0, Width, Height),
                    new Rectangle(OffsetX, OffsetY, Width, Height), GraphicsUnit.Pixel);
        // 真实复刻网页顶部 40px 固定吸顶栏 + 右下角固定悬浮控件（专门测试抗固定 UI 干扰能力）
        using (var navBg = new SolidBrush(Color.FromArgb(30, 35, 44)))
        using (var navFg = new SolidBrush(Color.White))
        using (var fnt = new Font("Segoe UI", 10f, FontStyle.Bold)) {
            g.FillRectangle(navBg, 0, 0, Width, 40);
            g.DrawString("FIXED STICKY HEADER · TOOLS3000 E2E", fnt, navFg, 14, 11);
        }
        using (var fabBg = new SolidBrush(Color.FromArgb(240, 244, 250)))
        using (var fabPen = new Pen(Color.FromArgb(148, 163, 184), 1))
        using (var fabFg = new SolidBrush(Color.FromArgb(30, 41, 59)))
        using (var fnt = new Font("Consolas", 11f, FontStyle.Bold)) {
            g.FillRectangle(fabBg, Width - 62, Height - 52, 50, 40);
            g.DrawRectangle(fabPen, Width - 62, Height - 52, 50, 40);
            g.DrawString("+/-", fnt, fabFg, Width - 52, Height - 41);
        }
    }

    protected override void Dispose(bool disposing) {
        if (disposing) _doc.Dispose();
        base.Dispose(disposing);
    }
}

public static class ScrollE2ENative {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT {
        public int dx, dy;
        public uint mouseData, dwFlags, time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT {
        public ushort wVk, wScan;
        public uint dwFlags, time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct INPUT {
        [FieldOffset(0)] public int type;
        [FieldOffset(8)] public MOUSEINPUT mi;
        [FieldOffset(8)] public KEYBDINPUT ki;
        [FieldOffset(32)] public long padEnd;
    }

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint modifiers, uint vk);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(System.Drawing.Point pt);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    public const uint SWP_NOACTIVATE = 0x0010;
    public const uint SWP_SHOWWINDOW = 0x0040;

    public static void EnsureTopMostNoActivate(IntPtr hwnd, int x, int y, int w, int h) {
        ShowWindow(hwnd, 4); // SW_SHOWNOACTIVATE
        SetWindowPos(hwnd, (IntPtr)(-1), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }

    public static void DragScreenRectOnOverlay(IntPtr overlayHwnd, int sx1, int sy1, int sx2, int sy2, int steps) {
        RECT r;
        int ox = 0, oy = 0;
        if (GetWindowRect(overlayHwnd, out r)) {
            ox = r.Left;
            oy = r.Top;
        }
        DragClientMouse(overlayHwnd, sx1 - ox, sy1 - oy, sx2 - ox, sy2 - oy, steps);
    }

    public const uint WM_MOUSEMOVE = 0x0200;
    public const uint WM_LBUTTONDOWN = 0x0201;
    public const uint WM_LBUTTONUP = 0x0202;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_ACCESSIBILITY_INVOKE_TOOLBAR = 0x804A;
    public const int MK_LBUTTON = 0x0001;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    public const uint MOUSEEVENTF_LEFTUP = 0x0004;
    public const uint MOUSEEVENTF_WHEEL = 0x0800;

    public static IntPtr MakeLParam(int x, int y) {
        return (IntPtr)((y << 16) | (x & 0xFFFF));
    }

    public static IntPtr FindByClassForProcess(string className, uint pid, bool requireVisible) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint p = 0;
            GetWindowThreadProcessId(h, out p);
            if (p != pid) return true;
            if (requireVisible && !IsWindowVisible(h)) return true;
            var sb = new StringBuilder(128);
            GetClassNameW(h, sb, sb.Capacity);
            if (sb.ToString() == className) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static void DragClientMouse(IntPtr hwnd, int x1, int y1, int x2, int y2, int steps) {
        PostMessageW(hwnd, WM_MOUSEMOVE, IntPtr.Zero, MakeLParam(x1, y1));
        Thread.Sleep(30);
        PostMessageW(hwnd, WM_LBUTTONDOWN, (IntPtr)MK_LBUTTON, MakeLParam(x1, y1));
        Thread.Sleep(40);
        for (int i = 1; i <= steps; i++) {
            int cx = x1 + ((x2 - x1) * i) / steps;
            int cy = y1 + ((y2 - y1) * i) / steps;
            PostMessageW(hwnd, WM_MOUSEMOVE, (IntPtr)MK_LBUTTON, MakeLParam(cx, cy));
            Thread.Sleep(12);
        }
        PostMessageW(hwnd, WM_LBUTTONUP, IntPtr.Zero, MakeLParam(x2, y2));
        Thread.Sleep(90);
    }

    public static void TapKey(ushort vk) {
        INPUT[] pair = new INPUT[2];
        pair[0].type = 1; pair[0].ki.wVk = vk;
        pair[1].type = 1; pair[1].ki.wVk = vk; pair[1].ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(2, pair, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(40);
    }

    public static void SendRealLeftClick() {
        INPUT[] down = new INPUT[1];
        down[0].type = 0;
        down[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(35);
        INPUT[] up = new INPUT[1];
        up[0].type = 0;
        up[0].mi.dwFlags = MOUSEEVENTF_LEFTUP;
        SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(60);
    }

    public static void HoldModifier(ushort vk, bool down) {
        INPUT[] arr = new INPUT[1];
        arr[0].type = 1; arr[0].ki.wVk = vk;
        arr[0].ki.dwFlags = down ? 0u : KEYEVENTF_KEYUP;
        SendInput(1, arr, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(25);
    }

    public static void SendWheel(int delta) {
        INPUT[] arr = new INPUT[1];
        arr[0].type = 0; arr[0].mi.dwFlags = MOUSEEVENTF_WHEEL;
        arr[0].mi.mouseData = unchecked((uint)delta);
        SendInput(1, arr, Marshal.SizeOf(typeof(INPUT)));
    }
}
"@

try { [void][ScrollE2ENative]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

function Get-FreeScreenshotHotkey {
    $mods = 0x0001 -bor 0x0002 -bor 0x0004 -bor 0x4000
    foreach ($cand in @(
        @{ Text = "Ctrl+Alt+Shift+F9"; Vk = 0x78 },
        @{ Text = "Ctrl+Alt+Shift+F8"; Vk = 0x77 },
        @{ Text = "Ctrl+Alt+Shift+F7"; Vk = 0x76 },
        @{ Text = "Ctrl+Alt+Shift+F6"; Vk = 0x75 }
    )) {
        if ([ScrollE2ENative]::RegisterHotKey([IntPtr]::Zero, 0x7401, $mods, $cand.Vk)) {
            [void][ScrollE2ENative]::UnregisterHotKey([IntPtr]::Zero, 0x7401)
            return $cand
        }
    }
    throw "[ERROR] 无法分配空闲截图全局热键。"
}

function Get-LogTextSafe([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "" }
    try {
        $fs = [System.IO.FileStream]::new($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
        $txt = $sr.ReadToEnd()
        $sr.Dispose(); $fs.Dispose()
        return $txt
    } catch { return "" }
}

function Wait-ForClass([uint32]$TargetPid, [string]$ClassName, [int]$TimeoutMs = 5000, [bool]$Visible = $true) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        [System.Windows.Forms.Application]::DoEvents()
        $h = [ScrollE2ENative]::FindByClassForProcess($ClassName, $TargetPid, $Visible)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 40
    }
    return [IntPtr]::Zero
}

function Pump-Sleep([int]$Ms) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $Ms) {
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 20
    }
}

$hk = Get-FreeScreenshotHotkey
$origCursor = [System.Windows.Forms.Cursor]::Position
$canvasForm = $null
$HarnessRoot = Join-Path $ProjectRoot "build\scroll-capture-modes-e2e-$PID"

function Invoke-ScrollModeSession {
    param(
        [string]$ModeLabel,
        [bool]$ScrollAutoStart,
        [int]$ModifierVk,        # 0=none, 0x12=Alt(Horizontal), 0x10=Shift(FreePan)
        [int]$HoverMenuItemIndex = -1,
        [scriptblock]$DriveAction,
        [int]$MinExpectedWidth,
        [int]$MinExpectedHeight
    )

    Write-Host "`n── 验证模式: $ModeLabel ──" -ForegroundColor Cyan
    $subRoot = Join-Path $HarnessRoot ($ModeLabel -replace '[^a-zA-Z0-9_-]', '_')
    $localDir = Join-Path $subRoot "LocalAppData"
    $roamDir  = Join-Path $subRoot "RoamingAppData"
    $dataDir  = Join-Path $subRoot "Tools3000Data"
    $cfgDir   = Join-Path $dataDir "config"
    $logDir   = Join-Path $dataDir "logs"
    $shotsDir = Join-Path $subRoot "Shots"
    New-Item -ItemType Directory -Path $localDir, $roamDir, $dataDir, $cfgDir, $logDir, $shotsDir -Force | Out-Null

    $cfg = @{
        plugins = @{
            capture = @{ enabled = $true }
            gesture = @{ enabled = $false }
            keycast = @{ enabled = $false }
        }
        hotkeys = @{ Screenshot = $hk.Text }
        capture = @{
            format = "png"
            saveToFile = $true
            copyToClipboard = $true
            saveDirectory = $shotsDir
            autoBypassFullscreen = $false
            autoDetectWindow = $false
            beautyShellEnabled = $false
            scrollAutoStart = $ScrollAutoStart
            scrollShowEditorOnFinish = $false
        }
    } | ConvertTo-Json -Depth 6
    [System.IO.File]::WriteAllText((Join-Path $cfgDir "config.json"), $cfg, [System.Text.UTF8Encoding]::new($false))

    $canvasForm.ResetScroll()
    # 后台控制台/自动化宿主进程调用 WinForms BringToFront/TopMost 易触发 Windows Foreground Lock 导致被普通前台窗口压住；
    # 必须通过 SW_SHOWNOACTIVATE + SetWindowPos(HWND_TOPMOST, SWP_NOACTIVATE | SWP_SHOWWINDOW) 稳定置顶并做 WindowFromPoint 实测断言
    [ScrollE2ENative]::EnsureTopMostNoActivate($canvasForm.Handle, $canvasForm.Left, $canvasForm.Top, $canvasForm.Width, $canvasForm.Height)
    Pump-Sleep 80
    $probePt = [System.Drawing.Point]::new($canvasForm.Left + 280, $canvasForm.Top + 200)
    $hitHwnd = [ScrollE2ENative]::WindowFromPoint($probePt)
    if ($hitHwnd -ne $canvasForm.Handle) {
        throw "[$ModeLabel] 靶窗未处于屏幕最顶层 (WindowFromPoint=$hitHwnd, 期望=$($canvasForm.Handle))，中止以防误拍桌面背景窗口。"
    }
    [void][ScrollE2ENative]::SetCursorPos($canvasForm.Left + 280, $canvasForm.Top + 200)
    Pump-Sleep 60
    [ScrollE2ENative]::SendRealLeftClick()
    Pump-Sleep 120

    $proc = $null
    try {
        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $ExePath
        $psi.WorkingDirectory = (Split-Path -Parent $ExePath)
        $psi.UseShellExecute = $false
        $psi.Arguments = "--silent --no-elevate --force-portable-search-service --lifecycle-test-instance"
        $psi.EnvironmentVariables["LOCALAPPDATA"] = $localDir
        $psi.EnvironmentVariables["APPDATA"] = $roamDir
        $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $dataDir
        $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
        $proc = [System.Diagnostics.Process]::Start($psi)
        $targetPid = [uint32]$proc.Id
        $logFile = Join-Path $logDir "tools3000.log"

        $hkId = -1
        for ($i = 0; $i -lt 60; $i++) {
            Pump-Sleep 80
            $txt = Get-LogTextSafe $logFile
            $m = [regex]::Matches($txt, 'name=Screenshot,\s*def=.*\bid=(\d+)')
            if ($m.Count -gt 0) { $hkId = [int]$m[$m.Count - 1].Groups[1].Value; break }
        }
        if ($hkId -lt 0) { throw "[$ModeLabel] 未检测到 Screenshot 热键注册。" }

        $msgWnd = [ScrollE2ENative]::FindByClassForProcess("Tools3000_MessageWindow", $targetPid, $false)
        [void][ScrollE2ENative]::PostMessageW($msgWnd, [ScrollE2ENative]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
        $overlay = Wait-ForClass -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
        if ($overlay -eq [IntPtr]::Zero) { throw "[$ModeLabel] 截图覆盖层未弹出。" }
        Pump-Sleep 140

        # 框选靶窗中央 520x340（完整包含顶部固定吸顶栏和右下角固定悬浮按钮；按 overlay 真实屏幕原点做客户端坐标换算以兼容负坐标副屏）
        $x1 = $canvasForm.Left + 40
        $y1 = $canvasForm.Top + 10
        $x2 = $canvasForm.Left + 560
        $y2 = $canvasForm.Top + 350
        [ScrollE2ENative]::DragScreenRectOnOverlay($overlay, $x1, $y1, $x2, $y2, 10)

        # 启动长截图：
        # - HoverMenuItemIndex >= 0: 真实悬停工具栏长截图按钮展开下拉菜单并点击指定模式项（0=纵向自动,1=纵向手动,2=横向,3=全向）
        # - ModifierVk != 0: 通过 UIA 定位长截图按钮并真实按住修饰键（如 Shift）左键点击
        # - 其余: 走无障碍按钮调用（按 scrollAutoStart 启动纵向自动/纵向手动）
        if ($ModifierVk -eq 0 -and $HoverMenuItemIndex -lt 0) {
            [void][ScrollE2ENative]::SendMessageW($overlay, [ScrollE2ENative]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]13, [IntPtr]::Zero)
        } else {
            $rootEl = [System.Windows.Automation.AutomationElement]::FromHandle($overlay)
            $cond = New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::AutomationIdProperty,
                "Tools3000.CaptureToolbar.13"
            )
            $btnEl = $rootEl.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
            if ($null -eq $btnEl) {
                throw "[$ModeLabel] 未能经由 UIA 定位工具栏长截图按钮 Tools3000.CaptureToolbar.13！"
            }
            $btnRect = $btnEl.Current.BoundingRectangle
            $bx = [int](($btnRect.Left + $btnRect.Right) / 2)
            $by = [int](($btnRect.Top + $btnRect.Bottom) / 2)
            $btnH = [double]($btnRect.Bottom - $btnRect.Top)
            $estScale = [math]::Max(1.0, $btnH / 26.0)
            [void][ScrollE2ENative]::SetCursorPos($bx, $by)
            if ($HoverMenuItemIndex -ge 0) {
                # 悬停超过 320ms 触发展开 ScrollCaptureMode 玻璃下拉菜单（位于主工具栏按钮正上方，4 项）
                Pump-Sleep 480
                $itemH = 32.0 * $estScale
                $padY = 7.0 * $estScale
                $gapY = 6.0 * $estScale
                $menuH = 2.0 * $padY + 4.0 * $itemH
                $menuTop = [double]$btnRect.Top - $menuH - $gapY
                if ($menuTop -lt 8.0) { $menuTop = [double]$btnRect.Bottom + $gapY }
                $ix = [int]([double]$btnRect.Left + 56.0 * $estScale)
                $iy = [int]($menuTop + $padY + ($HoverMenuItemIndex + 0.5) * $itemH)
                [void][ScrollE2ENative]::SetCursorPos($ix, $iy)
                Pump-Sleep 80
                [ScrollE2ENative]::SendRealLeftClick()
            } else {
                Pump-Sleep 80
                [ScrollE2ENative]::HoldModifier([uint16]$ModifierVk, $true)
                Pump-Sleep 60
                try {
                    [ScrollE2ENative]::SendRealLeftClick()
                } finally {
                    [ScrollE2ENative]::HoldModifier([uint16]$ModifierVk, $false)
                }
            }
        }

        $scOverlay = Wait-ForClass -TargetPid $targetPid -ClassName "Tools3000_ScrollCaptureOverlay" -TimeoutMs 5000
        if ($scOverlay -eq [IntPtr]::Zero) {
            $tail = Get-LogTextSafe $logFile
            if ($tail.Length -gt 1200) { $tail = $tail.Substring($tail.Length - 1200) }
            throw "[$ModeLabel] 长截图覆盖层 Tools3000_ScrollCaptureOverlay 未出现！日志尾部:`n$tail"
        }

        # 将靶窗重新前置并把鼠标移入靶窗内，确保自动/手动滚轮与平移 100% 精准命中靶窗
        [void][ScrollE2ENative]::SetCursorPos($canvasForm.Left + 280, $canvasForm.Top + 200)
        Pump-Sleep 280

        # 执行各模式真实滚动/平移驱动
        & $DriveAction
        Write-Host "[INFO] [$ModeLabel] 靶窗滚动/平移终态: Offset=($($canvasForm.OffsetX), $($canvasForm.OffsetY))" -ForegroundColor Gray

        Pump-Sleep 350
        # 按 Enter 完成长截图交付（触发落盘 PNG）
        [ScrollE2ENative]::TapKey(0x0D)

        # 如果弹出编辑器窗口则再按 Enter 直接保存完成
        Pump-Sleep 400
        $edWnd = [ScrollE2ENative]::FindByClassForProcess("Tools3000_CaptureOverlay", $targetPid, $true)
        if ($edWnd -ne [IntPtr]::Zero) {
            [ScrollE2ENative]::TapKey(0x0D)
        }

        $png = $null
        for ($w = 0; $w -lt 45; $w++) {
            Pump-Sleep 100
            $png = Get-ChildItem -LiteralPath $shotsDir -Filter "*.png" -File -ErrorAction SilentlyContinue | Select-Object -First 1
            if ($png -and $png.Length -gt 512) { break }
        }
        if (-not $png) {
            $tail = (Get-LogTextSafe $logFile)
            if ($tail.Length -gt 1200) { $tail = $tail.Substring($tail.Length - 1200) }
            throw "[$ModeLabel] 完成长截图后未产出 PNG 文件！日志尾部:`n$tail"
        }

        $bmp = [System.Drawing.Bitmap]::new($png.FullName)
        $wOut = $bmp.Width
        $hOut = $bmp.Height
        $bmp.Dispose()
        Write-Host "[INFO] [$ModeLabel] 产出实拍长图尺寸: ${wOut}x${hOut} ($($png.Length) bytes)" -ForegroundColor Gray
        if ($wOut -lt $MinExpectedWidth -or $hOut -lt $MinExpectedHeight) {
            $tail = Get-LogTextSafe $logFile
            if ($tail.Length -gt 1200) { $tail = $tail.Substring($tail.Length - 1200) }
            throw "[$ModeLabel] 拼接尺寸未达标！期望 >= ${MinExpectedWidth}x${MinExpectedHeight}，实际 ${wOut}x${hOut}`n日志尾部:`n$tail"
        }
        Write-Host "[OK] [$ModeLabel] 实机拼接验证通过 (${wOut}x${hOut})！" -ForegroundColor Green
    } finally {
        if ($proc -and -not $proc.HasExited) {
            try { $proc.Kill($true) } catch {}
            try { $proc.WaitForExit(3000) | Out-Null } catch {}
        }
    }
}

try {
    $canvasForm = New-Object ScrollTargetCanvasForm
    $canvasForm.Show()
    Pump-Sleep 200

    # 1. 纵向自动滚动（验证引擎自动注入滚轮驱动靶窗向下拼接）
    Invoke-ScrollModeSession -ModeLabel "VerticalAuto" -ScrollAutoStart $true -ModifierVk 0 -MinExpectedWidth 500 -MinExpectedHeight 520 -DriveAction {
        Pump-Sleep 1900
    }

    # 2. 纵向手动滚动（回归锁死 0 帧 P0 Bug：ScrollMode::Manual 必须拉起后台抓帧线程，用户手动滚轮持续扩高）
    Invoke-ScrollModeSession -ModeLabel "VerticalManual" -ScrollAutoStart $false -ModifierVk 0 -MinExpectedWidth 500 -MinExpectedHeight 520 -DriveAction {
        for ($s = 0; $s -lt 4; $s++) {
            [ScrollE2ENative]::SendWheel(-120)
            Pump-Sleep 280
        }
    }

    # 3. 横向长截图（悬停工具栏长截图按钮展开 ScrollCaptureMode 下拉菜单 -> 点选「横向长截图」，向右水平平移扩宽）
    Invoke-ScrollModeSession -ModeLabel "Horizontal" -ScrollAutoStart $true -ModifierVk 0 -HoverMenuItemIndex 2 -MinExpectedWidth 720 -MinExpectedHeight 320 -DriveAction {
        for ($s = 0; $s -lt 4; $s++) {
            $canvasForm.PanBy(140, 0)
            Pump-Sleep 280
        }
    }

    # 4. 全向自由拼接（Shift+左键点击工具栏长截图按钮直入全向 + 固定吸顶栏/悬浮控件干扰下先右后下 2D 扩幅）
    Invoke-ScrollModeSession -ModeLabel "OmniFreePan" -ScrollAutoStart $true -ModifierVk 0x10 -HoverMenuItemIndex -1 -MinExpectedWidth 700 -MinExpectedHeight 500 -DriveAction {
        for ($s = 0; $s -lt 3; $s++) {
            $canvasForm.PanBy(140, 0)
            Pump-Sleep 280
        }
        for ($s = 0; $s -lt 3; $s++) {
            $canvasForm.PanBy(0, 120)
            Pump-Sleep 280
        }
    }

    Write-Host "`n[OK] 长截图全 4 模式 (纵向自动 / 纵向手动 / 横向 / 全向) 实机 E2E 门禁 100% 通过！" -ForegroundColor Green
} finally {
    try { [void][ScrollE2ENative]::SetCursorPos($origCursor.X, $origCursor.Y) } catch {}
    if ($canvasForm) { try { $canvasForm.Close(); $canvasForm.Dispose() } catch {} }
    Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
}
