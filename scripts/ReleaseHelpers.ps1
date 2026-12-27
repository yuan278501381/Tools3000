# ─────────────────────────────────────────────────────────────────────────────
# ReleaseHelpers.ps1 — Tools3000 跨本地预发与云端流水线的纯净发布辅助函数集 (SSOT)
#
# 职责边界（纯函数 / 零状态 / 无本地晋升逻辑）：
#   1. Git TLS/代理 CA 严格校验参数自适应（检测到 GIT_SSL_CAINFO 时自动切换 OpenSSL 后端，绝不禁用 SSL 验证）；
#   2. SemVer 稳定版与 Pre-release（alpha/beta/rc）版本解析、比较与零跳号目标版本决策；
#   3. Release Notes SHA-256 / VirusTotal / SLSA 溯源查验表的 100% 幂等写入（供 GitHub Actions 云发版流水线复用）。
#
# 安全铁律：
#   - 正式版（Stable）GitHub Release 仅允许由 `.github/workflows/release.yml` 云端流水线发布
#     （确保 100% 产出 Ed25519 SHA256SUMS.txt.sig 与官方 SLSA Build Provenance）；
#   - 已彻底移除历史本地 `-Promote` 密码学晋升与 `release_stage_manifest.json` 机制。
# ─────────────────────────────────────────────────────────────────────────────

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

本版本全部纯 Rust 2024 资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

``````powershell
gh attestation verify .\Tools3000-$TargetTag-Setup.exe -R yuan278501381/Tools3000
``````
"@
        $trustFootnote = "> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名与 ``uiAccess=""true""`` 信任清单）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 ``gh attestation verify`` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」。"
    } elseif ($TrustMode -eq "release-signing") {
        $attestBlock = @"

本版本同时具备 **公网可信代码签名 (SignPath / Azure，安装版启用 uiAccess="true")** 与 **GitHub SLSA Build Provenance** 双重构建溯源证明，可通过 GitHub CLI 一键核验源码构建链路：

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
