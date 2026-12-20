#!/usr/bin/env pwsh
param(
    [string]$Tag = "",
    [string]$BinaryDir = "",
    [switch]$RequireBinary
)

$ErrorActionPreference = "Stop"
$ProjectRoot = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$VersionFile = Join-Path $ProjectRoot "VERSION"

if (-not (Test-Path -LiteralPath $VersionFile)) {
    throw "缺少产品版本单一事实源: $VersionFile"
}

$Version = (Get-Content -LiteralPath $VersionFile -Raw).Trim()
if ($Version -notmatch '^(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta|rc)\.(\d+))?$') {
    throw "VERSION 必须包含合规 SemVer 版本号（例如 1.2.3 或 2.0.0-beta.1），当前值: $Version"
}
$Major = [int]$Matches[1]
$Minor = [int]$Matches[2]
$Patch = [int]$Matches[3]
$NumericCore = "$Major.$Minor.$Patch"
$IsPreRelease = -not [string]::IsNullOrEmpty($Matches[4])
$ExpectedQuadComma = "$Major,$Minor,$Patch,0"
$ExpectedQuadDot = "$NumericCore.0"

function Assert-WorkspaceOrExplicitCargoVersion {
    param(
        [Parameter(Mandatory = $true)][string]$CargoTomlPath,
        [Parameter(Mandatory = $true)][string]$DisplayRelPath,
        [Parameter(Mandatory = $true)][string]$ExpectedVersion
    )
    if (-not (Test-Path -LiteralPath $CargoTomlPath)) {
        throw "缺少 Rust 清单文件: $CargoTomlPath"
    }
    $raw = [System.IO.File]::ReadAllText($CargoTomlPath, [System.Text.Encoding]::UTF8)
    $pkgSectionMatch = [regex]::Match($raw, '(?ms)^\[package\][^\[]*')
    if (-not $pkgSectionMatch.Success) {
        throw "无法在 $DisplayRelPath 中定位 [package] 区块"
    }
    $pkgSection = $pkgSectionMatch.Value
    if ($pkgSection -match '(?m)^version\.workspace\s*=\s*true\b') {
        return
    }
    $verMatch = [regex]::Match($pkgSection, '(?m)^version\s*=\s*"([^"]+)"')
    if (-not $verMatch.Success) {
        throw "无法从 $DisplayRelPath 读取 [package] version 或 version.workspace = true"
    }
    if ($verMatch.Groups[1].Value -ne $ExpectedVersion) {
        throw "$DisplayRelPath 版本号 ($($verMatch.Groups[1].Value)) 与根目录 VERSION ($ExpectedVersion) 不一致"
    }
}

# 1. 校验仓库根统一 Rust Workspace Cargo.toml ([workspace.package] version)
$RootCargoToml = Join-Path $ProjectRoot "Cargo.toml"
if (-not (Test-Path -LiteralPath $RootCargoToml)) {
    throw "缺少仓库根统一 Rust Workspace 清单: $RootCargoToml"
}
$RootCargoRaw = [System.IO.File]::ReadAllText($RootCargoToml, [System.Text.Encoding]::UTF8)
$RootVerMatch = [regex]::Match($RootCargoRaw, '(?ms)^\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"')
if (-not $RootVerMatch.Success) {
    throw "无法从根目录 Cargo.toml 读取 [workspace.package] version 字段"
}
if ($RootVerMatch.Groups[1].Value -ne $Version) {
    throw "根目录 Cargo.toml [workspace.package] 版本号 ($($RootVerMatch.Groups[1].Value)) 与根目录 VERSION ($Version) 不一致"
}

# 2. 校验各应用/共享成员 Cargo.toml 继承自根 Workspace 或与 VERSION 严格一致
Assert-WorkspaceOrExplicitCargoVersion -CargoTomlPath (Join-Path $ProjectRoot "src\viewer\Cargo.toml") -DisplayRelPath "src/viewer/Cargo.toml" -ExpectedVersion $Version
Assert-WorkspaceOrExplicitCargoVersion -CargoTomlPath (Join-Path $ProjectRoot "src\window_kit\Cargo.toml") -DisplayRelPath "src/window_kit/Cargo.toml" -ExpectedVersion $Version
Assert-WorkspaceOrExplicitCargoVersion -CargoTomlPath (Join-Path $ProjectRoot "src\clipboard_ui\Cargo.toml") -DisplayRelPath "src/clipboard_ui/Cargo.toml" -ExpectedVersion $Version
Assert-WorkspaceOrExplicitCargoVersion -CargoTomlPath (Join-Path $ProjectRoot "src\ui_gpui\gpui_host\Cargo.toml") -DisplayRelPath "src/ui_gpui/gpui_host/Cargo.toml" -ExpectedVersion $Version
Assert-WorkspaceOrExplicitCargoVersion -CargoTomlPath (Join-Path $ProjectRoot "src\cli\Cargo.toml") -DisplayRelPath "src/cli/Cargo.toml" -ExpectedVersion $Version

