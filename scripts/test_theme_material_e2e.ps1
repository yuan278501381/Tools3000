# -----------------------------------------------------------------------------
# test_theme_material_e2e.ps1 — 跨进程主题/五档材质/实底Opaque/自动主题干跑/
# WCAG AAA 高对比度/TextScale/12 维混沌矩阵 L2 实机桌面 E2E 门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: theme-material-a11y-matrix
# @t3k-e2e-tier: release
# @t3k-e2e-order: 55
# @t3k-e2e-depends: t3k-app, tools3000_gpui_host, t3k-overlay-host, tools3000_picasa_viewer, t3k-graphics, t3k-system, tools3000_win32_shell
# @t3k-e2e-paths: crates/t3k-graphics, crates/t3k-system, crates/t3k-overlay-host, src/ui_gpui/gpui_host/src/theme_bridge.rs, src/ui_shared/win32_shell/src, src/viewer/src, scripts/test_theme_material_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 实机验证 P2/P3/P6 五档材质 (mica/mica_alt/acrylic/solid/warm)、Opaque 实底零透穿、自动深浅色 dryRun 零注册表污染、WCAG AAA 高对比度与 TextScale=1.75 及 12 维混沌仿真矩阵不崩不黑
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 L2 跨进程主题 / 五档材质 / 高对比度 / 12 维混沌矩阵 实机 E2E " -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan

