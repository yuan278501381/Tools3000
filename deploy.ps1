<#
.SYNOPSIS
Tools3000 纯 Rust 2024 自动化构建与部署脚本 (Pure Rust Idempotent Deployment Script)

.DESCRIPTION
一键完成环境检测、EXPOSE_SEASONAL_DEBUG_CONTROLS 门禁检查、15/16 重纯 Rust 静态规范门禁、
全量 7 大终局原生 Rust 二进制编译（x64 / arm64）、防回退产物聚合至 deploy_dist/、
PDB 符号归档、命名空间隔离实机启动探针验签与可选本地安装包构建。
0 C++ / 0 CMake / 0 vcpkg / 0 Slint / 0 WindowKit，默认保持 uiAccess="false"。

.EXAMPLE
.\deploy.ps1 -Configuration Release
.\deploy.ps1 -Configuration Debug -SkipTests
.\deploy.ps1 -Quick -SkipInstaller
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
    [switch]$SkipSymbolsArchive = $false,
    [switch]$RequireSigning = $false,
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

function Assert-SeasonalDebugControlsLocked {
    $guardFiles = @(
        "crates\t3k-graphics\src\seasonal.rs",
        "src\ui_gpui\gpui_host\src\views\search\seasonal_decorations.rs"
    )
    foreach ($rel in $guardFiles) {
        $abs = Join-Path $ScriptDir $rel
        if (-not (Test-Path -LiteralPath $abs -PathType Leaf)) {
            throw "缺少节日调试开关守卫文件: $rel"
        }
        $raw = [System.IO.File]::ReadAllText($abs, [System.Text.Encoding]::UTF8)
        if ($raw -notmatch 'pub\s+const\s+EXPOSE_SEASONAL_DEBUG_CONTROLS\s*:\s*bool\s*=\s*false\s*;') {
            throw "安全门禁拦截: $rel 中 EXPOSE_SEASONAL_DEBUG_CONTROLS 必须锁死为 false！"
        }
    }
}

$TargetTriple = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
$HostArch = if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq [System.Runtime.InteropServices.Architecture]::Arm64) { "arm64" } else { "x64" }
$IsCrossCompile = ($Arch -ne $HostArch)
$IsRelease = $Configuration -ne "Debug"
$EffectiveProdNamespace = [bool]$ProdNamespace
$AutoEnabledProdNs = $false
if (-not $PSBoundParameters.ContainsKey("ProdNamespace") -and -not $SkipInstaller -and $IsRelease) {
    # 产出 Release 安装包 / 便携包成品时默认防呆启用生产命名空间，杜绝误打 Tools3000RustDev 测试包；
    # 如确需开发命名空间打包，可显式传入 -ProdNamespace:$false 覆盖。
    $EffectiveProdNamespace = $true
    $AutoEnabledProdNs = $true
}
$ProfileDir = if ($IsRelease) { "release" } else { "debug" }
$TargetOutDir = if ($IsCrossCompile) {
    Join-Path $ScriptDir "target\$TargetTriple\$ProfileDir"
} else {
    Join-Path $ScriptDir "target\$ProfileDir"
}
$DistDir = Join-Path $ScriptDir "deploy_dist"

Write-Log "启动 Tools3000 纯 Rust 2024 构建部署管线: Arch=$Arch ($TargetTriple, Cross=$IsCrossCompile), Config=$Configuration, ProdNamespace=$EffectiveProdNamespace (AutoForInstaller=$AutoEnabledProdNs)"

# 1. 基础工具链、节日开关锁死与版本 SSOT 校验
$rustcVer = (& rustc --version)
$cargoVer = (& cargo --version)
Write-Log "工具链就绪: $rustcVer | $cargoVer"

Assert-SeasonalDebugControlsLocked
Write-Log "[OK] EXPOSE_SEASONAL_DEBUG_CONTROLS == false 校验通过"

$VersionFile = Join-Path $ScriptDir "VERSION"
$ProjectVersion = (Get-Content -LiteralPath $VersionFile -Raw).Trim()

& pwsh -NoProfile -File (Join-Path $ScriptDir "scripts\verify-version.ps1") -BinaryDir "build\nonexistent_skip_bin"
if ($LASTEXITCODE -ne 0) { throw "版本单一事实源校验失败" }

