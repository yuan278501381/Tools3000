#!/usr/bin/env pwsh
<#
.SYNOPSIS
Tools3000 纯 Rust 2024 双架构编译与打包脚本 (Pure Rust Build & Package Script)

.DESCRIPTION
彻底移除 CMake / vcpkg / MSBuild / C++ 测试依赖，统一走 Cargo Workspace 进行
x64 与 ARM64 (aarch64-pc-windows-msvc) 双架构编译、PE 架构核验、CAT-TIA 纯 Rust 测试门禁与绿色包归档。
本地构建与打包严格保持 uiAccess="false"。
#>
param(
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",

    [ValidateSet("Debug", "Release", "RelWithDebInfo")]
    [string]$Config = "Release",

    [switch]$Package,
    [switch]$All,
    [switch]$Clean,
    [switch]$SkipTests,
    [switch]$ProdNamespace
)

$ErrorActionPreference = "Stop"
$script:ProdNamespaceExplicitlyBound = $PSBoundParameters.ContainsKey("ProdNamespace")
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $ProjectRoot

function Write-Step {
    param([string]$Message)
    Write-Host "`n[STEP] $Message" -ForegroundColor Green
}

function Write-Error-Exit {
    param([string]$Message)
    Write-Host "[ERROR] $Message" -ForegroundColor Red
    exit 1
}

function Assert-SeasonalDebugControlsLocked {
    foreach ($rel in @(
        "crates\t3k-graphics\src\seasonal.rs",
        "src\ui_gpui\gpui_host\src\views\search\seasonal_decorations.rs"
    )) {
        $abs = Join-Path $ProjectRoot $rel
        if (-not (Test-Path -LiteralPath $abs -PathType Leaf)) {
            Write-Error-Exit "缺少节日开关守卫文件: $rel"
        }
        $raw = [System.IO.File]::ReadAllText($abs, [System.Text.Encoding]::UTF8)
        if ($raw -notmatch 'pub\s+const\s+EXPOSE_SEASONAL_DEBUG_CONTROLS\s*:\s*bool\s*=\s*false\s*;') {
            Write-Error-Exit "安全门禁拦截: $rel 中 EXPOSE_SEASONAL_DEBUG_CONTROLS 必须锁死为 false！"
        }
    }
}

$VersionFile = Join-Path $ProjectRoot "VERSION"
if (-not (Test-Path -LiteralPath $VersionFile)) {
    Write-Error-Exit "缺少唯一版本源: $VersionFile"
}
$Version = (Get-Content -LiteralPath $VersionFile -Raw).Trim()
if ($Version -notmatch '^\d+\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?$') {
    Write-Error-Exit "VERSION 必须是合规 SemVer（例如 1.7.25 或 1.7.25-beta.1），当前值: $Version"
}

if (-not (Get-Command "cargo" -ErrorAction SilentlyContinue)) {
    Write-Error-Exit "找不到 cargo 命令，请先安装 Rust 1.95+ 工具链。"
}

Assert-SeasonalDebugControlsLocked
& pwsh -NoProfile -File (Join-Path $ProjectRoot "scripts\verify-version.ps1")
if ($LASTEXITCODE -ne 0) {
    Write-Error-Exit "版本单一事实源校验 (verify-version.ps1) 失败"
}

Write-Host "================================================================" -ForegroundColor Cyan
Write-Host "  Tools3000 v$Version - Pure Rust 2024 Build Script" -ForegroundColor Cyan
Write-Host "================================================================" -ForegroundColor Cyan