# 3. 校验 Rust Picasa 看图器 Windows 资源文件 viewer.rc
$ViewerRc = Join-Path $ProjectRoot "src\viewer\viewer.rc"
if (-not (Test-Path -LiteralPath $ViewerRc)) {
    throw "缺少 Rust 看图器资源文件: $ViewerRc"
}
$RcRaw = [System.IO.File]::ReadAllText($ViewerRc, [System.Text.Encoding]::UTF8)
$RcChecks = @(
    @{ Name = "FILEVERSION";    Pattern = '(?m)^\s*FILEVERSION\s+(\d+,\d+,\d+,\d+)';  Expected = $ExpectedQuadComma },
    @{ Name = "PRODUCTVERSION"; Pattern = '(?m)^\s*PRODUCTVERSION\s+(\d+,\d+,\d+,\d+)'; Expected = $ExpectedQuadComma },
    @{ Name = "FileVersion";    Pattern = 'VALUE\s+"FileVersion"\s*,\s*"([^"]+)"';    Expected = $ExpectedQuadDot },
    @{ Name = "ProductVersion"; Pattern = 'VALUE\s+"ProductVersion"\s*,\s*"([^"]+)"'; Expected = $Version }
)
foreach ($Chk in $RcChecks) {
    $m = [regex]::Match($RcRaw, $Chk.Pattern)
    if (-not $m.Success) {
        throw "无法从 src/viewer/viewer.rc 解析 $($Chk.Name) 字段"
    }
    if ($m.Groups[1].Value -ne $Chk.Expected) {
        throw "src/viewer/viewer.rc $($Chk.Name) ($($m.Groups[1].Value)) 与根目录 VERSION ($($Chk.Expected)) 不一致"
    }
}

# 4. 校验 Rust Picasa 看图器清单文件 viewer.manifest
$ViewerManifest = Join-Path $ProjectRoot "src\viewer\viewer.manifest"
if (-not (Test-Path -LiteralPath $ViewerManifest)) {
    throw "缺少 Rust 看图器清单文件: $ViewerManifest"
}
$ManifestRaw = [System.IO.File]::ReadAllText($ViewerManifest, [System.Text.Encoding]::UTF8)
$ManifestMatch = [regex]::Match($ManifestRaw, '<assemblyIdentity\s+version="([^"]+)"[^>]*name="Yy1\.Tools3000\.PicasaViewer"')
if (-not $ManifestMatch.Success) {
    throw "无法从 src/viewer/viewer.manifest 解析 Yy1.Tools3000.PicasaViewer assemblyIdentity version"
}
if ($ManifestMatch.Groups[1].Value -ne $ExpectedQuadDot) {
    throw "src/viewer/viewer.manifest assemblyIdentity 版本 ($($ManifestMatch.Groups[1].Value)) 与根目录 VERSION ($ExpectedQuadDot) 不一致"
}

# 5. 校验 Tag 参数（如传入）
if (-not [string]::IsNullOrWhiteSpace($Tag)) {
    if ($Tag -notmatch '^v\d+\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?$') {
        throw "发布标签必须采用 vMAJOR.MINOR.PATCH 或 vMAJOR.MINOR.PATCH-(alpha|beta|rc).N 格式: $Tag"
    }
    if ($Tag.Substring(1) -ne $Version) {
        throw "发布标签 $Tag 与根目录 VERSION ($Version) 不一致"
    }
}

# 6. 校验已构建二进制 Tools3000_Picasa_Viewer.exe 的 ProductVersion
$ResolvedBinaryDir = if (-not [string]::IsNullOrWhiteSpace($BinaryDir)) {
    $BinaryDir
} else {
    Join-Path $ProjectRoot "deploy_dist"
}
$ViewerExePath = Join-Path $ResolvedBinaryDir "Tools3000_Picasa_Viewer.exe"
if (Test-Path -LiteralPath $ViewerExePath) {
    $ViewerVerInfo = (Get-Item -LiteralPath $ViewerExePath).VersionInfo
    $ViewerProdVer = [string]$ViewerVerInfo.ProductVersion
    $ViewerSemVer = "$($ViewerVerInfo.ProductMajorPart).$($ViewerVerInfo.ProductMinorPart).$($ViewerVerInfo.ProductBuildPart)"
    if ($ViewerProdVer -ne $Version -and ($IsPreRelease -or $ViewerSemVer -ne $Version)) {
        throw "$ViewerExePath 的 ProductVersion ($ViewerProdVer / $ViewerSemVer) 与根目录 VERSION ($Version) 不一致"
    }
    Write-Output "[OK] Tools3000_Picasa_Viewer.exe ProductVersion verified: $ViewerProdVer"
} elseif ($RequireBinary) {
    throw "已启用 -RequireBinary，但找不到待校验二进制: $ViewerExePath"
} else {
    Write-Output "[INFO] 未检测到预构建二进制 ($ViewerExePath)，已完成全部源码版本单一事实源校验。"
}

