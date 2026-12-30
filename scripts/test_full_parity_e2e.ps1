#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Tools3000Rust R7 全功能 18 模块域隔离沙箱 E2E 统一编排与取证门禁

.DESCRIPTION
    在严格隔离的沙箱命名空间 (TOOLS3000_RUNTIME_NS=Tools3000RustE2E, TOOLS3000_ALLOW_SCM_SERVICE=0) 下，
    通过共享会话运行器 (Run-T3kE2ESession.ps1) 执行 R7 全功能 18 域 Specs，可选串联既有专题回归脚本，
    并在 .sandbox/e2e_artifacts/r7/ 下产出高清截图、内存时间序列 CSV、JSON 汇总与 Markdown 验收报告。

    严禁触碰宿主机 C:\Program Files\Tools3000\、生产进程、SCM 服务或 c:\repo\Tools3000！

.EXAMPLE
    pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/test_full_parity_e2e.ps1
    pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/test_full_parity_e2e.ps1 -IncludeLegacySuite
    pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/test_full_parity_e2e.ps1 -Filter keycast
#>
[CmdletBinding()]
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E",
    [string]$Filter = "",
    [switch]$IncludeLegacySuite = $false,
    [string]$ArtifactsDir = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = (Resolve-Path -LiteralPath (Split-Path -Parent $PSScriptRoot)).Path
$HarnessModule = Join-Path $PSScriptRoot "e2e\harness\T3kE2EHarness.psm1"
$SessionRunner = Join-Path $PSScriptRoot "e2e\harness\Run-T3kE2ESession.ps1"
Import-Module -Name $HarnessModule -Force -DisableNameChecking

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $c1 = Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"
    $c2 = Join-Path $ProjectRoot "target\release\Tools3000.exe"
    if (Test-Path -LiteralPath $c1) { $ExePath = $c1 }
    elseif (Test-Path -LiteralPath $c2) { $ExePath = $c2 }
    else { throw "[ERROR] 未找到纯 Rust Tools3000.exe (deploy_dist 或 target\release)，请先构建 Release 或执行 deploy.ps1。" }
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$BinDir = Split-Path -Parent $ExePath

if ([string]::IsNullOrWhiteSpace($ArtifactsDir)) {
    $ArtifactsDir = Join-Path $ProjectRoot ".sandbox\e2e_artifacts\r7"
}
if (-not (Test-Path -LiteralPath $ArtifactsDir)) {
    New-Item -ItemType Directory -Path $ArtifactsDir -Force | Out-Null
}

# 强制注入沙箱隔离环境变量
$env:TOOLS3000_RUNTIME_NS = $Namespace
$env:TOOLS3000_ALLOW_SCM_SERVICE = "0"
$env:TOOLS3000_REPO_ISOLATION_ROOT = $ProjectRoot

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000Rust R7 全功能 18 模块域隔离沙箱 E2E 编排器 " -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host "[INFO] ExePath     : $ExePath"
Write-Host "[INFO] Namespace   : $Namespace (TOOLS3000_ALLOW_SCM_SERVICE=0)"
Write-Host "[INFO] ArtifactsDir: $ArtifactsDir"

# 先安全清扫本仓目录树下可能残留的前序沙箱进程（绝不触碰外部/宿主机进程）
$preCleaned = Stop-T3kRepoSandboxProcessesOnly -ProjectRoot $ProjectRoot
if ($preCleaned -gt 0) {
    Write-Host "[INFO] 前置安全清理本仓残留沙箱进程: $preCleaned 个" -ForegroundColor Yellow
}

$r7Batches = @(
    [pscustomobject]@{
        SessionName = "r7-capture"
        Profile     = "r7-capture"
        Specs       = @(
            "scripts\e2e\specs\r7-capture-toolbar-cursor-arrow.e2e.ps1",
            "scripts\e2e\specs\r7-capture-toolbar-popovers-and-tools.e2e.ps1",
            "scripts\e2e\specs\r7-recording-scroll-pin-parity.e2e.ps1",
            "scripts\e2e\specs\r7-translate-ocr-qr.e2e.ps1",
            "scripts\e2e\specs\r7-keycast-wda-ellipsis-memory.e2e.ps1"
        )
    },
    [pscustomobject]@{
        SessionName = "r7-desktop"
        Profile     = "r7-desktop"
        Specs       = @(
            "scripts\e2e\specs\r7-clipboard-topmost-layout.e2e.ps1",
            "scripts\e2e\specs\r7-clipboard-interactions.e2e.ps1",
            "scripts\e2e\specs\r7-hardware-tier-release.e2e.ps1",
            "scripts\e2e\specs\r7-desktop-apps-and-cli.e2e.ps1"
        )
    }
)

