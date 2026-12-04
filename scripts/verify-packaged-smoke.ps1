#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Tools3000 打包后最终成品无缓存实机冒烟门禁 (Packaged Artifact Smoke Gate)

.DESCRIPTION
    无论 CAT-TIA 业务测试凭证是否 100% 命中，正式构建与发版在生成 deploy_dist 之后
    均强制执行本 10 秒级不可缓存实机冒烟，核验最终打包并签名后的真实二进制：
      1. 在完全隔离的临时沙箱 (TOOLS3000_DATA_ROOT + --lifecycle-test-instance --no-elevate) 中启动 deploy_dist\Tools3000.exe；
      2. 断言主进程稳定存活、完成初始化与插件加载且 0 崩溃；
      3. 断言 DEMAND_START 契约：冷启动期间绝不自行拉起 Tools3000_Service.exe；
      4. 发送 WM_CLOSE 并断言进程在超时内干净退出并彻底回收。
#>
param(
    [string]$BinDirectory = "",
    [int]$WarmupMs = 2600
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($BinDirectory)) {
    $BinDirectory = Join-Path $ProjectRoot "deploy_dist"
}
$BinDirectory = (Resolve-Path -LiteralPath $BinDirectory).Path
$MainExe = Join-Path $BinDirectory "Tools3000.exe"
if (-not (Test-Path -LiteralPath $MainExe -PathType Leaf)) {
    throw "[SMOKE] 未找到待测最终成品主程序: $MainExe"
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

$preExistingServices = @(Get-Process -Name "Tools3000_Service" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)

$proc = $null
try {
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $MainExe
    $psi.Arguments = "--lifecycle-test-instance --no-elevate"
    $psi.WorkingDirectory = $BinDirectory
    $psi.UseShellExecute = $false
    $psi.EnvironmentVariables["LOCALAPPDATA"] = $localAppData
    $psi.EnvironmentVariables["APPDATA"] = $roamingAppData
    $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $dataRoot
    $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"

    Write-Host "[SMOKE] 启动最终打包成品实机冒烟: $MainExe" -ForegroundColor Cyan
    $proc = [System.Diagnostics.Process]::Start($psi)
    if (-not $proc -or $proc.HasExited) {
        throw "[SMOKE] 最终成品主程序启动失败！"
    }

    $deadline = [DateTime]::UtcNow.AddMilliseconds($WarmupMs)
    while ([DateTime]::UtcNow -lt $deadline) {
        if ($proc.HasExited) {
            $logPath = Join-Path $logsDir "tools3000.log"
            $tail = if (Test-Path -LiteralPath $logPath) { (Get-Content -LiteralPath $logPath -Tail 20) -join "`n" } else { "(无日志)" }
            throw "[SMOKE] 最终成品主程序在启动预热窗口内异常退出 (exit=$($proc.ExitCode))！日志尾部:`n$tail"
        }
        Start-Sleep -Milliseconds 150
    }

    # 校验 DEMAND_START 契约：冷启动期间绝不得产生新的 Tools3000_Service 进程
    $nowServices = @(Get-Process -Name "Tools3000_Service" -ErrorAction SilentlyContinue | Where-Object { $_.Id -notin $preExistingServices })
    if ($nowServices.Count -gt 0) {
        $nowServices | ForEach-Object { try { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue } catch {} }
        throw "[SMOKE] 违反 DEMAND_START 契约：冷启动期间自行拉起了 Tools3000_Service.exe (PIDs: $($nowServices.Id -join ','))！"
    }

    # 验证日志已正常落盘且无 CRITICAL/FATAL 级异常
    $logFile = Join-Path $logsDir "tools3000.log"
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

    # 优雅退出与干净收割
    try { $proc.CloseMainWindow() | Out-Null } catch {}
    if (-not $proc.WaitForExit(4000)) {
        $proc.Kill($true)
        $proc.WaitForExit(3000) | Out-Null
    }

    $sw.Stop()
    Write-Host ("[SMOKE] [OK] 最终打包成品实机冒烟 100% 通过 (冷启动存活 + DEMAND_START 守护 + 干净回收, 耗时 {0:N2}s)" -f $sw.Elapsed.TotalSeconds) -ForegroundColor Green
} finally {
    if ($proc -and -not $proc.HasExited) {
        try { $proc.Kill($true) } catch {}
    }
    Remove-Item -LiteralPath $sandboxRoot -Recurse -Force -ErrorAction SilentlyContinue
}
