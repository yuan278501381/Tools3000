#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Tools3000 统一智能测试与验证门禁入口 (CAT-TIA Unified Test Runner)

.DESCRIPTION
    面向开发者、AI 智能体、deploy.ps1 与 release.ps1 的单一测试入口：
      -Mode smart        : L0 极速编码微循环（仅跑工作区改动通过 TIA 命中的受影响单测与静态门禁）
      -Mode affected     : L1 提交前增量门禁（基于 origin/main...HEAD 跑全部受影响单测 + E2E 并写入凭证）
      -Mode release      : L2 发版权威门禁（全仓 100% 逻辑覆盖，自动复用同内容指纹通过凭证）
      -Mode full-nocache : L3 全量冷复验（忽略所有缓存，强制跑满全部单测、静态门禁与 E2E）
      -Mode plan         : 仅输出 TIA 影响分析与缓存命中预测，不实际执行
      -Mode status       : 查看缓存健康度与全仓自发现单元清单
      -Mode prune        : 清理过期缓存（附加 -All 清空全部缓存）

.EXAMPLE
    pwsh scripts/test.ps1 -Mode smart
    pwsh scripts/test.ps1 -Mode affected -Scope rust,gates
    pwsh scripts/test.ps1 -Mode release -Scope all
    pwsh scripts/test.ps1 -Mode full-nocache -Scope rust
#>
param(
    [ValidateSet("smart", "affected", "release", "full-nocache", "plan", "status", "prune")]
    [string]$Mode = "smart",
    [string]$Scope = "all",
    [string]$BaseRef = "",
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [ValidateSet("Debug", "Release", "RelWithDebInfo", "MinSizeRel")]
    [string]$Config = "Release",
    [string]$ExePath = "",
    [switch]$NoCache = $false,
    [switch]$DryRun = $false,
    [switch]$Json = $false,
    [switch]$VerboseOutput = $false,
    [switch]$All = $false,
    [switch]$FailFast = $false
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$EngineScript = Join-Path $PSScriptRoot "cat-tia\engine.mjs"

if ([string]::IsNullOrWhiteSpace($env:TOOLS3000_RUNTIME_NS)) {
    $env:TOOLS3000_RUNTIME_NS = "Tools3000RustE2E"
}
if ([string]::IsNullOrWhiteSpace($env:TOOLS3000_ALLOW_SCM_SERVICE)) {
    $env:TOOLS3000_ALLOW_SCM_SERVICE = "0"
}
if ([string]::IsNullOrWhiteSpace($env:TOOLS3000_REPO_ISOLATION_ROOT)) {
    $env:TOOLS3000_REPO_ISOLATION_ROOT = $ProjectRoot
}

if (-not (Get-Command "node" -ErrorAction SilentlyContinue)) {
    throw "未找到 Node.js，无法启动 CAT-TIA 测试引擎。"
}

$NodeArgs = @(
    $EngineScript,
    "--root", $ProjectRoot,
    "--mode", $Mode,
    "--scope", $Scope,
    "--arch", $Arch,
    "--config", $Config
)
if (-not [string]::IsNullOrWhiteSpace($BaseRef)) { $NodeArgs += @("--base", $BaseRef) }
if (-not [string]::IsNullOrWhiteSpace($ExePath)) { $NodeArgs += @("--exe", $ExePath) }
if ($NoCache) { $NodeArgs += "--no-cache" }
if ($DryRun) { $NodeArgs += "--dry-run" }
if ($Json) { $NodeArgs += "--json" }
if ($VerboseOutput) { $NodeArgs += "--verbose" }
if ($All) { $NodeArgs += "--all" }
if ($FailFast) { $NodeArgs += "--fail-fast" }

& node @NodeArgs
exit $LASTEXITCODE
