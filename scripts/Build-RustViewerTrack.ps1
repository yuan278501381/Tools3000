#!/usr/bin/env pwsh
<#
.SYNOPSIS
Tools3000 统一 Rust Workspace 并发测试与单命令 Release 构建轨道 (Build-RustViewerTrack)

.DESCRIPTION
基于仓库根单一 Cargo Workspace (Cargo.toml + 单一 target/) 的零硬编码构建引擎：
  1. 工具链目标架构强校验 (x86_64 / aarch64)；
  2. 宿主机同构编译一律不传 --target（统一写入仓库根 target/debug 与 target/release，
     彻底消除 target/debug 与 target/<triple>/debug 双胞胎分裂与重复构建）；
     仅交叉编译（如 x64 主机编 arm64）时才显式传 --target aarch64-pc-windows-msvc；
  3. 测试阶段调用 CAT-TIA 引擎自动发现全仓 13 个 Rust Crate 并发/共享缓存执行 cargo test；
  4. Release 阶段在仓库根执行单条全局并发 `cargo build --release -p ...`，
     让 Cargo 依赖图调度器一次性复用共享依赖（Slint / GPUI / windows-rs / serde / resvg）。
#>
param(
    [Parameter(Mandatory = $true)]
    [string]$ViewerProjectDir,
    [string]$CliProjectDir = "",
    [string]$WindowKitProjectDir = "",
    [string]$ClipboardUiProjectDir = "",
    [Parameter(Mandatory = $true)]
    [ValidateSet("x64", "arm64")]
    [string]$Arch,
    [Parameter(Mandatory = $true)]
    [string]$CargoPath,
    [switch]$SkipTests = $false,
    [switch]$NoTestCache = $false
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$TrackSw = [System.Diagnostics.Stopwatch]::StartNew()
$ViewerRustTarget = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
$HostArch = if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq [System.Runtime.InteropServices.Architecture]::Arm64) { "arm64" } else { "x64" }
$IsCrossCompile = ($Arch -ne $HostArch)
$CargoBinDir = Split-Path -Parent $CargoPath
$SrcRoot = Split-Path -Parent $ViewerProjectDir
$ProjectRoot = Split-Path -Parent $SrcRoot
$RootCargoToml = Join-Path $ProjectRoot "Cargo.toml"

if (-not (Test-Path -LiteralPath $RootCargoToml -PathType Leaf)) {
    throw "缺少仓库根统一 Rust Workspace 清单: $RootCargoToml"
}

# 1. 目标架构工具链强校验
$RustupCmd = Get-Command "rustup" -ErrorAction SilentlyContinue
if (-not $RustupCmd -and (Test-Path -LiteralPath (Join-Path $CargoBinDir "rustup.exe"))) {
    $RustupCmd = Get-Command (Join-Path $CargoBinDir "rustup.exe") -ErrorAction SilentlyContinue
}
if (-not $RustupCmd -and (Test-Path -LiteralPath (Join-Path $env:USERPROFILE ".cargo\bin\rustup.exe"))) {
    $RustupCmd = Get-Command (Join-Path $env:USERPROFILE ".cargo\bin\rustup.exe") -ErrorAction SilentlyContinue
}

