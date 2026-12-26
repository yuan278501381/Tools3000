#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Tools3000 零重编灰度放量、一键熔断与全量转正总控脚本 (Staged Rollout & Promotion Control)
.DESCRIPTION
    通过 api.tools3000.org /v1/admin/rollout 管理接口与 GitHub Immutable Release API，
    在不重新编译二进制的前提下，完成稳定版灰度放量调节、Beta/Rollout 通道一键熔断恢复，
    以及灰度验证通过后的 5 步零重编全量转正闭环：
      1. 核验目标正式版 Tag 已发布不可变 GitHub Release 且 4 件套资产完整齐全；
      2. 下载并解析权威 SHA256SUMS.txt 提取安装包与便携包 SHA-256；
      3. PATCH GitHub Release 元数据为 prerelease=false, make_latest="true"；
      4. 若工作区处于干净的 main 分支且未指定 -SkipPackageManifests，调用
         update-package-manifests.ps1 纯权威 SHA-256 模式同步并推送 Scoop/Winget 清单；
      5. 通知 api.tools3000.org 网关执行 promote 切流、清空灰度并秒刷 Edge Cache。
.EXAMPLE
    pwsh scripts/rollout.ps1 -Action status
    pwsh scripts/rollout.ps1 -Action set-percent -Tag v1.8.0 -Percent 10
    pwsh scripts/rollout.ps1 -Action set-percent -Percent 30
    pwsh scripts/rollout.ps1 -Action halt -Channel rollout -Reason "高崩溃率紧急熔断"
    pwsh scripts/rollout.ps1 -Action resume -Channel rollout
    pwsh scripts/rollout.ps1 -Action promote -Tag v1.8.0
    pwsh scripts/rollout.ps1 -Action refresh-beta -Tag v1.8.0-beta.1
    pwsh scripts/rollout.ps1 -Action clear
#>
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet("status", "set-percent", "halt", "resume", "promote", "clear", "refresh-beta")]
    [string]$Action,
    [string]$Tag = "",
    [Nullable[int]]$Percent = $null,
    [ValidateSet("rollout", "beta")]
    [string]$Channel = "rollout",
    [string]$Reason = "",
    [string]$GatewayBaseUrl = "",
    [string]$Repo = "yuan278501381/Tools3000",
    [switch]$SkipPackageManifests,
    [switch]$DryRun
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$RepoRoot = Split-Path -Parent $PSScriptRoot
$HelperScript = Join-Path $PSScriptRoot "rollout-helpers.mjs"
$ManifestUpdater = Join-Path $PSScriptRoot "update-package-manifests.ps1"
$ReleaseHelpersScript = Join-Path $PSScriptRoot "ReleaseHelpers.ps1"

if (-not (Test-Path -LiteralPath $HelperScript -PathType Leaf)) {
    throw "[ERROR] 缺少灰度辅助核心模块: $HelperScript"
}
if (-not (Get-Command "node" -ErrorAction SilentlyContinue)) {
    throw "[ERROR] 未检测到 Node.js，无法执行 scripts/rollout-helpers.mjs。"
}
if (Test-Path -LiteralPath $ReleaseHelpersScript -PathType Leaf) {
    . $ReleaseHelpersScript
}

function Invoke-RolloutHelper {
    param(
        [Parameter(Mandatory = $true)][string[]]$HelperArgs,
        [string]$StdinText = $null
    )
    $allArgs = @($HelperScript) + $HelperArgs
    if ($null -ne $StdinText) {
        $output = $StdinText | & node @allArgs
    } else {
        $output = & node @allArgs
    }
    if ($LASTEXITCODE -ne 0) {
        throw "rollout-helpers.mjs 执行失败 (exit=$LASTEXITCODE)"
    }
    return ($output -join "`n")
}

