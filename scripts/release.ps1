<#
.SYNOPSIS
    Tools3000 世界级全自动发版流水线 (DevOps Master Release Pipeline)
.DESCRIPTION
    一键完成：版本自增 +1 -> 提交 Release 说明 -> 非快进合并至 main -> 全量编译与生命周期端到端门禁 ->
    EXE 版本强校验 -> 资产打包与 SHA256 校验 -> Git 打 Tag 与全量推送 -> GitHub Release 官方发布 ->
    遵循 Trunk-Based 规范自动清理已合并的短期语义分支并停留于干净 main（或切入显式指定的下一专题分支）。
.EXAMPLE
    pwsh scripts/release.ps1                      # 默认补丁版本自增 +1 并一次性正式发版
    pwsh scripts/release.ps1 -StageOnly -Install  # Build Once：预标目标版本单次构建+签名+冒烟+E2E，并安装本机实测（不改 main/不推远端）
    pwsh scripts/release.ps1 -Promote             # Promote Artifact：实测通过后 10 秒零重编、密码学验真直接晋升正式发布
    pwsh scripts/release.ps1 -Bump Minor          # 次版本自增 +1 (如 1.0.0 -> 1.1.0)
    pwsh scripts/release.ps1 -Version 1.0.1       # 显式指定目标版本
#>
param(
    [ValidateSet("Patch", "Minor", "Major")]
    [string]$Bump = "Patch",
    [string]$Version = "",
    [Alias("Title")]
    [string]$ReleaseTitle = "",
    [string]$NextFeatureBranch = "",
    [switch]$StageOnly = $false,             # Build Once 暂存预发模式：在当前分支完成单次构建/签名/冒烟/E2E 并落盘密码学凭证，不触碰 main/Tag/GitHub
    [switch]$Promote = $false,               # Promote Artifact 零重编晋升模式：校验暂存凭证后 0 编译/0 重测，10 秒直接晋升正式发布
    [switch]$Install = $false,               # 构建或晋升完成后自动静默安装至本机供实测或本地同步
    [switch]$KeepSourceBranch = $false,      # 保留已合并的源专题分支（默认按 Trunk-Based 规范发版后自动清理）
    [switch]$LocalOnly = $false,             # 仅本地演练发版 (不推送到远端 Git，不发布 GitHub Release)
    [switch]$SkipGitHubPublish = $false,     # 推送 Git 标签但跳过 GitHub Release 网页发布
    [switch]$CleanBuild = $false,            # 强制清理 build/ 并清空第三方 DLL 签名缓存执行全量冷编译
    [switch]$NoTestCache = $false,           # 强制忽略 CAT-TIA 测试通过凭证，执行全量冷复验
    [switch]$PreRelease = $false,            # 发布 GitHub Pre-release 测试版（不合入 main、不更新 Scoop/Winget 与官网稳定直链、不标 latest）
    [ValidateSet("alpha", "beta", "rc")]
    [string]$PreReleaseChannel = "beta"      # Pre-release 预发布通道前缀（默认 beta -> X.Y.Z-beta.N）
)

$ErrorActionPreference = "Stop"
$ReleaseStopwatch = [System.Diagnostics.Stopwatch]::StartNew()
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
$ScriptDir = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Definition)
if (-not $ScriptDir) { $ScriptDir = (Get-Location).Path }
Set-Location $ScriptDir

if ($StageOnly -and $Promote) {
    throw "参数冲突：-StageOnly 与 -Promote 不可同时指定。请先运行 -StageOnly 预发构建，实测通过后再运行 -Promote 零重编晋升。"
}
if ($Promote -and $CleanBuild) {
    throw "参数冲突：-Promote 为零重编晋升模式，不可与 -CleanBuild 联用；如需冷编请运行 -StageOnly -CleanBuild。"
}

. (Join-Path $PSScriptRoot "ReleaseArtifacts.ps1")
. (Join-Path $PSScriptRoot "ReleasePromotion.ps1")
. (Join-Path $PSScriptRoot "WorkspaceLock.ps1")

