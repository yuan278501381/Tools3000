# -----------------------------------------------------------------------------
# Run-T3kE2ESession.ps1 — Tools3000 共享会话 E2E 批处理执行器
#
# 架构能力:
#   1. 单进程单次编译 T3kE2EHarness.psm1（消除多进程重复 Add-Type 与冷启动开销）；
#   2. 在同一领域会话 (capture-studio / input-control / search-workspace) 内复用同一沙箱宿主；
#   3. Spec 间执行 <100ms Invoke-T3kResetBarrier 洁净屏障，并配备故障隔离熔断自动重启，
#      确保前一个用例失败或遗留脏窗口绝不级联污染后续用例；
#   4. 产出结构化单 Spec 级 JSON 报告，供 CAT-TIA 引擎独立落盘每个 Spec 的缓存凭证。
#
# Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
# -----------------------------------------------------------------------------
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$SessionName,

    [string]$ExePath = "",

    [string[]]$SpecFiles = @(),

    [string]$SpecListFile = "",

    [string]$ResultJsonPath = "",

    [string]$ConfigProfile = "",

    [string]$Namespace = "Tools3000RustE2E"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..\..\..")).Path
$HarnessModule = Join-Path $PSScriptRoot "T3kE2EHarness.psm1"
Import-Module -Name $HarnessModule -Force -DisableNameChecking

if ([string]::IsNullOrWhiteSpace($ConfigProfile)) {
    $ConfigProfile = $SessionName
}

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $c1 = Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"
    $c2 = Join-Path $ProjectRoot "target\release\Tools3000.exe"
    if (Test-Path -LiteralPath $c1) { $ExePath = $c1 }
    elseif (Test-Path -LiteralPath $c2) { $ExePath = $c2 }
    else { throw "[ERROR] 未找到纯 Rust Tools3000.exe (deploy_dist 或 target\release)，请先执行 cargo build --release 或 deploy.ps1。" }
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path

$env:TOOLS3000_RUNTIME_NS = $Namespace
$env:TOOLS3000_ALLOW_SCM_SERVICE = "0"
$env:TOOLS3000_REPO_ISOLATION_ROOT = $ProjectRoot

# 统一展开 Spec 列表：兼容 PowerShell 原生数组、-File 分号/逗号拼接字符串及 -SpecListFile 文件清单
$resolvedSpecs = New-Object 'System.Collections.Generic.List[string]'
if (-not [string]::IsNullOrWhiteSpace($SpecListFile)) {
    if (-not (Test-Path -LiteralPath $SpecListFile)) {
        throw "[ERROR] 指定的 -SpecListFile 不存在: $SpecListFile"
    }
    $rawList = [System.IO.File]::ReadAllText($SpecListFile, [System.Text.Encoding]::UTF8).Trim()
    if ($rawList.StartsWith("[")) {
        foreach ($item in ($rawList | ConvertFrom-Json)) {
            if (-not [string]::IsNullOrWhiteSpace([string]$item)) {
                $resolvedSpecs.Add((Resolve-Path -LiteralPath ([string]$item)).Path) | Out-Null
            }
        }
    } else {
        foreach ($line in ($rawList -split "`r?`n")) {
            $trimmed = $line.Trim()
            if (-not [string]::IsNullOrWhiteSpace($trimmed)) {
                $resolvedSpecs.Add((Resolve-Path -LiteralPath $trimmed).Path) | Out-Null
            }
        }
    }
}

foreach ($entry in $SpecFiles) {
    if ([string]::IsNullOrWhiteSpace($entry)) { continue }
    foreach ($part in ($entry -split '[;,]')) {
        $trimmed = $part.Trim().Trim('"').Trim("'")
        if (-not [string]::IsNullOrWhiteSpace($trimmed)) {
            $resolvedSpecs.Add((Resolve-Path -LiteralPath $trimmed).Path) | Out-Null
        }
    }
}

if ($resolvedSpecs.Count -eq 0) {
    throw "[ERROR] Run-T3kE2ESession 未收到任何待执行的 Spec 文件。"
}

