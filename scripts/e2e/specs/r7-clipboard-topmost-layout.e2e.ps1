# -----------------------------------------------------------------------------
# r7-clipboard-topmost-layout.e2e.ps1 — R2+R7 历史剪贴板置顶防遮挡、遮挡态复按重举、10次高频稳定性与首帧布局 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-clipboard-topmost-layout
# @t3k-e2e-session: r7-desktop
# @t3k-e2e-profile: r7-desktop
# @t3k-e2e-tier: release
# @t3k-e2e-order: 62
# @t3k-e2e-depends: t3k-app, t3k-clipboard, tools3000_gpui_host, t3k-overlay-host
# @t3k-e2e-paths: crates/t3k-clipboard, crates/t3k-app/src/clipboard_ui_bridge, crates/t3k-app/src/runtime_inbound, src/ui_gpui/gpui_host/src/views/clipboard, scripts/e2e/specs/r7-clipboard-topmost-layout.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: R7 域5：验证历史剪贴板在前置窗口遮挡下稳定置前、遮挡态复按热键重举而非隐藏、10次连按稳定唤起、首次冷开顶栏布局截图取证
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $procId = [uint32]$Session.RootPid
    $artDir = Get-T3kArtifactsDir -Session $Session -SubDir "r7"
    $coverForm = $null

    try {
        # 构造全屏覆盖的前置干扰窗（非 TopMost 普通应用窗口模拟浏览器/编辑器），确保任意光标位置下均覆盖剪贴板弹窗区域
        $coverForm = New-Object System.Windows.Forms.Form
        $coverForm.Text = "T3K_CoverApp_Foreground"
        $coverForm.WindowState = [System.Windows.Forms.FormWindowState]::Maximized
        $coverForm.BackColor = [System.Drawing.Color]::FromArgb(36, 44, 58)
        $coverForm.Show()
        [void][T3kE2EWin32]::SetForegroundWindow($coverForm.Handle)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 120

        # 先向剪贴板写入几条有意义的文本与图像，确保列表非空
        for ($n = 1; $n -le 3; $n++) {
            for ($r = 0; $r -lt 5; $r++) {
                try { [System.Windows.Forms.Clipboard]::SetText("Tools3000 R2 Clipboard Item #$n"); break } catch { Start-Sleep -Milliseconds 40 }
            }
            Start-Sleep -Milliseconds 120
        }

        # 1. 首次冷开唤起（前置窗居前覆盖情况下）
        Write-Host "[1/4] 前置窗口覆盖下首次冷开历史剪贴板..."
        [void][T3kE2EWin32]::SetForegroundWindow($coverForm.Handle)
        Start-Sleep -Milliseconds 80

        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 6000
        Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[1/4] 首次触发 Toggle Clipboard 后未出现 Tools3000_ClipboardUi"
        Start-Sleep -Milliseconds 350

        $aboveCover = [T3kE2EWin32]::IsWindowAboveInZOrder($clipHwnd, $coverForm.Handle)
        Assert-T3kCondition -Condition $aboveCover -Message "[1/4] 历史剪贴板首次唤起后被前置窗口遮挡 (IsWindowAboveInZOrder=false)！"

        $clipRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($clipHwnd, [ref]$clipRc)
        $cw = $clipRc.Right - $clipRc.Left
        $ch = $clipRc.Bottom - $clipRc.Top
        Assert-T3kCondition -Condition ($cw -ge 340 -and $ch -ge 360) -Message "[1/4] 历史剪贴板首帧尺寸异常: ${cw}x${ch}"

        # 在未点击窗口的情况下直接截取首次冷开画面，供核验顶栏搜索框与右侧按钮排布
        [void](Save-T3kWindowScreenshot -Hwnd $clipHwnd -OutPngPath (Join-Path $artDir "clipboard_first_open.png"))
        Write-Host "[OK] 首次冷开置前 (${cw}x${ch}, Z-Order Above Cover=True) 与截图落盘完成"

        # 2. 模拟剪贴板可见但被置顶遮挡窗真正覆盖时，再次按热键应重新前置而非隐藏
        Write-Host "[2/4] 验证剪贴板被置顶窗遮挡时再次按热键重举置前..."
        $coverForm.TopMost = $true
        [void][T3kE2EWin32]::SetForegroundWindow($coverForm.Handle)
        [void][T3kE2EWin32]::BringWindowToTop($coverForm.Handle)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 180

        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        Start-Sleep -Milliseconds 300
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) -Message "[2/4] 剪贴板被遮挡时复按热键被错误隐藏（应重新激活置前）！"
        $reRaised = [T3kE2EWin32]::IsWindowAboveInZOrder($clipHwnd, $coverForm.Handle)
        Assert-T3kCondition -Condition $reRaised -Message "[2/4] 剪贴板复按热键后未能重举至置顶遮挡窗口之上！"
        $coverForm.TopMost = $false
        Write-Host "[OK] 遮挡态 Toggle 正确重举置前"

        # 3. 前台聚焦态下再次按热键正常收起，随后进行连续 10 次唤起/收起高频稳定性压测
        Write-Host "[3/4] 连续 10 次交替唤起历史剪贴板稳定性压测..."
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        Start-Sleep -Milliseconds 220

        $successOpens = 0
        for ($iter = 1; $iter -le 10; $iter++) {
            [void][T3kE2EWin32]::SetForegroundWindow($coverForm.Handle)
            Start-Sleep -Milliseconds 50
            [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
            $hOpen = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 2500
            if ($hOpen -ne [IntPtr]::Zero -and [T3kE2EWin32]::IsWindowVisible($hOpen)) {
                $successOpens++
                if ($iter -eq 1) {
                    [void](Save-T3kWindowScreenshot -Hwnd $hOpen -OutPngPath (Join-Path $artDir "clipboard_over_app.png"))
                }
            }
            Start-Sleep -Milliseconds 90
            # 收起用于下一轮冷/热复按测试
            if ($hOpen -ne [IntPtr]::Zero) {
                [void][T3kE2EWin32]::PostMessageW($hOpen, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
                Start-Sleep -Milliseconds 120
            }
        }
        Assert-T3kCondition -Condition ($successOpens -eq 10) -Message "[3/4] 历史剪贴板 10 次连续唤起仅成功 ${successOpens}/10 次（存在间歇性唤起失败）！"
        Write-Host "[OK] 历史剪贴板 10/10 连续唤起稳定通过"

        # 4. 若触发或已存在 ClipboardHoverPreviewWnd，断言其亲和性为 WDA_NONE (0)
        Write-Host "[4/4] 校验剪贴板悬停富预览亲和性与健康度..."
        $hoverHwnd = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_ClipboardHoverPreviewWnd", $procId, $false)
        if ($hoverHwnd -ne [IntPtr]::Zero) {
            $hAff = Get-T3kWindowDisplayAffinity -Hwnd $hoverHwnd
            Assert-T3kCondition -Condition ($hAff -eq 0) -Message "[4/4] ClipboardHoverPreviewWnd DisplayAffinity 应为 WDA_NONE(0)，实际=$hAff"
        }
        Assert-T3kCondition -Condition (Test-T3kHostHealthy -Session $Session) -Message "[4/4] 剪贴板测试后宿主异常"
        Write-Host "[OK] R7 域5 (历史剪贴板 TopMost + 遮挡重举 + 10/10 稳定性 + 首帧布局) 全部通过！"
    } finally {
        if ($coverForm) {
            try { $coverForm.Close(); $coverForm.Dispose() } catch {}
        }
    }
}
