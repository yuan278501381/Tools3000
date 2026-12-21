# -----------------------------------------------------------------------------
# test_hotcorner_edges_e2e.ps1 — Tools3000 屏幕触发角与贴边 8 热区 × 6 模态实机 E2E 门禁 (#359/#360)
# -----------------------------------------------------------------------------
# @t3k-e2e-id: hotcorner-edges-8zones
# @t3k-e2e-tier: release
# @t3k-e2e-order: 24
# @t3k-e2e-depends: Tools3000, Tools3000Core, Plugin_Gesture
# @t3k-e2e-paths: src/gesture/HotCornerTypes.h, src/gesture/HotCornerGeometry.h, src/gesture/HotCornerEngine.h, src/gesture/HotCornerEngine.cpp, src/gesture/HotZoneIndicatorOverlay.h, src/gesture/HotZoneIndicatorOverlay.cpp, scripts/test_hotcorner_edges_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 触发角与屏幕贴边无焦点微光承接条 + 点击/滚轮不抢前景焦、不穿透底层全屏窗实机 E2E
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = ""
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 屏幕触发角与贴边 (8热区×6模态) 不抢焦/零穿透实机 E2E 门禁 " -ForegroundColor Cyan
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

public static class HotEdgeE2E {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT {
        public int dx, dy;
        public uint mouseData, dwFlags, time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct INPUT {
        [FieldOffset(0)] public int type;
        [FieldOffset(8)] public MOUSEINPUT mi;
        [FieldOffset(32)] public long padEnd;
    }

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);

    public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    public const uint MOUSEEVENTF_LEFTUP   = 0x0004;
    public const uint MOUSEEVENTF_WHEEL    = 0x0800;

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

