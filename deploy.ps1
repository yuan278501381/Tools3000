<#
.SYNOPSIS
Tools3000 纯 Rust 2024 自动化构建与部署脚本 (Pure Rust Idempotent Deployment Script)

.DESCRIPTION
一键完成环境检测、14 重纯 Rust 静态规范门禁、全量 7 大原生 Rust 二进制编译（x64 / arm64）、
防回退产物聚合至 deploy_dist/ 及实机启动探针验签。0 C++ / 0 CMake / 0 vcpkg / 0 Slint。

.EXAMPLE
.\deploy.ps1 -Configuration Release
.\deploy.ps1 -Configuration Debug -SkipTests
#>

param (
    [ValidateSet("Debug", "Release", "RelWithDebInfo", "MinSizeRel")]
    [string]$Configuration = "Release",
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [switch]$Quick = $false,
    [switch]$CleanBuild = $false,
    [switch]$SkipPreStaticGates = $false,
    [switch]$SkipTests = $false,
    [switch]$NoTestCache = $false,
    [switch]$SkipInstaller = $false,
    [switch]$ProdNamespace = $false
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
Set-Location $ScriptDir

$TraceID = [guid]::NewGuid().ToString("N").Substring(0, 8)
$TotalSw = [System.Diagnostics.Stopwatch]::StartNew()

function Write-Log {
    param([string]$Message, [string]$Level = "INFO")
    $ts = (Get-Date).ToString("yyyy-MM-dd HH:mm:ss")
    Write-Output "[$ts] [$TraceID] [$Level] $Message"
}

$TargetTriple = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
$IsRelease = $Configuration -ne "Debug"
$ProfileDir = if ($IsRelease) { "release" } else { "debug" }
$DistDir = Join-Path $ScriptDir "deploy_dist"

Write-Log "启动 Tools3000 纯 Rust 2024 构建部署管线: Arch=$Arch ($TargetTriple), Config=$Configuration, ProdNamespace=$ProdNamespace"

# 1. 基础工具链与版本 SSOT 校验
$rustcVer = (& rustc --version)
$cargoVer = (& cargo --version)
Write-Log "工具链就绪: $rustcVer | $cargoVer"

& pwsh -NoProfile -File (Join-Path $ScriptDir "scripts\verify-version.ps1")
if ($LASTEXITCODE -ne 0) { throw "版本单一事实源校验失败" }

# 2. 14 重并发静态规范门禁
if (-not $SkipPreStaticGates) {
    Write-Log "执行 14 重纯 Rust 并发静态规范门禁..."
    & node (Join-Path $ScriptDir "scripts\gates\run-static-gates.mjs")
    if ($LASTEXITCODE -ne 0) { throw "静态规范门禁未通过" }
}

# 3. 防回退隔离构建全量 7 大原生 Rust 可执行文件
$env:RUSTC_WRAPPER = ""
if ($CleanBuild) {
    Write-Log "CleanBuild 已启用，清理既有 deploy_dist 产物目录..."
    if (Test-Path -LiteralPath $DistDir) { Remove-Item -LiteralPath $DistDir -Recurse -Force }
}

$BuildTargets = @(
    @{ Package = "t3k-app";                Bin = "Tools3000.exe";               AllowNoDefaultArm64 = $true;  SupportsProdNs = $true  },
    @{ Package = "tools3000_gpui_host";    Bin = "Tools3000_GpuiHost.exe";      AllowNoDefaultArm64 = $false; SupportsProdNs = $false },
    @{ Package = "tools3000_window_kit";   Bin = "Tools3000_WindowKit.exe";     AllowNoDefaultArm64 = $false; SupportsProdNs = $false },
    @{ Package = "tools3000_picasa_viewer";Bin = "Tools3000_Picasa_Viewer.exe"; AllowNoDefaultArm64 = $false; SupportsProdNs = $false },
    @{ Package = "t3k-media-worker";       Bin = "Tools3000_MediaWorker.exe";   AllowNoDefaultArm64 = $false; SupportsProdNs = $true  },
    @{ Package = "t3k-service";            Bin = "Tools3000_Service.exe";       AllowNoDefaultArm64 = $false; SupportsProdNs = $true  },
    @{ Package = "tools3000_cli";          Bin = "tools3000-cli.exe";           AllowNoDefaultArm64 = $false; SupportsProdNs = $false }
)

if (-not (Test-Path -LiteralPath $DistDir)) {
    New-Item -ItemType Directory -Path $DistDir -Force | Out-Null
}

# 清理历史遗留的已退役旧动态库，严防新旧混装
foreach ($LegacyFile in @("Tools3000_ClipboardUi.dll", "Tools3000Core.dll")) {
    $LegacyPath = Join-Path $DistDir $LegacyFile
    if (Test-Path -LiteralPath $LegacyPath) {
        Remove-Item -LiteralPath $LegacyPath -Force
        Write-Log "已清理已退役历史产物: $LegacyFile" "WARN"
    }
}

foreach ($t in $BuildTargets) {
    $cargoArgs = @("build", "-p", $t.Package, "--target", $TargetTriple)
    if ($IsRelease) { $cargoArgs += "--release" }
    if ($Arch -eq "arm64" -and $t.AllowNoDefaultArm64) {
        $cargoArgs += "--no-default-features"
    }
    if ($ProdNamespace -and $t.SupportsProdNs) {
        $cargoArgs += @("--features", "prod-namespace")
    }

    Write-Log "编译原生可执行产物: $($t.Bin) (package=$($t.Package))..."
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw "构建失败: $($t.Package)" }

    $srcExe = Join-Path $ScriptDir "target\$TargetTriple\$ProfileDir\$($t.Bin)"
    if (-not (Test-Path -LiteralPath $srcExe)) {
        throw "未找到预期构建产物: $srcExe"
    }
    Copy-Item -LiteralPath $srcExe -Destination (Join-Path $DistDir $t.Bin) -Force
}

