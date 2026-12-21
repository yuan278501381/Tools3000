# -----------------------------------------------------------------------------
# test_pin_fine_zoom_e2e.ps1 — 贴图非焦点悬停 Alt+滚轮 1% 精细缩放实机 E2E 门禁 (#393)
# -----------------------------------------------------------------------------
# @t3k-e2e-id: pin-fine-zoom-alt-wheel
# @t3k-e2e-tier: release
# @t3k-e2e-order: 43
# @t3k-e2e-depends: Tools3000, Tools3000Core, Plugin_Capture
# @t3k-e2e-paths: src/capture/PinZoomPolicy.h, src/capture/PinWindowZoom.cpp, src/capture/PinZoomStage.h, src/capture/PinWindow.h, src/capture/PinWindow.cpp, src/capture/PinWindowInput.cpp, src/capture/PinWindowRender.cpp, src/capture/PinSessionStore.h, src/capture/PinSessionStore.cpp, src/window_kit/src/main.rs, scripts/test_pin_fine_zoom_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 贴图跨进程非焦点悬停 Alt+滚轮 1% 原地直通微调、零抢焦、零菜单激活与常规 10% 粗缩放全闭环实机 E2E
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = ""
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 贴图非焦点悬停 Alt+滚轮 1% 精细缩放实机 E2E 门禁 (#393) " -ForegroundColor Cyan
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

Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
using System.Threading;

public static class PinFineZoomE2E {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT {
        public int dx;
        public int dy;
        public uint mouseData;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT {
        public ushort wVk;
        public ushort wScan;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct INPUT {
        [FieldOffset(0)] public int type;
        [FieldOffset(8)] public MOUSEINPUT mi;
        [FieldOffset(8)] public KEYBDINPUT ki;
        [FieldOffset(32)] public long padEnd;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct GUITHREADINFO {
        public uint cbSize;
        public uint flags;
        public IntPtr hwndActive;
        public IntPtr hwndFocus;
        public IntPtr hwndCapture;
        public IntPtr hwndMenuOwner;
        public IntPtr hwndMoveSize;
        public IntPtr hwndCaret;
        public RECT rcCaret;
    }

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint idThread, ref GUITHREADINFO lpgui);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint modifiers, uint vk);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vKey);

    public const uint WM_CLOSE = 0x0010;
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
    public const ushort VK_LMENU = 0xA4;
    public const ushort SCAN_LMENU = 0x38;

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

    public static IntPtr FindMessageWindowForProcess(uint pid) {
        return FindByClassForProcess("Tools3000_MessageWindow", pid, false);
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
        Thread.Sleep(80);
    }

    public static void SetLeftAltState(bool down) {
        INPUT[] inp = new INPUT[1];
        inp[0].type = 1;
        inp[0].ki.wVk = VK_LMENU;
        inp[0].ki.wScan = SCAN_LMENU;
        inp[0].ki.dwFlags = down ? 0u : KEYEVENTF_KEYUP;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void SendMouseWheel(int delta) {
        INPUT[] inp = new INPUT[1];
        inp[0].type = 0;
        inp[0].mi.mouseData = unchecked((uint)delta);
        inp[0].mi.dwFlags = MOUSEEVENTF_WHEEL;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void ClickScreen(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(40);
        INPUT[] inp = new INPUT[2];
        inp[0].type = 0;
        inp[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        inp[1].type = 0;
        inp[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
        SendInput(2, inp, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(60);
    }

    public static bool HasActiveMenuOwner(IntPtr hwnd) {
        uint pid = 0;
        uint tid = GetWindowThreadProcessId(hwnd, out pid);
        var gti = new GUITHREADINFO();
        gti.cbSize = (uint)Marshal.SizeOf(typeof(GUITHREADINFO));
        if (!GetGUIThreadInfo(tid, ref gti)) return false;
        return gti.hwndMenuOwner != IntPtr.Zero || (gti.flags & 0x00000004u) != 0; // GUI_INMENUMODE
    }
}
"@

try { [void][PinFineZoomE2E]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

function Get-FreeScreenshotHotkey {
    $mods = 0x0001 -bor 0x0002 -bor 0x0004 -bor 0x4000
    foreach ($cand in @(
        @{ Text = "Ctrl+Alt+Shift+F9"; Vk = 0x78 },
        @{ Text = "Ctrl+Alt+Shift+F8"; Vk = 0x77 },
        @{ Text = "Ctrl+Alt+Shift+F7"; Vk = 0x76 },
        @{ Text = "Ctrl+Alt+Shift+F6"; Vk = 0x75 }
    )) {
        if ([PinFineZoomE2E]::RegisterHotKey([IntPtr]::Zero, 0x7302, $mods, $cand.Vk)) {
            [void][PinFineZoomE2E]::UnregisterHotKey([IntPtr]::Zero, 0x7302)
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

function Wait-ForWindowClass([uint32]$TargetPid, [string]$ClassName, [int]$TimeoutMs = 4500, [bool]$RequireVisible = $true) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [PinFineZoomE2E]::FindByClassForProcess($ClassName, $TargetPid, $RequireVisible)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 40
    }
    return [IntPtr]::Zero
}

$HarnessRoot = Join-Path $ProjectRoot "build\pin-fine-zoom-e2e-$PID"
$HarnessLocal = Join-Path $HarnessRoot "LocalAppData"
$HarnessRoaming = Join-Path $HarnessRoot "RoamingAppData"
$HarnessData = Join-Path $HarnessRoot "Tools3000Data"
$HarnessCfgDir = Join-Path $HarnessData "config"
$HarnessLogDir = Join-Path $HarnessData "logs"
New-Item -ItemType Directory -Path $HarnessLocal, $HarnessRoaming, $HarnessData, $HarnessCfgDir, $HarnessLogDir -Force | Out-Null

$hk = Get-FreeScreenshotHotkey
$cfg = @{
    general = @{
        logLevel = "debug"
    }
    plugins = @{
        capture = @{ enabled = $true }
        gesture = @{ enabled = $false }
        keycast = @{ enabled = $false }
    }
    hotkeys = @{ Screenshot = $hk.Text }
    capture = @{
        autoBypassFullscreen = $false
        autoDetectWindow = $false
        beautyShellEnabled = $false
        pinAlwaysOnTop = $true
        pinShowShadow = $true
    }
} | ConvertTo-Json -Depth 5
[System.IO.File]::WriteAllText((Join-Path $HarnessCfgDir "config.json"), $cfg, [System.Text.UTF8Encoding]::new($false))

$proc = $null
$extForm = $null
$altHeldByTest = $false
$origCursor = [System.Windows.Forms.Cursor]::Position
try {
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.WorkingDirectory = (Split-Path -Parent $ExePath)
    $psi.UseShellExecute = $false
    $psi.Arguments = "--silent --no-elevate --force-portable-search-service --lifecycle-test-instance"
    $psi.EnvironmentVariables["LOCALAPPDATA"] = $HarnessLocal
    $psi.EnvironmentVariables["APPDATA"] = $HarnessRoaming
    $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $HarnessData
    $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
    $psi.EnvironmentVariables["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"

    $proc = [System.Diagnostics.Process]::Start($psi)
    $targetPid = [uint32]$proc.Id
    $logFile = Join-Path $HarnessLogDir "tools3000.log"

    $hkId = -1
    for ($i = 0; $i -lt 60; $i++) {
        $txt = Get-LogTextSafe $logFile
        $m = [regex]::Matches($txt, 'name=Screenshot,\s*def=.*\bid=(\d+)')
        if ($m.Count -gt 0) { $hkId = [int]$m[$m.Count - 1].Groups[1].Value; break }
        Start-Sleep -Milliseconds 100
    }
    if ($hkId -lt 0) { throw "[ERROR] 未检测到待测实例 Screenshot 热键注册日志。" }

    $msgWnd = [PinFineZoomE2E]::FindMessageWindowForProcess($targetPid)
    if ($msgWnd -eq [IntPtr]::Zero) { throw "[ERROR] 未找到待测实例主消息窗口。" }

    Write-Host "[1/5] 触发截图并生成 400x300 置顶贴图窗口..." -ForegroundColor Cyan
    [void][PinFineZoomE2E]::PostMessageW($msgWnd, [PinFineZoomE2E]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
    $overlay = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
    if ($overlay -eq [IntPtr]::Zero) { throw "[FAIL] 截图覆盖层未出现。" }
    Start-Sleep -Milliseconds 150
    [PinFineZoomE2E]::DragClientMouse($overlay, 220, 180, 620, 480, 10)
    [void][PinFineZoomE2E]::SendMessageW($overlay, [PinFineZoomE2E]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]12, [IntPtr]::Zero)

    $pinHwnd = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_PinWindow" -TimeoutMs 5000
    if ($pinHwnd -eq [IntPtr]::Zero) { throw "[FAIL] 贴图窗口 Tools3000_PinWindow 未出现。" }
    Start-Sleep -Milliseconds 180

    $rc0 = New-Object PinFineZoomE2E+RECT
    [void][PinFineZoomE2E]::GetWindowRect($pinHwnd, [ref]$rc0)
    $w0 = $rc0.Right - $rc0.Left
    $h0 = $rc0.Bottom - $rc0.Top
    Write-Host "[OK] 贴图初始几何: ($($rc0.Left), $($rc0.Top)) ${w0}x${h0}" -ForegroundColor Green
    if ($w0 -lt 250 -or $h0 -lt 180) {
        throw "[FAIL] 贴图初始尺寸异常过小: ${w0}x${h0}"
    }

    Write-Host "[2/5] 创建外部跨进程前台窗（带菜单栏）并抢占焦点，使贴图严格处于非焦点状态..." -ForegroundColor Cyan
    $extForm = New-Object System.Windows.Forms.Form
    $extForm.Text = "Tools3000 FineZoom External Focus Host"
    $extForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
    $extForm.Location = New-Object System.Drawing.Point(([Math]::Max(20, $rc0.Right + 40)), 140)
    $extForm.Size = New-Object System.Drawing.Size(360, 240)
    $menuStrip = New-Object System.Windows.Forms.MenuStrip
    $fileMenu = New-Object System.Windows.Forms.ToolStripMenuItem("&File")
    $menuActivated = $false
    $menuStrip.add_MenuActivate({ $script:menuActivated = $true })
    [void]$menuStrip.Items.Add($fileMenu)
    $extForm.MainMenuStrip = $menuStrip
    $extForm.Controls.Add($menuStrip)
    $extBox = New-Object System.Windows.Forms.TextBox
    $extBox.Location = New-Object System.Drawing.Point(16, 48)
    $extBox.Size = New-Object System.Drawing.Size(260, 28)
    $extForm.Controls.Add($extBox)
    # 关键：CAT-TIA 通过 Node spawn(..., { windowsHide: true }) 启动子进程时会注入
    # STARTF_USESHOWWINDOW = SW_HIDE，导致进程首次 WinForms Show() 被 Win32 内核静默覆写为隐藏！
    # 因此必须在 Show() 后立即显式补调一次 Win32 ShowWindow(SW_SHOW=5) 突破一次性启动标志，
    # 且先保持 TopMost 完成真实屏幕点击合法获焦，再撤销 TopMost。
    $extForm.TopMost = $true
    $extForm.Show()
    [void][PinFineZoomE2E]::ShowWindow($extForm.Handle, 5)
    [System.Windows.Forms.Application]::DoEvents()
    Start-Sleep -Milliseconds 80

    $fgBefore = [IntPtr]::Zero
    for ($attempt = 1; $attempt -le 4; $attempt++) {
        $extForm.TopMost = $true
        [void][PinFineZoomE2E]::ShowWindow($extForm.Handle, 5)
        [void][PinFineZoomE2E]::BringWindowToTop($extForm.Handle)
        [System.Windows.Forms.Application]::DoEvents()
        $rcExt = New-Object PinFineZoomE2E+RECT
        [void][PinFineZoomE2E]::GetWindowRect($extForm.Handle, [ref]$rcExt)
        $clickX = [int](($rcExt.Left + $rcExt.Right) / 2)
        $clickY = [int](($rcExt.Top + $rcExt.Bottom) / 2)
        [void][PinFineZoomE2E]::SetForegroundWindow($extForm.Handle)
        [PinFineZoomE2E]::ClickScreen($clickX, $clickY)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 100
        $fgBefore = [PinFineZoomE2E]::GetForegroundWindow()
        if ($fgBefore -eq $extForm.Handle) { break }
    }
    $extForm.TopMost = $false
    [System.Windows.Forms.Application]::DoEvents()
    Start-Sleep -Milliseconds 60
    $fgBefore = [PinFineZoomE2E]::GetForegroundWindow()
    if ($fgBefore -ne $extForm.Handle) {
        throw "[FAIL] 外部测试窗口未能成为前台焦点窗 (fg=$fgBefore, ext=$($extForm.Handle))。"
    }
    Write-Host "[OK] 外部前台窗已获焦: hwnd=$($extForm.Handle)，贴图严格非焦点" -ForegroundColor Green

    Write-Host "[3/5] 悬停非焦点贴图执行 3 格真实 Alt+滚轮向上 (+1% x 3)..." -ForegroundColor Cyan
    $cx = [int](($rc0.Left + $rc0.Right) / 2)
    $cy = [int](($rc0.Top + $rc0.Bottom) / 2)
    [void][PinFineZoomE2E]::SetCursorPos($cx, $cy)
    Start-Sleep -Milliseconds 90
    [System.Windows.Forms.Application]::DoEvents()

    [PinFineZoomE2E]::SetLeftAltState($true)
    $altHeldByTest = $true
    Start-Sleep -Milliseconds 45
    $stageSeenDuringFine = $false
    for ($step = 1; $step -le 3; $step++) {
        $t0 = (Get-Date).ToString("HH:mm:ss.fff")
        $altBefore = ([PinFineZoomE2E]::GetAsyncKeyState(0x12) -band 0x8000) -ne 0
        [PinFineZoomE2E]::SendMouseWheel(120)
        Start-Sleep -Milliseconds 70
        [System.Windows.Forms.Application]::DoEvents()
        $rcStep = New-Object PinFineZoomE2E+RECT
        [void][PinFineZoomE2E]::GetWindowRect($pinHwnd, [ref]$rcStep)
        Write-Host "[STEP $step @ $t0] alt=$altBefore size=$($rcStep.Right - $rcStep.Left)x$($rcStep.Bottom - $rcStep.Top) fg=$([PinFineZoomE2E]::GetForegroundWindow())" -ForegroundColor DarkGray
        $st = [PinFineZoomE2E]::FindByClassForProcess("Tools3000_PinZoomStage", $targetPid, $true)
        if ($st -ne [IntPtr]::Zero) { $stageSeenDuringFine = $true }
    }
    [PinFineZoomE2E]::SetLeftAltState($false)
    $altHeldByTest = $false
    Start-Sleep -Milliseconds 120
    [System.Windows.Forms.Application]::DoEvents()

    $rcFineUp = New-Object PinFineZoomE2E+RECT
    [void][PinFineZoomE2E]::GetWindowRect($pinHwnd, [ref]$rcFineUp)
    $wFineUp = $rcFineUp.Right - $rcFineUp.Left
    $hFineUp = $rcFineUp.Bottom - $rcFineUp.Top
    $expectedW3 = [int][Math]::Round($w0 * 1.03)
    $fgAfterFine = [PinFineZoomE2E]::GetForegroundWindow()
    $inMenuMode = [PinFineZoomE2E]::HasActiveMenuOwner($extForm.Handle)

    Write-Host "[INFO] Alt+滚轮x3 后几何: ${wFineUp}x${hFineUp} (期望约 ${expectedW3}px, 10%错误步长将是 $([int][Math]::Round($w0 * 1.331))px)" -ForegroundColor Gray
    if ([Math]::Abs($wFineUp - $expectedW3) -gt 3) {
        $diagLines = (Get-LogTextSafe $logFile) -split "`r?`n" | Where-Object { $_ -match '\[PinZoom\]|PinWindow|wheel|MouseWheel' } | Select-Object -Last 20
        Write-Host "[DIAG] 相关日志:" -ForegroundColor Yellow
        $diagLines | ForEach-Object { Write-Host "  $_" -ForegroundColor Yellow }
        throw "[FAIL] 非焦点悬停 Alt+滚轮 3 格未按 1% 精细缩放！初始=${w0}px, 实测=${wFineUp}px, 期望=${expectedW3}px"
    }
    if ($stageSeenDuringFine) {
        throw "[FAIL] 1% 精细微调误启动了全屏硬件舞台 Tools3000_PinZoomStage（未走零闪烁直通路径）！"
    }
    if ($fgAfterFine -ne $extForm.Handle) {
        throw "[FAIL] 悬停贴图 Alt+滚轮抢夺了外部前台窗焦点！(fg=$fgAfterFine, expected=$($extForm.Handle))"
    }
    if ($inMenuMode -or $menuActivated) {
        throw "[FAIL] 松开 Alt 后外部前台窗误触发了菜单栏激活！(inMenuMode=$inMenuMode, menuActivated=$menuActivated)"
    }
    Write-Host "[OK] 1% 直通微调、零舞台闪烁、零抢焦、零菜单激活全部通过！" -ForegroundColor Green

    Write-Host "[4/5] 悬停非焦点贴图执行 3 格 Alt+滚轮向下复位，随后验证普通滚轮 +10% 粗缩放且零抢焦..." -ForegroundColor Cyan
    [PinFineZoomE2E]::SetLeftAltState($true)
    $altHeldByTest = $true
    Start-Sleep -Milliseconds 40
    for ($step = 1; $step -le 3; $step++) {
        [PinFineZoomE2E]::SendMouseWheel(-120)
        Start-Sleep -Milliseconds 55
        [System.Windows.Forms.Application]::DoEvents()
    }
    [PinFineZoomE2E]::SetLeftAltState($false)
    $altHeldByTest = $false
    Start-Sleep -Milliseconds 120
    [System.Windows.Forms.Application]::DoEvents()

    $rcBack = New-Object PinFineZoomE2E+RECT
    [void][PinFineZoomE2E]::GetWindowRect($pinHwnd, [ref]$rcBack)
    $wBack = $rcBack.Right - $rcBack.Left
    if ([Math]::Abs($wBack - $w0) -gt 2) {
        throw "[FAIL] Alt+滚轮 向下 3 格未能精准回归初始尺寸！实测=${wBack}px, 期望=${w0}px"
    }

    # 普通滚轮（不按 Alt）：应走 ~10% 粗缩放，且依然不抢夺外部前台窗焦点
    [PinFineZoomE2E]::SendMouseWheel(120)
    Start-Sleep -Milliseconds 320
    [System.Windows.Forms.Application]::DoEvents()

    $rcCoarse = New-Object PinFineZoomE2E+RECT
    [void][PinFineZoomE2E]::GetWindowRect($pinHwnd, [ref]$rcCoarse)
    $wCoarse = $rcCoarse.Right - $rcCoarse.Left
    $expectedCoarseW = [int][Math]::Round($w0 * 1.10)
    $fgAfterCoarse = [PinFineZoomE2E]::GetForegroundWindow()
    Write-Host "[INFO] 普通滚轮 +1 格后几何: ${wCoarse}x$($rcCoarse.Bottom - $rcCoarse.Top) (期望约 ${expectedCoarseW}px)" -ForegroundColor Gray
    if ([Math]::Abs($wCoarse - $expectedCoarseW) -gt 6) {
        throw "[FAIL] 普通滚轮 +1 格未按 10% 粗缩放！实测=${wCoarse}px, 期望=${expectedCoarseW}px"
    }
    if ($fgAfterCoarse -ne $extForm.Handle) {
        throw "[FAIL] 普通悬停滚轮抢夺了外部前台窗焦点！(fg=$fgAfterCoarse, expected=$($extForm.Handle))"
    }
    Write-Host "[OK] 向下精确归位与普通 +10% 零抢焦缩放全部通过！" -ForegroundColor Green

    Write-Host "[5/5] 校验 [PinZoom] 诊断日志遥测链路..." -ForegroundColor Cyan
    Start-Sleep -Milliseconds 100
    $logText = Get-LogTextSafe $logFile
    if ($logText -notmatch '\[PinZoom\] wheel .*fine=true path=direct .*fgPreserved=true') {
        throw "[FAIL] 日志中未发现预期的 [PinZoom] fine=true path=direct fgPreserved=true 记录！"
    }
    if ($logText -notmatch '\[PinZoom\] wheel .*fine=false path=stage .*fgPreserved=true') {
        throw "[FAIL] 日志中未发现预期的 [PinZoom] fine=false path=stage fgPreserved=true 记录！"
    }
    Write-Host "[OK] [PinZoom] 遥测日志校验通过！全量 5/5 实机闭环验收通过！" -ForegroundColor Green
}
finally {
    if ($altHeldByTest) {
        try { [PinFineZoomE2E]::SetLeftAltState($false) } catch {}
    }
    try { [System.Windows.Forms.Cursor]::Position = $origCursor } catch {}
    if ($extForm) {
        try { $extForm.Close(); $extForm.Dispose() } catch {}
    }
    if ($proc -and -not $proc.HasExited) {
        try { $proc.Kill() } catch {}
        try { $proc.WaitForExit(3000) | Out-Null } catch {}
    }
    try {
        if (Test-Path -LiteralPath $HarnessRoot) {
            Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
        }
    } catch {}
}