function Invoke-GatewayAdminApi {
    param(
        [Parameter(Mandatory = $true)][string]$Method,
        [Parameter(Mandatory = $true)][string]$Url,
        [object]$BodyObject = $null,
        [Parameter(Mandatory = $true)][string]$Token
    )
    $headers = @{
        Authorization = "Bearer $Token"
        Accept        = "application/json"
    }
    if ($Method -eq "POST") {
        $jsonBody = if ($null -ne $BodyObject) {
            $BodyObject | ConvertTo-Json -Depth 10 -Compress
        } else {
            "{}"
        }
        $utf8Bytes = [System.Text.Encoding]::UTF8.GetBytes($jsonBody)
        return Invoke-RestMethod `
            -Uri $Url `
            -Method Post `
            -Headers $headers `
            -ContentType "application/json; charset=utf-8" `
            -Body $utf8Bytes `
            -TimeoutSec 20 `
            -ErrorAction Stop
    }
    return Invoke-RestMethod `
        -Uri $Url `
        -Method Get `
        -Headers $headers `
        -TimeoutSec 20 `
        -ErrorAction Stop
}

function Show-GatewayStatus {
    param([object]$ResponseObj)
    if ($null -eq $ResponseObj) {
        Write-Host "[INFO] 网关返回空响应体。" -ForegroundColor Yellow
        return
    }
    $rawJson = $ResponseObj | ConvertTo-Json -Depth 10 -Compress
    $formatted = Invoke-RolloutHelper -HelperArgs @("format-status") -StdinText $rawJson
    Write-Host $formatted -ForegroundColor Cyan
}

# 1. 解析并严格校验网关请求契约（DryRun 模式同样 100% 校验全部参数边界）
$ResolvedBaseUrl = if (-not [string]::IsNullOrWhiteSpace($GatewayBaseUrl)) {
    $GatewayBaseUrl.Trim()
} elseif (-not [string]::IsNullOrWhiteSpace($env:TOOLS3000_GATEWAY_BASE_URL)) {
    $env:TOOLS3000_GATEWAY_BASE_URL.Trim()
} else {
    "https://api.tools3000.org"
}

$BuildArgs = @("build-request", "--action", $Action, "--gateway-base-url", $ResolvedBaseUrl)
if (-not [string]::IsNullOrWhiteSpace($Tag)) {
    $BuildArgs += @("--tag", $Tag.Trim())
}
if ($null -ne $Percent) {
    $BuildArgs += @("--percent", "$Percent")
}
if (-not [string]::IsNullOrWhiteSpace($Channel)) {
    $BuildArgs += @("--channel", $Channel)
}
if (-not [string]::IsNullOrWhiteSpace($Reason)) {
    $BuildArgs += @("--reason", $Reason)
}

$RequestPlanJson = Invoke-RolloutHelper -HelperArgs $BuildArgs
$RequestPlan = $RequestPlanJson | ConvertFrom-Json

if ($Action -eq "set-percent" -and $null -ne $Percent -and $Percent -eq 100) {
    Write-Host "[WARN] -Action set-percent -Percent 100 仅调整网关灰度比例，不会更新 GitHub Latest 或 Scoop/Winget；如需正式全量转正请执行 -Action promote -Tag <vX.Y.Z>。" -ForegroundColor Yellow
}

$StatsToken = if ($null -ne $env:TOOLS3000_STATS_TOKEN) { $env:TOOLS3000_STATS_TOKEN.Trim() } else { "" }
if (-not $DryRun -and [string]::IsNullOrWhiteSpace($StatsToken)) {
    throw "[ERROR] 缺少鉴权环境变量 TOOLS3000_STATS_TOKEN，无法访问 $($RequestPlan.url)。请设置 `$env:TOOLS3000_STATS_TOKEN 或使用 -DryRun 演练。"
}
if ($DryRun -and [string]::IsNullOrWhiteSpace($StatsToken)) {
    Write-Host "[INFO] [DRY-RUN] 未设置 TOOLS3000_STATS_TOKEN，仅模拟校验并展示执行计划，不会向网关发送写请求。" -ForegroundColor Yellow
}

# 2. 非 promote 动作：直接执行网关管理接口调用
if ($Action -ne "promote") {
    $BodyPreview = if ($null -ne $RequestPlan.body) {
        $RequestPlan.body | ConvertTo-Json -Depth 10 -Compress
    } else {
        "<empty>"
    }

    if ($DryRun) {
        Write-Host "[DRY-RUN] 将调用网关接口: $($RequestPlan.method) $($RequestPlan.url)" -ForegroundColor Cyan
        Write-Host "[DRY-RUN] JSON 载荷: $BodyPreview" -ForegroundColor Cyan
        return
    }

    Write-Host "[ROLLOUT] 正在调用网关管理接口: $($RequestPlan.method) $($RequestPlan.url) ..." -ForegroundColor Cyan
    $Response = Invoke-GatewayAdminApi `
        -Method $RequestPlan.method `
        -Url $RequestPlan.url `
        -BodyObject $RequestPlan.body `
        -Token $StatsToken

    Write-Host "[OK] 灰度操作 '$Action' 执行成功。" -ForegroundColor Green
    Show-GatewayStatus -ResponseObj $Response
    return
}

# 3. promote 动作：5 步零重编全量转正闭环
$NormalizedTag = [string]$RequestPlan.body.targetTag
Write-Host "=======================================================" -ForegroundColor Cyan
Write-Host " [ROLLOUT] Tools3000 零重编全量转正流水线 | Tag: $NormalizedTag" -ForegroundColor Cyan
if ($DryRun) {
    Write-Host " [INFO] 当前为 -DryRun 演练模式：将执行只读核验，跳过所有写操作。" -ForegroundColor Yellow
}
Write-Host "=======================================================" -ForegroundColor Cyan

if (-not (Get-Command "gh" -ErrorAction SilentlyContinue)) {
    throw "[ERROR] 未检测到 GitHub CLI (gh)，无法执行全量转正的 GitHub Release 核验与元数据切换。"
}

# Step 1/5: 查询并核验目标正式版不可变 GitHub Release 4 件套齐全
Write-Host "[INFO] [Step 1/5] 正在查询并核验不可变 GitHub Release $NormalizedTag 4 件套资产..." -ForegroundColor Cyan
$ReleaseRaw = (& gh api "repos/$Repo/releases/tags/$NormalizedTag") -join "`n"
if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($ReleaseRaw)) {
    throw "[ERROR] 无法从 GitHub 获取 Release $NormalizedTag（请确认该版本已通过 release.yml 正式发布）。"
}
$VerifiedJson = Invoke-RolloutHelper -HelperArgs @("validate-release", "--tag", $NormalizedTag) -StdinText $ReleaseRaw
$VerifiedRelease = $VerifiedJson | ConvertFrom-Json
Write-Host "[OK] [Step 1/5] Release $NormalizedTag (id=$($VerifiedRelease.id), immutable=$($VerifiedRelease.immutable)) 4 件套核验通过：" -ForegroundColor Green
Write-Host "  - Setup     : $($VerifiedRelease.assets.setup.name) ($($VerifiedRelease.assets.setup.size) bytes)"
Write-Host "  - Portable  : $($VerifiedRelease.assets.portable.name) ($($VerifiedRelease.assets.portable.size) bytes)"
Write-Host "  - Checksums : $($VerifiedRelease.assets.checksums.name) ($($VerifiedRelease.assets.checksums.size) bytes)"
Write-Host "  - Signature : $($VerifiedRelease.assets.signature.name) ($($VerifiedRelease.assets.signature.size) bytes)"

