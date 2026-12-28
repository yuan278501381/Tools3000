# -----------------------------------------------------------------------------
# r7-keycast-wda-ellipsis-memory.e2e.ps1 — R4+R7 Keycast 防黑框/防省略号/防 Ctrl+F 60MB 暴涨 & 手势聚光灯标注 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-keycast-wda-ellipsis-memory
# @t3k-e2e-session: r7-capture
# @t3k-e2e-profile: r7-capture
# @t3k-e2e-tier: release
# @t3k-e2e-order: 64
# @t3k-e2e-depends: t3k-app, t3k-overlay-host, t3k-keycast, t3k-gesture, t3k-overlays
# @t3k-e2e-paths: crates/t3k-keycast, crates/t3k-gesture, crates/t3k-overlays, crates/t3k-overlay-host/src/overlays, crates/t3k-overlay-host/src/layered_presenter.rs, crates/t3k-overlay-host/src/native_win.rs, scripts/e2e/specs/r7-keycast-wda-ellipsis-memory.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: R7 域9/10：验证 Keycast WDA_NONE 无黑框、Ctrl+F x2..x5 无省略号与内存无暴涨时间序列、聚光灯 vw-1/vh-1 及屏幕标注 WDA_NONE
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $procId = [uint32]$Session.RootPid
    $artDir = Get-T3kArtifactsDir -Session $Session -SubDir "r7"
    $VK_LCONTROL = [uint16]0xA2
    $VK_LSHIFT   = [uint16]0xA0
    $VK_P        = [uint16]0x50
    $VK_F        = [uint16]0x46
    $VK_ESCAPE   = [uint16]0x1B

    # 预热 P3 Tools3000_Overlay.exe 并等待淡出稳态，以公平测量按 Ctrl+F 自身的净增量（剔除 P3 冷启动基础进程开销）
    Send-T3kKeyChord -Modifiers @($VK_LCONTROL, $VK_LSHIFT) -Key $VK_P -Session $Session
    $warmKc = Wait-T3kWindow -Session $Session -ClassName "Tools3000_KeycastOverlay" -TimeoutMs 2500 -RequireVisible $true
    $null = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_KeycastOverlay" -TimeoutMs 4500 -RequireVisible $true
    Start-Sleep -Milliseconds 1800
    $baseMem = Get-T3kProcessTreeMemoryMb -Session $Session
    $csvRows = New-Object 'System.Collections.Generic.List[string]'
    $csvRows.Add("timestamp_ms,stage,total_private_mb,total_ws_mb") | Out-Null
    $swAll = [System.Diagnostics.Stopwatch]::StartNew()
    $csvRows.Add(("{0},baseline,{1},{2}" -f $swAll.ElapsedMilliseconds, $baseMem.TotalPrivateMB, $baseMem.TotalWorkingSetMB)) | Out-Null

    # 1. 第 1 次 Ctrl+F：校验 WDA_NONE、紧致画布尺寸、无大块纯黑框
    Write-Host ("[1/4] 基线内存={0} MB，注入第 1 次 Ctrl+F 验证 WDA_NONE 与 0 黑框..." -f $baseMem.TotalPrivateMB)
    Send-T3kKeyChord -Modifiers @($VK_LCONTROL) -Key $VK_F -Session $Session
    $kcHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_KeycastOverlay" -TimeoutMs 2500 -RequireVisible $true
    Assert-T3kCondition -Condition ($kcHwnd -ne [IntPtr]::Zero) -Message "[1/4] Ctrl+F 未弹出 KeycastOverlay"
    Start-Sleep -Milliseconds 120

    $kcAff = Get-T3kWindowDisplayAffinity -Hwnd $kcHwnd
    Assert-T3kCondition -Condition ($kcAff -eq 0) -Message "[1/4] KeycastOverlay DisplayAffinity 必须为 WDA_NONE(0)，实际=$kcAff（会导致 Win11 纯黑大框）！"

    $kcRc = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($kcHwnd, [ref]$kcRc)
    $kcW = $kcRc.Right - $kcRc.Left
    $kcH = $kcRc.Bottom - $kcRc.Top
    Assert-T3kCondition -Condition ($kcW -ge 60 -and $kcW -le 1100 -and $kcH -ge 24 -and $kcH -le 320) -Message "[1/4] Keycast 窗口未紧致收缩（疑似残留 1804x376 巨型黑框）: ${kcW}x${kcH}"

    $shot1 = Join-Path $artDir "keycast_ctrl_f_single.png"
    [void](Save-T3kWindowScreenshot -Hwnd $kcHwnd -OutPngPath $shot1)
    $blackCheck = Test-T3kPngHasLargeBlackRectangle -PngPath $shot1 -MaxAllowedBlackFraction 0.72
    Assert-T3kCondition -Condition (-not $blackCheck.HasBlackBox) -Message "[1/4] Keycast 截图检测到纯黑矩形异常 (blackFrac=$($blackCheck.BlackFraction))！"
    Write-Host ("[OK] 单次 Ctrl+F 紧致画布 ${kcW}x${kcH}, WDA_NONE=0, blackFrac=$($blackCheck.BlackFraction)")

    # 2. 连续触发 Ctrl+F x2..x5：截图动画中/终态并采集内存时间序列
    Write-Host "[2/4] 连续注入 Ctrl+F (x2..x5) 采集内存时间序列与连击截图..."
    $peakPrivateMB = $baseMem.TotalPrivateMB
    for ($hit = 2; $hit -le 5; $hit++) {
        Send-T3kKeyChord -Modifiers @($VK_LCONTROL) -Key $VK_F -Session $Session
        Start-Sleep -Milliseconds 110
        if ($hit -eq 2) {
            [void](Save-T3kWindowScreenshot -Hwnd $kcHwnd -OutPngPath (Join-Path $artDir "keycast_ctrl_f_combo_mid.png"))
        }
        $snap = Get-T3kProcessTreeMemoryMb -Session $Session
        if ($snap.TotalPrivateMB -gt $peakPrivateMB) { $peakPrivateMB = $snap.TotalPrivateMB }
        $csvRows.Add(("{0},combo_x{1},{2},{3}" -f $swAll.ElapsedMilliseconds, $hit, $snap.TotalPrivateMB, $snap.TotalWorkingSetMB)) | Out-Null
        Start-Sleep -Milliseconds 110
    }
    Start-Sleep -Milliseconds 260
    [void](Save-T3kWindowScreenshot -Hwnd $kcHwnd -OutPngPath (Join-Path $artDir "keycast_ctrl_f_combo_end.png"))

    $deltaPeakMB = [Math]::Round($peakPrivateMB - $baseMem.TotalPrivateMB, 2)
    Write-Host ("[INFO] Ctrl+F 连击内存峰值={0} MB (基线={1} MB, 增量=+{2} MB)" -f $peakPrivateMB, $baseMem.TotalPrivateMB, $deltaPeakMB)
    # 原缺陷每次 Ctrl+F 暴涨 ~60MB；修复后增量必须严格远低于 15MB
    Assert-T3kCondition -Condition ($deltaPeakMB -lt 15.0) -Message "[2/4] Ctrl+F 连击发生异常内存暴涨 (+${deltaPeakMB} MB >= 15.0 MB)！"

    # 3. 等待 Keycast 自动淡出隐藏并验证淡出后内存收敛与不残留
    Write-Host "[3/4] 等待 Keycast 淡出收起并采样回收内存..."
    $faded = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_KeycastOverlay" -TimeoutMs 5500 -RequireVisible $true
    Assert-T3kCondition -Condition $faded -Message "[3/4] Keycast 连击后未在 5.5s 内自动淡出隐藏"
    Start-Sleep -Milliseconds 1700
    $postFadeMem = Get-T3kProcessTreeMemoryMb -Session $Session
    $csvRows.Add(("{0},post_fade,{1},{2}" -f $swAll.ElapsedMilliseconds, $postFadeMem.TotalPrivateMB, $postFadeMem.TotalWorkingSetMB)) | Out-Null
    $csvPath = Join-Path $artDir "keycast_memory_timeseries.csv"
    [System.IO.File]::WriteAllLines($csvPath, $csvRows, [System.Text.UTF8Encoding]::new($false))
    Write-Host ("[OK] Keycast 淡出后内存={0} MB，时间序列已写至 {1}" -f $postFadeMem.TotalPrivateMB, $csvPath)

    # 4. 域 10：实机验证聚光灯 (vw-1, vh-1) 防专注助手、屏幕标注与手势轨迹 WDA_NONE
    Write-Host "[4/4] 域10：检验聚光灯 (vw-1, vh-1)、屏幕标注与手势轨迹实机唤起及 WDA_NONE..."
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Spotlight")
    $spHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_SpotlightOverlay" -TimeoutMs 3500 -RequireVisible $true
    Assert-T3kCondition -Condition ($spHwnd -ne [IntPtr]::Zero) -Message "[4/4] 触发 Toggle Spotlight 后未弹出 Tools3000_SpotlightOverlay"
    $spAff = Get-T3kWindowDisplayAffinity -Hwnd $spHwnd
    Assert-T3kCondition -Condition ($spAff -eq 0) -Message "[4/4] SpotlightOverlay DisplayAffinity 应为 WDA_NONE(0)，实际=$spAff"
    $spRc = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($spHwnd, [ref]$spRc)
    $vsW = [System.Windows.Forms.SystemInformation]::VirtualScreen.Width
    $vsH = [System.Windows.Forms.SystemInformation]::VirtualScreen.Height
    $spW = $spRc.Right - $spRc.Left
    $spH = $spRc.Bottom - $spRc.Top
    Assert-T3kCondition -Condition ($spW -le ($vsW - 1) -or $spH -le ($vsH - 1)) -Message "[4/4] 聚光灯未物理缩减 1px 避让专注助手 (${spW}x${spH} vs VS ${vsW}x${vsH})"
    [void](Save-T3kScreenRegionScreenshot -Left $spRc.Left -Top $spRc.Top -Width ([Math]::Min(800, $spW)) -Height ([Math]::Min(500, $spH)) -OutPngPath (Join-Path $artDir "spotlight_overlay.png"))
    Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
    $spGone = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_SpotlightOverlay" -TimeoutMs 2500 -RequireVisible $true
    Assert-T3kCondition -Condition $spGone -Message "[4/4] 按 Esc 后 Tools3000_SpotlightOverlay 未退出隐藏"

    # 实机触发屏幕标注 (Toggle Screen Annotator) 并校验 WDA_NONE 与 1px 防独占
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Screen Annotator")
    $annHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_ScreenAnnotatorOverlay" -TimeoutMs 3500 -RequireVisible $true
    Assert-T3kCondition -Condition ($annHwnd -ne [IntPtr]::Zero) -Message "[4/4] 触发 Toggle Screen Annotator 后未弹出 Tools3000_ScreenAnnotatorOverlay"
    $annAff = Get-T3kWindowDisplayAffinity -Hwnd $annHwnd
    Assert-T3kCondition -Condition ($annAff -eq 0) -Message "[4/4] ScreenAnnotatorOverlay DisplayAffinity 应为 WDA_NONE(0)，实际=$annAff"
    $annRc = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($annHwnd, [ref]$annRc)
    $annW = $annRc.Right - $annRc.Left
    $annH = $annRc.Bottom - $annRc.Top
    Assert-T3kCondition -Condition ($annW -le ($vsW - 1) -or $annH -le ($vsH - 1)) -Message "[4/4] 屏幕标注未物理缩减 1px 避让专注助手 (${annW}x${annH} vs VS ${vsW}x${vsH})"
    Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
    $annGone = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_ScreenAnnotatorOverlay" -TimeoutMs 2500 -RequireVisible $true
    Assert-T3kCondition -Condition $annGone -Message "[4/4] 按 Esc 后 Tools3000_ScreenAnnotatorOverlay 未退出隐藏"

    # 实机在受控前景窗上按住右键拖拽划出轨迹，强制断言 Tools3000_GestureTrailOverlay 弹出与 WDA_NONE
    $gestForm = New-Object System.Windows.Forms.Form
    $gestForm.Text = "T3kR7GestureTrailTarget"
    $gestForm.WindowState = "Maximized"
    $gestForm.TopMost = $true
    try {
        $gestForm.Show()
        $gestForm.Activate()
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 400

        $sendMouseRaw = {
            param([int]$Flags, [int]$Dx = 0, [int]$Dy = 0)
            $inp = New-Object T3kE2EWin32+INPUT
            $inp.type = [T3kE2EWin32]::INPUT_MOUSE
            $u = $inp.u; $mi = $u.mi
            $mi.dx = $Dx; $mi.dy = $Dy; $mi.dwFlags = $Flags
            $u.mi = $mi; $inp.u = $u
            $arr = New-Object T3kE2EWin32+INPUT[] 1; $arr[0] = $inp
            $cb = [System.Runtime.InteropServices.Marshal]::SizeOf([type][T3kE2EWin32+INPUT])
            [void][T3kE2EWin32]::SendInput(1, $arr, $cb)
        }

        [void][T3kE2EWin32]::SetCursorPos(500, 500)
        Start-Sleep -Milliseconds 60
        & $sendMouseRaw ([T3kE2EWin32]::MOUSEEVENTF_RIGHTDOWN)
        Start-Sleep -Milliseconds 60
        for ($step = 1; $step -le 18; $step++) {
            & $sendMouseRaw ([T3kE2EWin32]::MOUSEEVENTF_MOVE) 18 0
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 22
        }
        $trailHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_GestureOverlay" -TimeoutMs 2500 -RequireVisible $true
        if ($trailHwnd -eq [IntPtr]::Zero) {
            $trailHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_GestureTrailOverlay" -TimeoutMs 600 -RequireVisible $true
        }
        Assert-T3kCondition -Condition ($trailHwnd -ne [IntPtr]::Zero) -Message "[4/4] 右键手势拖拽期间未弹出 Tools3000_GestureOverlay / Tools3000_GestureTrailOverlay"
        $tAff = Get-T3kWindowDisplayAffinity -Hwnd $trailHwnd
        Assert-T3kCondition -Condition ($tAff -eq 0) -Message "[4/4] GestureTrailOverlay DisplayAffinity 应为 WDA_NONE(0)，实际=$tAff"
        & $sendMouseRaw ([T3kE2EWin32]::MOUSEEVENTF_RIGHTUP)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 700
    } finally {
        try { $gestForm.Close() } catch {}
        $gestForm.Dispose()
    }

    $overlayExe = Join-Path $Session.BinDir "Tools3000_Overlay.exe"
    foreach ($pKind in @("gesture_trail", "annotator", "spotlight", "cinema_zoom")) {
        $pProc = Start-Process -FilePath $overlayExe -ArgumentList "--probe-window $pKind" -PassThru -WindowStyle Hidden
        [void]$pProc.WaitForExit(10000)
        Assert-T3kCondition -Condition ($pProc.ExitCode -eq 0) -Message "[4/4] --probe-window $pKind 失败"
    }
    Write-Host "[OK] R7 域9/10 全部通过！"
}
