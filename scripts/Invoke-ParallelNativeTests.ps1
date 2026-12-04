#!/usr/bin/env pwsh
<#
.SYNOPSIS
Tools3000 原生 C++ 单元测试调度器 (兼容多领域 CAT-TIA 矩阵与传统单体回退)

.DESCRIPTION
优先通过 scripts/cat-tia/engine.mjs 调度由 CMake 自动注册的多领域测试套件
(Tools3000Tests_Core / Gesture / Search / Dialog / Ui / Capture / Ocr 及未来新增任意领域)，
享受编译器 .tlog 级精确 TIA、资源池隔离并发与版本无关内容寻址缓存；
若运行在旧单体构建树或无 Node.js 环境，自动无缝回退至原生沙箱执行，绝不漏测任何一条 GTest 断言。
#>
param(
    [string]$TestExePath = "",
    [string]$TraceId = "gtest",
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [ValidateSet("Debug", "Release", "RelWithDebInfo", "MinSizeRel")]
    [string]$Config = "Release",
    [switch]$NoCache = $false
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$BuildDirName = if ($Arch -eq "x64") { "build" } else { "build-$Arch" }
$RegistryPath = Join-Path $ProjectRoot "$BuildDirName\tools3000_test_registry.json"
$CatTiaEngine = Join-Path $ProjectRoot "scripts\cat-tia\engine.mjs"

# 1. 优先走多领域 CAT-TIA 测试引擎（支持内容寻址缓存 + 编译期 .tlog 依赖图 + 资源池并发 + GTest 全量用例数学防漏对账）
if ((Test-Path -LiteralPath $CatTiaEngine -PathType Leaf) -and
    (Test-Path -LiteralPath $RegistryPath -PathType Leaf) -and
    (Get-Command "node" -ErrorAction SilentlyContinue)) {
    $EngineArgs = @(
        $CatTiaEngine,
        "--root", $ProjectRoot,
        "--mode", "release",
        "--scope", "cpp",
        "--arch", $Arch,
        "--config", $Config
    )
    if ($NoCache -or $env:CI -eq 'true' -or $env:GITHUB_ACTIONS -eq 'true') {
        $EngineArgs += "--no-cache"
    }
    Write-Host "[TEST] 启动 CAT-TIA 多领域 C++ 单元测试矩阵调度器 (Arch=$Arch, Config=$Config, NoCache=$NoCache)..." -ForegroundColor Cyan
    & node @EngineArgs
    if ($LASTEXITCODE -ne 0) {
        throw "CAT-TIA 多领域 C++ 单元测试门禁失败！退出码: $LASTEXITCODE"
    }
    return
}

# 2. 无 Node.js 或注册表直接扫描多领域 EXE 兜底运行
$BinDir = Join-Path $ProjectRoot "$BuildDirName\bin\$Config"
$DomainExes = @()
if (Test-Path -LiteralPath $BinDir -PathType Container) {
    $DomainExes = @(Get-ChildItem -LiteralPath $BinDir -Filter "Tools3000Tests_*.exe" -File | Sort-Object Name)
}
if ($DomainExes.Count -gt 0) {
    $wallSw = [System.Diagnostics.Stopwatch]::StartNew()
    $totalRan = 0
    Write-Host "[TEST] 启动无 Node 兜底模式：依次在独立沙箱中执行 $($DomainExes.Count) 个领域 C++ 测试套件..." -ForegroundColor Yellow
    foreach ($exe in $DomainExes) {
        $sandboxDir = Join-Path ([System.IO.Path]::GetTempPath()) ("tools3000_gtest_" + $TraceId + "_" + [guid]::NewGuid().ToString("N").Substring(0, 6))
        New-Item -ItemType Directory -Path $sandboxDir -Force | Out-Null
        $hostModels = Join-Path $env:LOCALAPPDATA "Tools3000\models"
        $juncPath = Join-Path $sandboxDir "models"
        try {
            if (Test-Path -LiteralPath $hostModels -PathType Container) {
                $null = New-Item -ItemType Junction -Path $juncPath -Target $hostModels
            }
            $prevRoot = $env:TOOLS3000_DATA_ROOT
            $prevMode = $env:TOOLS3000_TEST_MODE
            $env:TOOLS3000_DATA_ROOT = $sandboxDir
            $env:TOOLS3000_TEST_MODE = "1"
            try {
                $sw = [System.Diagnostics.Stopwatch]::StartNew()
                $out = & $exe.FullName --gtest_brief=1 2>&1
                $exitCode = $LASTEXITCODE
                $sw.Stop()
                if ($exitCode -ne 0) {
                    $out | ForEach-Object { Write-Host $_ }
                    throw "C++ 领域测试失败: $($exe.Name) (exit=$exitCode)"
                }
                $m = [regex]::Match(($out -join "`n"), '\[==========\] (\d+) tests? from \d+ test suites? ran')
                $ran = if ($m.Success) { [int]$m.Groups[1].Value } else { 0 }
                $totalRan += $ran
                Write-Host ("[TEST] [OK] {0,-28} : {1,3} tests passed ({2:N2}s)" -f $exe.BaseName, $ran, $sw.Elapsed.TotalSeconds) -ForegroundColor Green
            } finally {
                if ($null -eq $prevRoot) { Remove-Item Env:TOOLS3000_DATA_ROOT -ErrorAction SilentlyContinue } else { $env:TOOLS3000_DATA_ROOT = $prevRoot }
                if ($null -eq $prevMode) { Remove-Item Env:TOOLS3000_TEST_MODE -ErrorAction SilentlyContinue } else { $env:TOOLS3000_TEST_MODE = $prevMode }
            }
        } finally {
            if (Test-Path -LiteralPath $juncPath) { try { [System.IO.Directory]::Delete($juncPath) } catch {} }
            Remove-Item -LiteralPath $sandboxDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    $wallSw.Stop()
    Write-Host ("[TEST] [OK] 全量 {0} 个原生 C++ 单元测试 100% 通过 (耗时: {1:N2}s)" -f $totalRan, $wallSw.Elapsed.TotalSeconds) -ForegroundColor Green
    return
}

# 3. 兼容旧版单体 Tools3000Tests.exe
if ([string]::IsNullOrWhiteSpace($TestExePath) -or -not (Test-Path -LiteralPath $TestExePath -PathType Leaf)) {
    throw "找不到任何 C++ 单元测试可执行文件 (Tools3000Tests_*.exe 或 $TestExePath)"
}
$sandboxDir = Join-Path ([System.IO.Path]::GetTempPath()) ("tools3000_gtest_legacy_" + $TraceId)
New-Item -ItemType Directory -Path $sandboxDir -Force | Out-Null
try {
    $env:TOOLS3000_DATA_ROOT = $sandboxDir
    $env:TOOLS3000_TEST_MODE = "1"
    & $TestExePath --gtest_brief=1
    if ($LASTEXITCODE -ne 0) {
        throw "原生 C++ 单元测试失败 (exit=$LASTEXITCODE)"
    }
} finally {
    Remove-Item -LiteralPath $sandboxDir -Recurse -Force -ErrorAction SilentlyContinue
}