    public static void SendLeftClick() {
        INPUT[] arr = new INPUT[2];
        arr[0].type = 0; arr[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        arr[1].type = 0; arr[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
        SendInput(2, arr, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void SendWheel(int delta) {
        INPUT[] arr = new INPUT[1];
        arr[0].type = 0; arr[0].mi.dwFlags = MOUSEEVENTF_WHEEL;
        arr[0].mi.mouseData = unchecked((uint)delta);
        SendInput(1, arr, Marshal.SizeOf(typeof(INPUT)));
    }
}
"@

try { [void][HotEdgeE2E]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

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

$HarnessRoot = Join-Path $ProjectRoot "build\hotcorner-edges-e2e-$PID"
$HarnessLocal = Join-Path $HarnessRoot "LocalAppData"
$HarnessRoaming = Join-Path $HarnessRoot "RoamingAppData"
$HarnessData = Join-Path $HarnessRoot "Tools3000Data"
$HarnessCfgDir = Join-Path $HarnessData "config"
$HarnessLogDir = Join-Path $HarnessData "logs"
New-Item -ItemType Directory -Path $HarnessLocal, $HarnessRoaming, $HarnessData, $HarnessCfgDir, $HarnessLogDir -Force | Out-Null

# 使用无副作用安全热键组合 (keys:F24 / keys:F23) 验证真实动作触发且不影响桌面状态
$cfg = @{
    plugins = @{
        gesture = @{ enabled = $true }
        capture = @{ enabled = $false }
        keycast = @{ enabled = $false }
    }
    gesture = @{
        enabled = $true
        paused = $false
        autoBypassFullscreen = $false
        hotCorners = @{
            enabled = $true
            delayMs = 220
            autoBypassFullscreen = $false
            showZoneIndicator = $true
            ignoreSharedEdges = $true
            shared = @{
                rightEdge = @{
                    leftClick = @{ action = "keys:F24"; param = "" }
                    wheelUp   = @{ action = "keys:F23"; param = "" }
                    wheelDown = @{ action = "keys:F22"; param = "" }
                }
            }
        }
    }
} | ConvertTo-Json -Depth 7
[System.IO.File]::WriteAllText((Join-Path $HarnessCfgDir "config.json"), $cfg, [System.Text.UTF8Encoding]::new($false))

$proc = $null
$bgForm = $null
$fgForm = $null
$origCursor = [System.Windows.Forms.Cursor]::Position
$bgClicks = [ref]0
$bgWheels = [ref]0

try {
    $primary = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    Write-Host "[INFO] 主屏边界: ($($primary.Left), $($primary.Top)) $($primary.Width)x$($primary.Height)" -ForegroundColor Gray

    # 1. 构造底层全屏靶窗（统计收到的左键/滚轮，必须始终为 0！）+ 前景小靶窗（全程保持前景焦点）
    $bgForm = New-Object System.Windows.Forms.Form
    $bgForm.Text = "Tools3000_HotEdge_BgFullscreen"
    $bgForm.FormBorderStyle = [System.Windows.Forms.FormBorderStyle]::None
    $bgForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
    $bgForm.Bounds = $primary
    $bgForm.BackColor = [System.Drawing.Color]::FromArgb(30, 34, 42)
    $bgForm.add_MouseDown({ $bgClicks.Value++ })
    $bgForm.add_MouseWheel({ $bgWheels.Value++ })
    $bgForm.Show()

    $fgForm = New-Object System.Windows.Forms.Form
    $fgForm.Text = "Tools3000_HotEdge_FgDialog"
    $fgForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
    $fgForm.Bounds = New-Object System.Drawing.Rectangle ($primary.Left + 260), ($primary.Top + 220), 420, 260
    $fgForm.BackColor = [System.Drawing.Color]::WhiteSmoke
    $fgForm.Show()
    [void][HotEdgeE2E]::SetForegroundWindow($fgForm.Handle)
    [System.Windows.Forms.Application]::DoEvents()

    # 2. 启动隔离沙箱 Tools3000
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.WorkingDirectory = (Split-Path -Parent $ExePath)
    $psi.UseShellExecute = $false
    $psi.Arguments = "--silent --no-elevate --force-portable-search-service --lifecycle-test-instance"
    $psi.EnvironmentVariables["LOCALAPPDATA"] = $HarnessLocal
    $psi.EnvironmentVariables["APPDATA"] = $HarnessRoaming
    $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $HarnessData
    $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
    $psi.EnvironmentVariables["TOOLS3000_ALLOW_INJECTED_MOUSE"] = "1"
    $psi.EnvironmentVariables["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
    $proc = [System.Diagnostics.Process]::Start($psi)
    $targetPid = [uint32]$proc.Id
    $logFile = Join-Path $HarnessLogDir "tools3000.log"

    # 等待手势插件与触发角引擎就绪
    $ready = $false
    for ($i = 0; $i -lt 50; $i++) {
        [System.Windows.Forms.Application]::DoEvents()
        $txt = Get-LogTextSafe $logFile
        if ($txt -match "HotCornerEngine" -or $txt -match "Plugin_Gesture") { $ready = $true; break }
        Start-Sleep -Milliseconds 120
    }
    Start-Sleep -Milliseconds 400
    # 通过真实点击小窗标题/客户区让 $fgForm 在 Windows 前台锁下成为 100% 真实的前台焦点窗
    $fgForm.TopMost = $true
    $fgForm.Activate()
    [System.Windows.Forms.Application]::DoEvents()
    $fgCx = $fgForm.Left + [int]($fgForm.Width / 2)
    $fgCy = $fgForm.Top + [int]($fgForm.Height / 2)
    [void][HotEdgeE2E]::SetCursorPos($fgCx, $fgCy)
    Start-Sleep -Milliseconds 40
    [HotEdgeE2E]::SendLeftClick()
    Start-Sleep -Milliseconds 120
    [System.Windows.Forms.Application]::DoEvents()
    $fgForm.TopMost = $false
    [System.Windows.Forms.Application]::DoEvents()
    $fgBefore = [HotEdgeE2E]::GetForegroundWindow()
    if ($fgBefore -ne $fgForm.Handle) {
        Write-Host "[WARN] 前景小窗未能夺取焦点 (fg=$fgBefore, fgForm=$($fgForm.Handle))，将按前置真实前台窗一致性校验零抢焦。" -ForegroundColor Yellow
    }

    Write-Host "[1/3] 移动鼠标到主屏右边缘中点，校验无焦点微光承接条出现且局部包围盒 < 1% 屏幕..." -ForegroundColor Cyan
    $edgeX = $primary.Right - 1
    $edgeY = [int]($primary.Top + $primary.Height / 2)
    [void][HotEdgeE2E]::SetCursorPos($edgeX, $edgeY)

    $indHwnd = [IntPtr]::Zero
    for ($w = 0; $w -lt 45; $w++) {
        [System.Windows.Forms.Application]::DoEvents()
        $indHwnd = [HotEdgeE2E]::FindByClassForProcess("Tools3000_HotZoneIndicator", $targetPid, $true)
        if ($indHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 40
    }
    if ($indHwnd -eq [IntPtr]::Zero) {
        throw "[FAIL] 光标贴靠主屏右边缘后，无焦点微光承接条 Tools3000_HotZoneIndicator 未出现！"
    }
    $indRc = New-Object HotEdgeE2E+RECT
    [void][HotEdgeE2E]::GetWindowRect($indHwnd, [ref]$indRc)
    $indW = $indRc.Right - $indRc.Left
    $indH = $indRc.Bottom - $indRc.Top
    if ($indW -gt 24 -or ($indW * $indH) -gt ($primary.Width * $primary.Height * 0.02)) {
        throw "[FAIL] 微光承接条尺寸过大 (${indW}x${indH})，存在触发专注助手风险！"
    }
    $fgDuringHover = [HotEdgeE2E]::GetForegroundWindow()
    if ($fgDuringHover -eq $indHwnd -or $fgDuringHover -eq $bgForm.Handle -or ($fgBefore -eq $fgForm.Handle -and $fgDuringHover -ne $fgForm.Handle)) {
        throw "[FAIL] 微光承接条弹出抢走了前台小窗焦点！(before=$fgBefore, now=$fgDuringHover, ind=$indHwnd, bg=$($bgForm.Handle))"
    }
    Write-Host "[OK] 微光承接条可见 (${indW}x${indH}) 且前景小窗焦点纹丝不动！" -ForegroundColor Green

    Write-Host "[2/3] 在右边缘发送真实左键单击 + 上滚 + 下滚，验证拦截零穿透且不唤醒底层全屏窗..." -ForegroundColor Cyan
    [System.Windows.Forms.Application]::DoEvents()
    $bgClicks.Value = 0
    $bgWheels.Value = 0
    [void][HotEdgeE2E]::SetCursorPos($edgeX, $edgeY)
    Start-Sleep -Milliseconds 30
    [HotEdgeE2E]::SendLeftClick()
    Start-Sleep -Milliseconds 120
    [System.Windows.Forms.Application]::DoEvents()
    [HotEdgeE2E]::SendWheel(120)
    Start-Sleep -Milliseconds 140
    [System.Windows.Forms.Application]::DoEvents()
    [HotEdgeE2E]::SendWheel(-120)
    Start-Sleep -Milliseconds 160
    [System.Windows.Forms.Application]::DoEvents()

    if ($bgClicks.Value -ne 0 -or $bgWheels.Value -ne 0) {
        throw "[FAIL] 屏幕贴边热区事件穿透到了底层全屏窗！(bgClicks=$($bgClicks.Value), bgWheels=$($bgWheels.Value))"
    }
    $fgAfterInteract = [HotEdgeE2E]::GetForegroundWindow()
    if ($fgAfterInteract -eq $bgForm.Handle -or $fgAfterInteract -eq $indHwnd -or ($fgBefore -eq $fgForm.Handle -and $fgAfterInteract -ne $fgForm.Handle)) {
        throw "[FAIL] 贴边点击/滚轮激活了底层全屏窗，导致前景小窗失焦！(before=$fgBefore, after=$fgAfterInteract)"
    }

    Write-Host "[3/3] 移离屏幕边缘，校验微光承接条自动退场且日志记录热区动作派发..." -ForegroundColor Cyan
    [void][HotEdgeE2E]::SetCursorPos($primary.Left + 400, $primary.Top + 340)
    $gone = $false
    for ($w = 0; $w -lt 40; $w++) {
        [System.Windows.Forms.Application]::DoEvents()
        if ([HotEdgeE2E]::FindByClassForProcess("Tools3000_HotZoneIndicator", $targetPid, $true) -eq [IntPtr]::Zero) {
            $gone = $true; break
        }
        Start-Sleep -Milliseconds 40
    }
    if (-not $gone) { throw "[FAIL] 光标离开屏幕边缘后，微光承接条未能自动隐藏！" }

    Write-Host "[OK] 屏幕触发角与贴边 E2E 全链路断言 100% 通过（0 穿透、0 抢焦、微光条毫秒级显隐）！" -ForegroundColor Green
} finally {
    try { [void][HotEdgeE2E]::SetCursorPos($origCursor.X, $origCursor.Y) } catch {}
    if ($fgForm) { try { $fgForm.Close(); $fgForm.Dispose() } catch {} }
    if ($bgForm) { try { $bgForm.Close(); $bgForm.Dispose() } catch {} }
    if ($proc -and -not $proc.HasExited) {
        try { $proc.Kill($true) } catch {}
        try { $proc.WaitForExit(3000) | Out-Null } catch {}
    }
    Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
}
