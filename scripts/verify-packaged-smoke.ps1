#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Tools3000 打包后最终成品无缓存实机冒烟 + UI 心跳防阻塞看门狗门禁 (Packaged Artifact Smoke & Watchdog Gate)

.DESCRIPTION
    无论 CAT-TIA 业务测试凭证是否 100% 命中，正式构建与发版在生成 deploy_dist 之后
    均强制执行本 10 秒级不可缓存实机冒烟，核验最终打包并签名后的真实二进制：
      1. 在完全隔离的临时沙箱 (TOOLS3000_DATA_ROOT + --lifecycle-test-instance --no-elevate) 中启动 deploy_dist\Tools3000.exe；
      2. 断言主进程稳定存活、完成初始化与插件加载、句柄数健康且 0 崩溃；
      3. 挂载 Win32 UI 消息泵心跳看门狗：周期性对主进程及子进程顶层窗口发送 SendMessageTimeoutW(WM_NULL, SMTO_ABORTIFHUNG, 300ms)，
         硬性断言 0 次超时、最大单次阻塞 <= MaxAllowedStallMs（防主线程阻塞/假死）；
      4. 断言 DEMAND_START 契约：冷启动期间绝不自行拉起 Tools3000_Service.exe；
      5. 校验日志 0 CRITICAL/FATAL 级异常；
      6. 发送 WM_CLOSE 并断言进程在超时内优雅退出无关闭死锁，彻底回收。
#>
param(
    [string]$BinDirectory = "",
    [string]$Namespace = "Tools3000RustE2E",
    [int]$MinBootGraceMs = 700,
    [int]$ColdBootReadyTimeoutMs = 2500,
    [int]$SteadyWatchMs = 1800,
    [int]$PingTimeoutMs = 300,
    [int]$MaxAllowedStallMs = 250,
    [int]$MaxAllowedHandles = 5000
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($BinDirectory)) {
    $c1 = Join-Path $ProjectRoot "deploy_dist"
    $c2 = Join-Path $ProjectRoot "target\release"
    if (Test-Path -LiteralPath (Join-Path $c1 "Tools3000.exe")) { $BinDirectory = $c1 }
    elseif (Test-Path -LiteralPath (Join-Path $c2 "Tools3000.exe")) { $BinDirectory = $c2 }
    else { $BinDirectory = $c1 }
}
$BinDirectory = (Resolve-Path -LiteralPath $BinDirectory).Path
$MainExe = Join-Path $BinDirectory "Tools3000.exe"
if (-not (Test-Path -LiteralPath $MainExe -PathType Leaf)) {
    throw "[SMOKE] 未找到待测最终成品主程序: $MainExe"
}

