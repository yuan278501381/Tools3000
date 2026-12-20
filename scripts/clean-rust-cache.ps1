#!/usr/bin/env pwsh
<#
.SYNOPSIS
Tools3000 统一 Rust Workspace target/ 缓存瘦身与历史残渣清理脚本 (clean-rust-cache.ps1)

.DESCRIPTION
防止长期开发升级依赖/工具链导致 target/ 滚雪球膨胀：
  1. 自动巡检并清理任何误生成的历史子目录孤岛 src/**/target；
  2. 清理仓库根 target/ 下超过指定天数（默认 14 天）未被访问的陈旧哈希依赖产物（deps / incremental / build）；
  3. 传 -Full 时等价于清空整个 target/ 执行冷重建；传 -DryRun 仅统计可释放空间不删文件。
#>
param(
    [int]$MaxAgeDays = 14,
    [switch]$Full = $false,
    [switch]$DryRun = $false
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$ProjectRoot = Split-Path -Parent $ScriptDir
$RootTarget = Join-Path $ProjectRoot "target"

function Get-DirBytes([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return [int64]0 }
    $sum = (Get-ChildItem -LiteralPath $Path -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object -Property Length -Sum).Sum
    if ($null -eq $sum) { return [int64]0 }
    return [int64]$sum
}

$FreedBytes = [int64]0

# 1. 清理误生成的历史孤岛 src/**/target
$LegacyTargets = @(Get-ChildItem -Path (Join-Path $ProjectRoot "src") -Directory -Recurse -Filter "target" -ErrorAction SilentlyContinue |
    Where-Object { (Split-Path -Parent $_.FullName) -notlike "*\target*" })
foreach ($td in $LegacyTargets) {
    $sz = Get-DirBytes $td.FullName
    $FreedBytes += $sz
    $rel = $td.FullName.Substring($ProjectRoot.Length + 1)
    if ($DryRun) {
        Write-Host ("[DRY-RUN] 将删除孤岛目录 {0} ({1:N2} GB)" -f $rel, ($sz / 1GB)) -ForegroundColor Yellow
    } else {
        Write-Host ("[INFO] 正在删除孤岛目录 {0} ({1:N2} GB)..." -f $rel, ($sz / 1GB)) -ForegroundColor Cyan
        Remove-Item -LiteralPath $td.FullName -Recurse -Force
    }
}

# 2. 清理仓库根 target/
if (Test-Path -LiteralPath $RootTarget) {
    $BeforeBytes = Get-DirBytes $RootTarget
    if ($Full) {
        $FreedBytes += $BeforeBytes
        if ($DryRun) {
            Write-Host ("[DRY-RUN] 将完整清空 target/ ({0:N2} GB)" -f ($BeforeBytes / 1GB)) -ForegroundColor Yellow
        } else {
            Write-Host ("[INFO] 正在完整清空 target/ ({0:N2} GB)..." -f ($BeforeBytes / 1GB)) -ForegroundColor Cyan
            Remove-Item -LiteralPath $RootTarget -Recurse -Force
        }
    } else {
        $Cutoff = (Get-Date).AddDays(-$MaxAgeDays)
        $SubDirs = @("deps", "incremental", "build", ".fingerprint")
        $ProfileDirs = @(Get-ChildItem -LiteralPath $RootTarget -Directory -ErrorAction SilentlyContinue)
        $Candidates = [System.Collections.Generic.List[string]]::new()
        foreach ($pd in $ProfileDirs) {
            if ($pd.Name -in @("debug", "release")) {
                $Candidates.Add($pd.FullName)
            } else {
                foreach ($nested in @("debug", "release")) {
                    $np = Join-Path $pd.FullName $nested
                    if (Test-Path -LiteralPath $np -PathType Container) { $Candidates.Add($np) }
                }
            }
        }
        $StaleCount = 0
        foreach ($profDir in $Candidates) {
            foreach ($sub in $SubDirs) {
                $sp = Join-Path $profDir $sub
                if (-not (Test-Path -LiteralPath $sp -PathType Container)) { continue }
                $staleFiles = @(Get-ChildItem -LiteralPath $sp -File -Recurse -ErrorAction SilentlyContinue |
                    Where-Object { $_.LastWriteTime -lt $Cutoff })
                foreach ($f in $staleFiles) {
                    $FreedBytes += $f.Length
                    $StaleCount++
                    if (-not $DryRun) {
                        Remove-Item -LiteralPath $f.FullName -Force -ErrorAction SilentlyContinue
                    }
                }
            }
        }
        Write-Host ("[INFO] 扫描根 target/ (当前 {0:N2} GB): 发现 {1} 个超过 {2} 天的陈旧哈希产物" -f ($BeforeBytes / 1GB), $StaleCount, $MaxAgeDays) -ForegroundColor Cyan
    }
}

$AfterBytes = if ($DryRun) { (Get-DirBytes $RootTarget) - $FreedBytes } else { Get-DirBytes $RootTarget }
if ($AfterBytes -lt 0) { $AfterBytes = 0 }
Write-Host ("[OK] Rust target 瘦身完成 (DryRun={0}): 释放 {1:N2} GB, 当前根 target/ 约 {2:N2} GB" -f $DryRun, ($FreedBytes / 1GB), ($AfterBytes / 1GB)) -ForegroundColor Green