if ($RustupCmd) {
    $InstalledRustTargets = @(& $RustupCmd.Source target list --installed 2>$null | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    if ($LASTEXITCODE -ne 0) {
        throw "无法通过 rustup 查询已安装的 Rust 编译目标（退出码: $LASTEXITCODE）。"
    }
    if ($ViewerRustTarget -notin $InstalledRustTargets) {
        throw "未安装 Rust 目标工具链 '$ViewerRustTarget'（当前已安装: $($InstalledRustTargets -join ', ')）。请先执行: rustup target add $ViewerRustTarget"
    }
    Write-Host "[RUST] [OK] Rust 目标工具链校验通过: $ViewerRustTarget (host=$HostArch, cross=$IsCrossCompile)" -ForegroundColor Green
} elseif ($IsCrossCompile) {
    $RustcCmd = Get-Command "rustc" -ErrorAction SilentlyContinue
    if (-not $RustcCmd -and (Test-Path -LiteralPath (Join-Path $CargoBinDir "rustc.exe"))) {
        $RustcCmd = Get-Command (Join-Path $CargoBinDir "rustc.exe") -ErrorAction SilentlyContinue
    }
    if (-not $RustcCmd) {
        throw "交叉编译未找到 rustup 或 rustc，无法验证 Rust 目标 '$ViewerRustTarget' 是否已安装。"
    }
    $RustSysroot = (& $RustcCmd.Source --print sysroot 2>$null).Trim()
    if ([string]::IsNullOrWhiteSpace($RustSysroot) -or -not (Test-Path -LiteralPath (Join-Path $RustSysroot "lib\rustlib\$ViewerRustTarget"))) {
        throw "未安装 Rust 交叉编译目标标准库 '$ViewerRustTarget'（sysroot: $RustSysroot）。请先执行: rustup target add $ViewerRustTarget"
    }
    Write-Host "[RUST] [OK] Rust 交叉编译 sysroot 目标工具链校验通过: $ViewerRustTarget" -ForegroundColor Green
}

# 2. 自发现全部 Rust Crate 单元测试（接入 CAT-TIA 内容寻址凭证，共享根 target/debug）
if (-not $SkipTests -and -not $IsCrossCompile) {
    $TestSw = [System.Diagnostics.Stopwatch]::StartNew()
    $CatTiaEngine = Join-Path $ProjectRoot "scripts\cat-tia\engine.mjs"
    if ((Test-Path -LiteralPath $CatTiaEngine -PathType Leaf) -and (Get-Command "node" -ErrorAction SilentlyContinue)) {
        $EngineArgs = @(
            $CatTiaEngine,
            "--root", $ProjectRoot,
            "--mode", "release",
            "--scope", "rust",
            "--arch", $Arch
        )
        if ($NoTestCache -or $env:CI -eq 'true' -or $env:GITHUB_ACTIONS -eq 'true') {
            $EngineArgs += "--no-cache"
        }
        Write-Host "[RUST] 启动 CAT-TIA 全仓统一 Workspace 单元测试..." -ForegroundColor Cyan
        & node @EngineArgs
        if ($LASTEXITCODE -ne 0) {
            throw "Rust 全仓单元测试门禁失败！退出码: $LASTEXITCODE"
        }
    } else {
        Push-Location $ProjectRoot
        try {
            Write-Host "[RUST] 运行统一 Workspace 全量单元测试 (cargo test --workspace)..." -ForegroundColor Cyan
            & $CargoPath test --workspace
            if ($LASTEXITCODE -ne 0) {
                throw "Rust 统一 Workspace 单元测试失败，退出码: $LASTEXITCODE"
            }
        } finally {
            Pop-Location
        }
    }
    $TestSw.Stop()
    Write-Host ("[RUST] [OK] 全仓 Rust 单元测试门禁通过 ({0:N2}s)" -f $TestSw.Elapsed.TotalSeconds) -ForegroundColor Green
}

# 3. 自发现所有独立可执行/动态库产物 Crate (src/main.rs、[[bin]] 或 cdylib)，
#    在仓库根执行单条全局并发 cargo build --release -p <pkg1> -p <pkg2> ...
$BinPackageNames = [System.Collections.Generic.List[string]]::new()
$DiscoveredTomls = Get-ChildItem -Path $SrcRoot -Filter "Cargo.toml" -Recurse -File |
    Where-Object { $_.FullName -notlike "*\target\*" } | Sort-Object FullName
foreach ($toml in $DiscoveredTomls) {
    $cDir = Split-Path -Parent $toml.FullName
    $rawToml = Get-Content -LiteralPath $toml.FullName -Raw -Encoding UTF8
    if ($rawToml -notmatch '(?m)^\[package\]') { continue }
    $isBinCrate = (Test-Path -LiteralPath (Join-Path $cDir "src\main.rs")) -or ($rawToml -match '\[\[bin\]\]') -or ($rawToml -match 'crate-type\s*=\s*\[[^\]]*"cdylib"')
    if (-not $isBinCrate) { continue }
    $nameMatch = [regex]::Match($rawToml, '(?ms)^\[package\][^\[]*?^name\s*=\s*"([^"]+)"')
    if ($nameMatch.Success) {
        $pkgName = $nameMatch.Groups[1].Value
        if (-not $BinPackageNames.Contains($pkgName)) {
            $BinPackageNames.Add($pkgName)
        }
    }
}

if ($BinPackageNames.Count -eq 0) {
    throw "未在 $SrcRoot 下发现任何可编译的独立 Rust 二进制/动态库包！"
}

$BuildSw = [System.Diagnostics.Stopwatch]::StartNew()
$CargoBuildArgs = [System.Collections.Generic.List[string]]::new()
$CargoBuildArgs.Add("build")
$CargoBuildArgs.Add("--release")
if ($IsCrossCompile) {
    $CargoBuildArgs.Add("--target")
    $CargoBuildArgs.Add($ViewerRustTarget)
}
foreach ($pkg in $BinPackageNames) {
    $CargoBuildArgs.Add("-p")
    $CargoBuildArgs.Add($pkg)
}

$TargetDesc = if ($IsCrossCompile) { "cross target=$ViewerRustTarget" } else { "native host=$HostArch (shared target/release)" }
Write-Host "[RUST] 统一 Workspace 单命令全局并发 Release 编译 $($BinPackageNames.Count) 个产物包 ($TargetDesc): $($BinPackageNames -join ', ')..." -ForegroundColor Cyan

Push-Location $ProjectRoot
try {
    & $CargoPath @CargoBuildArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Rust 统一 Workspace Release 编译失败，退出码: $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

$BuildSw.Stop()
$TrackSw.Stop()
Write-Host ("[RUST] [OK] Rust 统一 Workspace Release 轨道完成 (build={0:N2}s, total={1:N2}s)" -f $BuildSw.Elapsed.TotalSeconds, $TrackSw.Elapsed.TotalSeconds) -ForegroundColor Green