# 7. 校验 Rust WindowKit 产物版本一致性
$WindowKitExePath = Join-Path $ResolvedBinaryDir "Tools3000_WindowKit.exe"
if (Test-Path -LiteralPath $WindowKitExePath) {
    $WkVerInfo = (Get-Item -LiteralPath $WindowKitExePath).VersionInfo
    $WkProdVer = [string]$WkVerInfo.ProductVersion
    $WkSemVer = "$($WkVerInfo.ProductMajorPart).$($WkVerInfo.ProductMinorPart).$($WkVerInfo.ProductBuildPart)"
    if ($WkProdVer -ne $Version -and ($IsPreRelease -or $WkSemVer -ne $Version)) {
        throw "$WindowKitExePath 的 ProductVersion ($WkProdVer / $WkSemVer) 与根目录 VERSION ($Version) 不一致"
    }
    Write-Output "[OK] Tools3000_WindowKit.exe ProductVersion verified: $WkProdVer"
} elseif ($RequireBinary) {
    throw "已启用 -RequireBinary，但找不到待校验二进制: $WindowKitExePath"
}

# 8. 校验 Rust/Slint 剪贴板 UI 动态库资源与产物版本一致性
$ClipboardUiRc = Join-Path $ProjectRoot "src\clipboard_ui\clipboard_ui.rc"
if (Test-Path -LiteralPath $ClipboardUiRc) {
    $ClipRcRaw = [System.IO.File]::ReadAllText($ClipboardUiRc, [System.Text.Encoding]::UTF8)
    foreach ($Chk in $RcChecks) {
        $m = [regex]::Match($ClipRcRaw, $Chk.Pattern)
        if (-not $m.Success) {
            throw "无法从 src/clipboard_ui/clipboard_ui.rc 解析 $($Chk.Name) 字段"
        }
        if ($m.Groups[1].Value -ne $Chk.Expected) {
            throw "src/clipboard_ui/clipboard_ui.rc $($Chk.Name) ($($m.Groups[1].Value)) 与根目录 VERSION ($($Chk.Expected)) 不一致"
        }
    }
}
$ClipboardUiDllPath = Join-Path $ResolvedBinaryDir "Tools3000_ClipboardUi.dll"
if (Test-Path -LiteralPath $ClipboardUiDllPath) {
    $ClipVerInfo = (Get-Item -LiteralPath $ClipboardUiDllPath).VersionInfo
    $ClipProdVer = [string]$ClipVerInfo.ProductVersion
    $ClipSemVer = "$($ClipVerInfo.ProductMajorPart).$($ClipVerInfo.ProductMinorPart).$($ClipVerInfo.ProductBuildPart)"
    if ($ClipProdVer -ne $Version -and ($IsPreRelease -or $ClipSemVer -ne $Version)) {
        throw "$ClipboardUiDllPath 的 ProductVersion ($ClipProdVer / $ClipSemVer) 与根目录 VERSION ($Version) 不一致"
    }
    Write-Output "[OK] Tools3000_ClipboardUi.dll ProductVersion verified: $ClipProdVer"
} elseif ($RequireBinary) {
    throw "已启用 -RequireBinary，但找不到待校验二进制: $ClipboardUiDllPath"
}

# 9. 校验 Rust GPUI 原生桌面宿主资源与产物版本一致性
$GpuiHostRc = Join-Path $ProjectRoot "src\ui_gpui\gpui_host\gpui_host.rc"
if (Test-Path -LiteralPath $GpuiHostRc) {
    $GpuiRcRaw = [System.IO.File]::ReadAllText($GpuiHostRc, [System.Text.Encoding]::UTF8)
    foreach ($Chk in $RcChecks) {
        $m = [regex]::Match($GpuiRcRaw, $Chk.Pattern)
        if (-not $m.Success) {
            throw "无法从 src/ui_gpui/gpui_host/gpui_host.rc 解析 $($Chk.Name) 字段"
        }
        if ($m.Groups[1].Value -ne $Chk.Expected) {
            throw "src/ui_gpui/gpui_host/gpui_host.rc $($Chk.Name) ($($m.Groups[1].Value)) 与根目录 VERSION ($($Chk.Expected)) 不一致"
        }
    }
}
$GpuiHostExePath = Join-Path $ResolvedBinaryDir "Tools3000_GpuiHost.exe"
if (Test-Path -LiteralPath $GpuiHostExePath) {
    $GpuiVerInfo = (Get-Item -LiteralPath $GpuiHostExePath).VersionInfo
    $GpuiProdVer = [string]$GpuiVerInfo.ProductVersion
    $GpuiSemVer = "$($GpuiVerInfo.ProductMajorPart).$($GpuiVerInfo.ProductMinorPart).$($GpuiVerInfo.ProductBuildPart)"
    if ($GpuiProdVer -ne $Version -and ($IsPreRelease -or $GpuiSemVer -ne $Version)) {
        throw "$GpuiHostExePath 的 ProductVersion ($GpuiProdVer / $GpuiSemVer) 与根目录 VERSION ($Version) 不一致"
    }
    Write-Output "[OK] Tools3000_GpuiHost.exe ProductVersion verified: $GpuiProdVer"
} elseif ($RequireBinary) {
    throw "已启用 -RequireBinary，但找不到待校验二进制: $GpuiHostExePath"
}

Write-Output "[OK] Tools3000 product version verified across VERSION and unified Rust workspace manifests: $Version"
