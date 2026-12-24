# ─────────────────────────────────────────────────────────────────────────────
# ReleasePromotion.ps1 — Build Once, Promote Artifact 密码学晋升验真与发布辅助引擎
#
# 核心不变量 (Fail-Closed):
#   1. 严格绑定 (headCommit, codeTreeHash, targetVersion, artifacts SHA-256, binaries SHA-256)；
#   2. 任何源码 1 字节改动、额外提交、main 分支分叉或产物篡改均 100% 拒绝晋升；
#   3. 纯本地与代理 CA TLS 严格校验（检测到 GIT_SSL_CAINFO 时自动切换 Git OpenSSL 后端，
#      绝不禁用 SSL 验证）；
#   4. Release Notes SHA-256/VirusTotal 区块完全幂等，重复执行绝不叠加重复表格。
# ─────────────────────────────────────────────────────────────────────────────

$script:ReleaseStageManifestSchemaVersion = 1

function Get-GitNetworkExtraArgs {
    param(
        [string]$CaInfoPath = $env:GIT_SSL_CAINFO
    )
    if (-not [string]::IsNullOrWhiteSpace($CaInfoPath) -and (Test-Path -LiteralPath $CaInfoPath -PathType Leaf)) {
        return @("-c", "http.sslBackend=openssl")
    }
    return @()
}

