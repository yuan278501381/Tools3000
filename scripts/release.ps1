<#
.SYNOPSIS
    Tools3000 本地预发试跑与云端发版总控脚本 (DevOps Release Control)
.DESCRIPTION
    严格执行「本地试跑验证 (-StageOnly -Install) + 云端可信正式发版 (-CloudRelease)」双阶段分离架构：
    - 本地试跑 (-StageOnly -Install)：在当前短期专题分支完成版本号预升、全量编译、本地签名、
      Defender 扫描、实机冒烟与 E2E，并静默安装到本机供实测（全程不触碰 main / Tag / GitHub）；
    - 云端正式发版 (-CloudRelease)：实测通过后，校验版本与静态门禁 -> 非快进合并至 main ->
      推送 origin/main -> 清理已合并短期分支 -> 触发 GitHub Actions `.github/workflows/release.yml`
      由官方托管云端环境透明构建并产出 Ed25519 SHA256SUMS.txt.sig + SLSA Build Provenance + 不可变 Release。
    - 安全硬门禁：已彻底移除历史本地 `-Promote` 晋升逻辑，并代码级禁止从本机直接向 GitHub 发布 Stable 正式版
      （本机无云端 Ed25519 私钥，直发缺失 SHA256SUMS.txt.sig 会导致存量安装版应用内更新验签熔断）。
.EXAMPLE
    pwsh scripts/release.ps1 -StageOnly -Install  # 本地预发试跑：在当前分支按目标版本构建、全量门禁并装机实测
    pwsh scripts/release.ps1 -CloudRelease        # 正式云发版（100% 全量）：合并 main、清理分支并触发 GitHub Actions 云发版流水线
    pwsh scripts/release.ps1 -CloudRelease -RolloutPercent 10  # 正式云灰度发版（10% 放量，不标 Latest，不改 Scoop/Winget）
    pwsh scripts/release.ps1 -CloudBeta           # 云端 Beta 预发布：在当前已推送短分支或 main 直接产出签名 Beta 4 件套（绝不合并污染 main）
    pwsh scripts/release.ps1 -StageOnly -Bump Minor -Install
    pwsh scripts/release.ps1 -PreRelease          # 本地发布 GitHub Pre-release 尝鲜测试版（不合入 main）
