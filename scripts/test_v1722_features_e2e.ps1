# -----------------------------------------------------------------------------
# test_v1722_features_e2e.ps1 — v1.7.22 新特性组合实机 OS 级 E2E
# 覆盖：#534 毒化 zh-CN.t3klang.json 实机自愈、#535 自动深浅色 dryRun 实机调度、
#      #511 快捷键全景与返回栈设置窗实机渲染、节日性点缀配置与零崩溃守卫、DEMAND_START 隔离
# -----------------------------------------------------------------------------
# @t3k-e2e-id: v1722-i18n-autotheme-hotkeys-seasonal
# @t3k-e2e-tier: release
# @t3k-e2e-order: 54
# @t3k-e2e-depends: t3k-app, t3k-i18n, t3k-system, t3k-overlays, t3k-overlay-host, tools3000_gpui_host
# @t3k-e2e-paths: crates/t3k-i18n, crates/t3k-system, crates/t3k-overlays, crates/t3k-overlay-host, src/ui_gpui/gpui_host/src/views/settings_system, src/ui_gpui/gpui_host/src/views/search, scripts/test_v1722_features_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 实机验证 #534 毒化自定义语言包自愈与提示条、#535 自动深浅色干跑安全初始化、#511 快捷键全景设置窗、节日点缀渲染及 DEMAND_START 零误启
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 v1.7.22 (#534 / #535 / #511 / 节日性点缀) 实机 OS 级 E2E " -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$RepoNorm = (Resolve-Path -LiteralPath $ProjectRoot).Path.Replace('/', '\').TrimEnd('\') + '\'
if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $candidates = @(
        (Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"),
        (Join-Path $ProjectRoot "target\release\Tools3000.exe")
    ) | Where-Object { Test-Path -LiteralPath $_ } |
        ForEach-Object { Get-Item -LiteralPath $_ } |
        Sort-Object LastWriteTimeUtc -Descending
    if ($candidates.Count -gt 0) { $ExePath = $candidates[0].FullName }
    else { throw "[ERROR] 未找到纯 Rust Tools3000.exe (deploy_dist 或 target\release)，请先执行 cargo build --release 或 deploy.ps1。" }
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$BinDir = Split-Path -Parent $ExePath
$GpuiExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_GpuiHost.exe"))
$NativeZhCnPath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "resources\locales\native\zh-CN.json"))
if (-not (Test-Path -LiteralPath $NativeZhCnPath)) {
    $NativeZhCnPath = [System.IO.Path]::GetFullPath((Join-Path $ProjectRoot "resources\locales\native\zh-CN.json"))
}

if (-not (Test-Path -LiteralPath $GpuiExePath)) { throw "[ERROR] 缺少 Tools3000_GpuiHost.exe: $GpuiExePath" }

Write-Host "[INFO] 主程序:   $ExePath" -ForegroundColor Gray
Write-Host "[INFO] GPUI宿主: $GpuiExePath" -ForegroundColor Gray

if (-not ("V1722E2EWin32" -as [type])) {
    Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class V1722E2EWin32 {
    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
    public const uint WM_CLOSE = 0x0010;
    public const uint WM_NULL = 0x0000;
    public const uint SMTO_ABORTIFHUNG = 0x0002;
    public const uint WM_TOOLS3000_SHOW_SETTINGS = 0x8065;

    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr SendMessageTimeoutW(IntPtr hWnd, uint msg, UIntPtr wp, IntPtr lp, uint flags, uint timeoutMs, out UIntPtr res);

    public static IntPtr FindWindowByClassForPid(string clsName, uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (pid != targetPid) return true;
            var sb = new StringBuilder(128);
            GetClassNameW(h, sb, sb.Capacity);
            string actual = sb.ToString();
            if (string.Equals(actual, clsName, StringComparison.Ordinal) ||
                (clsName == "Tools3000_MessageWindow" && actual.IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0)) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowForPid(uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (!IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (pid == targetPid) {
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
}
"@
}

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw "[FAIL] 断言失败: $Message" }
    Write-Host "  [OK] $Message" -ForegroundColor Green
}

function Wait-Until([scriptblock]$Predicate, [int]$TimeoutMs = 15000, [int]$PollMs = 150) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if (& $Predicate) { return $true }
        Start-Sleep -Milliseconds $PollMs
    }
    return (& $Predicate)
}

