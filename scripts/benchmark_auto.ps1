#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Tools3000 L2 声明式自动基准与 N 轮 OLS 斜率泄漏检测引擎 v2
    (Deterministic Calibration Stage + Workload Validity Gate + Visual Proof Pack)

.DESCRIPTION
    基于单一事实源注册表 tests/benchmark/scenarios_registry.json 驱动全部压测与斜率测漏：
      - -RunMode Bench     : 外挂复用原版 tests/benchmark/memory_bench/measure_memory.ps1 (经 -ReadySignalFile
                             与 -StopSignalFile 零竞态握手)，100% 保持与 25 条竞品基线完全相同的采集口径；
      - -RunMode LeakSlope : 在独立隔离沙箱 (--lifecycle-test-instance --no-elevate + TOOLS3000_DATA_ROOT) 中
                             遵循“先预热 (warmupIterations >= 1) 再测 N 轮增量斜率 (OLS Slope + ΔEvent/N)”铁律，
                             保护温热缓存不被冷态硬阈值误杀，同时精准拦截线性泄漏、自有僵尸与 DLL 污染；
      - -RunMode Both      : 顺序执行 Bench 与 LeakSlope；
      - -DryRun            : 纯离线无头校验模式（零 GUI、零键鼠、零进程启动），校验注册表 Schema、
                             Profile 继承、全部 17 个动作原语、assets_kit 一致性、竞品基线匹配、
                             OLS 算法以及 PNG/GIF/MP4 二进制元数据与舞台遥测解析器。
      - Benchmark v2 增强  :
          1. 物理像素确定性校准舞台 (`open_calibrated_stage`) 与 1:1 无边框图像宿主 (`open_calibrated_image`)；
          2. 零魔术坐标目标框选 (`drag_target_rect`) + 真实触底滚动 (`scroll_stage_to_bottom`)；
          3. 强工作负载有效性门禁 (`Invoke-WorkloadValidityCheck`)，校验真实产物尺寸/格式/时长/字数，
             任一断言失败即标为 INVALID_WORKLOAD 并阻断运行；
          4. 自动产出视觉审计证据快照 (`proofs/<id>_target_proof.png`) 与索引 (`proofs/proofs_index.md`)。
#>
[CmdletBinding()]
param(
    [ValidateSet("Bench", "LeakSlope", "Both")]
    [string]$RunMode = "LeakSlope",

    [string]$RegistryPath = "",
    [string[]]$Scenarios = @(),
    [string[]]$Tags = @(),
    [int]$LeakIterations = 0,
    [string]$VersionLabel = "",
    [string]$ExePath = "",
    [string]$OutputDir = "",
    [string]$Namespace = "Tools3000RustE2E",
    [switch]$CommitToBaseline,
    [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($RegistryPath)) {
    $RegistryPath = Join-Path $ProjectRoot "tests\benchmark\scenarios_registry.json"
}
$RegistryPath = [System.IO.Path]::GetFullPath($RegistryPath)
if (-not (Test-Path -LiteralPath $RegistryPath -PathType Leaf)) {
    throw "[ERROR] 找不到声明式场景注册表: $RegistryPath"
}

$MeasureScript = Join-Path $ProjectRoot "tests\benchmark\memory_bench\measure_memory.ps1"
$HygieneScript = Join-Path $ProjectRoot "scripts\gates\Invoke-KernelResourceHygieneAudit.ps1"

if ([string]::IsNullOrWhiteSpace($VersionLabel)) {
    $verFile = Join-Path $ProjectRoot "VERSION"
    $verRaw = if (Test-Path -LiteralPath $verFile) { (Get-Content -LiteralPath $verFile -Raw).Trim() } else { "dev" }
    $VersionLabel = "v$verRaw"
}
if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $c1 = Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"
    $c2 = Join-Path $ProjectRoot "target\release\Tools3000.exe"
    $ExePath = if (Test-Path -LiteralPath $c1) { $c1 } elseif (Test-Path -LiteralPath $c2) { $c2 } else { $c1 }
}
if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $stamp = Get-Date -Format "yyyyMMdd_HHmmss"
    $OutputDir = Join-Path $ProjectRoot "artifacts\benchmark_auto\$stamp"
}

# ==============================================================================
# 1. 通用数学与判定纯函数（OLS 最小二乘回归斜率 + 双门禁泄漏评估）
# ==============================================================================
function Compute-OlsSlope {
    param([double[]]$Series)
    $arr = @($Series)
    $n = $arr.Count
    if ($n -lt 2) {
        return [PSCustomObject]@{
            count     = $n
            slope     = 0.0
            intercept = if ($n -eq 1) { [math]::Round($arr[0], 4) } else { 0.0 }
            r2        = 0.0
            meanDelta = 0.0
            netDelta  = 0.0
        }
    }

    $sumX = 0.0; $sumY = 0.0
    for ($k = 0; $k -lt $n; $k++) {
        $sumX += $k
        $sumY += $arr[$k]
    }
    $meanX = $sumX / $n
    $meanY = $sumY / $n

    $sxx = 0.0; $sxy = 0.0; $syy = 0.0
    for ($k = 0; $k -lt $n; $k++) {
        $dx = $k - $meanX
        $dy = $arr[$k] - $meanY
        $sxx += $dx * $dx
        $sxy += $dx * $dy
        $syy += $dy * $dy
    }

    $slope = if ($sxx -gt 0.0) { $sxy / $sxx } else { 0.0 }
    $intercept = $meanY - $slope * $meanX
    $r2 = if ($syy -gt 1e-9 -and $sxx -gt 0.0) {
        $r = $sxy / [math]::Sqrt($sxx * $syy)
        [math]::Min(1.0, [math]::Max(0.0, $r * $r))
    } else {
        0.0
    }
    $netDelta = $arr[$n - 1] - $arr[0]
    $meanDelta = $netDelta / ($n - 1)

    return [PSCustomObject]@{
        count     = $n
        slope     = [math]::Round($slope, 4)
        intercept = [math]::Round($intercept, 4)
        r2        = [math]::Round($r2, 4)
        meanDelta = [math]::Round($meanDelta, 4)
        netDelta  = [math]::Round($netDelta, 4)
    }
}

function Evaluate-LeakSlopeBudget {
    param(
        [object[]]$Samples,
        [double]$PeakPrivWsMB,
        [PSCustomObject]$FinalAudit,
        [PSCustomObject]$FinalMemory,
        [hashtable]$Budget
    )

    $handlesSeries = @($Samples | ForEach-Object { [double]$_.handles })
    $eventsSeries = @($Samples | ForEach-Object { [double]$_.eventHandles })
    $gdiSeries = @($Samples | ForEach-Object { [double]$_.gdi })
    $userSeries = @($Samples | ForEach-Object { [double]$_.user })

    $olsHandles = Compute-OlsSlope -Series $handlesSeries
    $olsEvents = Compute-OlsSlope -Series $eventsSeries
    $olsGdi = Compute-OlsSlope -Series $gdiSeries
    $olsUser = Compute-OlsSlope -Series $userSeries

    $failures = New-Object System.Collections.Generic.List[string]

    # 1. 零容忍内核卫生红线：0 自有僵尸线程/进程 + 0 主进程禁用模块
    if ($Budget.requireZeroSelfZombies) {
        $zThrArr = @($FinalAudit.selfOwnedZombieThreads)
        $zProcArr = @($FinalAudit.selfOwnedZombieProcesses)
        if ($zThrArr.Count -gt 0) {
            $zDesc = ($zThrArr | ForEach-Object { "PID=$($_.ownerPid)/TID=$($_.threadId)/Mod=$($_.ownerModuleName)/Start=$($_.startAddressHex)" }) -join ", "
            $failures.Add("selfOwnedZombieThreads=$($zThrArr.Count) (要求 0: $zDesc)")
        }
        if ($zProcArr.Count -gt 0) {
            $zpDesc = ($zProcArr | ForEach-Object { "PID=$($_.ownerPid)->Target=$($_.targetPid)/$($_.targetImagePath)" }) -join ", "
            $failures.Add("selfOwnedZombieProcesses=$($zProcArr.Count) (要求 0: $zpDesc)")
        }
    }
    if ($Budget.requireZeroForbiddenDlls) {
        $fDlls = @($FinalAudit.forbiddenDlls)
        if ($fDlls.Count -gt 0) {
            $dllNames = ($fDlls | ForEach-Object { $_.dll }) -join ","
            $failures.Add("forbiddenHostDlls=[$dllNames] (要求 0)")
        }
    }

    # 2. 预热后 N 轮线性增量斜率红线（OLS Slope + Δ/N 双口径 + 尾部严格平台化防冷启阶跃误报）
    $isStrictlyPlateauedAfterS1 = {
        param([double[]]$Series)
        if ($Series.Count -lt 4) { return $false }
        $tailNet = $Series[$Series.Count - 1] - $Series[1]
        if ($tailNet -gt 0.0) { return $false }
        $tailSlice = @($Series[1..($Series.Count - 1)])
        $tailOls = Compute-OlsSlope -Series $tailSlice
        if ($tailOls.slope -gt 0.25) { return $false }
        return $true
    }

    $effHandlesSlope = [math]::Min($olsHandles.meanDelta, $olsHandles.slope)
    if ((-not (& $isStrictlyPlateauedAfterS1 $handlesSeries)) -and ($effHandlesSlope -gt $Budget.maxHandlesPerIter -or $olsHandles.meanDelta -gt ($Budget.maxHandlesPerIter * 1.5))) {
        $failures.Add("Handles斜率超限: meanDelta=$($olsHandles.meanDelta)/iter, olsSlope=$($olsHandles.slope)/iter (R2=$($olsHandles.r2), 上限=$($Budget.maxHandlesPerIter))")
    }
    if ((-not (& $isStrictlyPlateauedAfterS1 $eventsSeries)) -and ($olsEvents.meanDelta -gt $Budget.maxEventHandlesPerIter)) {
        $failures.Add("Event句柄增量超限: ΔEvent/N=$($olsEvents.meanDelta)/iter, olsSlope=$($olsEvents.slope)/iter (上限=$($Budget.maxEventHandlesPerIter))")
    }
    if ((-not (& $isStrictlyPlateauedAfterS1 $gdiSeries)) -and ($olsGdi.meanDelta -gt $Budget.maxGdiPerIter)) {
        $failures.Add("GDI对象增量超限: ΔGDI/N=$($olsGdi.meanDelta)/iter (上限=$($Budget.maxGdiPerIter))")
    }
    if ((-not (& $isStrictlyPlateauedAfterS1 $userSeries)) -and ($olsUser.meanDelta -gt $Budget.maxUserPerIter)) {
        $failures.Add("USER对象增量超限: ΔUSER/N=$($olsUser.meanDelta)/iter (上限=$($Budget.maxUserPerIter))")
    }

    # 3. 物理内存 PrivWS 回收率校验（基于预热后 S0，绝不与冷态比较）
    $s0PrivWs = if ($Samples.Count -gt 0) { [double]$Samples[0].privWsMB } else { 0.0 }
    $finalPrivWs = [double]$FinalMemory.privWsMB
    $peakDelta = [math]::Max(0.0, $PeakPrivWsMB - $s0PrivWs)
    $allowedByDrift = $s0PrivWs + [double]$Budget.privWsMaxDriftOverWarmupMB
    $allowedByRecovery = $s0PrivWs + $peakDelta * (1.0 - ([double]$Budget.privWsRecoveryMinPct / 100.0))
    $allowedPrivWs = [math]::Max($allowedByDrift, $allowedByRecovery)
    if ($finalPrivWs -gt $allowedPrivWs) {
        $failures.Add(("PrivWS未按期回收: final={0:N2}MB > allowed={1:N2}MB (S0={2:N2}MB, Peak={3:N2}MB)" -f $finalPrivWs, $allowedPrivWs, $s0PrivWs, $PeakPrivWsMB))
    }

    # 4. 可选 DeepOCR 显存归零断言
    if ($Budget.ContainsKey("expectVramZeroMaxMB") -and $null -ne $Budget.expectVramZeroMaxMB) {
        $finalVram = [double]$FinalMemory.vramMB
        if ($finalVram -gt [double]$Budget.expectVramZeroMaxMB) {
            $failures.Add(("GPU VRAM未归零: final={0:N2}MB > ceiling={1:N2}MB" -f $finalVram, $Budget.expectVramZeroMaxMB))
        }
    }

    return [PSCustomObject]@{
        passed         = ($failures.Count -eq 0)
        failures       = @($failures.ToArray())
        olsHandles     = $olsHandles
        olsEvents      = $olsEvents
        olsGdi         = $olsGdi
        olsUser        = $olsUser
        s0PrivWsMB     = [math]::Round($s0PrivWs, 2)
        peakPrivWsMB   = [math]::Round($PeakPrivWsMB, 2)
        finalPrivWsMB  = [math]::Round($finalPrivWs, 2)
        finalVramMB    = [math]::Round([double]$FinalMemory.vramMB, 2)
    }
}

# ==============================================================================
# 2. 纯二进制媒体解析、舞台遥测解析与注册表辅助函数
# ==============================================================================
function Parse-BenchStageTitle {
    param([string]$Title)
    if ([string]::IsNullOrWhiteSpace($Title)) { return $null }
    $idx = $Title.IndexOf("T3K_BENCH_STAGE|", [StringComparison]::Ordinal)
    if ($idx -lt 0) { return $null }
    $payload = $Title.Substring($idx)
    # 浏览器 app 窗口可能在后缀附加 " - Microsoft Edge" 或 " - Google Chrome"，截断空白后缀
    $trimIdx = $payload.IndexOf(" - ", [StringComparison]::Ordinal)
    if ($trimIdx -gt 0) { $payload = $payload.Substring(0, $trimIdx) }

    $kv = @{}
    foreach ($part in ($payload -split '\|')) {
        if ($part -eq "T3K_BENCH_STAGE") { continue }
        $eq = $part.IndexOf('=')
        if ($eq -gt 0) {
            $k = $part.Substring(0, $eq).Trim()
            $v = $part.Substring($eq + 1).Trim()
            $kv[$k] = $v
        }
    }

    $rectObj = $null
    if ($kv.ContainsKey("rect")) {
        $nums = @($kv["rect"] -split ',')
        if ($nums.Count -eq 4) {
            $l = 0; $t = 0; $r = 0; $b = 0
            if ([int]::TryParse($nums[0], [ref]$l) -and [int]::TryParse($nums[1], [ref]$t) -and
                [int]::TryParse($nums[2], [ref]$r) -and [int]::TryParse($nums[3], [ref]$b)) {
                $rectObj = [PSCustomObject]@{
                    Left   = $l
                    Top    = $t
                    Right  = $r
                    Bottom = $b
                    Width  = [math]::Max(0, $r - $l)
                    Height = [math]::Max(0, $b - $t)
                }
            }
        }
    }

    $dprVal = 1.0
    if ($kv.ContainsKey("dpr")) {
        [void][double]::TryParse($kv["dpr"], [System.Globalization.NumberStyles]::Float, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$dprVal)
    }
    $scrollY = 0; if ($kv.ContainsKey("scrollY")) { [void][int]::TryParse($kv["scrollY"], [ref]$scrollY) }
    $maxScrollY = 0; if ($kv.ContainsKey("maxScrollY")) { [void][int]::TryParse($kv["maxScrollY"], [ref]$maxScrollY) }
    $atBottom = 0; if ($kv.ContainsKey("atBottom")) { [void][int]::TryParse($kv["atBottom"], [ref]$atBottom) }
    $frame = 0; if ($kv.ContainsKey("frame")) { [void][int]::TryParse($kv["frame"], [ref]$frame) }

    return [PSCustomObject]@{
        mode       = if ($kv.ContainsKey("mode")) { $kv["mode"] } else { "" }
        dpr        = $dprVal
        rect       = $rectObj
        scrollY    = $scrollY
        maxScrollY = $maxScrollY
        atBottom   = ($atBottom -eq 1)
        frame      = $frame
        token      = if ($kv.ContainsKey("token")) { $kv["token"] } else { "" }
        raw        = $payload
    }
}

function Read-BigEndianUInt32 {
    param([byte[]]$Buf, [int]$Offset)
    return ([uint32]$Buf[$Offset] -shl 24) -bor ([uint32]$Buf[$Offset + 1] -shl 16) -bor ([uint32]$Buf[$Offset + 2] -shl 8) -bor [uint32]$Buf[$Offset + 3]
}

function Read-BigEndianUInt64 {
    param([byte[]]$Buf, [int]$Offset)
    [uint64]$hi = Read-BigEndianUInt32 -Buf $Buf -Offset $Offset
    [uint64]$lo = Read-BigEndianUInt32 -Buf $Buf -Offset ($Offset + 4)
    return ($hi -shl 32) -bor $lo
}

function Read-PngDimensions {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return [PSCustomObject]@{ ok = $false; width = 0; height = 0; error = "文件不存在: $Path" }
    }
    $fs = [System.IO.File]::OpenRead($Path)
    try {
        $hdr = New-Object byte[] 24
        $read = $fs.Read($hdr, 0, 24)
        if ($read -lt 24) {
            return [PSCustomObject]@{ ok = $false; width = 0; height = 0; error = "PNG 头不足 24 字节" }
        }
        $sig = @(0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)
        for ($i = 0; $i -lt 8; $i++) {
            if ($hdr[$i] -ne $sig[$i]) {
                return [PSCustomObject]@{ ok = $false; width = 0; height = 0; error = "非法 PNG 魔数签名" }
            }
        }
        $chunkType = [System.Text.Encoding]::ASCII.GetString($hdr, 12, 4)
        if ($chunkType -ne "IHDR") {
            return [PSCustomObject]@{ ok = $false; width = 0; height = 0; error = "首个 PNG 块非 IHDR ($chunkType)" }
        }
        $w = [int](Read-BigEndianUInt32 -Buf $hdr -Offset 16)
        $h = [int](Read-BigEndianUInt32 -Buf $hdr -Offset 20)
        return [PSCustomObject]@{ ok = ($w -gt 0 -and $h -gt 0); width = $w; height = $h; error = "" }
    } finally {
        $fs.Dispose()
    }
}

function Read-GifDimensions {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return [PSCustomObject]@{ ok = $false; width = 0; height = 0; version = ""; error = "文件不存在: $Path" }
    }
    $fs = [System.IO.File]::OpenRead($Path)
    try {
        $hdr = New-Object byte[] 10
        $read = $fs.Read($hdr, 0, 10)
        if ($read -lt 10) {
            return [PSCustomObject]@{ ok = $false; width = 0; height = 0; version = ""; error = "GIF 头不足 10 字节" }
        }
        $ver = [System.Text.Encoding]::ASCII.GetString($hdr, 0, 6)
        if ($ver -ne "GIF89a" -and $ver -ne "GIF87a") {
            return [PSCustomObject]@{ ok = $false; width = 0; height = 0; version = $ver; error = "非法 GIF 文件头: $ver" }
        }
        $w = [int]([uint16]$hdr[6] -bor ([uint16]$hdr[7] -shl 8))
        $h = [int]([uint16]$hdr[8] -bor ([uint16]$hdr[9] -shl 8))
        return [PSCustomObject]@{ ok = ($w -gt 0 -and $h -gt 0); width = $w; height = $h; version = $ver; error = "" }
    } finally {
        $fs.Dispose()
    }
}