#>
param(
    [ValidateSet("Patch", "Minor", "Major")]
    [string]$Bump = "Patch",
    [string]$Version = "",
    [Alias("Title")]
    [string]$ReleaseTitle = "",
    [string]$NextFeatureBranch = "",
    [switch]$StageOnly = $false,             # 本地预发试跑模式：在当前分支完成单次构建/签名/冒烟/E2E，不触碰 main/Tag/GitHub
    [switch]$CloudRelease = $false,          # 官方云发版模式：校验门禁 -> --no-ff 合入 main -> 推送 -> 清理短分支 -> 触发 GitHub Actions release.yml
    [switch]$CloudBeta = $false,             # 官方云端 Beta 预发布模式：在当前已推送短分支或 main 直接触发 release.yml (release_stage=beta)，绝不合并污染 main
    [ValidateRange(1, 100)]
    [int]$RolloutPercent = 100,              # -CloudRelease 灰度放量百分比（默认 100 -> stable-full；1..99 -> stable-rollout）
    [ValidateSet("x64", "arm64")]
    [string]$CloudArch = "x64",              # -CloudRelease / -CloudBeta 触发云端流水线的目标架构
    [ValidateSet("github-attestation", "release-signing", "bridge-self-sign")]
    [string]$CloudSigningPolicy = "github-attestation", # -CloudRelease / -CloudBeta 触发云端流水线的信任与签名策略
    [switch]$Install = $false,               # 本地试跑构建完成后自动静默安装至本机供实测
    [switch]$KeepSourceBranch = $false,      # 保留已合并的源专题分支（默认按 Trunk-Based 规范发版后自动清理）
    [switch]$LocalOnly = $false,             # 仅本地演练发版 (不推送到远端 Git，不发布 GitHub Release)
    [switch]$SkipGitHubPublish = $false,     # 跳过 GitHub Release 网页发布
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

$ActivePrimaryModes = @($StageOnly, $CloudRelease, $CloudBeta) | Where-Object { $_ }
if ($ActivePrimaryModes.Count -gt 1) {
    throw "参数冲突：-StageOnly、-CloudRelease 与 -CloudBeta 互斥，不可同时指定。"
}
if ($CloudRelease -and ($PreRelease -or $LocalOnly -or $CleanBuild)) {
    throw "参数冲突：-CloudRelease 专用于触发正式版 GitHub Actions 云发版，不可与 -PreRelease / -LocalOnly / -CleanBuild 联用。"
}
if ($CloudBeta -and ($LocalOnly -or $CleanBuild)) {
    throw "参数冲突：-CloudBeta 专用于触发云端 Beta 预发布流水线，不可与 -LocalOnly / -CleanBuild 联用。"
}
if ($PSBoundParameters.ContainsKey("RolloutPercent") -and $RolloutPercent -ne 100 -and -not $CloudRelease) {
    throw "参数冲突：-RolloutPercent ($RolloutPercent) 仅在 -CloudRelease 正式云发版模式下生效。"
}

# 硬门禁：正式版（Stable）禁止从本机直接发布至 GitHub Release，必须统一走 GitHub Actions 云端流水线！
$IsLocalDirectStablePublish = (-not $StageOnly) -and (-not $CloudRelease) -and (-not $CloudBeta) -and (-not $LocalOnly) -and (-not $PreRelease) -and (-not $SkipGitHubPublish) -and (-not ($Version -match '-(alpha|beta|rc)\.\d+$'))
if ($IsLocalDirectStablePublish) {
    throw "安全拦截：Stable 正式版已禁止从本机直接发布至 GitHub Release（本机产物缺少云端 Ed25519 SHA256SUMS.txt.sig 与 SLSA 证明，会导致存量客户端应用内更新验签熔断）。请使用：1) 本地试跑 pwsh scripts/release.ps1 -StageOnly -Install；2) 正式发版 pwsh scripts/release.ps1 -CloudRelease（走 .github/workflows/release.yml 云端流水线）。"
}

# 硬门禁：所有本地公开发布路径（如 -PreRelease 公开测试版）在修改 VERSION / Git / Tag 前必须具备 Ed25519 签发能力，
# 杜绝在 GitHub Immutable Release 转正后缺失 SHA256SUMS.txt.sig 导致应用内自动更新断链。
$ManifestSigner = Join-Path $ScriptDir "scripts\sign-release-manifest.mjs"
$RequiresPublishedSig = (-not $StageOnly) -and (-not $CloudRelease) -and (-not $CloudBeta) -and (-not $LocalOnly) -and (-not $SkipGitHubPublish)
if ($RequiresPublishedSig) {
    if (-not (Test-Path -LiteralPath $ManifestSigner -PathType Leaf)) {
        throw "安全拦截：找不到官方清单签名脚本 ($ManifestSigner)，禁止公开发布缺少 SHA256SUMS.txt.sig 的版本。"
    }
    if (-not (Get-Command "node" -ErrorAction SilentlyContinue)) {
        throw "安全拦截：未检测到 Node.js，无法执行 scripts/sign-release-manifest.mjs 签发与验签 SHA256SUMS.txt.sig。"
    }
    if ([string]::IsNullOrWhiteSpace($env:RELEASE_ED25519_PRIVATE_KEY)) {
        throw "安全拦截：公开发布（含 -PreRelease 测试版）必须配置环境变量 RELEASE_ED25519_PRIVATE_KEY 以签发 SHA256SUMS.txt.sig（应用内自动更新验签必需）；若仅本地预演请使用 -StageOnly 或 -LocalOnly。"
    }
}

. (Join-Path $PSScriptRoot "ReleaseArtifacts.ps1")
. (Join-Path $PSScriptRoot "ReleaseHelpers.ps1")
. (Join-Path $PSScriptRoot "WorkspaceLock.ps1")

$GitNetArgs = @(Get-GitNetworkExtraArgs)
$PipelineLock = Enter-WorkspacePipelineLock -ProjectRoot $ScriptDir -OwnerName "release.ps1"
$UseNoTestCache = $NoTestCache -or $CleanBuild
try {

Write-Host "=======================================================" -ForegroundColor Cyan
$ModeLabel = if ($StageOnly) {
    "本地预发试跑 (-StageOnly)"
} elseif ($CloudRelease) {
    if ($RolloutPercent -lt 100) {
        "GitHub Actions 官方云灰度发版 (-CloudRelease · Rollout=${RolloutPercent}%)"
    } else {
        "GitHub Actions 官方云发版 (-CloudRelease · 100% 全量)"
    }
} elseif ($CloudBeta) {
    "GitHub Actions 官方云端 Beta 预发布 (-CloudBeta)"
} elseif ($PreRelease) {
    "Pre-release 尝鲜测试版 (-PreRelease)"
} else {
    "本地演练构建 (-LocalOnly)"
}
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

# ── 模式分流：-CloudRelease 官方云发版通道 vs 本地试跑 / Pre-release 构建通道 ─────────
$VersionFile = Join-Path $ScriptDir "VERSION"
if (-not (Test-Path -LiteralPath $VersionFile)) {
    throw "缺少版本单一事实源: $VersionFile"
}
$CurrentVersion = (Get-Content -LiteralPath $VersionFile -Raw).Trim()
$ReleaseDir = Join-Path $ScriptDir "release_assets"
$HashTableRows = @()

if ($CloudRelease) {
    $TargetVersion = if (-not [string]::IsNullOrWhiteSpace($Version)) { $Version.Trim().TrimStart('v') } else { $CurrentVersion }
    $ParsedTarget = Parse-Tools3000SemVer -VersionText $TargetVersion
    if ($null -eq $ParsedTarget -or $ParsedTarget.IsPreRelease) {
        throw "安全拦截：-CloudRelease 仅允许发布稳定正式版 SemVer (X.Y.Z)，当前值: $TargetVersion"
    }
    if ($TargetVersion -ne $CurrentVersion) {
        throw "版本不一致：VERSION 文件为 $CurrentVersion，与指定云发版本 $TargetVersion 不符；请先通过 -StageOnly 预升版本并提交。"
    }
    $TargetTag = "v$TargetVersion"
    $NotesFile = Join-Path $ScriptDir "docs\RELEASE_NOTES_$TargetTag.md"
    if (-not (Test-Path -LiteralPath $NotesFile -PathType Leaf) -or [string]::IsNullOrWhiteSpace((Get-Content -LiteralPath $NotesFile -Raw))) {
        throw "缺少非空双语发布说明文件：$NotesFile，请补齐并提交后再执行 -CloudRelease。"
    }

    Write-Host "[CLOUD] 正在执行云发版前置版本与静态规范门禁 ($TargetTag)..." -ForegroundColor Cyan
    & pwsh -File (Join-Path $ScriptDir "scripts\verify-version.ps1") -Tag $TargetTag
    if ($LASTEXITCODE -ne 0) { throw "版本号单一事实源校验 (verify-version.ps1) 失败！" }
    & node (Join-Path $ScriptDir "scripts\gates\run-static-gates.mjs")
    if ($LASTEXITCODE -ne 0) { throw "静态质量门禁 (run-static-gates.mjs) 失败！" }

    # 校验远端尚不存在已发布的不可变正式版
    $ExistingReleaseJson = ""
    $GhCheckExit = 1
    try {
        $ExistingReleaseJson = (gh api "repos/yuan278501381/Tools3000/releases/tags/$TargetTag" 2>$null | Out-String)
        $GhCheckExit = $LASTEXITCODE
    } catch {
        $GhCheckExit = 1
    }
    $global:LASTEXITCODE = 0
    if ($GhCheckExit -eq 0 -and -not [string]::IsNullOrWhiteSpace($ExistingReleaseJson)) {
        $RelObj = $ExistingReleaseJson | ConvertFrom-Json
        if ($RelObj.draft -eq $false) {
            throw "安全拦截：不可变正式版 GitHub Release $TargetTag 已存在 (id=$($RelObj.id))，请升级 VERSION 后再触发云发版！"
        }
    }

    if ($OriginalBranch -ne "main") {
        Write-Host "[GIT] 切换至 main 分支并执行 --no-ff 显式合并 ($OriginalBranch -> main)..." -ForegroundColor Cyan
        git checkout main
        if ($LASTEXITCODE -ne 0) { throw "切换至 main 分支失败！" }
        git merge --no-ff $OriginalBranch -m "merge($OriginalBranch): 合并 $OriginalBranch 分支至 main 分支，准备云端发布 $TargetTag 正式版"
        if ($LASTEXITCODE -ne 0) { throw "合并至 main 分支失败！" }
    }

    Write-Host "[GIT] 正在推送 main 至远程 GitHub（Tag 与不可变 Release 将由云端流水线自动签发）..." -ForegroundColor Cyan
    git @GitNetArgs push origin main
    if ($LASTEXITCODE -ne 0) { throw "推送 main 分支失败！" }

    if ($OriginalBranch -ne "main" -and -not $KeepSourceBranch) {
        $RemoteSourceBranch = @(git @GitNetArgs ls-remote --heads origin $OriginalBranch)
        if ($LASTEXITCODE -eq 0 -and $RemoteSourceBranch.Count -gt 0) {
            git @GitNetArgs push origin --delete $OriginalBranch
            if ($LASTEXITCODE -ne 0) {
                Write-Host "[WARN] 远端分支 origin/$OriginalBranch 删除失败（不影响云发版触发）" -ForegroundColor Yellow
            }
        }
        git branch -d $OriginalBranch
        if ($LASTEXITCODE -ne 0) {
            Write-Host "[WARN] 本地分支 $OriginalBranch 未被安全删除（请手动核查）" -ForegroundColor Yellow
        } else {
            Write-Host "[OK] 已按 Trunk-Based 规范清理已合并短期分支: $OriginalBranch" -ForegroundColor Green
        }
    }

    $CloudReleaseStage = if ($RolloutPercent -lt 100) { "stable-rollout" } else { "stable-full" }
    Write-Host "[CLOUD] 正在触发 GitHub Actions 官方云发版流水线 (.github/workflows/release.yml | stage=$CloudReleaseStage | rollout=${RolloutPercent}%)..." -ForegroundColor Cyan
    $GhWorkflowArgs = @(
        "workflow", "run", "release.yml",
        "--repo", "yuan278501381/Tools3000",
        "--ref", "main",
        "-f", "version=$TargetVersion",
        "-f", "arch=$CloudArch",
        "-f", "signing_policy=$CloudSigningPolicy",
        "-f", "release_stage=$CloudReleaseStage",
        "-f", "publish_release=true"
    )
    if ($CloudReleaseStage -eq "stable-rollout") {
        $GhWorkflowArgs += @("-f", "rollout_percent=$RolloutPercent")
    }
    & gh @GhWorkflowArgs
    if ($LASTEXITCODE -ne 0) {
        throw "触发 GitHub Actions 云发版流水线失败！退出码: $LASTEXITCODE"
    }

    $ReleaseStopwatch.Stop()
    $CloudSec = [math]::Round($ReleaseStopwatch.Elapsed.TotalSeconds, 1)
    Write-Host "=======================================================" -ForegroundColor Green
    Write-Host " [OK] Tools3000 $TargetTag 已成功提交至 GitHub Actions 官方云发版流水线！(耗时: ${CloudSec}s)" -ForegroundColor Green
    Write-Host " - 目标架构与策略: $CloudArch · $CloudSigningPolicy · stage=$CloudReleaseStage (rollout=${RolloutPercent}%)" -ForegroundColor Green
    Write-Host " - 流水线监控页: https://github.com/yuan278501381/Tools3000/actions/workflows/release.yml" -ForegroundColor Green
    if ($CloudReleaseStage -eq "stable-rollout") {
        Write-Host " - 灰度隔离保障: 产出官方 4 件套 + SLSA 溯源并自动按 ${RolloutPercent}% 开启网关放量；暂不标 GitHub Latest，不修改 Scoop/Winget" -ForegroundColor Green
        Write-Host " - 后续灰度运维: pwsh scripts/rollout.ps1 -Action set-percent|halt|promote -Tag $TargetTag" -ForegroundColor Cyan
    } else {
        Write-Host " - 云端将自动产出 4 件套（Setup.exe / Portable.zip / SHA256SUMS.txt / SHA256SUMS.txt.sig）+ SLSA 溯源证明 + Scoop/Winget + Tag" -ForegroundColor Green
    }
    Write-Host " - 当前所在分支: main" -ForegroundColor Green
    Write-Host "=======================================================" -ForegroundColor Green
    return
}

if ($CloudBeta) {
    $TargetVersion = if (-not [string]::IsNullOrWhiteSpace($Version)) { $Version.Trim().TrimStart('v') } else { $CurrentVersion }
    $ParsedTarget = Parse-Tools3000SemVer -VersionText $TargetVersion
    if ($null -eq $ParsedTarget -or -not $ParsedTarget.IsPreRelease) {
        throw "安全拦截：-CloudBeta 仅允许发布预发布版 SemVer (X.Y.Z-(alpha|beta|rc).N)，当前值: $TargetVersion。请先升级 VERSION（如 -StageOnly -PreRelease）并提交后再触发云端 Beta。"
    }
    if ($TargetVersion -ne $CurrentVersion) {
        throw "版本不一致：VERSION 文件为 $CurrentVersion，与指定云端 Beta 版本 $TargetVersion 不符；请先同步提交 VERSION 后再触发 -CloudBeta。"
    }
    if ($OriginalBranch -ne "main" -and $OriginalBranch -notmatch '^(feat|fix|beta)/.+') {
        throw "分支拦截：-CloudBeta 仅允许从 main 或 feat/* / fix/* / beta/* 分支触发（与 release.yml 门禁一致），当前分支: $OriginalBranch"
    }

    $TargetTag = "v$TargetVersion"
    $NotesFile = Join-Path $ScriptDir "docs\RELEASE_NOTES_$TargetTag.md"
    if (-not (Test-Path -LiteralPath $NotesFile -PathType Leaf) -or [string]::IsNullOrWhiteSpace((Get-Content -LiteralPath $NotesFile -Raw))) {
        throw "缺少非空双语发布说明文件：$NotesFile，请补齐并提交至当前分支后再执行 -CloudBeta。"
    }

    Write-Host "[CLOUD-BETA] 正在执行云端 Beta 前置版本与静态规范门禁 ($TargetTag @ $OriginalBranch)..." -ForegroundColor Cyan
    & pwsh -File (Join-Path $ScriptDir "scripts\verify-version.ps1") -Tag $TargetTag
    if ($LASTEXITCODE -ne 0) { throw "版本号单一事实源校验 (verify-version.ps1) 失败！" }
    & node (Join-Path $ScriptDir "scripts\gates\run-static-gates.mjs")
    if ($LASTEXITCODE -ne 0) { throw "静态质量门禁 (run-static-gates.mjs) 失败！" }

    # 校验当前分支已推送至 origin 且与本地 HEAD 字节一致（绝不合并或触碰 main）
    $LocalHeadSha = (git rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($LocalHeadSha)) {
        throw "无法读取本地 HEAD 提交哈希。"
    }
    $RemoteBranchLines = @(git @GitNetArgs ls-remote --heads origin "refs/heads/$OriginalBranch")
    if ($LASTEXITCODE -ne 0) {
        throw "查询远端分支 origin/$OriginalBranch 失败！"
    }
    $RemoteHeadSha = if ($RemoteBranchLines.Count -gt 0) { ([string]$RemoteBranchLines[0]).Split("`t")[0].Trim() } else { "" }
    if ([string]::IsNullOrWhiteSpace($RemoteHeadSha) -or $RemoteHeadSha -ne $LocalHeadSha) {
        throw "分支未同步：远端 origin/$OriginalBranch ($RemoteHeadSha) 与本地 HEAD ($LocalHeadSha) 不一致。请先运行 'git push -u origin $OriginalBranch' 后再执行 -CloudBeta。"
    }

    # 校验远端尚不存在已发布的不可变同 Tag Release
    $ExistingReleaseJson = ""
    $GhCheckExit = 1
    try {
        $ExistingReleaseJson = (gh api "repos/yuan278501381/Tools3000/releases/tags/$TargetTag" 2>$null | Out-String)
        $GhCheckExit = $LASTEXITCODE
    } catch {
        $GhCheckExit = 1
    }
    $global:LASTEXITCODE = 0
    if ($GhCheckExit -eq 0 -and -not [string]::IsNullOrWhiteSpace($ExistingReleaseJson)) {
        $RelObj = $ExistingReleaseJson | ConvertFrom-Json
        if ($RelObj.draft -eq $false) {
            throw "安全拦截：不可变 GitHub Release $TargetTag 已存在 (id=$($RelObj.id))，请递增预发布版本号后再触发 -CloudBeta！"
        }
    }

    Write-Host "[CLOUD-BETA] 正在触发 GitHub Actions 云端 Beta 预发布流水线 (.github/workflows/release.yml | ref=$OriginalBranch | stage=beta)..." -ForegroundColor Cyan
    & gh workflow run release.yml `
        --repo yuan278501381/Tools3000 `
        --ref $OriginalBranch `
        -f "version=$TargetVersion" `
        -f "arch=$CloudArch" `
        -f "signing_policy=$CloudSigningPolicy" `
        -f "release_stage=beta" `
        -f "publish_release=true"
    if ($LASTEXITCODE -ne 0) {
        throw "触发 GitHub Actions 云端 Beta 流水线失败！退出码: $LASTEXITCODE"
    }

    $ReleaseStopwatch.Stop()
    $BetaSec = [math]::Round($ReleaseStopwatch.Elapsed.TotalSeconds, 1)
    Write-Host "=======================================================" -ForegroundColor Green
    Write-Host " [OK] Tools3000 $TargetTag 已成功提交至 GitHub Actions 云端 Beta 预发布流水线！(耗时: ${BetaSec}s)" -ForegroundColor Green
    Write-Host " - 触发分支 (未合并污染 main): $OriginalBranch" -ForegroundColor Green
    Write-Host " - 目标架构与策略: $CloudArch · $CloudSigningPolicy · stage=beta" -ForegroundColor Green
    Write-Host " - 流水线监控页: https://github.com/yuan278501381/Tools3000/actions/workflows/release.yml" -ForegroundColor Green
    Write-Host " - 云端将产出官方 Beta 4 件套（含 Ed25519 SHA256SUMS.txt.sig + SLSA），标记 prerelease=true / make_latest=false，不修改 Scoop/Winget" -ForegroundColor Green
    Write-Host " - 如需紧急熔断 Beta 通道: pwsh scripts/rollout.ps1 -Action halt -Channel beta -Reason `"说明`"" -ForegroundColor Cyan
    Write-Host "=======================================================" -ForegroundColor Green
    return
}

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

# 同步更新仓库根统一 Rust Workspace 版本号（Cargo.toml [workspace.package] 与 Cargo.lock 全部自有成员包）
$RootCargoTomlPath = Join-Path $ScriptDir "Cargo.toml"
if (Test-Path -LiteralPath $RootCargoTomlPath) {
    $rootCargoRaw = [System.IO.File]::ReadAllText($RootCargoTomlPath, [System.Text.Encoding]::UTF8)
    $rootCargoUpdated = [regex]::Replace(
        $rootCargoRaw,
        '(?ms)(^\[workspace\.package\][^\[]*?^version\s*=\s*")[^"]+(")',
        "`${1}$TargetVersion`${2}",
        1
    )
    if ($rootCargoUpdated -eq $rootCargoRaw -and $rootCargoRaw -notmatch "(?ms)^\[workspace\.package\][^\[]*?^version\s*=\s*`"$([regex]::Escape($TargetVersion))`"") {
        throw "无法在根目录 Cargo.toml 中定位 [workspace.package] version 字段！"
    }
    Write-TextIfChanged -Path $RootCargoTomlPath -Original $rootCargoRaw -Updated $rootCargoUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] Cargo.toml [workspace.package] version 已同步为: $TargetVersion" -ForegroundColor Green
}

$WorkspaceVersionedPkgPattern = '(?ms)(name\s*=\s*"tools3000_(?:picasa_viewer|window_kit|clipboard_ui|cli|gpui_host|design_tokens|ipc_client|settings_model|todo_engine|win32_shell)"\r?\nversion\s*=\s*")[^"]+(")'
$RootCargoLockPath = Join-Path $ScriptDir "Cargo.lock"
if (Test-Path -LiteralPath $RootCargoLockPath) {
    $rootLockRaw = [System.IO.File]::ReadAllText($RootCargoLockPath, [System.Text.Encoding]::UTF8)
    $rootLockUpdated = [regex]::Replace($rootLockRaw, $WorkspaceVersionedPkgPattern, "`${1}$TargetVersion`${2}")
    Write-TextIfChanged -Path $RootCargoLockPath -Original $rootLockRaw -Updated $rootLockUpdated -Encoding $Utf8NoBom
    Write-Host "[OK] Cargo.lock 全仓自有成员包 version 已同步为: $TargetVersion" -ForegroundColor Green
}

# 同步更新 Rust 各原生可执行/动态库 Windows 版本资源（.rc / .manifest）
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
if (Test-Path -LiteralPath $RootCargoTomlPath) { $FilesToStage += "Cargo.toml" }
if (Test-Path -LiteralPath $RootCargoLockPath) { $FilesToStage += "Cargo.lock" }
if (Test-Path -LiteralPath $ViewerRcPath) { $FilesToStage += "src/viewer/viewer.rc" }
if (Test-Path -LiteralPath $ViewerManifestPath) { $FilesToStage += "src/viewer/viewer.manifest" }
if (Test-Path -LiteralPath $WindowKitRcPath) { $FilesToStage += "src/window_kit/window_kit.rc" }
if (Test-Path -LiteralPath $WindowKitManifestPath) { $FilesToStage += "src/window_kit/window_kit.manifest" }
if (Test-Path -LiteralPath $ClipboardUiRcPath) { $FilesToStage += "src/clipboard_ui/clipboard_ui.rc" }
if (Test-Path -LiteralPath $GpuiHostRcPath) { $FilesToStage += "src/ui_gpui/gpui_host/gpui_host.rc" }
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

$DeployArgs = @("-ExecutionPolicy", "Bypass", "-File", ".\deploy.ps1", "-RequireSigning", "-SkipPreStaticGates")
if ($StageOnly) {
    # 本地预发试跑跳过耗时的 282MB Symbols PDB ZIP 重压缩（保留 build/ 原生 .pdb 随时可调试），加速 ~45s
    $DeployArgs += "-SkipSymbolsArchive"
}
if ($CleanBuild) {
    $DeployArgs += "-CleanBuild"
} elseif ($NoTestCache -and -not $StageAPrunedCache) {
    $DeployArgs += "-NoTestCache"
}
$PrevCargoLto = $env:CARGO_PROFILE_RELEASE_LTO
$PrevCargoInc = $env:CARGO_PROFILE_RELEASE_INCREMENTAL
try {
    if (-not $StageOnly) {
        # 正式对外直发强制开启 ThinLTO，确保包体与优化对齐云端正式版；本地 -StageOnly 试跑沿用 Cargo.toml 极速增量配置
        $env:CARGO_PROFILE_RELEASE_LTO = "thin"
        $env:CARGO_PROFILE_RELEASE_INCREMENTAL = "false"
    }
    & pwsh @DeployArgs
    if ($LASTEXITCODE -ne 0) { throw "构建部署门禁失败，终止发版！" }
} finally {
    if ($null -eq $PrevCargoLto) { Remove-Item Env:CARGO_PROFILE_RELEASE_LTO -ErrorAction SilentlyContinue } else { $env:CARGO_PROFILE_RELEASE_LTO = $PrevCargoLto }
    if ($null -eq $PrevCargoInc) { Remove-Item Env:CARGO_PROFILE_RELEASE_INCREMENTAL -ErrorAction SilentlyContinue } else { $env:CARGO_PROFILE_RELEASE_INCREMENTAL = $PrevCargoInc }
}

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
$ChecksumContent = ($Checksums -join "`n") + "`n"
[System.IO.File]::WriteAllText($ChecksumFile, $ChecksumContent, [System.Text.Encoding]::ASCII)

$ChecksumSigFile = "$ReleaseDir\SHA256SUMS.txt.sig"
if (-not [string]::IsNullOrWhiteSpace($env:RELEASE_ED25519_PRIVATE_KEY)) {
    if (-not (Test-Path -LiteralPath $ManifestSigner -PathType Leaf)) {
        throw "找不到官方清单签名脚本: $ManifestSigner"
    }
    if (-not (Get-Command "node" -ErrorAction SilentlyContinue)) {
        throw "未检测到 Node.js，无法执行 scripts/sign-release-manifest.mjs"
    }
    & node $ManifestSigner sign --manifest $ChecksumFile --out $ChecksumSigFile
    if ($LASTEXITCODE -ne 0) { throw "Ed25519 清单签名失败 (exit=$LASTEXITCODE)！" }
    & node $ManifestSigner verify --manifest $ChecksumFile --sig $ChecksumSigFile --artifacts-dir $ReleaseDir
    if ($LASTEXITCODE -ne 0) { throw "Ed25519 清单签名与产物哈希闭环验签失败 (exit=$LASTEXITCODE)！" }
    Write-Host "[OK] 发布资产 4 件套已就绪并通过 Ed25519 清单签名与 SHA-256 闭环验签" -ForegroundColor Green
} elseif ($RequiresPublishedSig) {
    throw "安全拦截：缺少环境变量 RELEASE_ED25519_PRIVATE_KEY，无法生成 SHA256SUMS.txt.sig，拒绝公开发布！"
} else {
    $ChecksumSigFile = ""
    Write-Host "[OK] 本地试跑资产 3 件套已就绪并生成纯 ASCII SHA256 校验和（未配置 RELEASE_ED25519_PRIVATE_KEY，仅限本地试跑/演练）" -ForegroundColor Green
}

if ($StageOnly) {
    if ($Install) {
        $CliInstallerScript = Join-Path $ScriptDir "packaging\installer\install.ps1"
        if (Test-Path -LiteralPath $CliInstallerScript -PathType Leaf) {
            Write-Host "[INSTALL] 正在将本地试跑安装包静默安装至本机供实测: $TargetSetup" -ForegroundColor Cyan
            & pwsh -NoProfile -ExecutionPolicy Bypass -File $CliInstallerScript
            if ($LASTEXITCODE -ne 0) { throw "本地静默安装试跑版本失败！退出码: $LASTEXITCODE" }
        }
    }
    $ReleaseStopwatch.Stop()
    $StageSec = [math]::Round($ReleaseStopwatch.Elapsed.TotalSeconds, 1)
    Write-Host "=======================================================" -ForegroundColor Green
    Write-Host " [OK] Tools3000 $TargetTag 本地预发试跑构建与门禁全部通过！(耗时: ${StageSec}s)" -ForegroundColor Green
    Write-Host " - 当前分支 (未触碰 main): $OriginalBranch" -ForegroundColor Green
    Write-Host " - 试跑安装包: $TargetSetup" -ForegroundColor Green
    Write-Host " - 试跑便携包: $TargetZip" -ForegroundColor Green
    Write-Host " - 实测无误后执行: pwsh scripts/release.ps1 -CloudRelease  (合并 main 并触发 GitHub Actions 云端透明构建 + Ed25519 .sig + SLSA 正式发版)" -ForegroundColor Cyan
    Write-Host "=======================================================" -ForegroundColor Green
    return
}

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
    if ([string]::IsNullOrWhiteSpace($ChecksumSigFile) -or -not (Test-Path -LiteralPath $ChecksumSigFile -PathType Leaf)) {
        throw "发布前终审失败：缺少官方 Ed25519 签名文件 ($ChecksumSigFile)，禁止发布残缺的不可变 GitHub Release！"
    }
    & node $ManifestSigner verify --manifest $ChecksumFile --sig $ChecksumSigFile --artifacts-dir (Split-Path -Parent $ChecksumFile)
    if ($LASTEXITCODE -ne 0) { throw "发布前终审失败：SHA256SUMS.txt.sig 验签未通过 (exit=$LASTEXITCODE)！" }

    Write-Host "[GITHUB] 以不可变三步草稿原子流发布官方 GitHub Release ($TargetTag, 4 件套含 SHA256SUMS.txt.sig)..." -ForegroundColor Cyan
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
            "--asset", $ChecksumFile,
            "--asset", $ChecksumSigFile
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
            gh release create $TargetTag $TargetSetup $TargetZip $ChecksumFile $ChecksumSigFile --draft --prerelease --title $ActualTitle --notes-file $NotesFile
            if ($LASTEXITCODE -ne 0) { throw "创建草稿 GitHub Pre-release 失败！" }
            gh release edit $TargetTag --draft=false --prerelease
            if ($LASTEXITCODE -ne 0) { throw "将草稿 GitHub Pre-release 切换为公开测试版失败！" }
        } else {
            gh release create $TargetTag $TargetSetup $TargetZip $ChecksumFile $ChecksumSigFile --draft --title $ActualTitle --notes-file $NotesFile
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
            "--asset", $ChecksumFile,
            "--asset", $ChecksumSigFile
        )
        & node @R2UploadArgs
        if ($LASTEXITCODE -ne 0) {
            Write-Host "[WARN] Cloudflare R2 镜像同步失败（退出码: $LASTEXITCODE），不影响已发布的 GitHub Release；可稍后手动执行 scripts/upload-r2-release.mjs 补传。" -ForegroundColor Yellow
        }
    } else {
        Write-Host "[INFO] 未检测到 Node.js 或 R2 同步脚本，跳过 Cloudflare R2 镜像同步" -ForegroundColor Yellow
    }

    # 11.6 官方更新网关与公开统计缓存零延迟预热刷新（仅正式版；best-effort 失败仅记 [WARN]，绝不阻断发版）
    if (-not $IsPreRelease) {
        $StatsToken = [string]$env:TOOLS3000_STATS_TOKEN
        if (-not [string]::IsNullOrWhiteSpace($StatsToken)) {
            $StatsToken = $StatsToken.Trim()
            Write-Host "[GATEWAY] 检测到 TOOLS3000_STATS_TOKEN，正在强制刷新 api.tools3000.org Release 与公开统计缓存..." -ForegroundColor Cyan
            try {
                $RefreshResp = Invoke-RestMethod `
                    -Uri "https://api.tools3000.org/v1/admin/refresh-release" `
                    -Method Post `
                    -Headers @{ Authorization = "Bearer $StatsToken" } `
                    -TimeoutSec 15 `
                    -ErrorAction Stop
                $RefreshedVer = if ($RefreshResp -and $RefreshResp.latestVersion) { "v$($RefreshResp.latestVersion)" } else { $TargetTag }
                Write-Host "[OK] 官方更新网关与公开统计缓存已即时刷新至 $RefreshedVer" -ForegroundColor Green
            } catch {
                Write-Host "[WARN] 强制刷新官方更新网关缓存失败（$($_.Exception.Message)），不影响已发布的 $TargetTag；网关将在缓存 TTL 后自动同步。" -ForegroundColor Yellow
            }
        } else {
            Write-Host "[GATEWAY] 未配置 TOOLS3000_STATS_TOKEN，正在轻触 api.tools3000.org/v1/latest 预热网关缓存..." -ForegroundColor Cyan
            try {
                $WarmResp = Invoke-RestMethod `
                    -Uri "https://api.tools3000.org/v1/latest" `
                    -Method Get `
                    -TimeoutSec 15 `
                    -ErrorAction Stop
                $WarmTag = if ($WarmResp -and $WarmResp.tag_name) { [string]$WarmResp.tag_name } else { "unknown" }
                Write-Host "[OK] 已轻触预热官方更新网关 /v1/latest（当前返回: $WarmTag；配置 TOOLS3000_STATS_TOKEN 可实现零延迟强刷）" -ForegroundColor Green
            } catch {
                Write-Host "[WARN] 轻触预热官方更新网关失败（$($_.Exception.Message)），不影响已发布的 $TargetTag。" -ForegroundColor Yellow
            }
        }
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
