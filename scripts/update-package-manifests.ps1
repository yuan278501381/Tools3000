#!/usr/bin/env pwsh
<#
.SYNOPSIS
Tools3000 包管理器清单单一事实源生成与官方门禁校验工具 (Scoop Bucket + Winget 1.10.0)

.DESCRIPTION
根据目标版本号与真实发布包 SHA-256，从单一事实源 i18n/winget-locales.json 幂等生成并校验：
  1. bucket/tools3000.json                         (Scoop 自托管 Bucket + 兼容 scoop-extras 官方规范)
  2. packaging/winget/Yy1.Tools3000.yaml           (Winget Version Manifest v1.10.0)
  3. packaging/winget/Yy1.Tools3000.installer.yaml (Winget Installer Manifest v1.10.0)
  4. packaging/winget/Yy1.Tools3000.locale.*.yaml  (Winget 16 语种 DefaultLocale + Locale 清单)

支持两种哈希输入模式（同名维度互斥、互相兼容）：
  - 本地产物模式：传入 -SetupExePath 与 -PortableZipPath，现场计算文件 SHA-256；
  - 纯权威 SHA-256 零重编模式：传入 -SetupSha256 与 -PortableSha256（来自已发布的不可变 GitHub Release
    权威 SHA256SUMS.txt），完全跳过本地二进制读取，供灰度全量转正 (rollout.ps1 -Action promote) 零重编同步清单。

可选传入 ARM64 产物路径或哈希（-Arm64SetupExePath / -Arm64SetupSha256 与
-Arm64PortableZipPath / -Arm64PortableSha256）：传入时同步生成 Scoop arm64 与 Winget arm64 条目；
省略时 100% 向后兼容仅输出 x64/64bit。

内置 -Validate 门禁：同时校验 Scoop JSON 结构、autoupdate 模板、64 位 SHA-256、16 语种 SSOT 对齐，并调用系统
winget validate --manifest packaging/winget 执行微软官方 Schema 与策略验证。

.EXAMPLE
pwsh scripts/update-package-manifests.ps1 -Version 1.8.0 -SetupExePath Output\Tools3000-v1.8.0-Setup.exe -PortableZipPath Output\Tools3000-v1.8.0-win-x64-portable.zip -Validate
.EXAMPLE
pwsh scripts/update-package-manifests.ps1 -Version 1.8.0 -SetupSha256 <64-hex> -PortableSha256 <64-hex> -Arm64SetupSha256 <64-hex> -Arm64PortableSha256 <64-hex> -Validate
#>
param(
    [string]$Version = "",
    [string]$SetupExePath = "",
    [string]$PortableZipPath = "",
    [string]$SetupSha256 = "",
    [string]$PortableSha256 = "",
    [string]$Arm64SetupExePath = "",
    [string]$Arm64PortableZipPath = "",
    [string]$Arm64SetupSha256 = "",
    [string]$Arm64PortableSha256 = "",
    [string]$ReleaseDate = "",
    [switch]$Validate
)

$ErrorActionPreference = "Stop"

# ── 单一事实源元数据常量（零硬编码散落） ──────────────────────────────────────────
$REPO_OWNER            = "yuan278501381"
$REPO_NAME             = "Tools3000"
$REPO_URL              = "https://github.com/$REPO_OWNER/$REPO_NAME"
$PACKAGE_IDENTIFIER    = "Yy1.Tools3000"
$PACKAGE_NAME          = "Tools3000"
$PUBLISHER_NAME        = "Yy1 (yuan278501381)"
$LICENSE_ID            = "GPL-3.0-only"
$PRODUCT_CODE          = "Tools3000_is1"
$WINGET_SCHEMA_VERSION = "1.10.0"

$RepoRoot            = Split-Path -Parent $PSScriptRoot
$BucketDir           = Join-Path $RepoRoot "bucket"
$WingetDir           = Join-Path $RepoRoot "packaging\winget"
$WingetLocalesPath   = Join-Path $RepoRoot "i18n\winget-locales.json"
$LangManifestPath    = Join-Path $RepoRoot "i18n\languages.manifest.json"
$WINGET_MAX_SHORT_LEN = 256
$WINGET_MAX_TAGS      = 16
$WINGET_MAX_TAG_LEN   = 40