# Step 2/5: 下载并解析权威 SHA256SUMS.txt
Write-Host "[INFO] [Step 2/5] 正在下载并解析权威 SHA256SUMS.txt..." -ForegroundColor Cyan
$ChecksumAssetId = $VerifiedRelease.assets.checksums.id
$ManifestText = ""
$DownloadedViaApi = $false
try {
    $ManifestLines = & gh api -H "Accept: application/octet-stream" "repos/$Repo/releases/assets/$ChecksumAssetId"
    if ($LASTEXITCODE -eq 0 -and $null -ne $ManifestLines) {
        $ManifestText = ($ManifestLines -join "`n")
        $DownloadedViaApi = -not [string]::IsNullOrWhiteSpace($ManifestText)
    }
} catch {
    $DownloadedViaApi = $false
}
$global:LASTEXITCODE = 0

if (-not $DownloadedViaApi) {
    $DownloadUrl = [string]$VerifiedRelease.assets.checksums.browserDownloadUrl
    if ([string]::IsNullOrWhiteSpace($DownloadUrl)) {
        throw "[ERROR] 无法下载 SHA256SUMS.txt（API 下载失败且缺少 browser_download_url）。"
    }
    Write-Host "[WARN] gh api 资产直下失败，正在回退从发布链接下载 SHA256SUMS.txt..." -ForegroundColor Yellow
    $WebResp = Invoke-WebRequest -Uri $DownloadUrl -TimeoutSec 20 -ErrorAction Stop
    if ($WebResp.Content -is [byte[]]) {
        $ManifestText = [System.Text.Encoding]::UTF8.GetString($WebResp.Content)
    } else {
        $ManifestText = [string]$WebResp.Content
    }
}