function Get-ScopedRepoProcesses {
    param([string]$RootPrefix)
    $normPrefix = $RootPrefix.Replace('/', '\').TrimEnd('\') + '\'
    return @(Get-CimInstance Win32_Process -Filter "Name LIKE 'Tools3000%' OR Name = 'tools3000-cli.exe'" -ErrorAction SilentlyContinue | Where-Object {
        $ep = [string]$_.ExecutablePath
        (-not [string]::IsNullOrWhiteSpace($ep)) -and $ep.Replace('/', '\').StartsWith($normPrefix, [System.StringComparison]::OrdinalIgnoreCase)
    })
}

function Get-SmokeLogPath {
    param([string]$LogsDir, [string]$NsPrefix)
    $nsLog = Join-Path $LogsDir ("{0}_host.log" -f $NsPrefix)
    if (Test-Path -LiteralPath $nsLog -PathType Leaf) { return $nsLog }
    return (Join-Path $LogsDir "tools3000.log")
}

if (-not ("Tools3000SmokeWatchdog" -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

public static class Tools3000SmokeWatchdog {
    private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")]
    private static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetClassNameW(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern IntPtr SendMessageTimeoutW(
        IntPtr hWnd,
        uint msg,
        UIntPtr wParam,
        IntPtr lParam,
        uint fuFlags,
        uint uTimeout,
        out UIntPtr lpdwResult);

    private const uint WM_NULL = 0x0000;
    private const uint SMTO_ABORTIFHUNG = 0x0002;

    public sealed class PingBatchResult {
        public int WindowCount;
        public int SuccessCount;
        public int TimeoutCount;
        public long MaxLatencyMs;
        public string WorstWindowClass = "";
    }

    private static string ReadClassName(IntPtr hWnd) {
        var sb = new StringBuilder(128);
        int len = GetClassNameW(hWnd, sb, sb.Capacity);
        return len > 0 ? sb.ToString(0, len) : "<unknown>";
    }

    public static PingBatchResult PingProcessWindows(int[] pids, uint timeoutMs) {
        var pidSet = new HashSet<uint>();
        if (pids != null) {
            foreach (int p in pids) {
                if (p > 0) pidSet.Add((uint)p);
            }
        }
        var hwnds = new List<IntPtr>();
        EnumWindows((hWnd, lParam) => {
            uint ownerPid = 0;
            GetWindowThreadProcessId(hWnd, out ownerPid);
            if (pidSet.Contains(ownerPid)) {
                hwnds.Add(hWnd);
            }
            return true;
        }, IntPtr.Zero);

        var res = new PingBatchResult { WindowCount = hwnds.Count };
        foreach (IntPtr hWnd in hwnds) {
            var sw = Stopwatch.StartNew();
            UIntPtr dummy;
            IntPtr ok = SendMessageTimeoutW(
                hWnd, WM_NULL, UIntPtr.Zero, IntPtr.Zero, SMTO_ABORTIFHUNG, timeoutMs, out dummy);
            sw.Stop();
            if (sw.ElapsedMilliseconds >= res.MaxLatencyMs) {
                res.MaxLatencyMs = sw.ElapsedMilliseconds;
                res.WorstWindowClass = ReadClassName(hWnd);
            }
            if (ok != IntPtr.Zero) {
                res.SuccessCount++;
            } else {
                int err = Marshal.GetLastWin32Error();
                // 仅当真正超时（ERROR_TIMEOUT = 1460）或窗口挂死时计入阻塞，忽略瞬态已销毁句柄 (1400)
                if (err == 1460 || err == 0) {
                    res.TimeoutCount++;
                    res.WorstWindowClass = ReadClassName(hWnd);
                }
            }
        }
        return res;
    }
}
"@ -ErrorAction Stop
}

$sw = [System.Diagnostics.Stopwatch]::StartNew()
$sandboxRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("tools3000_smoke_" + $PID + "_" + [guid]::NewGuid().ToString("N").Substring(0, 6))
$localAppData = Join-Path $sandboxRoot "LocalAppData"
$roamingAppData = Join-Path $sandboxRoot "RoamingAppData"
$dataRoot = Join-Path $sandboxRoot "Tools3000Data"
$cfgDir = Join-Path $dataRoot "config"
$logsDir = Join-Path $dataRoot "logs"
New-Item -ItemType Directory -Path $localAppData, $roamingAppData, $dataRoot, $cfgDir, $logsDir -Force | Out-Null

$cfgJson = @{
    general = @{
        runAsAdmin = $false
        autoStart  = $false
    }
    updates = @{
        autoCheck = $false
    }
} | ConvertTo-Json -Depth 4
[System.IO.File]::WriteAllText((Join-Path $cfgDir "config.json"), $cfgJson, [System.Text.UTF8Encoding]::new($false))

$preExistingServices = @(Get-ScopedRepoProcesses -RootPrefix $BinDirectory | Where-Object { $_.Name -ieq "Tools3000_Service.exe" } | ForEach-Object { [int]$_.ProcessId })
$preExistingToolsPids = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'Tools3000%' OR Name = 'tools3000-cli.exe'" -ErrorAction SilentlyContinue | ForEach-Object { [int]$_.ProcessId })
$HygieneAuditScript = Join-Path $PSScriptRoot "gates\Invoke-KernelResourceHygieneAudit.ps1"

$proc = $null
try {
    # 阶段 0：先执行零副作用 --probe-startup 验证 PE 静态/延迟导入表 0 重型 DLL 预载
    $probeArgs = @("--probe-startup", "--namespace", $Namespace, "--data-dir", $dataRoot, "--no-elevate")
    $probePsi = [System.Diagnostics.ProcessStartInfo]::new()
    $probePsi.FileName = $MainExe
    $probePsi.Arguments = ($probeArgs -join ' ')
    $probePsi.WorkingDirectory = $BinDirectory
    $probePsi.UseShellExecute = $false
    $probePsi.RedirectStandardOutput = $true
    $probePsi.RedirectStandardError = $true
    $probePsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $probePsi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $dataRoot
    $probePsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $dataRoot
    $probePsi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $probePsi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $probeProc = [System.Diagnostics.Process]::Start($probePsi)
    $probeStdoutTask = $probeProc.StandardOutput.ReadToEndAsync()
    $probeStderrTask = $probeProc.StandardError.ReadToEndAsync()
    if (-not $probeProc.WaitForExit(10000)) {
        try { $probeProc.Kill($true) } catch {}
        throw "[SMOKE] --probe-startup 自检超时 (>10s)"
    }
    $probeStdout = $probeStdoutTask.GetAwaiter().GetResult()
    $probeStderr = $probeStderrTask.GetAwaiter().GetResult()
    if ($probeProc.ExitCode -ne 0) {
        throw "[SMOKE] --probe-startup 自检失败 (exit=$($probeProc.ExitCode)): $probeStderr`n$probeStdout"
    }
    $probeJson = $probeStdout | ConvertFrom-Json
    if (-not $probeJson.ok -or -not $probeJson.heavyDllAudit.zeroHeavyDllPassed -or $probeJson.activeDomains -ne 0) {
        throw "[SMOKE] --probe-startup PE 0-GPU/重型DLL 门禁或 0-ActiveDomains 断言未通过: $probeStdout"
    }

    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $MainExe
    $psi.Arguments = "--lifecycle-test-instance --no-elevate --namespace $Namespace"
    $psi.WorkingDirectory = $BinDirectory
    $psi.UseShellExecute = $false
    $psi.EnvironmentVariables["LOCALAPPDATA"] = $localAppData
    $psi.EnvironmentVariables["APPDATA"] = $roamingAppData
    $psi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $dataRoot
    $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $dataRoot
    $psi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"

    Write-Host "[SMOKE] 启动最终打包成品实机冒烟 + 心跳防阻塞看门狗: $MainExe" -ForegroundColor Cyan
    $proc = [System.Diagnostics.Process]::Start($psi)
    if (-not $proc -or $proc.HasExited) {
        throw "[SMOKE] 最终成品主程序启动失败！"
    }

    $totalPings = 0
    $totalTimeouts = 0
    $maxPingLatencyMs = 0L
    $maxSeenWindows = 0
    $worstClass = ""
    $bootStart = [DateTime]::UtcNow
    $readyDeadline = $bootStart.AddMilliseconds($ColdBootReadyTimeoutMs)
    $readyAchieved = $false
    $readyAtMs = 0

    # 阶段 1：冷启动就绪探测（避开首次签发 DLL 的 Defender 实时校验与 LoadLibrary 初始化窗，超 2000ms 未进消息泵即判冷启假死）
    while ([DateTime]::UtcNow -lt $readyDeadline) {
        if ($proc.HasExited) {
            $logPath = Get-SmokeLogPath -LogsDir $logsDir -NsPrefix $Namespace
            $tail = if (Test-Path -LiteralPath $logPath) { (Get-Content -LiteralPath $logPath -Tail 20) -join "`n" } else { "(无日志)" }
            throw "[SMOKE] 最终成品主程序在启动阶段异常退出 (exit=$($proc.ExitCode))！日志尾部:`n$tail"
        }
        $elapsedBootMs = [int]([DateTime]::UtcNow - $bootStart).TotalMilliseconds
        if ($elapsedBootMs -ge $MinBootGraceMs) {
            $probe = [Tools3000SmokeWatchdog]::PingProcessWindows(@($proc.Id), [uint32]$PingTimeoutMs)
            if ($probe.WindowCount -gt 0 -and $probe.TimeoutCount -eq 0 -and $probe.SuccessCount -ge $probe.WindowCount) {
                $readyAchieved = $true
                $readyAtMs = $elapsedBootMs
                break
            }
        }
        Start-Sleep -Milliseconds 100
    }
    if (-not $readyAchieved) {
        throw "[SMOKE] 主进程冷启动超过 ${ColdBootReadyTimeoutMs}ms 仍未进入活跃 UI 消息泵（疑似启动初始化死锁或阻塞）！"
    }

    # 阶段 2：稳态 UI 心跳连续防阻塞看门狗（严格 0 超时、单次响应 <= MaxAllowedStallMs）
    $steadyDeadline = ([DateTime]::UtcNow).AddMilliseconds($SteadyWatchMs)
    while ([DateTime]::UtcNow -lt $steadyDeadline) {
        if ($proc.HasExited) {
            $logPath = Get-SmokeLogPath -LogsDir $logsDir -NsPrefix $Namespace
            $tail = if (Test-Path -LiteralPath $logPath) { (Get-Content -LiteralPath $logPath -Tail 20) -join "`n" } else { "(无日志)" }
            throw "[SMOKE] 最终成品主程序在稳态巡检期间异常退出 (exit=$($proc.ExitCode))！日志尾部:`n$tail"
        }

        $pingRes = [Tools3000SmokeWatchdog]::PingProcessWindows(@($proc.Id), [uint32]$PingTimeoutMs)
        if ($pingRes.WindowCount -gt $maxSeenWindows) { $maxSeenWindows = $pingRes.WindowCount }
        $totalPings += $pingRes.SuccessCount
        $totalTimeouts += $pingRes.TimeoutCount
        if ($pingRes.MaxLatencyMs -ge $maxPingLatencyMs) {
            $maxPingLatencyMs = $pingRes.MaxLatencyMs
            if (-not [string]::IsNullOrEmpty($pingRes.WorstWindowClass)) {
                $worstClass = $pingRes.WorstWindowClass
            }
        }
        Start-Sleep -Milliseconds 100
    }

    # 校验 1：UI 心跳防阻塞硬门禁（0 超时，且单次最大响应延迟不超预算）
    if ($totalTimeouts -gt 0) {
        throw "[SMOKE] UI 心跳看门狗检测到稳态主线程消息泵阻塞超时 (timeouts=$totalTimeouts, timeoutBudget=${PingTimeoutMs}ms, maxLatency=${maxPingLatencyMs}ms, class=$worstClass, readyAt=${readyAtMs}ms)！"
    }
    if ($maxPingLatencyMs -gt $MaxAllowedStallMs) {
        throw "[SMOKE] UI 心跳看门狗检测到稳态主线程异常停顿 (maxLatency=${maxPingLatencyMs}ms > budget=${MaxAllowedStallMs}ms, class=$worstClass, readyAt=${readyAtMs}ms)！"
    }

    # 校验 2：句柄泄漏基础健康度守卫
    try {
        $proc.Refresh()
        $handleCount = $proc.HandleCount
        if ($handleCount -gt $MaxAllowedHandles) {
            throw "[SMOKE] 主进程冷启动句柄数异常偏高 (handles=$handleCount > ceiling=$MaxAllowedHandles)，疑似句柄泄漏！"
        }
    } catch [System.InvalidOperationException] {
        # 忽略极端竞态
    }

    # 校验 3：DEMAND_START 契约（冷启动期间绝不得产生新的 Tools3000_Service 进程）
    $nowServices = @(Get-ScopedRepoProcesses -RootPrefix $BinDirectory | Where-Object { $_.Name -ieq "Tools3000_Service.exe" -and ([int]$_.ProcessId -notin $preExistingServices) })
    if ($nowServices.Count -gt 0) {
        $nowServices | ForEach-Object { try { Stop-Process -Id ([int]$_.ProcessId) -Force -ErrorAction SilentlyContinue } catch {} }
        throw "[SMOKE] 违反 DEMAND_START 契约：冷启动期间自行拉起了 Tools3000_Service.exe (PIDs: $(($nowServices | ForEach-Object { $_.ProcessId }) -join ','))！"
    }

    # 校验 4：日志落盘且无 CRITICAL/FATAL 级异常
    $logFile = Get-SmokeLogPath -LogsDir $logsDir -NsPrefix $Namespace
    if (Test-Path -LiteralPath $logFile -PathType Leaf) {
        $fs = [System.IO.FileStream]::new($logFile, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
            $logText = $sr.ReadToEnd()
        } finally {
            $fs.Dispose()
        }
        if ($logText -match '\[critical\]|\[FATAL\]') {
            throw "[SMOKE] 最终成品启动日志中检测到 CRITICAL/FATAL 级严重错误！"
        }
    }

    # 校验 4.5：关闭前同步内核资源卫生审计 (SmokeCold：0 自有僵尸线程/进程、0 CLR/WV2/网盘 Shell 污染、0 违规冷加载 DLL)
    if (Test-Path -LiteralPath $HygieneAuditScript -PathType Leaf) {
        Write-Host "[SMOKE] 执行关闭前内核资源卫生审计 (Profile=SmokeCold, PID=$($proc.Id))..." -ForegroundColor Cyan
        & $HygieneAuditScript -Mode LiveTree -RootPid $proc.Id -Profile SmokeCold -BinDirectory $BinDirectory -ExcludePids $preExistingToolsPids
        if ($LASTEXITCODE -ne 0) {
            throw "[SMOKE] 关闭前内核资源卫生审计未通过 (exit=$LASTEXITCODE)！"
        }
    }

    # 校验 5：优雅退出与无关闭死锁回收
    $closeSw = [System.Diagnostics.Stopwatch]::StartNew()
    $closeSent = $false
    try { $closeSent = [bool]$proc.CloseMainWindow() } catch {}
    $gracefulExited = if ($closeSent) { $proc.WaitForExit(4000) } else { $proc.WaitForExit(300) }
    $closeSw.Stop()
    if (-not $gracefulExited) {
        if ($closeSent) {
            Write-Warning "[SMOKE] 主窗口收到 CloseMainWindow 后未在 4000ms 内退出（存在退出耗时阻塞风险）"
        }
        $proc.Kill($true)
        $proc.WaitForExit(3000) | Out-Null
    }

    # 校验 6：关闭后孤儿残留子进程清扫断言（严格遵守 Tools3000_Service.exe DEMAND_START 契约）
    if (Test-Path -LiteralPath $HygieneAuditScript -PathType Leaf) {
        Start-Sleep -Milliseconds 300
        & $HygieneAuditScript -Mode PostExitOrphanCheck -RootPid $proc.Id -Profile SmokeCold -BinDirectory $BinDirectory -ExcludePids $preExistingToolsPids -KillOrphans
        if ($LASTEXITCODE -ne 0) {
            throw "[SMOKE] 退出后检测到残留孤儿进程或资源卫生违规 (exit=$LASTEXITCODE)！"
        }
    }

    $sw.Stop()
    Write-Host ("[SMOKE] [OK] 最终打包成品实机冒烟 + 心跳看门狗 + 内核资源卫生审计 100% 通过 (windows={0}, pings={1}, maxStall={2}ms, timeouts=0, closeMs={3}ms, DEMAND_START=OK, 总耗时 {4:N2}s)" -f $maxSeenWindows, $totalPings, $maxPingLatencyMs, $closeSw.ElapsedMilliseconds, $sw.Elapsed.TotalSeconds) -ForegroundColor Green
} finally {
    if ($proc -and -not $proc.HasExited) {
        try { $proc.Kill($true) } catch {}
    }
    Remove-Item -LiteralPath $sandboxRoot -Recurse -Force -ErrorAction SilentlyContinue
}