$GitNetArgs = @(Get-GitNetworkExtraArgs)
$PipelineLock = Enter-WorkspacePipelineLock -ProjectRoot $ScriptDir -OwnerName "release.ps1"
$UseNoTestCache = $NoTestCache -or $CleanBuild
try {

Write-Host "=======================================================" -ForegroundColor Cyan
$ModeLabel = if ($StageOnly) { "Build-Once 预发暂存 (-StageOnly)" } elseif ($Promote) { "Promote Artifact 零重编晋升 (-Promote)" } else { "一键全自动正式发版" }
Write-Host " [INFO] Tools3000 DevOps 发版总控流水线 | 模式: $ModeLabel" -ForegroundColor Cyan
Write-Host "=======================================================" -ForegroundColor Cyan

# 1. 检查 Git 工作树与分支状态
$CurrentBranch = (git branch --show-current).Trim()
if ($LASTEXITCODE -ne 0) { throw "无法读取当前 Git 分支，退出码: $LASTEXITCODE" }
if ([string]::IsNullOrWhiteSpace($CurrentBranch)) {
    throw "无法获取当前 Git 分支，请检查 Git 环境！"
}
$OriginalBranch = $CurrentBranch

$DirtyFiles = @(git status --porcelain --untracked-files=all)
if ($LASTEXITCODE -ne 0) { throw "无法读取 Git 工作树状态，退出码: $LASTEXITCODE" }
if ($DirtyFiles.Count -gt 0) {
    Write-Host "[ERROR] 检测到工作区有未提交的改动，请先提交或暂存：" -ForegroundColor Red
    $DirtyFiles | ForEach-Object { Write-Host "  $_" -ForegroundColor Yellow }
    throw "发版流水线要求干净的工作区！"
}

# ── 模式分流：-Promote 零重编密码学晋升通道 vs 标准/StageOnly 构建通道 ──────────────
$VersionFile = Join-Path $ScriptDir "VERSION"
if (-not (Test-Path -LiteralPath $VersionFile)) {
    throw "缺少版本单一事实源: $VersionFile"
}
$CurrentVersion = (Get-Content -LiteralPath $VersionFile -Raw).Trim()
$ReleaseDir = Join-Path $ScriptDir "release_assets"
$StageManifestPath = Join-Path $ReleaseDir "release_stage_manifest.json"
$HashTableRows = @()

if ($Promote) {
    Write-Host "[PROMOTE] 正在执行 Build-Once 密码学防篡改核验 (0 编译 · 0 重测)..." -ForegroundColor Cyan
    $HeadCommitNow = (git rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0) { throw "无法读取当前 HEAD 提交哈希！" }
    $TreeHashNow = (git rev-parse 'HEAD^{tree}').Trim()
    if ($LASTEXITCODE -ne 0) { throw "无法读取当前源码树哈希！" }

    $MainIsAncestor = $true
    if ($OriginalBranch -ne "main") {
        git merge-base --is-ancestor main HEAD 2>$null
        $MainIsAncestor = ($LASTEXITCODE -eq 0)
    }

    $StageCheck = Test-ReleaseStageManifest `
        -ProjectRoot $ScriptDir `
        -ManifestPath $StageManifestPath `
        -CurrentHeadCommit $HeadCommitNow `
        -CurrentTreeHash $TreeHashNow `
        -CurrentVersion $CurrentVersion `
        -MainIsAncestorOfHead $MainIsAncestor
    if (-not $StageCheck.Valid) {
        throw "晋升验真被 Fail-Closed 门禁拒绝：$($StageCheck.Reason)"
    }

    $StagedManifest = $StageCheck.Manifest
    $TargetVersion = [string]$StagedManifest.targetVersion
    $TargetTag = [string]$StagedManifest.targetTag
    $IsPreRelease = $PreRelease -or ([bool]$StagedManifest.isPreRelease) -or ($TargetVersion -match '-(alpha|beta|rc)\.\d+$')
    if ($IsPreRelease -and $OriginalBranch -eq "main") {
        throw "安全拦截：严禁在 main 稳定主干直接晋升 Pre-release ($TargetTag)，请切换至 next 或独立重构分支。"
    }
    $NotesFile = Join-Path $ScriptDir "docs\RELEASE_NOTES_$TargetTag.md"
    if (-not (Test-Path -LiteralPath $NotesFile -PathType Leaf)) {
        throw "晋升失败：找不到对应版本的发布说明文件 ($NotesFile)"
    }
    $TargetSetup = Join-Path $ScriptDir ($StagedManifest.artifacts.setupExe.relativePath -replace '/', '\')
    $TargetZip = Join-Path $ScriptDir ($StagedManifest.artifacts.portableZip.relativePath -replace '/', '\')
    $ChecksumFile = Join-Path $ScriptDir ($StagedManifest.artifacts.checksums.relativePath -replace '/', '\')
    $ExpectedSetupExe = $TargetSetup
    $ExpectedPortableZip = $TargetZip

    # 实时复验外层安装包与全部 deploy_dist 二进制的 Authenticode 签名及 ProductVersion（绝不盲信陈旧标记）
    $SignedReleaseInputs = @(
        $TargetSetup
    ) + @(Get-ChildItem "deploy_dist" -Include "*.exe", "*.dll" -Recurse -File | Select-Object -ExpandProperty FullName)
    & (Join-Path $ScriptDir "scripts\sign-artifacts.ps1") `
        -Paths $SignedReleaseInputs -VerifyOnly -Required
    if ($LASTEXITCODE -ne 0) {
        throw "晋升前实时 Authenticode 签名校验失败！"
    }
    & pwsh -File (Join-Path $ScriptDir "scripts\verify-version.ps1") -Tag $TargetTag -RequireBinary
    if ($LASTEXITCODE -ne 0) {
        throw "晋升前版本号单一事实源与二进制强校验 (verify-version.ps1) 失败！"
    }

    foreach ($slotName in @("setupExe", "portableZip")) {
        $entry = $StagedManifest.artifacts.$slotName
        $leafName = Split-Path -Leaf ($entry.relativePath -replace '/', '\')
        $h = ([string]$entry.sha256).ToLowerInvariant()
        $HashTableRows += "| ``$leafName`` | ``$h`` | [VirusTotal 查验](https://www.virustotal.com/gui/file/$h) |"
    }
    Write-Host "[OK] 密码学晋升验真 100% 通过：源码树 ($($TreeHashNow.Substring(0,12)))、资产 SHA-256、签名与 ProductVersion=$TargetVersion 比特级一致！" -ForegroundColor Green

    if ($IsPreRelease) {
        Write-Host "[PRERELEASE] Pre-release 测试版零污染晋升：停留在当前演进分支 ($OriginalBranch)，严禁合并至 main 稳定主干" -ForegroundColor Yellow
    } elseif ($OriginalBranch -ne "main") {
        Write-Host "[GIT] 切换至 main 分支并执行 --no-ff 显式合并（零重编晋升）..." -ForegroundColor Cyan
        git checkout main
        if ($LASTEXITCODE -ne 0) { throw "切换至 main 分支失败！" }
        git merge --no-ff $OriginalBranch -m "merge($OriginalBranch): 合并 $OriginalBranch 分支至 main 分支，发布 $TargetTag 正式版"
        if ($LASTEXITCODE -ne 0) { throw "合并至 main 分支失败！" }

        $MergedTreeHash = (git rev-parse 'HEAD^{tree}').Trim()
        if ($MergedTreeHash -ne $TreeHashNow) {
            throw "安全中止：合并后 main 源码树 ($MergedTreeHash) 与已实测暂存树 ($TreeHashNow) 不一致！禁止跳过编译直接发布。"
        }
        Write-Host "[OK] main 分支合并完成且源码树与已实测构建比特级 100% 一致" -ForegroundColor Green
    }
} else {
# 1.5 Stage A (Verify-Before-Bump): 在修改 VERSION 与污染 Git 历史之前先完成前置业务验证并签发版本无关凭证
#     -CleanBuild 时跳过 Stage A（交由 Stage B deploy.ps1 -CleanBuild 执行一次性全量冷跑）；
#     -NoTestCache 时先清空历史旧凭证再执行 Stage A，使 Stage B 精准复用 Stage A 刚签发的新鲜凭证，全链路每个单元严格只跑 1 次！
$CatTiaEngine = Join-Path $ScriptDir "scripts\cat-tia\engine.mjs"
$StageAPrunedCache = $false
if (-not $CleanBuild -and (Test-Path -LiteralPath $CatTiaEngine -PathType Leaf) -and (Get-Command "node" -ErrorAction SilentlyContinue)) {
    if ($NoTestCache) {
        Write-Host "[STAGE-A] 已指定 -NoTestCache，清空旧测试凭证以保证本轮全量新鲜实测且零重复..." -ForegroundColor Yellow
        & node $CatTiaEngine --root $ScriptDir --mode prune --all
        if ($LASTEXITCODE -ne 0) { throw "清理旧测试凭证失败！" }
        $StageAPrunedCache = $true
    }
    Write-Host "[STAGE-A] 执行发版前置业务验证 (Verify-Before-Bump · CAT-TIA 凭证复用与签发)..." -ForegroundColor Cyan
    $StageAScope = "rust,gates"
    $StageAArgs = @(
        $CatTiaEngine,
        "--root", $ScriptDir,
        "--mode", "release",
        "--scope", $StageAScope,
        "--arch", "x64",
        "--config", "Release"
    )
    & node @StageAArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Stage A 发版前置业务验证失败！已安全中止，未修改 VERSION 或提交记录。"
    }
    Write-Host "[OK] Stage A 前置业务验证通过（版本无关凭证已落盘，Stage B 将零重复复用）" -ForegroundColor Green
}

# 2. 版本计算与唯一事实源更新（智能支持 Re-Stage 与 Pre-release 测试版通道）
$RequestedPreRelease = $PreRelease -or ($Version -match '-(alpha|beta|rc)\.\d+$')
if ($RequestedPreRelease -and $OriginalBranch -eq "main") {
    throw "安全拦截：严禁在 main 稳定主干直接发布 Pre-release 测试版！请切换至 next 或专题重构分支后再执行。"
}
$LatestTagRegex = if ($RequestedPreRelease) { '^v\d+\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?$' } else { '^v\d+\.\d+\.\d+$' }
$LatestGitTag = @(git tag --sort=-v:refname 2>$null | Where-Object { $_ -match $LatestTagRegex } | Select-Object -First 1)
$LatestTagStr = if ($LatestGitTag.Count -gt 0) { [string]$LatestGitTag[0] } else { "" }
$CurrentTagExists = (@(git tag --list "v$CurrentVersion" 2>$null).Count -gt 0)
$VerDecision = Resolve-StageTargetVersion `
    -CurrentVersion $CurrentVersion `
    -Bump $Bump `
    -ExplicitVersion $Version `
    -LatestGitTag $LatestTagStr `
    -ExplicitBumpProvided ($PSBoundParameters.ContainsKey("Bump")) `
    -CurrentTagAlreadyExists $CurrentTagExists `
    -PreRelease $RequestedPreRelease `
    -PreReleaseChannel $PreReleaseChannel
$TargetVersion = $VerDecision.TargetVersion
$TargetNumericCore = $VerDecision.NumericCore
$IsPreRelease = [bool]$VerDecision.IsPreRelease
$TargetTag = "v$TargetVersion"
Write-Host "[INFO] 当前版本: v$CurrentVersion (通道: $(if ($IsPreRelease) { 'Pre-release 测试版' } else { 'Stable 正式版' }), 最新匹配标签: $(if ($LatestTagStr) { $LatestTagStr } else { '无' }))" -ForegroundColor Yellow
if ($VerDecision.ReusedPreBumped) {
    Write-Host "[INFO] 检测到预升目标版本 $TargetTag 尚未发布，原地复用目标版本号（零跳号 Re-Stage）" -ForegroundColor Green
} else {
    Write-Host "[INFO] 发行版本: $TargetTag (版本号: $TargetVersion)" -ForegroundColor Green
}

function Generate-UserCentricReleaseNotes {
    param(
        [string]$BaseBranch = "main",
        [string]$CurrentBranch = "dev",
        [string]$TargetTag = "v1.0.0"
    )

    $features = [System.Collections.Generic.List[string]]::new()
    $fixes = [System.Collections.Generic.List[string]]::new()
    $improvements = [System.Collections.Generic.List[string]]::new()
    $technologies = [System.Collections.Generic.List[string]]::new()

    # 提取当前分支与主分支之间的真实差异提交
    $diffCommits = @(git log "$BaseBranch..$CurrentBranch" --no-merges --pretty=format:"%H")
    if ($LASTEXITCODE -ne 0) { throw "无法读取 $BaseBranch..$CurrentBranch 的提交记录" }
    foreach ($commitHash in $diffCommits) {
        if ([string]::IsNullOrWhiteSpace($commitHash)) { continue }
        $commitMsg = (git log -n 1 --pretty=format:"%B" $commitHash) -join "`n"
        if ($LASTEXITCODE -ne 0) { throw "无法读取提交信息: $commitHash" }
        if ([string]::IsNullOrWhiteSpace($commitMsg)) { continue }

        $lines = $commitMsg -split '\r?\n'
        $subj = $lines[0].Trim()

        # 忽略发布自增与合并元数据提交
        if ($subj -match '^chore\(release\):' -or $subj -match '^merge\(') {
            continue
        }

        # 尝试提取 "[业务角度]" 中针对用户体感的描述清单
        $bizItems = [System.Collections.Generic.List[string]]::new()
        if ($commitMsg -match '(?s)(?:\[业务角度\]|\uD83D\uDCBC\s*业务角度)[：:]?\s*(.*?)(?=(?:\r?\n\s*(?:\[技术角度\]|\uD83D\uDD27|\uD83D\uDCBB|\u2699|##)|\z))') {
            $bizBlock = $Matches[1].Trim()
            $bizLines = $bizBlock -split '\r?\n'
            foreach ($bLine in $bizLines) {
                $trimmed = $bLine.Trim()
                if ($trimmed.StartsWith('-') -or $trimmed.StartsWith('*')) {
                    $item = $trimmed.Substring(1).Trim()
                    if ($item.EndsWith(';') -or $item.EndsWith('；')) {
                        $item = $item.Substring(0, $item.Length - 1)
                    }
                    if (-not [string]::IsNullOrWhiteSpace($item)) {
                        $bizItems.Add($item)
                    }
                }
            }
        }

        # 尝试提取 "[技术角度]" 中架构与底层实现的描述清单
        if ($commitMsg -match '(?s)(?:\[技术角度\]|\uD83D\uDD27\s*技术角度)[：:]?\s*(.*?)(?=(?:\r?\n\s*(?:\[业务角度\]|\uD83D\uDCBC|\uD83D\uDCBB|\u2699|##)|\z))') {
            $techBlock = $Matches[1].Trim()
            $techLines = $techBlock -split '\r?\n'
            foreach ($tLine in $techLines) {
                $trimmed = $tLine.Trim()
                if ($trimmed.StartsWith('-') -or $trimmed.StartsWith('*')) {
                    $item = $trimmed.Substring(1).Trim()
                    if ($item.EndsWith(';') -or $item.EndsWith('；')) {
                        $item = $item.Substring(0, $item.Length - 1)
                    }
                    if (-not [string]::IsNullOrWhiteSpace($item)) {
                        if (-not $technologies.Contains($item)) {
                            $technologies.Add($item)
                        }
                    }
                }
            }
        }

        # 按照用户体感类型归类
        if ($subj -match '^feat(\(.*\))?:') {
            if ($bizItems.Count -gt 0) {
                $bizItems | ForEach-Object { if (-not $features.Contains($_)) { $features.Add($_) } }
            } else {
                $clean = ($subj -replace '^feat(\(.*\))?:\s*', '').Trim()
                if (-not $features.Contains($clean)) { $features.Add($clean) }
            }
        } elseif ($subj -match '^fix(\(.*\))?:') {
            if ($bizItems.Count -gt 0) {
                $bizItems | ForEach-Object { if (-not $fixes.Contains($_)) { $fixes.Add($_) } }
            } else {
                $clean = ($subj -replace '^fix(\(.*\))?:\s*', '').Trim()
                if (-not $fixes.Contains($clean)) { $fixes.Add($clean) }
            }
        } else {
            if ($bizItems.Count -gt 0) {
                $bizItems | ForEach-Object { if (-not $improvements.Contains($_)) { $improvements.Add($_) } }
            } else {
                $clean = ($subj -replace '^[a-zA-Z]+(\(.*\))?:\s*', '').Trim()
                if (-not $improvements.Contains($clean)) { $improvements.Add($clean) }
            }
        }
    }

    $sb = [System.Text.StringBuilder]::new()
    $sb.AppendLine("# Tools3000 $TargetTag 官方正式版发布说明") | Out-Null
    $sb.AppendLine() | Out-Null
    $sb.AppendLine("欢迎使用 **Tools3000 $TargetTag** 官方正式版。以下为本次版本的核心功能演进、问题修复与底层架构改进摘要。") | Out-Null
    $sb.AppendLine() | Out-Null
    $sb.AppendLine("---") | Out-Null
    $sb.AppendLine() | Out-Null
    $sb.AppendLine("## 本次重点更新与体验改进") | Out-Null
    $sb.AppendLine() | Out-Null

    if ($features.Count -gt 0) {
        $sb.AppendLine("### 业务与功能体验进化 (用户视角)") | Out-Null
        foreach ($f in $features) {
            $sb.AppendLine("- $f") | Out-Null
        }
        $sb.AppendLine() | Out-Null
    }

    if ($fixes.Count -gt 0) {
        $sb.AppendLine("### 痛点修复与体验优化") | Out-Null
        foreach ($fx in $fixes) {
            $sb.AppendLine("- $fx") | Out-Null
        }
        $sb.AppendLine() | Out-Null
    }

    if ($technologies.Count -gt 0) {
        $sb.AppendLine("### 架构演进与技术重构 (底层实现)") | Out-Null
        foreach ($tech in $technologies) {
            $sb.AppendLine("- $tech") | Out-Null
        }
        $sb.AppendLine() | Out-Null
    }

    if ($improvements.Count -gt 0) {
        $sb.AppendLine("### 稳定性与底层演进") | Out-Null
        foreach ($imp in $improvements) {
            $sb.AppendLine("- $imp") | Out-Null
        }
        $sb.AppendLine() | Out-Null
    }

    if ($features.Count -eq 0 -and $fixes.Count -eq 0 -and $improvements.Count -eq 0) {
        $sb.AppendLine("### 1. 核心功能演进与体验提升") | Out-Null
        $sb.AppendLine("- 优化日常使用体感与操作响应速度；") | Out-Null
        $sb.AppendLine("- 修复已知使用问题与边缘交互缺陷。") | Out-Null
        $sb.AppendLine() | Out-Null
        $sb.AppendLine("### 2. 系统稳定性与架构加固") | Out-Null
        $sb.AppendLine("- 全模块生命周期与防死锁端到端保障；") | Out-Null
        $sb.AppendLine("- 跨系统（Windows 10/11/Server 2025）通用圆角与纯净渲染支持。") | Out-Null
        $sb.AppendLine() | Out-Null
    }

    return $sb.ToString()
}

# 3. 智能提炼 Git 差异并生成以用户体感为核心的 Release Notes
$NotesFile = Join-Path $ScriptDir "docs\RELEASE_NOTES_$TargetTag.md"
if (-not (Test-Path $NotesFile)) {
    Write-Host "[INFO] 正在分析与主分支的差异，智能生成用户体感 Release Notes: $NotesFile..." -ForegroundColor Cyan
    $GeneratedNotes = Generate-UserCentricReleaseNotes -BaseBranch "main" -CurrentBranch $CurrentBranch -TargetTag $TargetTag
    $GeneratedNotes | Set-Content -Path $NotesFile -Encoding utf8
    Write-Host "[OK] Release Notes 已智能生成！预览如下：" -ForegroundColor Green
    Write-Host "-------------------------------------------------------" -ForegroundColor Gray
    Write-Host $GeneratedNotes -ForegroundColor Gray
    Write-Host "-------------------------------------------------------" -ForegroundColor Gray
} else {
    Write-Host "[INFO] 使用已存在的 Release Notes: $NotesFile" -ForegroundColor Cyan
}

# 4. 更新 VERSION 单一事实源，并幂等同步更新 Rust 原生模块版本元数据（内容未变则不重写，保护增量构建时间戳）
if ($CurrentVersion -ne $TargetVersion) {
    Set-Content -Path $VersionFile -Value $TargetVersion -NoNewline -Encoding utf8
}
Write-Host "[OK] VERSION 已更新为: $TargetVersion" -ForegroundColor Green

$TargetParsedSemVer = Parse-Tools3000SemVer -VersionText $TargetVersion
if ($null -eq $TargetParsedSemVer) {
    throw "目标版本号格式不合规: $TargetVersion"
}
$TargetMajor = $TargetParsedSemVer.Major
$TargetMinor = $TargetParsedSemVer.Minor
$TargetPatch = $TargetParsedSemVer.Patch
$TargetNumericCore = $TargetParsedSemVer.NumericCore
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Write-TextIfChanged {
    param([string]$Path, [string]$Original, [string]$Updated, [System.Text.Encoding]$Encoding)
    if ($Updated -cne $Original) {
        [System.IO.File]::WriteAllText($Path, $Updated, $Encoding)
    }
}

# 同步更新 Rust Picasa 看图器版本号（Cargo.toml / Cargo.lock / viewer.rc / viewer.manifest）
$ViewerCargoTomlPath = Join-Path $ScriptDir "src\viewer\Cargo.toml"
if (Test-Path -LiteralPath $ViewerCargoTomlPath) {
    $cargoRaw = [System.IO.File]::ReadAllText($ViewerCargoTomlPath, [System.Text.Encoding]::UTF8)
    $cargoUpdated = [regex]::Replace(
        $cargoRaw,
        '(?ms)(^\[package\][^\[]*?^version\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    if ($cargoUpdated -eq $cargoRaw -and $cargoRaw -notmatch "(?m)^version\s*=\s*`"$([regex]::Escape($TargetVersion))`"") {
        throw "无法在 src/viewer/Cargo.toml 中定位 [package] version 字段！"
    }
    Write-TextIfChanged -Path $ViewerCargoTomlPath -Original $cargoRaw -Updated $cargoUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/viewer/Cargo.toml version 已同步为: $TargetVersion" -ForegroundColor Green
}

$ViewerCargoLockPath = Join-Path $ScriptDir "src\viewer\Cargo.lock"
if (Test-Path -LiteralPath $ViewerCargoLockPath) {
    $cargoLockRaw = [System.IO.File]::ReadAllText($ViewerCargoLockPath, [System.Text.Encoding]::UTF8)
    $cargoLockUpdated = [regex]::Replace(
        $cargoLockRaw,
        '(?ms)(name\s*=\s*"tools3000_picasa_viewer"\r?\nversion\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    Write-TextIfChanged -Path $ViewerCargoLockPath -Original $cargoLockRaw -Updated $cargoLockUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/viewer/Cargo.lock 主包 version 已同步为: $TargetVersion" -ForegroundColor Green
}

$ViewerRcPath = Join-Path $ScriptDir "src\viewer\viewer.rc"
if (Test-Path -LiteralPath $ViewerRcPath) {
    $rcRaw = [System.IO.File]::ReadAllText($ViewerRcPath, [System.Text.Encoding]::UTF8)
    $rcUpdated = $rcRaw
    $rcUpdated = [regex]::Replace($rcUpdated, '(?m)(^\s*FILEVERSION\s+)\d+,\d+,\d+,\d+', "`${1}$TargetMajor,$TargetMinor,$TargetPatch,0")
    $rcUpdated = [regex]::Replace($rcUpdated, '(?m)(^\s*PRODUCTVERSION\s+)\d+,\d+,\d+,\d+', "`${1}$TargetMajor,$TargetMinor,$TargetPatch,0")
    $rcUpdated = [regex]::Replace($rcUpdated, '(VALUE\s+"FileVersion"\s*,\s*")[^"]+(")', "`${1}$TargetNumericCore.0`${2}")
    $rcUpdated = [regex]::Replace($rcUpdated, '(VALUE\s+"ProductVersion"\s*,\s*")[^"]+(")', "`${1}$TargetVersion`${2}")
    Write-TextIfChanged -Path $ViewerRcPath -Original $rcRaw -Updated $rcUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/viewer/viewer.rc 版本资源已同步为: $TargetVersion ($TargetNumericCore.0)" -ForegroundColor Green
}

$ViewerManifestPath = Join-Path $ScriptDir "src\viewer\viewer.manifest"
if (Test-Path -LiteralPath $ViewerManifestPath) {
    $manifestRaw = [System.IO.File]::ReadAllText($ViewerManifestPath, [System.Text.Encoding]::UTF8)
    $manifestUpdated = [regex]::Replace(
        $manifestRaw,
        '(<assemblyIdentity\s+version=")[^"]+("[^>]*name="Yy1\.Tools3000\.PicasaViewer")',
        "`${1}$TargetNumericCore.0`${2}",
        1
    )
    if ($manifestUpdated -eq $manifestRaw -and $manifestRaw -notmatch "version=`"$([regex]::Escape($TargetNumericCore))\.0`"[^>]*name=`"Yy1\.Tools3000\.PicasaViewer`"") {
        throw "无法在 src/viewer/viewer.manifest 中定位 Yy1.Tools3000.PicasaViewer 版本字段！"
    }
    Write-TextIfChanged -Path $ViewerManifestPath -Original $manifestRaw -Updated $manifestUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/viewer/viewer.manifest assemblyIdentity 版本已同步为: $TargetNumericCore.0" -ForegroundColor Green
}

# 同步更新 Rust WindowKit 窗口管理引擎版本号（Cargo.toml / Cargo.lock / window_kit.rc / window_kit.manifest）
$WindowKitCargoTomlPath = Join-Path $ScriptDir "src\window_kit\Cargo.toml"
if (Test-Path -LiteralPath $WindowKitCargoTomlPath) {
    $wkCargoRaw = [System.IO.File]::ReadAllText($WindowKitCargoTomlPath, [System.Text.Encoding]::UTF8)
    $wkCargoUpdated = [regex]::Replace(
        $wkCargoRaw,
        '(?ms)(^\[package\][^\[]*?^version\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    Write-TextIfChanged -Path $WindowKitCargoTomlPath -Original $wkCargoRaw -Updated $wkCargoUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/window_kit/Cargo.toml version 已同步为: $TargetVersion" -ForegroundColor Green
}

$WindowKitCargoLockPath = Join-Path $ScriptDir "src\window_kit\Cargo.lock"
if (Test-Path -LiteralPath $WindowKitCargoLockPath) {
    $wkLockRaw = [System.IO.File]::ReadAllText($WindowKitCargoLockPath, [System.Text.Encoding]::UTF8)
    $wkLockUpdated = [regex]::Replace(
        $wkLockRaw,
        '(?ms)(name\s*=\s*"tools3000_window_kit"\r?\nversion\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    Write-TextIfChanged -Path $WindowKitCargoLockPath -Original $wkLockRaw -Updated $wkLockUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/window_kit/Cargo.lock 主包 version 已同步为: $TargetVersion" -ForegroundColor Green
}

$WindowKitRcPath = Join-Path $ScriptDir "src\window_kit\window_kit.rc"
if (Test-Path -LiteralPath $WindowKitRcPath) {
    $wkRcRaw = [System.IO.File]::ReadAllText($WindowKitRcPath, [System.Text.Encoding]::UTF8)
    $wkRcUpdated = $wkRcRaw
    $wkRcUpdated = [regex]::Replace($wkRcUpdated, '(?m)(^\s*FILEVERSION\s+)\d+,\d+,\d+,\d+', "`${1}$TargetMajor,$TargetMinor,$TargetPatch,0")
    $wkRcUpdated = [regex]::Replace($wkRcUpdated, '(?m)(^\s*PRODUCTVERSION\s+)\d+,\d+,\d+,\d+', "`${1}$TargetMajor,$TargetMinor,$TargetPatch,0")
    $wkRcUpdated = [regex]::Replace($wkRcUpdated, '(VALUE\s+"FileVersion"\s*,\s*")[^"]+(")', "`${1}$TargetNumericCore.0`${2}")
    $wkRcUpdated = [regex]::Replace($wkRcUpdated, '(VALUE\s+"ProductVersion"\s*,\s*")[^"]+(")', "`${1}$TargetVersion`${2}")
    Write-TextIfChanged -Path $WindowKitRcPath -Original $wkRcRaw -Updated $wkRcUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/window_kit/window_kit.rc 版本资源已同步为: $TargetVersion ($TargetNumericCore.0)" -ForegroundColor Green
}

$WindowKitManifestPath = Join-Path $ScriptDir "src\window_kit\window_kit.manifest"
if (Test-Path -LiteralPath $WindowKitManifestPath) {
    $wkManifestRaw = [System.IO.File]::ReadAllText($WindowKitManifestPath, [System.Text.Encoding]::UTF8)
    $wkManifestUpdated = [regex]::Replace(
        $wkManifestRaw,
        '(<assemblyIdentity\s+version=")[^"]+("[^>]*name="Yy1\.Tools3000\.WindowKit")',
        "`${1}$TargetNumericCore.0`${2}",
        1
    )
    Write-TextIfChanged -Path $WindowKitManifestPath -Original $wkManifestRaw -Updated $wkManifestUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/window_kit/window_kit.manifest assemblyIdentity 版本已同步为: $TargetNumericCore.0" -ForegroundColor Green
}

# 同步更新 Rust/Slint 剪贴板原生界面动态库版本号（Cargo.toml / Cargo.lock / clipboard_ui.rc）
$ClipboardUiCargoTomlPath = Join-Path $ScriptDir "src\clipboard_ui\Cargo.toml"
if (Test-Path -LiteralPath $ClipboardUiCargoTomlPath) {
    $clipCargoRaw = [System.IO.File]::ReadAllText($ClipboardUiCargoTomlPath, [System.Text.Encoding]::UTF8)
    $clipCargoUpdated = [regex]::Replace(
        $clipCargoRaw,
        '(?ms)(^\[package\][^\[]*?^version\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    Write-TextIfChanged -Path $ClipboardUiCargoTomlPath -Original $clipCargoRaw -Updated $clipCargoUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/clipboard_ui/Cargo.toml version 已同步为: $TargetVersion" -ForegroundColor Green
}

$ClipboardUiCargoLockPath = Join-Path $ScriptDir "src\clipboard_ui\Cargo.lock"
if (Test-Path -LiteralPath $ClipboardUiCargoLockPath) {
    $clipLockRaw = [System.IO.File]::ReadAllText($ClipboardUiCargoLockPath, [System.Text.Encoding]::UTF8)
    $clipLockUpdated = [regex]::Replace(
        $clipLockRaw,
        '(?ms)(name\s*=\s*"tools3000_clipboard_ui"\r?\nversion\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    Write-TextIfChanged -Path $ClipboardUiCargoLockPath -Original $clipLockRaw -Updated $clipLockUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/clipboard_ui/Cargo.lock 主包 version 已同步为: $TargetVersion" -ForegroundColor Green
}

$ClipboardUiRcPath = Join-Path $ScriptDir "src\clipboard_ui\clipboard_ui.rc"
if (Test-Path -LiteralPath $ClipboardUiRcPath) {
    $clipRcRaw = [System.IO.File]::ReadAllText($ClipboardUiRcPath, [System.Text.Encoding]::UTF8)
    $clipRcUpdated = $clipRcRaw
    $clipRcUpdated = [regex]::Replace($clipRcUpdated, '(?m)(^\s*FILEVERSION\s+)\d+,\d+,\d+,\d+', "`${1}$TargetMajor,$TargetMinor,$TargetPatch,0")
    $clipRcUpdated = [regex]::Replace($clipRcUpdated, '(?m)(^\s*PRODUCTVERSION\s+)\d+,\d+,\d+,\d+', "`${1}$TargetMajor,$TargetMinor,$TargetPatch,0")
    $clipRcUpdated = [regex]::Replace($clipRcUpdated, '(VALUE\s+"FileVersion"\s*,\s*")[^"]+(")', "`${1}$TargetNumericCore.0`${2}")
    $clipRcUpdated = [regex]::Replace($clipRcUpdated, '(VALUE\s+"ProductVersion"\s*,\s*")[^"]+(")', "`${1}$TargetVersion`${2}")
    Write-TextIfChanged -Path $ClipboardUiRcPath -Original $clipRcRaw -Updated $clipRcUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/clipboard_ui/clipboard_ui.rc 版本资源已同步为: $TargetVersion ($TargetNumericCore.0)" -ForegroundColor Green
}

# 同步更新 Rust GPUI 原生桌面宿主与共享模型工作区版本号（Cargo.toml / Cargo.lock / gpui_host.rc）
$UiGpuiCargoTomlPath = Join-Path $ScriptDir "src\ui_gpui\Cargo.toml"
if (Test-Path -LiteralPath $UiGpuiCargoTomlPath) {
    $gpuiCargoRaw = [System.IO.File]::ReadAllText($UiGpuiCargoTomlPath, [System.Text.Encoding]::UTF8)
    $gpuiCargoUpdated = [regex]::Replace(
        $gpuiCargoRaw,
        '(?ms)(^\[workspace\.package\][^\[]*?^version\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    if ($gpuiCargoUpdated -eq $gpuiCargoRaw -and $gpuiCargoRaw -notmatch "(?m)^version\s*=\s*`"$([regex]::Escape($TargetVersion))`"") {
        throw "无法在 src/ui_gpui/Cargo.toml 中定位 [workspace.package] version 字段！"
    }
    Write-TextIfChanged -Path $UiGpuiCargoTomlPath -Original $gpuiCargoRaw -Updated $gpuiCargoUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/ui_gpui/Cargo.toml workspace version 已同步为: $TargetVersion" -ForegroundColor Green
}

$UiSharedCargoTomlPath = Join-Path $ScriptDir "src\ui_shared\Cargo.toml"
if (Test-Path -LiteralPath $UiSharedCargoTomlPath) {
    $sharedCargoRaw = [System.IO.File]::ReadAllText($UiSharedCargoTomlPath, [System.Text.Encoding]::UTF8)
    $sharedCargoUpdated = [regex]::Replace(
        $sharedCargoRaw,
        '(?ms)(^\[workspace\.package\][^\[]*?^version\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    if ($sharedCargoUpdated -eq $sharedCargoRaw -and $sharedCargoRaw -notmatch "(?m)^version\s*=\s*`"$([regex]::Escape($TargetVersion))`"") {
        throw "无法在 src/ui_shared/Cargo.toml 中定位 [workspace.package] version 字段！"
    }
    Write-TextIfChanged -Path $UiSharedCargoTomlPath -Original $sharedCargoRaw -Updated $sharedCargoUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/ui_shared/Cargo.toml workspace version 已同步为: $TargetVersion" -ForegroundColor Green
}

$GpuiWorkspacePkgPattern = '(?ms)(name\s*=\s*"tools3000_(?:gpui_host|design_tokens|ipc_client|settings_model|todo_engine|win32_shell)"\r?\nversion\s*=\s*")[^"]+(")'
$UiGpuiCargoLockPath = Join-Path $ScriptDir "src\ui_gpui\Cargo.lock"
if (Test-Path -LiteralPath $UiGpuiCargoLockPath) {
    $gpuiLockRaw = [System.IO.File]::ReadAllText($UiGpuiCargoLockPath, [System.Text.Encoding]::UTF8)
    $gpuiLockUpdated = [regex]::Replace($gpuiLockRaw, $GpuiWorkspacePkgPattern, "`${1}$TargetVersion`${2}")
    Write-TextIfChanged -Path $UiGpuiCargoLockPath -Original $gpuiLockRaw -Updated $gpuiLockUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/ui_gpui/Cargo.lock 自有工作区包 version 已同步为: $TargetVersion" -ForegroundColor Green
}

$UiSharedCargoLockPath = Join-Path $ScriptDir "src\ui_shared\Cargo.lock"
if (Test-Path -LiteralPath $UiSharedCargoLockPath) {
    $sharedLockRaw = [System.IO.File]::ReadAllText($UiSharedCargoLockPath, [System.Text.Encoding]::UTF8)
    $sharedLockUpdated = [regex]::Replace($sharedLockRaw, $GpuiWorkspacePkgPattern, "`${1}$TargetVersion`${2}")
    Write-TextIfChanged -Path $UiSharedCargoLockPath -Original $sharedLockRaw -Updated $sharedLockUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/ui_shared/Cargo.lock 自有工作区包 version 已同步为: $TargetVersion" -ForegroundColor Green
}

$GpuiHostRcPath = Join-Path $ScriptDir "src\ui_gpui\gpui_host\gpui_host.rc"
if (Test-Path -LiteralPath $GpuiHostRcPath) {
    $gpuiRcRaw = [System.IO.File]::ReadAllText($GpuiHostRcPath, [System.Text.Encoding]::UTF8)
    $gpuiRcUpdated = $gpuiRcRaw
    $gpuiRcUpdated = [regex]::Replace($gpuiRcUpdated, '(?m)(^\s*FILEVERSION\s+)\d+,\d+,\d+,\d+', "`${1}$TargetMajor,$TargetMinor,$TargetPatch,0")
    $gpuiRcUpdated = [regex]::Replace($gpuiRcUpdated, '(?m)(^\s*PRODUCTVERSION\s+)\d+,\d+,\d+,\d+', "`${1}$TargetMajor,$TargetMinor,$TargetPatch,0")
    $gpuiRcUpdated = [regex]::Replace($gpuiRcUpdated, '(VALUE\s+"FileVersion"\s*,\s*")[^"]+(")', "`${1}$TargetNumericCore.0`${2}")
    $gpuiRcUpdated = [regex]::Replace($gpuiRcUpdated, '(VALUE\s+"ProductVersion"\s*,\s*")[^"]+(")', "`${1}$TargetVersion`${2}")
    Write-TextIfChanged -Path $GpuiHostRcPath -Original $gpuiRcRaw -Updated $gpuiRcUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/ui_gpui/gpui_host/gpui_host.rc 版本资源已同步为: $TargetVersion ($TargetNumericCore.0)" -ForegroundColor Green
}

# 同步更新 Rust CLI / MCP 服务器版本号（Cargo.toml / Cargo.lock）
$CliCargoTomlPath = Join-Path $ScriptDir "src\cli\Cargo.toml"
if (Test-Path -LiteralPath $CliCargoTomlPath) {
    $cliCargoRaw = [System.IO.File]::ReadAllText($CliCargoTomlPath, [System.Text.Encoding]::UTF8)
    $cliCargoUpdated = [regex]::Replace(
        $cliCargoRaw,
        '(?ms)(^\[package\][^\[]*?^version\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    Write-TextIfChanged -Path $CliCargoTomlPath -Original $cliCargoRaw -Updated $cliCargoUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/cli/Cargo.toml version 已同步为: $TargetVersion" -ForegroundColor Green
}

$CliCargoLockPath = Join-Path $ScriptDir "src\cli\Cargo.lock"
if (Test-Path -LiteralPath $CliCargoLockPath) {
    $cliLockRaw = [System.IO.File]::ReadAllText($CliCargoLockPath, [System.Text.Encoding]::UTF8)
    $cliLockUpdated = [regex]::Replace(
        $cliLockRaw,
        '(?ms)(name\s*=\s*"tools3000_cli"\r?\nversion\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    Write-TextIfChanged -Path $CliCargoLockPath -Original $cliLockRaw -Updated $cliLockUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] src/cli/Cargo.lock 主包 version 已同步为: $TargetVersion" -ForegroundColor Green
}

$SiteIndexPath = Join-Path $ScriptDir "docs\site\index.html"
if (-not $IsPreRelease -and (Test-Path -LiteralPath $SiteIndexPath)) {
    $siteRaw = [System.IO.File]::ReadAllText($SiteIndexPath, [System.Text.Encoding]::UTF8)
    $siteUpdated = $siteRaw
    $siteUpdated = [regex]::Replace($siteUpdated, 'Tools3000-v\d+\.\d+\.\d+-Setup\.exe', "Tools3000-$TargetTag-Setup.exe")
    $siteUpdated = [regex]::Replace($siteUpdated, 'Tools3000-v\d+\.\d+\.\d+-win-x64-portable\.zip', "Tools3000-$TargetTag-win-x64-portable.zip")
    $siteUpdated = [regex]::Replace($siteUpdated, 'v\d+\.\d+\.\d+(?=\s+Released\b)', $TargetTag)
    $siteUpdated = [regex]::Replace($siteUpdated, 'v\d+\.\d+\.\d+(?=\s+正式发布)', $TargetTag)
    $siteUpdated = [regex]::Replace($siteUpdated, '(Download Installer \()v\d+\.\d+\.\d+(\))', "`${1}$TargetTag`${2}")
    $siteUpdated = [regex]::Replace($siteUpdated, '(下载标准安装包 \()v\d+\.\d+\.\d+(\))', "`${1}$TargetTag`${2}")
    Write-TextIfChanged -Path $SiteIndexPath -Original $siteRaw -Updated $siteUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] docs/site/index.html 下载直链与徽章版本已同步为: $TargetTag" -ForegroundColor Green
}

# 4.5 同步生成离线分页更新日志数据分块（纳入本次新版本 Release Notes）
$ChangelogGenScript = Join-Path $ScriptDir "scripts\generate-changelog-bundle.mjs"
$ChangelogBundlePath = Join-Path $ScriptDir "resources\generated\changelogData.json"
if (Test-Path -LiteralPath $ChangelogGenScript) {
    & node $ChangelogGenScript
    if ($LASTEXITCODE -ne 0) { throw "生成离线更新日志分块失败！" }
    Write-Host "[OK] 离线更新日志分块已同步纳入 $TargetTag" -ForegroundColor Green
}

# 5. 提交版本升级 commit
$FilesToStage = @("VERSION", "docs/RELEASE_NOTES_$TargetTag.md")
if (Test-Path -LiteralPath $ChangelogBundlePath) { $FilesToStage += "resources/generated/changelogData.json" }
if (Test-Path -LiteralPath (Join-Path $ScriptDir "CHANGELOG.md")) { $FilesToStage += "CHANGELOG.md" }
if (Test-Path -LiteralPath $SiteIndexPath) { $FilesToStage += "docs/site/index.html" }
if (Test-Path -LiteralPath $ViewerCargoTomlPath) { $FilesToStage += "src/viewer/Cargo.toml" }
if (Test-Path -LiteralPath $ViewerCargoLockPath) { $FilesToStage += "src/viewer/Cargo.lock" }
if (Test-Path -LiteralPath $ViewerRcPath) { $FilesToStage += "src/viewer/viewer.rc" }
if (Test-Path -LiteralPath $ViewerManifestPath) { $FilesToStage += "src/viewer/viewer.manifest" }
if (Test-Path -LiteralPath $WindowKitCargoTomlPath) { $FilesToStage += "src/window_kit/Cargo.toml" }
if (Test-Path -LiteralPath $WindowKitCargoLockPath) { $FilesToStage += "src/window_kit/Cargo.lock" }
if (Test-Path -LiteralPath $WindowKitRcPath) { $FilesToStage += "src/window_kit/window_kit.rc" }
if (Test-Path -LiteralPath $WindowKitManifestPath) { $FilesToStage += "src/window_kit/window_kit.manifest" }
if (Test-Path -LiteralPath $ClipboardUiCargoTomlPath) { $FilesToStage += "src/clipboard_ui/Cargo.toml" }
if (Test-Path -LiteralPath $ClipboardUiCargoLockPath) { $FilesToStage += "src/clipboard_ui/Cargo.lock" }
if (Test-Path -LiteralPath $ClipboardUiRcPath) { $FilesToStage += "src/clipboard_ui/clipboard_ui.rc" }
if (Test-Path -LiteralPath $UiGpuiCargoTomlPath) { $FilesToStage += "src/ui_gpui/Cargo.toml" }
if (Test-Path -LiteralPath $UiGpuiCargoLockPath) { $FilesToStage += "src/ui_gpui/Cargo.lock" }
if (Test-Path -LiteralPath $UiSharedCargoTomlPath) { $FilesToStage += "src/ui_shared/Cargo.toml" }
if (Test-Path -LiteralPath $UiSharedCargoLockPath) { $FilesToStage += "src/ui_shared/Cargo.lock" }
if (Test-Path -LiteralPath $GpuiHostRcPath) { $FilesToStage += "src/ui_gpui/gpui_host/gpui_host.rc" }
if (Test-Path -LiteralPath $CliCargoTomlPath) { $FilesToStage += "src/cli/Cargo.toml" }
if (Test-Path -LiteralPath $CliCargoLockPath) { $FilesToStage += "src/cli/Cargo.lock" }
git add -- @FilesToStage
if ($LASTEXITCODE -ne 0) { throw "暂存版本与发布说明失败！" }
$HasStaged = @(git diff --cached --name-only)
if ($LASTEXITCODE -ne 0) { throw "无法检查待提交的发布文件！" }
if ($HasStaged.Count -gt 0) {
    git commit -m "chore(release): 升级项目版本至 $TargetTag 并同步官方发布日志与版本元数据`n`n[业务角度]`n- 发布 Tools3000 $TargetTag 官方正式版；`n- 同步生成以用户体感与痛点解决为视角的官方 Release Notes。`n`n[技术角度]`n- 升级唯一事实源 VERSION 及 Rust 原生模块版本资源至 $TargetVersion；`n- 准备主分支本地权威签名发布与资产打包。"
    if ($LASTEXITCODE -ne 0) { throw "提交版本元数据失败！" }
    Write-Host "[OK] 版本元数据已在当前分支提交" -ForegroundColor Green
}

# 6. 合并至 main 分支（-StageOnly 与 -PreRelease 均停留在当前分支，绝不污染 main 稳定主干）
if ($StageOnly) {
    Write-Host "[STAGE] -StageOnly 模式：保持在当前分支 ($OriginalBranch) 直接执行单次构建、签名与全量门禁，暂不合并 main..." -ForegroundColor Cyan
} elseif ($IsPreRelease) {
    Write-Host "[PRERELEASE] -PreRelease 模式：停留在当前演进分支 ($OriginalBranch) 构建并发布测试版，严禁合并进 main..." -ForegroundColor Yellow
} elseif ($OriginalBranch -ne "main") {
    # 记录将受 main..OriginalBranch 差异影响的源码与构建配置 SHA-256 与 mtime：
    # checkout main 再 merge 回同内容会无谓刷新文件时间戳，触发 CMake / Cargo / tsc 误判为全量重编；
    # 仅对合并后 SHA-256 100% 字节一致的文件还原原始 mtime，任何 1 字节变更都严格保持新时间戳触发重编。
    $MtimeSnapshot = @{}
    $ChangedRelFiles = @(git diff --name-only "main...$OriginalBranch" 2>$null | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    foreach ($rel in $ChangedRelFiles) {
        $absPath = Join-Path $ScriptDir ($rel -replace '/', '\')
        if (Test-Path -LiteralPath $absPath -PathType Leaf) {
            $item = Get-Item -LiteralPath $absPath
            $MtimeSnapshot[$absPath] = @{
                Hash  = (Get-FileHash -LiteralPath $absPath -Algorithm SHA256).Hash
                Mtime = $item.LastWriteTimeUtc
            }
        }
    }

    Write-Host "[GIT] 切换至 main 分支并执行 --no-ff 显式合并..." -ForegroundColor Cyan
    git checkout main
    if ($LASTEXITCODE -ne 0) { throw "切换至 main 分支失败！" }

    git merge --no-ff $OriginalBranch -m "merge($OriginalBranch): 合并 $OriginalBranch 分支至 main 分支，发布 $TargetTag 正式版"
    if ($LASTEXITCODE -ne 0) { throw "合并至 main 分支失败！" }

    $RestoredMtimeCount = 0
    foreach ($kv in $MtimeSnapshot.GetEnumerator()) {
        $absPath = $kv.Key
        if (Test-Path -LiteralPath $absPath -PathType Leaf) {
            $curHash = (Get-FileHash -LiteralPath $absPath -Algorithm SHA256).Hash
            if ($curHash -eq $kv.Value.Hash) {
                [System.IO.File]::SetLastWriteTimeUtc($absPath, $kv.Value.Mtime)
                $RestoredMtimeCount++
            }
        }
    }
    if ($RestoredMtimeCount -gt 0) {
        Write-Host "[OK] 已按 SHA-256 守卫无损保鲜 $RestoredMtimeCount 个同内容文件时间戳（避免 CMake/Cargo/tsc 无效重编）" -ForegroundColor Green
    }
    Write-Host "[OK] main 分支已成功完成显式非快进合并" -ForegroundColor Green
} else {
    Write-Host "[GIT] 当前已在 main 分支，直接进入洁净构建与本地权威签名流程..." -ForegroundColor Cyan
}

# 7. 清理旧产物并执行本地并行编译构建与生命周期端到端门禁
Write-Host "[BUILD] 执行本地构建与全量生命周期测试门禁 (CleanBuild=$CleanBuild)..." -ForegroundColor Cyan
foreach ($ArtifactDirectory in @("Output", "deploy_dist", "release_assets")) {
    Remove-ProjectArtifactDirectorySafely -ProjectRoot $ScriptDir -RelativePath $ArtifactDirectory
}

$DeployArgs = @("-ExecutionPolicy", "Bypass", "-File", ".\deploy.ps1", "-RequireSigning")
if ($CleanBuild) {
    $DeployArgs += "-CleanBuild"
} elseif ($NoTestCache -and -not $StageAPrunedCache) {
    $DeployArgs += "-NoTestCache"
}
& pwsh @DeployArgs
if ($LASTEXITCODE -ne 0) { throw "构建部署门禁失败，终止发版！" }

$ExpectedSetupExe = "Output\Tools3000-v$TargetVersion-Setup.exe"
$ExpectedPortableZip = "Output\Tools3000-v$TargetVersion-win-x64-portable.zip"
if (-not (Test-Path -LiteralPath $ExpectedSetupExe)) {
    throw "未找到构建生成的安装包: $ExpectedSetupExe"
}

$SignedReleaseInputs = @(
    $ExpectedSetupExe
) + @(Get-ChildItem "deploy_dist" -Include "*.exe", "*.dll" -Recurse -File | Select-Object -ExpandProperty FullName)
& (Join-Path $ScriptDir "scripts\sign-artifacts.ps1") `
    -Paths $SignedReleaseInputs -VerifyOnly -Required
if ($LASTEXITCODE -ne 0) {
    throw "正式发布批量签名校验失败！"
}
Write-Host "[OK] deploy_dist 全部可执行文件/动态库及外层安装包 Authenticode 签名与时间戳批量验证通过" -ForegroundColor Green

# 8. 二进制版本强校验门禁（覆盖主程序、GPUI 桌面宿主、核心服务、Rust Picasa 看图器、Rust WindowKit 与 Rust/Slint 剪贴板动态库）
foreach ($BuiltExe in @("deploy_dist\Tools3000.exe", "deploy_dist\Tools3000_GpuiHost.exe", "deploy_dist\Tools3000_Service.exe", "deploy_dist\Tools3000Core.dll", "deploy_dist\Tools3000_Picasa_Viewer.exe", "deploy_dist\Tools3000_WindowKit.exe", "deploy_dist\Tools3000_ClipboardUi.dll")) {
    if (-not (Test-Path -LiteralPath $BuiltExe)) { throw "未找到编译产物: $BuiltExe" }
    $VersionInfo = (Get-Item -LiteralPath $BuiltExe).VersionInfo
    $ExeVersion = $VersionInfo.ProductVersion
    $SemVerExeVersion = "$($VersionInfo.ProductMajorPart).$($VersionInfo.ProductMinorPart).$($VersionInfo.ProductBuildPart)"
    if ($ExeVersion -ne $TargetVersion -and ($IsPreRelease -or $SemVerExeVersion -ne $TargetVersion)) {
        throw "版本强校验失败！编译产物 $BuiltExe 版本 ($ExeVersion / $SemVerExeVersion) 与目标发版版本 ($TargetVersion) 不匹配！"
    }
    Write-Host "[OK] 二进制版本强校验通过: $BuiltExe ProductVersion = $ExeVersion (SemVer: $SemVerExeVersion)" -ForegroundColor Green
}

& pwsh -File (Join-Path $ScriptDir "scripts\verify-version.ps1") -Tag $TargetTag -RequireBinary
if ($LASTEXITCODE -ne 0) { throw "版本号单一事实源全链路校验 (verify-version.ps1) 失败！" }

# 9. 资产归档与 SHA256 校验和生成（严格精简为规范 3 件套：带版本号安装包、便携包与 SHA256SUMS.txt）
$ReleaseDir = Join-Path $ScriptDir "release_assets"
Remove-ProjectArtifactDirectorySafely -ProjectRoot $ScriptDir -RelativePath "release_assets"
New-Item -ItemType Directory -Path $ReleaseDir | Out-Null

$SetupExe = $ExpectedSetupExe
if (-not (Test-Path -LiteralPath $SetupExe)) { throw "未找到安装包: $SetupExe" }
$TargetSetup = "$ReleaseDir\Tools3000-$TargetTag-Setup.exe"
Copy-Item -LiteralPath $SetupExe -Destination $TargetSetup -Force

$PrebuiltPortableZip = $ExpectedPortableZip
$TargetZip = "$ReleaseDir\Tools3000-$TargetTag-win-x64-portable.zip"
if (Test-Path -LiteralPath $PrebuiltPortableZip) {
    Copy-Item -LiteralPath $PrebuiltPortableZip -Destination $TargetZip -Force
} else {
    Compress-Archive -Path (Join-Path $ScriptDir "deploy_dist\*") `
        -DestinationPath $TargetZip -CompressionLevel Optimal
}

$Checksums = @()
$HashTableRows = @()
Get-ChildItem -Path $ReleaseDir -File | Where-Object { $_.Name -like "Tools3000-$TargetTag-*" } | Sort-Object Name | ForEach-Object {
    $Hash = (Get-FileHash -Path $_.FullName -Algorithm SHA256).Hash.ToLower()
    $Checksums += "$Hash  $($_.Name)"
    $HashTableRows += "| ``$($_.Name)`` | ``$Hash`` | [VirusTotal 查验](https://www.virustotal.com/gui/file/$Hash) |"
}
$ChecksumFile = "$ReleaseDir\SHA256SUMS.txt"
$Checksums | Out-File -FilePath $ChecksumFile -Encoding utf8
Write-Host "[OK] 发布资产 3 件套已就绪并生成 SHA256 校验和" -ForegroundColor Green

# 签发密码学暂存凭证 release_stage_manifest.json（供 -Promote 零重编 10 秒晋升验真）
$StagedHeadCommit = (git rev-parse HEAD).Trim()
$StagedTreeHash = (git rev-parse 'HEAD^{tree}').Trim()
$null = Write-ReleaseStageManifest `
    -ProjectRoot $ScriptDir `
    -ManifestPath $StageManifestPath `
    -TargetVersion $TargetVersion `
    -TargetTag $TargetTag `
    -SourceBranch (git branch --show-current).Trim() `
    -HeadCommit $StagedHeadCommit `
    -CodeTreeHash $StagedTreeHash `
    -SetupExeRelPath "release_assets/Tools3000-$TargetTag-Setup.exe" `
    -PortableZipRelPath "release_assets/Tools3000-$TargetTag-win-x64-portable.zip" `
    -ChecksumsRelPath "release_assets/SHA256SUMS.txt" `
    -BinaryRelPaths @("deploy_dist/Tools3000.exe", "deploy_dist/Tools3000_GpuiHost.exe", "deploy_dist/Tools3000_Service.exe", "deploy_dist/Tools3000Core.dll", "deploy_dist/Tools3000_Picasa_Viewer.exe", "deploy_dist/Tools3000_WindowKit.exe", "deploy_dist/Tools3000_ClipboardUi.dll") `
    -IsPreRelease $IsPreRelease
Write-Host "[OK] 已签发密码学暂存凭证: release_assets\release_stage_manifest.json (tree=$($StagedTreeHash.Substring(0,12)))" -ForegroundColor Green

if ($StageOnly) {
    if ($Install) {
        $CliInstallerScript = Join-Path $ScriptDir "packaging\installer\install.ps1"
        if (Test-Path -LiteralPath $CliInstallerScript -PathType Leaf) {
            Write-Host "[INSTALL] 正在将已签名预发安装包静默安装至本机供实测: $TargetSetup" -ForegroundColor Cyan
            & pwsh -NoProfile -ExecutionPolicy Bypass -File $CliInstallerScript
            if ($LASTEXITCODE -ne 0) { throw "本地静默安装预发版本失败！退出码: $LASTEXITCODE" }
        }
    }
    $ReleaseStopwatch.Stop()
    $StageSec = [math]::Round($ReleaseStopwatch.Elapsed.TotalSeconds, 1)
    Write-Host "=======================================================" -ForegroundColor Green
    Write-Host " [OK] Tools3000 $TargetTag 预发暂存构建与门禁全部通过！(耗时: ${StageSec}s)" -ForegroundColor Green
    Write-Host " - 当前分支 (未触碰 main): $OriginalBranch" -ForegroundColor Green
    Write-Host " - 预发安装包: $TargetSetup" -ForegroundColor Green
    Write-Host " - 预发便携包: $TargetZip" -ForegroundColor Green
    Write-Host " - 密码学凭证: $StageManifestPath" -ForegroundColor Green
    Write-Host " - 实测无误后执行: pwsh scripts/release.ps1 -Promote  (10 秒零重编正式晋升发布)" -ForegroundColor Cyan
    Write-Host "=======================================================" -ForegroundColor Green
    return
}
} # 结束 if ($Promote) ... else 构建分支

# 9.1 在 Release Notes 中幂等写入 SHA-256 完整性校验与 VirusTotal 直链
if (Set-ReleaseNotesIntegritySection -NotesFile $NotesFile -TargetTag $TargetTag -HashTableRows $HashTableRows) {
    Write-Host "[OK] 已向 Release Notes 幂等写入 SHA-256 与 VirusTotal 查验表" -ForegroundColor Green
}

# 9.2 自动同步 Scoop Bucket 与 Winget 官方清单并校验门禁（Pre-release 严格跳过，绝不污染稳定包管理器源）
$ManifestUpdater = Join-Path $ScriptDir "scripts\update-package-manifests.ps1"
if ($IsPreRelease) {
    Write-Host "[PRERELEASE] 已跳过 Scoop Bucket 与 Winget 稳定包管理器清单同步（保护正式版通道零污染）" -ForegroundColor Yellow
    git add "docs/RELEASE_NOTES_$TargetTag.md"
    $PreNotesDiff = @(git diff --cached --name-only)
    if ($PreNotesDiff.Count -gt 0) {
        git commit -m "docs(release): 写入 $TargetTag 预发布版本 SHA-256 校验与安全查验清单`n`n[业务角度]`n- 为 $TargetTag 测试版发布说明补齐安装包与便携包 SHA-256 哈希与 VirusTotal 直链。`n`n[技术角度]`n- Pre-release 通道跳过 Scoop/Winget 稳定源同步，仅回写当前演进分支发布说明。"
        if ($LASTEXITCODE -ne 0) { throw "提交 Pre-release SHA-256 说明更新失败！" }
    }
} elseif (Test-Path -LiteralPath $ManifestUpdater) {
    Write-Host "[PKG] 同步更新 Scoop (bucket/tools3000.json) 与 Winget (packaging/winget) 清单..." -ForegroundColor Cyan
    & pwsh -File $ManifestUpdater `
        -Version $TargetVersion `
        -SetupExePath $TargetSetup `
        -PortableZipPath $TargetZip `
        -ReleaseDate (Get-Date -Format "yyyy-MM-dd") `
        -Validate
    if ($LASTEXITCODE -ne 0) {
        throw "包管理器清单更新或 winget validate 门禁失败！"
    }
    git add bucket/tools3000.json packaging/winget/ "docs/RELEASE_NOTES_$TargetTag.md"
    $PkgDiff = @(git diff --cached --name-only)
    if ($PkgDiff.Count -gt 0) {
        $PkgCommitMsg = @"
同步 $TargetTag 版本 Scoop Bucket 与 Winget 安装清单

[业务角度]
- 将自托管 Scoop Bucket 与 Winget 安装清单更新至 $TargetTag，确保包管理器用户第一时间获取最新正式版本与精确 SHA-256 校验值

[技术角度]
- 由 update-package-manifests.ps1 根据实测发布产物哈希幂等更新 bucket/tools3000.json 与 packaging/winget/*.yaml，并通过微软官方 winget validate 门禁校验
"@
        git commit -m $PkgCommitMsg
        if ($LASTEXITCODE -ne 0) { throw "提交包管理器清单更新失败！" }
        Write-Host "[OK] 已提交 $TargetTag 包管理器清单（发版后可执行 wingetcreate submit packaging/winget 同步微软官方源）" -ForegroundColor Green
    }
}

# 10. 创建 Tag 并推送到 GitHub (若 LocalOnly 则跳过推送)
Write-Host "[GIT] 创建标签 $TargetTag..." -ForegroundColor Cyan
$LocalTag = @(git tag --list $TargetTag)
if ($LASTEXITCODE -ne 0) { throw "检查本地标签失败！" }
if ($LocalTag.Count -gt 0) { throw "标签 $TargetTag 已存在；正式发布标签不可覆盖。" }
if (-not $LocalOnly) {
    $RemoteTag = @(git @GitNetArgs ls-remote --tags origin "refs/tags/$TargetTag")
    if ($LASTEXITCODE -ne 0) { throw "检查远程标签 $TargetTag 失败！" }
    if ($RemoteTag.Count -gt 0) { throw "远程标签 $TargetTag 已存在；正式发布标签不可覆盖。" }
}
git tag -a $TargetTag -m "Tools3000 $TargetTag"
if ($LASTEXITCODE -ne 0) { throw "创建标签失败！" }

if (-not $LocalOnly) {
    $PushBranch = if ($IsPreRelease) { (git branch --show-current).Trim() } else { "main" }
    Write-Host "[GIT] 正在推送 $PushBranch 与标签 $TargetTag 至远程 GitHub..." -ForegroundColor Cyan
    git @GitNetArgs push origin $PushBranch
    if ($LASTEXITCODE -ne 0) { throw "推送 $PushBranch 分支失败！" }
    git @GitNetArgs push origin "refs/tags/$TargetTag"
    if ($LASTEXITCODE -ne 0) { throw "推送标签 $TargetTag 失败！" }
    if (-not $IsPreRelease -and $OriginalBranch -ne "main" -and $KeepSourceBranch) {
        git checkout $OriginalBranch
        if ($LASTEXITCODE -ne 0) { throw "切回分支 $OriginalBranch 失败！" }
        git merge main
        if ($LASTEXITCODE -ne 0) { throw "将 main 同步回 $OriginalBranch 失败！" }
        git @GitNetArgs push origin $OriginalBranch
        if ($LASTEXITCODE -ne 0) { throw "推送分支 $OriginalBranch 失败！" }
        git checkout main
        if ($LASTEXITCODE -ne 0) { throw "切回 main 分支失败！" }
    }
    Write-Host "[OK] Git main 分支与 Tag 已全量同步至远程 GitHub" -ForegroundColor Green
} else {
    Write-Host "[INFO] [LocalOnly] 跳过 Git 远程推送" -ForegroundColor Yellow
}

# 11. GitHub Release 官方发布 — 强制三步草稿原子流 (draft=true -> 上传逐字节验真 -> PATCH draft=false)
if (-not $LocalOnly -and -not $SkipGitHubPublish) {
    Write-Host "[GITHUB] 以不可变三步草稿原子流发布官方 GitHub Release ($TargetTag)..." -ForegroundColor Cyan
    $ActualTitle = if (-not [string]::IsNullOrWhiteSpace($ReleaseTitle)) {
        $ReleaseTitle
    } else {
        "Tools3000 $TargetTag"
    }
    $AtomicPublisher = Join-Path $ScriptDir "scripts\publish-github-release.mjs"
    if ((Test-Path -LiteralPath $AtomicPublisher -PathType Leaf) -and (Get-Command "node" -ErrorAction SilentlyContinue)) {
        $PublishNodeArgs = @(
            $AtomicPublisher,
            "--tag", $TargetTag,
            "--title", $ActualTitle,
            "--notes-file", $NotesFile,
            "--asset", $TargetSetup,
            "--asset", $TargetZip,
            "--asset", $ChecksumFile
        )
        if ($IsPreRelease) {
            $PublishNodeArgs += @("--prerelease", "--no-latest")
        }
        & node @PublishNodeArgs
        if ($LASTEXITCODE -ne 0) { throw "三步草稿原子发布 GitHub Release 失败！退出码: $LASTEXITCODE" }
    } else {
        # 无 Node.js 回退路径：依然先创建草稿再上传最后发布
        $ReleaseExists = $false
        try {
            gh release view $TargetTag 2>$null | Out-Null
            if ($LASTEXITCODE -eq 0) { $ReleaseExists = $true }
        } catch {}
        if ($ReleaseExists) {
            throw "GitHub Release $TargetTag 已存在；正式发布资产不可覆盖。"
        }
        if ($IsPreRelease) {
            gh release create $TargetTag $TargetSetup $TargetZip $ChecksumFile --draft --prerelease --title $ActualTitle --notes-file $NotesFile
            if ($LASTEXITCODE -ne 0) { throw "创建草稿 GitHub Pre-release 失败！" }
            gh release edit $TargetTag --draft=false --prerelease
            if ($LASTEXITCODE -ne 0) { throw "将草稿 GitHub Pre-release 切换为公开测试版失败！" }
        } else {
            gh release create $TargetTag $TargetSetup $TargetZip $ChecksumFile --draft --title $ActualTitle --notes-file $NotesFile
            if ($LASTEXITCODE -ne 0) { throw "创建草稿 GitHub Release 失败！" }
            gh release edit $TargetTag --draft=false --latest
            if ($LASTEXITCODE -ne 0) { throw "将草稿 GitHub Release 切换为正式版失败！" }
        }
    }
    Write-Host "[OK] GitHub Release 原子发布并验真成功！" -ForegroundColor Green

    # 11.5 Cloudflare R2 国内高速镜像自动同步（同步支持正式版与 -PreRelease 测试版；未配 R2 凭据自动优雅跳过）
    $R2Uploader = Join-Path $ScriptDir "scripts\upload-r2-release.mjs"
    if ((Test-Path -LiteralPath $R2Uploader -PathType Leaf) -and (Get-Command "node" -ErrorAction SilentlyContinue)) {
        Write-Host "[R2] 检测 Cloudflare R2 镜像同步配置 ($TargetTag)..." -ForegroundColor Cyan
        $R2UploadArgs = @(
            $R2Uploader,
            "--tag", $TargetTag,
            "--asset", $TargetSetup,
            "--asset", $TargetZip,
            "--asset", $ChecksumFile
        )
        & node @R2UploadArgs
        if ($LASTEXITCODE -ne 0) {
            Write-Host "[WARN] Cloudflare R2 镜像同步失败（退出码: $LASTEXITCODE），不影响已发布的 GitHub Release；可稍后手动执行 scripts/upload-r2-release.mjs 补传。" -ForegroundColor Yellow
        }
    } else {
        Write-Host "[INFO] 未检测到 Node.js 或 R2 同步脚本，跳过 Cloudflare R2 镜像同步" -ForegroundColor Yellow
    }
} elseif ($LocalOnly) {
    Write-Host "[INFO] [LocalOnly] 跳过 GitHub Release 官方发布" -ForegroundColor Yellow
}

# 12. Trunk-Based 短期语义分支用完即删；Pre-release 停留在当前长期演进分支（如 next）不切 main、不删分支
$ActiveBranchNow = (git branch --show-current).Trim()
if (-not $IsPreRelease -and $ActiveBranchNow -ne "main") {
    git checkout main
    if ($LASTEXITCODE -ne 0) { throw "切回 main 分支失败！" }
}

if (-not $IsPreRelease -and $OriginalBranch -ne "main" -and -not $KeepSourceBranch) {
    Write-Host "[GIT] 按 Trunk-Based 规范清理已完全合并的短期分支: $OriginalBranch" -ForegroundColor Cyan
    if (-not $LocalOnly) {
        $RemoteSourceBranch = @(git @GitNetArgs ls-remote --heads origin $OriginalBranch)
        if ($LASTEXITCODE -eq 0 -and $RemoteSourceBranch.Count -gt 0) {
            git @GitNetArgs push origin --delete $OriginalBranch
            if ($LASTEXITCODE -ne 0) {
                Write-Host "[WARN] 远端分支 origin/$OriginalBranch 删除失败（不影响已发布的 $TargetTag）" -ForegroundColor Yellow
            } else {
                Write-Host "[OK] 已删除远端已合并分支: origin/$OriginalBranch" -ForegroundColor Green
            }
        }
    }
    git branch -d $OriginalBranch
    if ($LASTEXITCODE -ne 0) {
        Write-Host "[WARN] 本地分支 $OriginalBranch 未被安全删除（请手动核查合并状态）" -ForegroundColor Yellow
    } else {
        Write-Host "[OK] 已删除本地已合并分支: $OriginalBranch" -ForegroundColor Green
    }
}

$FinalBranch = "main"
if (-not [string]::IsNullOrWhiteSpace($NextFeatureBranch)) {
    $FinalBranch = $NextFeatureBranch
    Write-Host "[GIT] 切换至指定的下一阶段专题分支: $FinalBranch" -ForegroundColor Cyan
    git show-ref --verify --quiet "refs/heads/$FinalBranch"
    $NextFeatureBranchExists = $LASTEXITCODE -eq 0
    if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 1) {
        throw "检查后续分支 $FinalBranch 失败！"
    }
    if ($NextFeatureBranchExists) {
        git checkout $FinalBranch
        if ($LASTEXITCODE -ne 0) { throw "切换至已有分支 $FinalBranch 失败！" }
        git merge main
        if ($LASTEXITCODE -ne 0) { throw "将 main 合并至已有分支 $FinalBranch 失败！" }
    } else {
        git checkout -b $FinalBranch main
        if ($LASTEXITCODE -ne 0) { throw "创建后续分支 $FinalBranch 失败！" }
    }
    if (-not $LocalOnly) {
        git @GitNetArgs push origin -u $FinalBranch
        if ($LASTEXITCODE -ne 0) { throw "推送后续分支 $FinalBranch 失败！" }
    }
} elseif (-not $IsPreRelease -and $OriginalBranch -ne "main" -and $KeepSourceBranch) {
    $FinalBranch = $OriginalBranch
    Write-Host "[GIT] 按 -KeepSourceBranch 保留并切回原分支: $OriginalBranch" -ForegroundColor Cyan
    git checkout $OriginalBranch
    if ($LASTEXITCODE -ne 0) { throw "切回原分支 $OriginalBranch 失败！" }
    git merge main
    if ($LASTEXITCODE -ne 0) { throw "将 main 同步回原分支 $OriginalBranch 失败！" }
} else {
    $FinalBranch = (git branch --show-current).Trim()
}

if ($Install) {
    $CliInstallerScript = Join-Path $ScriptDir "packaging\installer\install.ps1"
    if (Test-Path -LiteralPath $CliInstallerScript -PathType Leaf) {
        Write-Host "[INSTALL] 正在将正式发布版 $TargetTag 静默同步安装至本机..." -ForegroundColor Cyan
        & pwsh -NoProfile -ExecutionPolicy Bypass -File $CliInstallerScript
        if ($LASTEXITCODE -ne 0) {
            Write-Host "[WARN] 本机同步安装返回非零退出码 ($LASTEXITCODE)，不影响已完成的正式发布" -ForegroundColor Yellow
        }
    }
}

$ReleaseStopwatch.Stop()
$TotalReleaseSec = [math]::Round($ReleaseStopwatch.Elapsed.TotalSeconds, 1)
Write-Host "=======================================================" -ForegroundColor Green
Write-Host " [OK] Tools3000 $TargetTag 本地权威自动化发版流水线执行完毕！ (总耗时: ${TotalReleaseSec}s)" -ForegroundColor Green
Write-Host " - 最新安装包: $ExpectedSetupExe" -ForegroundColor Green
Write-Host " - 最新便携包: $ExpectedPortableZip" -ForegroundColor Green
Write-Host " - 发布资产库: release_assets" -ForegroundColor Green
Write-Host " - GitHub 发布页: https://github.com/yuan278501381/Tools3000/releases/tag/$TargetTag" -ForegroundColor Green
Write-Host " - 当前所在分支: $FinalBranch" -ForegroundColor Green
Write-Host "=======================================================" -ForegroundColor Green
} finally {
    Exit-WorkspacePipelineLock $PipelineLock
}
