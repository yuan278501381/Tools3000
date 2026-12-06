#!/usr/bin/env pwsh
<#
.SYNOPSIS
Tools3000 Rust 全仓自发现并发测试与 Release 构建轨道 (Build-RustViewerTrack)

.DESCRIPTION
面向未来增删 Rust Crate 的零硬编码并发引擎：
  1. 工具链目标架构强校验 (x86_64 / aarch64)；
  2. 测试阶段调用 CAT-TIA 引擎自动递归发现 src/**/Cargo.toml 全部 Crate（含 viewer / cli / window_kit /
     rust_clipboard / rust_engine / rust_content 及未来新增任意 Crate），并发执行 cargo test 并消费/写入
     版本无关内容寻址凭证（未改动 Crate 0ms 跳过！）；
  3. Release 编译阶段自动发现全部独立可执行工具 Crate (src/main.rs 或 [[bin]]) 并行 cargo build --release，
     彻底取代旧版串行硬编码编译。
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
$CargoBinDir = Split-Path -Parent $CargoPath
$SrcRoot = Split-Path -Parent $ViewerProjectDir
$ProjectRoot = Split-Path -Parent $SrcRoot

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
    Write-Host "[RUST] [OK] Rust 目标工具链校验通过: $ViewerRustTarget" -ForegroundColor Green
} elseif ($Arch -eq "arm64") {
    $RustcCmd = Get-Command "rustc" -ErrorAction SilentlyContinue
    if (-not $RustcCmd -and (Test-Path -LiteralPath (Join-Path $CargoBinDir "rustc.exe"))) {
        $RustcCmd = Get-Command (Join-Path $CargoBinDir "rustc.exe") -ErrorAction SilentlyContinue
    }
    if (-not $RustcCmd) {
        throw "ARM64 交叉编译未找到 rustup 或 rustc，无法验证 Rust 目标 '$ViewerRustTarget' 是否已安装。"
    }
    $RustSysroot = (& $RustcCmd.Source --print sysroot 2>$null).Trim()
    if ([string]::IsNullOrWhiteSpace($RustSysroot) -or -not (Test-Path -LiteralPath (Join-Path $RustSysroot "lib\rustlib\$ViewerRustTarget"))) {
        throw "未安装 Rust ARM64 目标标准库 '$ViewerRustTarget'（sysroot: $RustSysroot）。请先执行: rustup target add $ViewerRustTarget"
    }
    Write-Host "[RUST] [OK] Rust ARM64 sysroot 目标工具链校验通过: $ViewerRustTarget" -ForegroundColor Green
}

# 2. 自发现全部 Rust Crate 并发单元测试（接入 CAT-TIA 内容寻址凭证）
if (-not $SkipTests -and $Arch -eq "x64") {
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
        Write-Host "[RUST] 启动 CAT-TIA 全仓 Rust Crate 自发现并发单元测试..." -ForegroundColor Cyan
        & node @EngineArgs
        if ($LASTEXITCODE -ne 0) {
            throw "Rust 全仓单元测试门禁失败！退出码: $LASTEXITCODE"
        }
    } else {
        # 无 Node 回退：仍按自发现递归跑全部 Cargo.toml
        $AllTomls = Get-ChildItem -Path $SrcRoot -Filter "Cargo.toml" -Recurse -File |
            Where-Object { $_.FullName -notlike "*\target\*" } | Sort-Object FullName
        foreach ($toml in $AllTomls) {
            $cDir = Split-Path -Parent $toml.FullName
            Push-Location $cDir
            try {
                Write-Host "[RUST] 运行单元测试: $cDir..." -ForegroundColor Cyan
                & $CargoPath test --target $ViewerRustTarget
                if ($LASTEXITCODE -ne 0) { throw "Rust 单元测试失败 ($cDir)，退出码: $LASTEXITCODE" }
            } finally {
                Pop-Location
            }
        }
    }
    $TestSw.Stop()
    Write-Host ("[RUST] [OK] 全仓 Rust 单元测试门禁通过 ({0:N2}s)" -f $TestSw.Elapsed.TotalSeconds) -ForegroundColor Green
}

# 3. 自发现所有独立可执行/动态库产物 Crate (src/main.rs、[[bin]] 或 cdylib) 并行执行 Release 增量构建
$BinCrateDirs = [System.Collections.Generic.List[string]]::new()
$DiscoveredTomls = Get-ChildItem -Path $SrcRoot -Filter "Cargo.toml" -Recurse -File |
    Where-Object { $_.FullName -notlike "*\target\*" } | Sort-Object FullName