function Remove-PackageDirectorySafely {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$ExpectedParent,
        [Parameter(Mandatory = $true)][string]$ExpectedLeaf
    )

    if (-not (Test-Path -LiteralPath $Path)) { return }
    $ResolvedPath = [System.IO.Path]::GetFullPath($Path)
    $ResolvedParent = [System.IO.Path]::GetFullPath($ExpectedParent).TrimEnd('\')
    $ActualParent = [System.IO.Path]::GetDirectoryName($ResolvedPath).TrimEnd('\')
    if (-not $ActualParent.Equals($ResolvedParent, [System.StringComparison]::OrdinalIgnoreCase) -or
        -not (Split-Path -Leaf $ResolvedPath).Equals($ExpectedLeaf, [System.StringComparison]::Ordinal)) {
        Write-Error-Exit "拒绝清理未经验证的打包目录: $ResolvedPath"
    }
    $PackageItem = Get-Item -LiteralPath $ResolvedPath -Force
    if (($PackageItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        Write-Error-Exit "拒绝递归清理重解析点打包目录: $ResolvedPath"
    }
    Remove-Item -LiteralPath $ResolvedPath -Recurse -Force
}

$BuildTargets = @(
    @{ Package = "t3k-app";                 Bin = "Tools3000.exe";               AllowNoDefaultArm64 = $true;  SupportsProdNs = $true  },
    @{ Package = "tools3000_gpui_host";     Bin = "Tools3000_GpuiHost.exe";      AllowNoDefaultArm64 = $false; SupportsProdNs = $false },
    @{ Package = "t3k-overlay-host";        Bin = "Tools3000_Overlay.exe";       AllowNoDefaultArm64 = $false; SupportsProdNs = $true  },
    @{ Package = "t3k-media-worker";        Bin = "Tools3000_Worker.exe";        AllowNoDefaultArm64 = $false; SupportsProdNs = $true  },
    @{ Package = "t3k-service";             Bin = "Tools3000_Service.exe";       AllowNoDefaultArm64 = $false; SupportsProdNs = $true  },
    @{ Package = "tools3000_picasa_viewer"; Bin = "Tools3000_Picasa_Viewer.exe"; AllowNoDefaultArm64 = $false; SupportsProdNs = $false },
    @{ Package = "tools3000_cli";           Bin = "tools3000-cli.exe";           AllowNoDefaultArm64 = $false; SupportsProdNs = $false }
)

function Invoke-BuildArch {
    param(
        [string]$TargetArch,
        [string]$BuildConfig
    )

    $HostArch = if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq [System.Runtime.InteropServices.Architecture]::Arm64) { "arm64" } else { "x64" }
    $IsCrossCompile = ($TargetArch -ne $HostArch)
    $TargetTriple = if ($TargetArch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
    $IsRelease = ($BuildConfig -ne "Debug")
    $EffectiveProdNamespace = [bool]$ProdNamespace
    if (-not $script:ProdNamespaceExplicitlyBound -and $Package -and $IsRelease) {
        $EffectiveProdNamespace = $true
    }
    $ProfileDir = if ($IsRelease) { "release" } else { "debug" }
    $TargetOutDir = if ($IsCrossCompile) {
        Join-Path $ProjectRoot "target\$TargetTriple\$ProfileDir"
    } else {
        Join-Path $ProjectRoot "target\$ProfileDir"
    }

    if ($Clean) {
        Write-Step "清理 Cargo 产物缓存 ($TargetArch / $BuildConfig)..."
        if ($IsCrossCompile) {
            $cleanTargetDir = Join-Path $ProjectRoot "target\$TargetTriple"
            if (Test-Path -LiteralPath $cleanTargetDir) {
                Remove-Item -LiteralPath $cleanTargetDir -Recurse -Force
            }
        } else {
            & cargo clean --profile $ProfileDir
        }
    }

    Write-Step "Cargo Build [$TargetArch / $BuildConfig] (uiAccess=false)"
    foreach ($t in $BuildTargets) {
        $cargoArgs = [System.Collections.Generic.List[string]]@("build", "-p", $t.Package)
        if ($IsCrossCompile) {
            $cargoArgs.Add("--target")
            $cargoArgs.Add($TargetTriple)
        }
        if ($IsRelease) {
            $cargoArgs.Add("--release")
        }
        if ($TargetArch -eq "arm64" -and $t.AllowNoDefaultArm64) {
            $cargoArgs.Add("--no-default-features")
        }
        if ($EffectiveProdNamespace -and $t.SupportsProdNs) {
            $cargoArgs.Add("--features")
            $cargoArgs.Add("prod-namespace")
        }
        Write-Host "  [CARGO] $($t.Bin) (package=$($t.Package), prodNamespace=$($EffectiveProdNamespace -and $t.SupportsProdNs))..." -ForegroundColor Cyan
        & cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) {
            Write-Error-Exit "Cargo 编译失败: $($t.Package)"
        }
    }

    $ExpectedMachine = if ($TargetArch -eq "arm64") { 0xAA64 } else { 0x8664 }
    foreach ($t in $BuildTargets) {
        $BuiltExe = Join-Path $TargetOutDir $t.Bin
        if (-not (Test-Path -LiteralPath $BuiltExe -PathType Leaf)) {
            Write-Error-Exit "构建完成但缺少预期产物: $BuiltExe"
        }
        $Bytes = [System.IO.File]::ReadAllBytes($BuiltExe)
        if ($Bytes.Length -lt 64) {
            Write-Error-Exit "无效的 PE 文件: $BuiltExe"
        }
        $PeOffset = [BitConverter]::ToInt32($Bytes, 0x3c)
        if ($PeOffset -lt 0 -or $PeOffset + 6 -gt $Bytes.Length) {
            Write-Error-Exit "无效的 PE 头: $BuiltExe"
        }
        $Machine = [BitConverter]::ToUInt16($Bytes, $PeOffset + 4)
        if ($Machine -ne $ExpectedMachine) {
            Write-Error-Exit ("产物架构校验失败 ({0}): 请求 {1}，PE Machine=0x{2:X4}" -f $t.Bin, $TargetArch, $Machine)
        }
    }

    Write-Host "[OK] 全部 7 大纯 Rust 可执行文件构建与 PE 架构核验通过: $TargetArch / $BuildConfig" -ForegroundColor Green

    if ($Package) {
        Write-Step "打包发布质量门禁校验 [$TargetArch]"
        if ($IsCrossCompile) {
            Write-Error-Exit "当前 $HostArch 主机无法直接运行 $TargetArch 原生测试门禁；请在目标架构主机复验测试后打包。"
        }
        if (-not $SkipTests) {
            $TestRunner = Join-Path $ProjectRoot "scripts\test.ps1"
            if (Test-Path -LiteralPath $TestRunner -PathType Leaf) {
                Write-Step "运行 CAT-TIA 纯 Rust 测试与门禁矩阵: $TestRunner"
                & pwsh -NoProfile -ExecutionPolicy Bypass -File $TestRunner -Mode release -Scope rust,gates -Arch $TargetArch -Config $BuildConfig
                if ($LASTEXITCODE -ne 0) {
                    Write-Error-Exit "纯 Rust 测试或静态门禁未通过，终止打包！退出码: $LASTEXITCODE"
                }
            } else {
                Write-Step "运行工作区单元测试 (cargo test --workspace)"
                & cargo test --workspace
                if ($LASTEXITCODE -ne 0) {
                    Write-Error-Exit "Rust 工作区单元测试未通过，终止打包！退出码: $LASTEXITCODE"
                }
            }
            Write-Host "[OK] 纯 Rust 测试与质量门禁通过" -ForegroundColor Green
        }

        Write-Step "打包绿色便携发布包 [$TargetArch]"
        $PackageName = "Tools3000-v${Version}-${TargetArch}"
        $PackageDir = Join-Path $ProjectRoot "dist" $PackageName
        $ZipPath = Join-Path $ProjectRoot "dist" "${PackageName}.zip"

        Remove-PackageDirectorySafely -Path $PackageDir `
            -ExpectedParent (Join-Path $ProjectRoot "dist") -ExpectedLeaf $PackageName
        New-Item -ItemType Directory -Path $PackageDir -Force | Out-Null

        foreach ($t in $BuildTargets) {
            $src = Join-Path $TargetOutDir $t.Bin
            Copy-Item -LiteralPath $src -Destination (Join-Path $PackageDir $t.Bin) -Force
        }

        foreach ($SubDir in @("resources")) {
            $srcDir = Join-Path $ProjectRoot $SubDir
            if (Test-Path -LiteralPath $srcDir) {
                $dstDir = Join-Path $PackageDir $SubDir
                New-Item -ItemType Directory -Path $dstDir -Force | Out-Null
                Copy-Item -Path (Join-Path $srcDir "*") -Destination $dstDir -Recurse -Force
            }
        }
        $RedundantGeneratedDir = Join-Path $PackageDir "resources\generated"
        if (Test-Path -LiteralPath $RedundantGeneratedDir) {
            Remove-Item -LiteralPath $RedundantGeneratedDir -Recurse -Force
        }
        foreach ($LicFile in @("LICENSE", "LICENSE-EXCEPTION.md", "VERSION")) {
            $p = Join-Path $ProjectRoot $LicFile
            if (Test-Path -LiteralPath $p) {
                Copy-Item -LiteralPath $p -Destination (Join-Path $PackageDir $LicFile) -Force
            }
        }

        $FastZipScript = Join-Path $ProjectRoot "scripts\New-FastZipArchive.ps1"
        if (Test-Path -LiteralPath $FastZipScript -PathType Leaf) {
            & pwsh -NoProfile -ExecutionPolicy Bypass -File $FastZipScript `
                -DestinationPath $ZipPath `
                -SourceDirectory $PackageDir `
                -CompressionLevel "Optimal" `
                -ExtraMarkerEntryName "portable.flag" `
                -ExtraMarkerContent "Tools3000 Portable Edition"
            if ($LASTEXITCODE -ne 0) {
                Write-Error-Exit "便携发布包压缩失败"
            }
        } else {
            if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
            Compress-Archive -Path "$PackageDir\*" -DestinationPath $ZipPath
        }
        Write-Host "[OK] 纯 Rust 发布包生成: $ZipPath" -ForegroundColor Green
    }
}

$ChangelogGenScript = Join-Path $ProjectRoot "scripts\generate-changelog-bundle.mjs"
if ((Test-Path -LiteralPath $ChangelogGenScript -PathType Leaf) -and (Get-Command "node" -ErrorAction SilentlyContinue)) {
    Write-Step "同步离线更新日志分块 (resources/generated/changelogData.json)"
    & node $ChangelogGenScript
    if ($LASTEXITCODE -ne 0) {
        Write-Error-Exit "生成离线更新日志分块失败"
    }
}
if ($Package) {
    $StaticGatesScript = Join-Path $ProjectRoot "scripts\gates\run-static-gates.mjs"
    if (Test-Path -LiteralPath $StaticGatesScript -PathType Leaf) {
        Write-Step "执行仓库级静态质量门禁..."
        & node $StaticGatesScript
        if ($LASTEXITCODE -ne 0) {
            Write-Error-Exit "仓库级静态质量门禁未通过"
        }
    }
}

if ($All) {
    Invoke-BuildArch "x64" $Config
    Invoke-BuildArch "arm64" $Config
} else {
    Invoke-BuildArch $Arch $Config
}

Write-Host "[OK] 全部纯 Rust 构建任务已完成！" -ForegroundColor Green
