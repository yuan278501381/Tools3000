#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Tools3000Rust 同机防互杀隔离沙箱管理脚本（严禁触碰并行 Tools3000 C++ 会话）。

.DESCRIPTION
    1. 导出本仓库专属隔离环境变量（TOOLS3000_RUNTIME_NS / TOOLS3000_DATA_DIR / TOOLS3000_ALLOW_SCM_SERVICE），
       确保单实例互斥锁、Named Pipe、数据目录与原 c:\repo\Tools3000 100% 物理隔离；
    2. -Status               : 只读巡检本仓库沙箱路径及系统中 Tools3000* 进程所属目录；
    3. -StopSandboxProcesses : 严格按 ExecutablePath 前缀仅终止位于本仓库目录树下的进程，
                               绝不执行全局 Stop-Process -Name Tools3000* 误杀原仓库会话；
    4. -PrintEnv             : 输出可直接注入当前 Shell 的环境变量配置。
#>
param(
    [string]$Namespace = "Tools3000RustDev",
    [string]$DataDir = "",
    [switch]$Status = $false,
    [switch]$StopSandboxProcesses = $false,
    [switch]$PrintEnv = $false,
    [switch]$Quiet = $false
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$RepoRoot = (Resolve-Path (Split-Path -Parent $PSScriptRoot)).Path.TrimEnd('\')
$SandboxDataDir = if (-not [string]::IsNullOrWhiteSpace($DataDir)) {
    [System.IO.Path]::GetFullPath($DataDir)
} else {
    Join-Path $RepoRoot ".sandbox\appdata"
}

function Test-PathInsideRepo {
    param([string]$CandidatePath, [string]$AllowedRoot)
    if ([string]::IsNullOrWhiteSpace($CandidatePath)) { return $false }
    $normCandidate = $CandidatePath.Replace('/', '\').TrimEnd('\')
    $normRoot = $AllowedRoot.Replace('/', '\').TrimEnd('\') + '\'
    return $normCandidate.StartsWith($normRoot, [System.StringComparison]::OrdinalIgnoreCase)
}

function Get-Tools3000ProcessInventory {
    $procs = Get-CimInstance Win32_Process -Filter "Name LIKE 'Tools3000%' OR Name LIKE 'tools3000%'" -ErrorAction SilentlyContinue
    if (-not $procs) { return @() }
    return @($procs | ForEach-Object {
        $inSandbox = Test-PathInsideRepo -CandidatePath $_.ExecutablePath -AllowedRoot $RepoRoot
        [PSCustomObject]@{
            ProcessId      = $_.ProcessId
            Name           = $_.Name
            InCurrentRepo  = $inSandbox
            ExecutablePath = if ($_.ExecutablePath) { $_.ExecutablePath } else { "<unknown>" }
        }
    })
}

# 默认先确保沙箱数据目录存在
if (-not (Test-Path $SandboxDataDir)) {
    New-Item -ItemType Directory -Path $SandboxDataDir -Force | Out-Null
}

# 注入当前进程作用域环境变量（若被 dot-source 调用，直接生效于调用方 Shell）
$env:TOOLS3000_RUNTIME_NS = $Namespace
$env:TOOLS3000_DATA_DIR = $SandboxDataDir
$env:TOOLS3000_DATA_ROOT = $SandboxDataDir
$env:TOOLS3000_ALLOW_SCM_SERVICE = "0"
$env:TOOLS3000_REPO_ISOLATION_ROOT = $RepoRoot

if (-not $Quiet -and ($PrintEnv -or (-not $Status -and -not $StopSandboxProcesses))) {
    Write-Host "[OK] Tools3000Rust 同机物理隔离沙箱已就绪："
    Write-Host "  TOOLS3000_RUNTIME_NS          = $($env:TOOLS3000_RUNTIME_NS)"
    Write-Host "  TOOLS3000_DATA_DIR            = $($env:TOOLS3000_DATA_DIR)"
    Write-Host "  TOOLS3000_DATA_ROOT           = $($env:TOOLS3000_DATA_ROOT)"
    Write-Host "  TOOLS3000_ALLOW_SCM_SERVICE   = $($env:TOOLS3000_ALLOW_SCM_SERVICE)"
    Write-Host "  TOOLS3000_REPO_ISOLATION_ROOT = $($env:TOOLS3000_REPO_ISOLATION_ROOT)"
}

if ($Status) {
    $inv = Get-Tools3000ProcessInventory
    Write-Host "[INFO] 当前仓库隔离根路径：$RepoRoot"
    if ($inv.Count -eq 0) {
        Write-Host "[OK] 当前无运行中的 Tools3000* 进程。"
    } else {
        $inv | Format-Table -AutoSize
    }
}

if ($StopSandboxProcesses) {
    $inv = Get-Tools3000ProcessInventory
    $stopped = 0
    $skipped = 0
    foreach ($p in $inv) {
        if ($p.InCurrentRepo) {
            try {
                Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop
                Write-Host "[OK] 已安全终止本仓库沙箱进程 PID=$($p.ProcessId) ($($p.Name))"
                $stopped++
            } catch {
                Write-Host "[WARN] 终止 PID=$($p.ProcessId) 失败：$($_.Exception.Message)"
            }
        } else {
            Write-Host "[INFO] 已跳过外部/并行仓库进程（受保护，严禁误杀）PID=$($p.ProcessId) ($($p.Name)) -> $($p.ExecutablePath)"
            $skipped++
        }
    }
    Write-Host "[OK] 精准清理完成：终止本仓进程=$stopped，保护跳过外部进程=$skipped。"
}