# 1.5 同步离线更新日志分块（供 settings_model 编译期嵌入）
$ChangelogGenScript = Join-Path $ScriptDir "scripts\generate-changelog-bundle.mjs"
if ((Test-Path -LiteralPath $ChangelogGenScript -PathType Leaf) -and (Get-Command "node" -ErrorAction SilentlyContinue)) {
    & node $ChangelogGenScript | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "同步离线更新日志分块失败" }
}

# 2. 仓库级并发静态规范门禁
if (-not $SkipPreStaticGates) {
    Write-Log "执行纯 Rust 并发静态规范门禁..."
    & node (Join-Path $ScriptDir "scripts\gates\run-static-gates.mjs")
    if ($LASTEXITCODE -ne 0) { throw "静态规范门禁未通过" }
}

# 3. 清理历史遗留与防回退隔离构建终局 7 大纯 Rust 可执行文件
$env:RUSTC_WRAPPER = ""
if ($CleanBuild -and (Test-Path -LiteralPath $DistDir)) {
    Write-Log "CleanBuild 已启用，清理既有 deploy_dist 产物目录..."
    Remove-Item -LiteralPath $DistDir -Recurse -Force
}

if (-not (Test-Path -LiteralPath $DistDir)) {
    New-Item -ItemType Directory -Path $DistDir -Force | Out-Null
}

# 强制清零历史 C++ / vcpkg / Slint / WindowKit / MediaWorker 遗留 DLL 与 EXE
$LegacyExactFiles = @(
    "Tools3000Core.dll",
    "Tools3000_ClipboardUi.dll",
    "Tools3000_WindowKit.exe",
    "Tools3000_MediaWorker.exe",
    "Tools3000_UiHost.exe",
    "Tools3000_NativeUi.dll",
    "Tools3000_Todo.exe",
    "Tools3000_QuickLook.exe",
    "WebView2Loader.dll",
    "abseil_dll.dll",
    "avcodec-62.dll",
    "avformat-62.dll",
    "avutil-60.dll",
    "swresample-6.dll",
    "swscale-9.dll",
    "concrt140.dll",
    "fmt.dll",
    "jpeg62.dll",
    "liblzma.dll",
    "libpng16.dll",
    "libprotobuf.dll",
    "libprotobuf-lite.dll",
    "libprotoc.dll",
    "libsharpyuv.dll",
    "libvpl.dll",
    "libwebp.dll",
    "libwebpdecoder.dll",
    "libwebpdemux.dll",
    "libwebpmux.dll",
    "libx264-164.dll",
    "lua.dll",
    "msvcp140.dll",
    "msvcp140_1.dll",
    "msvcp140_2.dll",
    "msvcp140_atomic_wait.dll",
    "msvcp140_codecvt_ids.dll",
    "opencv_calib3d4.dll",
    "opencv_core4.dll",
    "opencv_features2d4.dll",
    "opencv_flann4.dll",
    "opencv_highgui4.dll",
    "opencv_imgcodecs4.dll",
    "opencv_imgproc4.dll",
    "opencv_ml4.dll",
    "opencv_photo4.dll",
    "opencv_stitching4.dll",
    "opencv_video4.dll",
    "opencv_videoio4.dll",
    "openh264-7.dll",
    "opus.dll",
    "spdlog.dll",
    "tiff.dll",
    "turbojpeg.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "vcruntime140_threads.dll",
    "vccorlib140.dll",
    "z.dll"
)