function Format-YamlScalar {
    param([string]$Value)
    $needsQuotes = (
        [string]::IsNullOrEmpty($Value) -or
        $Value -match '^\s|\s$' -or
        $Value -match ':\s|:\z|\s#' -or
        $Value -match '^[\[\]\{\}&\*!\|>''"%@`\-\?]' -or
        $Value -match '[\r\n]'
    )
    if ($needsQuotes) {
        $escaped = $Value.Replace('\', '\\').Replace('"', '\"')
        return '"' + $escaped + '"'
    }
    return $Value
}

function Normalize-Lf {
    param([string]$Text)
    return ($Text -replace "`r`n", "`n").TrimEnd("`r", "`n") + "`n"
}

function Assert-Sha256Hex {
    param([string]$Value, [string]$Label)
    if ($Value -notmatch '^[0-9a-fA-F]{64}$') {
        throw "[$Label] 不是有效的 64 位 SHA-256 十六进制字符串: '$Value'"
    }
}

function Write-Utf8NoBom {
    param([string]$Path, [string]$Content)
    $parent = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

if ([string]::IsNullOrWhiteSpace($Version)) {
    $versionFile = Join-Path $RepoRoot "VERSION"
    if (-not (Test-Path -LiteralPath $versionFile)) {
        throw "未提供 -Version 且未找到根目录 VERSION 文件。"
    }
    $Version = (Get-Content -LiteralPath $versionFile -Raw).Trim()
}
$Version = $Version.Trim().TrimStart('v')
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "无效的语义化版本号: '$Version'（Scoop/Winget 清单仅允许正式稳定版 X.Y.Z，禁止写入预发布版本）"
}
$Tag = "v$Version"

if ([string]::IsNullOrWhiteSpace($ReleaseDate)) {
    $ReleaseDate = (Get-Date).ToString("yyyy-MM-dd")
}
if ($ReleaseDate -notmatch '^\d{4}-\d{2}-\d{2}$') {
    throw "无效的发布日期格式: '$ReleaseDate'（期望格式 YYYY-MM-DD）"
}

$HasSetupPath         = -not [string]::IsNullOrWhiteSpace($SetupExePath)
$HasSetupSha          = -not [string]::IsNullOrWhiteSpace($SetupSha256)
$HasPortablePath      = -not [string]::IsNullOrWhiteSpace($PortableZipPath)
$HasPortableSha       = -not [string]::IsNullOrWhiteSpace($PortableSha256)
$HasArm64SetupPath    = -not [string]::IsNullOrWhiteSpace($Arm64SetupExePath)
$HasArm64SetupSha     = -not [string]::IsNullOrWhiteSpace($Arm64SetupSha256)
$HasArm64PortablePath = -not [string]::IsNullOrWhiteSpace($Arm64PortableZipPath)
$HasArm64PortableSha  = -not [string]::IsNullOrWhiteSpace($Arm64PortableSha256)

if ($HasSetupPath -and $HasSetupSha) {
    throw "参数冲突：-SetupExePath 与 -SetupSha256 互斥，请仅指定其中之一。"
}
if ($HasPortablePath -and $HasPortableSha) {
    throw "参数冲突：-PortableZipPath 与 -PortableSha256 互斥，请仅指定其中之一。"
}
if ($HasArm64SetupPath -and $HasArm64SetupSha) {
    throw "参数冲突：-Arm64SetupExePath 与 -Arm64SetupSha256 互斥，请仅指定其中之一。"
}
if ($HasArm64PortablePath -and $HasArm64PortableSha) {
    throw "参数冲突：-Arm64PortableZipPath 与 -Arm64PortableSha256 互斥，请仅指定其中之一。"
}
if (-not $HasSetupPath -and -not $HasSetupSha) {
    throw "缺少安装包校验来源：请提供 -SetupExePath（本地安装包路径）或 -SetupSha256（权威 64 位 SHA-256）。"
}
if (-not $HasPortablePath -and -not $HasPortableSha) {
    throw "缺少便携包校验来源：请提供 -PortableZipPath（本地便携包路径）或 -PortableSha256（权威 64 位 SHA-256）。"
}

$IncludeArm64Setup    = ($HasArm64SetupPath -or $HasArm64SetupSha)
$IncludeArm64Portable = ($HasArm64PortablePath -or $HasArm64PortableSha)

if ($HasSetupPath) {
    if (-not (Test-Path -LiteralPath $SetupExePath)) {
        throw "找不到安装包文件: $SetupExePath"
    }
    $SetupSha256 = (Get-FileHash -LiteralPath $SetupExePath -Algorithm SHA256).Hash.ToUpperInvariant()
} else {
    $SetupSha256 = $SetupSha256.Trim()
}

if ($HasPortablePath) {
    if (-not (Test-Path -LiteralPath $PortableZipPath)) {
        throw "找不到便携包文件: $PortableZipPath"
    }
    $PortableSha256 = (Get-FileHash -LiteralPath $PortableZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
} else {
    $PortableSha256 = $PortableSha256.Trim()
}

Assert-Sha256Hex -Value $SetupSha256 -Label "SetupSha256"
Assert-Sha256Hex -Value $PortableSha256 -Label "PortableSha256"

$Arm64SetupSha256Upper    = ""
$Arm64PortableSha256Lower = ""

if ($HasArm64SetupPath) {
    if (-not (Test-Path -LiteralPath $Arm64SetupExePath)) {
        throw "找不到 ARM64 安装包文件: $Arm64SetupExePath"
    }
    $Arm64SetupSha256 = (Get-FileHash -LiteralPath $Arm64SetupExePath -Algorithm SHA256).Hash.ToUpperInvariant()
} elseif ($HasArm64SetupSha) {
    $Arm64SetupSha256 = $Arm64SetupSha256.Trim()
}
if ($IncludeArm64Setup) {
    Assert-Sha256Hex -Value $Arm64SetupSha256 -Label "Arm64SetupSha256"
    $Arm64SetupSha256Upper = $Arm64SetupSha256.ToUpperInvariant()
}

if ($HasArm64PortablePath) {
    if (-not (Test-Path -LiteralPath $Arm64PortableZipPath)) {
        throw "找不到 ARM64 便携包文件: $Arm64PortableZipPath"
    }
    $Arm64PortableSha256 = (Get-FileHash -LiteralPath $Arm64PortableZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
} elseif ($HasArm64PortableSha) {
    $Arm64PortableSha256 = $Arm64PortableSha256.Trim()
}
if ($IncludeArm64Portable) {
    Assert-Sha256Hex -Value $Arm64PortableSha256 -Label "Arm64PortableSha256"
    $Arm64PortableSha256Lower = $Arm64PortableSha256.ToLowerInvariant()
}

if (-not $HasSetupPath -and -not $HasPortablePath -and -not $HasArm64SetupPath -and -not $HasArm64PortablePath) {
    Write-Host "[INFO] 纯权威 SHA-256 零重编模式：跳过本地二进制读取，直接以权威哈希更新 $Tag 清单。" -ForegroundColor Cyan
}

$SetupSha256Upper    = $SetupSha256.ToUpperInvariant()
$PortableSha256Lower = $PortableSha256.ToLowerInvariant()

$SetupUrl         = "$REPO_URL/releases/download/$Tag/Tools3000-$Tag-Setup.exe"
$PortableUrl      = "$REPO_URL/releases/download/$Tag/Tools3000-$Tag-win-x64-portable.zip"
$Arm64SetupUrl    = "$REPO_URL/releases/download/$Tag/Tools3000-$Tag-Setup-arm64.exe"
$Arm64PortableUrl = "$REPO_URL/releases/download/$Tag/Tools3000-$Tag-win-arm64-portable.zip"
$ReleaseUrl       = "$REPO_URL/releases/tag/$Tag"

# ── 1. 生成 Scoop 清单 (bucket/tools3000.json) ──────────────────────────────────
# 使用显式 List[object] 包装单元素二维数组，避免 PowerShell @(@(...)) 解包导致 ConvertTo-Json 展平为一维数组
$ScoopBinEntries = [System.Collections.Generic.List[object]]::new()
$ScoopBinEntries.Add([string[]]@("Tools3000.exe", "tools3000"))

$ScoopShortcutEntries = [System.Collections.Generic.List[object]]::new()
$ScoopShortcutEntries.Add([string[]]@("Tools3000.exe", "Tools3000"))

$ScoopArch = [ordered]@{
    "64bit" = [ordered]@{
        url  = $PortableUrl
        hash = $PortableSha256Lower
    }
}
$ScoopAutoupdateArch = [ordered]@{
    "64bit" = [ordered]@{
        url  = "$REPO_URL/releases/download/v`$version/Tools3000-v`$version-win-x64-portable.zip"
        hash = [ordered]@{
            url  = "$REPO_URL/releases/download/v`$version/SHA256SUMS.txt"
            mode = "extract"
        }
    }
}
if ($IncludeArm64Portable) {
    $ScoopArch["arm64"] = [ordered]@{
        url  = $Arm64PortableUrl
        hash = $Arm64PortableSha256Lower
    }
    $ScoopAutoupdateArch["arm64"] = [ordered]@{
        url  = "$REPO_URL/releases/download/v`$version/Tools3000-v`$version-win-arm64-portable.zip"
        hash = [ordered]@{
            url  = "$REPO_URL/releases/download/v`$version/SHA256SUMS.txt"
            mode = "extract"
        }
    }
}

$ScoopManifestObj = [ordered]@{
    version      = $Version
    description  = "Lightweight native Rust 2024 all-in-one Windows productivity suite: instant NTFS file & content search (CLI/MCP), QuickLook, persistent clipboard, SnapZones & Workspaces, Text Expander, file dialog jump, File Locksmith, screenshots with 16-language UI & 50-language offline OCR & translation, auto-zoom screen recorder, mouse gestures, and Rust Picasa photo viewer."
    homepage     = "https://tools3000.org"
    license      = $LICENSE_ID
    notes        = @(
        "Tools3000 runs in portable mode under Scoop with user settings persisted in 'data'.",
        "Run 'tools3000' from terminal or launch Tools3000 from the Start Menu shortcut."
    )
    architecture = $ScoopArch
    bin          = $ScoopBinEntries
    shortcuts    = $ScoopShortcutEntries
    persist      = "data"
    checkver     = [ordered]@{
        github = $REPO_URL
    }
    autoupdate   = [ordered]@{
        architecture = $ScoopAutoupdateArch
    }
}

$ScoopJsonPath = Join-Path $BucketDir "tools3000.json"
$ScoopJsonText = ($ScoopManifestObj | ConvertTo-Json -Depth 10) + "`n"
Write-Utf8NoBom -Path $ScoopJsonPath -Content $ScoopJsonText
Write-Host "[OK] 已更新 Scoop Bucket 清单: $ScoopJsonPath (v$Version)" -ForegroundColor Green

# ── 2. 从 SSOT 读取 16 语种元数据并生成 Winget 多文件清单 ──────────────────────────
if (-not (Test-Path -LiteralPath $WingetLocalesPath)) {
    throw "找不到 Winget 多语言单一事实源数据文件: $WingetLocalesPath"
}
$WingetLocalesData = Get-Content -LiteralPath $WingetLocalesPath -Raw -Encoding UTF8 | ConvertFrom-Json
$DefaultLocale = [string]$WingetLocalesData.defaultLocale
if ([string]::IsNullOrWhiteSpace($DefaultLocale)) {
    $DefaultLocale = "en-US"
}
$Moniker = [string]$WingetLocalesData.moniker
if ([string]::IsNullOrWhiteSpace($Moniker)) {
    $Moniker = "tools3000"
}
if (-not $WingetLocalesData.locales) {
    throw "i18n/winget-locales.json 缺少 locales 映射对象。"
}

$LocaleEntries = @($WingetLocalesData.locales.PSObject.Properties)
if ($LocaleEntries.Count -eq 0) {
    throw "i18n/winget-locales.json 的 locales 为空。"
}

# 与 i18n/languages.manifest.json 交叉对齐，确保全语种 1:1 覆盖
if (Test-Path -LiteralPath $LangManifestPath) {
    $LangManifest = Get-Content -LiteralPath $LangManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $ExpectedWingetLocales = @($LangManifest.languages | ForEach-Object { [string]$_.wingetLocale })
    $DefinedWingetLocales  = @($LocaleEntries | ForEach-Object { $_.Name })
    foreach ($expLoc in $ExpectedWingetLocales) {
        if ($DefinedWingetLocales -notcontains $expLoc) {
            throw "i18n/winget-locales.json 缺少 languages.manifest.json 声明的语种: '$expLoc'"
        }
    }
}

$HasDefaultLocale = $false
foreach ($entry in $LocaleEntries) {
    if ($entry.Name -eq $DefaultLocale) { $HasDefaultLocale = $true }
}
if (-not $HasDefaultLocale) {
    throw "i18n/winget-locales.json 未包含默认语种 '$DefaultLocale'"
}

$WingetVersionYaml = @"
# Created using Tools3000 update-package-manifests.ps1
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.version.$WINGET_SCHEMA_VERSION.schema.json

PackageIdentifier: $PACKAGE_IDENTIFIER
PackageVersion: $Version
DefaultLocale: $DefaultLocale
ManifestType: version
ManifestVersion: $WINGET_SCHEMA_VERSION
"@

$InstallerEntries = [System.Collections.Generic.List[string]]::new()
$InstallerEntries.Add(@"
- Architecture: x64
  InstallerUrl: $SetupUrl
  InstallerSha256: $SetupSha256Upper
"@.TrimEnd("`r", "`n"))
if ($IncludeArm64Setup) {
    $InstallerEntries.Add(@"
- Architecture: arm64
  InstallerUrl: $Arm64SetupUrl
  InstallerSha256: $Arm64SetupSha256Upper
"@.TrimEnd("`r", "`n"))
}
$InstallersBlock = $InstallerEntries -join "`n"

$WingetInstallerYaml = @"
# Created using Tools3000 update-package-manifests.ps1
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.installer.$WINGET_SCHEMA_VERSION.schema.json

PackageIdentifier: $PACKAGE_IDENTIFIER
PackageVersion: $Version
Platform:
- Windows.Desktop
MinimumOSVersion: 10.0.17763.0
InstallerType: inno
Scope: machine
UpgradeBehavior: install
ElevationRequirement: elevationRequired
ReleaseDate: $ReleaseDate
AppsAndFeaturesEntries:
- DisplayName: $PACKAGE_NAME
  Publisher: $PUBLISHER_NAME
  DisplayVersion: $Version
  ProductCode: $PRODUCT_CODE
  InstallerType: inno
Installers:
$InstallersBlock
ManifestType: installer
ManifestVersion: $WINGET_SCHEMA_VERSION
"@

Write-Utf8NoBom -Path (Join-Path $WingetDir "$PACKAGE_IDENTIFIER.yaml")           -Content (Normalize-Lf $WingetVersionYaml)
Write-Utf8NoBom -Path (Join-Path $WingetDir "$PACKAGE_IDENTIFIER.installer.yaml") -Content (Normalize-Lf $WingetInstallerYaml)

$GeneratedLocaleFiles = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)

foreach ($entry in $LocaleEntries) {
    $localeCode = [string]$entry.Name
    $meta       = $entry.Value
    $isDefault  = ($localeCode -eq $DefaultLocale)
    $schemaKind = if ($isDefault) { "defaultLocale" } else { "locale" }

    $shortDesc = ([string]$meta.shortDescription).Trim()
    $longDesc  = ([string]$meta.description).Trim()
    $tags      = @($meta.tags | ForEach-Object { ([string]$_).Trim() } | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })

    if ($shortDesc.Length -lt 3 -or $shortDesc.Length -gt $WINGET_MAX_SHORT_LEN) {
        throw "[$localeCode] ShortDescription 长度不合法 ($($shortDesc.Length) 字符，允许 3..$WINGET_MAX_SHORT_LEN)"
    }
    if ([string]::IsNullOrWhiteSpace($longDesc)) {
        throw "[$localeCode] Description 不能为空"
    }
    if ($tags.Count -eq 0 -or $tags.Count -gt $WINGET_MAX_TAGS) {
        throw "[$localeCode] Tags 数量不合法 ($($tags.Count)，允许 1..$WINGET_MAX_TAGS)"
    }
    $seenTags = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    foreach ($t in $tags) {
        if ($t.Length -gt $WINGET_MAX_TAG_LEN) {
            throw "[$localeCode] Tag '$t' 超出最大长度 $WINGET_MAX_TAG_LEN"
        }
        if (-not $seenTags.Add($t)) {
            throw "[$localeCode] 存在重复 Tag: '$t'"
        }
    }

    $descLines = ($longDesc -replace "`r`n", "`n").Split("`n") | ForEach-Object { "  $_" }
    $descBlock = $descLines -join "`n"
    $tagBlock  = ($tags | ForEach-Object { "- $(Format-YamlScalar $_)" }) -join "`n"
    $monikerLine = if ($isDefault) { "Moniker: $(Format-YamlScalar $Moniker)`n" } else { "" }

    $localeYaml = @"
# Created using Tools3000 update-package-manifests.ps1
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.$schemaKind.$WINGET_SCHEMA_VERSION.schema.json

PackageIdentifier: $PACKAGE_IDENTIFIER
PackageVersion: $Version
PackageLocale: $localeCode
Publisher: $PUBLISHER_NAME
PublisherUrl: https://github.com/$REPO_OWNER
PublisherSupportUrl: $REPO_URL/issues
Author: $PUBLISHER_NAME
PackageName: $PACKAGE_NAME
PackageUrl: $REPO_URL
License: $LICENSE_ID
LicenseUrl: $REPO_URL/blob/main/LICENSE
Copyright: Copyright (c) 2026 $PUBLISHER_NAME & Tools3000 contributors
CopyrightUrl: $REPO_URL/blob/main/LICENSE
ShortDescription: $(Format-YamlScalar $shortDesc)
Description: |-
$descBlock
${monikerLine}Tags:
$tagBlock
ReleaseNotesUrl: $ReleaseUrl
ManifestType: $schemaKind
ManifestVersion: $WINGET_SCHEMA_VERSION
"@

    $fileName = "$PACKAGE_IDENTIFIER.locale.$localeCode.yaml"
    $outPath  = Join-Path $WingetDir $fileName
    Write-Utf8NoBom -Path $outPath -Content (Normalize-Lf $localeYaml)
    [void]$GeneratedLocaleFiles.Add($fileName)
}

# 幂等清理不在 SSOT 内的历史残留 locale 文件
Get-ChildItem -LiteralPath $WingetDir -Filter "$PACKAGE_IDENTIFIER.locale.*.yaml" -File -ErrorAction SilentlyContinue | ForEach-Object {
    if (-not $GeneratedLocaleFiles.Contains($_.Name)) {
        Remove-Item -LiteralPath $_.FullName -Force
        Write-Host "[CLEAN] 已移除过期的 Winget 语言清单: $($_.Name)" -ForegroundColor Yellow
    }
}

Write-Host "[OK] 已更新 Winget 清单目录: $WingetDir (v$Version · $($GeneratedLocaleFiles.Count) 个语种)" -ForegroundColor Green

# ── 3. 自动化门禁校验 (-Validate) ───────────────────────────────────────────────
if ($Validate) {
    Write-Host "[CHECK] 正在校验 Scoop Bucket 清单..." -ForegroundColor Cyan
    $parsedScoop = Get-Content -LiteralPath $ScoopJsonPath -Raw | ConvertFrom-Json
    if ($parsedScoop.version -ne $Version) {
        throw "Scoop 清单版本号不匹配: $($parsedScoop.version) != $Version"
    }
    if ($parsedScoop.architecture.'64bit'.hash -ne $PortableSha256Lower) {
        throw "Scoop 清单 x64 SHA-256 哈希不匹配。"
    }
    if ($IncludeArm64Portable) {
        if (-not $parsedScoop.architecture.'arm64' -or $parsedScoop.architecture.'arm64'.hash -ne $Arm64PortableSha256Lower) {
            throw "Scoop 清单 arm64 SHA-256 哈希不匹配或缺失。"
        }
        if (-not $parsedScoop.autoupdate.architecture.'arm64') {
            throw "Scoop 清单 autoupdate.architecture.arm64 缺失。"
        }
    }
    if ($parsedScoop.persist -ne "data") {
        throw "Scoop 清单必须持久化 'data' 目录以保证绿色便携模式配置不丢失。"
    }
    if (-not ($parsedScoop.bin -is [System.Array]) -or $parsedScoop.bin.Count -lt 1 -or
        -not ($parsedScoop.bin[0] -is [System.Array]) -or $parsedScoop.bin[0].Count -lt 2) {
        throw "Scoop 清单 bin 字段必须为二维嵌套数组（如 [[`"Tools3000.exe`", `"tools3000`"]]），防止被 ConvertTo-Json 展平！"
    }
    if (-not ($parsedScoop.shortcuts -is [System.Array]) -or $parsedScoop.shortcuts.Count -lt 1 -or
        -not ($parsedScoop.shortcuts[0] -is [System.Array]) -or $parsedScoop.shortcuts[0].Count -lt 2) {
        throw "Scoop 清单 shortcuts 字段必须为二维嵌套数组（如 [[`"Tools3000.exe`", `"Tools3000`"]]），防止被 ConvertTo-Json 展平！"
    }
    Write-Host "[OK] Scoop 清单 Schema、二维嵌套数组与便携持久化校验通过" -ForegroundColor Green

    $wingetCmd = Get-Command "winget.exe" -ErrorAction SilentlyContinue
    if (-not $wingetCmd) {
        Write-Host "[WARN] 当前机器未检测到 winget.exe，跳过 winget validate 命令校验。" -ForegroundColor Yellow
    } else {
        Write-Host "[CHECK] 正在运行微软官方 winget validate --manifest $WingetDir ..." -ForegroundColor Cyan
        & $wingetCmd.Source validate --manifest $WingetDir
        if ($LASTEXITCODE -ne 0) {
            throw "winget validate 校验失败 (ExitCode=$LASTEXITCODE)！"
        }
        Write-Host "[OK] 微软官方 winget validate 校验 100% 通过！" -ForegroundColor Green
    }
}
