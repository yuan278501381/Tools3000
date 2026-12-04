#!/usr/bin/env pwsh
<#
.SYNOPSIS
Tools3000 前端高速确定性构建与 CAT-TIA 缓存质量门禁轨道 (Build-FrontendTrack)

.DESCRIPTION
设计目标：在 100% 保留全部质量门禁 (ESLint + 全量静态规范门禁 + Vitest 全量单测 + tsc -b + vite build + 生产 HTML 校验)
的前提下，彻底消除重复测试与版本号雪崩：
  1. Lockfile 依赖树规范化 SHA-256 哨兵：仅当依赖树真实变更、node_modules 缺失或 -CleanBuild 时才运行 npm ci；
  2. CAT-TIA 内容寻址门禁：调用 scripts/cat-tia/engine.mjs 并发调度 eslint / typecheck / vitest 与分域静态规范门禁；
     同一业务代码指纹（自动剥离 VERSION / changelogData.json / package.json 自身版本）已通过时 0.05s 凭证命中，绝不重复跑；
  3. 仅在打包阶段执行 npm run vite:build (~1s)，零重复扫描。
#>
param(
    [Parameter(Mandatory = $true)]
    [string]$UiDir,
    [switch]$Quick = $false,
    [switch]$CleanBuild = $false,
    [switch]$NoTestCache = $false,
    [switch]$SkipTests = $false
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

function Get-NpmDependencyTreeHash {
    param([Parameter(Mandatory = $true)][string]$LockFilePath)
    if (-not (Test-Path -LiteralPath $LockFilePath)) {
        return ""
    }
    $raw = [System.IO.File]::ReadAllText($LockFilePath, [System.Text.Encoding]::UTF8)
    $normalized = $raw
    $verMatches = [regex]::Matches($raw, '(?m)^(\s{2,6}"version"\s*:\s*")[^"]+(")')
    $toStrip = @()
    for ($i = 0; $i -lt [Math]::Min(2, $verMatches.Count); $i++) {
        if ($verMatches[$i].Index -lt 600) {
            $toStrip += $verMatches[$i]
        }
    }
    for ($j = $toStrip.Count - 1; $j -ge 0; $j--) {
        $m = $toStrip[$j]
        $normalized = $normalized.Substring(0, $m.Index) + $m.Groups[1].Value + "__SELF__" + $m.Groups[2].Value + $normalized.Substring($m.Index + $m.Length)
    }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($normalized)
        $hashBytes = $sha.ComputeHash($bytes)
        return ([System.BitConverter]::ToString($hashBytes) -replace '-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

$TrackSw = [System.Diagnostics.Stopwatch]::StartNew()
$ResolvedUiPath = (Resolve-Path -LiteralPath $UiDir).Path
if ($ResolvedUiPath.Length -ge 2 -and $ResolvedUiPath[1] -eq ':') {
    $ResolvedUiPath = $ResolvedUiPath.Substring(0, 1).ToUpperInvariant() + $ResolvedUiPath.Substring(1)
}
$UiDir = $ResolvedUiPath
$ProjectRoot = Split-Path -Parent $UiDir

Push-Location $UiDir
try {
    $NodeModulesDir = Join-Path $UiDir "node_modules"
    $LockFile = Join-Path $UiDir "package-lock.json"
    $StampFile = Join-Path $NodeModulesDir ".tools3000-deps.sha256"
    $CurrentDepsHash = Get-NpmDependencyTreeHash -LockFilePath $LockFile
    $SavedDepsHash = if (Test-Path -LiteralPath $StampFile) { (Get-Content -LiteralPath $StampFile -Raw).Trim() } else { "" }

    $NeedNpmCi = $CleanBuild -or (-not (Test-Path -LiteralPath $NodeModulesDir)) -or
                 ((-not $Quick) -and (-not [string]::IsNullOrEmpty($CurrentDepsHash)) -and ($SavedDepsHash -ne $CurrentDepsHash))

    if ($NeedNpmCi) {
        $CiSw = [System.Diagnostics.Stopwatch]::StartNew()
        Write-Host "[UI] 依赖锁文件已变更或首次冷建，执行 npm ci --prefer-offline --no-audit..." -ForegroundColor Cyan
        npm ci --prefer-offline --no-audit
        if ($LASTEXITCODE -ne 0) { throw "npm ci 失败，退出码: $LASTEXITCODE" }
        if (-not [string]::IsNullOrEmpty($CurrentDepsHash) -and (Test-Path -LiteralPath $NodeModulesDir)) {
            [System.IO.File]::WriteAllText($StampFile, $CurrentDepsHash, [System.Text.UTF8Encoding]::new($false))
        }
        $CiSw.Stop()
        Write-Host ("[UI] [OK] npm ci 完成 ({0:N2}s)" -f $CiSw.Elapsed.TotalSeconds) -ForegroundColor Green
    } else {
        Write-Host "[UI] [OK] package-lock.json 依赖树指纹一致，0ms 复用 node_modules / .eslintcache / tsbuildinfo" -ForegroundColor Green
    }

    # 先生成离线分页更新日志数据分块（<150ms）
    Write-Host "[UI] 执行 npm run gen:changelog (生成离线更新日志数据分块)..." -ForegroundColor Cyan
    npm run gen:changelog
    if ($LASTEXITCODE -ne 0) { throw "npm run gen:changelog 失败，退出码: $LASTEXITCODE" }

    # 通过 CAT-TIA 引擎执行前端全量质量门禁 (eslint + typecheck + vitest + 全量静态规范门禁分域缓存)
    if (-not $SkipTests) {
        $GateSw = [System.Diagnostics.Stopwatch]::StartNew()
        $CatTiaEngine = Join-Path $ProjectRoot "scripts\cat-tia\engine.mjs"
        if (Test-Path -LiteralPath $CatTiaEngine -PathType Leaf) {
            $EngineArgs = @(
                $CatTiaEngine,
                "--root", $ProjectRoot,
                "--mode", "release",
                "--scope", "ui,gates"
            )
            if ($CleanBuild -or $NoTestCache -or $env:CI -eq 'true' -or $env:GITHUB_ACTIONS -eq 'true') {
                $EngineArgs += "--no-cache"
            }
            Write-Host "[UI] 启动 CAT-TIA 前端质量门禁与测试引擎 (eslint || typecheck || vitest || 静态规范门禁分域缓存)..." -ForegroundColor Cyan
            & node @EngineArgs
            if ($LASTEXITCODE -ne 0) {
                throw "前端 CAT-TIA 质量门禁失败！退出码: $LASTEXITCODE"
            }
        } else {
            Write-Host "[UI] 回退执行传统前端门禁 (lint + test + typecheck)..." -ForegroundColor Yellow
            npm run lint
            if ($LASTEXITCODE -ne 0) { throw "npm run lint 失败" }
            npm run test
            if ($LASTEXITCODE -ne 0) { throw "npm run test 失败" }
            npm run typecheck
            if ($LASTEXITCODE -ne 0) { throw "npm run typecheck 失败" }
        }
        $GateSw.Stop()
        Write-Host ("[UI] [OK] 前端质量门禁与单测全部通过 ({0:N2}s)" -f $GateSw.Elapsed.TotalSeconds) -ForegroundColor Green
    } else {
        Write-Host "[UI] [WARN] 已指定 -SkipTests，跳过前端单测与静态门禁。" -ForegroundColor Yellow
    }

    # 门禁与类型检查均已全绿，直接极速执行 vite build + HTML 生产门禁 (~1s)
    $BundleSw = [System.Diagnostics.Stopwatch]::StartNew()
    Write-Host "[UI] 执行 npm run vite:build (vite build + HTML 生产门禁)..." -ForegroundColor Cyan
    npm run vite:build
    if ($LASTEXITCODE -ne 0) { throw "npm run vite:build 失败，退出码: $LASTEXITCODE" }
    $BundleSw.Stop()
    $TrackSw.Stop()
    Write-Host ("[UI] [OK] 前端轨道全量门禁与打包完成 (vite={0:N2}s, total={1:N2}s)" -f $BundleSw.Elapsed.TotalSeconds, $TrackSw.Elapsed.TotalSeconds) -ForegroundColor Green
} finally {
    Pop-Location
}