function Get-FileSha256Lower {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath
    )
    return (Get-FileHash -LiteralPath $FilePath -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Parse-Tools3000SemVer {
    param(
        [Parameter(Mandatory = $true)][string]$VersionText
    )
    $trimmed = $VersionText.Trim()
    if ($trimmed.StartsWith("v") -or $trimmed.StartsWith("V")) {
        $trimmed = $trimmed.Substring(1)
    }
    if ($trimmed -notmatch '^(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta|rc)\.(\d+))?$') {
        return $null
    }
    $isPre = -not [string]::IsNullOrEmpty($Matches[4])
    return [pscustomobject]@{
        FullVersion   = $trimmed
        NumericCore   = "$($Matches[1]).$($Matches[2]).$($Matches[3])"
        Major         = [int]$Matches[1]
        Minor         = [int]$Matches[2]
        Patch         = [int]$Matches[3]
        IsPreRelease  = $isPre
        PreChannel    = if ($isPre) { [string]$Matches[4] } else { "" }
        PreNumber     = if ($isPre) { [int]$Matches[5] } else { 0 }
    }
}

function Compare-Tools3000SemVer {
    param(
        [Parameter(Mandatory = $true)]$Left,
        [Parameter(Mandatory = $true)]$Right
    )
    foreach ($field in @("Major", "Minor", "Patch")) {
        if ($Left.$field -ne $Right.$field) {
            return [Math]::Sign($Left.$field - $Right.$field)
        }
    }
    if (-not $Left.IsPreRelease -and -not $Right.IsPreRelease) { return 0 }
    if (-not $Left.IsPreRelease -and $Right.IsPreRelease) { return 1 }
    if ($Left.IsPreRelease -and -not $Right.IsPreRelease) { return -1 }
    $rank = @{ alpha = 1; beta = 2; rc = 3 }
    $lr = $rank[$Left.PreChannel]
    $rr = $rank[$Right.PreChannel]
    if ($lr -ne $rr) { return [Math]::Sign($lr - $rr) }
    return [Math]::Sign($Left.PreNumber - $Right.PreNumber)
}

function Resolve-StageTargetVersion {
    param(
        [Parameter(Mandatory = $true)][string]$CurrentVersion,
        [ValidateSet("Patch", "Minor", "Major")]
        [string]$Bump = "Patch",
        [string]$ExplicitVersion = "",
        [string]$LatestGitTag = "",
        [bool]$ExplicitBumpProvided = $false,
        [bool]$CurrentTagAlreadyExists = $false,
        [bool]$PreRelease = $false,
        [ValidateSet("alpha", "beta", "rc")]
        [string]$PreReleaseChannel = "beta"
    )

    $curParsed = Parse-Tools3000SemVer -VersionText $CurrentVersion
    if ($null -eq $curParsed) {
        throw "当前 VERSION 格式不合规: $CurrentVersion"
    }
    $major = $curParsed.Major
    $minor = $curParsed.Minor
    $patch = $curParsed.Patch

    if (-not [string]::IsNullOrWhiteSpace($ExplicitVersion)) {
        $expParsed = Parse-Tools3000SemVer -VersionText $ExplicitVersion
        if ($null -eq $expParsed) {
            throw "指定的版本号格式必须为 X.Y.Z 或 X.Y.Z-(alpha|beta|rc).N，当前值: $ExplicitVersion"
        }
        if ($PreRelease -and -not $expParsed.IsPreRelease) {
            throw "已启用 -PreRelease 通道，显式版本号必须包含 -(alpha|beta|rc).N 预发布后缀，当前值: $ExplicitVersion"
        }
        return [pscustomobject]@{
            TargetVersion   = $expParsed.FullVersion
            NumericCore     = $expParsed.NumericCore
            IsPreRelease    = $expParsed.IsPreRelease
            ReusedPreBumped = ($expParsed.FullVersion -eq $curParsed.FullVersion)
        }
    }

    # 若当前 VERSION 已经领先于最新已发布 Tag 且对应 Tag 尚未创建，且调用方未显式指定 -Bump，
    # 说明正在对同一待发版本返工重测（Re-Stage），直接原地复用目标版本避免跳号。
    $latestParsed = if (-not [string]::IsNullOrWhiteSpace($LatestGitTag)) { Parse-Tools3000SemVer -VersionText $LatestGitTag } else { $null }
    if (-not $ExplicitBumpProvided -and -not $CurrentTagAlreadyExists -and $null -ne $latestParsed) {
        if (($PreRelease -eq $curParsed.IsPreRelease) -and ((Compare-Tools3000SemVer -Left $curParsed -Right $latestParsed) -gt 0)) {
            return [pscustomobject]@{
                TargetVersion   = $curParsed.FullVersion
                NumericCore     = $curParsed.NumericCore
                IsPreRelease    = $curParsed.IsPreRelease
                ReusedPreBumped = $true
            }
        }
    }

    if ($PreRelease) {
        if ($curParsed.IsPreRelease -and -not $ExplicitBumpProvided -and $curParsed.PreChannel -eq $PreReleaseChannel) {
            $nextPre = $curParsed.PreNumber + 1
            $targetVer = "$major.$minor.$patch-$PreReleaseChannel.$nextPre"
            return [pscustomobject]@{
                TargetVersion   = $targetVer
                NumericCore     = "$major.$minor.$patch"
                IsPreRelease    = $true
                ReusedPreBumped = $false
            }
        }
        switch ($Bump) {
            "Major" { $major++; $minor = 0; $patch = 0 }
            "Minor" { $minor++; $patch = 0 }
            "Patch" { $patch++ }
        }
        $targetVer = "$major.$minor.$patch-$PreReleaseChannel.1"
        return [pscustomobject]@{
            TargetVersion   = $targetVer
            NumericCore     = "$major.$minor.$patch"
            IsPreRelease    = $true
            ReusedPreBumped = $false
        }
    }

    if ($curParsed.IsPreRelease -and -not $ExplicitBumpProvided) {
        # 从预发布版（如 2.0.0-rc.1）直接转正为对应稳定版 2.0.0
        $targetVer = "$major.$minor.$patch"
        return [pscustomobject]@{
            TargetVersion   = $targetVer
            NumericCore     = $targetVer
            IsPreRelease    = $false
            ReusedPreBumped = $false
        }
    }

    switch ($Bump) {
        "Major" { $major++; $minor = 0; $patch = 0 }
        "Minor" { $minor++; $patch = 0 }
        "Patch" { $patch++ }
    }
    $targetVer = "$major.$minor.$patch"
    return [pscustomobject]@{
        TargetVersion   = $targetVer
        NumericCore     = $targetVer
        IsPreRelease    = $false
        ReusedPreBumped = $false
    }
}

function Set-ReleaseNotesIntegritySection {
    param(
        [Parameter(Mandatory = $true)][string]$NotesFile,
        [Parameter(Mandatory = $true)][string]$TargetTag,
        [Parameter(Mandatory = $true)][string[]]$HashTableRows,
        [string]$TrustMode = ""
    )

    if (-not (Test-Path -LiteralPath $NotesFile -PathType Leaf) -or $HashTableRows.Count -eq 0) {
        return $false
    }

    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    $raw = [System.IO.File]::ReadAllText($NotesFile, [System.Text.Encoding]::UTF8)

    # 幂等剥离已存在的 SHA-256 / VirusTotal 校验区，防止多次运行出现重复表格（兼容 CRLF 与 LF 多空行）
    $stripped = [regex]::Replace(
        $raw,
        '(?s)(?:\r?\n)+---(?:\r?\n)+### 文件完整性校验与安全查验[\s\S]*\z',
        ''
    ).TrimEnd()

    $attestBlock = ""
    $trustFootnote = "> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 ``SBOM.spdx.json`` 软件物料清单。"
    if ($TrustMode -eq "github-attestation") {
        $attestBlock = @"

本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

``````powershell
gh attestation verify .\Tools3000-$TargetTag-Setup.exe -R yuan278501381/Tools3000
``````
"@
        $trustFootnote = "> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 ``gh attestation verify`` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 ``SBOM.spdx.json`` 软件物料清单。"
    } elseif ($TrustMode -eq "release-signing") {
        $attestBlock = @"

本版本同时具备 **公网可信代码签名 (SignPath / Azure)** 与 **GitHub SLSA Build Provenance** 双重构建溯源证明，可通过 GitHub CLI 一键核验源码构建链路：

``````powershell
gh attestation verify .\Tools3000-$TargetTag-Setup.exe -R yuan278501381/Tools3000
``````
"@
    }

    $verifySection = @"

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
$($HashTableRows -join "`n")

下载后可在 PowerShell 中快速核对本地文件哈希：

``````powershell
Get-FileHash .\Tools3000-$TargetTag-Setup.exe -Algorithm SHA256
``````$attestBlock

$trustFootnote
"@

    $updated = $stripped + "`n" + $verifySection.TrimStart("`r", "`n") + "`n"
    [System.IO.File]::WriteAllText($NotesFile, $updated, $utf8NoBom)
    return $true
}

function Write-ReleaseStageManifest {
    param(
        [Parameter(Mandatory = $true)][string]$ProjectRoot,
        [Parameter(Mandatory = $true)][string]$ManifestPath,
        [Parameter(Mandatory = $true)][string]$TargetVersion,
        [Parameter(Mandatory = $true)][string]$TargetTag,
        [Parameter(Mandatory = $true)][string]$SourceBranch,
        [Parameter(Mandatory = $true)][string]$HeadCommit,
        [Parameter(Mandatory = $true)][string]$CodeTreeHash,
        [Parameter(Mandatory = $true)][string]$SetupExeRelPath,
        [Parameter(Mandatory = $true)][string]$PortableZipRelPath,
        [Parameter(Mandatory = $true)][string]$ChecksumsRelPath,
        [string]$ChecksumSigRelPath = "",
        [Parameter(Mandatory = $true)][string[]]$BinaryRelPaths,
        [bool]$IsPreRelease = $false
    )

    $resolveAbs = {
        param([string]$RelPath)
        $abs = Join-Path $ProjectRoot ($RelPath -replace '/', '\')
        if (-not (Test-Path -LiteralPath $abs -PathType Leaf)) {
            throw "生成 Stage 凭证失败，找不到产物文件: $abs"
        }
        return $abs
    }

    $makeFileEntry = {
        param([string]$RelPath, [bool]$IncludeProductVersion = $false)
        $abs = & $resolveAbs $RelPath
        $item = Get-Item -LiteralPath $abs
        $entry = [ordered]@{
            relativePath = ($RelPath -replace '\\', '/')
            size         = [int64]$item.Length
            sha256       = (Get-FileSha256Lower -FilePath $abs)
        }
        if ($IncludeProductVersion) {
            $vi = $item.VersionInfo
            $entry["productVersion"] = [string]$vi.ProductVersion
            $entry["semVer"] = "$($vi.ProductMajorPart).$($vi.ProductMinorPart).$($vi.ProductBuildPart)"
        }
        return $entry
    }

    $binaries = @()
    foreach ($binRel in $BinaryRelPaths) {
        $binaries += (& $makeFileEntry $binRel $true)
    }

    $manifest = [ordered]@{
        schemaVersion   = $script:ReleaseStageManifestSchemaVersion
        targetVersion   = $TargetVersion
        targetTag       = $TargetTag
        isPreRelease    = $IsPreRelease
        sourceBranch    = $SourceBranch
        headCommit      = $HeadCommit
        codeTreeHash    = $CodeTreeHash
        createdAtUtc    = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ")
        signingVerified = $true
        smokeVerified   = $true
        e2eVerified     = $true
        artifacts       = [ordered]@{
            setupExe    = (& $makeFileEntry $SetupExeRelPath $false)
            portableZip = (& $makeFileEntry $PortableZipRelPath $false)
            checksums   = (& $makeFileEntry $ChecksumsRelPath $false)
        }
        binaries        = $binaries
    }
    if (-not [string]::IsNullOrWhiteSpace($ChecksumSigRelPath)) {
        $manifest.artifacts["checksumsSig"] = (& $makeFileEntry $ChecksumSigRelPath $false)
    }

    $manifestDir = Split-Path -Parent $ManifestPath
    if (-not (Test-Path -LiteralPath $manifestDir)) {
        New-Item -ItemType Directory -Path $manifestDir -Force | Out-Null
    }
    $jsonText = ($manifest | ConvertTo-Json -Depth 6) + "`n"
    $tmpPath = "$ManifestPath.tmp.$PID"
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($tmpPath, $jsonText, $utf8NoBom)
    Move-Item -LiteralPath $tmpPath -Destination $ManifestPath -Force
    return $manifest
}

function Test-ReleaseStageManifest {
    param(
        [Parameter(Mandatory = $true)][string]$ProjectRoot,
        [Parameter(Mandatory = $true)][string]$ManifestPath,
        [Parameter(Mandatory = $true)][string]$CurrentHeadCommit,
        [Parameter(Mandatory = $true)][string]$CurrentTreeHash,
        [Parameter(Mandatory = $true)][string]$CurrentVersion,
        [Parameter(Mandatory = $true)][bool]$MainIsAncestorOfHead,
        [bool]$RequireChecksumSig = $false
    )

    $fail = {
        param([string]$Reason)
        return [pscustomobject]@{
            Valid    = $false
            Reason   = $Reason
            Manifest = $null
        }
    }

    if (-not (Test-Path -LiteralPath $ManifestPath -PathType Leaf)) {
        return (& $fail "找不到暂存发布凭证 ($ManifestPath)，请先运行 pwsh scripts/release.ps1 -StageOnly")
    }

    $manifest = $null
    try {
        $manifest = Get-Content -LiteralPath $ManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    } catch {
        return (& $fail "暂存发布凭证 JSON 损坏，无法解析: $($_.Exception.Message)")
    }

    if ($null -eq $manifest -or [int]$manifest.schemaVersion -ne $script:ReleaseStageManifestSchemaVersion) {
        return (& $fail "暂存发布凭证 schemaVersion 不匹配（期望 $($script:ReleaseStageManifestSchemaVersion)），请重新执行 -StageOnly")
    }

    $manifestParsed = Parse-Tools3000SemVer -VersionText ([string]$manifest.targetVersion)
    if ($null -eq $manifestParsed -or [string]$manifest.targetTag -ne "v$($manifestParsed.FullVersion)") {
        return (& $fail "暂存发布凭证版本号字段异常: $($manifest.targetVersion) / $($manifest.targetTag)")
    }
    $manifestIsPreRelease = $manifestParsed.IsPreRelease -or ([bool]$manifest.isPreRelease)

    if ([string]$manifest.targetVersion -ne $CurrentVersion) {
        return (& $fail "当前 VERSION ($CurrentVersion) 与暂存发布凭证目标版本 ($($manifest.targetVersion)) 不一致，禁止晋升")
    }

    if ([string]$manifest.headCommit -ne $CurrentHeadCommit) {
        return (& $fail "检测到暂存构建后产生了新的提交或切换了分支 (HEAD=$CurrentHeadCommit, manifest=$($manifest.headCommit))，请重新执行 -StageOnly")
    }

    if ([string]$manifest.codeTreeHash -ne $CurrentTreeHash) {
        return (& $fail "检测到源码树哈希与暂存构建时不一致 (tree=$CurrentTreeHash, manifest=$($manifest.codeTreeHash))，禁止晋升")
    }

    if (-not $manifestIsPreRelease -and -not $MainIsAncestorOfHead) {
        return (& $fail "检测到 main 分支已领先于当前暂存提交，直接合并将改变已验证的源码树；请先 rebase/merge main 并重新执行 -StageOnly")
    }

    if (-not $manifest.signingVerified -or -not $manifest.smokeVerified -or -not $manifest.e2eVerified) {
        return (& $fail "暂存发布凭证未包含完整的签名、实机冒烟与 E2E 门禁通过标记，禁止晋升")
    }

    # 校验全部发布资产（安装包、便携包、SHA256SUMS.txt 以及可选/必需的 SHA256SUMS.txt.sig）的物理存在、字节大小与 SHA-256
    $artifactSlots = @("setupExe", "portableZip", "checksums")
    $hasChecksumSigSlot = ($null -ne $manifest.artifacts) -and ($null -ne $manifest.artifacts.PSObject.Properties["checksumsSig"]) -and ($null -ne $manifest.artifacts.checksumsSig)
    if ($hasChecksumSigSlot -or $RequireChecksumSig) {
        $artifactSlots += "checksumsSig"
    }
    foreach ($slotName in $artifactSlots) {
        $entry = $manifest.artifacts.$slotName
        if ($null -eq $entry -or [string]::IsNullOrWhiteSpace($entry.relativePath)) {
            return (& $fail "暂存发布凭证缺少必需资产声明: artifacts.$slotName")
        }
        $abs = Join-Path $ProjectRoot ($entry.relativePath -replace '/', '\')
        if (-not (Test-Path -LiteralPath $abs -PathType Leaf)) {
            return (& $fail "暂存发布资产已丢失: $($entry.relativePath)")
        }
        $item = Get-Item -LiteralPath $abs
        if ([int64]$item.Length -ne [int64]$entry.size) {
            return (& $fail "暂存发布资产字节大小被篡改: $($entry.relativePath) (实际=$($item.Length), 期望=$($entry.size))")
        }
        $actualHash = Get-FileSha256Lower -FilePath $abs
        if ($actualHash -ne ([string]$entry.sha256).ToLowerInvariant()) {
            return (& $fail "暂存发布资产 SHA-256 校验失败: $($entry.relativePath) (实际=$actualHash, 期望=$($entry.sha256))")
        }
    }

    # 核对 SHA256SUMS.txt 文本内容与 Setup.exe / Portable.zip 真实哈希一致
    $checksumsAbs = Join-Path $ProjectRoot ($manifest.artifacts.checksums.relativePath -replace '/', '\')
    $checksumsRaw = Get-Content -LiteralPath $checksumsAbs -Raw -Encoding UTF8
    foreach ($slotName in @("setupExe", "portableZip")) {
        $entry = $manifest.artifacts.$slotName
        $leafName = Split-Path -Leaf ($entry.relativePath -replace '/', '\')
        $expectedLine = "$([string]$entry.sha256)  $leafName"
        if ($checksumsRaw -notmatch [regex]::Escape($expectedLine)) {
            return (& $fail "SHA256SUMS.txt 与暂存资产哈希记录不一致（缺少 $expectedLine）")
        }
    }

    # 校验 deploy_dist 核心二进制哈希，保证随后的 sign-artifacts / verify-version 校验对象与暂存期 100% 一致
    if ($null -eq $manifest.binaries -or @($manifest.binaries).Count -eq 0) {
        return (& $fail "暂存发布凭证缺少核心二进制清单")
    }
    foreach ($binEntry in @($manifest.binaries)) {
        $abs = Join-Path $ProjectRoot ($binEntry.relativePath -replace '/', '\')
        if (-not (Test-Path -LiteralPath $abs -PathType Leaf)) {
            return (& $fail "暂存核心二进制已丢失: $($binEntry.relativePath)")
        }
        $item = Get-Item -LiteralPath $abs
        if ([int64]$item.Length -ne [int64]$binEntry.size) {
            return (& $fail "暂存核心二进制大小变化: $($binEntry.relativePath)")
        }
        $actualHash = Get-FileSha256Lower -FilePath $abs
        if ($actualHash -ne ([string]$binEntry.sha256).ToLowerInvariant()) {
            return (& $fail "暂存核心二进制 SHA-256 校验失败: $($binEntry.relativePath)")
        }
    }

    return [pscustomobject]@{
        Valid    = $true
        Reason   = ""
        Manifest = $manifest
    }
}