$CleanedLegacyCount = 0
foreach ($LegacyFile in $LegacyExactFiles) {
    $LegacyPath = Join-Path $DistDir $LegacyFile
    if (Test-Path -LiteralPath $LegacyPath) {
        Remove-Item -LiteralPath $LegacyPath -Force
        $CleanedLegacyCount++
    }
}
Get-ChildItem -LiteralPath $DistDir -File -ErrorAction SilentlyContinue | Where-Object {
    $_.Name -like "*gtest*.dll" -or $_.Name -like "*gmock*.dll" -or
    $_.Name -like "Plugin_*.dll" -or $_.Name -like "Tools3000Tests*" -or
    $_.Extension -ieq ".pdb"
} | ForEach-Object {
    Remove-Item -LiteralPath $_.FullName -Force
    $CleanedLegacyCount++
}
$LegacyPluginsDir = Join-Path $DistDir "plugins"
if (Test-Path -LiteralPath $LegacyPluginsDir) {
    Remove-Item -LiteralPath $LegacyPluginsDir -Recurse -Force
    $CleanedLegacyCount++
    Write-Log "已清理已退役旧版插件目录: deploy_dist\plugins" "WARN"
}
if ($CleanedLegacyCount -gt 0) {
    Write-Log "已清理 $CleanedLegacyCount 个已退役历史 C++/vcpkg/Slint 残留产物" "WARN"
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

$DeployedBins = [System.Collections.Generic.List[string]]::new()
foreach ($t in $BuildTargets) {
    $cargoArgs = [System.Collections.Generic.List[string]]@("build", "-p", $t.Package)
    if ($IsCrossCompile) {
        $cargoArgs.Add("--target")
        $cargoArgs.Add($TargetTriple)
    }
    if ($IsRelease) { $cargoArgs.Add("--release") }
    if ($Arch -eq "arm64" -and $t.AllowNoDefaultArm64) {
        $cargoArgs.Add("--no-default-features")
    }
    $UseProdNs = $EffectiveProdNamespace -and $t.SupportsProdNs
    if ($UseProdNs) {
        $cargoArgs.Add("--features")
        $cargoArgs.Add("prod-namespace")
    }

    Write-Log "编译原生可执行产物: $($t.Bin) (package=$($t.Package), prodNamespace=$UseProdNs)..."
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw "构建失败: $($t.Package)" }

    $srcExe = Join-Path $TargetOutDir $t.Bin
    if (-not (Test-Path -LiteralPath $srcExe -PathType Leaf)) {
        throw "未找到预期构建产物: $srcExe"
    }
    $dstExe = Join-Path $DistDir $t.Bin
    Copy-Item -LiteralPath $srcExe -Destination $dstExe -Force
    $DeployedBins.Add($dstExe)
}

# 4. 同步静态资产与许可证清单至 deploy_dist/（16 语种词典与更新日志均已编译期 flate2 压缩内嵌进 GpuiHost，不再冗余铺设 15MB+ 明文 JSON）
foreach ($SubDir in @("resources")) {
    $srcDir = Join-Path $ScriptDir $SubDir
    if (Test-Path -LiteralPath $srcDir) {
        $dstDir = Join-Path $DistDir $SubDir
        New-Item -ItemType Directory -Path $dstDir -Force | Out-Null
        Copy-Item -Path (Join-Path $srcDir "*") -Destination $dstDir -Recurse -Force
    }
}
$RedundantGeneratedDir = Join-Path $DistDir "resources\generated"
if (Test-Path -LiteralPath $RedundantGeneratedDir) {
    Remove-Item -LiteralPath $RedundantGeneratedDir -Recurse -Force
}
foreach ($LicFile in @("LICENSE", "LICENSE-EXCEPTION.md", "VERSION")) {
    $p = Join-Path $ScriptDir $LicFile
    if (Test-Path -LiteralPath $p) {
        Copy-Item -LiteralPath $p -Destination (Join-Path $DistDir $LicFile) -Force
    }
}

# 4.1 强制校验 deploy_dist 全部 7 大纯 Rust 可执行文件 ProductVersion 与 VERSION 1:1 对齐
& pwsh -NoProfile -File (Join-Path $ScriptDir "scripts\verify-version.ps1") -BinaryDir $DistDir -RequireBinary
if ($LASTEXITCODE -ne 0) { throw "deploy_dist 7 大纯 Rust 可执行文件 ProductVersion 校验失败" }