foreach ($toml in $DiscoveredTomls) {
    $cDir = Split-Path -Parent $toml.FullName
    $rawToml = Get-Content -LiteralPath $toml.FullName -Raw -Encoding UTF8
    $isBinCrate = (Test-Path -LiteralPath (Join-Path $cDir "src\main.rs")) -or ($rawToml -match '\[\[bin\]\]') -or ($rawToml -match 'crate-type\s*=\s*\[[^\]]*"cdylib"')
    if ($isBinCrate -and -not $BinCrateDirs.Contains($cDir)) {
        $BinCrateDirs.Add($cDir)
    }
}
# 兼容显式指定的外部目录（若不在 src/ 树内）
foreach ($explicitDir in @($ViewerProjectDir, $CliProjectDir, $WindowKitProjectDir, $ClipboardUiProjectDir)) {
    if (-not [string]::IsNullOrWhiteSpace($explicitDir) -and (Test-Path -LiteralPath (Join-Path $explicitDir "Cargo.toml"))) {
        $resolved = (Resolve-Path -LiteralPath $explicitDir).Path
        if (-not $BinCrateDirs.Contains($resolved)) {
            $BinCrateDirs.Add($resolved)
        }
    }
}

$BuildSw = [System.Diagnostics.Stopwatch]::StartNew()
Write-Host "[RUST] 并行增量编译 $($BinCrateDirs.Count) 个独立 Rust 二进制工具 ($Arch Release, target=$ViewerRustTarget)..." -ForegroundColor Cyan

$RunningBuilds = @()
try {
    foreach ($cDir in $BinCrateDirs) {
        $crateLeaf = Split-Path -Leaf $cDir
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $CargoPath
        $psi.Arguments = "build --release --target $ViewerRustTarget"
        $psi.WorkingDirectory = $cDir
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
        $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
        $psi.CreateNoWindow = $true

        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $proc = [System.Diagnostics.Process]::Start($psi)
        $RunningBuilds += [pscustomobject]@{
            Name    = $crateLeaf
            Dir     = $cDir
            Proc    = $proc
            Sw      = $sw
            OutTask = $proc.StandardOutput.ReadToEndAsync()
            ErrTask = $proc.StandardError.ReadToEndAsync()
        }
    }

    while ($RunningBuilds | Where-Object { -not $_.Proc.HasExited }) {
        foreach ($b in $RunningBuilds) {
            if ($b.Proc.HasExited -and $b.Sw.IsRunning) { $b.Sw.Stop() }
        }
        Start-Sleep -Milliseconds 60
    }
    foreach ($b in $RunningBuilds) {
        if ($b.Sw.IsRunning) { $b.Sw.Stop() }
    }

    $FailedBuilds = @()
    foreach ($b in $RunningBuilds) {
        $sec = [math]::Round($b.Sw.Elapsed.TotalSeconds, 2)
        if ($b.Proc.ExitCode -eq 0) {
            Write-Host ("[RUST] [OK] {0,-14} Release 编译完成 ({1:N2}s)" -f $b.Name, $sec) -ForegroundColor Green
        } else {
            Write-Host ("[RUST] [FAIL] {0,-14} Release 编译失败 (exit={1}, {2:N2}s)" -f $b.Name, $b.Proc.ExitCode, $sec) -ForegroundColor Red
            $outText = $b.OutTask.Result
            $errText = $b.ErrTask.Result
            if (-not [string]::IsNullOrWhiteSpace($outText)) { [Console]::Out.WriteLine($outText.TrimEnd()) }
            if (-not [string]::IsNullOrWhiteSpace($errText)) { [Console]::Error.WriteLine($errText.TrimEnd()) }
            $FailedBuilds += "$($b.Name)(exit=$($b.Proc.ExitCode))"
        }
    }

    if ($FailedBuilds.Count -gt 0) {
        throw "Rust 并行 Release 编译失败: $($FailedBuilds -join ', ')"
    }
} finally {
    foreach ($b in $RunningBuilds) {
        if ($b.Proc -and -not $b.Proc.HasExited) {
            try { $b.Proc.Kill($true) } catch {}
        }
    }
}

$BuildSw.Stop()
$TrackSw.Stop()
Write-Host ("[RUST] [OK] Rust 全量并行轨道完成 (build={0:N2}s, total={1:N2}s)" -f $BuildSw.Elapsed.TotalSeconds, $TrackSw.Elapsed.TotalSeconds) -ForegroundColor Green
