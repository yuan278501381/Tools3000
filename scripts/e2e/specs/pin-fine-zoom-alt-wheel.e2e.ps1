# -----------------------------------------------------------------------------
# pin-fine-zoom-alt-wheel.e2e.ps1 — 贴图非焦点悬停 Alt+滚轮 1% 精细缩放实机 E2E (#393)
# -----------------------------------------------------------------------------
# @t3k-e2e-id: pin-fine-zoom-alt-wheel
# @t3k-e2e-session: capture-studio
# @t3k-e2e-profile: capture-studio
# @t3k-e2e-tier: release
# @t3k-e2e-order: 43
# @t3k-e2e-depends: Tools3000, Tools3000Core, Plugin_Capture
# @t3k-e2e-paths: src/capture/pin/PinZoomPolicy.h, src/capture/pin/PinWindowZoom.cpp, src/capture/pin/PinZoomStage.h, src/capture/pin/PinWindow.h, src/capture/pin/PinWindow.cpp, src/capture/pin/PinWindowInput.cpp, src/capture/pin/PinWindowRender.cpp, src/capture/pin/PinSessionStore.h, src/capture/pin/PinSessionStore.cpp, src/window_kit/src/main.rs, scripts/e2e/specs/pin-fine-zoom-alt-wheel.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: 贴图跨进程非焦点悬停 Alt+滚轮 1% 原地直通微调、零抢焦、零菜单激活与常规 10% 粗缩放全闭环实机 E2E
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $targetPid = [uint32]$Session.RootPid
    $extForm = $null
    $altHeldByTest = $false
    $pinHwnd = [IntPtr]::Zero
    $logOffset = (Read-T3kLogText -Session $Session).Length

    try {
        Write-Host "[1/5] 触发截图并生成 400x300 置顶贴图窗口..."
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Screenshot")
        $overlay = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($overlay -ne [IntPtr]::Zero) -Message "截图覆盖层未出现。"
        Start-Sleep -Milliseconds 150
        Send-T3kMouseDrag -Hwnd $overlay -X1 220 -Y1 180 -X2 620 -Y2 480 -Steps 10
        [void][T3kE2EWin32]::SendMessageW($overlay, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]12, [IntPtr]::Zero)

        $pinHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($pinHwnd -ne [IntPtr]::Zero) -Message "贴图窗口 Tools3000_PinWindow 未出现。"
        Start-Sleep -Milliseconds 180

        $rc0 = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$rc0)
        $w0 = $rc0.Right - $rc0.Left
        $h0 = $rc0.Bottom - $rc0.Top
        Write-Host "[OK] 贴图初始几何: ($($rc0.Left), $($rc0.Top)) ${w0}x${h0}"
        Assert-T3kCondition -Condition ($w0 -ge 250 -and $h0 -ge 180) -Message "贴图初始尺寸异常过小: ${w0}x${h0}"

        Write-Host "[2/5] 创建外部跨进程前台窗（带菜单栏）并抢占焦点，使贴图严格处于非焦点状态..."
        $extForm = New-Object System.Windows.Forms.Form
        $extForm.Text = "Tools3000 FineZoom External Focus Host"
        $extForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
        $extForm.Location = New-Object System.Drawing.Point(([Math]::Max(20, $rc0.Right + 40)), 140)
        $extForm.Size = New-Object System.Drawing.Size(360, 240)
        $menuStrip = New-Object System.Windows.Forms.MenuStrip
        $fileMenu = New-Object System.Windows.Forms.ToolStripMenuItem("&File")
        $menuState = @{ Activated = $false }
        $menuStrip.add_MenuActivate({ $menuState.Activated = $true }.GetNewClosure())
        [void]$menuStrip.Items.Add($fileMenu)
        $extForm.MainMenuStrip = $menuStrip
        $extForm.Controls.Add($menuStrip)
        $extBox = New-Object System.Windows.Forms.TextBox
        $extBox.Location = New-Object System.Drawing.Point(16, 48)
        $extBox.Size = New-Object System.Drawing.Size(260, 28)
        $extForm.Controls.Add($extBox)

        # 突破 Node spawn(windowsHide: true) 注入的一次性 STARTF_USESHOWWINDOW = SW_HIDE
        $extForm.TopMost = $true
        $extForm.Show()
        [void][T3kE2EWin32]::ShowWindow($extForm.Handle, 5)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 80

        $fgBefore = [IntPtr]::Zero
        for ($attempt = 1; $attempt -le 4; $attempt++) {
            $extForm.TopMost = $true
            [void][T3kE2EWin32]::ShowWindow($extForm.Handle, 5)
            [void][T3kE2EWin32]::BringWindowToTop($extForm.Handle)
            [System.Windows.Forms.Application]::DoEvents()
            $rcExt = New-Object T3kE2EWin32+RECT
            [void][T3kE2EWin32]::GetWindowRect($extForm.Handle, [ref]$rcExt)
            $clickX = [int](($rcExt.Left + $rcExt.Right) / 2)
            $clickY = [int](($rcExt.Top + $rcExt.Bottom) / 2)
            [void][T3kE2EWin32]::SetForegroundWindow($extForm.Handle)
            [T3kE2EWin32]::ClickScreen($clickX, $clickY)
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 100
            $fgBefore = [T3kE2EWin32]::GetForegroundWindow()
            if ($fgBefore -eq $extForm.Handle) { break }
        }
        $extForm.TopMost = $false
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 60
        $fgBefore = [T3kE2EWin32]::GetForegroundWindow()
        Assert-T3kCondition -Condition ($fgBefore -eq $extForm.Handle) -Message "外部测试窗口未能成为前台焦点窗 (fg=$fgBefore, ext=$($extForm.Handle))。"
        Write-Host "[OK] 外部前台窗已获焦: hwnd=$($extForm.Handle)，贴图严格非焦点"

        Write-Host "[3/5] 悬停非焦点贴图执行 3 格真实 Alt+滚轮向上 (+1% x 3)..."
        $cx = [int](($rc0.Left + $rc0.Right) / 2)
        $cy = [int](($rc0.Top + $rc0.Bottom) / 2)
        [void][T3kE2EWin32]::SetCursorPos($cx, $cy)
        Start-Sleep -Milliseconds 90
        [System.Windows.Forms.Application]::DoEvents()

        [T3kE2EWin32]::SetVirtualKeyState(0xA4, 0x38, $true)
        $altHeldByTest = $true
        Start-Sleep -Milliseconds 45
        $stageSeenDuringFine = $false
        for ($step = 1; $step -le 3; $step++) {
            $t0 = (Get-Date).ToString("HH:mm:ss.fff")
            $altBefore = ([T3kE2EWin32]::GetAsyncKeyState(0x12) -band 0x8000) -ne 0
            [T3kE2EWin32]::SendMouseWheel(120)
            Start-Sleep -Milliseconds 70
            [System.Windows.Forms.Application]::DoEvents()
            $rcStep = New-Object T3kE2EWin32+RECT
            [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$rcStep)
            Write-Host "[STEP $step @ $t0] alt=$altBefore size=$($rcStep.Right - $rcStep.Left)x$($rcStep.Bottom - $rcStep.Top) fg=$([T3kE2EWin32]::GetForegroundWindow())"
            $st = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_PinZoomStage", $targetPid, $true)
            if ($st -ne [IntPtr]::Zero) { $stageSeenDuringFine = $true }
        }
        [T3kE2EWin32]::SetVirtualKeyState(0xA4, 0x38, $false)
        $altHeldByTest = $false
        Start-Sleep -Milliseconds 120
        [System.Windows.Forms.Application]::DoEvents()

        $rcFineUp = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$rcFineUp)
        $wFineUp = $rcFineUp.Right - $rcFineUp.Left
        $hFineUp = $rcFineUp.Bottom - $rcFineUp.Top
        $expectedW3 = [int][Math]::Round($w0 * 1.03)
        $fgAfterFine = [T3kE2EWin32]::GetForegroundWindow()
        $inMenuMode = [T3kE2EWin32]::HasActiveMenuOwner($extForm.Handle)

        Write-Host "[INFO] Alt+滚轮x3 后几何: ${wFineUp}x${hFineUp} (期望约 ${expectedW3}px, 10%错误步长将是 $([int][Math]::Round($w0 * 1.331))px)"
        if ([Math]::Abs($wFineUp - $expectedW3) -gt 3) {
            $diagLines = (Read-T3kLogText -Session $Session) -split "`r?`n" | Where-Object { $_ -match '\[PinZoom\]|PinWindow|wheel|MouseWheel' } | Select-Object -Last 20
            Write-Host "[DIAG] 相关日志:"
            $diagLines | ForEach-Object { Write-Host "  $_" }
            throw "[FAIL] 非焦点悬停 Alt+滚轮 3 格未按 1% 精细缩放！初始=${w0}px, 实测=${wFineUp}px, 期望=${expectedW3}px"
        }
        Assert-T3kCondition -Condition (-not $stageSeenDuringFine) -Message "1% 精细微调误启动了全屏硬件舞台 Tools3000_PinZoomStage（未走零闪烁直通路径）！"
        $fgAfterCls = [T3kE2EWin32]::GetClassNameSafe($fgAfterFine)
        Assert-T3kCondition -Condition ($fgAfterFine -eq $extForm.Handle) -Message "悬停贴图 Alt+滚轮抢夺了外部前台窗焦点！(fg=$fgAfterFine($fgAfterCls), expected=$($extForm.Handle))"
        Assert-T3kCondition -Condition (-not ($inMenuMode -or $menuState.Activated)) -Message "松开 Alt 后外部前台窗误触发了菜单栏激活！(inMenuMode=$inMenuMode, menuActivated=$($menuState.Activated))"
        Write-Host "[OK] 1% 直通微调、零舞台闪烁、零抢焦、零菜单激活全部通过！"

        Write-Host "[4/5] 悬停非焦点贴图执行 3 格 Alt+滚轮向下复位，随后验证普通滚轮 +10% 粗缩放且零抢焦..."
        [T3kE2EWin32]::SetVirtualKeyState(0xA4, 0x38, $true)
        $altHeldByTest = $true
        Start-Sleep -Milliseconds 40
        for ($step = 1; $step -le 3; $step++) {
            [T3kE2EWin32]::SendMouseWheel(-120)
            Start-Sleep -Milliseconds 55
            [System.Windows.Forms.Application]::DoEvents()
        }
        [T3kE2EWin32]::SetVirtualKeyState(0xA4, 0x38, $false)
        $altHeldByTest = $false
        Start-Sleep -Milliseconds 120
        [System.Windows.Forms.Application]::DoEvents()

        $rcBack = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$rcBack)
        $wBack = $rcBack.Right - $rcBack.Left
        Assert-T3kCondition -Condition ([Math]::Abs($wBack - $w0) -le 2) -Message "Alt+滚轮 向下 3 格未能精准回归初始尺寸！实测=${wBack}px, 期望=${w0}px"

        # 普通滚轮（不按 Alt）：应走 ~10% 粗缩放，且依然不抢夺外部前台窗焦点
        [T3kE2EWin32]::SendMouseWheel(120)
        Start-Sleep -Milliseconds 320
        [System.Windows.Forms.Application]::DoEvents()

        $rcCoarse = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$rcCoarse)
        $wCoarse = $rcCoarse.Right - $rcCoarse.Left
        $expectedCoarseW = [int][Math]::Round($w0 * 1.10)
        $fgAfterCoarse = [T3kE2EWin32]::GetForegroundWindow()
        Write-Host "[INFO] 普通滚轮 +1 格后几何: ${wCoarse}x$($rcCoarse.Bottom - $rcCoarse.Top) (期望约 ${expectedCoarseW}px)"
        Assert-T3kCondition -Condition ([Math]::Abs($wCoarse - $expectedCoarseW) -le 6) -Message "普通滚轮 +1 格未按 10% 粗缩放！实测=${wCoarse}px, 期望=${expectedCoarseW}px"
        Assert-T3kCondition -Condition ($fgAfterCoarse -eq $extForm.Handle) -Message "普通悬停滚轮抢夺了外部前台窗焦点！(fg=$fgAfterCoarse, expected=$($extForm.Handle))"
        Write-Host "[OK] 向下精确归位与普通 +10% 零抢焦缩放全部通过！"

        Write-Host "[5/5] 校验 [PinZoom] 诊断日志遥测链路..."
        Start-Sleep -Milliseconds 100
        $fullLog = Read-T3kLogText -Session $Session
        $logSlice = if ($fullLog.Length -gt $logOffset) { $fullLog.Substring($logOffset) } else { $fullLog }
        Assert-T3kCondition -Condition ($logSlice -match '\[PinZoom\] wheel .*fine=true path=direct .*fgPreserved=true') -Message "日志中未发现预期的 [PinZoom] fine=true path=direct fgPreserved=true 记录！"
        Assert-T3kCondition -Condition ($logSlice -match '\[PinZoom\] wheel .*fine=false path=stage .*fgPreserved=true') -Message "日志中未发现预期的 [PinZoom] fine=false path=stage fgPreserved=true 记录！"
        Write-Host "[OK] [PinZoom] 遥测日志校验通过！全量 5/5 实机闭环验收通过！"
    } finally {
        if ($altHeldByTest) {
            try { [T3kE2EWin32]::SetVirtualKeyState(0xA4, 0x38, $false) } catch {}
        }
        if ($extForm) {
            try { $extForm.Close(); $extForm.Dispose() } catch {}
        }
        if ($pinHwnd -ne [IntPtr]::Zero -and [T3kE2EWin32]::IsWindow($pinHwnd)) {
            [void][T3kE2EWin32]::PostMessageW($pinHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        }
    }
}