$allResults = New-Object 'System.Collections.Generic.List[object]'
$overallSw = [System.Diagnostics.Stopwatch]::StartNew()
$anyFailed = $false

try {
    foreach ($batch in $r7Batches) {
        $selectedSpecs = @($batch.Specs | ForEach-Object { Join-Path $ProjectRoot $_ } | Where-Object {
            [string]::IsNullOrWhiteSpace($Filter) -or ($_ -like "*$Filter*")
        })
        if ($selectedSpecs.Count -eq 0) { continue }

        $jsonOut = Join-Path $ArtifactsDir ("session_{0}.json" -f $batch.SessionName)
        Write-Host ("`n[INFO] 启动 R7 会话批次 [{0}] ({1} Specs)..." -f $batch.SessionName, $selectedSpecs.Count) -ForegroundColor Cyan
        $specArgJoined = ($selectedSpecs -join ',')
        & pwsh -NoProfile -ExecutionPolicy Bypass -File $SessionRunner `
            -SessionName $batch.SessionName `
            -ConfigProfile $batch.Profile `
            -ExePath $ExePath `
            -SpecFiles $specArgJoined `
            -ResultJsonPath $jsonOut `
            -Namespace $Namespace

        $batchExit = $LASTEXITCODE
        if (Test-Path -LiteralPath $jsonOut) {
            $rep = Get-Content -LiteralPath $jsonOut -Raw -Encoding UTF8 | ConvertFrom-Json
            foreach ($r in $rep.results) {
                $allResults.Add([pscustomobject]@{
                    id         = $r.id
                    session    = $batch.SessionName
                    passed     = [bool]$r.passed
                    durationMs = [int]$r.durationMs
                    stderr     = [string]$r.stderr
                }) | Out-Null
            }
        }
        if ($batchExit -ne 0) { $anyFailed = $true }
    }

    if ($IncludeLegacySuite) {
        $legacyRuns = @(
            @{ Name = "legacy:capture-recording";   File = "scripts\test_capture_recording_e2e.ps1";        Args = @("-ExePath", $ExePath, "-Namespace", $Namespace) },
            @{ Name = "legacy:scroll-capture";      File = "scripts\test_scroll_capture_all_modes_e2e.ps1"; Args = @("-ExePath", $ExePath, "-Namespace", $Namespace) },
            @{ Name = "legacy:v1-7-21-ql-dupe";     File = "scripts\test_v1_7_21_e2e.ps1";                  Args = @("-ExePath", $ExePath, "-Namespace", $Namespace) },
            @{ Name = "legacy:window-kit-live";     File = "scripts\verify_window_kit_live.ps1";            Args = @("-BinaryDir", $BinDir, "-Namespace", $Namespace) },
            @{ Name = "legacy:theme-material";      File = "scripts\test_theme_material_e2e.ps1";           Args = @("-ExePath", $ExePath, "-Namespace", $Namespace) },
            @{ Name = "legacy:mece-memory";         File = "scripts\test_mece_all_features_memory_e2e.ps1"; Args = @("-BinDir", $BinDir, "-Namespace", $Namespace, "-SkipUnitTests") }
        )

        foreach ($leg in $legacyRuns) {
            if (-not [string]::IsNullOrWhiteSpace($Filter) -and ($leg.Name -notlike "*$Filter*")) { continue }
            $legPath = Join-Path $ProjectRoot $leg.File
            if (-not (Test-Path -LiteralPath $legPath)) { continue }
            Write-Host ("`n[INFO] 执行专题回归脚本 [{0}]..." -f $leg.Name) -ForegroundColor Cyan
            $lSw = [System.Diagnostics.Stopwatch]::StartNew()
            & pwsh -NoProfile -ExecutionPolicy Bypass -File $legPath @($leg.Args)
            $lExit = $LASTEXITCODE
            $lSw.Stop()
            $passed = ($lExit -eq 0)
            if (-not $passed) { $anyFailed = $true }
            $allResults.Add([pscustomobject]@{
                id         = $leg.Name
                session    = "legacy"
                passed     = $passed
                durationMs = [int]$lSw.ElapsedMilliseconds
                stderr     = if ($passed) { "" } else { "exit=$lExit" }
            }) | Out-Null
        }
    }
} finally {
    [void](Stop-T3kRepoSandboxProcessesOnly -ProjectRoot $ProjectRoot)
}

