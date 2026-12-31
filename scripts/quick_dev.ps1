<#
.SYNOPSIS
Tools3000 纯 Rust 极速增量开发启动脚本 (Pure Rust Rapid Dev Runner)

.DESCRIPTION
1. 通过 scripts/rust-sandbox-env.ps1 精准清理本仓库沙箱残留进程（绝不误杀外部生产实例）；
2. 增量编译 7 大纯 Rust 终局可执行文件（保持 uiAccess="false"）；
3. 聚合同步至 deploy_dist/ 并清零历史 C++/Slint/WindowKit/MediaWorker 残留；
4. 在同机隔离命名空间 (Tools3000RustDev) 下启动运行。
#>
param(
    [switch]$NoRun,
    [switch]$DebugProfile
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$sw = [System.Diagnostics.Stopwatch]::StartNew()
$ProjectRoot = Split-Path -Parent $PSScriptRoot
Set-Location $ProjectRoot

Write-Host "[INFO] [Tools3000 Rapid Dev] 正在准备纯 Rust 2024 极速增量编译..." -ForegroundColor Cyan

# 1. 仅终止本仓库目录树下的沙箱残留进程，绝不误杀 C:\Program Files\Tools3000\ 生产实例
$SandboxScript = Join-Path $PSScriptRoot "rust-sandbox-env.ps1"
if (Test-Path -LiteralPath $SandboxScript -PathType Leaf) {
    . $SandboxScript -Namespace "Tools3000RustDev" -StopSandboxProcesses -PrintEnv:$false
}

# 2. 增量编译纯 Rust 7 大终局可执行文件（同构宿主不传 --target，共享根 target/，保持 uiAccess=false）
$Packages = @(
    "t3k-app",
    "tools3000_gpui_host",
    "t3k-overlay-host",
    "t3k-media-worker",
    "t3k-service",
    "tools3000_picasa_viewer",
    "tools3000_cli"
)
$Binaries = @(
    "Tools3000.exe",
    "Tools3000_GpuiHost.exe",
    "Tools3000_Overlay.exe",
    "Tools3000_Worker.exe",
    "Tools3000_Service.exe",
    "Tools3000_Picasa_Viewer.exe",
    "tools3000-cli.exe"
)

$cargoArgs = [System.Collections.Generic.List[string]]@("build")
if (-not $DebugProfile) {
    $cargoArgs.Add("--release")
}
foreach ($pkg in $Packages) {
    $cargoArgs.Add("-p")
    $cargoArgs.Add($pkg)
}

& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) {
    Write-Host "[ERROR] 纯 Rust 增量编译失败！" -ForegroundColor Red
    exit 1
}

# 3. 同步 7 大终局二进制与运行期资产到 deploy_dist/，主动清零历史 C++/Slint/WindowKit/MediaWorker 残留
$profileDir = if ($DebugProfile) { "debug" } else { "release" }
$outDir = Join-Path $ProjectRoot "target\$profileDir"
$distDir = Join-Path $ProjectRoot "deploy_dist"
if (-not (Test-Path -LiteralPath $distDir)) {
    New-Item -ItemType Directory -Path $distDir -Force | Out-Null
}

foreach ($retired in @("Tools3000Core.dll", "Tools3000_ClipboardUi.dll", "Tools3000_WindowKit.exe", "Tools3000_MediaWorker.exe", "WebView2Loader.dll")) {
    $p = Join-Path $distDir $retired
    if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue }
}
Get-ChildItem -LiteralPath $distDir -File -ErrorAction SilentlyContinue | Where-Object {
    $_.Name -like "*gtest*.dll" -or $_.Name -like "*gmock*.dll" -or $_.Name -like "Plugin_*.dll" -or $_.Name -like "Tools3000Tests*" -or $_.Extension -ieq ".pdb"
} | Remove-Item -Force -ErrorAction SilentlyContinue
$legacyPlugins = Join-Path $distDir "plugins"
if (Test-Path -LiteralPath $legacyPlugins) {
    Remove-Item -LiteralPath $legacyPlugins -Recurse -Force -ErrorAction SilentlyContinue
}

$deployedBins = [System.Collections.Generic.List[string]]::new()
foreach ($bin in $Binaries) {
    $src = Join-Path $outDir $bin
    if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
        Write-Host "[ERROR] 缺少纯 Rust 编译产物: $src" -ForegroundColor Red
        exit 1
    }
    $dst = Join-Path $distDir $bin
    Copy-Item -LiteralPath $src -Destination $dst -Force
    $deployedBins.Add($dst)
}

foreach ($sub in @("resources")) {
    $srcSub = Join-Path $ProjectRoot $sub
    if (Test-Path -LiteralPath $srcSub) {
        $dstSub = Join-Path $distDir $sub
        New-Item -ItemType Directory -Path $dstSub -Force | Out-Null
        Copy-Item -Path (Join-Path $srcSub "*") -Destination $dstSub -Recurse -Force
    }
}
$redundantGenDir = Join-Path $distDir "resources\generated"
if (Test-Path -LiteralPath $redundantGenDir) {
    Remove-Item -LiteralPath $redundantGenDir -Recurse -Force
}
foreach ($lic in @("LICENSE", "LICENSE-EXCEPTION.md", "VERSION")) {
    $srcLic = Join-Path $ProjectRoot $lic
    if (Test-Path -LiteralPath $srcLic) {
        Copy-Item -LiteralPath $srcLic -Destination (Join-Path $distDir $lic) -Force
    }
}

$signScript = Join-Path $PSScriptRoot "sign-artifacts.ps1"
if (Test-Path -LiteralPath $signScript) {
    & $signScript -Paths $deployedBins.ToArray()
}

$sw.Stop()
Write-Host "[OK] [纯 Rust 增量编译就绪] 耗时: $($sw.ElapsedMilliseconds) ms (uiAccess=false)" -ForegroundColor Green

if (-not $NoRun) {
    Write-Host "[INFO] 正在隔离沙箱 (Tools3000RustDev) 启动 Tools3000 桌面客户端..." -ForegroundColor Yellow
    Start-Process -FilePath (Join-Path $distDir "Tools3000.exe") -ArgumentList "--namespace Tools3000RustDev --no-elevate" -WorkingDirectory $distDir
}