$HashesJson = Invoke-RolloutHelper -HelperArgs @("parse-sha256sums", "--tag", $NormalizedTag) -StdinText $ManifestText
$Hashes = $HashesJson | ConvertFrom-Json
$TargetVersion = [string]$Hashes.version
Write-Host "[OK] [Step 2/5] 权威 SHA-256 提取成功：" -ForegroundColor Green
Write-Host "  - $($Hashes.setupFileName)    = $($Hashes.setupSha256Upper)"
Write-Host "  - $($Hashes.portableFileName) = $($Hashes.portableSha256)"

# Step 3/5: PATCH GitHub Release 元数据切换为正式 Latest
$PatchPayloadJson = '{"prerelease":false,"make_latest":"true"}'
if ($DryRun) {
    Write-Host "[DRY-RUN] [Step 3/5] 将执行 PATCH repos/$Repo/releases/$($VerifiedRelease.id) 载荷: $PatchPayloadJson" -ForegroundColor Cyan
} else {
    Write-Host "[INFO] [Step 3/5] 正在将不可变 GitHub Release $NormalizedTag 切换为正式 Latest..." -ForegroundColor Cyan
    $PatchRespRaw = ($PatchPayloadJson | & gh api --method PATCH "repos/$Repo/releases/$($VerifiedRelease.id)" --input -) -join "`n"
    if ($LASTEXITCODE -ne 0) {
        throw "[ERROR] PATCH GitHub Release $NormalizedTag (id=$($VerifiedRelease.id)) 失败 (exit=$LASTEXITCODE)"
    }
    $PatchRespObj = $PatchRespRaw | ConvertFrom-Json
    if ($PatchRespObj.draft -ne $false -or $PatchRespObj.prerelease -ne $false) {
        throw "[ERROR] PATCH 返回异常状态: draft=$($PatchRespObj.draft), prerelease=$($PatchRespObj.prerelease)"
    }
    Write-Host "[OK] [Step 3/5] GitHub Release $NormalizedTag 已切换为正式 Latest (prerelease=false, make_latest=true)。" -ForegroundColor Green
}