# 4. 同步静态资产与许可证清单至 deploy_dist/
foreach ($SubDir in @("resources", "i18n\locales")) {
    $srcDir = Join-Path $ScriptDir $SubDir
    if (Test-Path -LiteralPath $srcDir) {
        $dstDir = Join-Path $DistDir $SubDir
        New-Item -ItemType Directory -Path $dstDir -Force | Out-Null
        Copy-Item -Path (Join-Path $srcDir "*") -Destination $dstDir -Recurse -Force
    }
}
foreach ($LicFile in @("LICENSE", "LICENSE-EXCEPTION.md", "VERSION")) {
    $p = Join-Path $ScriptDir $LicFile
    if (Test-Path -LiteralPath $p) {
        Copy-Item -LiteralPath $p -Destination (Join-Path $DistDir $LicFile) -Force
    }
}

# 5. 全量单测与实机探针冒烟验收（本机 x64 架构可执行）
$HostArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLowerInvariant()
if (-not $SkipTests -and $Arch -eq $HostArch) {
    Write-Log "执行全仓 Rust 工作区单元测试..."
    & cargo test --workspace --quiet
    if ($LASTEXITCODE -ne 0) { throw "全仓 Rust 工作区测试失败" }

    Write-Log "执行实机 Tools3000.exe --probe-startup PE 0 重型 DLL 预载验签..."
    $DistMainExe = Join-Path $DistDir "Tools3000.exe"
    & $DistMainExe --probe-startup --namespace Tools3000RustDeployProbe | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Tools3000.exe 启动探针验收失败" }
}

$TotalSw.Stop()
Write-Log ("[OK] Tools3000 纯 Rust 2024 构建与部署全部完成 ({0:N1}s): {1}" -f $TotalSw.Elapsed.TotalSeconds, $DistDir)