function Read-Mp4MetadataFromBoxes {
    param([string]$Path)
    $fs = [System.IO.File]::OpenRead($Path)
    try {
        $fileLen = $fs.Length
        $moovOffset = -1L
        $moovSize = 0L
        $pos = 0L
        $hdr = New-Object byte[] 16

        # 1. 扫描顶层 ISO-BMFF Box，定位 moov 容器
        while (($pos + 8) -le $fileLen) {
            $fs.Position = $pos
            $got = $fs.Read($hdr, 0, 8)
            if ($got -lt 8) { break }
            [uint64]$sz = Read-BigEndianUInt32 -Buf $hdr -Offset 0
            $type = [System.Text.Encoding]::ASCII.GetString($hdr, 4, 4)
            $hdrLen = 8L
            if ($sz -eq 1) {
                if (($pos + 16) -gt $fileLen) { break }
                [void]$fs.Read($hdr, 8, 8)
                $sz = Read-BigEndianUInt64 -Buf $hdr -Offset 8
                $hdrLen = 16L
            } elseif ($sz -eq 0) {
                $sz = [uint64]($fileLen - $pos)
            }
            if ($sz -lt [uint64]$hdrLen) { break }
            if ($type -eq "moov") {
                $moovOffset = $pos + $hdrLen
                $moovSize = [int64]$sz - $hdrLen
                break
            }
            $pos += [int64]$sz
        }

        if ($moovOffset -lt 0 -or $moovSize -le 0 -or $moovSize -gt 64MB) {
            return [PSCustomObject]@{ ok = $false; width = 0; height = 0; durationSec = 0.0; source = "mp4-boxes"; error = "未找到有效 moov 容器" }
        }

        $moovBuf = New-Object byte[] $moovSize
        $fs.Position = $moovOffset
        $readBytes = 0
        while ($readBytes -lt $moovSize) {
            $n = $fs.Read($moovBuf, $readBytes, [int]($moovSize - $readBytes))
            if ($n -le 0) { break }
            $readBytes += $n
        }

        $durationSec = 0.0
        $vidW = 0
        $vidH = 0

        # 2. 递归遍历 moov -> mvhd / trak -> tkhd
        $scanBoxes = {
            param([byte[]]$Buf, [int]$Start, [int]$End)
            $cur = $Start
            while (($cur + 8) -le $End) {
                $sz = [int64](Read-BigEndianUInt32 -Buf $Buf -Offset $cur)
                $tp = [System.Text.Encoding]::ASCII.GetString($Buf, $cur + 4, 4)
                $hLen = 8
                if ($sz -eq 1 -and ($cur + 16) -le $End) {
                    $sz = [int64](Read-BigEndianUInt64 -Buf $Buf -Offset ($cur + 8))
                    $hLen = 16
                } elseif ($sz -eq 0) {
                    $sz = $End - $cur
                }
                if ($sz -lt $hLen -or ($cur + $sz) -gt $End) { break }

                $payStart = $cur + $hLen
                $payEnd = [int]($cur + $sz)
                $payLen = $payEnd - $payStart

                if ($tp -eq "mvhd" -and $payLen -ge 20) {
                    $ver = $Buf[$payStart]
                    if ($ver -eq 0 -and $payLen -ge 20) {
                        $ts = Read-BigEndianUInt32 -Buf $Buf -Offset ($payStart + 12)
                        $dur = Read-BigEndianUInt32 -Buf $Buf -Offset ($payStart + 16)
                        if ($ts -gt 0) { $script:mp4DurationSec = [double]$dur / [double]$ts }
                    } elseif ($ver -eq 1 -and $payLen -ge 32) {
                        $ts = Read-BigEndianUInt32 -Buf $Buf -Offset ($payStart + 20)
                        $dur = Read-BigEndianUInt64 -Buf $Buf -Offset ($payStart + 24)
                        if ($ts -gt 0) { $script:mp4DurationSec = [double]$dur / [double]$ts }
                    }
                } elseif ($tp -eq "tkhd" -and $payLen -ge 84) {
                    $ver = $Buf[$payStart]
                    $wOff = if ($ver -eq 1) { $payStart + 88 } else { $payStart + 76 }
                    $hOff = $wOff + 4
                    if (($hOff + 4) -le $payEnd) {
                        $wFixed = Read-BigEndianUInt32 -Buf $Buf -Offset $wOff
                        $hFixed = Read-BigEndianUInt32 -Buf $Buf -Offset $hOff
                        $wPx = [int][math]::Round($wFixed / 65536.0)
                        $hPx = [int][math]::Round($hFixed / 65536.0)
                        if ($wPx -gt 0 -and $hPx -gt 0 -and ($wPx * $hPx) -gt ($script:mp4VidW * $script:mp4VidH)) {
                            $script:mp4VidW = $wPx
                            $script:mp4VidH = $hPx
                        }
                    }
                } elseif ($tp -eq "trak") {
                    & $scanBoxes $Buf $payStart $payEnd
                }
                $cur = $payEnd
            }
        }

        $script:mp4DurationSec = 0.0
        $script:mp4VidW = 0
        $script:mp4VidH = 0
        & $scanBoxes $moovBuf 0 $readBytes

        $vidW = $script:mp4VidW
        $vidH = $script:mp4VidH
        $durationSec = [math]::Round($script:mp4DurationSec, 3)

        return [PSCustomObject]@{
            ok          = ($vidW -gt 0 -and $vidH -gt 0)
            width       = $vidW
            height      = $vidH
            durationSec = $durationSec
            source      = "mp4-boxes"
            error       = if ($vidW -gt 0 -and $vidH -gt 0) { "" } else { "未能从 tkhd 提取视频分辨率" }
        }
    } finally {
        $fs.Dispose()
    }
}

function Read-Mp4Metadata {
    param([string]$Path, [string]$BinDir = "")
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return [PSCustomObject]@{ ok = $false; width = 0; height = 0; durationSec = 0.0; source = "none"; error = "文件不存在: $Path" }
    }

    # 优先使用 ffprobe.exe（若存在），否则无缝降级至内置零依赖 ISO-BMFF 解析器
    $ffprobeCandidates = New-Object System.Collections.Generic.List[string]
    if (-not [string]::IsNullOrWhiteSpace($BinDir)) {
        $ffprobeCandidates.Add((Join-Path $BinDir "ffprobe.exe"))
    }
    $ffprobeCandidates.Add((Join-Path $ProjectRoot "deploy_dist\ffprobe.exe"))
    $ffprobeCandidates.Add((Join-Path $ProjectRoot "target\release\ffprobe.exe"))
    $cmdFf = Get-Command ffprobe.exe -ErrorAction SilentlyContinue
    if ($cmdFf) { $ffprobeCandidates.Add($cmdFf.Source) }

    $ffprobeExe = $ffprobeCandidates | Where-Object { -not [string]::IsNullOrWhiteSpace($_) -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
    if ($ffprobeExe) {
        try {
            $raw = & $ffprobeExe -v error -select_streams v:0 -show_entries "stream=width,height:format=duration" -of json $Path 2>$null
            $txt = ($raw -join "`n").Trim()
            if (-not [string]::IsNullOrWhiteSpace($txt)) {
                $obj = $txt | ConvertFrom-Json
                $st = if ($obj.PSObject.Properties["streams"] -and $obj.streams.Count -gt 0) { $obj.streams[0] } else { $null }
                $w = if ($st -and $st.PSObject.Properties["width"]) { [int]$st.width } else { 0 }
                $h = if ($st -and $st.PSObject.Properties["height"]) { [int]$st.height } else { 0 }
                $dur = 0.0
                if ($obj.PSObject.Properties["format"] -and $obj.format -and $obj.format.PSObject.Properties["duration"]) {
                    [void][double]::TryParse([string]$obj.format.duration, [System.Globalization.NumberStyles]::Float, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$dur)
                }
                if ($w -gt 0 -and $h -gt 0) {
                    return [PSCustomObject]@{ ok = $true; width = $w; height = $h; durationSec = [math]::Round($dur, 3); source = "ffprobe"; error = "" }
                }
            }
        } catch {}
    }

    return (Read-Mp4MetadataFromBoxes -Path $Path)
}

function Convert-PsObjectToOrderedDict {
    param($Obj)
    if ($null -eq $Obj) { return $null }
    if ($Obj -is [System.Collections.IDictionary]) {
        $ht = [ordered]@{}
        foreach ($k in $Obj.Keys) { $ht[$k] = Convert-PsObjectToOrderedDict $Obj[$k] }
        return $ht
    }
    if ($Obj -is [PSCustomObject]) {
        $ht = [ordered]@{}
        foreach ($p in $Obj.PSObject.Properties) {
            $ht[$p.Name] = Convert-PsObjectToOrderedDict $p.Value
        }
        return $ht
    }
    if ($Obj -is [System.Collections.IEnumerable] -and -not ($Obj -is [string])) {
        $list = New-Object System.Collections.Generic.List[object]
        foreach ($it in $Obj) { $list.Add((Convert-PsObjectToOrderedDict $it)) }
        return ,$list.ToArray()
    }
    return $Obj
}

function Merge-ConfigDictDeep {
    param([System.Collections.IDictionary]$Target, [System.Collections.IDictionary]$Patch)
    if ($null -eq $Patch) { return }
    foreach ($k in $Patch.Keys) {
        if ($k -eq "*") { continue }
        $v = $Patch[$k]
        if ($v -is [System.Collections.IDictionary] -and $Target.Contains($k) -and ($Target[$k] -is [System.Collections.IDictionary])) {
            Merge-ConfigDictDeep -Target $Target[$k] -Patch $v
        } else {
            $Target[$k] = Convert-PsObjectToOrderedDict $v
        }
    }
}

function Resolve-MergedProfile {
    param($ProfilesObj, [string]$ProfileKey)
    $chain = New-Object System.Collections.Generic.List[object]
    $seen = [System.Collections.Generic.HashSet[string]]::new()
    $cur = $ProfileKey
    while (-not [string]::IsNullOrWhiteSpace($cur)) {
        if ($seen.Contains($cur)) { throw "[ERROR] Profile 存在循环继承: $cur" }
        [void]$seen.Add($cur)
        $prop = $ProfilesObj.PSObject.Properties[$cur]
        if (-not $prop) { throw "[ERROR] Profile 不存在: $cur" }
        $chain.Insert(0, $prop.Value)
        $extProp = $prop.Value.PSObject.Properties["extends"]
        $cur = if ($extProp) { [string]$extProp.Value } else { "" }
    }

    $mergedPatch = [ordered]@{}
    $label = ""
    $assertDemandStart = $false
    foreach ($node in $chain) {
        if ($node.PSObject.Properties["label"]) { $label = [string]$node.label }
        if ($node.PSObject.Properties["assertDemandStart"] -and $node.assertDemandStart) { $assertDemandStart = $true }
        if ($node.PSObject.Properties["configPatch"] -and $node.configPatch) {
            $patchDict = Convert-PsObjectToOrderedDict $node.configPatch
            Merge-ConfigDictDeep -Target $mergedPatch -Patch $patchDict
        }
    }
    return [PSCustomObject]@{
        key               = $ProfileKey
        label             = $label
        assertDemandStart = $assertDemandStart
        configPatch       = $mergedPatch
    }
}