# 4.2 生产命名空间轻量化安全自检：确认默认命名空间严格为 Tools3000（绝不落入 Tools3000RustDev）
#     且显式 --namespace 覆写依然 100% 物理隔离并禁用 SCM 服务。
if ($EffectiveProdNamespace) {
    $ProdNsPkgs = @($BuildTargets | Where-Object { $_.SupportsProdNs } | ForEach-Object { $_.Package }) -join ", "
    Write-Log "生产命名空间启用清单 (prod-namespace): $ProdNsPkgs"
    if (-not $IsCrossCompile) {
        $DistMainExeForNsCheck = Join-Path $DistDir "Tools3000.exe"
        $TempProdProbeData = Join-Path ([System.IO.Path]::GetTempPath()) ("t3k_prod_ns_probe_" + $PID + "_" + $TraceID)
        $SavedNsEnv = @{
            TOOLS3000_RUNTIME_NS        = $env:TOOLS3000_RUNTIME_NS
            TOOLS3000_DATA_DIR          = $env:TOOLS3000_DATA_DIR
            TOOLS3000_DATA_ROOT         = $env:TOOLS3000_DATA_ROOT
            TOOLS3000_ALLOW_SCM_SERVICE = $env:TOOLS3000_ALLOW_SCM_SERVICE
        }
        try {
            Remove-Item Env:TOOLS3000_RUNTIME_NS -ErrorAction SilentlyContinue
            Remove-Item Env:TOOLS3000_DATA_DIR -ErrorAction SilentlyContinue
            Remove-Item Env:TOOLS3000_DATA_ROOT -ErrorAction SilentlyContinue
            Remove-Item Env:TOOLS3000_ALLOW_SCM_SERVICE -ErrorAction SilentlyContinue

            $prodProbeRaw = (& $DistMainExeForNsCheck --probe-startup --data-dir $TempProdProbeData --no-elevate | Out-String).Trim()
            if ($LASTEXITCODE -ne 0) { throw "生产命名空间默认自检返回非零退出码: $LASTEXITCODE" }
            $prodProbe = $prodProbeRaw | ConvertFrom-Json
            if (-not $prodProbe.ok -or $prodProbe.namespace -ne "Tools3000" -or -not $prodProbe.allowScmService) {
                throw "生产命名空间安全自检拦截: 期望 namespace=Tools3000 且 allowScmService=true，实际 namespace=$($prodProbe.namespace), allowScmService=$($prodProbe.allowScmService), ok=$($prodProbe.ok)"
            }

            $overrideNs = "Tools3000ProdOverrideProbe"
            $isoProbeRaw = (& $DistMainExeForNsCheck --probe-startup --namespace $overrideNs --data-dir $TempProdProbeData --no-elevate | Out-String).Trim()
            if ($LASTEXITCODE -ne 0) { throw "生产二进制 --namespace 覆写自检返回非零退出码: $LASTEXITCODE" }
            $isoProbe = $isoProbeRaw | ConvertFrom-Json
            if (-not $isoProbe.ok -or $isoProbe.namespace -ne $overrideNs -or $isoProbe.allowScmService) {
                throw "生产二进制 --namespace 覆写隔离自检失败: 期望 namespace=$overrideNs 且 allowScmService=false，实际 namespace=$($isoProbe.namespace), allowScmService=$($isoProbe.allowScmService)"
            }

            Write-Log "[OK] 生产命名空间双态自检通过: defaultNs=$($prodProbe.namespace) (allowScm=true), cliOverrideNs=$($isoProbe.namespace) (allowScm=false)"
        } finally {
            foreach ($kv in $SavedNsEnv.GetEnumerator()) {
                if ($null -eq $kv.Value) {
                    Remove-Item ("Env:" + $kv.Key) -ErrorAction SilentlyContinue
                } else {
                    Set-Item ("Env:" + $kv.Key) $kv.Value
                }
            }
            if (Test-Path -LiteralPath $TempProdProbeData) {
                Remove-Item -LiteralPath $TempProdProbeData -Recurse -Force -ErrorAction SilentlyContinue
            }
        }
    } else {
        Write-Log "[OK] 交叉编译模式已跳过本机执行探针，全部命名空间敏感包均已启用 prod-namespace ($ProdNsPkgs)"
    }
}

