#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Tools3000 L2 声明式自动基准与 N 轮 OLS 斜率泄漏检测引擎 (Declarative Benchmark & Leak-Slope Runner)

.DESCRIPTION
    基于单一事实源注册表 tests/benchmark/scenarios_registry.json 驱动全部压测与斜率测漏：
      - -RunMode Bench     : 外挂复用原版 tests/benchmark/memory_bench/measure_memory.ps1 (经 -ReadySignalFile
                             与 -StopSignalFile 零竞态握手)，100% 保持与 25 条竞品基线完全相同的采集口径；
      - -RunMode LeakSlope : 在独立隔离沙箱 (--lifecycle-test-instance --no-elevate + TOOLS3000_DATA_ROOT) 中
                             遵循“先预热 (warmupIterations >= 1) 再测 N 轮增量斜率 (OLS Slope + ΔEvent/N)”铁律，
                             保护温热缓存不被冷态硬阈值误杀，同时精准拦截线性泄漏、自有僵尸与 DLL 污染；
      - -RunMode Both      : 顺序执行 Bench 与 LeakSlope；
      - -DryRun            : 纯离线无头校验模式（零 GUI、零键鼠、零进程启动），校验注册表 Schema、
                             Profile 继承、全部动作原语、assets_kit SHA-256 一致性、竞品基线匹配与 OLS 算法。
#>
[CmdletBinding()]
param(
    [ValidateSet("Bench", "LeakSlope", "Both")]
    [string]$RunMode = "LeakSlope",

    [string]$RegistryPath = "",
    [string[]]$Scenarios = @(),
    [string[]]$Tags = @(),
    [int]$LeakIterations = 0,
    [string]$VersionLabel = "",
    [string]$ExePath = "",
    [string]$OutputDir = "",
    [switch]$CommitToBaseline,
    [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($RegistryPath)) {
    $RegistryPath = Join-Path $ProjectRoot "tests\benchmark\scenarios_registry.json"
}
$RegistryPath = [System.IO.Path]::GetFullPath($RegistryPath)
if (-not (Test-Path -LiteralPath $RegistryPath -PathType Leaf)) {
    throw "[ERROR] 找不到声明式场景注册表: $RegistryPath"
}

$MeasureScript = Join-Path $ProjectRoot "tests\benchmark\memory_bench\measure_memory.ps1"
$HygieneScript = Join-Path $ProjectRoot "scripts\gates\Invoke-KernelResourceHygieneAudit.ps1"

if ([string]::IsNullOrWhiteSpace($VersionLabel)) {
    $verFile = Join-Path $ProjectRoot "VERSION"
    $verRaw = if (Test-Path -LiteralPath $verFile) { (Get-Content -LiteralPath $verFile -Raw).Trim() } else { "dev" }
    $VersionLabel = "v$verRaw"
}
if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $ExePath = Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"
}
if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $stamp = Get-Date -Format "yyyyMMdd_HHmmss"
    $OutputDir = Join-Path $ProjectRoot "artifacts\benchmark_auto\$stamp"
}

# ==============================================================================
# 1. 通用数学与判定纯函数（OLS 最小二乘回归斜率 + 双门禁泄漏评估）
# ==============================================================================
function Compute-OlsSlope {
    param([double[]]$Series)
    $arr = @($Series)
    $n = $arr.Count
    if ($n -lt 2) {
        return [PSCustomObject]@{
            count     = $n
            slope     = 0.0
            intercept = if ($n -eq 1) { [math]::Round($arr[0], 4) } else { 0.0 }
            r2        = 0.0
            meanDelta = 0.0
            netDelta  = 0.0
        }
    }

    $sumX = 0.0; $sumY = 0.0
    for ($k = 0; $k -lt $n; $k++) {
        $sumX += $k
        $sumY += $arr[$k]
    }
    $meanX = $sumX / $n
    $meanY = $sumY / $n

    $sxx = 0.0; $sxy = 0.0; $syy = 0.0
    for ($k = 0; $k -lt $n; $k++) {
        $dx = $k - $meanX
        $dy = $arr[$k] - $meanY
        $sxx += $dx * $dx
        $sxy += $dx * $dy
        $syy += $dy * $dy
    }

    $slope = if ($sxx -gt 0.0) { $sxy / $sxx } else { 0.0 }
    $intercept = $meanY - $slope * $meanX
    $r2 = if ($syy -gt 1e-9 -and $sxx -gt 0.0) {
        $r = $sxy / [math]::Sqrt($sxx * $syy)
        [math]::Min(1.0, [math]::Max(0.0, $r * $r))
    } else {
        0.0
    }
    $netDelta = $arr[$n - 1] - $arr[0]
    $meanDelta = $netDelta / ($n - 1)

    return [PSCustomObject]@{
        count     = $n
        slope     = [math]::Round($slope, 4)
        intercept = [math]::Round($intercept, 4)
        r2        = [math]::Round($r2, 4)
        meanDelta = [math]::Round($meanDelta, 4)
        netDelta  = [math]::Round($netDelta, 4)
    }
}

