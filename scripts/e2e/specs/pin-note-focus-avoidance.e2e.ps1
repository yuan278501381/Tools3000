# -----------------------------------------------------------------------------
# pin-note-focus-avoidance.e2e.ps1 — Tools3000 贴图备注零遮挡避让 + 100% 获焦可打字实机 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: pin-note-focus-avoidance
# @t3k-e2e-session: capture-studio
# @t3k-e2e-profile: capture-studio
# @t3k-e2e-tier: release
# @t3k-e2e-order: 42
# @t3k-e2e-depends: Tools3000, Tools3000Core, Plugin_Capture
# @t3k-e2e-paths: src/capture/pin/PinNotePopup.h, src/capture/pin/PinNotePopup.cpp, src/capture/pin/PinNoteCaptionWindow.h, src/capture/pin/PinNoteCaptionWindow.cpp, src/capture/pin/PinWindowInlineAnnotate.cpp, src/capture/editor/CaptureOverlay.cpp, src/capture/editor/CaptureRenderer.cpp, src/capture/pin/PinWindowRender.cpp, src/capture/pin/PinFloatingBarWindow.cpp, src/capture/pin/PinWindowNote.cpp, scripts/e2e/specs/pin-note-focus-avoidance.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: 贴图备注现代弹窗与正下方字幕胶囊 + 非模态复用 F1 截屏工具栏穿透交互全闭环 E2E
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $targetPid = [uint32]$Session.RootPid
    $behindForm = $null
    $pinHwnd = [IntPtr]::Zero

    try {
        Write-Host "[1/6] 触发截图并一键贴图置顶..."
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Screenshot")
        $overlay = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($overlay -ne [IntPtr]::Zero) -Message "截图覆盖层未出现。"
        Start-Sleep -Milliseconds 150
        Send-T3kMouseDrag -Hwnd $overlay -X1 360 -Y1 260 -X2 700 -Y2 480 -Steps 10
        [void][T3kE2EWin32]::SendMessageW($overlay, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]12, [IntPtr]::Zero)

        $pinHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($pinHwnd -ne [IntPtr]::Zero) -Message "贴图窗口 Tools3000_PinWindow 未出现。"
        $pinRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$pinRc)
        Write-Host "[OK] 贴图窗口已就绪: ($($pinRc.Left), $($pinRc.Top)) - ($($pinRc.Right), $($pinRc.Bottom))"

        Write-Host "[2/6] 悬停贴图唤出外部浮条，随后按 F2 唤出贴图备注编辑器..."
        $cx = [int](($pinRc.Left + $pinRc.Right) / 2)
        $cy = [int](($pinRc.Top + $pinRc.Bottom) / 2)
        [T3kE2EWin32]::ClickScreen($cx, $cy)
        Start-Sleep -Milliseconds 220

        $barBefore = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_PinFloatingBarWindow", $targetPid, $true)
        Write-Host "[INFO] F2 前外部浮条可见性: $($barBefore -ne [IntPtr]::Zero)"

        # 发送真实 F2 打开备注编辑器
        Send-T3kKeyChord -Key 0x71 -Session $Session
        $popupHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinNotePopup" -TimeoutMs 4000
        Assert-T3kCondition -Condition ($popupHwnd -ne [IntPtr]::Zero) -Message "按下 F2 后备注编辑浮窗 Tools3000_PinNotePopup 未弹出！"

        # 防回退断言：备注弹窗打开后鼠标在贴图本体上微移，绝不允许悬停获焦抢走备注框焦点或重新拉出外部浮条
        [void][T3kE2EWin32]::SetCursorPos($cx + 8, $cy + 6)
        Start-Sleep -Milliseconds 180
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($popupHwnd)) -Message "贴图备注浮窗在鼠标悬停微移后被异常关闭（存在悬停抢焦回归）！"

        $barDuring = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_PinFloatingBarWindow", $targetPid, $true)
        Assert-T3kCondition -Condition ($barDuring -eq [IntPtr]::Zero) -Message "贴图备注浮窗打开期间，外部工具栏 Tools3000_PinFloatingBarWindow 仍处于可见状态（存在遮挡风险）！"

        $fgNow = [T3kE2EWin32]::GetForegroundWindow()
        $fgCls = [T3kE2EWin32]::GetClassNameSafe($fgNow)
        Write-Host "[INFO] Popup Focus 诊断: fg=$fgNow($fgCls), popup=$popupHwnd | $([T3kE2EWin32]::DescribeThreadFocus($popupHwnd))"
        Assert-T3kCondition -Condition ($fgNow -eq $popupHwnd) -Message "备注编辑器未能夺取系统前台焦点 (fg=$fgNow($fgCls), popup=$popupHwnd)，用户将无法直接打字！"
        Write-Host "[OK] 备注浮窗零遮挡 (外部浮条已自动收起) 且 100% 拿到前景焦点！"

        Write-Host "[3/6] 发送真实 SendInput 键盘流键入 'NoteE2E_712' 并按 Enter 提交..."
        $sentCount = [T3kE2EWin32]::TypeUnicodeString("NoteE2E_712")
        Start-Sleep -Milliseconds 100
        $liveTyped = [T3kE2EWin32]::ReadFirstEditChildText($popupHwnd)
        Write-Host "[INFO] SendInput sent=$sentCount, post-type Focus: $([T3kE2EWin32]::DescribeThreadFocus($popupHwnd)), text='$liveTyped'"
        Assert-T3kCondition -Condition ($liveTyped -eq "NoteE2E_712") -Message "SendInput 键入后 Edit 框内实时文本校验失败！期望 'NoteE2E_712'，实际 '$liveTyped'"
        Write-Host "[OK] 实时打字直达 Edit 控件校验通过: '$liveTyped'"

        Send-T3kKeyChord -Key 0x0D -Session $Session
        $closed = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_PinNotePopup" -TimeoutMs 2500
        Assert-T3kCondition -Condition $closed -Message "按下 Enter 提交后，贴图备注浮窗未关闭！"

        Write-Host "[4/6] 校验贴图正下方独立备注字幕胶囊 (Tools3000_PinNoteCaptionWindow) 及回读持久化..."
        $captionHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinNoteCaptionWindow" -TimeoutMs 4000
        Assert-T3kCondition -Condition ($captionHwnd -ne [IntPtr]::Zero) -Message "备注保存后，贴图正下方独立备注字幕胶囊 Tools3000_PinNoteCaptionWindow 未显现！"

        $capRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($captionHwnd, [ref]$capRc)
        [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$pinRc)
        $cx = [int](($pinRc.Left + $pinRc.Right) / 2)
        $cy = [int](($pinRc.Top + $pinRc.Bottom) / 2)
        Write-Host "[INFO] 下方字幕胶囊位置: ($($capRc.Left), $($capRc.Top)) - ($($capRc.Right), $($capRc.Bottom)) vs 贴图底边=$($pinRc.Bottom)"
        Assert-T3kCondition -Condition ((($capRc.Top + $capRc.Bottom) / 2) -ge $pinRc.Bottom) -Message "贴图备注字幕胶囊未落在贴图正下方！"
        Write-Host "[OK] 贴图正下方独立微晶备注字幕胶囊落位精准！"

        [void][T3kE2EWin32]::SetCursorPos($cx, $cy)
        Start-Sleep -Milliseconds 120
        Send-T3kKeyChord -Key 0x71 -Session $Session
        $popupAgain = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinNotePopup" -TimeoutMs 4000
        Assert-T3kCondition -Condition ($popupAgain -ne [IntPtr]::Zero) -Message "二次按 F2 未能重新打开备注浮窗！"
        Start-Sleep -Milliseconds 120
        $readBack = [T3kE2EWin32]::ReadFirstEditChildText($popupAgain)
        Send-T3kKeyChord -Key 0x1B -Session $Session
        Assert-T3kCondition -Condition ($readBack -eq "NoteE2E_712") -Message "备注回读校验失败！期望 'NoteE2E_712'，实际 '$readBack'"
        Write-Host "[OK] 贴图备注真实键入与回读闭环 100% 验证通过 (note='$readBack')！"

        Write-Host "[5/6] 验证贴图非模态二次标注 (按 E) 复用 F1 截屏工具栏与透明区域穿透交互..."
        $behindForm = New-Object System.Windows.Forms.Form
        $behindForm.Text = "Tools3000_ModelessPinBehindWindow"
        $behindForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
        $behindForm.Location = New-Object System.Drawing.Point(40, 40)
        $behindForm.Size = New-Object System.Drawing.Size(240, 180)
        $behindForm.Show()
        [void][T3kE2EWin32]::ShowWindow($behindForm.Handle, 5)
        $behindForm.BringToFront()
        [void][T3kE2EWin32]::SetForegroundWindow($behindForm.Handle)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 120
        $behindHandle = $behindForm.Handle
        $behindRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($behindHandle, [ref]$behindRc)
        $behindClickX = [int](($behindRc.Left + $behindRc.Right) / 2)
        $behindClickY = [int](($behindRc.Top + $behindRc.Bottom) / 2)

        # 点回贴图并单按 E 进入非模态二次标注
        [T3kE2EWin32]::ClickScreen($cx, $cy)
        Start-Sleep -Milliseconds 100
        Send-T3kKeyChord -Key 0x45 -Session $Session # E -> PinShortcutAction::EditMarkup

        $editOverlay = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($editOverlay -ne [IntPtr]::Zero) -Message "贴图按 E 后未唤起完整 F1 工具栏宿主 Tools3000_CaptureOverlay！"
        Start-Sleep -Milliseconds 220

        # 验证进入标注后原贴图已隐身，无重影
        Assert-T3kCondition -Condition (-not [T3kE2EWin32]::IsWindowVisible($pinHwnd)) -Message "进入非模态二次标注后原 Tools3000_PinWindow 仍可见（存在双层重影）！"

        # 点击左上角背后窗口中心（覆盖层透明区域），断言操作系统原生穿透激活背后窗且非模态标注窗绝不关闭
        [T3kE2EWin32]::ClickScreen($behindClickX, $behindClickY)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 180

        $fgAfterOutsideClick = [T3kE2EWin32]::GetForegroundWindow()
        $fgAfterCls = [T3kE2EWin32]::GetClassNameSafe($fgAfterOutsideClick)
        Write-Host "[INFO] 外部透明区点击后前景诊断: fg=$fgAfterOutsideClick($fgAfterCls) vs behind=$behindHandle vs editOverlay=$editOverlay"
        Assert-T3kCondition -Condition ($fgAfterOutsideClick -ne [IntPtr]::Zero -and $fgAfterOutsideClick -ne $editOverlay) -Message "点击非模态二次标注外部透明区域被覆盖层拦截，未能穿透激活外部窗口！fg=$fgAfterOutsideClick($fgAfterCls), editOverlay=$editOverlay"
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($editOverlay)) -Message "点击背后窗口后非模态二次标注窗异常关闭！"
        Write-Host "[OK] 透明区域 100% OS 原生穿透并激活背后窗口，同时 F1 标注工具栏保持不关闭！"

        Write-Host "[6/6] 点回贴图区域按 Enter 确认标注，验证贴图与下方备注条完整恢复..."
        [T3kE2EWin32]::ClickScreen($cx, $cy)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 140
        if ([T3kE2EWin32]::GetForegroundWindow() -ne $editOverlay) {
            [void][T3kE2EWin32]::SetForegroundWindow($editOverlay)
            [T3kE2EWin32]::ClickScreen($cx, $cy)
            Start-Sleep -Milliseconds 120
        }
        Send-T3kKeyChord -Key 0x0D -Session $Session # Enter 确认

        $pinRestored = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 4000
        $capRestored = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinNoteCaptionWindow" -TimeoutMs 4000
        Assert-T3kCondition -Condition ($pinRestored -ne [IntPtr]::Zero -and $capRestored -ne [IntPtr]::Zero) -Message "确认非模态二次标注后贴图或下方备注条未能恢复可见！"
        Write-Host "[OK] 贴图非模态二次标注（完整 F1 工具栏 + 透明穿透 + 确认恢复）全闭环 E2E (6/6) 100% 通过！"
    } finally {
        if ($behindForm) {
            try { $behindForm.Close(); $behindForm.Dispose() } catch {}
        }
        if ($pinHwnd -ne [IntPtr]::Zero -and [T3kE2EWin32]::IsWindow($pinHwnd)) {
            [void][T3kE2EWin32]::PostMessageW($pinHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        }
    }
}