# 4.5 Release PDB 符号归档（默认保留调试可溯源能力；-SkipSymbolsArchive 可跳过压缩加速试跑）
if ($IsRelease -and -not $SkipSymbolsArchive) {
    $FastZipScript = Join-Path $ScriptDir "scripts\New-FastZipArchive.ps1"
    $PdbFiles = @(
        Get-ChildItem -LiteralPath $TargetOutDir -Filter "*.pdb" -File -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -notlike "*tests*" -and $_.Name -notlike "Tools3000Tests*" } |
            Select-Object -ExpandProperty FullName
    )
    if ($PdbFiles.Count -gt 0 -and (Test-Path -LiteralPath $FastZipScript -PathType Leaf)) {
        $SymOutDir = Join-Path $ScriptDir "deploy_symbols"
        New-Item -ItemType Directory -Path $SymOutDir -Force | Out-Null
        $SymZipPath = Join-Path $SymOutDir "Tools3000-v$ProjectVersion-$Arch-pdb.zip"
        & pwsh -NoProfile -ExecutionPolicy Bypass -File $FastZipScript `
            -DestinationPath $SymZipPath `
            -SourceFilesList ($PdbFiles -join ";") `
            -CompressionLevel "Optimal"
        if ($LASTEXITCODE -ne 0) { throw "PDB 符号归档失败" }
    }
}

# 4.6 可选代码签名（本地/沙箱保持 uiAccess="false"）
$SignScript = Join-Path $ScriptDir "scripts\sign-artifacts.ps1"
if ($RequireSigning -and (Test-Path -LiteralPath $SignScript -PathType Leaf)) {
    Write-Log "执行 Authenticode 二进制代码签名 (本地包保持 uiAccess=false)..."
    & $SignScript -Required -Paths $DeployedBins.ToArray()
    if ($LASTEXITCODE -ne 0) { throw "deploy_dist 二进制签名失败" }
}

# 5. 全量单测与同机命名空间隔离启动探针验收（本机同架构可执行）
if (-not $SkipTests -and -not $IsCrossCompile) {
    if (-not $Quick) {
        $TestRunner = Join-Path $ScriptDir "scripts\test.ps1"
        if (Test-Path -LiteralPath $TestRunner -PathType Leaf) {
            Write-Log "执行 CAT-TIA 纯 Rust 工作区与门禁测试..."
            $testArgs = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $TestRunner, "-Mode", "release", "-Scope", "rust,gates", "-Arch", $Arch, "-Config", $Configuration)
            if ($NoTestCache) { $testArgs += "-NoCache" }
            & pwsh @testArgs
            if ($LASTEXITCODE -ne 0) { throw "CAT-TIA 纯 Rust 测试未通过" }
        } else {
            Write-Log "执行全仓 Rust 工作区单元测试..."
            & cargo test --workspace --quiet
            if ($LASTEXITCODE -ne 0) { throw "全仓 Rust 工作区测试失败" }
        }
    }

    Write-Log "接入 scripts/rust-sandbox-env.ps1 命名空间隔离探针 (Tools3000RustDeployProbe)..."
    $SandboxScript = Join-Path $ScriptDir "scripts\rust-sandbox-env.ps1"
    $SavedEnv = @{
        TOOLS3000_RUNTIME_NS          = $env:TOOLS3000_RUNTIME_NS
        TOOLS3000_DATA_DIR            = $env:TOOLS3000_DATA_DIR
        TOOLS3000_ALLOW_SCM_SERVICE   = $env:TOOLS3000_ALLOW_SCM_SERVICE
        TOOLS3000_REPO_ISOLATION_ROOT = $env:TOOLS3000_REPO_ISOLATION_ROOT
    }
    try {
        if (Test-Path -LiteralPath $SandboxScript -PathType Leaf) {
            . $SandboxScript -Namespace "Tools3000RustDeployProbe" -PrintEnv:$false
        } else {
            $env:TOOLS3000_RUNTIME_NS = "Tools3000RustDeployProbe"
            $env:TOOLS3000_ALLOW_SCM_SERVICE = "0"
        }
        $DistMainExe = Join-Path $DistDir "Tools3000.exe"
        $probeJsonRaw = (& $DistMainExe --probe-startup --namespace Tools3000RustDeployProbe | Out-String).Trim()
        if ($LASTEXITCODE -ne 0) { throw "Tools3000.exe 启动探针返回非零退出码: $LASTEXITCODE" }
        $probeReport = $probeJsonRaw | ConvertFrom-Json
        if (-not $probeReport.ok -or -not $probeReport.heavyDllAudit.zeroHeavyDllPassed -or $probeReport.activeDomains -ne 0 -or $probeReport.namespace -ne "Tools3000RustDeployProbe" -or $probeReport.allowScmService) {
            throw "Tools3000.exe 启动探针断言失败: ok=$($probeReport.ok), ns=$($probeReport.namespace), allowScm=$($probeReport.allowScmService), zeroHeavyDll=$($probeReport.heavyDllAudit.zeroHeavyDllPassed), activeDomains=$($probeReport.activeDomains)"
        }
        Write-Log "[OK] 隔离探针通过: ns=$($probeReport.namespace), modules=$($probeReport.moduleCount), rpc=$($probeReport.totalRpcRoutes), zeroHeavyDll=true"
    } finally {
        foreach ($kv in $SavedEnv.GetEnumerator()) {
            if ($null -eq $kv.Value) {
                Remove-Item ("Env:" + $kv.Key) -ErrorAction SilentlyContinue
            } else {
                Set-Item ("Env:" + $kv.Key) $kv.Value
            }
        }
    }
}

# 6. 可选打包输出（绿色便携 ZIP + Inno Setup 安装包，默认保持 uiAccess="false"）
if (-not $SkipInstaller) {
    $OutDir = Join-Path $ScriptDir "Output"
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null

    $SetupBaseName = if ($Arch -eq "arm64") { "Tools3000-v$ProjectVersion-Setup-arm64" } else { "Tools3000-v$ProjectVersion-Setup" }
    $PortableZip = Join-Path $OutDir "Tools3000-v$ProjectVersion-win-$Arch-portable.zip"
    $FastZipScript = Join-Path $ScriptDir "scripts\New-FastZipArchive.ps1"
    if (Test-Path -LiteralPath $FastZipScript -PathType Leaf) {
        & pwsh -NoProfile -ExecutionPolicy Bypass -File $FastZipScript `
            -DestinationPath $PortableZip `
            -SourceDirectory $DistDir `
            -CompressionLevel "Optimal" `
            -ExtraMarkerEntryName "portable.flag" `
            -ExtraMarkerContent "Tools3000 Portable Edition"
        if ($LASTEXITCODE -ne 0) { throw "便携压缩包构建失败" }
    }

    $IsccCandidates = @(
        if (${env:ProgramFiles(x86)}) { Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe" }
        if ($env:ProgramFiles) { Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe" }
        if ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe" }
        Get-Command "ISCC.exe" -All -ErrorAction SilentlyContinue | ForEach-Object { $_.Source }
    )
    $IsccExe = $IsccCandidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
    if ($IsccExe) {
        $IssPath = Join-Path $ScriptDir "packaging\installer\installer.iss"
        $SetupExePath = Join-Path $OutDir "$SetupBaseName.exe"
        $IsccArgs = @(
            "/O$OutDir",
            "/DTools3000Version=$ProjectVersion",
            "/DTools3000Architecture=$Arch",
            "/DTools3000SetupBaseFilename=$SetupBaseName",
            "/DDeployDir=deploy_dist",
            "/DTools3000UiAccess=false",
            $IssPath
        )
        Write-Log "编译 Inno Setup 安装包 ($SetupBaseName.exe, uiAccess=false)..."
        & $IsccExe @IsccArgs
        if ($LASTEXITCODE -ne 0) { throw "ISCC 编译安装包失败" }
        if ($RequireSigning -and (Test-Path -LiteralPath $SignScript -PathType Leaf) -and (Test-Path -LiteralPath $SetupExePath -PathType Leaf)) {
            & $SignScript -Required -Paths @($SetupExePath)
            if ($LASTEXITCODE -ne 0) { throw "外层安装包签名失败" }
        }
    } elseif ($RequireSigning) {
        throw "已启用 -RequireSigning，但未检测到 Inno Setup 编译器 (ISCC.exe)"
    } else {
        Write-Log "未检测到 ISCC.exe，跳过本地 Inno Setup 安装包编译（已生成 deploy_dist 与便携包）。"
    }
}

$TotalSw.Stop()
Write-Log ("[OK] Tools3000 纯 Rust 2024 构建与部署全部完成 ({0:N1}s): {1}" -f $TotalSw.Elapsed.TotalSeconds, $DistDir)