# Step 4/5: 在干净的 main 分支下零重编同步 Scoop/Winget 并提交推送
if ($SkipPackageManifests) {
    Write-Host "[INFO] [Step 4/5] 已指定 -SkipPackageManifests，跳过 Scoop Bucket 与 Winget 清单更新。" -ForegroundColor Yellow
} else {
    $CurrentBranch = (git -C $RepoRoot branch --show-current 2>$null | Out-String).Trim()
    $BranchExit = $LASTEXITCODE
    $DirtyFiles = @(git -C $RepoRoot status --porcelain --untracked-files=all 2>$null)
    $StatusExit = $LASTEXITCODE
    $global:LASTEXITCODE = 0

    if ($BranchExit -ne 0 -or $StatusExit -ne 0 -or $CurrentBranch -ne "main" -or $DirtyFiles.Count -gt 0) {
        Write-Host "[WARN] [Step 4/5] 当前工作区非干净的 main 分支 (branch='$CurrentBranch', dirty=$($DirtyFiles.Count))，已安全跳过自动更新 Scoop/Winget。" -ForegroundColor Yellow
        Write-Host "[INFO] 切回干净 main 后可执行以下命令一键补同步并校验：" -ForegroundColor Yellow
        Write-Host "  pwsh scripts/update-package-manifests.ps1 -Version $TargetVersion -SetupSha256 $($Hashes.setupSha256Upper) -PortableSha256 $($Hashes.portableSha256) -Validate" -ForegroundColor Yellow
    } elseif ($DryRun) {
        Write-Host "[DRY-RUN] [Step 4/5] 检测到干净 main 分支，将零重编执行：" -ForegroundColor Cyan
        Write-Host "  pwsh scripts/update-package-manifests.ps1 -Version $TargetVersion -SetupSha256 $($Hashes.setupSha256Upper) -PortableSha256 $($Hashes.portableSha256) -Validate" -ForegroundColor Cyan
        Write-Host "[DRY-RUN] [Step 4/5] 并将自动提交并推送 bucket/tools3000.json 与 packaging/winget/ 至 origin/main。" -ForegroundColor Cyan
    } else {
        Write-Host "[INFO] [Step 4/5] 正在使用权威 SHA-256 零重编更新 Scoop Bucket 与 Winget 清单..." -ForegroundColor Cyan
        & pwsh -File $ManifestUpdater `
            -Version $TargetVersion `
            -SetupSha256 $Hashes.setupSha256Upper `
            -PortableSha256 $Hashes.portableSha256 `
            -ReleaseDate (Get-Date -Format "yyyy-MM-dd") `
            -Validate
        if ($LASTEXITCODE -ne 0) {
            throw "[ERROR] update-package-manifests.ps1 执行或校验失败 (exit=$LASTEXITCODE)"
        }

        git -C $RepoRoot add -- bucket/tools3000.json packaging/winget/
        if ($LASTEXITCODE -ne 0) {
            throw "[ERROR] 暂存 bucket/tools3000.json 与 packaging/winget/ 失败。"
        }
        $StagedFiles = @(git -C $RepoRoot diff --cached --name-only)
        if ($StagedFiles.Count -gt 0) {
            $CommitMsg = Invoke-RolloutHelper -HelperArgs @("promote-commit-msg", "--tag", $NormalizedTag)
            git -C $RepoRoot commit -m $CommitMsg
            if ($LASTEXITCODE -ne 0) {
                throw "[ERROR] 提交 Scoop/Winget 清单更新失败。"
            }
            $GitNetArgs = if (Get-Command "Get-GitNetworkExtraArgs" -ErrorAction SilentlyContinue) {
                @(Get-GitNetworkExtraArgs)
            } else {
                @()
            }
            git -C $RepoRoot @GitNetArgs push origin main
            if ($LASTEXITCODE -ne 0) {
                throw "[ERROR] 推送 Scoop/Winget 清单提交至 origin/main 失败。"
            }
            Write-Host "[OK] [Step 4/5] 已零重编同步并推送 $NormalizedTag 的 Scoop Bucket 与 Winget 清单至 origin/main。" -ForegroundColor Green
        } else {
            Write-Host "[OK] [Step 4/5] Scoop Bucket 与 Winget 清单已与 $NormalizedTag 一致，无需重复提交。" -ForegroundColor Green
        }
    }
}

# Step 5/5: 通知网关 promote 切换 stable、清空灰度并秒刷 Edge Cache
$PromoteBodyJson = $RequestPlan.body | ConvertTo-Json -Depth 10 -Compress
if ($DryRun) {
    Write-Host "[DRY-RUN] [Step 5/5] 将调用 $($RequestPlan.method) $($RequestPlan.url) 载荷: $PromoteBodyJson" -ForegroundColor Cyan
    Write-Host "[OK] [DRY-RUN] $NormalizedTag 零重编全量转正演练全部通过（未修改线上或本地状态）。" -ForegroundColor Green
    return
}

Write-Host "[INFO] [Step 5/5] 正在通知网关 $($RequestPlan.url) 执行 promote 切流至 $NormalizedTag..." -ForegroundColor Cyan
$PromoteResp = Invoke-GatewayAdminApi `
    -Method $RequestPlan.method `
    -Url $RequestPlan.url `
    -BodyObject $RequestPlan.body `
    -Token $StatsToken

Write-Host "[OK] [Step 5/5] 网关已切换 stable 至 $NormalizedTag、清空灰度并刷新 Edge Cache！" -ForegroundColor Green
Show-GatewayStatus -ResponseObj $PromoteResp
Write-Host "=======================================================" -ForegroundColor Green
Write-Host " [OK] Tools3000 $NormalizedTag 零重编全量转正全部完成！" -ForegroundColor Green
Write-Host "=======================================================" -ForegroundColor Green
