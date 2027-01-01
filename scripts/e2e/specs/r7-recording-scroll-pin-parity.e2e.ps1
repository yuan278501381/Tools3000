# -----------------------------------------------------------------------------
# r7-recording-scroll-pin-parity.e2e.ps1 — R7 域2(录屏)/域3(长截图)/域4(贴图二次标注)全闭环 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-recording-scroll-pin-parity
# @t3k-e2e-session: r7-capture
# @t3k-e2e-profile: r7-capture
# @t3k-e2e-tier: release
# @t3k-e2e-order: 61
# @t3k-e2e-depends: t3k-app, t3k-overlay-host, t3k-media-worker, t3k-capture-record, t3k-capture-scroll, t3k-capture-pin, t3k-capture-markup
# @t3k-e2e-paths: crates/t3k-capture-record, crates/t3k-capture-scroll, crates/t3k-capture-pin, crates/t3k-overlay-host, scripts/e2e/specs/r7-recording-scroll-pin-parity.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: R7 域2/3/4：验证录屏工具栏截图与 WDA_* 亲和性、长截图浮条 WDA_EXCLUDEFROMCAPTURE、贴图二次标注像素生效与闭合
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    # b9ca6825 将 /recording/hideIndicatorInCapture 默认改为 false；本用例需验证开启“录制时隐藏控制条”的 WDA_EXCLUDEFROMCAPTURE(0x11) 契约
    Update-T3kSessionConfig -Session $Session -Patch @{
        recording = @{ hideIndicatorInCapture = $true }
    } -RestartHost

    try {
    $procId = [uint32]$Session.RootPid
    $artDir = Get-T3kArtifactsDir -Session $Session -SubDir "r7"
    $videosDir = $Session.RecordingsDir
    Get-ChildItem -LiteralPath $videosDir -Filter "record_*.mp4" -File -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue

    # 1. 域 2：录屏工具栏截图 + 倒计时 WDA_NONE + 控制条 WDA_EXCLUDEFROMCAPTURE + 录屏落盘
    Write-Host "[1/3] 域2：检验录屏工具栏、倒计时 WDA_NONE 与控制条 WDA_EXCLUDEFROMCAPTURE..."
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Record")
    $recOv = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000
    Assert-T3kCondition -Condition ($recOv -ne [IntPtr]::Zero) -Message "[1/3] 触发 Record 热键未出现选区覆盖层"
    Start-Sleep -Milliseconds 120

    Send-T3kMouseDrag -Hwnd $recOv -X1 280 -Y1 180 -X2 760 -Y2 500 -Steps 8
    Start-Sleep -Milliseconds 180
    $recToolbarShot = Join-Path $artDir "record_toolbar.png"
    [void](Save-T3kScreenRegionScreenshot -Left 240 -Top 150 -Width 660 -Height 460 -OutPngPath $recToolbarShot)

    $logBeforeRec = (Read-T3kLogText -Session $Session).Length
    [void][T3kE2EWin32]::PostMessageW($recOv, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]12, [IntPtr]::Zero)

    $cdHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_RecordingCountdown" -TimeoutMs 2500
    Assert-T3kCondition -Condition ($cdHwnd -ne [IntPtr]::Zero) -Message "[1/3] 启动录屏未显示 Tools3000_RecordingCountdown"
    $cdAff = Get-T3kWindowDisplayAffinity -Hwnd $cdHwnd
    Assert-T3kCondition -Condition ($cdAff -eq 0) -Message "[1/3] 倒计时窗 DisplayAffinity 应为 WDA_NONE(0)，实际=$cdAff"

    $indHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_RecordingIndicator" -TimeoutMs 2500
    Assert-T3kCondition -Condition ($indHwnd -ne [IntPtr]::Zero) -Message "[1/3] 录制控制条 Tools3000_RecordingIndicator 未显示"
    $indAff = Get-T3kWindowDisplayAffinity -Hwnd $indHwnd
    Assert-T3kCondition -Condition ($indAff -eq 0x11) -Message "[1/3] 录制控制条 DisplayAffinity 应为 WDA_EXCLUDEFROMCAPTURE(0x11)，实际=$indAff"
    [void](Save-T3kWindowScreenshot -Hwnd $indHwnd -OutPngPath (Join-Path $artDir "record_indicator.png"))

    $null = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_RecordingCountdown" -TimeoutMs 3500
    $recReady = $false
    for ($wi = 0; $wi -lt 100; $wi++) {
        $allLog = Read-T3kLogText -Session $Session
        $recSlice = if ($allLog.Length -gt $logBeforeRec) { $allLog.Substring($logBeforeRec) } else { "" }
        if ($recSlice -match "RecordEncodeWorker: isolated encoder started") {
            $recReady = $true
            break
        }
        Start-Sleep -Milliseconds 100
    }
    Assert-T3kCondition -Condition $recReady -Message "[1/3] 等待录屏编码器就绪超时"
    Start-Sleep -Milliseconds 1200
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Record")

    $mp4 = $null
    for ($i = 0; $i -lt 50; $i++) {
        $mp4 = Get-ChildItem -LiteralPath $videosDir -Filter "record_*.mp4" -File -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($mp4 -and $mp4.Length -ge 512) { break }
        Start-Sleep -Milliseconds 100
    }
    Assert-T3kCondition -Condition ($null -ne $mp4 -and $mp4.Length -ge 512) -Message "[1/3] 停止录屏后未生成有效 MP4"
    Write-Host "[OK] 域2 录屏链路通过 (MP4=$($mp4.Name), $($mp4.Length) bytes)"

    # 2. 域 3：长截图触发与浮条 WDA_EXCLUDEFROMCAPTURE 校验
    Write-Host "[2/3] 域3：检验长截图浮条启动、截图与 WDA_EXCLUDEFROMCAPTURE..."
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Screenshot")
    $capOv = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000
    Assert-T3kCondition -Condition ($capOv -ne [IntPtr]::Zero) -Message "[2/3] 长截图前置 Screenshot 覆层未出现"
    Start-Sleep -Milliseconds 120

    Send-T3kMouseDrag -Hwnd $capOv -X1 280 -Y1 180 -X2 740 -Y2 540 -Steps 8
    [void][T3kE2EWin32]::PostMessageW($capOv, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]13, [IntPtr]::Zero)

    $scrollBar = Wait-T3kWindow -Session $Session -ClassName "Tools3000_ScrollCaptureControlBar" -TimeoutMs 3500
    if ($scrollBar -eq [IntPtr]::Zero) {
        $scrollBar = Wait-T3kWindow -Session $Session -ClassName "Tools3000_ScrollCaptureDock" -TimeoutMs 1500
    }
    Assert-T3kCondition -Condition ($scrollBar -ne [IntPtr]::Zero) -Message "[2/3] 触发长截图命令后未出现控制条窗口"
    $sbAff = Get-T3kWindowDisplayAffinity -Hwnd $scrollBar
    Assert-T3kCondition -Condition ($sbAff -eq 0x11) -Message "[2/3] 长截图浮条 DisplayAffinity 应为 WDA_EXCLUDEFROMCAPTURE(0x11)，实际=$sbAff"
    [void](Save-T3kWindowScreenshot -Hwnd $scrollBar -OutPngPath (Join-Path $artDir "scroll_capture_bar.png"))

    Send-T3kKeyChord -Key 0x1B -Session $Session
    Start-Sleep -Milliseconds 180
    foreach ($scCls in @("Tools3000_ScrollCaptureOverlay", "Tools3000_ScrollCaptureControlBar", "Tools3000_ScrollCaptureDock")) {
        foreach ($wh in (Find-T3kWindowsByClass -Session $Session -ClassName $scCls -RequireVisible $false)) {
            [void][T3kE2EWin32]::PostMessageW($wh, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        }
    }
    Write-Host "[OK] 域3 长截图浮条与 WDA 策略验证通过"

    # 3. 域 4：贴图 -> 非模态二次标注绘制箭头并保存生效
    Write-Host "[3/3] 域4：检验贴图与非模态二次标注箭头保存像素生效..."
    Set-T3kClipboardBitmap -Width 360 -Height 240
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Pin Paste")
    $pinHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 4000
    Assert-T3kCondition -Condition ($pinHwnd -ne [IntPtr]::Zero) -Message "[3/3] Pin Paste 后 Tools3000_PinWindow 未出现"
    Start-Sleep -Milliseconds 160

    $pinRc = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$pinRc)
    $pinCx = [int](($pinRc.Left + $pinRc.Right) / 2)
    $pinCy = [int](($pinRc.Top + $pinRc.Bottom) / 2)
    [void](Save-T3kWindowScreenshot -Hwnd $pinHwnd -OutPngPath (Join-Path $artDir "pin_before_markup.png"))

    [T3kE2EWin32]::ClickScreen($pinCx, $pinCy)
    Start-Sleep -Milliseconds 100
    Send-T3kKeyChord -Key 0x45 -Session $Session # E -> 非模态二次标注

    $editOv = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4500
    Assert-T3kCondition -Condition ($editOv -ne [IntPtr]::Zero) -Message "[3/3] 贴图按 E 未唤起非模态二次标注覆盖层"
    Start-Sleep -Milliseconds 150

    [void][T3kE2EWin32]::SendMessageW($editOv, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]3, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 80
    $ovRc = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($editOv, [ref]$ovRc)
    $cx1 = ($pinRc.Left - $ovRc.Left) + 50
    $cy1 = ($pinCy - $ovRc.Top)
    $cx2 = ($pinRc.Right - $ovRc.Left) - 50
    $cy2 = $cy1
    Send-T3kMouseDrag -Hwnd $editOv -X1 $cx1 -Y1 $cy1 -X2 $cx2 -Y2 $cy2 -Steps 8
    Start-Sleep -Milliseconds 100
    Send-T3kKeyChord -Key 0x0D -Session $Session # Enter 保存

    $pinRestored = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 4000
    Assert-T3kCondition -Condition ($pinRestored -ne [IntPtr]::Zero) -Message "[3/3] 二次标注按 Enter 后贴图未恢复"
    Start-Sleep -Milliseconds 160
    $afterPng = Join-Path $artDir "pin_after_markup.png"
    [void](Save-T3kWindowScreenshot -Hwnd $pinRestored -OutPngPath $afterPng)

    $bmpAfter = [System.Drawing.Bitmap]::new($afterPng)
    try {
        $redPixels = 0
        $midY = [int]($bmpAfter.Height / 2)
        for ($px = 60; $px -lt ($bmpAfter.Width - 60); $px += 4) {
            $c = $bmpAfter.GetPixel($px, $midY)
            if ($c.R -gt 160 -and $c.G -lt 120) { $redPixels++ }
        }
        Assert-T3kCondition -Condition ($redPixels -ge 3) -Message "[3/3] 二次标注保存后贴图主窗中心未检测到新增红色箭头像素 (redPixels=$redPixels)"
    } finally {
        $bmpAfter.Dispose()
    }

    [void][T3kE2EWin32]::PostMessageW($pinRestored, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    $null = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 3000
    Write-Host "[OK] 域2/3/4 全部通过！"
    } finally {
        Update-T3kSessionConfig -Session $Session -Patch @{
            recording = @{ hideIndicatorInCapture = $false }
        } -RestartHost
    }
}
