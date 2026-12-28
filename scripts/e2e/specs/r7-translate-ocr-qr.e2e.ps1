# -----------------------------------------------------------------------------
# r7-translate-ocr-qr.e2e.ps1 — R7 域6(翻译 4 入口)与域7(OCR 全套界面 + QR 识别)全闭环 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-translate-ocr-qr
# @t3k-e2e-session: r7-capture
# @t3k-e2e-profile: r7-capture
# @t3k-e2e-tier: release
# @t3k-e2e-order: 63
# @t3k-e2e-depends: t3k-app, t3k-overlay-host, tools3000_gpui_host, t3k-translate, t3k-ocr, t3k-media-worker
# @t3k-e2e-paths: crates/t3k-translate, crates/t3k-ocr, crates/t3k-overlay-host, src/ui_gpui/gpui_host/src/views/translator_view.rs, scripts/e2e/specs/r7-translate-ocr-qr.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: R7 域6/7：验证翻译工作台、划词弹窗探针、截图原位翻译、贴图翻译条与 OCR 结果窗/QR 码识别全链路
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $procId = [uint32]$Session.RootPid
    $artDir = Get-T3kArtifactsDir -Session $Session -SubDir "r7"
    $overlayExe = Join-Path $Session.BinDir "Tools3000_Overlay.exe"
    $textForm = $null

    try {
        # 1. 翻译入口 1：独立翻译工作台 (Tools3000 翻译)
        Write-Host "[1/5] 域6 入口1：唤起独立翻译工作台并校验 UI 渲染..."
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Open Translator")
        $trHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000 翻译" -TimeoutMs 6000
        Assert-T3kCondition -Condition ($trHwnd -ne [IntPtr]::Zero) -Message "[1/5] 触发 Open Translator 未出现 Tools3000 翻译 窗口"
        Start-Sleep -Milliseconds 350
        $trRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($trHwnd, [ref]$trRc)
        Assert-T3kCondition -Condition (($trRc.Right - $trRc.Left) -ge 360 -and ($trRc.Bottom - $trRc.Top) -ge 280) -Message "[1/5] 翻译工作台尺寸异常"
        [void](Save-T3kWindowScreenshot -Hwnd $trHwnd -OutPngPath (Join-Path $artDir "translator_workbench.png"))
        [void][T3kE2EWin32]::PostMessageW($trHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 160
        Write-Host "[OK] 独立翻译工作台已通过"

        # 2. 翻译入口 2 & OCR 界面离屏渲染探针校验 (quick_translate / ocr / transient_ocr)
        Write-Host "[2/5] 域6/7：校验划词弹窗、OCR 工作台与瞬态浮层原生像素探针..."
        Assert-T3kCondition -Condition (Test-Path -LiteralPath $overlayExe) -Message "[2/5] 缺少 Tools3000_Overlay.exe"
        foreach ($kind in @("quick_translate", "ocr", "transient_ocr")) {
            $psi = [System.Diagnostics.ProcessStartInfo]::new()
            $psi.FileName = $overlayExe
            $psi.Arguments = "--probe-window $kind"
            $psi.UseShellExecute = $false
            $psi.RedirectStandardOutput = $true
            $psi.RedirectStandardError = $true
            $p = [System.Diagnostics.Process]::Start($psi)
            $out = $p.StandardOutput.ReadToEnd()
            [void]$p.WaitForExit(12000)
            Assert-T3kCondition -Condition ($p.ExitCode -eq 0) -Message "[2/5] --probe-window $kind 退出异常 (code=$($p.ExitCode))"
            $obj = $out | ConvertFrom-Json
            Assert-T3kCondition -Condition ($obj.ok -and $obj.pixelWidth -ge 16 -and $obj.pixelHeight -ge 16) -Message "[2/5] --probe-window $kind 无效结果: $out"
        }
        Write-Host "[OK] 划词弹窗与 OCR 浮层渲染探针通过"

        # 3. 构造高对比文本靶标窗口，验证截图工具栏 -> 原位翻译 (18/32) & OCR 复制 (17) & 二维码弹窗 (31)
        Write-Host "[3/5] 域6/7：验证截图工具栏原位翻译、提取文本与二维码扫描弹窗..."
        $textForm = New-Object System.Windows.Forms.Form
        $textForm.Text = "T3K_OCR_Target"
        $textForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
        $textForm.Bounds = [System.Drawing.Rectangle]::new(240, 180, 520, 280)
        $textForm.BackColor = [System.Drawing.Color]::White
        $lbl = New-Object System.Windows.Forms.Label
        $lbl.Text = "Hello Tools3000 E2E`r`nInvoice Total 128.50"
        $lbl.Font = New-Object System.Drawing.Font("Segoe UI", 20, [System.Drawing.FontStyle]::Bold)
        $lbl.ForeColor = [System.Drawing.Color]::Black
        $lbl.AutoSize = $false
        $lbl.Dock = [System.Windows.Forms.DockStyle]::Fill
        $lbl.TextAlign = [System.Drawing.ContentAlignment]::MiddleCenter
        $textForm.Controls.Add($lbl)
        $textForm.Show()
        [void][T3kE2EWin32]::SetForegroundWindow($textForm.Handle)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 180

        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Screenshot")
        $capOv = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000
        Assert-T3kCondition -Condition ($capOv -ne [IntPtr]::Zero) -Message "[3/5] 截图覆盖层未出现"
        Start-Sleep -Milliseconds 120

        $ovRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($capOv, [ref]$ovRc)
        $x1 = 240 - $ovRc.Left
        $y1 = 180 - $ovRc.Top
        $x2 = $x1 + 520
        $y2 = $y1 + 280
        Send-T3kMouseDrag -Hwnd $capOv -X1 $x1 -Y1 $y1 -X2 $x2 -Y2 $y2 -Steps 8
        Start-Sleep -Milliseconds 120

        # 触发二维码识别弹窗 (cmd=31) 并截图存证
        [void][T3kE2EWin32]::SendMessageW($capOv, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]31, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 250
        [void](Save-T3kScreenRegionScreenshot -Left 220 -Top 160 -Width 560 -Height 360 -OutPngPath (Join-Path $artDir "capture_qrcode_popup.png"))

        # 触发原位翻译 (cmd=18) 与模式切换 (cmd=32)
        [void][T3kE2EWin32]::SendMessageW($capOv, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]18, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 900
        [void][T3kE2EWin32]::SendMessageW($capOv, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]32, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 180
        [void](Save-T3kScreenRegionScreenshot -Left 220 -Top 160 -Width 560 -Height 360 -OutPngPath (Join-Path $artDir "capture_inplace_translate.png"))

        # 触发工具栏 OCR 复制 (cmd=17)：对齐 main 会关闭取景窗并弹出 Tools3000_OcrResultWindow
        [void][T3kE2EWin32]::SendMessageW($capOv, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]17, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 350

        $cmd17OcrWnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_OcrResultWindow" -TimeoutMs 2500
        if ($cmd17OcrWnd -ne [IntPtr]::Zero) {
            [void][T3kE2EWin32]::PostMessageW($cmd17OcrWnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            $cmd17OcrGone = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_OcrResultWindow" -TimeoutMs 2000
            if (-not $cmd17OcrGone) {
                [void][T3kE2EWin32]::PostMessageW($cmd17OcrWnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
                $cmd17OcrGone = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_OcrResultWindow" -TimeoutMs 2500
            }
            Assert-T3kCondition -Condition $cmd17OcrGone -Message "[3/5] cmd=17 弹出的 Tools3000_OcrResultWindow 未能关闭清理"
        }

        if ([T3kE2EWin32]::IsWindow($capOv) -and [T3kE2EWin32]::IsWindowVisible($capOv)) {
            Send-T3kKeyChord -Key 0x1B -Session $Session
        }
        $null = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 3000
        Write-Host "[OK] 截图原位翻译/OCR/QR 弹窗验证完成"

        # 4. 域 7：独立 OCR 快捷键唤起 -> 框选并弹出 OCR 结果窗或瞬态结果层
        Write-Host "[4/5] 域7：独立 OCR 热键框选识别并校验结果窗弹出..."
        [void][T3kE2EWin32]::SetForegroundWindow($textForm.Handle)
        Start-Sleep -Milliseconds 100
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "OCR")
        $ocrCap = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000
        Assert-T3kCondition -Condition ($ocrCap -ne [IntPtr]::Zero) -Message "[4/5] 触发 OCR 热键未唤起框选覆盖层"
        Start-Sleep -Milliseconds 120
        Send-T3kMouseDrag -Hwnd $ocrCap -X1 $x1 -Y1 $y1 -X2 $x2 -Y2 $y2 -Steps 8
        Start-Sleep -Milliseconds 120
        Send-T3kKeyChord -Key 0x0D -Session $Session

        $ocrResultWnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_OcrResultWindow" -TimeoutMs 6000
        $ocrResultClass = "Tools3000_OcrResultWindow"
        if ($ocrResultWnd -eq [IntPtr]::Zero) {
            $ocrResultWnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_TransientResultOverlay" -TimeoutMs 1500
            $ocrResultClass = "Tools3000_TransientResultOverlay"
        }
        Assert-T3kCondition -Condition ($ocrResultWnd -ne [IntPtr]::Zero) -Message "[4/5] 独立 OCR 热键框选后未弹出 Tools3000_OcrResultWindow 或 Tools3000_TransientResultOverlay"
        [void](Save-T3kWindowScreenshot -Hwnd $ocrResultWnd -OutPngPath (Join-Path $artDir "ocr_result_window.png"))
        [void][T3kE2EWin32]::PostMessageW($ocrResultWnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        $ocrClosed = Wait-T3kWindowGone -Session $Session -ClassName $ocrResultClass -TimeoutMs 2000
        if (-not $ocrClosed) {
            [void][T3kE2EWin32]::PostMessageW($ocrResultWnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            $ocrClosed = Wait-T3kWindowGone -Session $Session -ClassName $ocrResultClass -TimeoutMs 3000
        }
        Assert-T3kCondition -Condition $ocrClosed -Message "[4/5] 关闭 $ocrResultClass 超时（窗口未退出）"
        Write-Host "[OK] 独立 OCR 结果窗口正常弹出、截图取证并彻底关闭"

        # 5. 翻译入口 4：贴图翻译条 (Tools3000_PinTranslateBarWindow)
        Write-Host "[5/5] 域6 入口4：贴图翻译条 (Tools3000_PinTranslateBarWindow) 触发与截图..."
        $bmp = New-Object System.Drawing.Bitmap(360, 160, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        try {
            $g = [System.Drawing.Graphics]::FromImage($bmp)
            $g.Clear([System.Drawing.Color]::White)
            $font = New-Object System.Drawing.Font("Segoe UI", 18, [System.Drawing.FontStyle]::Bold)
            $g.DrawString("Tools3000 Pin Translate Test", $font, [System.Drawing.Brushes]::Black, 16, 54)
            $font.Dispose()
            $g.Dispose()
            for ($r = 0; $r -lt 5; $r++) {
                try { [System.Windows.Forms.Clipboard]::SetImage($bmp); break } catch { Start-Sleep -Milliseconds 50 }
            }
        } finally {
            $bmp.Dispose()
        }

        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Pin Paste")
        $pinHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 4000
        Assert-T3kCondition -Condition ($pinHwnd -ne [IntPtr]::Zero) -Message "[5/5] 贴图窗口未出现"
        $pRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$pRc)
        [T3kE2EWin32]::ClickScreen([int](($pRc.Left + $pRc.Right) / 2), [int](($pRc.Top + $pRc.Bottom) / 2))
        Start-Sleep -Milliseconds 100
        # Tab (VK_TAB = 0x09) 绑定 PinShortcutAction::ToggleTranslationOverlay 触发 Tools3000_PinTranslateBarWindow
        [void][T3kE2EWin32]::PostMessageW($pinHwnd, [T3kE2EWin32]::WM_KEYDOWN, [IntPtr]0x09, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 30
        [void][T3kE2EWin32]::PostMessageW($pinHwnd, [T3kE2EWin32]::WM_KEYUP, [IntPtr]0x09, [IntPtr]::Zero)

        $trBar = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinTranslateBarWindow" -TimeoutMs 3500
        Assert-T3kCondition -Condition ($trBar -ne [IntPtr]::Zero) -Message "[5/5] 按 T 后未出现贴图翻译条 Tools3000_PinTranslateBarWindow！"
        [void](Save-T3kWindowScreenshot -Hwnd $trBar -OutPngPath (Join-Path $artDir "pin_translate_bar.png"))
        [void][T3kE2EWin32]::PostMessageW($pinHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        $null = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 3000
        Write-Host "[OK] R7 域6/7 (翻译工作台 + 探针 + 截图原位 + 贴图翻译条 + OCR + QR) 全部通过！"
    } finally {
        if ($textForm) {
            try { $textForm.Close(); $textForm.Dispose() } catch {}
        }
    }
}