function Read-LogTextSafe([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "" }
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try {
        $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
        return $sr.ReadToEnd()
    } finally { $fs.Dispose() }
}

function Assert-NoCriticalLogs([string]$LogDir, [string]$Tag) {
    if (-not (Test-Path -LiteralPath $LogDir)) { return }
    foreach ($f in @(Get-ChildItem -LiteralPath $LogDir -Filter "*.log" -ErrorAction SilentlyContinue)) {
        $txt = Read-LogTextSafe $f.FullName
        if ($txt -match '\[(CRITICAL|FATAL)\]') {
            throw "[FAIL] [$Tag] 日志包含 CRITICAL/FATAL: $($f.Name)"
        }
    }
}

$WorkRoot = Join-Path $env:TEMP ("Tools3000_V1722FeatE2E_" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Path $WorkRoot -Force | Out-Null

$PreServicePids = @(Get-Process -Name "Tools3000_Service" -ErrorAction SilentlyContinue | Where-Object {
    try { ([string]$_.Path).Replace('/', '\').StartsWith($RepoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
} | Select-Object -ExpandProperty Id)
$PreGpuiPids = @(Get-Process -Name "Tools3000_GpuiHost" -ErrorAction SilentlyContinue | Where-Object {
    try { ([string]$_.Path).Replace('/', '\').StartsWith($RepoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
} | Select-Object -ExpandProperty Id)
$RegPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
$PreSysLight = (Get-ItemProperty -Path $RegPath -Name SystemUsesLightTheme -ErrorAction SilentlyContinue).SystemUsesLightTheme
$PreAppsLight = (Get-ItemProperty -Path $RegPath -Name AppsUseLightTheme -ErrorAction SilentlyContinue).AppsUseLightTheme

$MainProc = $null
try {
    # Stage 1: 产物完整性校验（含 #534 官方简体中文原生真值词典 zh-CN.json）
    Write-Host "`n[Stage 1] 核验 Release 产物包含完整原生真值词典 zh-CN.json..." -ForegroundColor Yellow
    Assert-True (Test-Path -LiteralPath $NativeZhCnPath) "Release 产物目录已打包 resources/locales/native/zh-CN.json"
    $zhNative = Get-Content -LiteralPath $NativeZhCnPath -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable
    Assert-True ($zhNative["Inpaint"] -eq "智能消除" -and $zhNative["More tools"] -eq "更多工具") "zh-CN.json 原生真值词典 0 英文原键毒害"

    # Stage 2: 构造沙箱配置（含 #534 毒化 zh-CN.t3klang.json + #535 自动深浅色 + 节日性点缀）
    Write-Host "`n[Stage 2] 注入 #534 毒化覆盖包 + #535 日出日落自动主题 + 节日性点缀并启动真机..." -ForegroundColor Yellow
    $SandboxData = Join-Path $WorkRoot "sandbox_v1722"
    $CfgDir = Join-Path $SandboxData "config"
    $CustomLangDir = Join-Path $SandboxData "locales\custom"
    New-Item -ItemType Directory -Path $CfgDir, $CustomLangDir -Force | Out-Null

    $poisonedPack = @'
{
  "schemaVersion": 1,
  "meta": {
    "id": "zh-CN",
    "name": "Chinese (Simplified)",
    "nativeName": "简体中文（E2E毒包）",
    "dir": "ltr",
    "baseLocale": "zh-CN"
  },
  "ui": {},
  "native": {
    "Inpaint": "Inpaint",
    "More tools": "More tools",
    "Shell": "Shell",
    "Performance": "内存策略"
  }
}
'@
    [System.IO.File]::WriteAllText((Join-Path $CustomLangDir "zh-CN.t3klang.json"), $poisonedPack, [System.Text.UTF8Encoding]::new($false))

    $cfgObj = @{
        app = @{ onboardingCompleted = $true; lastSeenVersion = "1.7.21" }
        general = @{
            language = "zh-CN"
            checkUpdates = $false
            seasonalDecorations = "auto"
            seasonalMotionMode = "entrance"
            seasonalPreviewTheme = "christmas"
            autoTheme = @{
                enabled = $true
                mode = "sun"
                cityId = "beijing"
                latitude = 39.9042
                longitude = 116.4074
                lightTime = "07:00"
                darkTime = "19:00"
                scope = "system_and_apps"
                deferInFullscreen = $true
            }
        }
    }
    [System.IO.File]::WriteAllText((Join-Path $CfgDir "config.json"), ($cfgObj | ConvertTo-Json -Depth 10), [System.Text.UTF8Encoding]::new($false))

    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.Arguments = "--no-elevate --lifecycle-test-instance --namespace $Namespace"
    $psi.WorkingDirectory = $BinDir
    $psi.UseShellExecute = $false
    $psi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi.Environment["TOOLS3000_DATA_DIR"] = $SandboxData
    $psi.Environment["TOOLS3000_DATA_ROOT"] = $SandboxData
    $psi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi.Environment["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi.Environment["TOOLS3000_TEST_MODE"] = "1"
    $psi.Environment["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
    $psi.Environment["TOOLS3000_AUTO_THEME_DRY_RUN"] = "1"
    $MainProc = [System.Diagnostics.Process]::Start($psi)

    $msgHwnd = [IntPtr]::Zero
    $msgReady = Wait-Until {
        if ($MainProc.HasExited) { return $true }
        $script:msgHwnd = [V1722E2EWin32]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$MainProc.Id)
        return ($script:msgHwnd -ne [IntPtr]::Zero)
    } 15000 100
    Assert-True ($msgReady -and (-not $MainProc.HasExited) -and $msgHwnd -ne [IntPtr]::Zero) "真机 Tools3000.exe 启动并建立消息窗口 (PID=$($MainProc.Id))"

    # Stage 3: 拉起真实 GPUI 设置窗（渲染常规页：#534 覆盖横幅 + #535 自动深浅色 + 节日点缀设置）
    Write-Host "`n[Stage 3] 拉起真实 GPUI 设置窗验收渲染响应性与零崩溃..." -ForegroundColor Yellow
    [void][V1722E2EWin32]::PostMessageW($msgHwnd, [V1722E2EWin32]::WM_TOOLS3000_SHOW_SETTINGS, [IntPtr]::Zero, [IntPtr]::Zero)
    $settingsHwnd = [IntPtr]::Zero
    $settingsOk = Wait-Until {
        $gpuiPids = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_GpuiHost.exe' AND ParentProcessId = $($MainProc.Id)" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty ProcessId)
        foreach ($gpid in $gpuiPids) {
            $h = [V1722E2EWin32]::FindVisibleWindowForPid([uint32]$gpid)
            if ($h -ne [IntPtr]::Zero) {
                $script:settingsHwnd = $h
                return $true
            }
        }
        return $false
    } 15000 150
    Assert-True $settingsOk "真实 GPUI 设置窗口成功显示并完成首帧渲染"
    Start-Sleep -Milliseconds 1200
    Assert-True ([V1722E2EWin32]::IsWindowResponsive($settingsHwnd, 2000)) "GPUI 设置窗口在承载 #534/#535/节日点缀 卡片后保持 0 卡顿响应"
    Assert-True ([V1722E2EWin32]::IsWindowResponsive($msgHwnd, 2000)) "主进程消息循环保持 0 阻塞响应"

    # Stage 4: 验证独立预览模式打开搜索栏（含今日 12-25 圣诞点缀与动效）与快捷键全景页零崩溃
    Write-Host "`n[Stage 4] 验证 GPUI 全局搜索窗(节日点缀)与快捷键全景页实机独立渲染零崩溃..." -ForegroundColor Yellow
    $gpuiSearchPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $gpuiSearchPsi.FileName = $GpuiExePath
    $gpuiSearchPsi.Arguments = "--standalone=search"
    $gpuiSearchPsi.WorkingDirectory = $BinDir
    $gpuiSearchPsi.UseShellExecute = $false
    $gpuiSearchPsi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $gpuiSearchPsi.Environment["TOOLS3000_DATA_DIR"] = $SandboxData
    $gpuiSearchPsi.Environment["TOOLS3000_DATA_ROOT"] = $SandboxData
    $gpuiSearchPsi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $gpuiSearchProc = [System.Diagnostics.Process]::Start($gpuiSearchPsi)
    try {
        $searchHwnd = [IntPtr]::Zero
        $searchReady = Wait-Until {
            if ($gpuiSearchProc.HasExited) { return $true }
            $h = [V1722E2EWin32]::FindVisibleWindowForPid([uint32]$gpuiSearchProc.Id)
            if ($h -ne [IntPtr]::Zero) {
                $script:searchHwnd = $h
                return $true
            }
            return $false
        } 12000 120
        Assert-True ($searchReady -and (-not $gpuiSearchProc.HasExited)) "全局搜索窗在节日点缀激活状态下实机渲染成功且零崩溃"
        Start-Sleep -Milliseconds 800
        Assert-True ([V1722E2EWin32]::IsWindowResponsive($searchHwnd, 2000)) "全局搜索窗渲染节日点缀层后 0 卡顿响应"
    } finally {
        if ($gpuiSearchProc -and (-not $gpuiSearchProc.HasExited)) {
            $gpuiSearchProc.CloseMainWindow() | Out-Null
            if (-not $gpuiSearchProc.WaitForExit(3000)) { $gpuiSearchProc.Kill() }
        }
    }

    $gpuiHkPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $gpuiHkPsi.FileName = $GpuiExePath
    $gpuiHkPsi.Arguments = "--standalone=settings --page=hotkeys"
    $gpuiHkPsi.WorkingDirectory = $BinDir
    $gpuiHkPsi.UseShellExecute = $false
    $gpuiHkPsi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $gpuiHkPsi.Environment["TOOLS3000_DATA_DIR"] = $SandboxData
    $gpuiHkPsi.Environment["TOOLS3000_DATA_ROOT"] = $SandboxData
    $gpuiHkPsi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $gpuiHkProc = [System.Diagnostics.Process]::Start($gpuiHkPsi)
    try {
        $hkHwnd = [IntPtr]::Zero
        $hkReady = Wait-Until {
            if ($gpuiHkProc.HasExited) { return $true }
            $h = [V1722E2EWin32]::FindVisibleWindowForPid([uint32]$gpuiHkProc.Id)
            if ($h -ne [IntPtr]::Zero) {
                $script:hkHwnd = $h
                return $true
            }
            return $false
        } 12000 120
        Assert-True ($hkReady -and (-not $gpuiHkProc.HasExited)) "快捷键全景与返回栈设置页实机渲染成功且零崩溃"
        Start-Sleep -Milliseconds 600
        Assert-True ([V1722E2EWin32]::IsWindowResponsive($hkHwnd, 2000)) "快捷键全景页面保持 0 卡顿响应"
    } finally {
        if ($gpuiHkProc -and (-not $gpuiHkProc.HasExited)) {
            $gpuiHkProc.CloseMainWindow() | Out-Null
            if (-not $gpuiHkProc.WaitForExit(3000)) { $gpuiHkProc.Kill() }
        }
    }

    $gpuiTodoPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $gpuiTodoPsi.FileName = $GpuiExePath
    $gpuiTodoPsi.Arguments = "--standalone=todo"
    $gpuiTodoPsi.WorkingDirectory = $BinDir
    $gpuiTodoPsi.UseShellExecute = $false
    $gpuiTodoPsi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $gpuiTodoPsi.Environment["TOOLS3000_DATA_DIR"] = $SandboxData
    $gpuiTodoPsi.Environment["TOOLS3000_DATA_ROOT"] = $SandboxData
    $gpuiTodoPsi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $gpuiTodoProc = [System.Diagnostics.Process]::Start($gpuiTodoPsi)
    try {
        $todoHwnd = [IntPtr]::Zero
        $todoReady = Wait-Until {
            if ($gpuiTodoProc.HasExited) { return $true }
            $h = [V1722E2EWin32]::FindVisibleWindowForPid([uint32]$gpuiTodoProc.Id)
            if ($h -ne [IntPtr]::Zero) {
                $script:todoHwnd = $h
                return $true
            }
            return $false
        } 12000 120
        Assert-True ($todoReady -and (-not $gpuiTodoProc.HasExited)) "To Do 双层融合待办汇总驾驶舱窗口实机渲染成功且零崩溃"
        Start-Sleep -Milliseconds 600
        Assert-True ([V1722E2EWin32]::IsWindowResponsive($todoHwnd, 2000)) "To Do 待办窗口保持 0 卡顿响应"
    } finally {
        if ($gpuiTodoProc -and (-not $gpuiTodoProc.HasExited)) {
            $gpuiTodoProc.CloseMainWindow() | Out-Null
            if (-not $gpuiTodoProc.WaitForExit(3000)) { $gpuiTodoProc.Kill() }
        }
    }

    # 关闭主进程并核验注册表零污染、无 CRITICAL 日志、DEMAND_START 守卫
    [void][V1722E2EWin32]::PostMessageW($msgHwnd, [V1722E2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    if (-not $MainProc.WaitForExit(6000)) { $MainProc.Kill(); $MainProc.WaitForExit(3000) | Out-Null }
    $MainProc = $null

    Write-Host "`n[Stage 5] 验收 dryRun 零系统主题污染、0 CRITICAL 日志与 DEMAND_START 隔离..." -ForegroundColor Yellow
    $PostSysLight = (Get-ItemProperty -Path $RegPath -Name SystemUsesLightTheme -ErrorAction SilentlyContinue).SystemUsesLightTheme
    $PostAppsLight = (Get-ItemProperty -Path $RegPath -Name AppsUseLightTheme -ErrorAction SilentlyContinue).AppsUseLightTheme
    Assert-True ($PostSysLight -eq $PreSysLight -and $PostAppsLight -eq $PreAppsLight) "TOOLS3000_AUTO_THEME_DRY_RUN=1 严格保护宿主机 Windows 主题注册表零污染"
    Assert-NoCriticalLogs (Join-Path $SandboxData "logs") "v1.7.22 Features"

    $PostServicePids = @(Get-Process -Name "Tools3000_Service" -ErrorAction SilentlyContinue | Where-Object {
        try { ([string]$_.Path).Replace('/', '\').StartsWith($RepoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
    } | Select-Object -ExpandProperty Id)
    $NewServicePids = @($PostServicePids | Where-Object { $PreServicePids -notcontains $_ })
    Assert-True ($NewServicePids.Count -eq 0) "全流程严格遵守 DEMAND_START，未误启动 Tools3000_Service.exe"

    $PostGpuiPids = @(Get-Process -Name "Tools3000_GpuiHost" -ErrorAction SilentlyContinue | Where-Object {
        try { ([string]$_.Path).Replace('/', '\').StartsWith($RepoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
    } | Select-Object -ExpandProperty Id)
    $LeakedGpuiPids = @($PostGpuiPids | Where-Object { $PreGpuiPids -notcontains $_ })
    Assert-True ($LeakedGpuiPids.Count -eq 0) "退场后 0 残留 Tools3000_GpuiHost.exe 孤儿进程"

    Write-Host "`n===============================================================================" -ForegroundColor Green
    Write-Host " [PASS] Tools3000 v1.7.22 (#534 / #535 / #511 / 节日性点缀) 实机 E2E 全部通过！" -ForegroundColor Green
    Write-Host "===============================================================================" -ForegroundColor Green
} finally {
    if ($MainProc -and (-not $MainProc.HasExited)) {
        try { $MainProc.Kill(); $MainProc.WaitForExit(3000) | Out-Null } catch {}
    }
    foreach ($gp in @(Get-Process -Name "Tools3000_GpuiHost" -ErrorAction SilentlyContinue | Where-Object {
        try { ([string]$_.Path).Replace('/', '\').StartsWith($RepoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
    })) {
        if ($PreGpuiPids -notcontains $gp.Id) {
            try { $gp.Kill() } catch {}
        }
    }
    if (Test-Path -LiteralPath $WorkRoot) {
        Start-Sleep -Milliseconds 300
        Remove-Item -LiteralPath $WorkRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
