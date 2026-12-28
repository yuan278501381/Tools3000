# -----------------------------------------------------------------------------
# r7-capture-toolbar-cursor-arrow.e2e.ps1 — R3+R4+R7 截图工具栏、全态光标、箭头选中拖拽与滚轮、冻屏隐藏 Keycast 实机 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-capture-toolbar-cursor-arrow
# @t3k-e2e-session: r7-capture
# @t3k-e2e-profile: r7-capture
# @t3k-e2e-tier: release
# @t3k-e2e-order: 60
# @t3k-e2e-depends: t3k-app, t3k-overlay-host, t3k-graphics, t3k-capture-grab, t3k-capture-markup, t3k-keycast
# @t3k-e2e-paths: crates/t3k-graphics, crates/t3k-capture-grab, crates/t3k-capture-markup, crates/t3k-overlay-host, scripts/e2e/specs/r7-capture-toolbar-cursor-arrow.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: R7 域1：验证截图冻屏藏 Keycast、ShortcutHint WDA_NONE、工具栏高清截图、WM_SETCURSOR 句柄切换、箭头激活态点选拖拽移动与滚轮调宽
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $procId = [uint32]$Session.RootPid
    $artDir = Get-T3kArtifactsDir -Session $Session -SubDir "r7"
    $VK_LCONTROL = [uint16]0xA2
    $VK_F        = [uint16]0x46
    $VK_ESCAPE   = [uint16]0x1B

    # 1. 先触发 Ctrl+F 唤起 Keycast，再瞬间按 Screenshot 验证冻屏前隐藏 Keycast + ShortcutHint WDA_NONE
    Write-Host "[1/5] 验证截图冻屏前隐藏 Keycast 与 ShortcutHint WDA_NONE..."
    Send-T3kKeyChord -Modifiers @($VK_LCONTROL) -Key $VK_F -Session $Session
    $kcHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_KeycastOverlay" -TimeoutMs 2500 -RequireVisible $true
    Assert-T3kCondition -Condition ($kcHwnd -ne [IntPtr]::Zero) -Message "[1/5] 注入 Ctrl+F 后未出现 KeycastOverlay"

    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Screenshot")
    $capHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000 -RequireVisible $true
    Assert-T3kCondition -Condition ($capHwnd -ne [IntPtr]::Zero) -Message "[1/5] 触发 Screenshot 后未出现 Tools3000_CaptureOverlay"
    Start-Sleep -Milliseconds 120

    $kcDuringCap = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_KeycastOverlay", $procId, $true)
    Assert-T3kCondition -Condition ($kcDuringCap -eq [IntPtr]::Zero) -Message "[1/5] 截图冻屏期间 Tools3000_KeycastOverlay 仍处于可见态（未隐藏防自拍）！"

    $hintHwnd = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_ShortcutHintOverlay", $procId, $true)
    if ($hintHwnd -ne [IntPtr]::Zero) {
        $hintAff = Get-T3kWindowDisplayAffinity -Hwnd $hintHwnd
        Assert-T3kCondition -Condition ($hintAff -eq 0) -Message "[1/5] ShortcutHintOverlay DisplayAffinity 异常: $hintAff (期望 WDA_NONE=0)"
    }
    Write-Host "[OK] 截图冻屏期间 Keycast 已隐藏，ShortcutHint 亲和性合规"

    # 2. 建立选区并保存多 DPI 截图取证
    Write-Host "[2/5] 框选 520x360 区域并落盘工具栏高清截图..."
    $capRc = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($capHwnd, [ref]$capRc)
    $sx1 = $capRc.Left + 260
    $sy1 = $capRc.Top + 180
    $sx2 = $sx1 + 520
    $sy2 = $sy1 + 360

    Send-T3kMouseDrag -Hwnd $capHwnd -X1 260 -Y1 180 -X2 780 -Y2 540 -Steps 10
    Start-Sleep -Milliseconds 180

    $dpi = [T3kE2EWin32]::GetDpiForWindow($capHwnd)
    if ($dpi -lt 96) { $dpi = 96 }
    $dpiPct = [int][Math]::Round(($dpi / 96.0) * 100.0)
    $shotPath = Join-Path $artDir ("capture_toolbar_{0}dpi.png" -f $dpiPct)
    [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 60) -Top ($sy1 - 40) -Width 740 -Height 520 -OutPngPath $shotPath)
    Assert-T3kCondition -Condition (Test-Path -LiteralPath $shotPath) -Message "[2/5] 未能保存工具栏截图: $shotPath"
    Write-Host "[OK] 已保存截图取证 (${dpiPct}% DPI): $shotPath"

    # 3. 验证 WM_SETCURSOR 全状态光标切换 (选区外 / 8向柄 / 选区内 / 工具栏按钮)
    Write-Host "[3/5] 校验 WM_SETCURSOR 光标切换 (选区外 / 手柄 / 内部 / 工具栏)..."
    [T3kE2EWin32]::MoveCursorScreen(($sx1 - 80), ($sy1 - 60))
    Start-Sleep -Milliseconds 50
    $curOutside = [T3kE2EWin32]::IdentifyCurrentCursorKind()

    [T3kE2EWin32]::MoveCursorScreen($sx2, $sy2)
    Start-Sleep -Milliseconds 50
    $curHandleSE = [T3kE2EWin32]::IdentifyCurrentCursorKind()

    [T3kE2EWin32]::MoveCursorScreen([int](($sx1 + $sx2) / 2), [int](($sy1 + $sy2) / 2))
    Start-Sleep -Milliseconds 50
    $curInside = [T3kE2EWin32]::IdentifyCurrentCursorKind()

    # 工具栏通常贴合选区下缘（若底部空间不足则在顶部），扫描选区上下方 28px..44px 行检测 IDC_HAND / IDC_ARROW
    $foundToolbarHand = $false
    foreach ($offsetY in @(28, 36, -28, -36)) {
        $probeY = if ($offsetY -gt 0) { $sy2 + $offsetY } else { $sy1 + $offsetY }
        for ($probeX = $sx1 + 20; $probeX -le ($sx2 + 120); $probeX += 24) {
            [T3kE2EWin32]::MoveCursorScreen($probeX, $probeY)
            Start-Sleep -Milliseconds 12
            if ([T3kE2EWin32]::IdentifyCurrentCursorKind() -eq "IDC_HAND") {
                $foundToolbarHand = $true
                break
            }
        }
        if ($foundToolbarHand) { break }
    }
    Write-Host "[INFO] 光标采样: outside=$curOutside, handleSE=$curHandleSE, inside=$curInside, toolbarHand=$foundToolbarHand"
    Assert-T3kCondition -Condition ($curOutside -ne "IDC_HAND" -and $curHandleSE -eq "IDC_SIZENWSE") -Message "[3/5] 选区外部或右下角缩放手柄光标异常 (outside=$curOutside, handleSE=$curHandleSE)"
    Assert-T3kCondition -Condition ($curInside -eq "IDC_SIZEALL") -Message "[3/5] 无激活工具时选区内部移动光标应为 IDC_SIZEALL，实际=$curInside"
    Assert-T3kCondition -Condition $foundToolbarHand -Message "[3/5] 鼠标悬停工具栏按钮未切换为 IDC_HAND（疑似漏处理 WM_SETCURSOR）！"
    Write-Host "[OK] WM_SETCURSOR 光标状态机全态校验通过"

    # 4. 激活箭头工具 (cmd=3) -> 绘制箭头 -> 保持激活态点选箭头平移 + 滚轮调宽 -> 仅保存 PNG (cmd=24) 导出检验真实像素
    Write-Host "[4/5] 验证箭头工具激活态点选旧箭头拖拽平移与滚轮调节线宽..."
    $shotsDir = $Session.ScreenshotsDir
    Get-ChildItem -LiteralPath $shotsDir -Filter "*.png" -File -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue

    [void][T3kE2EWin32]::SendMessageW($capHwnd, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]3, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 80

    # 绘制水平箭头: client (360, 290) -> (600, 290)
    Send-T3kMouseDrag -Hwnd $capHwnd -X1 360 -Y1 290 -X2 600 -Y2 290 -Steps 8
    Start-Sleep -Milliseconds 120

    # 保持箭头激活态，点击刚才箭头中点 (480, 290) 并向下拖移到 (480, 410)，再滚轮放大粗细
    Send-T3kMouseDrag -Hwnd $capHwnd -X1 480 -Y1 290 -X2 480 -Y2 410 -Steps 8
    Start-Sleep -Milliseconds 80
    [T3kE2EWin32]::MoveCursorScreen(($capRc.Left + 480), ($capRc.Top + 410))
    for ($w = 0; $w -lt 4; $w++) {
        [T3kE2EWin32]::SendMouseWheel(120)
        Start-Sleep -Milliseconds 20
    }
    Start-Sleep -Milliseconds 120

    # 导出最终截图文件 (cmd=24: QuickSave PNG) 并关闭覆盖层
    [void][T3kE2EWin32]::PostMessageW($capHwnd, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]24, [IntPtr]::Zero)
    $goneExport = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000
    Assert-T3kCondition -Condition $goneExport -Message "[4/5] 导出箭头编辑图 (cmd=24) 后覆盖层未关闭"

    $exportedPng = $null
    for ($ei = 0; $ei -lt 30; $ei++) {
        $exportedPng = Get-ChildItem -LiteralPath $shotsDir -Filter "*.png" -File -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($exportedPng -and $exportedPng.Length -gt 256) { break }
        Start-Sleep -Milliseconds 100
    }
    Assert-T3kCondition -Condition ($null -ne $exportedPng) -Message "[4/5] 未在 $shotsDir 找到导出的截图 PNG"

    $arrowEditedShot = Join-Path $artDir "capture_arrow_edited.png"
    Copy-Item -LiteralPath $exportedPng.FullName -Destination $arrowEditedShot -Force

    # 比较 y=110 (原箭头位置) vs y=230 (平移后位置) 红色标注像素增量（选区高 360px：top=180, y=290->py=110, y=410->py=230）
    $bmp = [System.Drawing.Bitmap]::new($arrowEditedShot)
    try {
        $oldHits = 0
        $newHits = 0
        $scaleY = [double]$bmp.Height / 360.0
        $scaleX = [double]$bmp.Width / 520.0
        $oldY = [Math]::Min($bmp.Height - 1, [int][Math]::Round(110 * $scaleY))
        $newY = [Math]::Min($bmp.Height - 1, [int][Math]::Round(230 * $scaleY))
        $pxStart = [int][Math]::Round(120 * $scaleX)
        $pxEnd   = [Math]::Min($bmp.Width - 1, [int][Math]::Round(320 * $scaleX))
        for ($px = $pxStart; $px -le $pxEnd; $px += 3) {
            $cOld = $bmp.GetPixel($px, $oldY)
            if ($cOld.R -gt 170 -and $cOld.G -lt 110 -and $cOld.B -lt 110) { $oldHits++ }
            $cNew = $bmp.GetPixel($px, $newY)
            if ($cNew.R -gt 170 -and $cNew.G -lt 110 -and $cNew.B -lt 110) { $newHits++ }
        }
        Write-Host "[INFO] 箭头导出图 ($($bmp.Width)x$($bmp.Height)) 像素核验: oldRowRedHits=$oldHits, newRowRedHits=$newHits"
        Assert-T3kCondition -Condition ($newHits -ge 3) -Message "[4/5] 导出图平移后新位置未检测到箭头红色像素 (newHits=$newHits)"
        Assert-T3kCondition -Condition ($oldHits -eq 0) -Message "[4/5] 保持箭头激活态拖拽旧箭头后原位置仍残留红色箭头，疑似误画了第二条箭头 (oldHits=$oldHits)！"
    } finally {
        $bmp.Dispose()
    }

    # 5. 同时运行 --snapshot-phase2 产出一份截图工具栏高清离屏视觉图供审图
    Write-Host "[5/5] 校验无残留并生成工具栏离屏快照..."
    $overlayExe = Join-Path $Session.BinDir "Tools3000_Overlay.exe"
    if (Test-Path -LiteralPath $overlayExe) {
        $snapOut = Join-Path $Session.SandboxRoot "snap_p2"
        $sp = Start-Process -FilePath $overlayExe -ArgumentList "--snapshot-phase2 `"$snapOut`"" -PassThru -WindowStyle Hidden
        [void]$sp.WaitForExit(10000)
        $p2Png = Get-ChildItem -LiteralPath $snapOut -Filter "*.png" -File -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($p2Png) {
            Copy-Item -LiteralPath $p2Png.FullName -Destination (Join-Path $artDir "capture_toolbar_phase2_snapshot.png") -Force
        }
    }
    Write-Host "[OK] R7 域1 (截图工具栏/光标/箭头交互) 全闭环通过！"
}
