# -----------------------------------------------------------------------------
# r7-clipboard-interactions.e2e.ps1 — 历史剪贴板全快捷键/靶窗粘贴闭环/置顶双击/Esc二段退出与白名单 #4/#5 实机 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-clipboard-interactions
# @t3k-e2e-session: r7-desktop
# @t3k-e2e-profile: r7-desktop
# @t3k-e2e-tier: release
# @t3k-e2e-order: 63
# @t3k-e2e-depends: t3k-app, t3k-clipboard, t3k-clipboard-ui-core, tools3000_gpui_host
# @t3k-e2e-paths: crates/t3k-clipboard, crates/t3k-clipboard-ui-core, crates/t3k-app/src/clipboard_win32.rs, crates/t3k-app/src/clipboard_ui_bridge, src/ui_gpui/gpui_host/src/views/clipboard, scripts/e2e/specs/r7-clipboard-interactions.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: 实机验证历史剪贴板按住 Alt 触发 Alt+1、按住 Shift 触发 Shift+Enter 精准落入靶窗、有搜索词 Esc 首次清词二次关窗、置顶态双击贴回靶窗且面板保持开启、右键菜单与白名单 #4 零分组入口
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $artDir = Get-T3kArtifactsDir -Session $Session -SubDir "r7"
    $VK_LMENU    = [uint16]0xA4
    $VK_LSHIFT   = [uint16]0xA0
    $VK_LCONTROL = [uint16]0xA2
    $VK_RETURN   = [uint16]0x0D
    $VK_ESCAPE   = [uint16]0x1B
    $VK_DOWN     = [uint16]0x28
    $VK_1        = [uint16]0x31
    $VK_A        = [uint16]0x41
    $VK_C        = [uint16]0x43
    $VK_F        = [uint16]0x46

    $targetForm = $null
    $targetBox  = $null

    function Set-ClipboardTextRetry {
        param([string]$Text)
        for ($r = 0; $r -lt 8; $r++) {
            try { [System.Windows.Forms.Clipboard]::SetText($Text); return } catch { Start-Sleep -Milliseconds 45 }
        }
        throw "[ERROR] 无法向系统剪贴板写入文本: $Text"
    }

    function Focus-TargetEditor {
        param($Form, $TextBox)
        $TextBox.Text = ""
        # 临时置顶确保靶窗压过任何第三方前置窗，通过真实物理点击合法转移 Windows 前景焦点后再取消置顶，
        # 避免剪贴板唤起后被靶窗遮挡，同时严格验证前景已真正落到靶窗而非其他宿主窗
        $Form.TopMost = $true
        $Form.BringToFront()
        $Form.Activate()
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 35
        $pt = $TextBox.PointToScreen([System.Drawing.Point]::new(40, 28))
        [T3kE2EWin32]::ClickScreen($pt.X, $pt.Y)
        [System.Windows.Forms.Application]::DoEvents()
        $TextBox.Focus() | Out-Null
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 45
        $Form.TopMost = $false
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 45
        $fgNow = [T3kE2EWin32]::GetForegroundWindow()
        if ($fgNow -ne $Form.Handle) {
            [void][T3kE2EWin32]::SetForegroundWindow($Form.Handle)
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 50
        }
    }

    function Wait-TargetTextEquals {
        param($TextBox, [string]$Expected, [int]$TimeoutMs = 2800)
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
            [System.Windows.Forms.Application]::DoEvents()
            if ($TextBox.Text.Trim() -eq $Expected) { return $true }
            Start-Sleep -Milliseconds 35
        }
        [System.Windows.Forms.Application]::DoEvents()
        return ($TextBox.Text.Trim() -eq $Expected)
    }

    try {
        # 构造受控 WinForms 编辑靶窗（居屏幕左上，避开右下偏置并稳定接收 Ctrl+V）
        $targetForm = New-Object System.Windows.Forms.Form
        $targetForm.Text = "T3K_ClipboardPasteTarget"
        $targetForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
        $targetForm.Bounds = [System.Drawing.Rectangle]::new(60, 60, 520, 260)
        $targetForm.BackColor = [System.Drawing.Color]::White
        $targetBox = New-Object System.Windows.Forms.TextBox
        $targetBox.Multiline = $true
        $targetBox.Dock = [System.Windows.Forms.DockStyle]::Fill
        $targetBox.Font = New-Object System.Drawing.Font("Consolas", 13)
        $targetForm.Controls.Add($targetBox)
        $targetForm.Show()
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 140

        # 写入 3 条可辨识且互不冲突的剪贴板记录：入栈后索引 0=GAMMA, 1=BETA, 2=ALPHA
        $itemAlpha = "T3K_CLIP_ALPHA_111"
        $itemBeta  = "T3K_CLIP_BETA_222"
        $itemGamma = "T3K_CLIP_GAMMA_333"
        foreach ($txt in @($itemAlpha, $itemBeta, $itemGamma)) {
            Set-ClipboardTextRetry -Text $txt
            Start-Sleep -Milliseconds 260
        }
        Start-Sleep -Milliseconds 260

        # 1. 按住 Alt 触发 Alt+1 瞬贴至受控靶窗（专门验证软释放 Alt 修饰键，绝不退化成 Alt+Ctrl+V 粘贴失败）
        Write-Host "[1/5] 验证按住 Alt 触发 Alt+1 瞬贴至受控编辑靶窗..."
        Focus-TargetEditor -Form $targetForm -TextBox $targetBox
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 6000
        Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[1/5] 唤起 Tools3000_ClipboardUi 失败"
        Start-Sleep -Milliseconds 280

        # 保持 Alt 按住 180ms 模拟用户按住 Alt 尚未完全松手
        [T3kE2EWin32]::SendKeyChordHoldMod($VK_LMENU, $VK_1, 180, $Session.MessageHwnd)
        $pasted1 = Wait-TargetTextEquals -TextBox $targetBox -Expected $itemGamma -TimeoutMs 3200
        Assert-T3kCondition -Condition $pasted1 -Message "[1/5] 按住 Alt 触发 Alt+1 未将 '$itemGamma' 精准落入靶窗！实际文本='$($targetBox.Text)'"
        Start-Sleep -Milliseconds 160
        Write-Host "[OK] Alt+1 (按住 Alt 态) 精准瞬贴落入靶窗: $itemGamma"

        # 2. Down 切换第 2 项 + 按住 Shift 触发 Shift+Enter 纯文本粘贴至受控靶窗
        Write-Host "[2/5] 验证 Down + 按住 Shift 触发 Shift+Enter 纯文本粘贴至受控靶窗..."
        Focus-TargetEditor -Form $targetForm -TextBox $targetBox
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[2/5] 二次唤起剪贴板失败"
        Start-Sleep -Milliseconds 260

        Send-T3kKeyChord -Key $VK_DOWN -Session $Session
        Start-Sleep -Milliseconds 120
        [T3kE2EWin32]::SendKeyChordHoldMod($VK_LSHIFT, $VK_RETURN, 160, $Session.MessageHwnd)
        $pasted2 = Wait-TargetTextEquals -TextBox $targetBox -Expected $itemBeta -TimeoutMs 3200
        Assert-T3kCondition -Condition $pasted2 -Message "[2/5] Down + 按住 Shift 触发 Shift+Enter 未将 '$itemBeta' 精准落入靶窗！实际文本='$($targetBox.Text)'"
        Start-Sleep -Milliseconds 160
        Write-Host "[OK] Down + Shift+Enter (按住 Shift 态) 精准纯文本粘贴: $itemBeta"

        # 3a. 未聚焦 PreserveFocus 态直接按 Ctrl+F 聚焦搜索框输入（零字符漏入后台靶窗）+ Esc 二段退出
        Write-Host "[3/6] 验证未聚焦态 Ctrl+F 直达搜索框、单次点击搜索框与 Esc 二段退出..."
        Focus-TargetEditor -Form $targetForm -TextBox $targetBox
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[3/6] 三次唤起剪贴板失败"
        Start-Sleep -Milliseconds 280

        # 不点击窗口，直接按 Ctrl+F：必须将焦点升至剪贴板搜索框而非漏给靶窗
        Send-T3kKeyChord -Modifiers @($VK_LCONTROL) -Key $VK_F -Session $Session
        Start-Sleep -Milliseconds 180
        [void][T3kE2EWin32]::TypeUnicodeString("BETA")
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 260
        Assert-T3kCondition -Condition ([string]::IsNullOrEmpty($targetBox.Text)) -Message "[3/6] 未聚焦态按 Ctrl+F 后输入字符漏入后台靶窗！targetBox='$($targetBox.Text)'"
        [void](Save-T3kWindowScreenshot -Hwnd $clipHwnd -OutPngPath (Join-Path $artDir "clipboard_unfocused_ctrl_f.png"))

        Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
        Start-Sleep -Milliseconds 240
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) -Message "[3/6] 未聚焦 Ctrl+F 过滤后首次按 Esc 直接关闭了剪贴板（应先清词保持可见）！"
        Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
        $hiddenAfterCtrlFEsc = $false
        for ($ei = 0; $ei -lt 30; $ei++) {
            if (-not [T3kE2EWin32]::IsWindowVisible($clipHwnd)) { $hiddenAfterCtrlFEsc = $true; break }
            Start-Sleep -Milliseconds 60
        }
        Assert-T3kCondition -Condition $hiddenAfterCtrlFEsc -Message "[3/6] 未聚焦 Ctrl+F 清词后二次按 Esc 剪贴板窗口未隐藏！"

        # 3b. 未聚焦 PreserveFocus 态直接「首次点击」搜索框立即获得输入焦点（严禁需要点两次）
        Focus-TargetEditor -Form $targetForm -TextBox $targetBox
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[3/6] 未聚焦首点测试唤起剪贴板失败"
        Start-Sleep -Milliseconds 280

        $cRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($clipHwnd, [ref]$cRc)
        $cw = $cRc.Right - $cRc.Left
        $ch = $cRc.Bottom - $cRc.Top
        $dpi = [T3kE2EWin32]::GetDpiForWindow($clipHwnd)
        if ($dpi -lt 96) { $dpi = 96 }
        $scale = [double]$dpi / 96.0

        # 仅点击 1 次顶栏中央搜索框（y = top + 28*scale，x = left + cw * 0.40），不点第二次直接输入
        $searchClickX = $cRc.Left + [int][Math]::Round($cw * 0.40)
        $searchClickY = $cRc.Top + [int][Math]::Round(28.0 * $scale)
        [T3kE2EWin32]::ClickScreen($searchClickX, $searchClickY)
        Start-Sleep -Milliseconds 180
        [void][T3kE2EWin32]::TypeUnicodeString("ALPHA")
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 280
        Assert-T3kCondition -Condition ([string]::IsNullOrEmpty($targetBox.Text)) -Message "[3/6] 未聚焦态首次点击搜索框未立即获焦，字符漏入后台靶窗！targetBox='$($targetBox.Text)'"
        [void](Save-T3kWindowScreenshot -Hwnd $clipHwnd -OutPngPath (Join-Path $artDir "clipboard_search_filtered.png"))

        # 第 1 次按 Esc：必须只清空搜索词，窗口保持可见！
        Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
        Start-Sleep -Milliseconds 240
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) -Message "[3/6] 有搜索词时首次按 Esc 直接关闭了剪贴板窗口（应先清空搜索词保持窗口可见）！"

        # 第 2 次按 Esc：搜索词已空，窗口应立即隐藏
        Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
        $hiddenAfterSecondEsc = $false
        for ($ei = 0; $ei -lt 30; $ei++) {
            if (-not [T3kE2EWin32]::IsWindowVisible($clipHwnd)) { $hiddenAfterSecondEsc = $true; break }
            Start-Sleep -Milliseconds 60
        }
        Assert-T3kCondition -Condition $hiddenAfterSecondEsc -Message "[3/6] 清空搜索词后二次按 Esc 剪贴板窗口未隐藏！"
        Write-Host "[OK] 未聚焦 Ctrl+F + 首次点击搜索框即时获焦 + Esc 二段退出验证通过"

        # 4. 置顶锁定态：双击卡片贴回受控靶窗，且剪贴板面板保持开启不隐藏 + 右键菜单截图
        Write-Host "[4/5] 验证置顶锁定态双击卡片贴回靶窗且面板保持开启，并检验右键菜单..."
        Focus-TargetEditor -Form $targetForm -TextBox $targetBox
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[4/5] 四次唤起剪贴板失败"
        Start-Sleep -Milliseconds 280
        [void][T3kE2EWin32]::GetWindowRect($clipHwnd, [ref]$cRc)

        # 右侧控制簇从右向左依次为：[close] [maximize] [pin] (btn_sz = 28*scale, gap = 3*scale, pad_x = 12*scale)
        $btnSz = [Math]::Round(28.0 * $scale)
        $btnGap = 3.0 * $scale
        $padX = 12.0 * $scale
        $pinBtnX = [int][Math]::Round($cRc.Right - $padX - (2.5 * $btnSz) - (2.0 * $btnGap))
        $pinBtnY = [int][Math]::Round($cRc.Top + 8.0 + 20.0 * $scale)
        [T3kE2EWin32]::ClickScreen($pinBtnX, $pinBtnY)
        Start-Sleep -Milliseconds 220
        [void](Save-T3kWindowScreenshot -Hwnd $clipHwnd -OutPngPath (Join-Path $artDir "clipboard_pinned_open.png"))

        # 先重新把焦点放回靶窗，验证置顶态点击外部不自动隐藏！
        Focus-TargetEditor -Form $targetForm -TextBox $targetBox
        Start-Sleep -Milliseconds 240
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) -Message "[4/5] 开启置顶锁定后点击外部靶窗，剪贴板窗口被错误隐藏！"

        # 双击剪贴板列表第一项卡片（左侧列表区 x = left + 140*scale, y = top + 128*scale）
        $firstCardX = $cRc.Left + [int][Math]::Round(140.0 * $scale)
        $firstCardY = $cRc.Top + [int][Math]::Round(128.0 * $scale)
        [T3kE2EWin32]::DoubleClickScreen($firstCardX, $firstCardY)
        $pastedPinned = Wait-TargetTextEquals -TextBox $targetBox -Expected $itemGamma -TimeoutMs 3200
        Assert-T3kCondition -Condition $pastedPinned -Message "[4/5] 置顶态双击列表首条卡片未能将 '$itemGamma' 贴回靶窗！实际文本='$($targetBox.Text)'"
        Start-Sleep -Milliseconds 220
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) -Message "[4/5] 置顶态双击粘贴完成后剪贴板窗口被错误隐藏（应保持开启）！"

        # 右键点击首条卡片唤起右键菜单并截取全窗口高清验收图
        [T3kE2EWin32]::RightClickScreen($firstCardX, $firstCardY)
        Start-Sleep -Milliseconds 240
        [void](Save-T3kWindowScreenshot -Hwnd $clipHwnd -OutPngPath (Join-Path $artDir "clipboard_context_menu.png"))
        Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
        Start-Sleep -Milliseconds 120

        # 4b. 置顶失焦态下直接「首次点击」右侧只读预览文本框 -> Ctrl+A + Ctrl+C 必须立刻命中正文（非靶窗）
        Focus-TargetEditor -Form $targetForm -TextBox $targetBox
        $targetBox.Text = "SENTINEL_TARGET_TEXT"
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 120
        $detailViewerX = $cRc.Left + [int][Math]::Round($cw * 0.72)
        $detailViewerY = $cRc.Top + [int][Math]::Round(180.0 * $scale)
        [T3kE2EWin32]::ClickScreen($detailViewerX, $detailViewerY)
        Start-Sleep -Milliseconds 180
        Send-T3kKeyChord -Modifiers @($VK_LCONTROL) -Key $VK_A -Session $Session
        Start-Sleep -Milliseconds 80
        Send-T3kKeyChord -Modifiers @($VK_LCONTROL) -Key $VK_C -Session $Session
        Start-Sleep -Milliseconds 180
        $copiedDetail = ""
        for ($r = 0; $r -lt 6; $r++) {
            try { $copiedDetail = [System.Windows.Forms.Clipboard]::GetText(); break } catch { Start-Sleep -Milliseconds 40 }
        }
        Assert-T3kCondition -Condition ($copiedDetail.Trim() -ne "SENTINEL_TARGET_TEXT" -and $copiedDetail.Contains($itemGamma)) -Message "[4/6] 未聚焦态首次点击右侧只读文本框后 Ctrl+A/Ctrl+C 未命中剪贴板正文！实际='$copiedDetail'"
        Write-Host "[OK] 未聚焦态首次点击右侧只读正文框即时获焦与全选复制通过"

        # 取消置顶锁定 -> 点击外部靶窗验证失焦自动隐藏恢复
        [T3kE2EWin32]::ClickScreen($pinBtnX, $pinBtnY)
        Start-Sleep -Milliseconds 200
        Focus-TargetEditor -Form $targetForm -TextBox $targetBox
        $autoHid = $false
        for ($hi = 0; $hi -lt 30; $hi++) {
            if (-not [T3kE2EWin32]::IsWindowVisible($clipHwnd)) { $autoHid = $true; break }
            Start-Sleep -Milliseconds 60
        }
        Assert-T3kCondition -Condition $autoHid -Message "[4/5] 取消置顶锁定后点击外部窗口未能触发失焦自动隐藏！"
        Write-Host "[OK] 置顶态双击贴回靶窗不关窗 + 右键菜单 + 取消置顶失焦自动隐藏全部通过"

        # 5. 白名单 #4 防回归源码/运行契约断言：确认视图生产代码段（#[cfg(test)] 之前）已彻底清除分组入口
        Write-Host "[5/5] 校验白名单 #4 零分组入口契约与宿主健康度..."
        $clipViewDir = Join-Path $Session.ProjectRoot "src\ui_gpui\gpui_host\src\views\clipboard"
        $forbiddenGroupIds = @("clip-filter-new-group", "clip-detail-group-pill", "ctx-group")
        foreach ($rsFile in (Get-ChildItem -LiteralPath $clipViewDir -Filter "*.rs" -File)) {
            $rawSrc = Get-Content -LiteralPath $rsFile.FullName -Raw
            $testIdx = $rawSrc.IndexOf("#[cfg(test)]")
            $prodSrc = if ($testIdx -ge 0) { $rawSrc.Substring(0, $testIdx) } else { $rawSrc }
            foreach ($fid in $forbiddenGroupIds) {
                Assert-T3kCondition -Condition (-not $prodSrc.Contains($fid)) -Message "[5/5] 违反白名单 #4：在剪贴板视图生产源码 $($rsFile.Name) 中检测到已禁用分组入口 '$fid'！"
            }
        }
        Assert-T3kCondition -Condition (Test-T3kHostHealthy -Session $Session) -Message "[5/5] 剪贴板交互 E2E 后宿主不健康"
        Write-Host "[OK] 历史剪贴板全交互手感与白名单 #4 全部通过！"
    } finally {
        if ($targetForm) {
            try { $targetForm.Close(); $targetForm.Dispose() } catch {}
        }
    }
}