function Verify-AssetsKitIntegrity {
    param($Registry)
    $assetsRoot = Join-Path $ProjectRoot $Registry.assetsKitRoot
    $manifestPath = Join-Path $ProjectRoot $Registry.assetsManifest
    if (-not (Test-Path -LiteralPath $assetsRoot -PathType Container)) {
        throw "[ERROR] assetsKitRoot 目录不存在: $assetsRoot"
    }
    if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
        throw "[ERROR] assetsManifest 文件不存在: $manifestPath"
    }

    $manifestDoc = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $shaMap = @{}
    foreach ($item in $manifestDoc.assets_kit_manifest) {
        $norm = ([string]$item.rel_path) -replace '\\', '/'
        $shaMap[$norm] = ([string]$item.sha256).ToLowerInvariant()
    }

    $checkedSet = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($sc in $Registry.scenarios) {
        if ($sc.PSObject.Properties["assets"] -and $sc.assets) {
            foreach ($a in $sc.assets) { [void]$checkedSet.Add((([string]$a) -replace '\\', '/')) }
        }
        foreach ($listName in @("setupSteps", "steps", "teardownSteps")) {
            if ($sc.PSObject.Properties[$listName] -and $sc.$listName) {
                foreach ($st in $sc.$listName) {
                    if ($st.PSObject.Properties["asset"] -and $st.asset) {
                        [void]$checkedSet.Add((([string]$st.asset) -replace '\\', '/'))
                    }
                }
            }
        }
    }

    $verifiedCount = 0
    foreach ($rel in $checkedSet) {
        $full = Join-Path $assetsRoot ($rel -replace '/', '\')
        if (-not (Test-Path -LiteralPath $full -PathType Leaf)) {
            throw "[ERROR] 基准素材文件缺失: $full"
        }
        if (-not $shaMap.ContainsKey($rel)) {
            throw "[ERROR] 基准素材未在 RAW_ENVIRONMENT_AND_VERSIONS.json 中登记 SHA-256: $rel"
        }
        if ($rel -ieq "02_capture_scroll_rec/capture_workload_stage.html") {
            # Benchmark v2 物理像素校准舞台允许演化，强校验全部 4 个校准契约锚点，同时保护历史快照 JSON 不被篡改
            $stageHtml = Get-Content -LiteralPath $full -Raw -Encoding UTF8
            foreach ($marker in @('id="video-stage"', 'id="scroll-stage"', 'T3K_BENCH_STAGE', 'devicePixelRatio')) {
                if ($stageHtml.IndexOf($marker, [StringComparison]::Ordinal) -lt 0) {
                    throw "[ERROR] 校准舞台 HTML 缺失 Benchmark v2 契约标记 '$marker': $full"
                }
            }
        } else {
            $actualSha = (Get-FileHash -LiteralPath $full -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($actualSha -ne $shaMap[$rel]) {
                throw "[ERROR] 基准素材 SHA-256 校验不匹配 ($rel): expected=$($shaMap[$rel]), actual=$actualSha"
            }
        }
        $verifiedCount++
    }
    return $verifiedCount
}

# ==============================================================================
# 3. Win32 原生自动化桥接与 17 个动作原语策略分发器
# ==============================================================================
$Win32MsgMap = @{
    "WM_CLOSE"                        = 0x0010
    "WM_TOOLS3000_SHOW_SETTINGS"      = 0x8065
    "WM_ACCESSIBILITY_INVOKE_TOOLBAR" = 0x804A
    "WM_WK_EXEC_ACTION"               = 0x8002
}

function Initialize-GuiAutomationNative {
    if ("Tools3000AutoInput" -as [type]) { return }
    Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

public static class Tools3000AutoInput {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X, Y; }

    private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    private struct INPUT {
        public uint type;
        public InputUnion u;
    }

    [StructLayout(LayoutKind.Explicit)]
    private struct InputUnion {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MOUSEINPUT {
        public int dx, dy;
        public uint mouseData, dwFlags, time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct KEYBDINPUT {
        public ushort wVk, wScan;
        public uint dwFlags, time;
        public IntPtr dwExtraInfo;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindowW(string lpClassName, string lpWindowName);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetClassNameW(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetWindowTextW(IntPtr hWnd, StringBuilder lpString, int nMaxCount);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetWindowTextLengthW(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool IsIconic(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool IsWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    private static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool GetClientRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool ClientToScreen(IntPtr hWnd, ref POINT lpPoint);

    [DllImport("user32.dll")]
    public static extern bool MoveWindow(IntPtr hWnd, int X, int Y, int nWidth, int nHeight, bool bRepaint);

    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool BringWindowToTop(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern int GetSystemMetrics(int nIndex);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool SystemParametersInfoW(uint uiAction, uint uiParam, out RECT pvParam, uint fWinIni);

    [DllImport("user32.dll")]
    public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr dpiContext);

    [DllImport("user32.dll")]
    public static extern bool SetCursorPos(int X, int Y);

    [DllImport("user32.dll")]
    private static extern uint MapVirtualKeyW(uint uCode, uint uMapType);

    [DllImport("user32.dll")]
    private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);

    private const uint INPUT_MOUSE = 0;
    private const uint INPUT_KEYBOARD = 1;
    private const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    private const uint MOUSEEVENTF_LEFTUP = 0x0004;
    private const uint MOUSEEVENTF_RIGHTDOWN = 0x0008;
    private const uint MOUSEEVENTF_RIGHTUP = 0x0010;
    private const uint MOUSEEVENTF_WHEEL = 0x0800;
    private const uint KEYEVENTF_KEYUP = 0x0002;
    private const uint KEYEVENTF_UNICODE = 0x0004;
    private const uint SPI_GETWORKAREA = 0x0030;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_CLOSE = 0x0010;

    public static RECT GetPrimaryScreenRect() {
        RECT r = new RECT();
        r.Left = 0;
        r.Top = 0;
        r.Right = GetSystemMetrics(0);
        r.Bottom = GetSystemMetrics(1);
        return r;
    }

    public static RECT GetPrimaryWorkArea() {
        RECT r = new RECT();
        if (!SystemParametersInfoW(SPI_GETWORKAREA, 0, out r, 0)) {
            return GetPrimaryScreenRect();
        }
        return r;
    }

    public static string GetWindowTitle(IntPtr hWnd) {
        if (hWnd == IntPtr.Zero || !IsWindow(hWnd)) return string.Empty;
        int len = GetWindowTextLengthW(hWnd);
        if (len <= 0) return string.Empty;
        var sb = new StringBuilder(len + 2);
        int got = GetWindowTextW(hWnd, sb, sb.Capacity);
        return got > 0 ? sb.ToString(0, got) : string.Empty;
    }

    public static uint GetWindowPid(IntPtr hWnd) {
        if (hWnd == IntPtr.Zero) return 0;
        uint pid = 0;
        GetWindowThreadProcessId(hWnd, out pid);
        return pid;
    }

    public static POINT GetClientOriginScreen(IntPtr hWnd) {
        POINT pt = new POINT { X = 0, Y = 0 };
        if (hWnd != IntPtr.Zero) {
            ClientToScreen(hWnd, ref pt);
        }
        return pt;
    }

    public static RECT GetClientSizeRect(IntPtr hWnd) {
        RECT rc = new RECT();
        if (hWnd != IntPtr.Zero) {
            GetClientRect(hWnd, out rc);
        }
        return rc;
    }

    public static IntPtr FindTopWindowByTitlePrefix(string prefix, string requiredSubstr) {
        if (string.IsNullOrEmpty(prefix)) return IntPtr.Zero;
        IntPtr found = IntPtr.Zero;
        EnumWindows((hWnd, lParam) => {
            if (!IsWindowVisible(hWnd)) return true;
            string title = GetWindowTitle(hWnd);
            if (string.IsNullOrEmpty(title)) return true;
            if (title.IndexOf(prefix, StringComparison.Ordinal) < 0) return true;
            if (!string.IsNullOrEmpty(requiredSubstr) &&
                title.IndexOf(requiredSubstr, StringComparison.Ordinal) < 0) {
                return true;
            }
            found = hWnd;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindWindowByClassForPid(string className, uint targetPid, bool requireVisible) {
        IntPtr found = IntPtr.Zero;
        var sb = new StringBuilder(256);
        EnumWindows((hWnd, lParam) => {
            if (targetPid > 0) {
                uint pid = 0;
                GetWindowThreadProcessId(hWnd, out pid);
                if (pid != targetPid) return true;
            }
            if (requireVisible && !IsWindowVisible(hWnd)) return true;
            sb.Clear();
            int len = GetClassNameW(hWnd, sb, sb.Capacity);
            if (len > 0 && string.Equals(sb.ToString(0, len), className, StringComparison.Ordinal)) {
                found = hWnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowForPids(uint[] pids) {
        if (pids == null || pids.Length == 0) return IntPtr.Zero;
        var set = new HashSet<uint>(pids);
        IntPtr found = IntPtr.Zero;
        EnumWindows((hWnd, lParam) => {
            uint pid = 0;
            GetWindowThreadProcessId(hWnd, out pid);
            if (!set.Contains(pid)) return true;
            if (!IsWindowVisible(hWnd) || IsIconic(hWnd)) return true;
            RECT rc;
            if (GetWindowRect(hWnd, out rc) && (rc.Right - rc.Left) >= 120 && (rc.Bottom - rc.Top) >= 60) {
                found = hWnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static bool HasVisibleWindowForPids(uint[] pids) {
        return FindVisibleWindowForPids(pids) != IntPtr.Zero;
    }

    public static void DragMouse(int x1, int y1, int x2, int y2, int steps, bool rightButton) {
        steps = Math.Max(2, steps);
        SetCursorPos(x1, y1);
        System.Threading.Thread.Sleep(45);
        SendMouseFlag(rightButton ? MOUSEEVENTF_RIGHTDOWN : MOUSEEVENTF_LEFTDOWN, 0);
        for (int i = 1; i <= steps; i++) {
            int cx = x1 + (int)Math.Round((x2 - x1) * (double)i / steps);
            int cy = y1 + (int)Math.Round((y2 - y1) * (double)i / steps);
            SetCursorPos(cx, cy);
            System.Threading.Thread.Sleep(15);
        }
        System.Threading.Thread.Sleep(35);
        SendMouseFlag(rightButton ? MOUSEEVENTF_RIGHTUP : MOUSEEVENTF_LEFTUP, 0);
    }

    public static void SendWheel(int delta) {
        SendMouseFlag(MOUSEEVENTF_WHEEL, (uint)delta);
    }

    private static void SendMouseFlag(uint flag, uint data) {
        var inp = new INPUT[1];
        inp[0].type = INPUT_MOUSE;
        inp[0].u.mi.dwFlags = flag;
        inp[0].u.mi.mouseData = data;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void SendVkChord(ushort[] vks) {
        if (vks == null || vks.Length == 0) return;
        for (int i = 0; i < vks.Length; i++) {
            var down = new INPUT[1];
            down[0].type = INPUT_KEYBOARD;
            down[0].u.ki.wVk = vks[i];
            down[0].u.ki.wScan = (ushort)MapVirtualKeyW(vks[i], 0);
            SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
            System.Threading.Thread.Sleep(20);
        }
        System.Threading.Thread.Sleep(35);
        for (int i = vks.Length - 1; i >= 0; i--) {
            var up = new INPUT[1];
            up[0].type = INPUT_KEYBOARD;
            up[0].u.ki.wVk = vks[i];
            up[0].u.ki.wScan = (ushort)MapVirtualKeyW(vks[i], 0);
            up[0].u.ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
            System.Threading.Thread.Sleep(20);
        }
    }

    public static void SendDoubleTapVk(ushort vk) {
        SendVkChord(new ushort[] { vk });
        System.Threading.Thread.Sleep(110);
        SendVkChord(new ushort[] { vk });
    }

    public static void SendUnicodeText(string text) {
        if (string.IsNullOrEmpty(text)) return;
        foreach (char ch in text) {
            var inp = new INPUT[2];
            inp[0].type = INPUT_KEYBOARD;
            inp[0].u.ki.wScan = ch;
            inp[0].u.ki.dwFlags = KEYEVENTF_UNICODE;
            inp[1].type = INPUT_KEYBOARD;
            inp[1].u.ki.wScan = ch;
            inp[1].u.ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
            SendInput(2, inp, Marshal.SizeOf(typeof(INPUT)));
            System.Threading.Thread.Sleep(10);
        }
    }
}
"@ -ErrorAction Stop
    try { [void][Tools3000AutoInput]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}
}

$VkMap = @{
    "Ctrl"  = 0x11; "Alt" = 0x12; "Shift" = 0x10; "Win" = 0x5B
    "Enter" = 0x0D; "Esc" = 0x1B; "Space" = 0x20; "Tab" = 0x09
    "F1" = 0x70; "F2" = 0x71; "F3" = 0x72; "F4" = 0x73; "F5" = 0x74; "F6" = 0x75
    "A" = 0x41; "C" = 0x43; "G" = 0x47; "L" = 0x4C; "O" = 0x4F; "Q" = 0x51; "R" = 0x52; "S" = 0x53; "T" = 0x54; "V" = 0x56
}

$DefaultHotkeyChords = @{
    "Screenshot"  = "F1"
    "Search"      = "Alt+Space"
    "RecordVideo" = "Alt+Shift+R"
    "RecordGif"   = "Alt+Shift+R"
    "Ocr"         = "Alt+Shift+O"
    "PinPaste"    = "F3"
    "Clipboard"   = "Alt+V"
    "Spotlight"   = "Double+Ctrl"
}

$HotkeyRegistryNameMap = @{
    "Screenshot"  = "Screenshot"
    "Search"      = "Toggle Search"
    "RecordVideo" = "Record"
    "RecordGif"   = "Record"
    "Ocr"         = "OCR"
    "PinPaste"    = "Pin Paste"
    "Clipboard"   = "Toggle Clipboard"
    "Spotlight"   = "Toggle Spotlight"
}

function Try-GetRegisteredHotkeyId {
    param([string]$LogPath, [string]$RegName, [int]$TimeoutMs = 4500)
    if ([string]::IsNullOrWhiteSpace($LogPath) -or [string]::IsNullOrWhiteSpace($RegName)) { return $null }
    $pattern = 'name=' + [regex]::Escape($RegName) + ',\s*def=.*\bid=(\d+)'
    $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
    while ([DateTime]::UtcNow -lt $deadline) {
        if (Test-Path -LiteralPath $LogPath -PathType Leaf) {
            try {
                $fs = [System.IO.FileStream]::new($LogPath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
                try {
                    $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
                    $txt = $sr.ReadToEnd()
                } finally { $fs.Dispose() }
                $m = [regex]::Matches($txt, $pattern)
                if ($m.Count -gt 0) {
                    return [int]$m[$m.Count - 1].Groups[1].Value
                }
            } catch {}
        }
        Start-Sleep -Milliseconds 100
    }
    return $null
}

function Resolve-VkChord([string]$ChordText) {
    $parts = $ChordText -split '\+'
    $vks = New-Object System.Collections.Generic.List[uint16]
    foreach ($p in $parts) {
        $k = $p.Trim()
        if ($VkMap.ContainsKey($k)) {
            $vks.Add([uint16]$VkMap[$k])
        } elseif ($k.Length -eq 1) {
            $vks.Add([uint16][char]::ToUpperInvariant($k[0]))
        } else {
            throw "[ERROR] 未识别的按键令牌: $k (chord=$ChordText)"
        }
    }
    return $vks.ToArray()
}

function Find-ChromiumAppBrowser {
    $candidates = @(
        "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        "C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        "C:\Program Files\Google\Chrome\Application\chrome.exe",
        "C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"
    )
    foreach ($c in $candidates) {
        if (Test-Path -LiteralPath $c -PathType Leaf) { return $c }
    }
    foreach ($name in @("msedge.exe", "chrome.exe")) {
        $cmd = Get-Command $name -ErrorAction SilentlyContinue
        if ($cmd -and (Test-Path -LiteralPath $cmd.Source -PathType Leaf)) { return $cmd.Source }
    }
    return $null
}

function Stop-BenchmarkHelpers {
    param($Ctx, [switch]$KeepTempPaths)
    if ($null -eq $Ctx) { return }
    try { Initialize-GuiAutomationNative } catch {}

    # 1. 优雅关闭已知的舞台 / 图像宿主窗口
    foreach ($hwndProp in @("stageHwnd", "imageHwnd")) {
        if ($Ctx.PSObject.Properties[$hwndProp] -and $Ctx.$hwndProp -and ([IntPtr]$Ctx.$hwndProp) -ne [IntPtr]::Zero) {
            try {
                if ([Tools3000AutoInput]::IsWindow([IntPtr]$Ctx.$hwndProp)) {
                    [void][Tools3000AutoInput]::PostMessageW([IntPtr]$Ctx.$hwndProp, [Tools3000AutoInput]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
                }
            } catch {}
            $Ctx.$hwndProp = [IntPtr]::Zero
        }
    }
    Start-Sleep -Milliseconds 350

    # 2. 终止跟踪的全部 helper 进程及其进程树
    if ($Ctx.PSObject.Properties["spawnedHelpers"] -and $Ctx.spawnedHelpers) {
        foreach ($hp in $Ctx.spawnedHelpers) {
            if ($hp) {
                try {
                    if (-not $hp.HasExited) { $hp.Kill($true) }
                } catch {}
            }
        }
        $Ctx.spawnedHelpers.Clear()
    }
    if ($Ctx.PSObject.Properties["helperPids"] -and $Ctx.helperPids) {
        foreach ($hpid in $Ctx.helperPids) {
            if ([int]$hpid -gt 0) {
                try {
                    $pObj = Get-Process -Id ([int]$hpid) -ErrorAction SilentlyContinue
                    if ($pObj -and -not $pObj.HasExited) { $pObj.Kill($true) }
                } catch {}
            }
        }
        $Ctx.helperPids.Clear()
    }

    $Ctx.lastPicasaAsset = ""
    $Ctx.lastCalibratedImage = ""
    $Ctx.stagePid = [uint32]0
    $Ctx.imagePid = [uint32]0

    # 3. 清理临时 Edge Profile 目录与 WinForms 宿主脚本
    if (-not $KeepTempPaths -and $Ctx.PSObject.Properties["tempPaths"] -and $Ctx.tempPaths) {
        Start-Sleep -Milliseconds 250
        foreach ($tp in $Ctx.tempPaths) {
            if ([string]::IsNullOrWhiteSpace($tp)) { continue }
            for ($try = 0; $try -lt 3; $try++) {
                if (-not (Test-Path -LiteralPath $tp)) { break }
                try {
                    Remove-Item -LiteralPath $tp -Recurse -Force -ErrorAction Stop
                    break
                } catch {
                    Start-Sleep -Milliseconds 200
                }
            }
        }
        $Ctx.tempPaths.Clear()
    }
}

function New-ScenarioContext {
    param(
        [string]$ScenarioId,
        [string]$AssetsRoot,
        [string]$ExePath,
        [uint32]$RootPid,
        [string]$LogPath,
        [string]$DataRoot,
        [string]$ProofsDir
    )
    return [PSCustomObject]@{
        scenarioId                = $ScenarioId
        assetsRoot                = $AssetsRoot
        exePath                   = $ExePath
        rootPid                   = $RootPid
        logPath                   = $LogPath
        dataRoot                  = $DataRoot
        proofsDir                 = $ProofsDir
        spawnedHelpers            = New-Object System.Collections.Generic.List[object]
        helperPids                = New-Object System.Collections.Generic.List[uint32]
        tempPaths                 = New-Object System.Collections.Generic.List[string]
        lastPicasaAsset           = ""
        lastCalibratedImage       = ""
        stageHwnd                 = [IntPtr]::Zero
        stagePid                  = [uint32]0
        imageHwnd                 = [IntPtr]::Zero
        imagePid                  = [uint32]0
        activeTargetRect          = $null
        lastDragRect              = $null
        proofImagePath            = ""
        observedPinRect           = $null
        observedOcrCount          = 0
        observedClipboardOcrChars = 0
        scrollTelemetry           = $null
    }
}

function Get-ClipboardSnapshotSta {
    # 独立 STA 线程读取剪贴板，100% 规避 MTA 宿主下 Clipboard API 抛异常
    $result = @{
        hasImage   = $false
        imgWidth   = 0
        imgHeight  = 0
        hasText    = $false
        textLength = 0
        textSample = ""
        error      = ""
    }
    if ($PSVersionTable.PSVersion.Major -ge 6) {
        foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives", "System.Windows.Forms", "System.Windows.Forms.Primitives", "System.ComponentModel.Primitives")) {
            try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
        }
    } else {
        Add-Type -AssemblyName System.Windows.Forms -ErrorAction SilentlyContinue
        Add-Type -AssemblyName System.Drawing -ErrorAction SilentlyContinue
    }
    $th = [System.Threading.Thread]::new([System.Threading.ThreadStart]{
        try {
            if ([System.Windows.Forms.Clipboard]::ContainsImage()) {
                $img = [System.Windows.Forms.Clipboard]::GetImage()
                if ($null -ne $img) {
                    try {
                        $result["hasImage"] = $true
                        $result["imgWidth"] = [int]$img.Width
                        $result["imgHeight"] = [int]$img.Height
                    } finally {
                        $img.Dispose()
                    }
                }
            }
            if ([System.Windows.Forms.Clipboard]::ContainsText()) {
                $txt = [System.Windows.Forms.Clipboard]::GetText()
                if ($null -ne $txt) {
                    $trimmed = $txt.Trim()
                    $result["hasText"] = ($trimmed.Length -gt 0)
                    $result["textLength"] = $trimmed.Length
                    $result["textSample"] = if ($trimmed.Length -gt 120) { $trimmed.Substring(0, 120) } else { $trimmed }
                }
            }
        } catch {
            $result["error"] = $_.Exception.Message
        }
    })
    $th.SetApartmentState([System.Threading.ApartmentState]::STA)
    $th.IsBackground = $true
    $th.Start()
    [void]$th.Join(4000)
    return [PSCustomObject]$result
}

function Save-TargetProofSnapshot {
    param(
        $Ctx,
        [int]$X1,
        [int]$Y1,
        [int]$X2,
        [int]$Y2
    )
    if ([string]::IsNullOrWhiteSpace($Ctx.proofsDir)) { return "" }
    try {
        New-Item -ItemType Directory -Path $Ctx.proofsDir -Force | Out-Null
        if ($PSVersionTable.PSVersion.Major -ge 6) {
            foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives")) {
                [void][System.Reflection.Assembly]::Load($asmName)
            }
        } else {
            Add-Type -AssemblyName System.Drawing -ErrorAction Stop
        }
        $scr = [Tools3000AutoInput]::GetPrimaryScreenRect()
        $sw = [math]::Max(1, $scr.Right - $scr.Left)
        $sh = [math]::Max(1, $scr.Bottom - $scr.Top)

        $bmp = New-Object System.Drawing.Bitmap($sw, $sh, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        try {
            $g = [System.Drawing.Graphics]::FromImage($bmp)
            try {
                $g.CopyFromScreen($scr.Left, $scr.Top, 0, 0, (New-Object System.Drawing.Size($sw, $sh)), [System.Drawing.CopyPixelOperation]::SourceCopy)
                $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias

                $rx = [math]::Min($X1, $X2)
                $ry = [math]::Min($Y1, $Y2)
                $rw = [math]::Abs($X2 - $X1)
                $rh = [math]::Abs($Y2 - $Y1)

                $penRed = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(245, 255, 36, 36), 4.0)
                $penCross = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(245, 250, 204, 21), 2.0)
                $bgBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(220, 15, 23, 42))
                $fgBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 248, 250, 252))
                $font = New-Object System.Drawing.Font("Consolas", 18, [System.Drawing.FontStyle]::Bold)
                try {
                    $g.DrawRectangle($penRed, $rx, $ry, $rw, $rh)
                    $corners = @(
                        [System.Drawing.Point]::new($rx, $ry),
                        [System.Drawing.Point]::new(($rx + $rw), $ry),
                        [System.Drawing.Point]::new($rx, ($ry + $rh)),
                        [System.Drawing.Point]::new(($rx + $rw), ($ry + $rh))
                    )
                    foreach ($pt in $corners) {
                        $px = [int]$pt.X; $py = [int]$pt.Y
                        $g.DrawLine($penCross, $px - 18, $py, $px + 18, $py)
                        $g.DrawLine($penCross, $px, $py - 18, $px, $py + 18)
                    }
                    $label = "$($Ctx.scenarioId) Target: ${rw}x${rh} ($rx,$ry)-($($rx + $rw),$($ry + $rh))"
                    $sz = $g.MeasureString($label, $font)
                    $lx = [math]::Max(12, [math]::Min($rx, $sw - [int]$sz.Width - 28))
                    $ly = if ($ry -gt ([int]$sz.Height + 24)) { $ry - [int]$sz.Height - 16 } else { $ry + 12 }
                    $g.FillRectangle($bgBrush, $lx - 8, $ly - 4, [int]$sz.Width + 16, [int]$sz.Height + 8)
                    $g.DrawRectangle($penRed, $lx - 8, $ly - 4, [int]$sz.Width + 16, [int]$sz.Height + 8)
                    $g.DrawString($label, $font, $fgBrush, [float]$lx, [float]$ly)
                } finally {
                    $penRed.Dispose(); $penCross.Dispose(); $bgBrush.Dispose(); $fgBrush.Dispose(); $font.Dispose()
                }
            } finally {
                $g.Dispose()
            }

            $outFile = Join-Path $Ctx.proofsDir "$($Ctx.scenarioId)_target_proof.png"
            $bmp.Save($outFile, [System.Drawing.Imaging.ImageFormat]::Png)
            $Ctx.proofImagePath = $outFile
            return $outFile
        } finally {
            $bmp.Dispose()
        }
    } catch {
        Write-Host "[WARN] 生成视觉证据快照失败 ($($Ctx.scenarioId)): $($_.Exception.Message)" -ForegroundColor Yellow
        return ""
    }
}

$StepHandlers = @{
    "open_asset" = {
        param($Step, $Ctx)
        $assetAbs = Join-Path $Ctx.assetsRoot (([string]$Step.asset) -replace '/', '\')
        if (-not (Test-Path -LiteralPath $assetAbs -PathType Leaf)) {
            throw "[ERROR] open_asset 资产不存在: $assetAbs"
        }
        $viewer = if ($Step.PSObject.Properties["viewer"]) { [string]$Step.viewer } else { "" }
        $picasaExe = Join-Path (Split-Path -Parent $Ctx.exePath) "Tools3000_Picasa_Viewer.exe"
        if ($viewer -eq "picasa" -and (Test-Path -LiteralPath $picasaExe)) {
            $alreadyShowingSame = $false
            if ($Ctx.lastPicasaAsset -eq $assetAbs) {
                foreach ($curHp in $Ctx.spawnedHelpers) {
                    if ($curHp -and -not $curHp.HasExited) { $alreadyShowingSame = $true; break }
                }
            }
            if (-not $alreadyShowingSame) {
                Stop-BenchmarkHelpers -Ctx $Ctx -KeepTempPaths
                $p = Start-Process -FilePath $picasaExe -ArgumentList @("`"$assetAbs`"") -PassThru
                $Ctx.spawnedHelpers.Add($p) | Out-Null
                $Ctx.lastPicasaAsset = $assetAbs
            }
        } else {
            $targetUrl = $assetAbs
            if ($Step.PSObject.Properties["anchor"] -and $Step.anchor) {
                $uri = ([System.Uri]$assetAbs).AbsoluteUri + [string]$Step.anchor
                $targetUrl = $uri
            }
            Start-Process -FilePath $targetUrl | Out-Null
        }
        $waitMs = if ($Step.PSObject.Properties["waitMs"]) { [int]$Step.waitMs } else { 800 }
        Start-Sleep -Milliseconds $waitMs
    }

    "open_calibrated_stage" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $assetAbs = Join-Path $Ctx.assetsRoot (([string]$Step.asset) -replace '/', '\')
        if (-not (Test-Path -LiteralPath $assetAbs -PathType Leaf)) {
            throw "[ERROR] open_calibrated_stage 资产不存在: $assetAbs"
        }
        $mode = if ($Step.PSObject.Properties["mode"] -and $Step.mode) { [string]$Step.mode } else { "video" }
        $targetW = if ($Step.PSObject.Properties["targetW"]) { [int]$Step.targetW } else { 1920 }
        $targetH = if ($Step.PSObject.Properties["targetH"]) { [int]$Step.targetH } else { 1080 }
        $waitMs = if ($Step.PSObject.Properties["waitMs"]) { [int]$Step.waitMs } else { 1200 }

        # 若已存在存活的同一校准舞台，直接置顶并刷新物理坐标
        Stop-BenchmarkHelpers -Ctx $Ctx -KeepTempPaths

        $browserExe = Find-ChromiumAppBrowser
        if ([string]::IsNullOrWhiteSpace($browserExe)) {
            throw "[ERROR] open_calibrated_stage 未找到 Microsoft Edge 或 Google Chrome，无法启动无边框隔离校准舞台"
        }

        $runToken = "s" + [Guid]::NewGuid().ToString("N").Substring(0, 10)
        $tempProfile = Join-Path ([System.IO.Path]::GetTempPath()) ("t3k_bench_stage_prof_" + $PID + "_" + $runToken)
        New-Item -ItemType Directory -Path $tempProfile -Force | Out-Null
        $Ctx.tempPaths.Add($tempProfile) | Out-Null

        $fileUri = ([System.Uri]$assetAbs).AbsoluteUri
        $stageUrl = "${fileUri}?bench=1&mode=${mode}&targetW=${targetW}&targetH=${targetH}&token=${runToken}"

        $work = [Tools3000AutoInput]::GetPrimaryWorkArea()
        $workW = [math]::Max(800, $work.Right - $work.Left)
        $workH = [math]::Max(600, $work.Bottom - $work.Top)

        $argList = @(
            "--app=$stageUrl",
            "--new-window",
            "--user-data-dir=`"$tempProfile`"",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-features=msEdgeSidebarV2",
            "--window-position=$($work.Left),$($work.Top)",
            "--window-size=$workW,$workH"
        )
        $proc = Start-Process -FilePath $browserExe -ArgumentList $argList -PassThru
        $Ctx.spawnedHelpers.Add($proc) | Out-Null

        # 轮询精准锁定带本轮唯一 token 的校准舞台 HWND
        $hwnd = [IntPtr]::Zero
        $deadline = [DateTime]::UtcNow.AddSeconds(15)
        while ([DateTime]::UtcNow -lt $deadline) {
            $hwnd = [Tools3000AutoInput]::FindTopWindowByTitlePrefix("T3K_BENCH_STAGE|", "token=$runToken")
            if ($hwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 120
        }
        if ($hwnd -eq [IntPtr]::Zero) {
            throw "[ERROR] open_calibrated_stage 等待校准舞台窗口就绪超时 (token=$runToken)"
        }

        # 强制恢复正常窗口态并置顶（HWND_TOPMOST = -1）贴齐精确物理工作区，防止 Windows 前台锁导致舞台被 IDE 遮挡
        [void][Tools3000AutoInput]::ShowWindow($hwnd, 9) # SW_RESTORE
        [void][Tools3000AutoInput]::SetWindowPos($hwnd, [IntPtr](-1), $work.Left, $work.Top, $workW, $workH, 0x0040)
        [void][Tools3000AutoInput]::BringWindowToTop($hwnd)
        [void][Tools3000AutoInput]::SetForegroundWindow($hwnd)
        Start-Sleep -Milliseconds ([math]::Max(450, $waitMs))

        $titleNow = [Tools3000AutoInput]::GetWindowTitle($hwnd)
        $parsed = Parse-BenchStageTitle -Title $titleNow
        $origin = [Tools3000AutoInput]::GetClientOriginScreen($hwnd)
        $cliSize = [Tools3000AutoInput]::GetClientSizeRect($hwnd)

        if ($parsed -and $parsed.rect -and $parsed.rect.Width -ge 100 -and $parsed.rect.Height -ge 100) {
            $absL = $origin.X + $parsed.rect.Left
            $absT = $origin.Y + $parsed.rect.Top
            $absR = $origin.X + $parsed.rect.Right
            $absB = $origin.Y + $parsed.rect.Bottom
        } else {
            $absL = $origin.X
            $absT = $origin.Y
            $absR = $origin.X + ($cliSize.Right - $cliSize.Left)
            $absB = $origin.Y + ($cliSize.Bottom - $cliSize.Top)
        }

        $stagePid = [Tools3000AutoInput]::GetWindowPid($hwnd)
        if ($stagePid -gt 0) { $Ctx.helperPids.Add($stagePid) | Out-Null }
        $Ctx.stageHwnd = $hwnd
        $Ctx.stagePid = $stagePid
        $Ctx.activeTargetRect = [PSCustomObject]@{
            Left      = $absL
            Top       = $absT
            Right     = $absR
            Bottom    = $absB
            Width     = [math]::Max(1, $absR - $absL)
            Height    = [math]::Max(1, $absB - $absT)
            Source    = "calibrated_stage:$mode"
            Dpr       = if ($parsed) { $parsed.dpr } else { 1.0 }
            Telemetry = if ($parsed) { $parsed.raw } else { "" }
        }
        Write-Host ("[INFO] [STAGE] 校准舞台已锚定 ({0}): physRect=({1},{2})-({3},{4}) [{5}x{6}], dpr={7}" -f `
            $mode, $absL, $absT, $absR, $absB, $Ctx.activeTargetRect.Width, $Ctx.activeTargetRect.Height, $Ctx.activeTargetRect.Dpr) -ForegroundColor DarkCyan
    }

    "open_calibrated_image" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $assetAbs = Join-Path $Ctx.assetsRoot (([string]$Step.asset) -replace '/', '\')
        if (-not (Test-Path -LiteralPath $assetAbs -PathType Leaf)) {
            throw "[ERROR] open_calibrated_image 资产不存在: $assetAbs"
        }
        $waitMs = if ($Step.PSObject.Properties["waitMs"]) { [int]$Step.waitMs } else { 800 }

        # 若同一个无边框 1:1 图像宿主仍在运行，直接置顶并刷新物理坐标
        if ($Ctx.lastCalibratedImage -eq $assetAbs -and $Ctx.imageHwnd -ne [IntPtr]::Zero -and [Tools3000AutoInput]::IsWindow($Ctx.imageHwnd)) {
            [void][Tools3000AutoInput]::BringWindowToTop($Ctx.imageHwnd)
            [void][Tools3000AutoInput]::SetForegroundWindow($Ctx.imageHwnd)
            Start-Sleep -Milliseconds ([math]::Min($waitMs, 350))
            $rcReuse = New-Object Tools3000AutoInput+RECT
            if ([Tools3000AutoInput]::GetWindowRect($Ctx.imageHwnd, [ref]$rcReuse)) {
                $Ctx.activeTargetRect = [PSCustomObject]@{
                    Left   = $rcReuse.Left
                    Top    = $rcReuse.Top
                    Right  = $rcReuse.Right
                    Bottom = $rcReuse.Bottom
                    Width  = [math]::Max(1, $rcReuse.Right - $rcReuse.Left)
                    Height = [math]::Max(1, $rcReuse.Bottom - $rcReuse.Top)
                    Source = "calibrated_image:" + (Split-Path -Leaf $assetAbs)
                }
                return
            }
        }

        Stop-BenchmarkHelpers -Ctx $Ctx -KeepTempPaths

        $runToken = "img_" + [Guid]::NewGuid().ToString("N").Substring(0, 10)
        $winTitle = "T3K_BENCH_IMG_$runToken"
        $helperScriptPath = Join-Path ([System.IO.Path]::GetTempPath()) ("t3k_bench_imghost_" + $PID + "_" + $runToken + ".ps1")
        $Ctx.tempPaths.Add($helperScriptPath) | Out-Null

        # 独立轻量 WinForms 宿主：第一行强制 PER_MONITOR_AWARE_V2，确保 1:1 物理像素 0 缩放、0 标题栏、0 黑边
        $helperCode = @'
param([string]$ImagePath, [string]$WindowTitle)
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class T3kImgHostNative {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")]
    public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr dpiContext);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool SystemParametersInfoW(uint uiAction, uint uiParam, out RECT pvParam, uint fWinIni);
    [DllImport("user32.dll")]
    public static extern int GetSystemMetrics(int nIndex);
    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    public static RECT GetWorkArea() {
        RECT r = new RECT();
        if (!SystemParametersInfoW(0x0030, 0, out r, 0)) {
            r.Left = 0; r.Top = 0; r.Right = GetSystemMetrics(0); r.Bottom = GetSystemMetrics(1);
        }
        return r;
    }
}
"@
try { [void][T3kImgHostNative]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

if ($PSVersionTable.PSVersion.Major -ge 6) {
    foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives", "System.Windows.Forms", "System.Windows.Forms.Primitives", "System.ComponentModel.Primitives")) {
        try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
    }
} else {
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -AssemblyName System.Drawing
}

$bytes = [System.IO.File]::ReadAllBytes($ImagePath)
$ms = New-Object System.IO.MemoryStream(,$bytes)
$img = [System.Drawing.Image]::FromStream($ms)
$natW = [int]$img.Width
$natH = [int]$img.Height

$wa = [T3kImgHostNative]::GetWorkArea()
$waW = [math]::Max(320, $wa.Right - $wa.Left)
$waH = [math]::Max(240, $wa.Bottom - $wa.Top)

if ($natW -le $waW -and $natH -le $waH) {
    $winW = $natW
    $winH = $natH
} else {
    $scale = [math]::Min([double]$waW / [double]$natW, [double]$waH / [double]$natH)
    $winW = [math]::Max(1, [int][math]::Floor($natW * $scale))
    $winH = [math]::Max(1, [int][math]::Floor($natH * $scale))
}

$posX = $wa.Left + [int][math]::Floor(($waW - $winW) / 2.0)
$posY = $wa.Top + [int][math]::Floor(($waH - $winH) / 2.0)

$form = New-Object System.Windows.Forms.Form
$form.Text = $WindowTitle
$form.FormBorderStyle = [System.Windows.Forms.FormBorderStyle]::None
$form.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
$form.ShowInTaskbar = $false
$form.TopMost = $true
$form.AutoScaleMode = [System.Windows.Forms.AutoScaleMode]::None
$form.BackColor = [System.Drawing.Color]::Black
$form.Margin = New-Object System.Windows.Forms.Padding(0)
$form.Padding = New-Object System.Windows.Forms.Padding(0)
$form.Location = New-Object System.Drawing.Point($posX, $posY)
$form.ClientSize = New-Object System.Drawing.Size($winW, $winH)

$pb = New-Object System.Windows.Forms.PictureBox
$pb.Dock = [System.Windows.Forms.DockStyle]::Fill
$pb.SizeMode = [System.Windows.Forms.PictureBoxSizeMode]::StretchImage
$pb.Image = $img
$form.Controls.Add($pb)

$form.Add_Shown({
    $form.Bounds = New-Object System.Drawing.Rectangle($posX, $posY, $winW, $winH)
    [void][T3kImgHostNative]::SetWindowPos($form.Handle, [IntPtr](-1), $posX, $posY, $winW, $winH, 0x0040)
    $form.Activate()
})
$form.Add_FormClosed({
    $pb.Image = $null
    $img.Dispose()
    $ms.Dispose()
})
[void][System.Windows.Forms.Application]::Run($form)
'@
        [System.IO.File]::WriteAllText($helperScriptPath, $helperCode, [System.Text.UTF8Encoding]::new($false))

        $proc = Start-Process -FilePath "pwsh.exe" -ArgumentList @(
            "-NoProfile", "-ExecutionPolicy", "Bypass", "-STA", "-WindowStyle", "Hidden",
            "-File", "`"$helperScriptPath`"",
            "-ImagePath", "`"$assetAbs`"",
            "-WindowTitle", "`"$winTitle`""
        ) -PassThru
        $Ctx.spawnedHelpers.Add($proc) | Out-Null

        $hwnd = [IntPtr]::Zero
        $deadline = [DateTime]::UtcNow.AddSeconds(10)
        while ([DateTime]::UtcNow -lt $deadline) {
            if ($proc.HasExited) {
                throw "[ERROR] open_calibrated_image 宿主进程提前退出 (ExitCode=$($proc.ExitCode)): $assetAbs"
            }
            $hwnd = [Tools3000AutoInput]::FindTopWindowByTitlePrefix($winTitle, "")
            if ($hwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 80
        }
        if ($hwnd -eq [IntPtr]::Zero) {
            throw "[ERROR] open_calibrated_image 等待无边框图像宿主窗口超时: $assetAbs"
        }

        [void][Tools3000AutoInput]::SetWindowPos($hwnd, [IntPtr](-1), 0, 0, 0, 0, 0x0043) # HWND_TOPMOST | SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW
        [void][Tools3000AutoInput]::BringWindowToTop($hwnd)
        [void][Tools3000AutoInput]::SetForegroundWindow($hwnd)
        Start-Sleep -Milliseconds $waitMs

        $rc = New-Object Tools3000AutoInput+RECT
        if (-not [Tools3000AutoInput]::GetWindowRect($hwnd, [ref]$rc)) {
            throw "[ERROR] open_calibrated_image 无法读取宿主窗口 GetWindowRect"
        }

        $imgPid = [Tools3000AutoInput]::GetWindowPid($hwnd)
        if ($imgPid -gt 0) { $Ctx.helperPids.Add($imgPid) | Out-Null }
        $Ctx.imageHwnd = $hwnd
        $Ctx.imagePid = $imgPid
        $Ctx.lastCalibratedImage = $assetAbs
        $Ctx.activeTargetRect = [PSCustomObject]@{
            Left   = $rc.Left
            Top    = $rc.Top
            Right  = $rc.Right
            Bottom = $rc.Bottom
            Width  = [math]::Max(1, $rc.Right - $rc.Left)
            Height = [math]::Max(1, $rc.Bottom - $rc.Top)
            Source = "calibrated_image:" + (Split-Path -Leaf $assetAbs)
        }
        Write-Host ("[INFO] [IMG-HOST] 1:1 无边框目标图已就绪 ({0}): physRect=({1},{2})-({3},{4}) [{5}x{6}]" -f `
            (Split-Path -Leaf $assetAbs), $rc.Left, $rc.Top, $rc.Right, $rc.Bottom, $Ctx.activeTargetRect.Width, $Ctx.activeTargetRect.Height) -ForegroundColor DarkCyan
    }

    "drag_target_rect" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        if ($null -eq $Ctx.activeTargetRect) {
            throw "[ERROR] drag_target_rect 缺少 activeTargetRect，必须先执行 open_calibrated_stage 或 open_calibrated_image"
        }
        $t = $Ctx.activeTargetRect
        $insetPx = if ($Step.PSObject.Properties["insetPx"]) { [int]$Step.insetPx } else { 0 }
        $steps = if ($Step.PSObject.Properties["steps"]) { [int]$Step.steps } else { 10 }
        $clampToWork = if ($Step.PSObject.Properties["clampToWorkArea"]) { [bool]$Step.clampToWorkArea } else { $true }

        $reqW = if ($Step.PSObject.Properties["targetWidth"] -and [int]$Step.targetWidth -gt 0) { [int]$Step.targetWidth } else { 0 }
        $reqH = if ($Step.PSObject.Properties["targetHeight"] -and [int]$Step.targetHeight -gt 0) { [int]$Step.targetHeight } else { 0 }

        if ($reqW -gt 0 -and $reqH -gt 0) {
            if ([math]::Abs($t.Width - $reqW) -le 2 -and [math]::Abs($t.Height - $reqH) -le 2) {
                $x1 = [int]$t.Left
                $y1 = [int]$t.Top
                $x2 = $x1 + $reqW
                $y2 = $y1 + $reqH
            } else {
                $cx = [int][math]::Floor(($t.Left + $t.Right) / 2.0)
                $cy = [int][math]::Floor(($t.Top + $t.Bottom) / 2.0)
                $x1 = $cx - [int][math]::Floor($reqW / 2.0)
                $y1 = $cy - [int][math]::Floor($reqH / 2.0)
                $x2 = $x1 + $reqW
                $y2 = $y1 + $reqH
            }
        } else {
            $x1 = [int]$t.Left + $insetPx
            $y1 = [int]$t.Top + $insetPx
            $x2 = [int]$t.Right - $insetPx
            $y2 = [int]$t.Bottom - $insetPx
        }

        if ($clampToWork) {
            $scr = [Tools3000AutoInput]::GetPrimaryScreenRect()
            $wWanted = [math]::Max(16, $x2 - $x1)
            $hWanted = [math]::Max(16, $y2 - $y1)
            if ($x1 -lt $scr.Left) { $x1 = $scr.Left; $x2 = $x1 + $wWanted }
            if ($y1 -lt $scr.Top) { $y1 = $scr.Top; $y2 = $y1 + $hWanted }
            if ($x2 -gt $scr.Right) { $x2 = $scr.Right; $x1 = [math]::Max($scr.Left, $x2 - $wWanted) }
            if ($y2 -gt $scr.Bottom) { $y2 = $scr.Bottom; $y1 = [math]::Max($scr.Top, $y2 - $hWanted) }
        }

        $Ctx.lastDragRect = [PSCustomObject]@{
            Left   = $x1
            Top    = $y1
            Right  = $x2
            Bottom = $y2
            Width  = [math]::Max(0, $x2 - $x1)
            Height = [math]::Max(0, $y2 - $y1)
        }

        # 首次框选自动落盘视觉校准审计证据图
        if ([string]::IsNullOrWhiteSpace($Ctx.proofImagePath) -and -not [string]::IsNullOrWhiteSpace($Ctx.proofsDir)) {
            $proofPath = Save-TargetProofSnapshot -Ctx $Ctx -X1 $x1 -Y1 $y1 -X2 $x2 -Y2 $y2
            if (-not [string]::IsNullOrWhiteSpace($proofPath)) {
                Write-Host "[INFO] [PROOF] 视觉校准快照已保存: $proofPath" -ForegroundColor DarkCyan
            }
        }

        [Tools3000AutoInput]::DragMouse($x1, $y1, $x2, $y2, $steps, $false)
    }

    "scroll_stage_to_bottom" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $delta = if ($Step.PSObject.Properties["delta"]) { [int]$Step.delta } else { -240 }
        $maxSteps = if ($Step.PSObject.Properties["maxSteps"]) { [int]$Step.maxSteps } else { 55 }
        $intervalMs = if ($Step.PSObject.Properties["intervalMs"]) { [int]$Step.intervalMs } else { 220 }

        $rectRef = if ($null -ne $Ctx.lastDragRect) { $Ctx.lastDragRect } else { $Ctx.activeTargetRect }
        if ($null -eq $rectRef) {
            throw "[ERROR] scroll_stage_to_bottom 缺少目标区域坐标"
        }
        $mx = [int][math]::Floor(($rectRef.Left + $rectRef.Right) / 2.0)
        $my = [int][math]::Floor(($rectRef.Top + $rectRef.Bottom) / 2.0)
        [void][Tools3000AutoInput]::SetCursorPos($mx, $my)
        Start-Sleep -Milliseconds 120

        $sentSteps = 0
        $reachedBottom = $false
        $lastScrollY = -1
        $lastMaxScrollY = 0
        $stagnantCount = 0

        for ($i = 1; $i -le $maxSteps; $i++) {
            [void][Tools3000AutoInput]::SetCursorPos($mx, $my)
            [Tools3000AutoInput]::SendWheel($delta)
            $sentSteps = $i
            Start-Sleep -Milliseconds $intervalMs

            if ($Ctx.stageHwnd -ne [IntPtr]::Zero -and [Tools3000AutoInput]::IsWindow($Ctx.stageHwnd)) {
                $t = [Tools3000AutoInput]::GetWindowTitle($Ctx.stageHwnd)
                $parsed = Parse-BenchStageTitle -Title $t
                if ($parsed) {
                    $lastMaxScrollY = $parsed.maxScrollY
                    if ($parsed.atBottom -and $parsed.maxScrollY -gt 0) {
                        $lastScrollY = $parsed.scrollY
                        $reachedBottom = $true
                        break
                    }
                    if ($parsed.scrollY -eq $lastScrollY) {
                        $stagnantCount++
                        if ($stagnantCount -ge 4 -and $parsed.maxScrollY -gt 0 -and $parsed.scrollY -ge ($parsed.maxScrollY - 32)) {
                            $reachedBottom = $true
                            break
                        }
                    } else {
                        $stagnantCount = 0
                        $lastScrollY = $parsed.scrollY
                    }
                }
            }
        }

        $Ctx.scrollTelemetry = [PSCustomObject]@{
            steps         = $sentSteps
            scrollY       = $lastScrollY
            maxScrollY    = $lastMaxScrollY
            reachedBottom = $reachedBottom
        }
        Write-Host ("[INFO] [SCROLL] 滚动驱动完成: steps={0}/{1}, scrollY={2}/{3}, atBottom={4}" -f `
            $sentSteps, $maxSteps, $lastScrollY, $lastMaxScrollY, $reachedBottom) -ForegroundColor DarkCyan
    }

    "invoke_hotkey" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $name = [string]$Step.name
        $dispatched = $false
        $rootPidVal = if ($Ctx.PSObject.Properties["rootPid"]) { [uint32]$Ctx.rootPid } else { [uint32]0 }
        $logPathVal = if ($Ctx.PSObject.Properties["logPath"]) { [string]$Ctx.logPath } else { "" }
        if ($rootPidVal -gt 0 -and -not [string]::IsNullOrWhiteSpace($logPathVal) -and $HotkeyRegistryNameMap.ContainsKey($name)) {
            $regName = $HotkeyRegistryNameMap[$name]
            $hkTimeout = if ($Ctx.PSObject.Properties["isLiveBench"] -and $Ctx.isLiveBench) { 200 } else { 4000 }
            $hkId = Try-GetRegisteredHotkeyId -LogPath $logPathVal -RegName $regName -TimeoutMs $hkTimeout
            if ($null -ne $hkId) {
                $msgHwnd = [Tools3000AutoInput]::FindWindowByClassForPid("Tools3000_MessageWindow", $rootPidVal, $false)
                if ($msgHwnd -ne [IntPtr]::Zero) {
                    [void][Tools3000AutoInput]::PostMessageW($msgHwnd, [Tools3000AutoInput]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
                    $dispatched = $true
                }
            }
        }
        if (-not $dispatched) {
            $chord = if ($Step.PSObject.Properties["keys"] -and $Step.keys) { [string]$Step.keys } elseif ($DefaultHotkeyChords.ContainsKey($name)) { $DefaultHotkeyChords[$name] } else { throw "[ERROR] 未知热键名: $name" }
            if ($chord -match '^Double\+(.+)$') {
                $vkArr = Resolve-VkChord $Matches[1]
                [Tools3000AutoInput]::SendDoubleTapVk($vkArr[0])
            } else {
                [Tools3000AutoInput]::SendVkChord((Resolve-VkChord $chord))
            }
        }
        Start-Sleep -Milliseconds 180
    }

    "post_app_msg" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $cls = if ($Step.PSObject.Properties["class"]) { [string]$Step.class } else { "" }
        $procName = if ($Step.PSObject.Properties["processName"]) { [string]$Step.processName } else { "" }
        $msgName = [string]$Step.msg
        $msgId = if ($Win32MsgMap.ContainsKey($msgName)) { [uint32]$Win32MsgMap[$msgName] } else { [uint32]$msgName }
        $wParam = if ($Step.PSObject.Properties["wParam"]) { [IntPtr][int64]$Step.wParam } else { [IntPtr]::Zero }
        $lParam = if ($Step.PSObject.Properties["lParam"]) { [IntPtr][int64]$Step.lParam } else { [IntPtr]::Zero }
        $rootPidVal = if ($Ctx.PSObject.Properties["rootPid"]) { [uint32]$Ctx.rootPid } else { [uint32]0 }
        $hwnd = [IntPtr]::Zero
        if (-not [string]::IsNullOrEmpty($cls)) {
            if ($rootPidVal -gt 0) { $hwnd = [Tools3000AutoInput]::FindWindowByClassForPid($cls, $rootPidVal, $false) }
            if ($hwnd -eq [IntPtr]::Zero) { $hwnd = [Tools3000AutoInput]::FindWindowW($cls, $null) }
        } elseif (-not [string]::IsNullOrEmpty($procName)) {
            $targetPids = @()
            if ($rootPidVal -gt 0) {
                $targetPids = @(Get-CimInstance Win32_Process -Filter "Name='$procName.exe' AND ParentProcessId=$rootPidVal" -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.ProcessId })
            }
            if ($targetPids.Count -eq 0) {
                $targetPids = @(Get-Process -Name $procName -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.Id })
            }
            if ($targetPids.Count -gt 0) {
                $hwnd = [Tools3000AutoInput]::FindVisibleWindowForPids([uint32[]]$targetPids)
            }
        }
        if ($hwnd -ne [IntPtr]::Zero) {
            [void][Tools3000AutoInput]::PostMessageW($hwnd, $msgId, $wParam, $lParam)
        }
    }

    "wait_window" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $timeoutMs = if ($Step.PSObject.Properties["timeoutMs"]) { [int]$Step.timeoutMs } else { 4000 }
        $wantVisible = if ($Step.PSObject.Properties["visible"]) { [bool]$Step.visible } else { $true }
        $cls = if ($Step.PSObject.Properties["class"]) { [string]$Step.class } else { "" }
        $procName = if ($Step.PSObject.Properties["processName"]) { [string]$Step.processName } else { "" }
        $rootPidVal = if ($Ctx.PSObject.Properties["rootPid"]) { [uint32]$Ctx.rootPid } else { [uint32]0 }
        $deadline = [DateTime]::UtcNow.AddMilliseconds($timeoutMs)
        while ([DateTime]::UtcNow -lt $deadline) {
            $isVis = $false
            $matchedHwnd = [IntPtr]::Zero
            if (-not [string]::IsNullOrEmpty($cls)) {
                $h = if ($rootPidVal -gt 0) { [Tools3000AutoInput]::FindWindowByClassForPid($cls, $rootPidVal, $true) } else { [IntPtr]::Zero }
                if ($h -eq [IntPtr]::Zero -and $rootPidVal -eq 0) {
                    $h2 = [Tools3000AutoInput]::FindWindowW($cls, $null)
                    if ($h2 -ne [IntPtr]::Zero -and [Tools3000AutoInput]::IsWindowVisible($h2)) {
                        $isVis = $true
                        $matchedHwnd = $h2
                    }
                } elseif ($h -ne [IntPtr]::Zero) {
                    $isVis = $true
                    $matchedHwnd = $h
                }
            } elseif (-not [string]::IsNullOrEmpty($procName)) {
                $pids = @(Get-Process -Name $procName -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.Id })
                $isVis = ($pids.Count -gt 0) -and [Tools3000AutoInput]::HasVisibleWindowForPids($pids)
            }
            if ($isVis -eq $wantVisible) {
                # 实时记录存活贴图物理尺寸与 OCR 窗口显现次数，供 Workload Validity Gate 使用
                if ($wantVisible -and $matchedHwnd -ne [IntPtr]::Zero) {
                    if ($cls -eq "Tools3000_PinWindow") {
                        $cli = [Tools3000AutoInput]::GetClientSizeRect($matchedHwnd)
                        $pw = [math]::Max(0, $cli.Right - $cli.Left)
                        $ph = [math]::Max(0, $cli.Bottom - $cli.Top)
                        if ($pw -gt 0 -and $ph -gt 0) {
                            $Ctx.observedPinRect = [PSCustomObject]@{ Width = $pw; Height = $ph; Source = "PinWindow.GetClientRect" }
                        }
                    } elseif ($cls -eq "Tools3000_OcrResult") {
                        $Ctx.observedOcrCount = [int]$Ctx.observedOcrCount + 1
                    }
                }
                return
            }
            Start-Sleep -Milliseconds 60
        }
        throw "[ERROR] wait_window 超时 (${timeoutMs}ms): class=$cls, processName=$procName, wantVisible=$wantVisible"
    }

    "drag_client" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $h = [Tools3000AutoInput]::FindWindowW([string]$Step.class, $null)
        $ox = 0; $oy = 0
        if ($h -ne [IntPtr]::Zero) {
            $rc = New-Object Tools3000AutoInput+RECT
            if ([Tools3000AutoInput]::GetWindowRect($h, [ref]$rc)) {
                $ox = $rc.Left; $oy = $rc.Top
            }
        }
        $steps = if ($Step.PSObject.Properties["steps"]) { [int]$Step.steps } else { 8 }
        $x1 = $ox + [int]$Step.x1; $y1 = $oy + [int]$Step.y1
        $x2 = $ox + [int]$Step.x2; $y2 = $oy + [int]$Step.y2
        $Ctx.lastDragRect = [PSCustomObject]@{ Left = $x1; Top = $y1; Right = $x2; Bottom = $y2; Width = [math]::Abs($x2 - $x1); Height = [math]::Abs($y2 - $y1) }
        [Tools3000AutoInput]::DragMouse($x1, $y1, $x2, $y2, $steps, $false)
    }

    "drag_screen" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $steps = if ($Step.PSObject.Properties["steps"]) { [int]$Step.steps } else { 8 }
        [Tools3000AutoInput]::DragMouse([int]$Step.x1, [int]$Step.y1, [int]$Step.x2, [int]$Step.y2, $steps, $false)
    }

    "right_drag_screen" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $steps = if ($Step.PSObject.Properties["steps"]) { [int]$Step.steps } else { 10 }
        [Tools3000AutoInput]::DragMouse([int]$Step.x1, [int]$Step.y1, [int]$Step.x2, [int]$Step.y2, $steps, $true)
    }

    "send_keys" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $keysStr = [string]$Step.keys
        [Tools3000AutoInput]::SendVkChord((Resolve-VkChord $keysStr))
        Start-Sleep -Milliseconds 120
        if ($keysStr -ieq "Ctrl+C" -and $Ctx.observedOcrCount -gt 0) {
            Start-Sleep -Milliseconds 120
            $cb = Get-ClipboardSnapshotSta
            if ($cb.hasText -and $cb.textLength -gt [int]$Ctx.observedClipboardOcrChars) {
                $Ctx.observedClipboardOcrChars = [int]$cb.textLength
            }
        }
    }

    "type_text" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        [Tools3000AutoInput]::SendUnicodeText([string]$Step.text)
    }

    "mouse_wheel" = {
        param($Step, $Ctx)
        Initialize-GuiAutomationNative
        $delta = [int]$Step.delta
        $repeat = if ($Step.PSObject.Properties["repeat"]) { [int]$Step.repeat } else { 1 }
        $intervalMs = if ($Step.PSObject.Properties["intervalMs"]) { [int]$Step.intervalMs } else { 100 }
        for ($i = 0; $i -lt $repeat; $i++) {
            [Tools3000AutoInput]::SendWheel($delta)
            Start-Sleep -Milliseconds $intervalMs
        }
    }

    "clipboard_inject" = {
        param($Step, $Ctx)
        $assetAbs = Join-Path $Ctx.assetsRoot (([string]$Step.asset) -replace '/', '\')
        if (-not (Test-Path -LiteralPath $assetAbs -PathType Leaf)) {
            throw "[ERROR] clipboard_inject 资产不存在: $assetAbs"
        }
        $txt = Get-Content -LiteralPath $assetAbs -Raw -Encoding UTF8
        Set-Clipboard -Value $txt
    }

    "sleep" = {
        param($Step, $Ctx)
        Start-Sleep -Milliseconds ([int]$Step.ms)
    }

    "worker_invoke" = {
        param($Step, $Ctx)
        $workerName = [string]$Step.worker
        $timeoutMs = if ($Step.PSObject.Properties["timeoutMs"]) { [int]$Step.timeoutMs } else { 5000 }
        $argList = @("--worker=$workerName")
        if ($Step.PSObject.Properties["asset"] -and $Step.asset) {
            $assetAbs = Join-Path $Ctx.assetsRoot (([string]$Step.asset) -replace '/', '\')
            $argList += "`"$assetAbs`""
        }
        $workerTarget = Join-Path (Split-Path -Parent $Ctx.exePath) "Tools3000_Worker.exe"
        if (-not (Test-Path -LiteralPath $workerTarget -PathType Leaf)) { $workerTarget = $Ctx.exePath }
        $wPsi = [System.Diagnostics.ProcessStartInfo]::new()
        $wPsi.FileName = $workerTarget
        $wPsi.Arguments = ($argList -join ' ')
        $wPsi.WorkingDirectory = Split-Path -Parent $workerTarget
        $wPsi.UseShellExecute = $false
        $wPsi.CreateNoWindow = $true
        $wPsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
        $wPsi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $Ctx.dataRoot
        $wPsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $Ctx.dataRoot
        $wPsi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
        $wPsi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
        $p = [System.Diagnostics.Process]::Start($wPsi)
        if (-not $p.WaitForExit($timeoutMs)) {
            try { $p.Kill($true) } catch {}
        }
    }
}

function Invoke-StepSequence {
    param($Steps, $Ctx)
    if (-not $Steps) { return }
    foreach ($st in $Steps) {
        $act = [string]$st.action
        if (-not $StepHandlers.ContainsKey($act)) {
            throw "[ERROR] 不支持的动作原语: $act"
        }
        & $StepHandlers[$act] $st $Ctx
    }
}

# ==============================================================================
# 4. 工作负载有效性硬门禁 (Invoke-WorkloadValidityCheck) & 视觉证据索引
# ==============================================================================
function Get-MonitoredOutputDirs {
    param($Ctx)
    $dirs = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $roots = @($Ctx.dataRoot, (Join-Path $env:LOCALAPPDATA "Tools3000"))
    foreach ($r in $roots) {
        if ([string]::IsNullOrWhiteSpace($r)) { continue }
        foreach ($sub in @("Screenshots", "Recordings")) {
            [void]$dirs.Add((Join-Path $r $sub))
        }
        $cfgPath = Join-Path $r "config\config.json"
        if (Test-Path -LiteralPath $cfgPath -PathType Leaf) {
            try {
                $cfgObj = Get-Content -LiteralPath $cfgPath -Raw -Encoding UTF8 | ConvertFrom-Json
                foreach ($pair in @(@("capture", "saveDirectory"), @("capture", "savePath"), @("recording", "saveDirectory"), @("recording", "savePath"))) {
                    if ($cfgObj.PSObject.Properties[$pair[0]] -and $cfgObj.($pair[0])) {
                        $subObj = $cfgObj.($pair[0])
                        if ($subObj.PSObject.Properties[$pair[1]] -and -not [string]::IsNullOrWhiteSpace([string]$subObj.($pair[1]))) {
                            [void]$dirs.Add([string]$subObj.($pair[1]))
                        }
                    }
                }
            } catch {}
        }
    }
    return @($dirs)
}

function New-WorkloadPreSnapshot {
    param($Ctx)
    $dirs = Get-MonitoredOutputDirs -Ctx $Ctx
    $fileMap = @{}
    foreach ($d in $dirs) {
        if (-not (Test-Path -LiteralPath $d -PathType Container)) { continue }
        foreach ($f in @(Get-ChildItem -LiteralPath $d -File -ErrorAction SilentlyContinue)) {
            $fileMap[$f.FullName] = "$($f.LastWriteTimeUtc.Ticks)|$($f.Length)"
        }
    }
    $logOffset = 0L
    if (-not [string]::IsNullOrWhiteSpace($Ctx.logPath) -and (Test-Path -LiteralPath $Ctx.logPath -PathType Leaf)) {
        try { $logOffset = (Get-Item -LiteralPath $Ctx.logPath).Length } catch {}
    }
    # 重置本轮观测槽
    $Ctx.observedPinRect = $null
    $Ctx.observedOcrCount = 0
    $Ctx.observedClipboardOcrChars = 0
    $Ctx.scrollTelemetry = $null

    return [PSCustomObject]@{
        startedUtc = [DateTime]::UtcNow
        dirs       = $dirs
        files      = $fileMap
        logPath    = $Ctx.logPath
        logOffset  = $logOffset
    }
}

function Read-LogDeltaText {
    param([string]$LogPath, [long]$StartOffset)
    if ([string]::IsNullOrWhiteSpace($LogPath) -or -not (Test-Path -LiteralPath $LogPath -PathType Leaf)) { return "" }
    try {
        $fs = [System.IO.FileStream]::new($LogPath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            $len = $fs.Length
            $seekPos = if ($StartOffset -ge 0 -and $StartOffset -le $len) { $StartOffset } else { 0L }
            [void]$fs.Seek($seekPos, [System.IO.SeekOrigin]::Begin)
            $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
            return $sr.ReadToEnd()
        } finally { $fs.Dispose() }
    } catch {
        return ""
    }
}

function Find-NewOutputFiles {
    param($PreSnap, [string[]]$Extensions = @())
    $newFiles = New-Object System.Collections.Generic.List[System.IO.FileInfo]
    foreach ($d in $PreSnap.dirs) {
        if (-not (Test-Path -LiteralPath $d -PathType Container)) { continue }
        foreach ($f in @(Get-ChildItem -LiteralPath $d -File -ErrorAction SilentlyContinue)) {
            if ($Extensions.Count -gt 0 -and ($Extensions -notcontains $f.Extension.ToLowerInvariant())) { continue }
            $sig = "$($f.LastWriteTimeUtc.Ticks)|$($f.Length)"
            if (-not $PreSnap.files.ContainsKey($f.FullName) -or $PreSnap.files[$f.FullName] -ne $sig) {
                $newFiles.Add($f)
            }
        }
    }
    return @($newFiles | Sort-Object LastWriteTimeUtc -Descending)
}

function Invoke-WorkloadValidityCheck {
    param(
        $Scenario,
        $Ctx,
        $PreSnap
    )
    if (-not ($Scenario.PSObject.Properties["validityAssertions"] -and $Scenario.validityAssertions)) {
        return [PSCustomObject]@{
            checked        = $false
            passed         = $true
            status         = "NOT_REQUIRED"
            kind           = ""
            expected       = "-"
            actual         = "-"
            details        = "未配置工作负载断言"
            proofImagePath = $Ctx.proofImagePath
            dragRect       = $Ctx.lastDragRect
        }
    }

    $va = $Scenario.validityAssertions
    $kind = [string]$va.kind
    $logDelta = Read-LogDeltaText -LogPath $PreSnap.logPath -StartOffset $PreSnap.logOffset
    $binDir = Split-Path -Parent $Ctx.exePath

    $passed = $false
    $expectedStr = ""
    $actualStr = ""
    $details = ""

    switch ($kind) {
        "pin_or_clipboard_image" {
            $expW = [int]$va.expectedWidth
            $expH = [int]$va.expectedHeight
            $tol = if ($va.PSObject.Properties["tolerancePx"]) { [int]$va.tolerancePx } else { 16 }
            $expectedStr = "${expW}x${expH} (+/-${tol}px)"

            $measW = 0; $measH = 0; $measSrc = ""
            if ($null -ne $Ctx.observedPinRect -and $Ctx.observedPinRect.Width -gt 0 -and $Ctx.observedPinRect.Height -gt 0) {
                $measW = [int]$Ctx.observedPinRect.Width
                $measH = [int]$Ctx.observedPinRect.Height
                $measSrc = $Ctx.observedPinRect.Source
            }
            if ($measW -eq 0 -and -not [string]::IsNullOrWhiteSpace($logDelta)) {
                $mPin = [regex]::Matches($logDelta, '贴图窗口已创建:\s*(\d+)x(\d+)')
                if ($mPin.Count -gt 0) {
                    $lastM = $mPin[$mPin.Count - 1]
                    $measW = [int]$lastM.Groups[1].Value
                    $measH = [int]$lastM.Groups[2].Value
                    $measSrc = "log:PinWindowCreated"
                }
            }
            if ($measW -eq 0) {
                $cb = Get-ClipboardSnapshotSta
                if ($cb.hasImage -and $cb.imgWidth -gt 0 -and $cb.imgHeight -gt 0) {
                    $measW = $cb.imgWidth; $measH = $cb.imgHeight; $measSrc = "clipboard:image"
                }
            }
            if ($measW -eq 0) {
                $newPngs = Find-NewOutputFiles -PreSnap $PreSnap -Extensions @(".png")
                if ($newPngs.Count -gt 0) {
                    $pngInfo = Read-PngDimensions -Path $newPngs[0].FullName
                    if ($pngInfo.ok) {
                        $measW = $pngInfo.width; $measH = $pngInfo.height; $measSrc = "png:" + $newPngs[0].Name
                    }
                }
            }

            if ($measW -gt 0 -and $measH -gt 0) {
                $dw = [math]::Abs($measW - $expW)
                $dh = [math]::Abs($measH - $expH)
                $passed = ($dw -le $tol -and $dh -le $tol)
                $actualStr = "${measW}x${measH} ($measSrc)"
                $details = if ($passed) { "尺寸精确吻合 (delta=${dw}x${dh}px)" } else { "尺寸偏差超限: expected=$expectedStr, actual=$actualStr" }
            } else {
                $passed = $false
                $actualStr = "未观测到有效贴图/剪贴板图像"
                $details = "未检测到 PinWindow 尺寸、日志记录、剪贴板位图或新 PNG 截图"
            }
        }

        "clipboard_fullscreen" {
            Initialize-GuiAutomationNative
            $scr = [Tools3000AutoInput]::GetPrimaryScreenRect()
            $expW = [int]($scr.Right - $scr.Left)
            $expH = [int]($scr.Bottom - $scr.Top)
            $tol = if ($va.PSObject.Properties["tolerancePx"]) { [int]$va.tolerancePx } else { 16 }
            $expectedStr = "${expW}x${expH} (+/-${tol}px)"

            $measW = 0; $measH = 0; $measSrc = ""
            $cb = Get-ClipboardSnapshotSta
            if ($cb.hasImage -and $cb.imgWidth -gt 0 -and $cb.imgHeight -gt 0) {
                $measW = $cb.imgWidth; $measH = $cb.imgHeight; $measSrc = "clipboard:image"
            } else {
                $newPngs = Find-NewOutputFiles -PreSnap $PreSnap -Extensions @(".png")
                if ($newPngs.Count -gt 0) {
                    $pngInfo = Read-PngDimensions -Path $newPngs[0].FullName
                    if ($pngInfo.ok) {
                        $measW = $pngInfo.width; $measH = $pngInfo.height; $measSrc = "png:" + $newPngs[0].Name
                    }
                }
            }

            if ($measW -gt 0 -and $measH -gt 0) {
                $dw = [math]::Abs($measW - $expW)
                $dh = [math]::Abs($measH - $expH)
                $passed = ($dw -le $tol -and $dh -le $tol)
                $actualStr = "${measW}x${measH} ($measSrc)"
                $details = if ($passed) { "全屏物理分辨率精确吻合 (delta=${dw}x${dh}px)" } else { "全屏截图尺寸偏差超限: expected=$expectedStr, actual=$actualStr" }
            } else {
                $passed = $false
                $actualStr = "未检测到全屏剪贴板图像或截图文件"
                $details = "剪贴板无图像且未生成新 PNG 截图"
            }
        }

        "ocr_window_or_log" {
            $minChars = if ($va.PSObject.Properties["minChars"]) { [int]$va.minChars } else { 20 }
            $expectedStr = "OcrResultWindow>=1 & chars>=$minChars"

            $cbChars = [int]$Ctx.observedClipboardOcrChars
            if ($cbChars -eq 0) {
                $cb = Get-ClipboardSnapshotSta
                if ($cb.hasText) { $cbChars = [int]$cb.textLength }
            }

            $logLines = 0
            if (-not [string]::IsNullOrWhiteSpace($logDelta)) {
                foreach ($pat in @('OCR 完成,\s*识别行数:\s*(\d+)', 'recognized\s+(\d+)\s+lines')) {
                    foreach ($m in [regex]::Matches($logDelta, $pat)) {
                        $n = [int]$m.Groups[1].Value
                        if ($n -gt $logLines) { $logLines = $n }
                    }
                }
            }

            $ocrWins = [int]$Ctx.observedOcrCount
            $actualStr = "ocrWindows=$ocrWins, clipboardChars=$cbChars, maxLogLines=$logLines"
            if ($ocrWins -ge 1 -and ($cbChars -ge $minChars -or ($cbChars -eq 0 -and $logLines -ge 3))) {
                $passed = $true
                $details = "OCR 窗口已呈现且识别出有效文本 ($actualStr)"
            } else {
                $passed = $false
                $details = "OCR 有效工作负载不足: expected=($expectedStr), actual=($actualStr)"
            }
        }

        "scroll_capture_output" {
            $minW = if ($va.PSObject.Properties["minWidth"]) { [int]$va.minWidth } else { 800 }
            $minH = if ($va.PSObject.Properties["minHeight"]) { [int]$va.minHeight } else { 4200 }
            $expectedStr = ">=${minW}x${minH}"

            $measW = 0; $measH = 0; $frames = 0; $measSrc = ""
            if (-not [string]::IsNullOrWhiteSpace($logDelta)) {
                $mSc = [regex]::Matches($logDelta, '长截图拼接完成:\s*(\d+)x(\d+),\s*帧数=(\d+)')
                if ($mSc.Count -gt 0) {
                    $lm = $mSc[$mSc.Count - 1]
                    $measW = [int]$lm.Groups[1].Value
                    $measH = [int]$lm.Groups[2].Value
                    $frames = [int]$lm.Groups[3].Value
                    $measSrc = "log:ScrollStitch(${frames}f)"
                }
            }
            if ($measW -eq 0) {
                $cb = Get-ClipboardSnapshotSta
                if ($cb.hasImage -and $cb.imgWidth -gt 0 -and $cb.imgHeight -gt 0) {
                    $measW = $cb.imgWidth; $measH = $cb.imgHeight; $measSrc = "clipboard:image"
                }
            }
            if ($measW -eq 0) {
                $newPngs = Find-NewOutputFiles -PreSnap $PreSnap -Extensions @(".png")
                if ($newPngs.Count -gt 0) {
                    $pngInfo = Read-PngDimensions -Path $newPngs[0].FullName
                    if ($pngInfo.ok) {
                        $measW = $pngInfo.width; $measH = $pngInfo.height; $measSrc = "png:" + $newPngs[0].Name
                    }
                }
            }

            if ($measW -gt 0 -and $measH -gt 0) {
                $passed = ($measW -ge $minW -and $measH -ge $minH)
                $actualStr = "${measW}x${measH} ($measSrc)"
                $details = if ($passed) { "长截图拼接尺寸达标 ($actualStr)" } else { "长截图拼接高度/宽度不足（疑似未完成 5 屏滚动）: expected=$expectedStr, actual=$actualStr" }
            } else {
                $passed = $false
                $actualStr = "未检测到长截图拼接日志或图像输出"
                $details = "未找到长截图完成日志、剪贴板拼接图或新 PNG 文件"
            }
        }

        "recording_output" {
            $expExt = ([string]$va.expectedExtension).ToLowerInvariant()
            $expW = [int]$va.expectedWidth
            $expH = [int]$va.expectedHeight
            $tol = if ($va.PSObject.Properties["tolerancePx"]) { [int]$va.tolerancePx } else { 16 }
            $minBytes = if ($va.PSObject.Properties["minFileBytes"]) { [int64]$va.minFileBytes } else { 65536 }
            $minDur = if ($va.PSObject.Properties["minDurationSec"]) { [double]$va.minDurationSec } else { 0.0 }
            $expectedStr = "${expExt} ${expW}x${expH}(+/-${tol}px) bytes>=${minBytes}" + $(if ($minDur -gt 0) { " dur>=${minDur}s" } else { "" })

            # 1. 从日志增量提取保存路径 + 扫描 Recordings 目录新增文件
            $candidates = New-Object System.Collections.Generic.List[System.IO.FileInfo]
            if (-not [string]::IsNullOrWhiteSpace($logDelta)) {
                foreach ($mRec in [regex]::Matches($logDelta, '录屏已保存:\s*(.+)$', [System.Text.RegularExpressions.RegexOptions]::Multiline)) {
                    $p = $mRec.Groups[1].Value.Trim()
                    if (-not [string]::IsNullOrWhiteSpace($p) -and (Test-Path -LiteralPath $p -PathType Leaf)) {
                        $candidates.Add((Get-Item -LiteralPath $p))
                    }
                }
            }
            foreach ($nf in (Find-NewOutputFiles -PreSnap $PreSnap -Extensions @(".mp4", ".gif", ".webm", ".mkv"))) {
                if (-not ($candidates | Where-Object { $_.FullName -ieq $nf.FullName })) {
                    $candidates.Add($nf)
                }
            }

            $matchedFiles = @($candidates | Where-Object { $_.Extension.ToLowerInvariant() -eq $expExt } | Sort-Object LastWriteTimeUtc -Descending)
            if ($matchedFiles.Count -eq 0) {
                $otherExts = (@($candidates | ForEach-Object { $_.Extension } | Select-Object -Unique)) -join ","
                $passed = $false
                $actualStr = if ($otherExts) { "未找到 ${expExt}（仅发现 ${otherExts}）" } else { "未发现任何新录屏产物" }
                $details = "录屏产物格式不匹配或缺失: expected=$expectedStr, actual=$actualStr"
            } else {
                $art = $matchedFiles[0]
                $bytes = [int64]$art.Length
                $errList = New-Object System.Collections.Generic.List[string]
                if ($bytes -lt $minBytes) {
                    $errList.Add("文件体积过小(${bytes}B < ${minBytes}B)")
                }

                $measW = 0; $measH = 0; $measDur = 0.0; $metaSrc = ""
                if ($expExt -eq ".gif") {
                    $gm = Read-GifDimensions -Path $art.FullName
                    if (-not $gm.ok) {
                        $errList.Add("GIF 解析失败: $($gm.error)")
                    } else {
                        $measW = $gm.width; $measH = $gm.height; $metaSrc = $gm.version
                    }
                } elseif ($expExt -eq ".mp4") {
                    $mm = Read-Mp4Metadata -Path $art.FullName -BinDir $binDir
                    if (-not $mm.ok) {
                        $errList.Add("MP4 元数据解析失败: $($mm.error)")
                    } else {
                        $measW = $mm.width; $measH = $mm.height; $measDur = $mm.durationSec; $metaSrc = $mm.source
                        if ($minDur -gt 0 -and $measDur -lt $minDur) {
                            $errList.Add("MP4 时长不足(${measDur}s < ${minDur}s)")
                        }
                    }
                }

                if ($measW -gt 0 -and $measH -gt 0) {
                    if ([math]::Abs($measW - $expW) -gt $tol -or [math]::Abs($measH - $expH) -gt $tol) {
                        $errList.Add("分辨率不符(${measW}x${measH} vs ${expW}x${expH}+/-${tol}px)")
                    }
                }

                $passed = ($errList.Count -eq 0)
                $durPart = if ($expExt -eq ".mp4") { ", dur=${measDur}s" } else { "" }
                $actualStr = "$($art.Name) (${measW}x${measH}, ${bytes}B${durPart}, via=$metaSrc)"
                $details = if ($passed) { "录屏产物格式/尺寸/时长全项通过" } else { ($errList.ToArray() -join "; ") }
            }
        }

        default {
            $passed = $false
            $expectedStr = $kind
            $actualStr = "UNKNOWN_ASSERTION_KIND"
            $details = "不支持的 validityAssertions.kind: $kind"
        }
    }

    $statusStr = if ($passed) { "PASS" } else { "INVALID_WORKLOAD" }
    if ($passed) {
        Write-Host ("[OK] [VALIDITY/{0}] PASS ({1}): actual={2} | {3}" -f $Scenario.id, $kind, $actualStr, $details) -ForegroundColor Green
    } else {
        Write-Host ("[ERROR] [VALIDITY/{0}] INVALID_WORKLOAD ({1}): expected={2} | actual={3} | {4}" -f $Scenario.id, $kind, $expectedStr, $actualStr, $details) -ForegroundColor Red
    }

    return [PSCustomObject]@{
        checked        = $true
        passed         = $passed
        status         = $statusStr
        kind           = $kind
        expected       = $expectedStr
        actual         = $actualStr
        details        = $details
        proofImagePath = $Ctx.proofImagePath
        dragRect       = $Ctx.lastDragRect
    }
}

function Write-ProofsIndexMarkdown {
    param(
        [string]$ProofsDir,
        [string]$VersionLabel,
        [string]$RunMode,
        [object[]]$Records
    )
    New-Item -ItemType Directory -Path $ProofsDir -Force | Out-Null
    $indexPath = Join-Path $ProofsDir "proofs_index.md"
    $scrDesc = "unknown"
    try {
        Initialize-GuiAutomationNative
        $scr = [Tools3000AutoInput]::GetPrimaryScreenRect()
        $wa = [Tools3000AutoInput]::GetPrimaryWorkArea()
        $scrDesc = "Physical=$($scr.Right - $scr.Left)x$($scr.Bottom - $scr.Top), WorkArea=$($wa.Right - $wa.Left)x$($wa.Bottom - $wa.Top)"
    } catch {}

    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add("# Tools3000 Benchmark v2 视觉校准与工作负载审计索引 ($VersionLabel)")
    $lines.Add("")
    $lines.Add("- 生成时间 (UTC): $([DateTime]::UtcNow.ToString('o'))")
    $lines.Add("- 运行模式: ``$RunMode`` | 显示器物理参数: ``$scrDesc``")
    $lines.Add("")
    $lines.Add("| 场景 | 阶段 | 有效性结论 | 目标校准框 (物理像素) | 期望契约 | 实测产物规格 | 视觉审计快照 |")
    $lines.Add("| :--- | :---: | :---: | :--- | :--- | :--- | :--- |")

    foreach ($rec in $Records) {
        $v = $rec.validity
        $statusTag = if (-not $v -or -not $v.checked) {
            "[INFO] NOT_REQUIRED"
        } elseif ($v.passed) {
            "[OK] PASS"
        } else {
            "[ERROR] INVALID_WORKLOAD"
        }
        $dragText = if ($v -and $v.dragRect) {
            "$($v.dragRect.Width)x$($v.dragRect.Height) @ ($($v.dragRect.Left),$($v.dragRect.Top))-($($v.dragRect.Right),$($v.dragRect.Bottom))"
        } else { "-" }
        $expText = if ($v) { $v.expected } else { "-" }
        $actText = if ($v) { $v.actual } else { "-" }
        $proofLink = if ($v -and -not [string]::IsNullOrWhiteSpace($v.proofImagePath) -and (Test-Path -LiteralPath $v.proofImagePath)) {
            $leaf = Split-Path -Leaf $v.proofImagePath
            "[$leaf]($leaf)"
        } else { "-" }
        $lines.Add("| $($rec.id) | $($rec.phase) | $statusTag | $dragText | $expText | $actText | $proofLink |")
    }

    $lines | Set-Content -LiteralPath $indexPath -Encoding UTF8
    return $indexPath
}

# ==============================================================================
# 5. 读取注册表与筛选待执行场景
# ==============================================================================
$registry = Get-Content -LiteralPath $RegistryPath -Raw -Encoding UTF8 | ConvertFrom-Json
if ($registry.'$schemaVersion' -ne 1) {
    throw "[ERROR] 不支持的注册表 schemaVersion: $($registry.'$schemaVersion')"
}

$selected = @($registry.scenarios)
if ($Scenarios -and $Scenarios.Count -gt 0) {
    $wantSet = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($s in $Scenarios) {
        foreach ($tok in ([string]$s -split '[,;\s]+')) {
            if (-not [string]::IsNullOrWhiteSpace($tok)) { [void]$wantSet.Add($tok.Trim()) }
        }
    }
    $selected = @($selected | Where-Object { $wantSet.Contains([string]$_.id) })
    if ($selected.Count -eq 0) {
        throw "[ERROR] -Scenarios 未匹配任何场景: $($Scenarios -join ',')"
    }
}
if ($Tags -and $Tags.Count -gt 0) {
    $tagSet = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($t in $Tags) {
        foreach ($tok in ([string]$t -split '[,;\s]+')) {
            if (-not [string]::IsNullOrWhiteSpace($tok)) { [void]$tagSet.Add($tok.Trim()) }
        }
    }
    $selected = @($selected | Where-Object {
        $scTags = @($_.tags)
        $matched = $false
        foreach ($st in $scTags) { if ($tagSet.Contains([string]$st)) { $matched = $true; break } }
        $matched
    })
    if ($selected.Count -eq 0) {
        throw "[ERROR] -Tags 未匹配任何场景: $($Tags -join ',')"
    }
}

# ==============================================================================
# 6. -DryRun 纯离线无头校验模式（绝不启动任何 GUI / Tools3000 进程）
# ==============================================================================
if ($DryRun) {
    Write-Host "[INFO] [DRY-RUN] 开始离线校验声明式基准注册表与 Benchmark v2 契约 (RunMode=$RunMode, Version=$VersionLabel)..." -ForegroundColor Cyan

    # 6.1 校验所有 Profile 继承链
    $profileCount = 0
    foreach ($pProp in $registry.profiles.PSObject.Properties) {
        $null = Resolve-MergedProfile -ProfilesObj $registry.profiles -ProfileKey $pProp.Name
        $profileCount++
    }

    # 6.2 校验所有场景动作原语与字段
    $seenIds = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $totalSteps = 0
    $leakEnabledCount = 0
    $validityCount = 0
    foreach ($sc in $selected) {
        $id = [string]$sc.id
        if (-not $seenIds.Add($id)) { throw "[ERROR] 重复场景 ID: $id" }
        $null = Resolve-MergedProfile -ProfilesObj $registry.profiles -ProfileKey ([string]$sc.profile)
        foreach ($listName in @("setupSteps", "steps", "teardownSteps")) {
            if ($sc.PSObject.Properties[$listName] -and $sc.$listName) {
                foreach ($st in $sc.$listName) {
                    $act = [string]$st.action
                    if (-not $StepHandlers.ContainsKey($act)) {
                        throw "[ERROR] 场景 $id.$listName 包含未注册动作原语: $act"
                    }
                    $totalSteps++
                }
            }
        }
        if ($sc.PSObject.Properties["leakCheck"] -and $sc.leakCheck -and $sc.leakCheck.enabled) {
            $leakEnabledCount++
        }
        if ($sc.PSObject.Properties["validityAssertions"] -and $sc.validityAssertions) {
            $validityCount++
        }
    }

    # 6.3 校验 assets_kit 磁盘存在性、v2 舞台标记与二进制 SHA-256 哈希一致
    $verifiedAssets = Verify-AssetsKitIntegrity -Registry $registry

    # 6.4 校验竞品基线 CSV 引用完整性
    $baselineCsvPath = Join-Path $ProjectRoot $registry.competitorBaselineCsv
    if (-not (Test-Path -LiteralPath $baselineCsvPath -PathType Leaf)) {
        throw "[ERROR] 找不到竞品基线 CSV: $baselineCsvPath"
    }
    $baselineRows = @(Import-Csv -LiteralPath $baselineCsvPath -Encoding UTF8)
    $baselineSet = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($r in $baselineRows) { [void]$baselineSet.Add("$($r.App)::$($r.Scenario)") }
    $competitorLinkCount = 0
    foreach ($sc in $selected) {
        if ($sc.PSObject.Properties["competitorMatches"] -and $sc.competitorMatches) {
            foreach ($cm in $sc.competitorMatches) {
                $k = "$($cm.app)::$($cm.scenario)"
                if (-not $baselineSet.Contains($k)) {
                    throw "[ERROR] 场景 $($sc.id) 引用的竞品基线不存在: $k"
                }
                $competitorLinkCount++
            }
        }
    }

    # 6.5 校验依赖脚本存在性与原生自动化 P/Invoke 编译
    if (-not (Test-Path -LiteralPath $MeasureScript -PathType Leaf)) { throw "[ERROR] 缺失采样器脚本: $MeasureScript" }
    if (-not (Test-Path -LiteralPath $HygieneScript -PathType Leaf)) { throw "[ERROR] 缺失内核卫生审计脚本: $HygieneScript" }
    Initialize-GuiAutomationNative

    # 6.6 内置 OLS 斜率与 Benchmark v2 解析器纯函数自检（纯内存零 GUI 副作用）
    $flatOls = Compute-OlsSlope -Series @(100, 100, 101, 100, 101, 100)
    if ([math]::Abs($flatOls.slope) -gt 0.5) { throw "[ERROR] OLS 平稳序列斜率异常: $($flatOls.slope)" }
    $leakOls = Compute-OlsSlope -Series @(100, 110, 120, 130, 140, 150)
    if ([math]::Abs($leakOls.slope - 10.0) -gt 0.01 -or $leakOls.r2 -lt 0.99) {
        throw "[ERROR] OLS 线性泄漏斜率异常: slope=$($leakOls.slope), r2=$($leakOls.r2)"
    }

    $parsedTitle = Parse-BenchStageTitle -Title "T3K_BENCH_STAGE|mode=video|dpr=1.500|rect=0,0,1920,1080|scrollY=0|maxScrollY=0|atBottom=1|frame=42|token=abc123 - Microsoft Edge"
    if (-not $parsedTitle -or $parsedTitle.mode -ne "video" -or $parsedTitle.rect.Width -ne 1920 -or $parsedTitle.rect.Height -ne 1080 -or -not $parsedTitle.atBottom) {
        throw "[ERROR] Parse-BenchStageTitle 自检失败"
    }

    # 验证真实 PNG 素材 IHDR 二进制解析 (01_clean_ui_1920x1080.png)
    $samplePng = Join-Path (Join-Path $ProjectRoot $registry.assetsKitRoot) "01_ocr_standard\01_clean_ui_1920x1080.png"
    $pngMeta = Read-PngDimensions -Path $samplePng
    if (-not $pngMeta.ok -or $pngMeta.width -ne 1920 -or $pngMeta.height -ne 1080) {
        throw "[ERROR] Read-PngDimensions 自检失败: actual=$($pngMeta.width)x$($pngMeta.height)"
    }

    Write-Host ("[OK] [DRY-RUN] 声明式自动压测 v2 离线校验 100% 通过: scenarios={0} (leakEnabled={1}, validityGated={2}), profiles={3}, steps={4}, actions={5}, assetsVerified={6}, competitorLinks={7}, selfTest=OK" -f `
        $selected.Count, $leakEnabledCount, $validityCount, $profileCount, $totalSteps, $StepHandlers.Count, $verifiedAssets, $competitorLinkCount) -ForegroundColor Green
    exit 0
}

# ==============================================================================
# 7. 实机执行路径 (Bench / LeakSlope / Both)
# ==============================================================================
if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    throw "[ERROR] 找不到待测主程序二进制: $ExePath"
}
New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
$proofsDir = Join-Path $OutputDir "proofs"
New-Item -ItemType Directory -Path $proofsDir -Force | Out-Null

$verifiedAssets = Verify-AssetsKitIntegrity -Registry $registry
Write-Host "[INFO] 基准素材与 v2 舞台契约校验通过 ($verifiedAssets 个素材) | Version=$VersionLabel | RunMode=$RunMode" -ForegroundColor Cyan

$assetsRootAbs = Join-Path $ProjectRoot $registry.assetsKitRoot
$benchResults = New-Object System.Collections.Generic.List[object]
$leakResults = New-Object System.Collections.Generic.List[object]
$proofAuditRecords = New-Object System.Collections.Generic.List[object]

function Get-EffectiveExcludePids {
    param([object]$PrePids, [object]$Helpers)
    $set = [System.Collections.Generic.HashSet[int]]::new()
    if ($null -ne $PrePids) {
        foreach ($ep in $PrePids) {
            if ($null -ne $ep -and [int]$ep -gt 0) { [void]$set.Add([int]$ep) }
        }
    }
    if ($null -ne $Helpers) {
        foreach ($hp in $Helpers) {
            if ($null -ne $hp) {
                try {
                    if (-not $hp.HasExited -and $hp.Id -gt 0) { [void]$set.Add([int]$hp.Id) }
                } catch {}
            }
        }
    }
    [int[]]$outArr = New-Object int[] $set.Count
    $set.CopyTo($outArr)
    [Array]::Sort($outArr)
    return ,$outArr
}

function Invoke-HygieneJsonSnapshot {
    param([int]$TargetPid, [int[]]$ExcludeList, [string]$AuditProfile, [string]$BinDir)
    $args = @(
        "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $HygieneScript,
        "-Mode", "LiveTree", "-Profile", $AuditProfile, "-BinDirectory", $BinDir, "-EmitJson"
    )
    if ($TargetPid -gt 0) { $args += @("-RootPid", $TargetPid) }
    if ($ExcludeList -and $ExcludeList.Count -gt 0) { $args += @("-ExcludePids", ($ExcludeList -join ",")) }
    $raw = & pwsh.exe @args 2>$null
    $text = ($raw -join "`n").Trim()
    if ([string]::IsNullOrWhiteSpace($text)) {
        throw "[ERROR] Invoke-KernelResourceHygieneAudit.ps1 未返回 JSON"
    }
    return ($text | ConvertFrom-Json)
}

function Sample-TreePrivWsAndVram {
    param([int]$RootPid)
    $all = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'Tools3000%'" -ErrorAction SilentlyContinue)
    $treeIds = [System.Collections.Generic.HashSet[int]]::new()
    if ($RootPid -gt 0) { [void]$treeIds.Add($RootPid) }
    $changed = $true
    while ($changed) {
        $changed = $false
        foreach ($p in $all) {
            if (-not $treeIds.Contains([int]$p.ProcessId) -and $treeIds.Contains([int]$p.ParentProcessId)) {
                [void]$treeIds.Add([int]$p.ProcessId)
                $changed = $true
            }
        }
    }
    $wsTotal = 0.0
    foreach ($perf in @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "Name LIKE 'Tools3000%'" -ErrorAction SilentlyContinue)) {
        if ($treeIds.Count -eq 0 -or $treeIds.Contains([int]$perf.IDProcess)) {
            $wsTotal += ([double]$perf.WorkingSetPrivate / 1MB)
        }
    }
    $vramTotal = 0.0
    try {
        foreach ($row in @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue)) {
            if ($row.Name -match '^pid_(\d+)_' -and ($treeIds.Count -eq 0 -or $treeIds.Contains([int]$Matches[1]))) {
                $vramTotal += ([double]$row.DedicatedUsage / 1MB)
            }
        }
    } catch {}
    return [PSCustomObject]@{
        privWsMB = [math]::Round($wsTotal, 2)
        vramMB   = [math]::Round($vramTotal, 2)
    }
}

# 7.1 Bench 模式：100% 复用原版 measure_memory.ps1 + Ready/Stop 零竞态握手 + Workload Validity Gate
if ($RunMode -eq "Bench" -or $RunMode -eq "Both") {
    $benchOutDir = if ($CommitToBaseline) { Join-Path $ProjectRoot "tests\benchmark\memory_bench\results" } else { Join-Path $OutputDir "bench_results" }
    New-Item -ItemType Directory -Path $benchOutDir -Force | Out-Null

    foreach ($sc in $selected) {
        if ($sc.measureMode -eq "LeakOnly") { continue }
        $prof = Resolve-MergedProfile -ProfilesObj $registry.profiles -ProfileKey ([string]$sc.profile)
        $sigDir = Join-Path $OutputDir ("sig_" + $sc.id)
        New-Item -ItemType Directory -Path $sigDir -Force | Out-Null
        $readySig = Join-Path $sigDir "ready.json"
        $stopSig = Join-Path $sigDir "stop.flag"
        Remove-Item -LiteralPath $readySig, $stopSig -Force -ErrorAction SilentlyContinue

        $mArgs = @(
            "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $MeasureScript,
            "-Mode", ([string]$sc.measureMode),
            "-App", "Tools3000",
            "-Profile", "$VersionLabel-$($prof.label)",
            "-Scenario", ([string]$sc.scenarioName),
            "-OutputDir", $benchOutDir,
            "-ReadySignalFile", $readySig,
            "-StopSignalFile", $stopSig
        )
        if ($sc.measureMode -eq "Idle" -and $sc.PSObject.Properties["idleSeconds"]) {
            $mArgs += @("-IdleSeconds", [int]$sc.idleSeconds)
        }
        if ($sc.PSObject.Properties["skipLongIdle"] -and $sc.skipLongIdle) {
            $mArgs += "-SkipLongIdle"
        }
        if ($sc.PSObject.Properties["longIdleSeconds"] -and $sc.longIdleSeconds) {
            $mArgs += @("-LongIdleSeconds", [int]$sc.longIdleSeconds)
        }

        $liveProc = Get-Process -Name "Tools3000" -ErrorAction SilentlyContinue | Select-Object -First 1
        $livePid = if ($liveProc) { [uint32]$liveProc.Id } else { [uint32]0 }
        $liveDataRoot = Join-Path $env:LOCALAPPDATA "Tools3000"
        $liveLogPath = Join-Path $liveDataRoot "logs\tools3000.log"

        $ctx = New-ScenarioContext -ScenarioId ([string]$sc.id) -AssetsRoot $assetsRootAbs -ExePath $ExePath `
            -RootPid $livePid -LogPath $liveLogPath -DataRoot $liveDataRoot -ProofsDir $proofsDir
        $ctx | Add-Member -NotePropertyName "isLiveBench" -NotePropertyValue $true -Force

        Write-Host "[INFO] [BENCH] 启动场景 $($sc.id): $($sc.scenarioName)" -ForegroundColor Cyan
        $validityRes = $null
        $samplerProc = $null
        try {
            if ($sc.PSObject.Properties["setupSteps"] -and $sc.setupSteps) {
                Invoke-StepSequence -Steps $sc.setupSteps -Ctx $ctx
            }

            $preSnap = New-WorkloadPreSnapshot -Ctx $ctx
            $samplerProc = Start-Process -FilePath "pwsh.exe" -ArgumentList $mArgs -PassThru -WindowStyle Hidden
            $readyDeadline = [DateTime]::UtcNow.AddSeconds(25)
            while (-not (Test-Path -LiteralPath $readySig) -and -not $samplerProc.HasExited -and [DateTime]::UtcNow -lt $readyDeadline) {
                Start-Sleep -Milliseconds 100
            }
            if (-not (Test-Path -LiteralPath $readySig)) {
                throw "[ERROR] 场景 $($sc.id) 等待 measure_memory.ps1 T0 ReadySignalFile 超时"
            }

            if ($sc.measureMode -eq "Phase" -and $sc.steps) {
                Invoke-StepSequence -Steps $sc.steps -Ctx $ctx
                [System.IO.File]::WriteAllText($stopSig, "stop", [System.Text.UTF8Encoding]::new($false))
            }

            # 尽早评估工作负载有效性（在等待 T2/T3 冷却前即捕获剪贴板/落盘产物）
            $validityRes = Invoke-WorkloadValidityCheck -Scenario $sc -Ctx $ctx -PreSnap $preSnap

            $samplerProc.WaitForExit()
            if ($samplerProc.ExitCode -ne 0) {
                throw "[ERROR] measure_memory.ps1 退出码异常 ($($samplerProc.ExitCode)): $($sc.id)"
            }
        } finally {
            if ($samplerProc -and -not $samplerProc.HasExited) {
                try { $samplerProc.Kill($true) } catch {}
            }
            Stop-BenchmarkHelpers -Ctx $ctx
        }

        if ($null -eq $validityRes) {
            $validityRes = [PSCustomObject]@{ checked = $false; passed = $true; status = "NOT_REQUIRED"; kind = ""; expected = "-"; actual = "-"; details = "-"; proofImagePath = $ctx.proofImagePath; dragRect = $ctx.lastDragRect }
        }
        $hygieneSnap = Invoke-HygieneJsonSnapshot -TargetPid 0 -ExcludeList @() -AuditProfile "E2eActive" -BinDir (Split-Path -Parent $ExePath)
        $benchStatus = if (-not $validityRes.passed) { "INVALID_WORKLOAD" } elseif (-not $hygieneSnap.passed) { "HYGIENE_FAIL" } else { "PASS" }
        $benchResults.Add([PSCustomObject]@{
            id             = $sc.id
            scenarioName   = $sc.scenarioName
            profile        = $prof.label
            status         = $benchStatus
            validityPassed = [bool]$validityRes.passed
            validity       = $validityRes
            hygienePassed  = [bool]$hygieneSnap.passed
            hygieneTotals  = $hygieneSnap.totals
        })
        $proofAuditRecords.Add([PSCustomObject]@{
            id       = $sc.id
            phase    = "Bench"
            validity = $validityRes
        })
    }
}

# 7.2 LeakSlope 模式：独立隔离沙箱 + 预热后 N 轮 OLS 斜率泄漏判定 + Workload Validity Gate
if ($RunMode -eq "LeakSlope" -or $RunMode -eq "Both") {
    $leakDef = $registry.defaults.leakSlope
    $binDir = Split-Path -Parent $ExePath
    $prePids = @(Get-Process -Name "Tools3000*" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)

    foreach ($sc in $selected) {
        if (-not ($sc.PSObject.Properties["leakCheck"] -and $sc.leakCheck -and $sc.leakCheck.enabled)) {
            continue
        }
        $lc = $sc.leakCheck
        $warmupN = if ($lc.PSObject.Properties["warmupIterations"]) { [int]$lc.warmupIterations } else { [int]$leakDef.warmupIterations }
        $measureN = if ($LeakIterations -gt 0) { $LeakIterations } elseif ($lc.PSObject.Properties["measuredIterations"]) { [int]$lc.measuredIterations } else { [int]$leakDef.measuredIterations }
        $settleSec = if ($lc.PSObject.Properties["interIterSettleSec"]) { [int]$lc.interIterSettleSec } else { [int]$leakDef.interIterSettleSec }
        $postCoolSec = if ($lc.PSObject.Properties["postCooldownSec"]) { [int]$lc.postCooldownSec } else { [int]$leakDef.postCooldownSec }

        $budget = @{
            maxHandlesPerIter           = if ($lc.PSObject.Properties["maxHandlesPerIter"]) { [double]$lc.maxHandlesPerIter } else { [double]$leakDef.maxHandlesPerIter }
            maxEventHandlesPerIter      = if ($lc.PSObject.Properties["maxEventHandlesPerIter"]) { [double]$lc.maxEventHandlesPerIter } else { [double]$leakDef.maxEventHandlesPerIter }
            maxGdiPerIter               = if ($lc.PSObject.Properties["maxGdiPerIter"]) { [double]$lc.maxGdiPerIter } else { [double]$leakDef.maxGdiPerIter }
            maxUserPerIter              = if ($lc.PSObject.Properties["maxUserPerIter"]) { [double]$lc.maxUserPerIter } else { [double]$leakDef.maxUserPerIter }
            requireZeroSelfZombies      = [bool]$leakDef.requireZeroSelfZombies
            requireZeroForbiddenDlls    = [bool]$leakDef.requireZeroForbiddenDlls
            privWsRecoveryMinPct        = [double]$leakDef.privWsRecoveryMinPct
            privWsMaxDriftOverWarmupMB  = [double]$leakDef.privWsMaxDriftOverWarmupMB
            expectVramZeroMaxMB         = if ($lc.PSObject.Properties["expectVramZeroMaxMB"]) { [double]$lc.expectVramZeroMaxMB } else { $null }
        }

        $sandboxRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("tools3000_leak_" + $sc.id + "_" + $PID)
        $sandboxLocal = Join-Path $sandboxRoot "LocalAppData"
        $sandboxRoaming = Join-Path $sandboxRoot "RoamingAppData"
        $sandboxData = Join-Path $sandboxRoot "Tools3000Data"
        New-Item -ItemType Directory -Path $sandboxLocal, $sandboxRoaming, (Join-Path $sandboxData "config"), (Join-Path $sandboxData "logs") -Force | Out-Null

        # 写入隔离沙箱安全基线配置，并深度合入 Profile configPatch（含 recording.format、ocr.engine 等）
        $sandboxCfg = [ordered]@{
            general = [ordered]@{ runAsAdmin = $false; autoStart = $false }
            updates = [ordered]@{ autoCheck = $false }
            capture = [ordered]@{ firstRunGuideDismissed = $true; showShortcutHints = $false }
            plugins = [ordered]@{
                capture   = [ordered]@{ enabled = $true }
                clipboard = [ordered]@{ enabled = $true }
                gesture   = [ordered]@{ enabled = $true }
                search    = [ordered]@{ enabled = $true }
                spotlight = [ordered]@{ enabled = $true }
            }
        }
        $profInfo = Resolve-MergedProfile -ProfilesObj $registry.profiles -ProfileKey ([string]$sc.profile)
        Merge-ConfigDictDeep -Target $sandboxCfg -Patch $profInfo.configPatch
        [System.IO.File]::WriteAllText(
            (Join-Path $sandboxData "config\config.json"),
            ($sandboxCfg | ConvertTo-Json -Depth 10),
            [System.Text.UTF8Encoding]::new($false)
        )

        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $ExePath
        $psi.Arguments = "--lifecycle-test-instance --no-elevate --namespace $Namespace"
        $psi.WorkingDirectory = $binDir
        $psi.UseShellExecute = $false
        $psi.EnvironmentVariables["LOCALAPPDATA"] = $sandboxLocal
        $psi.EnvironmentVariables["APPDATA"] = $sandboxRoaming
        $psi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
        $psi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $sandboxData
        $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $sandboxData
        $psi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
        $psi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
        $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_ALLOW_INJECTED_MOUSE"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"

        Write-Host "[INFO] [LEAK] 场景 $($sc.id) (profile=$($profInfo.key)): 预热 $warmupN 轮 -> 测量 $measureN 轮斜率 (settle=${settleSec}s, cooldown=${postCoolSec}s)" -ForegroundColor Cyan
        $proc = [System.Diagnostics.Process]::Start($psi)
        $ctx = New-ScenarioContext -ScenarioId ([string]$sc.id) -AssetsRoot $assetsRootAbs -ExePath $ExePath `
            -RootPid ([uint32]$proc.Id) -LogPath (Join-Path $sandboxData "logs\tools3000.log") `
            -DataRoot $sandboxData -ProofsDir $proofsDir

        $validityRes = $null
        try {
            Initialize-GuiAutomationNative
            $bootDeadline = [DateTime]::UtcNow.AddSeconds(10)
            while ([DateTime]::UtcNow -lt $bootDeadline) {
                if ([Tools3000AutoInput]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$proc.Id, $false) -ne [IntPtr]::Zero) { break }
                Start-Sleep -Milliseconds 120
            }
            Start-Sleep -Milliseconds 1500
            if ($sc.PSObject.Properties["setupSteps"] -and $sc.setupSteps) {
                Invoke-StepSequence -Steps $sc.setupSteps -Ctx $ctx
            }

            # 预热轮次（消除首次加载温热缓存台阶，保护手势/DComp 响应速度）
            for ($w = 1; $w -le $warmupN; $w++) {
                $wPreSnap = if ($w -eq 1) { New-WorkloadPreSnapshot -Ctx $ctx } else { $null }
                Invoke-StepSequence -Steps $sc.steps -Ctx $ctx
                if ($w -eq 1 -and $null -ne $wPreSnap) {
                    $validityRes = Invoke-WorkloadValidityCheck -Scenario $sc -Ctx $ctx -PreSnap $wPreSnap
                }
                Start-Sleep -Seconds $settleSec
            }

            $samples = New-Object System.Collections.Generic.List[object]
            $s0Audit = Invoke-HygieneJsonSnapshot -TargetPid $proc.Id -ExcludeList (Get-EffectiveExcludePids -PrePids $prePids -Helpers $ctx.spawnedHelpers) -AuditProfile "LeakSlope" -BinDir $binDir
            $s0Mem = Sample-TreePrivWsAndVram -RootPid $proc.Id
            $samples.Add([PSCustomObject]@{
                iter         = 0
                handles      = [int]$s0Audit.totals.handles
                eventHandles = [int]$s0Audit.totals.eventHandles
                gdi          = [int]$s0Audit.totals.gdi
                user         = [int]$s0Audit.totals.user
                privWsMB     = $s0Mem.privWsMB
                vramMB       = $s0Mem.vramMB
            })
            $peakPrivWs = [double]$s0Mem.privWsMB

            for ($k = 1; $k -le $measureN; $k++) {
                $mPreSnap = if ($k -eq 1 -and ($null -eq $validityRes -or -not $validityRes.passed)) { New-WorkloadPreSnapshot -Ctx $ctx } else { $null }
                Invoke-StepSequence -Steps $sc.steps -Ctx $ctx
                if ($null -ne $mPreSnap) {
                    $validityRes = Invoke-WorkloadValidityCheck -Scenario $sc -Ctx $ctx -PreSnap $mPreSnap
                }
                $midMem = Sample-TreePrivWsAndVram -RootPid $proc.Id
                if ($midMem.privWsMB -gt $peakPrivWs) { $peakPrivWs = $midMem.privWsMB }
                Start-Sleep -Seconds $settleSec
                $skAudit = Invoke-HygieneJsonSnapshot -TargetPid $proc.Id -ExcludeList (Get-EffectiveExcludePids -PrePids $prePids -Helpers $ctx.spawnedHelpers) -AuditProfile "LeakSlope" -BinDir $binDir
                $skMem = Sample-TreePrivWsAndVram -RootPid $proc.Id
                $samples.Add([PSCustomObject]@{
                    iter         = $k
                    handles      = [int]$skAudit.totals.handles
                    eventHandles = [int]$skAudit.totals.eventHandles
                    gdi          = [int]$skAudit.totals.gdi
                    user         = [int]$skAudit.totals.user
                    privWsMB     = $skMem.privWsMB
                    vramMB       = $skMem.vramMB
                })
            }

            Start-Sleep -Seconds $postCoolSec
            $finalAudit = Invoke-HygieneJsonSnapshot -TargetPid $proc.Id -ExcludeList (Get-EffectiveExcludePids -PrePids $prePids -Helpers $ctx.spawnedHelpers) -AuditProfile "LeakSlope" -BinDir $binDir
            $finalMem = Sample-TreePrivWsAndVram -RootPid $proc.Id
            $eval = Evaluate-LeakSlopeBudget -Samples $samples.ToArray() -PeakPrivWsMB $peakPrivWs -FinalAudit $finalAudit -FinalMemory $finalMem -Budget $budget

            if ($null -eq $validityRes) {
                $validityRes = [PSCustomObject]@{ checked = $false; passed = $true; status = "NOT_REQUIRED"; kind = ""; expected = "-"; actual = "-"; details = "-"; proofImagePath = $ctx.proofImagePath; dragRect = $ctx.lastDragRect }
            }
            $combinedPassed = [bool]$eval.passed -and [bool]$validityRes.passed
            $scenarioStatus = if (-not $validityRes.passed) { "INVALID_WORKLOAD" } elseif (-not $eval.passed) { "LEAK_FAIL" } else { "PASS" }
            if (-not $validityRes.passed) {
                $eval.failures = @($eval.failures) + @("INVALID_WORKLOAD: $($validityRes.details)")
                $eval.passed = $false
            }

            $leakResults.Add([PSCustomObject]@{
                id                 = $sc.id
                scenarioName       = $sc.scenarioName
                status             = $scenarioStatus
                passed             = $combinedPassed
                validityPassed     = [bool]$validityRes.passed
                validity           = $validityRes
                evaluation         = $eval
                samples            = $samples.ToArray()
                handleHistogramEnd = $finalAudit.handleTypeHistogram
            })
            $proofAuditRecords.Add([PSCustomObject]@{
                id       = $sc.id
                phase    = "LeakSlope"
                validity = $validityRes
            })

            if ($combinedPassed) {
                Write-Host ("[OK] [LEAK/{0}] 通过: Handles斜率={1}/iter, ΔEvent/N={2}, ΔGDI/N={3}, ΔUSER/N={4}, PrivWS={5}->{6}MB, Validity={7}" -f `
                    $sc.id, $eval.olsHandles.slope, $eval.olsEvents.meanDelta, $eval.olsGdi.meanDelta, $eval.olsUser.meanDelta, $eval.s0PrivWsMB, $eval.finalPrivWsMB, $validityRes.status) -ForegroundColor Green
            } else {
                Write-Host ("[ERROR] [LEAK/{0}] 失败 ({1}): {2}" -f $sc.id, $scenarioStatus, ($eval.failures -join "; ")) -ForegroundColor Red
            }
        } catch {
            $errMsg = $_.Exception.Message
            $posLine = if ($_.InvocationInfo) { $_.InvocationInfo.ScriptLineNumber } else { 0 }
            $posText = if ($_.InvocationInfo) { ($_.InvocationInfo.Line).Trim() } else { "" }
            Write-Host ("[ERROR] [LEAK/{0}] 场景执行异常（已记录并继续后续场景）: {1} (line={2}: {3})" -f $sc.id, $errMsg, $posLine, $posText) -ForegroundColor Red
            $logTail = ""
            if (Test-Path -LiteralPath $ctx.logPath -PathType Leaf) {
                try {
                    $logTail = (Get-Content -LiteralPath $ctx.logPath -Tail 12 -ErrorAction SilentlyContinue) -join " | "
                } catch {}
            }
            $zeroOls = [PSCustomObject]@{ count = 0; slope = 0; intercept = 0; r2 = 0; meanDelta = 0; netDelta = 0 }
            $failValidity = if ($null -ne $validityRes) { $validityRes } else { [PSCustomObject]@{ checked = $false; passed = $false; status = "EXCEPTION"; kind = ""; expected = "-"; actual = $errMsg; details = $errMsg; proofImagePath = $ctx.proofImagePath; dragRect = $ctx.lastDragRect } }
            $leakResults.Add([PSCustomObject]@{
                id                 = $sc.id
                scenarioName       = $sc.scenarioName
                status             = "SCENARIO_EXCEPTION"
                passed             = $false
                validityPassed     = $false
                validity           = $failValidity
                evaluation         = [PSCustomObject]@{
                    passed         = $false
                    failures       = @("SCENARIO_EXCEPTION: $errMsg")
                    olsHandles     = $zeroOls
                    olsEvents      = $zeroOls
                    olsGdi         = $zeroOls
                    olsUser        = $zeroOls
                    s0PrivWsMB     = 0
                    peakPrivWsMB   = 0
                    finalPrivWsMB  = 0
                    finalVramMB    = 0
                }
                samples            = @()
                handleHistogramEnd = @{}
                errorLogTail       = $logTail
            })
            $proofAuditRecords.Add([PSCustomObject]@{
                id       = $sc.id
                phase    = "LeakSlope"
                validity = $failValidity
            })
        } finally {
            Stop-BenchmarkHelpers -Ctx $ctx
            if ($proc -and -not $proc.HasExited) {
                try {
                    $msgHwnd = [Tools3000AutoInput]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$proc.Id, $false)
                    if ($msgHwnd -ne [IntPtr]::Zero) {
                        [void][Tools3000AutoInput]::PostMessageW($msgHwnd, [Tools3000AutoInput]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
                    }
                    [void]$proc.CloseMainWindow()
                } catch {}
                if (-not $proc.WaitForExit(3000)) {
                    try { $proc.Kill($true) } catch {}
                    try { [void]$proc.WaitForExit(5000) } catch {}
                }
            }
            Start-Sleep -Milliseconds 300
            & $HygieneScript -Mode PostExitOrphanCheck -RootPid $proc.Id -Profile LeakSlope -BinDirectory $binDir -ExcludePids $prePids -KillOrphans | Out-Null
            Remove-Item -LiteralPath $sandboxRoot -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

# ==============================================================================
# 8. 输出汇总 JSON、Markdown 报表与视觉审计索引 (proofs/proofs_index.md)
# ==============================================================================
$allLeakFailed = @($leakResults | Where-Object { (-not $_.passed) -or (-not $_.validityPassed) })
$allBenchFailed = @($benchResults | Where-Object { (-not $_.hygienePassed) -or (-not $_.validityPassed) })
$overallPassed = ($allLeakFailed.Count -eq 0) -and ($allBenchFailed.Count -eq 0)

$proofsIndexPath = Write-ProofsIndexMarkdown -ProofsDir $proofsDir -VersionLabel $VersionLabel -RunMode $RunMode -Records $proofAuditRecords.ToArray()

$summary = [PSCustomObject]@{
    generatedAtUtc  = [DateTime]::UtcNow.ToString("o")
    versionLabel    = $VersionLabel
    runMode         = $RunMode
    overallPassed   = $overallPassed
    proofsIndexPath = $proofsIndexPath
    benchResults    = $benchResults.ToArray()
    leakResults     = $leakResults.ToArray()
}

$summaryJsonPath = Join-Path $OutputDir "auto_benchmark_summary.json"
$reportMdPath = Join-Path $OutputDir "AUTO_BENCHMARK_REPORT.md"
($summary | ConvertTo-Json -Depth 10) | Set-Content -LiteralPath $summaryJsonPath -Encoding UTF8

$mdLines = New-Object System.Collections.Generic.List[string]
$mdLines.Add("# Tools3000 自动化基准与 N 轮斜率资源卫生报告 ($VersionLabel)")
$mdLines.Add("")
$mdLines.Add("- 运行时间 (UTC): $($summary.generatedAtUtc)")
$mdLines.Add("- 运行模式: ``$RunMode`` | 总体结论: $(if ($overallPassed) { '[OK] PASS' } else { '[ERROR] FAIL' })")
$mdLines.Add("- 视觉校准与工作负载审计索引: [proofs/proofs_index.md](proofs/proofs_index.md)")
$mdLines.Add("")
if ($benchResults.Count -gt 0) {
    $mdLines.Add("## Bench 模式工作负载有效性 & 内核卫生汇总")
    $mdLines.Add("")
    $mdLines.Add("| 场景 | 状态 | 有效性断言 | 实测产物 | 内核卫生 |")
    $mdLines.Add("| :--- | :---: | :---: | :--- | :---: |")
    foreach ($br in $benchResults) {
        $vTag = if ($br.validityPassed) { "[OK] $($br.validity.status)" } else { "[ERROR] INVALID_WORKLOAD" }
        $hTag = if ($br.hygienePassed) { "[OK]" } else { "[ERROR]" }
        $mdLines.Add("| $($br.id) | $($br.status) | $vTag | $($br.validity.actual) | $hTag |")
    }
    $mdLines.Add("")
}
if ($leakResults.Count -gt 0) {
    $mdLines.Add("## N 轮斜率泄漏判定汇总（预热后增量 OLS Slope）")
    $mdLines.Add("")
    $mdLines.Add("| 场景 | 结论 | 有效性 | Handles OLS斜率 | ΔEvent/N | ΔGDI/N | ΔUSER/N | PrivWS (S0 -> Peak -> Final) | 失败原因 |")
    $mdLines.Add("| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |")
    foreach ($lr in $leakResults) {
        $ev = $lr.evaluation
        $st = if ($lr.passed) { "[OK]" } else { "[ERROR] $($lr.status)" }
        $vt = if ($lr.validityPassed) { "[OK] $($lr.validity.status)" } else { "[ERROR] INVALID_WORKLOAD" }
        $reason = if ($ev.failures.Count -gt 0) { ($ev.failures -join "; ") } else { "-" }
        $mdLines.Add("| $($lr.id) | $st | $vt | $($ev.olsHandles.slope) (R2=$($ev.olsHandles.r2)) | $($ev.olsEvents.meanDelta) | $($ev.olsGdi.meanDelta) | $($ev.olsUser.meanDelta) | $($ev.s0PrivWsMB) -> $($ev.peakPrivWsMB) -> $($ev.finalPrivWsMB) MB | $reason |")
    }
}
$mdLines | Set-Content -LiteralPath $reportMdPath -Encoding UTF8
Write-Host "[INFO] 自动化基准摘要已输出: $summaryJsonPath" -ForegroundColor Cyan
Write-Host "[INFO] 视觉校准审计索引已输出: $proofsIndexPath" -ForegroundColor Cyan

if (-not $overallPassed) {
    exit 1
}
exit 0