function Evaluate-LeakSlopeBudget {
    param(
        [object[]]$Samples,
        [double]$PeakPrivWsMB,
        [PSCustomObject]$FinalAudit,
        [PSCustomObject]$FinalMemory,
        [hashtable]$Budget
    )

    $handlesSeries = @($Samples | ForEach-Object { [double]$_.handles })
    $eventsSeries = @($Samples | ForEach-Object { [double]$_.eventHandles })
    $gdiSeries = @($Samples | ForEach-Object { [double]$_.gdi })
    $userSeries = @($Samples | ForEach-Object { [double]$_.user })

    $olsHandles = Compute-OlsSlope -Series $handlesSeries
    $olsEvents = Compute-OlsSlope -Series $eventsSeries
    $olsGdi = Compute-OlsSlope -Series $gdiSeries
    $olsUser = Compute-OlsSlope -Series $userSeries

    $failures = New-Object System.Collections.Generic.List[string]

    # 1. 零容忍内核卫生红线：0 自有僵尸线程/进程 + 0 主进程禁用模块
    if ($Budget.requireZeroSelfZombies) {
        $zThrArr = @($FinalAudit.selfOwnedZombieThreads)
        $zProcArr = @($FinalAudit.selfOwnedZombieProcesses)
        if ($zThrArr.Count -gt 0) {
            $zDesc = ($zThrArr | ForEach-Object { "PID=$($_.ownerPid)/TID=$($_.threadId)/Mod=$($_.ownerModuleName)/Start=$($_.startAddressHex)" }) -join ", "
            $failures.Add("selfOwnedZombieThreads=$($zThrArr.Count) (要求 0: $zDesc)")
        }
        if ($zProcArr.Count -gt 0) {
            $zpDesc = ($zProcArr | ForEach-Object { "PID=$($_.ownerPid)->Target=$($_.targetPid)/$($_.targetImagePath)" }) -join ", "
            $failures.Add("selfOwnedZombieProcesses=$($zProcArr.Count) (要求 0: $zpDesc)")
        }
    }
    if ($Budget.requireZeroForbiddenDlls) {
        $fDlls = @($FinalAudit.forbiddenDlls)
        if ($fDlls.Count -gt 0) {
            $dllNames = ($fDlls | ForEach-Object { $_.dll }) -join ","
            $failures.Add("forbiddenHostDlls=[$dllNames] (要求 0)")
        }
    }

    # 2. 预热后 N 轮线性增量斜率红线（OLS Slope + Δ/N 双口径 + 尾部严格平台化防冷启阶跃误报）
    #    注：仅当至少存在 4 个采样点 (S0..S3+) 且从 S1 到 S_last 净增量 <= 0 且尾部回归斜率 <= 0.25（容忍 ±1 内核瞬时抖动）时，
    #    判定为「一次性懒加载冷启阶跃后严格平台化（0 泄漏）」，避免误杀 Slint/DirectWrite/线程池首次建池；
    #    只要 S1..S_last 仍存在持续正增长，100% 严格按预算 FAIL 拦截，绝不放过任何真泄漏。
    $isStrictlyPlateauedAfterS1 = {
        param([double[]]$Series)
        if ($Series.Count -lt 4) { return $false }
        $tailNet = $Series[$Series.Count - 1] - $Series[1]
        if ($tailNet -gt 0.0) { return $false }
        $tailSlice = @($Series[1..($Series.Count - 1)])
        $tailOls = Compute-OlsSlope -Series $tailSlice
        if ($tailOls.slope -gt 0.25) { return $false }
        return $true
    }

    $effHandlesSlope = [math]::Min($olsHandles.meanDelta, $olsHandles.slope)
    if ((-not (& $isStrictlyPlateauedAfterS1 $handlesSeries)) -and ($effHandlesSlope -gt $Budget.maxHandlesPerIter -or $olsHandles.meanDelta -gt ($Budget.maxHandlesPerIter * 1.5))) {
        $failures.Add("Handles斜率超限: meanDelta=$($olsHandles.meanDelta)/iter, olsSlope=$($olsHandles.slope)/iter (R2=$($olsHandles.r2), 上限=$($Budget.maxHandlesPerIter))")
    }
    if ((-not (& $isStrictlyPlateauedAfterS1 $eventsSeries)) -and ($olsEvents.meanDelta -gt $Budget.maxEventHandlesPerIter)) {
        $failures.Add("Event句柄增量超限: ΔEvent/N=$($olsEvents.meanDelta)/iter, olsSlope=$($olsEvents.slope)/iter (上限=$($Budget.maxEventHandlesPerIter))")
    }
    if ((-not (& $isStrictlyPlateauedAfterS1 $gdiSeries)) -and ($olsGdi.meanDelta -gt $Budget.maxGdiPerIter)) {
        $failures.Add("GDI对象增量超限: ΔGDI/N=$($olsGdi.meanDelta)/iter (上限=$($Budget.maxGdiPerIter))")
    }
    if ((-not (& $isStrictlyPlateauedAfterS1 $userSeries)) -and ($olsUser.meanDelta -gt $Budget.maxUserPerIter)) {
        $failures.Add("USER对象增量超限: ΔUSER/N=$($olsUser.meanDelta)/iter (上限=$($Budget.maxUserPerIter))")
    }

    # 3. 物理内存 PrivWS 回收率校验（基于预热后 S0，绝不与冷态比较）
    $s0PrivWs = if ($Samples.Count -gt 0) { [double]$Samples[0].privWsMB } else { 0.0 }
    $finalPrivWs = [double]$FinalMemory.privWsMB
    $peakDelta = [math]::Max(0.0, $PeakPrivWsMB - $s0PrivWs)
    $allowedByDrift = $s0PrivWs + [double]$Budget.privWsMaxDriftOverWarmupMB
    $allowedByRecovery = $s0PrivWs + $peakDelta * (1.0 - ([double]$Budget.privWsRecoveryMinPct / 100.0))
    $allowedPrivWs = [math]::Max($allowedByDrift, $allowedByRecovery)
    if ($finalPrivWs -gt $allowedPrivWs) {
        $failures.Add(("PrivWS未按期回收: final={0:N2}MB > allowed={1:N2}MB (S0={2:N2}MB, Peak={3:N2}MB)" -f $finalPrivWs, $allowedPrivWs, $s0PrivWs, $PeakPrivWsMB))
    }

    # 4. 可选 DeepOCR 显存归零断言
    if ($Budget.ContainsKey("expectVramZeroMaxMB") -and $null -ne $Budget.expectVramZeroMaxMB) {
        $finalVram = [double]$FinalMemory.vramMB
        if ($finalVram -gt [double]$Budget.expectVramZeroMaxMB) {
            $failures.Add(("GPU VRAM未归零: final={0:N2}MB > ceiling={1:N2}MB" -f $finalVram, $Budget.expectVramZeroMaxMB))
        }
    }

    return [PSCustomObject]@{
        passed         = ($failures.Count -eq 0)
        failures       = @($failures.ToArray())
        olsHandles     = $olsHandles
        olsEvents      = $olsEvents
        olsGdi         = $olsGdi
        olsUser        = $olsUser
        s0PrivWsMB     = [math]::Round($s0PrivWs, 2)
        peakPrivWsMB   = [math]::Round($PeakPrivWsMB, 2)
        finalPrivWsMB  = [math]::Round($finalPrivWs, 2)
        finalVramMB    = [math]::Round([double]$FinalMemory.vramMB, 2)
    }
}

# ==============================================================================
# 2. 注册表解析、Profile 继承展平与资产 SHA-256 核验
# ==============================================================================
function Resolve-MergedProfile {
    param($ProfilesObj, [string]$ProfileKey)
    $chain = New-Object System.Collections.Generic.List[object]
    $seen = [System.Collections.Generic.HashSet[string]]::new()
    $cur = $ProfileKey
    while (-not [string]::IsNullOrWhiteSpace($cur)) {
        if ($seen.Contains($cur)) { throw "[ERROR] Profile 存在循环继承: $cur" }
        [void]$seen.Add($cur)
        $prop = $ProfilesObj.PSObject.Properties[$cur]
        if (-not $prop) { throw "[ERROR] Profile 不存在: $cur" }
        $chain.Insert(0, $prop.Value)
        $extProp = $prop.Value.PSObject.Properties["extends"]
        $cur = if ($extProp) { [string]$extProp.Value } else { "" }
    }

    $mergedPatch = @{}
    $label = ""
    $assertDemandStart = $false
    foreach ($node in $chain) {
        if ($node.PSObject.Properties["label"]) { $label = [string]$node.label }
        if ($node.PSObject.Properties["assertDemandStart"] -and $node.assertDemandStart) { $assertDemandStart = $true }
        if ($node.PSObject.Properties["configPatch"] -and $node.configPatch) {
            foreach ($p in $node.configPatch.PSObject.Properties) {
                $mergedPatch[$p.Name] = $p.Value
            }
        }
    }
    return [PSCustomObject]@{
        key               = $ProfileKey
        label             = $label
        assertDemandStart = $assertDemandStart
        configPatch       = $mergedPatch
    }
}

function Verify-AssetsKitIntegrity {
    param($Registry)
    $assetsRoot = Join-Path $ProjectRoot $Registry.assetsKitRoot
    $manifestPath = Join-Path $ProjectRoot $Registry.assetsManifest
    if (-not (Test-Path -LiteralPath $assetsRoot -PathType Container)) {
        throw "[ERROR] assetsKitRoot 目录不存在: $assetsRoot"
    }
    if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
        throw "[ERROR] assetsManifest 文件不存在: $manifestPath"
    }

    $manifestDoc = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $shaMap = @{}
    foreach ($item in $manifestDoc.assets_kit_manifest) {
        $norm = ([string]$item.rel_path) -replace '\\', '/'
        $shaMap[$norm] = ([string]$item.sha256).ToLowerInvariant()
    }

    $checkedSet = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($sc in $Registry.scenarios) {
        if ($sc.PSObject.Properties["assets"] -and $sc.assets) {
            foreach ($a in $sc.assets) { [void]$checkedSet.Add((([string]$a) -replace '\\', '/')) }
        }
        foreach ($listName in @("setupSteps", "steps", "teardownSteps")) {
            if ($sc.PSObject.Properties[$listName] -and $sc.$listName) {
                foreach ($st in $sc.$listName) {
                    if ($st.PSObject.Properties["asset"] -and $st.asset) {
                        [void]$checkedSet.Add((([string]$st.asset) -replace '\\', '/'))
                    }
                }
            }
        }
    }

    $verifiedCount = 0
    foreach ($rel in $checkedSet) {
        $full = Join-Path $assetsRoot ($rel -replace '/', '\')
        if (-not (Test-Path -LiteralPath $full -PathType Leaf)) {
            throw "[ERROR] 基准素材文件缺失: $full"
        }
        if (-not $shaMap.ContainsKey($rel)) {
            throw "[ERROR] 基准素材未在 RAW_ENVIRONMENT_AND_VERSIONS.json 中登记 SHA-256: $rel"
        }
        $actualSha = (Get-FileHash -LiteralPath $full -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actualSha -ne $shaMap[$rel]) {
            throw "[ERROR] 基准素材 SHA-256 校验不匹配 ($rel): expected=$($shaMap[$rel]), actual=$actualSha"
        }
        $verifiedCount++
    }
    return $verifiedCount
}

# ==============================================================================
# 3. 动作原语策略分发器 (13 个稳定原子原语，DryRun 零 GUI 副作用)
# ==============================================================================
$Win32MsgMap = @{
    "WM_CLOSE"                        = 0x0010
    "WM_TOOLS3000_SHOW_SETTINGS"      = 0x8065
    "WM_ACCESSIBILITY_INVOKE_TOOLBAR" = 0x804A
    "WM_WK_EXEC_ACTION"               = 0x8002
}