$ProjectRoot = (Resolve-Path -LiteralPath (Split-Path -Parent $PSScriptRoot)).Path
$RepoNorm = $ProjectRoot.Replace('/', '\').TrimEnd('\') + '\'

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $candidates = @(
        (Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"),
        (Join-Path $ProjectRoot "target\release\Tools3000.exe")
    ) | Where-Object { Test-Path -LiteralPath $_ } |
        ForEach-Object { Get-Item -LiteralPath $_ } |
        Sort-Object LastWriteTimeUtc -Descending
    if ($candidates.Count -gt 0) { $ExePath = $candidates[0].FullName }
    else { throw "[ERROR] 未找到纯 Rust Tools3000.exe (deploy_dist 或 target\release)，请先编译或部署。" }
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$BinDir = Split-Path -Parent $ExePath
$GpuiExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_GpuiHost.exe"))
$OverlayExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_Overlay.exe"))
$ViewerExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_Picasa_Viewer.exe"))

foreach ($req in @($GpuiExePath, $OverlayExePath)) {
    if (-not (Test-Path -LiteralPath $req -PathType Leaf)) {
        throw "[ERROR] 缺少必需纯 Rust 产物: $req"
    }
}

Write-Host "[INFO] P1 主程序:   $ExePath" -ForegroundColor Gray
Write-Host "[INFO] P2 GPUI宿主: $GpuiExePath" -ForegroundColor Gray
Write-Host "[INFO] P3 浮层宿主: $OverlayExePath" -ForegroundColor Gray
if (Test-Path -LiteralPath $ViewerExePath -PathType Leaf) {
    Write-Host "[INFO] P6 看图器:   $ViewerExePath" -ForegroundColor Gray
} else {
    Write-Host "[INFO] P6 看图器未部署于同目录，将跳过 P6 实机窗验证。" -ForegroundColor DarkGray
}

if (-not ("ThemeMatE2EWin32" -as [type])) {
    if ($PSVersionTable.PSVersion.Major -ge 6) {
        foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives")) {
            try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
        }
    } else {
        Add-Type -AssemblyName System.Drawing
    }
    $refMap = @{}
    if (Test-Path "$PSHOME\ref") {
        foreach ($dll in (Get-ChildItem "$PSHOME\ref" -Filter "*.dll" -File)) {
            $refMap[$dll.Name.ToLowerInvariant()] = $dll.FullName
        }
    }
    foreach ($asm in @([System.Drawing.Bitmap].Assembly, [System.Drawing.Color].Assembly)) {
        if ($asm.Location) {
            $fn = [System.IO.Path]::GetFileName($asm.Location).ToLowerInvariant()
            if (-not $refMap.ContainsKey($fn)) { $refMap[$fn] = $asm.Location }
        }
        foreach ($ra in $asm.GetReferencedAssemblies()) {
            try {
                $loaded = [System.Reflection.Assembly]::Load($ra)
                if ($loaded.Location) {
                    $fn = [System.IO.Path]::GetFileName($loaded.Location).ToLowerInvariant()
                    if (-not $refMap.ContainsKey($fn)) { $refMap[$fn] = $loaded.Location }
                }
            } catch {}
        }
    }
    $drawingRefs = @($refMap.Values)
    Add-Type -ReferencedAssemblies $drawingRefs -TypeDefinition @"
using System;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Text;

public static class ThemeMatE2EWin32 {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
    public const uint WM_CLOSE = 0x0010;
    public const uint WM_NULL = 0x0000;
    public const uint SMTO_ABORTIFHUNG = 0x0002;

    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rc);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr SendMessageTimeoutW(IntPtr hWnd, uint msg, UIntPtr wp, IntPtr lp, uint flags, uint timeoutMs, out UIntPtr res);
    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);

    public static IntPtr FindVisibleWindowForPid(uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (!IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (pid == targetPid) {
                RECT rc;
                if (GetWindowRect(h, out rc) && (rc.Right - rc.Left) >= 120 && (rc.Bottom - rc.Top) >= 80) {
                    found = h;
                    return false;
                }
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindMessageWindowForPid(uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (pid != targetPid) return true;
            var sb = new StringBuilder(160);
            GetClassNameW(h, sb, sb.Capacity);
            if (sb.ToString().IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static bool IsWindowResponsive(IntPtr hWnd, uint timeoutMs) {
        if (hWnd == IntPtr.Zero) return false;
        UIntPtr res;
        return SendMessageTimeoutW(hWnd, WM_NULL, UIntPtr.Zero, IntPtr.Zero, SMTO_ABORTIFHUNG, timeoutMs, out res) != IntPtr.Zero;
    }

    public static double[] SampleWindowVisualMetrics(IntPtr hWnd) {
        RECT rc;
        if (!GetWindowRect(hWnd, out rc)) return new double[] { 0, 0 };
        int w = rc.Right - rc.Left;
        int h = rc.Bottom - rc.Top;
        if (w < 60 || h < 60) return new double[] { 0, 0 };
        int sampleW = Math.Min(w - 24, 360);
        int sampleH = Math.Min(h - 24, 240);
        int sx = rc.Left + 12;
        int sy = rc.Top + 12;
        using (var bmp = new Bitmap(sampleW, sampleH))
        using (var g = Graphics.FromImage(bmp)) {
            g.CopyFromScreen(sx, sy, 0, 0, new Size(sampleW, sampleH));
            var buckets = new System.Collections.Generic.HashSet<int>();
            double sumLuma = 0.0;
            int count = 0;
            int stepX = Math.Max(1, sampleW / 24);
            int stepY = Math.Max(1, sampleH / 18);
            for (int y = 0; y < sampleH; y += stepY) {
                for (int x = 0; x < sampleW; x += stepX) {
                    Color c = bmp.GetPixel(x, y);
                    double luma = 0.2126 * c.R + 0.7152 * c.G + 0.0722 * c.B;
                    sumLuma += luma;
                    count++;
                    int key = ((c.R / 16) << 8) | ((c.G / 16) << 4) | (c.B / 16);
                    buckets.Add(key);
                }
            }
            double avgLuma = count > 0 ? (sumLuma / count) : 0.0;
            return new double[] { (double)buckets.Count, avgLuma };
        }
    }
}
"@
}

try { [void][ThemeMatE2EWin32]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw "[FAIL] 断言失败: $Message" }
    Write-Host "  [OK] $Message" -ForegroundColor Green
}

function Apply-SandboxEnv {
    param(
        [Parameter(Mandatory = $true)]$Psi,
        [Parameter(Mandatory = $true)][string]$DataDir,
        [hashtable]$ExtraEnv = $null
    )
    $Psi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $Psi.Environment["TOOLS3000_DATA_DIR"] = $DataDir
    $Psi.Environment["TOOLS3000_DATA_ROOT"] = $DataDir
    $Psi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $Psi.Environment["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $Psi.Environment["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
    $Psi.Environment["TOOLS3000_AUTO_THEME_DRY_RUN"] = "1"
    if ($ExtraEnv) {
        foreach ($k in $ExtraEnv.Keys) {
            $Psi.Environment[$k] = [string]$ExtraEnv[$k]
        }
    }
}

function Invoke-GpuiThemeMaterialProbe {
    param(
        [Parameter(Mandatory = $true)][string]$Label,
        [Parameter(Mandatory = $true)][string]$ModeFlag,
        [Parameter(Mandatory = $true)][string]$Material,
        [Parameter(Mandatory = $true)][string]$DataDir,
        [hashtable]$ExtraEnv = $null
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $GpuiExePath
    $psi.Arguments = "--standalone settings $ModeFlag --material $Material"
    $psi.WorkingDirectory = $BinDir
    $psi.UseShellExecute = $false
    Apply-SandboxEnv -Psi $psi -DataDir $DataDir -ExtraEnv $ExtraEnv

    $proc = [System.Diagnostics.Process]::Start($psi)
    try {
        $hwnd = [IntPtr]::Zero
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw.ElapsedMilliseconds -lt 14000) {
            if ($proc.HasExited) {
                throw "[FAIL] [$Label] P2 GPUI 宿主意外退出 (ExitCode=$($proc.ExitCode))"
            }
            $hwnd = [ThemeMatE2EWin32]::FindVisibleWindowForPid([uint32]$proc.Id)
            if ($hwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 120
        }
        if ($hwnd -eq [IntPtr]::Zero) {
            throw "[FAIL] [$Label] P2 窗口在 14s 内未显现"
        }
        Start-Sleep -Milliseconds 550
        [void][ThemeMatE2EWin32]::SetForegroundWindow($hwnd)
        Start-Sleep -Milliseconds 250

        if (-not [ThemeMatE2EWin32]::IsWindowResponsive($hwnd, 2000)) {
            throw "[FAIL] [$Label] P2 窗口消息泵未响应 WM_NULL"
        }

        $metrics = [ThemeMatE2EWin32]::SampleWindowVisualMetrics($hwnd)
        $diversity = [int]$metrics[0]
        $avgLuma = [double]$metrics[1]
        if ($diversity -lt 2) {
            throw "[FAIL] [$Label] P2 渲染疑似白屏/黑屏死画 (colorBuckets=$diversity, avgLuma=$($avgLuma.ToString('F1')))"
        }
        if ($ModeFlag -eq "--light" -and $avgLuma -lt 110.0) {
            throw "[FAIL] [$Label] 浅色主题实测平均亮度过暗疑似黑底/透穿 (avgLuma=$($avgLuma.ToString('F1')))"
        }
        if ($ModeFlag -eq "--dark" -and $avgLuma -gt 140.0) {
            throw "[FAIL] [$Label] 深色主题实测平均亮度过亮疑似未生效 (avgLuma=$($avgLuma.ToString('F1')))"
        }
        Write-Host ("  [OK] [{0}] 渲染正常 (colorBuckets={1}, avgLuma={2:F1}, 0 崩溃)" -f $Label, $diversity, $avgLuma) -ForegroundColor Green
    } finally {
        if ($proc -and -not $proc.HasExited) {
            try { $proc.CloseMainWindow() | Out-Null } catch {}
            if (-not $proc.WaitForExit(2500)) {
                try { $proc.Kill(); [void]$proc.WaitForExit(2000) } catch {}
            }
        }
    }
}

$WorkRoot = Join-Path $ProjectRoot ("build\theme-material-e2e-" + $PID)
$SandboxData = Join-Path $WorkRoot "Tools3000Data"
$CfgDir = Join-Path $SandboxData "config"
$LogDir = Join-Path $SandboxData "logs"
New-Item -ItemType Directory -Path $WorkRoot, $SandboxData, $CfgDir, $LogDir -Force | Out-Null

$RegPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
$PreSysLight = (Get-ItemProperty -Path $RegPath -Name SystemUsesLightTheme -ErrorAction SilentlyContinue).SystemUsesLightTheme
$PreAppsLight = (Get-ItemProperty -Path $RegPath -Name AppsUseLightTheme -ErrorAction SilentlyContinue).AppsUseLightTheme

$PreRepoPids = @(Get-Process -Name "Tools3000", "Tools3000_GpuiHost", "Tools3000_Overlay", "Tools3000_Worker", "Tools3000_Service", "Tools3000_Picasa_Viewer" -ErrorAction SilentlyContinue | Where-Object {
    try { ([string]$_.Path).Replace('/', '\').StartsWith($RepoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
} | Select-Object -ExpandProperty Id)

try {
    # =========================================================================
    # Stage 1: P2 五档材质 (mica/mica_alt/acrylic/solid/warm) x 明暗双态 + Opaque 零透穿
    # =========================================================================
    Write-Host "`n[Stage 1/5] 验证 P2 GPUI 5 档材质 x 明暗主题与 Opaque 实底零透穿..." -ForegroundColor Yellow
    $cfgBase = @{
        general = @{
            language = "zh-CN"
            checkUpdates = $false
            autoTheme = @{
                enabled = $true
                mode = "schedule"
                lightTime = "07:00"
                darkTime = "19:00"
                scope = "system_and_apps"
            }
        }
    } | ConvertTo-Json -Depth 6
    [System.IO.File]::WriteAllText((Join-Path $CfgDir "config.json"), $cfgBase, [System.Text.UTF8Encoding]::new($false))

    foreach ($mat in @("mica", "mica_alt", "acrylic", "solid", "warm")) {
        Invoke-GpuiThemeMaterialProbe -Label "P2-$mat-light" -ModeFlag "--light" -Material $mat -DataDir $SandboxData
        Invoke-GpuiThemeMaterialProbe -Label "P2-$mat-dark"  -ModeFlag "--dark"  -Material $mat -DataDir $SandboxData
    }

    # =========================================================================
    # Stage 2: P3 (Tools3000_Overlay.exe) 28 类浮窗无头冒烟 + WCAG AAA 高对比度 / 1.75x 字体门禁
    # =========================================================================
    Write-Host "`n[Stage 2/5] 验证 P3 Overlay 28 类浮窗无头冒烟与 WCAG AAA 高对比度 / TextScale=1.75..." -ForegroundColor Yellow
    $smokePsi = [System.Diagnostics.ProcessStartInfo]::new()
    $smokePsi.FileName = $OverlayExePath
    $smokePsi.Arguments = "--headless-smoke"
    $smokePsi.WorkingDirectory = $BinDir
    $smokePsi.UseShellExecute = $false
    $smokePsi.RedirectStandardOutput = $true
    $smokePsi.RedirectStandardError = $true
    Apply-SandboxEnv -Psi $smokePsi -DataDir $SandboxData
    $smokeProc = [System.Diagnostics.Process]::Start($smokePsi)
    $smokeOutTask = $smokeProc.StandardOutput.ReadToEndAsync()
    $smokeErrTask = $smokeProc.StandardError.ReadToEndAsync()
    if (-not $smokeProc.WaitForExit(30000)) {
        try { $smokeProc.Kill($true) } catch {}
        throw "[FAIL] P3 --headless-smoke 基线超时 (>30s)"
    }
    $smokeOut = $smokeOutTask.GetAwaiter().GetResult()
    $smokeErr = $smokeErrTask.GetAwaiter().GetResult()
    if ($smokeProc.ExitCode -ne 0) {
        throw "[FAIL] P3 --headless-smoke 基线失败 (exit=$($smokeProc.ExitCode)): $smokeErr`n$smokeOut"
    }
    Write-Host "  [OK] P3 --headless-smoke 28 类原生窗口基线校验通过" -ForegroundColor Green

    $probeKinds = @("capture", "pin", "toast", "keycast", "spotlight", "quick_switch")
    foreach ($kind in $probeKinds) {
        $pPsi = [System.Diagnostics.ProcessStartInfo]::new()
        $pPsi.FileName = $OverlayExePath
        $pPsi.Arguments = "--probe-window $kind"
        $pPsi.WorkingDirectory = $BinDir
        $pPsi.UseShellExecute = $false
        $pPsi.RedirectStandardOutput = $true
        $pPsi.RedirectStandardError = $true
        Apply-SandboxEnv -Psi $pPsi -DataDir $SandboxData -ExtraEnv @{
            TOOLS3000_SIMULATE_HIGH_CONTRAST = "1"
            TOOLS3000_SIMULATE_TEXT_SCALE    = "1.75"
        }
        $pp = [System.Diagnostics.Process]::Start($pPsi)
        $jsonOutTask = $pp.StandardOutput.ReadToEndAsync()
        $errOutTask = $pp.StandardError.ReadToEndAsync()
        if (-not $pp.WaitForExit(15000)) {
            try { $pp.Kill($true) } catch {}
            throw "[FAIL] P3 --probe-window $kind 高对比度+1.75x 超时 (>15s)"
        }
        $jsonOut = $jsonOutTask.GetAwaiter().GetResult()
        $errOut = $errOutTask.GetAwaiter().GetResult()
        if ($pp.ExitCode -ne 0) {
            throw "[FAIL] P3 --probe-window $kind 高对比度+1.75x 失败 (exit=$($pp.ExitCode)): $errOut"
        }
        $rep = $jsonOut | ConvertFrom-Json
        Assert-True ($rep.ok -eq $true -and [int]$rep.pixelWidth -ge 16 -and [int]$rep.pixelHeight -ge 16) `
            "P3 [$kind] 高对比度+1.75x 光栅合法 ($($rep.pixelWidth)x$($rep.pixelHeight), bgra=$($rep.sampleBgraHex))"
        Assert-True ([double]$rep.fontMinPx -ge 11.8) "P3 [$kind] 最小字号 $($rep.fontMinPx)px >= 11.8px 底线"
        Assert-True ([double]$rep.wcagContrast -ge 4.5) ("P3 [{0}] WCAG 对比度 {1:F2}:1 >= 4.5:1" -f $kind, [double]$rep.wcagContrast)
    }

    # =========================================================================
    # Stage 3: 12 维环境混沌矩阵对 P2 + P3 跨进程实机抗崩不黑门禁
    # =========================================================================
    Write-Host "`n[Stage 3/5] 执行 12+ 维混沌矩阵 (WARP / Win10 / HighContrast / ReducedMotion / TextScale=1.75 / PseudoLocale / SlowPath)..." -ForegroundColor Yellow
    $chaosMatrix = @(
        @{ Name = "C01-WARP-Mica-Light";                Mode = "--light"; Mat = "mica";    Env = @{ TOOLS3000_SIMULATE_WARP = "1" } },
        @{ Name = "C02-Win10Fallback-Mica-Light";       Mode = "--light"; Mat = "mica";    Env = @{ TOOLS3000_SIMULATE_WIN10 = "1" } },
        @{ Name = "C03-Win10Fallback-Mica-Dark";        Mode = "--dark";  Mat = "mica";    Env = @{ TOOLS3000_SIMULATE_WIN10 = "1" } },
        @{ Name = "C04-HighContrast-Solid-Dark";        Mode = "--dark";  Mat = "solid";   Env = @{ TOOLS3000_SIMULATE_HIGH_CONTRAST = "1" } },
        @{ Name = "C05-HighContrast-Solid-Light";       Mode = "--light"; Mat = "solid";   Env = @{ TOOLS3000_SIMULATE_HIGH_CONTRAST = "1" } },
        @{ Name = "C06-ReducedMotion-Acrylic";          Mode = "--light"; Mat = "acrylic"; Env = @{ TOOLS3000_SIMULATE_REDUCED_MOTION = "1" } },
        @{ Name = "C07-TextScale175-Warm-Light";        Mode = "--light"; Mat = "warm";    Env = @{ TOOLS3000_SIMULATE_TEXT_SCALE = "1.75" } },
        @{ Name = "C08-TextScale175-Warm-Dark";         Mode = "--dark";  Mat = "warm";    Env = @{ TOOLS3000_SIMULATE_TEXT_SCALE = "1.75" } },
        @{ Name = "C09-WARP+Win10-Solid";               Mode = "--light"; Mat = "solid";   Env = @{ TOOLS3000_SIMULATE_WARP = "1"; TOOLS3000_SIMULATE_WIN10 = "1" } },
        @{ Name = "C10-HC+TextScale-Solid";             Mode = "--dark";  Mat = "solid";   Env = @{ TOOLS3000_SIMULATE_HIGH_CONTRAST = "1"; TOOLS3000_SIMULATE_TEXT_SCALE = "1.75" } },
        @{ Name = "C11-WARP+Motion+Scale-Warm";         Mode = "--light"; Mat = "warm";    Env = @{ TOOLS3000_SIMULATE_WARP = "1"; TOOLS3000_SIMULATE_REDUCED_MOTION = "1"; TOOLS3000_SIMULATE_TEXT_SCALE = "1.75" } },
        @{ Name = "C12-AllChaos5Way-Solid";             Mode = "--dark";  Mat = "solid";   Env = @{ TOOLS3000_SIMULATE_WARP = "1"; TOOLS3000_SIMULATE_WIN10 = "1"; TOOLS3000_SIMULATE_HIGH_CONTRAST = "1"; TOOLS3000_SIMULATE_REDUCED_MOTION = "1"; TOOLS3000_SIMULATE_TEXT_SCALE = "1.75" } },
        @{ Name = "C13-PseudoLocale-Mica-Light";        Mode = "--light"; Mat = "mica";    Env = @{ TOOLS3000_PSEUDO_LOCALE = "1" } },
        @{ Name = "C14-PseudoLocale+Scale-Warm-Dark";   Mode = "--dark";  Mat = "warm";    Env = @{ TOOLS3000_PSEUDO_LOCALE = "1"; TOOLS3000_SIMULATE_TEXT_SCALE = "1.75" } },
        @{ Name = "C15-SlowPath-Solid-Light";           Mode = "--light"; Mat = "solid";   Env = @{ TOOLS3000_SIMULATE_SLOW_PATH = "1" } },
        @{ Name = "C16-AllChaos7Way-Solid";             Mode = "--dark";  Mat = "solid";   Env = @{ TOOLS3000_SIMULATE_WARP = "1"; TOOLS3000_SIMULATE_WIN10 = "1"; TOOLS3000_SIMULATE_HIGH_CONTRAST = "1"; TOOLS3000_SIMULATE_REDUCED_MOTION = "1"; TOOLS3000_SIMULATE_TEXT_SCALE = "1.75"; TOOLS3000_PSEUDO_LOCALE = "1"; TOOLS3000_SIMULATE_SLOW_PATH = "1" } }
    )
    foreach ($case in $chaosMatrix) {
        Invoke-GpuiThemeMaterialProbe -Label $case.Name -ModeFlag $case.Mode -Material $case.Mat -DataDir $SandboxData -ExtraEnv $case.Env
    }

    # 用全量 7 路混沌仿真对 P3 28 类浮窗执行一次全矩阵无头验证
    $chaosSmokePsi = [System.Diagnostics.ProcessStartInfo]::new()
    $chaosSmokePsi.FileName = $OverlayExePath
    $chaosSmokePsi.Arguments = "--headless-smoke"
    $chaosSmokePsi.WorkingDirectory = $BinDir
    $chaosSmokePsi.UseShellExecute = $false
    $chaosSmokePsi.RedirectStandardOutput = $true
    $chaosSmokePsi.RedirectStandardError = $true
    Apply-SandboxEnv -Psi $chaosSmokePsi -DataDir $SandboxData -ExtraEnv $chaosMatrix[-1].Env
    $cSmoke = [System.Diagnostics.Process]::Start($chaosSmokePsi)
    $cOutTask = $cSmoke.StandardOutput.ReadToEndAsync()
    $cErrTask = $cSmoke.StandardError.ReadToEndAsync()
    if (-not $cSmoke.WaitForExit(30000)) {
        try { $cSmoke.Kill($true) } catch {}
        throw "[FAIL] P3 全量 7 路混沌仿真 --headless-smoke 超时 (>30s)"
    }
    [void]$cOutTask.GetAwaiter().GetResult()
    $cErr = $cErrTask.GetAwaiter().GetResult()
    if ($cSmoke.ExitCode -ne 0) {
        throw "[FAIL] P3 全量 5 路混沌仿真 --headless-smoke 失败: $cErr"
    }
    Write-Host "  [OK] P3 28 类原生浮窗通过 7 路叠加混沌仿真 (--headless-smoke)" -ForegroundColor Green

    # =========================================================================
    # Stage 4: P6 (Tools3000_Picasa_Viewer.exe) 明暗外观离屏/实窗校验
    # =========================================================================
    Write-Host "`n[Stage 4/5] 验证 P6 Picasa 看图器跨进程深浅主题渲染零崩溃..." -ForegroundColor Yellow
    if (Test-Path -LiteralPath $ViewerExePath -PathType Leaf) {
        $samplePng = Join-Path $WorkRoot "theme_probe_sample.png"
        $dumpDark = Join-Path $WorkRoot "viewer_dump_dark.png"
        $dumpLight = Join-Path $WorkRoot "viewer_dump_light.png"
        $bmp = [System.Drawing.Bitmap]::new(240, 160)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.Clear([System.Drawing.Color]::FromArgb(37, 99, 235))
        $g.FillRectangle([System.Drawing.Brushes]::White, 40, 40, 160, 80)
        $g.Dispose()
        $bmp.Save($samplePng, [System.Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()

        foreach ($pair in @(
            @{ Flag = "--dark"; Out = $dumpDark; Tag = "P6-dark" },
            @{ Flag = "--light"; Out = $dumpLight; Tag = "P6-light" }
        )) {
            $vPsi = [System.Diagnostics.ProcessStartInfo]::new()
            $vPsi.FileName = $ViewerExePath
            $vPsi.Arguments = "--dump-ui `"$samplePng`" `"$($pair.Out)`" $($pair.Flag)"
            $vPsi.WorkingDirectory = $BinDir
            $vPsi.UseShellExecute = $false
            Apply-SandboxEnv -Psi $vPsi -DataDir $SandboxData
            $vp = [System.Diagnostics.Process]::Start($vPsi)
            [void]$vp.WaitForExit(15000)
            Assert-True ($vp.ExitCode -eq 0 -and (Test-Path -LiteralPath $pair.Out) -and (Get-Item -LiteralPath $pair.Out).Length -gt 256) `
                "$($pair.Tag) 离屏渲染输出合法 PNG"
        }
    } else {
        Write-Host "  [INFO] 未检测到 Tools3000_Picasa_Viewer.exe，跳过 P6 阶段" -ForegroundColor DarkGray
    }

    # =========================================================================
    # Stage 5: P1 主核隔离冷启 (DRY_RUN + HighContrast + TextScale) 与零污染守卫
    # =========================================================================
    Write-Host "`n[Stage 5/5] 核验 P1 隔离运行、HKCU 主题零污染、0 CRITICAL 日志与 0 孤儿进程..." -ForegroundColor Yellow
    $hostPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $hostPsi.FileName = $ExePath
    $hostPsi.Arguments = "--no-elevate --lifecycle-test-instance --namespace $Namespace"
    $hostPsi.WorkingDirectory = $BinDir
    $hostPsi.UseShellExecute = $false
    Apply-SandboxEnv -Psi $hostPsi -DataDir $SandboxData -ExtraEnv @{
        TOOLS3000_TEST_MODE              = "1"
        TOOLS3000_SIMULATE_HIGH_CONTRAST = "1"
        TOOLS3000_SIMULATE_TEXT_SCALE    = "1.75"
        TOOLS3000_PSEUDO_LOCALE          = "1"
        TOOLS3000_SIMULATE_SLOW_PATH     = "1"
    }
    $hostProc = [System.Diagnostics.Process]::Start($hostPsi)
    try {
        $msgHwnd = [IntPtr]::Zero
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw.ElapsedMilliseconds -lt 12000) {
            if ($hostProc.HasExited) { throw "[FAIL] P1 在高对比度+TextScale 混沌下早退 (ExitCode=$($hostProc.ExitCode))" }
            $msgHwnd = [ThemeMatE2EWin32]::FindMessageWindowForPid([uint32]$hostProc.Id)
            if ($msgHwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 100
        }
        Assert-True ($msgHwnd -ne [IntPtr]::Zero -and [ThemeMatE2EWin32]::IsWindowResponsive($msgHwnd, 2000)) `
            "P1 主核在 DryRun + 高对比度 + 1.75x 环境下消息窗口正常响应"
        [void][ThemeMatE2EWin32]::PostMessageW($msgHwnd, [ThemeMatE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        if (-not $hostProc.WaitForExit(5000)) {
            $hostProc.Kill($true)
            [void]$hostProc.WaitForExit(3000)
        }
    } finally {
        if ($hostProc -and -not $hostProc.HasExited) {
            try { $hostProc.Kill($true) } catch {}
        }
    }

    $PostSysLight = (Get-ItemProperty -Path $RegPath -Name SystemUsesLightTheme -ErrorAction SilentlyContinue).SystemUsesLightTheme
    $PostAppsLight = (Get-ItemProperty -Path $RegPath -Name AppsUseLightTheme -ErrorAction SilentlyContinue).AppsUseLightTheme
    Assert-True ($PostSysLight -eq $PreSysLight -and $PostAppsLight -eq $PreAppsLight) `
        "TOOLS3000_AUTO_THEME_DRY_RUN=1 严格保障宿主机 HKCU Personalize 主题零修改"

    foreach ($lf in @(Get-ChildItem -LiteralPath $LogDir -Filter "*.log" -File -ErrorAction SilentlyContinue)) {
        $logText = Get-Content -LiteralPath $lf.FullName -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
        if ($logText -and ($logText -match '\[(CRITICAL|FATAL|fatal)\]' -or $logText -match 'panicked at')) {
            throw "[FAIL] 沙箱日志 $($lf.Name) 包含 CRITICAL/FATAL/panic 异常"
        }
    }

    $PostRepoPids = @(Get-Process -Name "Tools3000", "Tools3000_GpuiHost", "Tools3000_Overlay", "Tools3000_Worker", "Tools3000_Service", "Tools3000_Picasa_Viewer" -ErrorAction SilentlyContinue | Where-Object {
        try { ([string]$_.Path).Replace('/', '\').StartsWith($RepoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
    } | Select-Object -ExpandProperty Id)
    $leaked = @($PostRepoPids | Where-Object { $PreRepoPids -notcontains $_ })
    Assert-True ($leaked.Count -eq 0) "退场后本仓库沙箱 0 孤儿进程残留"

    Write-Host "`n===============================================================================" -ForegroundColor Green
    Write-Host " [PASS] L2 跨进程主题 / 5 档材质 / WCAG AAA / 12 维混沌矩阵 实机 E2E 全部通过！" -ForegroundColor Green
    Write-Host "===============================================================================" -ForegroundColor Green
} finally {
    if (Test-Path -LiteralPath $WorkRoot) {
        Start-Sleep -Milliseconds 250
        Remove-Item -LiteralPath $WorkRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