Start-Sleep -Milliseconds 300
$repoSandboxProcessCount = Get-T3kRepoSandboxProcessCount -ProjectRoot $ProjectRoot
if ($repoSandboxProcessCount -ne 0) {
    Write-Host ("[ERROR] 本仓沙箱进程未归零: RepoSandboxProcessCount={0}" -f $repoSandboxProcessCount) -ForegroundColor Red
    $anyFailed = $true
} else {
    Write-Host "[OK] 沙箱零残留验证通过: RepoSandboxProcessCount=0" -ForegroundColor Green
}

$overallSw.Stop()
$passCount = @($allResults | Where-Object { $_.passed }).Count
$totalCount = $allResults.Count
$pngArtifacts = @(Get-ChildItem -LiteralPath $ArtifactsDir -Filter "*.png" -File -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name)

$summaryObj = [pscustomobject]@{
    timestampUtc            = (Get-Date).ToUniversalTime().ToString("o")
    exePath                 = $ExePath
    namespace               = $Namespace
    repoSandboxProcessCount = $repoSandboxProcessCount
    totalSpecs              = $totalCount
    passedSpecs             = $passCount
    failedSpecs             = ($totalCount - $passCount)
    durationSec             = [Math]::Round($overallSw.Elapsed.TotalSeconds, 2)
    screenshots             = $pngArtifacts
    results                 = $allResults.ToArray()
}
$summaryJsonPath = Join-Path $ArtifactsDir "r7_e2e_summary.json"
[System.IO.File]::WriteAllText($summaryJsonPath, ($summaryObj | ConvertTo-Json -Depth 6), [System.Text.UTF8Encoding]::new($false))

$mdLines = New-Object 'System.Collections.Generic.List[string]'
$mdLines.Add("# Tools3000Rust R7 18-Domain Sandbox E2E Report") | Out-Null
$mdLines.Add("") | Out-Null
$mdLines.Add(('- Binary: `{0}`' -f $ExePath)) | Out-Null
$mdLines.Add(('- Namespace: `{0}`' -f $Namespace)) | Out-Null
$mdLines.Add(("- Result: **{0}/{1} PASS** ({2:N2}s)" -f $passCount, $totalCount, $overallSw.Elapsed.TotalSeconds)) | Out-Null
$mdLines.Add("") | Out-Null
$mdLines.Add("| Spec | Session | Status | Duration (ms) |") | Out-Null
$mdLines.Add("|---|---|---|---|") | Out-Null
foreach ($r in $allResults) {
    $st = if ($r.passed) { "[OK] PASS" } else { "[ERROR] FAIL" }
    $mdLines.Add(("| {0} | {1} | {2} | {3} |" -f $r.id, $r.session, $st, $r.durationMs)) | Out-Null
}
$mdLines.Add("") | Out-Null
$mdLines.Add(("Screenshots captured ({0}): {1}" -f $pngArtifacts.Count, ($pngArtifacts -join ", "))) | Out-Null
$mdReportPath = Join-Path $ArtifactsDir "R7_E2E_REPORT.md"
[System.IO.File]::WriteAllLines($mdReportPath, $mdLines, [System.Text.UTF8Encoding]::new($false))

Write-Host "`n===============================================================================" -ForegroundColor Cyan
Write-Host (" [SUMMARY] R7 全功能 E2E 完成: {0}/{1} 通过 | 截图产物 {2} 份 | 耗时 {3:N2}s" -f $passCount, $totalCount, $pngArtifacts.Count, $overallSw.Elapsed.TotalSeconds) -ForegroundColor Cyan
Write-Host (" [REPORT]  {0}" -f $mdReportPath) -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan

if ($anyFailed -or $totalCount -eq 0) {
    exit 1
}
exit 0
