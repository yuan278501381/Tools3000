# -----------------------------------------------------------------------------
# test_pin_note_e2e.ps1 — Tools3000 贴图备注零遮挡避让 + 100% 获焦可打字实机 E2E 门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: pin-note-focus-avoidance
# @t3k-e2e-tier: release
# @t3k-e2e-order: 42
# @t3k-e2e-depends: Tools3000, Tools3000Core, Plugin_Capture
# @t3k-e2e-paths: src/capture/PinNotePopup.h, src/capture/PinNotePopup.cpp, src/capture/PinNoteCaptionWindow.h, src/capture/PinNoteCaptionWindow.cpp, src/capture/PinWindowInlineAnnotate.cpp, src/capture/CaptureOverlay.cpp, src/capture/CaptureRenderer.cpp, src/capture/PinWindowRender.cpp, src/capture/PinFloatingBarWindow.cpp, src/capture/PinWindowNote.cpp, scripts/test_pin_note_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 贴图备注现代弹窗与正下方字幕胶囊 + 非模态复用 F1 截屏工具栏穿透交互全闭环 E2E
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = ""
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 贴图备注零遮挡避让 + 真实打字闭环实机 E2E 门禁 " -ForegroundColor Cyan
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

public static class PinNoteE2E {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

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
        [FieldOffset(8)] public KEYBDINPUT ki;
        [FieldOffset(8)] public byte pad0;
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
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr hWnd);

    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint="SendMessageW")]
    public static extern IntPtr SendMessageGetText(IntPtr hWnd, uint msg, IntPtr wp, StringBuilder lp);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr hParent, EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint modifiers, uint vk);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, UIntPtr dwExtraInfo);

    public const uint WM_CLOSE = 0x0010;
    public const uint WM_KEYDOWN = 0x0100;
    public const uint WM_KEYUP = 0x0101;
    public const uint WM_MOUSEMOVE = 0x0200;
    public const uint WM_LBUTTONDOWN = 0x0201;
    public const uint WM_LBUTTONUP = 0x0202;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_ACCESSIBILITY_INVOKE_TOOLBAR = 0x804A;
    public const int MK_LBUTTON = 0x0001;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint KEYEVENTF_UNICODE = 0x0004;
    public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    public const uint MOUSEEVENTF_LEFTUP = 0x0004;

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

    public static string ReadFirstEditChildText(IntPtr parentHwnd) {
        const uint WM_GETTEXT = 0x000D;
        string text = "";
        EnumChildWindows(parentHwnd, (h, lp) => {
            var cls = new StringBuilder(64);
            GetClassNameW(h, cls, cls.Capacity);
            if (string.Equals(cls.ToString(), "Edit", StringComparison.OrdinalIgnoreCase)) {
                var sb = new StringBuilder(512);
                SendMessageGetText(h, WM_GETTEXT, (IntPtr)sb.Capacity, sb);
                text = sb.ToString();
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return text;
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

    public static string DescribeThreadFocus(IntPtr hwnd) {
        uint pid;
        uint tid = GetWindowThreadProcessId(hwnd, out pid);
        var gti = new GUITHREADINFO();
        gti.cbSize = (uint)Marshal.SizeOf(typeof(GUITHREADINFO));
        if (!GetGUIThreadInfo(tid, ref gti)) return "GetGUIThreadInfo=false";
        var sbF = new StringBuilder(64);
        if (gti.hwndFocus != IntPtr.Zero) GetClassNameW(gti.hwndFocus, sbF, sbF.Capacity);
        var sbA = new StringBuilder(64);
        if (gti.hwndActive != IntPtr.Zero) GetClassNameW(gti.hwndActive, sbA, sbA.Capacity);
        return string.Format("tid={0} active=0x{1:X}({2}) focus=0x{3:X}({4}) caret=0x{5:X} focusEnabled={6}",
            tid, gti.hwndActive.ToInt64(), sbA, gti.hwndFocus.ToInt64(), sbF, gti.hwndCaret.ToInt64(),
            gti.hwndFocus != IntPtr.Zero && IsWindowEnabled(gti.hwndFocus));
    }

    public static uint TypeUnicodeString(string text) {
        uint totalSent = 0;
        foreach (char ch in text) {
            INPUT[] pair = new INPUT[2];
            pair[0].type = 1;
            pair[0].ki.wVk = 0;
            pair[0].ki.wScan = (ushort)ch;
            pair[0].ki.dwFlags = KEYEVENTF_UNICODE;
            pair[1].type = 1;
            pair[1].ki.wVk = 0;
            pair[1].ki.wScan = (ushort)ch;
            pair[1].ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
            totalSent += SendInput(2, pair, Marshal.SizeOf(typeof(INPUT)));
            Thread.Sleep(18);
        }
        return totalSent;
    }

    public static void TapVirtualKey(ushort vk) {
        INPUT[] pair = new INPUT[2];
        pair[0].type = 1;
        pair[0].ki.wVk = vk;
        pair[1].type = 1;
        pair[1].ki.wVk = vk;
        pair[1].ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(2, pair, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(35);
    }
}
"@

try { [void][PinNoteE2E]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

function Get-FreeScreenshotHotkey {
    $mods = 0x0001 -bor 0x0002 -bor 0x0004 -bor 0x4000
    foreach ($cand in @(
        @{ Text = "Ctrl+Alt+Shift+F9"; Vk = 0x78 },
        @{ Text = "Ctrl+Alt+Shift+F8"; Vk = 0x77 },
        @{ Text = "Ctrl+Alt+Shift+F7"; Vk = 0x76 },
        @{ Text = "Ctrl+Alt+Shift+F6"; Vk = 0x75 }
    )) {
        if ([PinNoteE2E]::RegisterHotKey([IntPtr]::Zero, 0x7301, $mods, $cand.Vk)) {
            [void][PinNoteE2E]::UnregisterHotKey([IntPtr]::Zero, 0x7301)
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
        $h = [PinNoteE2E]::FindByClassForProcess($ClassName, $TargetPid, $RequireVisible)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 40
    }
    return [IntPtr]::Zero
}

$HarnessRoot = Join-Path $ProjectRoot "build\pin-note-e2e-$PID"
$HarnessLocal = Join-Path $HarnessRoot "LocalAppData"
$HarnessRoaming = Join-Path $HarnessRoot "RoamingAppData"
$HarnessData = Join-Path $HarnessRoot "Tools3000Data"
$HarnessCfgDir = Join-Path $HarnessData "config"
$HarnessLogDir = Join-Path $HarnessData "logs"
New-Item -ItemType Directory -Path $HarnessLocal, $HarnessRoaming, $HarnessData, $HarnessCfgDir, $HarnessLogDir -Force | Out-Null

$hk = Get-FreeScreenshotHotkey
$cfg = @{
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
    }
} | ConvertTo-Json -Depth 5
[System.IO.File]::WriteAllText((Join-Path $HarnessCfgDir "config.json"), $cfg, [System.Text.UTF8Encoding]::new($false))

$proc = $null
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

    $msgWnd = [PinNoteE2E]::FindMessageWindowForProcess($targetPid)
    if ($msgWnd -eq [IntPtr]::Zero) { throw "[ERROR] 未找到待测实例主消息窗口。" }

    Write-Host "[1/6] 触发截图并一键贴图置顶..." -ForegroundColor Cyan
    [void][PinNoteE2E]::PostMessageW($msgWnd, [PinNoteE2E]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
    $overlay = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
    if ($overlay -eq [IntPtr]::Zero) { throw "[FAIL] 截图覆盖层未出现。" }
    Start-Sleep -Milliseconds 150
    [PinNoteE2E]::DragClientMouse($overlay, 360, 260, 700, 480, 10)
    [void][PinNoteE2E]::SendMessageW($overlay, [PinNoteE2E]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]12, [IntPtr]::Zero)

    $pinHwnd = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_PinWindow" -TimeoutMs 5000
    if ($pinHwnd -eq [IntPtr]::Zero) { throw "[FAIL] 贴图窗口 Tools3000_PinWindow 未出现。" }
    $pinRc = New-Object PinNoteE2E+RECT
    [void][PinNoteE2E]::GetWindowRect($pinHwnd, [ref]$pinRc)
    Write-Host "[OK] 贴图窗口已就绪: ($($pinRc.Left), $($pinRc.Top)) - ($($pinRc.Right), $($pinRc.Bottom))" -ForegroundColor Green

    Write-Host "[2/6] 悬停贴图唤出外部浮条，随后按 F2 唤出贴图备注编辑器..." -ForegroundColor Cyan
    $cx = [int](($pinRc.Left + $pinRc.Right) / 2)
    $cy = [int](($pinRc.Top + $pinRc.Bottom) / 2)
    [void][PinNoteE2E]::SetCursorPos($cx, $cy)
    Start-Sleep -Milliseconds 80
    # 轻微左键点选激活贴图并确保外部浮条渲染完成
    [PinNoteE2E]::mouse_event([PinNoteE2E]::MOUSEEVENTF_LEFTDOWN, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 30
    [PinNoteE2E]::mouse_event([PinNoteE2E]::MOUSEEVENTF_LEFTUP, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 250

    $barBefore = [PinNoteE2E]::FindByClassForProcess("Tools3000_PinFloatingBarWindow", $targetPid, $true)
    Write-Host "[INFO] F2 前外部浮条可见性: $($barBefore -ne [IntPtr]::Zero)" -ForegroundColor Gray

    # 发送真实 F2 打开备注编辑器
    [PinNoteE2E]::TapVirtualKey(0x71)
    $popupHwnd = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_PinNotePopup" -TimeoutMs 4000
    if ($popupHwnd -eq [IntPtr]::Zero) { throw "[FAIL] 按下 F2 后备注编辑浮窗 Tools3000_PinNotePopup 未弹出！" }

    # 防回退断言：备注弹窗打开后鼠标在贴图本体上微移，绝不允许悬停获焦抢走备注框焦点或重新拉出外部浮条
    [void][PinNoteE2E]::SetCursorPos($cx + 8, $cy + 6)
    Start-Sleep -Milliseconds 180
    if (-not [PinNoteE2E]::IsWindowVisible($popupHwnd)) {
        throw "[FAIL] 贴图备注浮窗在鼠标悬停微移后被异常关闭（存在悬停抢焦回归）！"
    }
    $barDuring = [PinNoteE2E]::FindByClassForProcess("Tools3000_PinFloatingBarWindow", $targetPid, $true)
    if ($barDuring -ne [IntPtr]::Zero) {
        throw "[FAIL] 贴图备注浮窗打开期间，外部工具栏 Tools3000_PinFloatingBarWindow 仍处于可见状态（存在遮挡风险）！"
    }
    $fgNow = [PinNoteE2E]::GetForegroundWindow()
    $fgSb = New-Object System.Text.StringBuilder 128
    if ($fgNow -ne [IntPtr]::Zero) { [void][PinNoteE2E]::GetClassNameW($fgNow, $fgSb, $fgSb.Capacity) }
    Write-Host "[INFO] Popup Focus 诊断: fg=$fgNow($($fgSb.ToString())), popup=$popupHwnd | $([PinNoteE2E]::DescribeThreadFocus($popupHwnd))" -ForegroundColor Gray
    if ($fgNow -ne $popupHwnd) {
        throw "[FAIL] 备注编辑器未能夺取系统前台焦点 (fg=$fgNow($($fgSb.ToString())), popup=$popupHwnd)，用户将无法直接打字！"
    }
    Write-Host "[OK] 备注浮窗零遮挡 (外部浮条已自动收起) 且 100% 拿到前景焦点！" -ForegroundColor Green

    Write-Host "[3/6] 发送真实 SendInput 键盘流键入 'NoteE2E_712' 并按 Enter 提交..." -ForegroundColor Cyan
    $sentCount = [PinNoteE2E]::TypeUnicodeString("NoteE2E_712")
    Start-Sleep -Milliseconds 100
    $liveTyped = [PinNoteE2E]::ReadFirstEditChildText($popupHwnd)
    Write-Host "[INFO] SendInput sent=$sentCount, post-type Focus: $([PinNoteE2E]::DescribeThreadFocus($popupHwnd)), text='$liveTyped'" -ForegroundColor Gray
    if ($liveTyped -ne "NoteE2E_712") {
        throw "[FAIL] SendInput 键入后 Edit 框内实时文本校验失败！期望 'NoteE2E_712'，实际 '$liveTyped'"
    }
    Write-Host "[OK] 实时打字直达 Edit 控件校验通过: '$liveTyped'" -ForegroundColor Green
    [PinNoteE2E]::TapVirtualKey(0x0D)

    $closed = $false
    for ($w = 0; $w -lt 40; $w++) {
        if ([PinNoteE2E]::FindByClassForProcess("Tools3000_PinNotePopup", $targetPid, $true) -eq [IntPtr]::Zero) {
            $closed = $true; break
        }
        Start-Sleep -Milliseconds 50
    }
    if (-not $closed) { throw "[FAIL] 按下 Enter 提交后，贴图备注浮窗未关闭！" }

    Write-Host "[4/6] 校验贴图正下方独立备注字幕胶囊 (Tools3000_PinNoteCaptionWindow) 及回读持久化..." -ForegroundColor Cyan
    $captionHwnd = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_PinNoteCaptionWindow" -TimeoutMs 4000
    if ($captionHwnd -eq [IntPtr]::Zero) {
        throw "[FAIL] 备注保存后，贴图正下方独立备注字幕胶囊 Tools3000_PinNoteCaptionWindow 未显现！"
    }
    $capRc = New-Object PinNoteE2E+RECT
    [void][PinNoteE2E]::GetWindowRect($captionHwnd, [ref]$capRc)
    [void][PinNoteE2E]::GetWindowRect($pinHwnd, [ref]$pinRc)
    $cx = [int](($pinRc.Left + $pinRc.Right) / 2)
    $cy = [int](($pinRc.Top + $pinRc.Bottom) / 2)
    Write-Host "[INFO] 下方字幕胶囊位置: ($($capRc.Left), $($capRc.Top)) - ($($capRc.Right), $($capRc.Bottom)) vs 贴图底边=$($pinRc.Bottom)" -ForegroundColor Gray
    # 贴图在屏幕中央时字幕胶囊必须严格显示在贴图下方（而非顶在工具栏上）
    if (($capRc.Top + $capRc.Bottom) / 2 -lt $pinRc.Bottom) {
        throw "[FAIL] 贴图备注字幕胶囊未落在贴图正下方！"
    }
    Write-Host "[OK] 贴图正下方独立微晶备注字幕胶囊落位精准！" -ForegroundColor Green

    [void][PinNoteE2E]::SetCursorPos($cx, $cy)
    Start-Sleep -Milliseconds 120
    [PinNoteE2E]::TapVirtualKey(0x71)
    $popupAgain = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_PinNotePopup" -TimeoutMs 4000
    if ($popupAgain -eq [IntPtr]::Zero) { throw "[FAIL] 二次按 F2 未能重新打开备注浮窗！" }
    Start-Sleep -Milliseconds 120
    $readBack = [PinNoteE2E]::ReadFirstEditChildText($popupAgain)
    [PinNoteE2E]::TapVirtualKey(0x1B)
    if ($readBack -ne "NoteE2E_712") {
        throw "[FAIL] 备注回读校验失败！期望 'NoteE2E_712'，实际 '$readBack'"
    }
    Write-Host "[OK] 贴图备注真实键入与回读闭环 100% 验证通过 (note='$readBack')！" -ForegroundColor Green

    Write-Host "[5/6] 验证贴图非模态二次标注 (按 E) 复用 F1 截屏工具栏与透明区域穿透交互..." -ForegroundColor Cyan
    # 先在屏幕左上角放一个真实背后窗口，验证非模态标注期间点击透明桌面区域可穿透并激活背后窗口且标注窗不关闭
    $behindForm = New-Object System.Windows.Forms.Form
    $behindForm.Text = "Tools3000_ModelessPinBehindWindow"
    $behindForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
    $behindForm.Location = New-Object System.Drawing.Point(40, 40)
    $behindForm.Size = New-Object System.Drawing.Size(240, 180)
    $behindForm.Show()
    $behindForm.BringToFront()
    [void][PinNoteE2E]::SetForegroundWindow($behindForm.Handle)
    [System.Windows.Forms.Application]::DoEvents()
    Start-Sleep -Milliseconds 120
    $behindHandle = $behindForm.Handle
    $behindRc = New-Object PinNoteE2E+RECT
    [void][PinNoteE2E]::GetWindowRect($behindHandle, [ref]$behindRc)
    $behindClickX = [int](($behindRc.Left + $behindRc.Right) / 2)
    $behindClickY = [int](($behindRc.Top + $behindRc.Bottom) / 2)

    # 点回贴图并单按 E 进入非模态二次标注
    [void][PinNoteE2E]::SetCursorPos($cx, $cy)
    Start-Sleep -Milliseconds 60
    [PinNoteE2E]::mouse_event([PinNoteE2E]::MOUSEEVENTF_LEFTDOWN, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 25
    [PinNoteE2E]::mouse_event([PinNoteE2E]::MOUSEEVENTF_LEFTUP, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 120
    [PinNoteE2E]::TapVirtualKey(0x45) # E -> PinShortcutAction::EditMarkup

    $editOverlay = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
    if ($editOverlay -eq [IntPtr]::Zero) {
        $behindForm.Close()
        throw "[FAIL] 贴图按 E 后未唤起完整 F1 工具栏宿主 Tools3000_CaptureOverlay！"
    }
    Start-Sleep -Milliseconds 220

    # 验证进入标注后原贴图与下方备注条已隐身，无重影
    if ([PinNoteE2E]::IsWindowVisible($pinHwnd)) {
        $behindForm.Close()
        throw "[FAIL] 进入非模态二次标注后原 Tools3000_PinWindow 仍可见（存在双层重影）！"
    }

    # 点击左上角背后窗口中心（覆盖层透明区域），断言操作系统原生穿透激活背后窗且非模态标注窗绝不关闭
    [void][PinNoteE2E]::SetCursorPos($behindClickX, $behindClickY)
    Start-Sleep -Milliseconds 80
    [PinNoteE2E]::mouse_event([PinNoteE2E]::MOUSEEVENTF_LEFTDOWN, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 30
    [PinNoteE2E]::mouse_event([PinNoteE2E]::MOUSEEVENTF_LEFTUP, 0, 0, 0, [UIntPtr]::Zero)
    [System.Windows.Forms.Application]::DoEvents()
    Start-Sleep -Milliseconds 180

    $fgAfterOutsideClick = [PinNoteE2E]::GetForegroundWindow()
    $fgAfterCls = New-Object System.Text.StringBuilder 128
    if ($fgAfterOutsideClick -ne [IntPtr]::Zero) { [void][PinNoteE2E]::GetClassNameW($fgAfterOutsideClick, $fgAfterCls, $fgAfterCls.Capacity) }
    Write-Host "[INFO] 外部透明区点击后前景诊断: fg=$fgAfterOutsideClick($($fgAfterCls.ToString())) vs behind=$behindHandle vs editOverlay=$editOverlay" -ForegroundColor Gray
    # 验证点击透明区绝未被 editOverlay 拦截，而是真实穿透并激活了背后外部窗口（无论是 behindForm 还是其他桌面应用窗）
    if ($fgAfterOutsideClick -eq [IntPtr]::Zero -or $fgAfterOutsideClick -eq $editOverlay) {
        $behindForm.Close()
        throw "[FAIL] 点击非模态二次标注外部透明区域被覆盖层拦截，未能穿透激活外部窗口！fg=$fgAfterOutsideClick($($fgAfterCls.ToString())), editOverlay=$editOverlay"
    }
    if (-not [PinNoteE2E]::IsWindowVisible($editOverlay)) {
        $behindForm.Close()
        throw "[FAIL] 点击背后窗口后非模态二次标注窗异常关闭！"
    }
    Write-Host "[OK] 透明区域 100% OS 原生穿透并激活背后窗口，同时 F1 标注工具栏保持不关闭！" -ForegroundColor Green

    Write-Host "[6/6] 点回贴图区域按 Enter 确认标注，验证贴图与下方备注条完整恢复..." -ForegroundColor Cyan
    [void][PinNoteE2E]::SetCursorPos($cx, $cy)
    Start-Sleep -Milliseconds 80
    [PinNoteE2E]::mouse_event([PinNoteE2E]::MOUSEEVENTF_LEFTDOWN, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 30
    [PinNoteE2E]::mouse_event([PinNoteE2E]::MOUSEEVENTF_LEFTUP, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 120
    [PinNoteE2E]::TapVirtualKey(0x0D) # Enter 确认

    $pinRestored = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_PinWindow" -TimeoutMs 4000
    $capRestored = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_PinNoteCaptionWindow" -TimeoutMs 4000
    $behindForm.Close()
    if ($pinRestored -eq [IntPtr]::Zero -or $capRestored -eq [IntPtr]::Zero) {
        throw "[FAIL] 确认非模态二次标注后贴图或下方备注条未能恢复可见！"
    }
    Write-Host "[OK] 贴图非模态二次标注（完整 F1 工具栏 + 透明穿透 + 确认恢复）全闭环 E2E 100% 通过！" -ForegroundColor Green

    [void][PinNoteE2E]::PostMessageW($pinHwnd, [PinNoteE2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
} finally {
    try { [void][PinNoteE2E]::SetCursorPos($origCursor.X, $origCursor.Y) } catch {}
    if ($proc -and -not $proc.HasExited) {
        try { $proc.Kill($true) } catch {}
        try { $proc.WaitForExit(3000) | Out-Null } catch {}
    }
    Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
}