function Initialize-GuiAutomationNative {
    if ("Tools3000AutoInput" -as [type]) { return }
    Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

public static class Tools3000AutoInput {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    private struct INPUT {
        public uint type;
        public InputUnion u;
    }

    [StructLayout(LayoutKind.Explicit)]
    private struct InputUnion {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MOUSEINPUT {
        public int dx, dy;
        public uint mouseData, dwFlags, time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct KEYBDINPUT {
        public ushort wVk, wScan;
        public uint dwFlags, time;
        public IntPtr dwExtraInfo;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindowW(string lpClassName, string lpWindowName);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetClassNameW(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool IsIconic(IntPtr hWnd);

    [DllImport("user32.dll")]
    private static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr dpiContext);

    [DllImport("user32.dll")]
    public static extern bool SetCursorPos(int X, int Y);

    [DllImport("user32.dll")]
    private static extern uint MapVirtualKeyW(uint uCode, uint uMapType);

    [DllImport("user32.dll")]
    private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);

    private const uint INPUT_MOUSE = 0;
    private const uint INPUT_KEYBOARD = 1;
    private const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    private const uint MOUSEEVENTF_LEFTUP = 0x0004;
    private const uint MOUSEEVENTF_RIGHTDOWN = 0x0008;
    private const uint MOUSEEVENTF_RIGHTUP = 0x0010;
    private const uint MOUSEEVENTF_WHEEL = 0x0800;
    private const uint KEYEVENTF_KEYUP = 0x0002;
    private const uint KEYEVENTF_UNICODE = 0x0004;
    public const uint WM_HOTKEY = 0x0312;

    public static IntPtr FindWindowByClassForPid(string className, uint targetPid, bool requireVisible) {
        IntPtr found = IntPtr.Zero;
        var sb = new StringBuilder(256);
        EnumWindows((hWnd, lParam) => {
            if (targetPid > 0) {
                uint pid = 0;
                GetWindowThreadProcessId(hWnd, out pid);
                if (pid != targetPid) return true;
            }
            if (requireVisible && !IsWindowVisible(hWnd)) return true;
            sb.Clear();
            int len = GetClassNameW(hWnd, sb, sb.Capacity);
            if (len > 0 && string.Equals(sb.ToString(0, len), className, StringComparison.Ordinal)) {
                found = hWnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowForPids(uint[] pids) {
        if (pids == null || pids.Length == 0) return IntPtr.Zero;
        var set = new HashSet<uint>(pids);
        IntPtr found = IntPtr.Zero;
        EnumWindows((hWnd, lParam) => {
            uint pid = 0;
            GetWindowThreadProcessId(hWnd, out pid);
            if (!set.Contains(pid)) return true;
            if (!IsWindowVisible(hWnd) || IsIconic(hWnd)) return true;
            RECT rc;
            if (GetWindowRect(hWnd, out rc) && (rc.Right - rc.Left) >= 120 && (rc.Bottom - rc.Top) >= 60) {
                found = hWnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static bool HasVisibleWindowForPids(uint[] pids) {
        return FindVisibleWindowForPids(pids) != IntPtr.Zero;
    }

    public static void DragMouse(int x1, int y1, int x2, int y2, int steps, bool rightButton) {
        steps = Math.Max(2, steps);
        SetCursorPos(x1, y1);
        System.Threading.Thread.Sleep(40);
        SendMouseFlag(rightButton ? MOUSEEVENTF_RIGHTDOWN : MOUSEEVENTF_LEFTDOWN, 0);
        for (int i = 1; i <= steps; i++) {
            int cx = x1 + (int)Math.Round((x2 - x1) * (double)i / steps);
            int cy = y1 + (int)Math.Round((y2 - y1) * (double)i / steps);
            SetCursorPos(cx, cy);
            System.Threading.Thread.Sleep(15);
        }
        SendMouseFlag(rightButton ? MOUSEEVENTF_RIGHTUP : MOUSEEVENTF_LEFTUP, 0);
    }

    public static void SendWheel(int delta) {
        SendMouseFlag(MOUSEEVENTF_WHEEL, (uint)delta);
    }

    private static void SendMouseFlag(uint flag, uint data) {
        var inp = new INPUT[1];
        inp[0].type = INPUT_MOUSE;
        inp[0].u.mi.dwFlags = flag;
        inp[0].u.mi.mouseData = data;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void SendVkChord(ushort[] vks) {
        if (vks == null || vks.Length == 0) return;
        for (int i = 0; i < vks.Length; i++) {
            var down = new INPUT[1];
            down[0].type = INPUT_KEYBOARD;
            down[0].u.ki.wVk = vks[i];
            down[0].u.ki.wScan = (ushort)MapVirtualKeyW(vks[i], 0);
            SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
            System.Threading.Thread.Sleep(20);
        }
        System.Threading.Thread.Sleep(35);
        for (int i = vks.Length - 1; i >= 0; i--) {
            var up = new INPUT[1];
            up[0].type = INPUT_KEYBOARD;
            up[0].u.ki.wVk = vks[i];
            up[0].u.ki.wScan = (ushort)MapVirtualKeyW(vks[i], 0);
            up[0].u.ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
            System.Threading.Thread.Sleep(20);
        }
    }

    public static void SendDoubleTapVk(ushort vk) {
        SendVkChord(new ushort[] { vk });
        System.Threading.Thread.Sleep(110);
        SendVkChord(new ushort[] { vk });
    }

    public static void SendUnicodeText(string text) {
        if (string.IsNullOrEmpty(text)) return;
        foreach (char ch in text) {
            var inp = new INPUT[2];
            inp[0].type = INPUT_KEYBOARD;
            inp[0].u.ki.wScan = ch;
            inp[0].u.ki.dwFlags = KEYEVENTF_UNICODE;
            inp[1].type = INPUT_KEYBOARD;
            inp[1].u.ki.wScan = ch;
            inp[1].u.ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
            SendInput(2, inp, Marshal.SizeOf(typeof(INPUT)));
            System.Threading.Thread.Sleep(10);
        }
    }
}
"@ -ErrorAction Stop
    try { [void][Tools3000AutoInput]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}
}

$VkMap = @{
    "Ctrl"  = 0x11; "Alt" = 0x12; "Shift" = 0x10; "Win" = 0x5B
    "Enter" = 0x0D; "Esc" = 0x1B; "Space" = 0x20; "Tab" = 0x09
    "F1" = 0x70; "F2" = 0x71; "F3" = 0x72; "F4" = 0x73; "F5" = 0x74; "F6" = 0x75
    "A" = 0x41; "C" = 0x43; "G" = 0x47; "L" = 0x4C; "O" = 0x4F; "Q" = 0x51; "R" = 0x52; "S" = 0x53; "T" = 0x54; "V" = 0x56
}

$DefaultHotkeyChords = @{
    "Screenshot"  = "F1"
    "Search"      = "Alt+Space"
    "RecordVideo" = "Ctrl+Shift+R"
    "RecordGif"   = "Ctrl+Shift+R"
    "Ocr"         = "Ctrl+Shift+O"
    "PinPaste"    = "F3"
    "Clipboard"   = "Alt+V"
    "Spotlight"   = "Double+Ctrl"
}

$HotkeyRegistryNameMap = @{
    "Screenshot"  = "Screenshot"
    "Search"      = "Toggle Search"
    "RecordVideo" = "Record"
    "RecordGif"   = "Record"
    "Ocr"         = "OCR"
    "PinPaste"    = "Pin Paste"
    "Clipboard"   = "Toggle Clipboard"
    "Spotlight"   = "Toggle Spotlight"
}

function Try-GetRegisteredHotkeyId {
    param([string]$LogPath, [string]$RegName, [int]$TimeoutMs = 4500)
    if ([string]::IsNullOrWhiteSpace($LogPath) -or [string]::IsNullOrWhiteSpace($RegName)) { return $null }
    $pattern = 'name=' + [regex]::Escape($RegName) + ',\s*def=.*\bid=(\d+)'
    $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
    while ([DateTime]::UtcNow -lt $deadline) {
        if (Test-Path -LiteralPath $LogPath -PathType Leaf) {
            try {
                $fs = [System.IO.FileStream]::new($LogPath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
                try {
                    $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
                    $txt = $sr.ReadToEnd()
                } finally { $fs.Dispose() }
                $m = [regex]::Matches($txt, $pattern)
                if ($m.Count -gt 0) {
                    return [int]$m[$m.Count - 1].Groups[1].Value
                }
            } catch {}
        }
        Start-Sleep -Milliseconds 100
    }
    return $null
}

function Resolve-VkChord([string]$ChordText) {
    $parts = $ChordText -split '\+'
    $vks = New-Object System.Collections.Generic.List[uint16]
    foreach ($p in $parts) {
        $k = $p.Trim()
        if ($VkMap.ContainsKey($k)) {
            $vks.Add([uint16]$VkMap[$k])
        } elseif ($k.Length -eq 1) {
            $vks.Add([uint16][char]::ToUpperInvariant($k[0]))
        } else {
            throw "[ERROR] 未识别的按键令牌: $k (chord=$ChordText)"
        }
    }
    return $vks.ToArray()
}

$StepHandlers = @{
    "open_asset" = {
        param($Step, $Ctx)
        $assetAbs = Join-Path $Ctx.assetsRoot (([string]$Step.asset) -replace '/', '\')
        if (-not (Test-Path -LiteralPath $assetAbs -PathType Leaf)) {
            throw "[ERROR] open_asset 资产不存在: $assetAbs"
        }
        $viewer = if ($Step.PSObject.Properties["viewer"]) { [string]$Step.viewer } else { "" }
        $picasaExe = Join-Path (Split-Path -Parent $Ctx.exePath) "Tools3000_Picasa_Viewer.exe"
        if ($viewer -eq "picasa" -and (Test-Path -LiteralPath $picasaExe)) {
            $alreadyShowingSame = $false
            if ($Ctx.PSObject.Properties["lastPicasaAsset"] -and $Ctx.lastPicasaAsset -eq $assetAbs) {
                foreach ($curHp in $Ctx.spawnedHelpers) {
                    if ($curHp -and -not $curHp.HasExited) { $alreadyShowingSame = $true; break }
                }
            }
            if (-not $alreadyShowingSame) {
                for ($hi = 0; $hi -lt $Ctx.spawnedHelpers.Count; $hi++) {
                    $oldHp = $Ctx.spawnedHelpers[$hi]
                    if ($oldHp -and -not $oldHp.HasExited) {
                        try { $oldHp.Kill($true) } catch {}
                    }
                }
                $Ctx.spawnedHelpers.Clear()
                $p = Start-Process -FilePath $picasaExe -ArgumentList @("`"$assetAbs`"") -PassThru
                $Ctx.spawnedHelpers.Add($p) | Out-Null
                if ($Ctx.PSObject.Properties["lastPicasaAsset"]) {
                    $Ctx.lastPicasaAsset = $assetAbs
                } else {
                    $Ctx | Add-Member -NotePropertyName "lastPicasaAsset" -NotePropertyValue $assetAbs -Force
                }
            }
        } else {
            $targetUrl = $assetAbs
            if ($Step.PSObject.Properties["anchor"] -and $Step.anchor) {
                $uri = ([System.Uri]$assetAbs).AbsoluteUri + [string]$Step.anchor
                $targetUrl = $uri
            }
            Start-Process -FilePath $targetUrl | Out-Null
        }
        $waitMs = if ($Step.PSObject.Properties["waitMs"]) { [int]$Step.waitMs } else { 800 }
        Start-Sleep -Milliseconds $waitMs
    }

    "invoke_hotkey" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $name = [string]$Step.name
        $dispatched = $false
        $rootPidVal = if ($Ctx.PSObject.Properties["rootPid"]) { [uint32]$Ctx.rootPid } else { [uint32]0 }
        $logPathVal = if ($Ctx.PSObject.Properties["logPath"]) { [string]$Ctx.logPath } else { "" }
        if ($rootPidVal -gt 0 -and -not [string]::IsNullOrWhiteSpace($logPathVal) -and $HotkeyRegistryNameMap.ContainsKey($name)) {
            $regName = $HotkeyRegistryNameMap[$name]
            $hkId = Try-GetRegisteredHotkeyId -LogPath $logPathVal -RegName $regName -TimeoutMs 4000
            if ($null -ne $hkId) {
                $msgHwnd = [Tools3000AutoInput]::FindWindowByClassForPid("Tools3000_MessageWindow", $rootPidVal, $false)
                if ($msgHwnd -ne [IntPtr]::Zero) {
                    [void][Tools3000AutoInput]::PostMessageW($msgHwnd, [Tools3000AutoInput]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
                    $dispatched = $true
                }
            }
        }
        if (-not $dispatched) {
            $chord = if ($Step.PSObject.Properties["keys"] -and $Step.keys) { [string]$Step.keys } elseif ($DefaultHotkeyChords.ContainsKey($name)) { $DefaultHotkeyChords[$name] } else { throw "[ERROR] 未知热键名: $name" }
            if ($chord -match '^Double\+(.+)$') {
                $vkArr = Resolve-VkChord $Matches[1]
                [Tools3000AutoInput]::SendDoubleTapVk($vkArr[0])
            } else {
                [Tools3000AutoInput]::SendVkChord((Resolve-VkChord $chord))
            }
        }
        Start-Sleep -Milliseconds 180
    }

    "post_app_msg" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $cls = if ($Step.PSObject.Properties["class"]) { [string]$Step.class } else { "" }
        $procName = if ($Step.PSObject.Properties["processName"]) { [string]$Step.processName } else { "" }
        $msgName = [string]$Step.msg
        $msgId = if ($Win32MsgMap.ContainsKey($msgName)) { [uint32]$Win32MsgMap[$msgName] } else { [uint32]$msgName }
        $wParam = if ($Step.PSObject.Properties["wParam"]) { [IntPtr][int64]$Step.wParam } else { [IntPtr]::Zero }
        $lParam = if ($Step.PSObject.Properties["lParam"]) { [IntPtr][int64]$Step.lParam } else { [IntPtr]::Zero }
        $rootPidVal = if ($Ctx.PSObject.Properties["rootPid"]) { [uint32]$Ctx.rootPid } else { [uint32]0 }
        $hwnd = [IntPtr]::Zero
        if (-not [string]::IsNullOrEmpty($cls)) {
            if ($rootPidVal -gt 0) { $hwnd = [Tools3000AutoInput]::FindWindowByClassForPid($cls, $rootPidVal, $false) }
            if ($hwnd -eq [IntPtr]::Zero) { $hwnd = [Tools3000AutoInput]::FindWindowW($cls, $null) }
        } elseif (-not [string]::IsNullOrEmpty($procName)) {
            # 按进程名精准定位目标可见窗口句柄投递消息，彻底消除全局 Alt+F4 误关前景宿主程序风险
            $targetPids = @()
            if ($rootPidVal -gt 0) {
                $targetPids = @(Get-CimInstance Win32_Process -Filter "Name='$procName.exe' AND ParentProcessId=$rootPidVal" -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.ProcessId })
            }
            if ($targetPids.Count -eq 0) {
                $targetPids = @(Get-Process -Name $procName -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.Id })
            }
            if ($targetPids.Count -gt 0) {
                $hwnd = [Tools3000AutoInput]::FindVisibleWindowForPids([uint32[]]$targetPids)
            }
        }
        if ($hwnd -ne [IntPtr]::Zero) {
            [void][Tools3000AutoInput]::PostMessageW($hwnd, $msgId, $wParam, $lParam)
        }
    }

    "wait_window" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $timeoutMs = if ($Step.PSObject.Properties["timeoutMs"]) { [int]$Step.timeoutMs } else { 4000 }
        $wantVisible = if ($Step.PSObject.Properties["visible"]) { [bool]$Step.visible } else { $true }
        $cls = if ($Step.PSObject.Properties["class"]) { [string]$Step.class } else { "" }
        $procName = if ($Step.PSObject.Properties["processName"]) { [string]$Step.processName } else { "" }
        $rootPidVal = if ($Ctx.PSObject.Properties["rootPid"]) { [uint32]$Ctx.rootPid } else { [uint32]0 }
        $deadline = [DateTime]::UtcNow.AddMilliseconds($timeoutMs)
        while ([DateTime]::UtcNow -lt $deadline) {
            $isVis = $false
            if (-not [string]::IsNullOrEmpty($cls)) {
                $h = if ($rootPidVal -gt 0) { [Tools3000AutoInput]::FindWindowByClassForPid($cls, $rootPidVal, $true) } else { [IntPtr]::Zero }
                if ($h -eq [IntPtr]::Zero -and $rootPidVal -eq 0) {
                    $h2 = [Tools3000AutoInput]::FindWindowW($cls, $null)
                    $isVis = ($h2 -ne [IntPtr]::Zero) -and [Tools3000AutoInput]::IsWindowVisible($h2)
                } else {
                    $isVis = ($h -ne [IntPtr]::Zero)
                }
            } elseif (-not [string]::IsNullOrEmpty($procName)) {
                $pids = @(Get-Process -Name $procName -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.Id })
                $isVis = ($pids.Count -gt 0) -and [Tools3000AutoInput]::HasVisibleWindowForPids($pids)
            }
            if ($isVis -eq $wantVisible) { return }
            Start-Sleep -Milliseconds 60
        }
        throw "[ERROR] wait_window 超时 (${timeoutMs}ms): class=$cls, processName=$procName, wantVisible=$wantVisible"
    }

    "drag_client" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $h = [Tools3000AutoInput]::FindWindowW([string]$Step.class, $null)
        $ox = 0; $oy = 0
        if ($h -ne [IntPtr]::Zero) {
            $rc = New-Object Tools3000AutoInput+RECT
            if ([Tools3000AutoInput]::GetWindowRect($h, [ref]$rc)) {
                $ox = $rc.Left; $oy = $rc.Top
            }
        }
        $steps = if ($Step.PSObject.Properties["steps"]) { [int]$Step.steps } else { 8 }
        [Tools3000AutoInput]::DragMouse($ox + [int]$Step.x1, $oy + [int]$Step.y1, $ox + [int]$Step.x2, $oy + [int]$Step.y2, $steps, $false)
    }

    "drag_screen" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $steps = if ($Step.PSObject.Properties["steps"]) { [int]$Step.steps } else { 8 }
        [Tools3000AutoInput]::DragMouse([int]$Step.x1, [int]$Step.y1, [int]$Step.x2, [int]$Step.y2, $steps, $false)
    }

    "right_drag_screen" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $steps = if ($Step.PSObject.Properties["steps"]) { [int]$Step.steps } else { 10 }
        [Tools3000AutoInput]::DragMouse([int]$Step.x1, [int]$Step.y1, [int]$Step.x2, [int]$Step.y2, $steps, $true)
    }

    "send_keys" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        [Tools3000AutoInput]::SendVkChord((Resolve-VkChord ([string]$Step.keys)))
        Start-Sleep -Milliseconds 100
    }

    "type_text" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        [Tools3000AutoInput]::SendUnicodeText([string]$Step.text)
    }

    "mouse_wheel" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $delta = [int]$Step.delta
        $repeat = if ($Step.PSObject.Properties["repeat"]) { [int]$Step.repeat } else { 1 }
        $intervalMs = if ($Step.PSObject.Properties["intervalMs"]) { [int]$Step.intervalMs } else { 100 }
        for ($i = 0; $i -lt $repeat; $i++) {
            [Tools3000AutoInput]::SendWheel($delta)
            Start-Sleep -Milliseconds $intervalMs
        }
    }

    "clipboard_inject" = {
        param($Step, $Ctx)
        $assetAbs = Join-Path $Ctx.assetsRoot (([string]$Step.asset) -replace '/', '\')
        if (-not (Test-Path -LiteralPath $assetAbs -PathType Leaf)) {
            throw "[ERROR] clipboard_inject 资产不存在: $assetAbs"
        }
        $txt = Get-Content -LiteralPath $assetAbs -Raw -Encoding UTF8
        Set-Clipboard -Value $txt
    }

    "sleep" = {
        param($Step, $Ctx)
        Start-Sleep -Milliseconds ([int]$Step.ms)
    }

    "worker_invoke" = {
        param($Step, $Ctx)
        $workerName = [string]$Step.worker
        $timeoutMs = if ($Step.PSObject.Properties["timeoutMs"]) { [int]$Step.timeoutMs } else { 5000 }
        $argList = @("--worker=$workerName")
        if ($Step.PSObject.Properties["asset"] -and $Step.asset) {
            $assetAbs = Join-Path $Ctx.assetsRoot (([string]$Step.asset) -replace '/', '\')
            $argList += "`"$assetAbs`""
        }
        $p = Start-Process -FilePath $Ctx.exePath -ArgumentList $argList -PassThru -WindowStyle Hidden
        if (-not $p.WaitForExit($timeoutMs)) {
            try { $p.Kill($true) } catch {}
        }
    }
}

function Invoke-StepSequence {
    param($Steps, $Ctx)
    if (-not $Steps) { return }
    foreach ($st in $Steps) {
        $act = [string]$st.action
        if (-not $StepHandlers.ContainsKey($act)) {
            throw "[ERROR] 不支持的动作原语: $act"
        }
        & $StepHandlers[$act] $st $Ctx
    }
}

# ==============================================================================
# 4. 读取注册表与筛选待执行场景
# ==============================================================================
$registry = Get-Content -LiteralPath $RegistryPath -Raw -Encoding UTF8 | ConvertFrom-Json
if ($registry.'$schemaVersion' -ne 1) {
    throw "[ERROR] 不支持的注册表 schemaVersion: $($registry.'$schemaVersion')"
}

$selected = @($registry.scenarios)
if ($Scenarios -and $Scenarios.Count -gt 0) {
    $wantSet = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($s in $Scenarios) {
        foreach ($tok in ([string]$s -split '[,;\s]+')) {
            if (-not [string]::IsNullOrWhiteSpace($tok)) { [void]$wantSet.Add($tok.Trim()) }
        }
    }
    $selected = @($selected | Where-Object { $wantSet.Contains([string]$_.id) })
    if ($selected.Count -eq 0) {
        throw "[ERROR] -Scenarios 未匹配任何场景: $($Scenarios -join ',')"
    }
}
if ($Tags -and $Tags.Count -gt 0) {
    $tagSet = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($t in $Tags) {
        foreach ($tok in ([string]$t -split '[,;\s]+')) {
            if (-not [string]::IsNullOrWhiteSpace($tok)) { [void]$tagSet.Add($tok.Trim()) }
        }
    }
    $selected = @($selected | Where-Object {
        $scTags = @($_.tags)
        $matched = $false
        foreach ($st in $scTags) { if ($tagSet.Contains([string]$st)) { $matched = $true; break } }
        $matched
    })
    if ($selected.Count -eq 0) {
        throw "[ERROR] -Tags 未匹配任何场景: $($Tags -join ',')"
    }
}

# ==============================================================================
# 5. -DryRun 纯离线无头校验模式（绝不启动任何 GUI / Tools3000 进程）
# ==============================================================================
if ($DryRun) {
    Write-Host "[INFO] [DRY-RUN] 开始离线校验声明式基准注册表与动作原语契约 (RunMode=$RunMode, Version=$VersionLabel)..." -ForegroundColor Cyan

    # 5.1 校验所有 Profile 继承链
    $profileCount = 0
    foreach ($pProp in $registry.profiles.PSObject.Properties) {
        $null = Resolve-MergedProfile -ProfilesObj $registry.profiles -ProfileKey $pProp.Name
        $profileCount++
    }

    # 5.2 校验所有场景动作原语与字段
    $seenIds = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $totalSteps = 0
    $leakEnabledCount = 0
    foreach ($sc in $selected) {
        $id = [string]$sc.id
        if (-not $seenIds.Add($id)) { throw "[ERROR] 重复场景 ID: $id" }
        $null = Resolve-MergedProfile -ProfilesObj $registry.profiles -ProfileKey ([string]$sc.profile)
        foreach ($listName in @("setupSteps", "steps", "teardownSteps")) {
            if ($sc.PSObject.Properties[$listName] -and $sc.$listName) {
                foreach ($st in $sc.$listName) {
                    $act = [string]$st.action
                    if (-not $StepHandlers.ContainsKey($act)) {
                        throw "[ERROR] 场景 $id.$listName 包含未注册动作原语: $act"
                    }
                    $totalSteps++
                }
            }
        }
        if ($sc.PSObject.Properties["leakCheck"] -and $sc.leakCheck -and $sc.leakCheck.enabled) {
            $leakEnabledCount++
        }
    }

    # 5.3 校验 assets_kit 磁盘存在性与 SHA-256 哈希一致
    $verifiedAssets = Verify-AssetsKitIntegrity -Registry $registry

    # 5.4 校验竞品基线 CSV 引用完整性
    $baselineCsvPath = Join-Path $ProjectRoot $registry.competitorBaselineCsv
    if (-not (Test-Path -LiteralPath $baselineCsvPath -PathType Leaf)) {
        throw "[ERROR] 找不到竞品基线 CSV: $baselineCsvPath"
    }
    $baselineRows = @(Import-Csv -LiteralPath $baselineCsvPath -Encoding UTF8)
    $baselineSet = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($r in $baselineRows) { [void]$baselineSet.Add("$($r.App)::$($r.Scenario)") }
    $competitorLinkCount = 0
    foreach ($sc in $selected) {
        if ($sc.PSObject.Properties["competitorMatches"] -and $sc.competitorMatches) {
            foreach ($cm in $sc.competitorMatches) {
                $k = "$($cm.app)::$($cm.scenario)"
                if (-not $baselineSet.Contains($k)) {
                    throw "[ERROR] 场景 $($sc.id) 引用的竞品基线不存在: $k"
                }
                $competitorLinkCount++
            }
        }
    }

    # 5.5 校验依赖脚本存在性（measure_memory.ps1 + Invoke-KernelResourceHygieneAudit.ps1）与原生自动化 P/Invoke 编译
    if (-not (Test-Path -LiteralPath $MeasureScript -PathType Leaf)) { throw "[ERROR] 缺失采样器脚本: $MeasureScript" }
    if (-not (Test-Path -LiteralPath $HygieneScript -PathType Leaf)) { throw "[ERROR] 缺失内核卫生审计脚本: $HygieneScript" }
    Initialize-GuiAutomationNative

    # 5.6 内置 OLS 斜率与泄漏双门禁数学自检（纯内存零副作用）
    $flatOls = Compute-OlsSlope -Series @(100, 100, 101, 100, 101, 100)
    if ([math]::Abs($flatOls.slope) -gt 0.5) { throw "[ERROR] OLS 平稳序列斜率异常: $($flatOls.slope)" }
    $leakOls = Compute-OlsSlope -Series @(100, 110, 120, 130, 140, 150)
    if ([math]::Abs($leakOls.slope - 10.0) -gt 0.01 -or $leakOls.r2 -lt 0.99) {
        throw "[ERROR] OLS 线性泄漏斜率异常: slope=$($leakOls.slope), r2=$($leakOls.r2)"
    }

    Write-Host ("[OK] [DRY-RUN] 声明式自动压测离线校验 100% 通过: scenarios={0} (leakEnabled={1}), profiles={2}, steps={3}, actions={4}, assetsShaVerified={5}, competitorLinks={6}, olsSelfTest=OK" -f `
        $selected.Count, $leakEnabledCount, $profileCount, $totalSteps, $StepHandlers.Count, $verifiedAssets, $competitorLinkCount) -ForegroundColor Green
    exit 0
}

# ==============================================================================
# 6. 实机执行路径 (Bench / LeakSlope / Both)
# ==============================================================================
if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    throw "[ERROR] 找不到待测主程序二进制: $ExePath"
}
New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
$verifiedAssets = Verify-AssetsKitIntegrity -Registry $registry
Write-Host "[INFO] 基准素材 SHA-256 校验通过 ($verifiedAssets 个素材) | Version=$VersionLabel | RunMode=$RunMode" -ForegroundColor Cyan

$assetsRootAbs = Join-Path $ProjectRoot $registry.assetsKitRoot
$benchResults = New-Object System.Collections.Generic.List[object]
$leakResults = New-Object System.Collections.Generic.List[object]

function Get-EffectiveExcludePids {
    param([object]$PrePids, [object]$Helpers)
    $set = [System.Collections.Generic.HashSet[int]]::new()
    if ($null -ne $PrePids) {
        foreach ($ep in $PrePids) {
            if ($null -ne $ep -and [int]$ep -gt 0) { [void]$set.Add([int]$ep) }
        }
    }
    if ($null -ne $Helpers) {
        foreach ($hp in $Helpers) {
            if ($null -ne $hp) {
                try {
                    if (-not $hp.HasExited -and $hp.Id -gt 0) { [void]$set.Add([int]$hp.Id) }
                } catch {}
            }
        }
    }
    [int[]]$outArr = New-Object int[] $set.Count
    $set.CopyTo($outArr)
    [Array]::Sort($outArr)
    return ,$outArr
}

function Invoke-HygieneJsonSnapshot {
    param([int]$TargetPid, [int[]]$ExcludeList, [string]$AuditProfile, [string]$BinDir)
    $args = @(
        "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $HygieneScript,
        "-Mode", "LiveTree", "-Profile", $AuditProfile, "-BinDirectory", $BinDir, "-EmitJson"
    )
    if ($TargetPid -gt 0) { $args += @("-RootPid", $TargetPid) }
    if ($ExcludeList -and $ExcludeList.Count -gt 0) { $args += @("-ExcludePids", ($ExcludeList -join ",")) }
    $raw = & pwsh.exe @args 2>$null
    $text = ($raw -join "`n").Trim()
    if ([string]::IsNullOrWhiteSpace($text)) {
        throw "[ERROR] Invoke-KernelResourceHygieneAudit.ps1 未返回 JSON"
    }
    return ($text | ConvertFrom-Json)
}

function Sample-TreePrivWsAndVram {
    param([int]$RootPid)
    # 轻量采样进程树物理独占内存与显存（复用 Win32 计数）
    $all = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'Tools3000%'" -ErrorAction SilentlyContinue)
    $treeIds = [System.Collections.Generic.HashSet[int]]::new()
    if ($RootPid -gt 0) { [void]$treeIds.Add($RootPid) }
    $changed = $true
    while ($changed) {
        $changed = $false
        foreach ($p in $all) {
            if (-not $treeIds.Contains([int]$p.ProcessId) -and $treeIds.Contains([int]$p.ParentProcessId)) {
                [void]$treeIds.Add([int]$p.ProcessId)
                $changed = $true
            }
        }
    }
    $wsTotal = 0.0
    foreach ($perf in @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "Name LIKE 'Tools3000%'" -ErrorAction SilentlyContinue)) {
        if ($treeIds.Count -eq 0 -or $treeIds.Contains([int]$perf.IDProcess)) {
            $wsTotal += ([double]$perf.WorkingSetPrivate / 1MB)
        }
    }
    $vramTotal = 0.0
    try {
        foreach ($row in @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue)) {
            if ($row.Name -match '^pid_(\d+)_' -and ($treeIds.Count -eq 0 -or $treeIds.Contains([int]$Matches[1]))) {
                $vramTotal += ([double]$row.DedicatedUsage / 1MB)
            }
        }
    } catch {}
    return [PSCustomObject]@{
        privWsMB = [math]::Round($wsTotal, 2)
        vramMB   = [math]::Round($vramTotal, 2)
    }
}

# 6.1 Bench 模式：100% 复用原版 measure_memory.ps1 + Ready/Stop 零竞态握手
if ($RunMode -eq "Bench" -or $RunMode -eq "Both") {
    $benchOutDir = if ($CommitToBaseline) { Join-Path $ProjectRoot "tests\benchmark\memory_bench\results" } else { Join-Path $OutputDir "bench_results" }
    New-Item -ItemType Directory -Path $benchOutDir -Force | Out-Null

    foreach ($sc in $selected) {
        if ($sc.measureMode -eq "LeakOnly") { continue }
        $prof = Resolve-MergedProfile -ProfilesObj $registry.profiles -ProfileKey ([string]$sc.profile)
        $sigDir = Join-Path $OutputDir ("sig_" + $sc.id)
        New-Item -ItemType Directory -Path $sigDir -Force | Out-Null
        $readySig = Join-Path $sigDir "ready.json"
        $stopSig = Join-Path $sigDir "stop.flag"
        Remove-Item -LiteralPath $readySig, $stopSig -Force -ErrorAction SilentlyContinue

        $mArgs = @(
            "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $MeasureScript,
            "-Mode", ([string]$sc.measureMode),
            "-App", "Tools3000",
            "-Profile", "$VersionLabel-$($prof.label)",
            "-Scenario", ([string]$sc.scenarioName),
            "-OutputDir", $benchOutDir,
            "-ReadySignalFile", $readySig,
            "-StopSignalFile", $stopSig
        )
        if ($sc.measureMode -eq "Idle" -and $sc.PSObject.Properties["idleSeconds"]) {
            $mArgs += @("-IdleSeconds", [int]$sc.idleSeconds)
        }
        if ($sc.PSObject.Properties["skipLongIdle"] -and $sc.skipLongIdle) {
            $mArgs += "-SkipLongIdle"
        }
        if ($sc.PSObject.Properties["longIdleSeconds"] -and $sc.longIdleSeconds) {
            $mArgs += @("-LongIdleSeconds", [int]$sc.longIdleSeconds)
        }

        $ctx = [PSCustomObject]@{
            assetsRoot     = $assetsRootAbs
            exePath        = $ExePath
            spawnedHelpers = New-Object System.Collections.Generic.List[object]
        }

        Write-Host "[INFO] [BENCH] 启动场景 $($sc.id): $($sc.scenarioName)" -ForegroundColor Cyan
        if ($sc.PSObject.Properties["setupSteps"] -and $sc.setupSteps) {
            Invoke-StepSequence -Steps $sc.setupSteps -Ctx $ctx
        }

        $samplerProc = Start-Process -FilePath "pwsh.exe" -ArgumentList $mArgs -PassThru -WindowStyle Hidden
        try {
            $readyDeadline = [DateTime]::UtcNow.AddSeconds(25)
            while (-not (Test-Path -LiteralPath $readySig) -and -not $samplerProc.HasExited -and [DateTime]::UtcNow -lt $readyDeadline) {
                Start-Sleep -Milliseconds 100
            }
            if (-not (Test-Path -LiteralPath $readySig)) {
                throw "[ERROR] 场景 $($sc.id) 等待 measure_memory.ps1 T0 ReadySignalFile 超时"
            }

            if ($sc.measureMode -eq "Phase" -and $sc.steps) {
                Invoke-StepSequence -Steps $sc.steps -Ctx $ctx
                [System.IO.File]::WriteAllText($stopSig, "stop", [System.Text.UTF8Encoding]::new($false))
            }
            $samplerProc.WaitForExit()
            if ($samplerProc.ExitCode -ne 0) {
                throw "[ERROR] measure_memory.ps1 退出码异常 ($($samplerProc.ExitCode)): $($sc.id)"
            }
        } finally {
            foreach ($hp in $ctx.spawnedHelpers) {
                if ($hp -and -not $hp.HasExited) { try { $hp.Kill($true) } catch {} }
            }
        }

        $hygieneSnap = Invoke-HygieneJsonSnapshot -TargetPid 0 -ExcludeList @() -AuditProfile "E2eActive" -BinDir (Split-Path -Parent $ExePath)
        $benchResults.Add([PSCustomObject]@{
            id            = $sc.id
            scenarioName  = $sc.scenarioName
            profile       = $prof.label
            hygienePassed = $hygieneSnap.passed
            hygieneTotals = $hygieneSnap.totals
        })
    }
}

# 6.2 LeakSlope 模式：独立隔离沙箱 + 预热后 N 轮 OLS 斜率泄漏判定
if ($RunMode -eq "LeakSlope" -or $RunMode -eq "Both") {
    $leakDef = $registry.defaults.leakSlope
    $binDir = Split-Path -Parent $ExePath
    $prePids = @(Get-Process -Name "Tools3000*" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)

    foreach ($sc in $selected) {
        if (-not ($sc.PSObject.Properties["leakCheck"] -and $sc.leakCheck -and $sc.leakCheck.enabled)) {
            continue
        }
        $lc = $sc.leakCheck
        $warmupN = if ($lc.PSObject.Properties["warmupIterations"]) { [int]$lc.warmupIterations } else { [int]$leakDef.warmupIterations }
        $measureN = if ($LeakIterations -gt 0) { $LeakIterations } elseif ($lc.PSObject.Properties["measuredIterations"]) { [int]$lc.measuredIterations } else { [int]$leakDef.measuredIterations }
        $settleSec = if ($lc.PSObject.Properties["interIterSettleSec"]) { [int]$lc.interIterSettleSec } else { [int]$leakDef.interIterSettleSec }
        $postCoolSec = if ($lc.PSObject.Properties["postCooldownSec"]) { [int]$lc.postCooldownSec } else { [int]$leakDef.postCooldownSec }

        $budget = @{
            maxHandlesPerIter           = if ($lc.PSObject.Properties["maxHandlesPerIter"]) { [double]$lc.maxHandlesPerIter } else { [double]$leakDef.maxHandlesPerIter }
            maxEventHandlesPerIter      = if ($lc.PSObject.Properties["maxEventHandlesPerIter"]) { [double]$lc.maxEventHandlesPerIter } else { [double]$leakDef.maxEventHandlesPerIter }
            maxGdiPerIter               = if ($lc.PSObject.Properties["maxGdiPerIter"]) { [double]$lc.maxGdiPerIter } else { [double]$leakDef.maxGdiPerIter }
            maxUserPerIter              = if ($lc.PSObject.Properties["maxUserPerIter"]) { [double]$lc.maxUserPerIter } else { [double]$leakDef.maxUserPerIter }
            requireZeroSelfZombies      = [bool]$leakDef.requireZeroSelfZombies
            requireZeroForbiddenDlls    = [bool]$leakDef.requireZeroForbiddenDlls
            privWsRecoveryMinPct        = [double]$leakDef.privWsRecoveryMinPct
            privWsMaxDriftOverWarmupMB  = [double]$leakDef.privWsMaxDriftOverWarmupMB
            expectVramZeroMaxMB         = if ($lc.PSObject.Properties["expectVramZeroMaxMB"]) { [double]$lc.expectVramZeroMaxMB } else { $null }
        }

        $sandboxRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("tools3000_leak_" + $sc.id + "_" + $PID)
        $sandboxLocal = Join-Path $sandboxRoot "LocalAppData"
        $sandboxRoaming = Join-Path $sandboxRoot "RoamingAppData"
        $sandboxData = Join-Path $sandboxRoot "Tools3000Data"
        New-Item -ItemType Directory -Path $sandboxLocal, $sandboxRoaming, (Join-Path $sandboxData "config"), (Join-Path $sandboxData "logs") -Force | Out-Null

        # 写入隔离沙箱安全基线配置（禁用提权/自启/检查更新/首次引导，并按需开启全插件与聚光灯）
        $sandboxCfg = [ordered]@{
            general = [ordered]@{ runAsAdmin = $false; autoStart = $false }
            updates = [ordered]@{ autoCheck = $false }
            capture = [ordered]@{ firstRunGuideDismissed = $true; showShortcutHints = $false }
            plugins = [ordered]@{
                capture   = [ordered]@{ enabled = $true }
                clipboard = [ordered]@{ enabled = $true }
                gesture   = [ordered]@{ enabled = $true }
                search    = [ordered]@{ enabled = $true }
                spotlight = [ordered]@{ enabled = $true }
            }
        }
        $profInfo = Resolve-MergedProfile -ProfilesObj $registry.profiles -ProfileKey ([string]$sc.profile)
        if ($profInfo.configPatch.ContainsKey("ocr")) {
            $sandboxCfg["ocr"] = $profInfo.configPatch["ocr"]
        }
        [System.IO.File]::WriteAllText(
            (Join-Path $sandboxData "config\config.json"),
            ($sandboxCfg | ConvertTo-Json -Depth 8),
            [System.Text.UTF8Encoding]::new($false)
        )

        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $ExePath
        $psi.Arguments = "--lifecycle-test-instance --no-elevate"
        $psi.WorkingDirectory = $binDir
        $psi.UseShellExecute = $false
        $psi.EnvironmentVariables["LOCALAPPDATA"] = $sandboxLocal
        $psi.EnvironmentVariables["APPDATA"] = $sandboxRoaming
        $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $sandboxData
        $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_ALLOW_INJECTED_MOUSE"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"

        Write-Host "[INFO] [LEAK] 场景 $($sc.id): 预热 $warmupN 轮 -> 测量 $measureN 轮斜率 (settle=${settleSec}s, cooldown=${postCoolSec}s)" -ForegroundColor Cyan
        $proc = [System.Diagnostics.Process]::Start($psi)
        $ctx = [PSCustomObject]@{
            assetsRoot     = $assetsRootAbs
            exePath        = $ExePath
            rootPid        = [uint32]$proc.Id
            logPath        = (Join-Path $sandboxData "logs\tools3000.log")
            spawnedHelpers = New-Object System.Collections.Generic.List[object]
        }

        try {
            Initialize-GuiAutomationNative
            $bootDeadline = [DateTime]::UtcNow.AddSeconds(10)
            while ([DateTime]::UtcNow -lt $bootDeadline) {
                if ([Tools3000AutoInput]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$proc.Id, $false) -ne [IntPtr]::Zero) { break }
                Start-Sleep -Milliseconds 120
            }
            Start-Sleep -Milliseconds 1500
            if ($sc.PSObject.Properties["setupSteps"] -and $sc.setupSteps) {
                Invoke-StepSequence -Steps $sc.setupSteps -Ctx $ctx
            }

            # 预热轮次（消除首次加载温热缓存台阶，保护手势/DComp 响应速度）
            for ($w = 1; $w -le $warmupN; $w++) {
                Invoke-StepSequence -Steps $sc.steps -Ctx $ctx
                Start-Sleep -Seconds $settleSec
            }

            $samples = New-Object System.Collections.Generic.List[object]
            $s0Audit = Invoke-HygieneJsonSnapshot -TargetPid $proc.Id -ExcludeList (Get-EffectiveExcludePids -PrePids $prePids -Helpers $ctx.spawnedHelpers) -AuditProfile "LeakSlope" -BinDir $binDir
            $s0Mem = Sample-TreePrivWsAndVram -RootPid $proc.Id
            $samples.Add([PSCustomObject]@{
                iter         = 0
                handles      = [int]$s0Audit.totals.handles
                eventHandles = [int]$s0Audit.totals.eventHandles
                gdi          = [int]$s0Audit.totals.gdi
                user         = [int]$s0Audit.totals.user
                privWsMB     = $s0Mem.privWsMB
                vramMB       = $s0Mem.vramMB
            })
            $peakPrivWs = [double]$s0Mem.privWsMB

            for ($k = 1; $k -le $measureN; $k++) {
                Invoke-StepSequence -Steps $sc.steps -Ctx $ctx
                $midMem = Sample-TreePrivWsAndVram -RootPid $proc.Id
                if ($midMem.privWsMB -gt $peakPrivWs) { $peakPrivWs = $midMem.privWsMB }
                Start-Sleep -Seconds $settleSec
                $skAudit = Invoke-HygieneJsonSnapshot -TargetPid $proc.Id -ExcludeList (Get-EffectiveExcludePids -PrePids $prePids -Helpers $ctx.spawnedHelpers) -AuditProfile "LeakSlope" -BinDir $binDir
                $skMem = Sample-TreePrivWsAndVram -RootPid $proc.Id
                $samples.Add([PSCustomObject]@{
                    iter         = $k
                    handles      = [int]$skAudit.totals.handles
                    eventHandles = [int]$skAudit.totals.eventHandles
                    gdi          = [int]$skAudit.totals.gdi
                    user         = [int]$skAudit.totals.user
                    privWsMB     = $skMem.privWsMB
                    vramMB       = $skMem.vramMB
                })
            }

            Start-Sleep -Seconds $postCoolSec
            $finalAudit = Invoke-HygieneJsonSnapshot -TargetPid $proc.Id -ExcludeList (Get-EffectiveExcludePids -PrePids $prePids -Helpers $ctx.spawnedHelpers) -AuditProfile "LeakSlope" -BinDir $binDir
            $finalMem = Sample-TreePrivWsAndVram -RootPid $proc.Id
            $eval = Evaluate-LeakSlopeBudget -Samples $samples.ToArray() -PeakPrivWsMB $peakPrivWs -FinalAudit $finalAudit -FinalMemory $finalMem -Budget $budget

            $leakResults.Add([PSCustomObject]@{
                id                 = $sc.id
                scenarioName       = $sc.scenarioName
                passed             = $eval.passed
                evaluation         = $eval
                samples            = $samples.ToArray()
                handleHistogramEnd = $finalAudit.handleTypeHistogram
            })

            if ($eval.passed) {
                Write-Host ("[OK] [LEAK/{0}] 通过: Handles斜率={1}/iter, ΔEvent/N={2}, ΔGDI/N={3}, ΔUSER/N={4}, PrivWS={5}->{6}MB" -f `
                    $sc.id, $eval.olsHandles.slope, $eval.olsEvents.meanDelta, $eval.olsGdi.meanDelta, $eval.olsUser.meanDelta, $eval.s0PrivWsMB, $eval.finalPrivWsMB) -ForegroundColor Green
            } else {
                Write-Host ("[ERROR] [LEAK/{0}] 失败: {1}" -f $sc.id, ($eval.failures -join "; ")) -ForegroundColor Red
            }
        } catch {
            $errMsg = $_.Exception.Message
            $posLine = if ($_.InvocationInfo) { $_.InvocationInfo.ScriptLineNumber } else { 0 }
            $posText = if ($_.InvocationInfo) { ($_.InvocationInfo.Line).Trim() } else { "" }
            Write-Host ("[ERROR] [LEAK/{0}] 场景执行异常（已记录并继续后续场景）: {1} (line={2}: {3})" -f $sc.id, $errMsg, $posLine, $posText) -ForegroundColor Red
            $logTail = ""
            if (Test-Path -LiteralPath $ctx.logPath -PathType Leaf) {
                try {
                    $logTail = (Get-Content -LiteralPath $ctx.logPath -Tail 12 -ErrorAction SilentlyContinue) -join " | "
                } catch {}
            }
            $zeroOls = [PSCustomObject]@{ count = 0; slope = 0; intercept = 0; r2 = 0; meanDelta = 0; netDelta = 0 }
            $leakResults.Add([PSCustomObject]@{
                id                 = $sc.id
                scenarioName       = $sc.scenarioName
                passed             = $false
                evaluation         = [PSCustomObject]@{
                    passed         = $false
                    failures       = @("SCENARIO_EXCEPTION: $errMsg")
                    olsHandles     = $zeroOls
                    olsEvents      = $zeroOls
                    olsGdi         = $zeroOls
                    olsUser        = $zeroOls
                    s0PrivWsMB     = 0
                    peakPrivWsMB   = 0
                    finalPrivWsMB  = 0
                    finalVramMB    = 0
                }
                samples            = @()
                handleHistogramEnd = @{}
                errorLogTail       = $logTail
            })
        } finally {
            foreach ($hp in $ctx.spawnedHelpers) {
                if ($hp -and -not $hp.HasExited) { try { $hp.Kill($true) } catch {} }
            }
            if ($proc -and -not $proc.HasExited) {
                try { [void]$proc.CloseMainWindow() } catch {}
                if (-not $proc.WaitForExit(3000)) { try { $proc.Kill($true) } catch {} }
            }
            Start-Sleep -Milliseconds 300
            & $HygieneScript -Mode PostExitOrphanCheck -RootPid $proc.Id -Profile LeakSlope -BinDirectory $binDir -ExcludePids $prePids -KillOrphans | Out-Null
            Remove-Item -LiteralPath $sandboxRoot -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

# ==============================================================================
# 7. 输出汇总 JSON 与 Markdown 报表
# ==============================================================================
$allLeakFailed = @($leakResults | Where-Object { -not $_.passed })
$allBenchFailed = @($benchResults | Where-Object { -not $_.hygienePassed })
$overallPassed = ($allLeakFailed.Count -eq 0) -and ($allBenchFailed.Count -eq 0)

$summary = [PSCustomObject]@{
    generatedAtUtc = [DateTime]::UtcNow.ToString("o")
    versionLabel   = $VersionLabel
    runMode        = $RunMode
    overallPassed  = $overallPassed
    benchResults   = $benchResults.ToArray()
    leakResults    = $leakResults.ToArray()
}

$summaryJsonPath = Join-Path $OutputDir "auto_benchmark_summary.json"
$reportMdPath = Join-Path $OutputDir "AUTO_BENCHMARK_REPORT.md"
($summary | ConvertTo-Json -Depth 10) | Set-Content -LiteralPath $summaryJsonPath -Encoding UTF8

$mdLines = New-Object System.Collections.Generic.List[string]
$mdLines.Add("# Tools3000 自动化基准与 N 轮斜率资源卫生报告 ($VersionLabel)")
$mdLines.Add("")
$mdLines.Add("- 运行时间 (UTC): $($summary.generatedAtUtc)")
$mdLines.Add("- 运行模式: `$RunMode` | 总体结论: $(if ($overallPassed) { '[OK] PASS' } else { '[ERROR] FAIL' })")
$mdLines.Add("")
if ($leakResults.Count -gt 0) {
    $mdLines.Add("## N 轮斜率泄漏判定汇总（预热后增量 OLS Slope）")
    $mdLines.Add("")
    $mdLines.Add("| 场景 | 结论 | Handles OLS斜率 | ΔEvent/N | ΔGDI/N | ΔUSER/N | PrivWS (S0 -> Peak -> Final) | 失败原因 |")
    $mdLines.Add("| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :--- |")
    foreach ($lr in $leakResults) {
        $ev = $lr.evaluation
        $st = if ($lr.passed) { "[OK]" } else { "[ERROR]" }
        $reason = if ($ev.failures.Count -gt 0) { ($ev.failures -join "; ") } else { "-" }
        $mdLines.Add("| $($lr.id) | $st | $($ev.olsHandles.slope) (R2=$($ev.olsHandles.r2)) | $($ev.olsEvents.meanDelta) | $($ev.olsGdi.meanDelta) | $($ev.olsUser.meanDelta) | $($ev.s0PrivWsMB) -> $($ev.peakPrivWsMB) -> $($ev.finalPrivWsMB) MB | $reason |")
    }
}
$mdLines | Set-Content -LiteralPath $reportMdPath -Encoding UTF8
Write-Host "[INFO] 自动化基准摘要已输出: $summaryJsonPath" -ForegroundColor Cyan

if (-not $overallPassed) {
    exit 1
}
exit 0