function Get-SpecIdFromHeader {
    param([string]$FilePath)
    try {
        $lines = Get-Content -LiteralPath $FilePath -TotalCount 50 -Encoding UTF8
        foreach ($line in $lines) {
            if ($line -match '^\s*#\s*@t3k-e2e-id\s*:\s*(.+?)\s*$') {
                return $Matches[1].Trim()
            }
        }
    } catch {}
    return [System.IO.Path]::GetFileNameWithoutExtension($FilePath)
}

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host (" Tools3000 共享会话 E2E 执行器 | session={0} | profile={1} | specs={2}" -f $SessionName, $ConfigProfile, $resolvedSpecs.Count) -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host "[INFO] 待测程序: $ExePath" -ForegroundColor Gray

$sessionSw = [System.Diagnostics.Stopwatch]::StartNew()
$hostRestarts = 0
$results = New-Object 'System.Collections.Generic.List[object]'
$session = $null
$anyFailed = $false

try {
    $session = Start-T3kSandboxHost `
        -ExePath $ExePath `
        -SessionName $SessionName `
        -Profile $ConfigProfile `
        -ProjectRoot $ProjectRoot `
        -Namespace $Namespace

    for ($idx = 0; $idx -lt $resolvedSpecs.Count; $idx++) {
        $specPath = $resolvedSpecs[$idx]
        $specId = Get-SpecIdFromHeader -FilePath $specPath
        $specStdoutBuf = New-Object System.Text.StringBuilder
        $specStderrBuf = New-Object System.Text.StringBuilder
        $specPassed = $false
        $passedCount = 0

        Write-Host ("`n[SESSION/{0}] ({1}/{2}) 正在执行 Spec: {3}" -f $SessionName, ($idx + 1), $resolvedSpecs.Count, $specId) -ForegroundColor Cyan
        $specSw = [System.Diagnostics.Stopwatch]::StartNew()

        try {
            # 在独立匿名 ScriptBlock 作用域中点源 Spec 文件并执行 Invoke-T3kE2ESpec，
            # 防止 Spec 间辅助函数/脚本变量污染；通过流式管道实时落入 $specStdoutBuf 并回显控制台，
            # 确保即使中途抛异常，异常前的所有步骤与诊断日志也 100% 保留。
            & {
                param($TargetSpecPath, $TargetSession)
                $ErrorActionPreference = "Stop"
                . $TargetSpecPath
                if (-not (Get-Command -Name "Invoke-T3kE2ESpec" -CommandType Function -ErrorAction SilentlyContinue)) {
                    throw "[ERROR] Spec 文件未定义入口函数 Invoke-T3kE2ESpec: $TargetSpecPath"
                }
                Invoke-T3kE2ESpec -Session $TargetSession
            } $specPath $session 6>&1 3>&1 4>&1 | ForEach-Object {
                $item = $_
                if ($null -eq $item) { return }
                if ($item -is [System.Management.Automation.InformationRecord]) {
                    $msgText = [string]$item.MessageData
                    [void]$specStdoutBuf.AppendLine($msgText)
                    Write-Host $msgText
                } elseif ($item -is [System.Management.Automation.WarningRecord]) {
                    $warnText = "[WARN] " + [string]$item.Message
                    [void]$specStdoutBuf.AppendLine($warnText)
                    Write-Host $warnText -ForegroundColor Yellow
                } elseif ($item -is [hashtable] -and $item.ContainsKey("PassedCount")) {
                    $passedCount = [int]$item["PassedCount"]
                } elseif ($item -is [int] -or $item -is [long]) {
                    $passedCount = [int]$item
                } else {
                    $lineText = [string]$item
                    if (-not [string]::IsNullOrWhiteSpace($lineText)) {
                        [void]$specStdoutBuf.AppendLine($lineText)
                        Write-Host $lineText
                    }
                }
            }

            $specPassed = $true
            if ($passedCount -le 0) { $passedCount = 1 }
        } catch {
            $specPassed = $false
            $passedCount = 0
            $errText = $_.Exception.Message
            if ($_.ScriptStackTrace) {
                $errText = "$errText`n$($_.ScriptStackTrace)"
            }
            [void]$specStderrBuf.AppendLine($errText)
            Write-Host "[FAIL] [$specId] $errText" -ForegroundColor Red
        }

        $specSw.Stop()

        # 执行高速重置屏障，检查宿主是否仍处于洁净健康状态
        $barrierSw = [System.Diagnostics.Stopwatch]::StartNew()
        $barrierClean = $false
        try {
            $barrierClean = Invoke-T3kResetBarrier -Session $session
        } catch {
            $barrierClean = $false
            [void]$specStderrBuf.AppendLine("[ERROR] ResetBarrier 异常: $($_.Exception.Message)")
        }
        $barrierSw.Stop()
        Write-Host ("[INFO] [Session/{0}] ResetBarrier: {1}ms (clean={2})" -f $SessionName, [int]$barrierSw.ElapsedMilliseconds, $barrierClean) -ForegroundColor DarkGray

        if ($specPassed -and -not $barrierClean) {
            $specPassed = $false
            $passedCount = 0
            $reasonSuffix = if ($session -and -not [string]::IsNullOrWhiteSpace([string]$session.LastResetBarrierReason)) {
                " [reason=$($session.LastResetBarrierReason)]"
            } else { "" }
            $dirtyMsg = "[FAIL] [$specId] Spec 执行后 ResetBarrier 未通过（存在滞留窗口、宿主异常或光标未恢复）$reasonSuffix。"
            [void]$specStderrBuf.AppendLine($dirtyMsg)
            Write-Host $dirtyMsg -ForegroundColor Red
        }

        if ($specPassed) {
            Write-Host ("[PASS] [Session/{0}] {1} ({2:N2}s)" -f $SessionName, $specId, $specSw.Elapsed.TotalSeconds) -ForegroundColor Green
        } else {
            $anyFailed = $true
        }

        $results.Add([pscustomobject]@{
            id          = $specId
            scriptPath  = $specPath
            passed      = $specPassed
            durationMs  = [int]$specSw.ElapsedMilliseconds
            passedCount = $passedCount
            stdout      = $specStdoutBuf.ToString()
            stderr      = $specStderrBuf.ToString()
        }) | Out-Null

        # 故障隔离熔断器: 若当前 Spec 失败或重置屏障脏污，且仍有后续 Spec，立即重启洁净宿主
        $hasMore = ($idx + 1) -lt $resolvedSpecs.Count
        if ((-not $specPassed -or -not $barrierClean) -and $hasMore) {
            Write-Host ("[WARN] [Session/{0}] 触发故障隔离熔断器：正在重建洁净沙箱宿主以隔离后续 Spec..." -f $SessionName) -ForegroundColor Yellow
            Stop-T3kSandboxHost -Session $session
            $session = Start-T3kSandboxHost `
                -ExePath $ExePath `
                -SessionName $SessionName `
                -Profile $ConfigProfile `
                -ProjectRoot $ProjectRoot `
                -Namespace $Namespace
            $hostRestarts++
        }
    }
} finally {
    if ($session) {
        Stop-T3kSandboxHost -Session $session
    }
}

$sessionSw.Stop()
$report = [pscustomobject]@{
    session         = $SessionName
    configProfile   = $ConfigProfile
    totalDurationMs = [int]$sessionSw.ElapsedMilliseconds
    hostRestarts    = $hostRestarts
    results         = $results.ToArray()
}

if (-not [string]::IsNullOrWhiteSpace($ResultJsonPath)) {
    $parentDir = Split-Path -Parent $ResultJsonPath
    if (-not [string]::IsNullOrWhiteSpace($parentDir) -and -not (Test-Path -LiteralPath $parentDir)) {
        New-Item -ItemType Directory -Path $parentDir -Force | Out-Null
    }
    $reportJson = $report | ConvertTo-Json -Depth 6
    [System.IO.File]::WriteAllText($ResultJsonPath, $reportJson, [System.Text.UTF8Encoding]::new($false))
}

$passCount = @($results | Where-Object { $_.passed }).Count
Write-Host ("`n[INFO] [Session/{0}] 会话汇总: {1}/{2} 通过 | 总耗时 {3:N2}s | 熔断重启 {4} 次" -f $SessionName, $passCount, $results.Count, $sessionSw.Elapsed.TotalSeconds, $hostRestarts) -ForegroundColor Cyan

if ($anyFailed) {
    exit 1
}
exit 0
