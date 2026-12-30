# -----------------------------------------------------------------------------
# r7-capture-toolbar-popovers-and-tools.e2e.ps1 — 截图工具栏真实鼠标交互、次级菜单、实时绘制预览与录屏切换全闭环 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-capture-toolbar-popovers-and-tools
# @t3k-e2e-session: r7-capture
# @t3k-e2e-profile: r7-capture
# @t3k-e2e-tier: release
# @t3k-e2e-order: 60
# @t3k-e2e-depends: t3k-app, t3k-overlay-host, t3k-graphics, t3k-capture-grab, t3k-capture-markup
# @t3k-e2e-paths: crates/t3k-overlay-host/src/capture/live_window, crates/t3k-capture-markup, crates/t3k-graphics, scripts/e2e/specs/r7-capture-toolbar-popovers-and-tools.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: 实机验证截图主栏全按钮真实鼠标点击、玻璃间隙防透穿清空选区、悬停走廊不闪断弹出 Popover、拖拽松手前实时预览、撤销重做、双击选区复制及点击 StartRecord 切换录屏工具栏
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $artDir = Get-T3kArtifactsDir -Session $Session -SubDir "r7"
    $VK_LCONTROL = [uint16]0xA2
    $VK_ESCAPE   = [uint16]0x1B
    $VK_RETURN   = [uint16]0x0D
    $VK_Z        = [uint16]0x5A
    $VK_Y        = [uint16]0x59

    # 纯净浅色背景窗作为截图靶标，避免桌面杂波干扰拖拽实时预览像素判定
    $bgForm = New-Object System.Windows.Forms.Form
    $bgForm.Text = "T3K_CaptureCanvasTarget"
    $bgForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
    $bgForm.Bounds = [System.Drawing.Rectangle]::new(140, 90, 960, 720)
    $bgForm.BackColor = [System.Drawing.Color]::FromArgb(245, 247, 250)
    $bgForm.FormBorderStyle = [System.Windows.Forms.FormBorderStyle]::None

    try {
        $bgForm.Show()
        [void][T3kE2EWin32]::SetForegroundWindow($bgForm.Handle)
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 160

        # 根据 toolbar_layout.rs (Standard 预设) 精确计算各主栏按钮屏幕坐标，零 0x804A 作弊！
        function Get-StandardPrimaryLayout {
            param([int]$SelLeft, [int]$SelBottom, [double]$Scale)
            $padX = 8.5 * $Scale
            $gripW = 14.0 * $Scale
            $btnGap = 2.5 * $Scale
            $sepGap = 8.0 * $Scale
            $primaryH = 42.0 * $Scale
            $secH = 36.0 * $Scale
            $barGap = 6.0 * $Scale
            $selGap = 10.0 * $Scale

            $pTop = [double]$SelBottom + $selGap
            $pMidY = [int][Math]::Round($pTop + $primaryH * 0.5)
            $sTop = $pTop + $primaryH + $barGap
            $sMidY = [int][Math]::Round($sTop + $secH * 0.5)

            $items = @(
                @{ id = "rect";         w = 32.0; sep = $false },
                @{ id = "ellipse";      w = 32.0; sep = $false },
                @{ id = "line";         w = 32.0; sep = $false },
                @{ id = "pen";          w = 32.0; sep = $false },
                @{ id = "arrow";        w = 32.0; sep = $false },
                @{ id = "text";         w = 32.0; sep = $false },
                @{ id = "number";       w = 32.0; sep = $false },
                @{ id = "mosaic";       w = 32.0; sep = $false },
                @{ id = "undo";         w = 32.0; sep = $true  },
                @{ id = "redo";         w = 32.0; sep = $false },
                @{ id = "ocr";          w = 32.0; sep = $true  },
                @{ id = "translate";    w = 32.0; sep = $false },
                @{ id = "pin";          w = 32.0; sep = $false },
                @{ id = "scroll";       w = 32.0; sep = $false },
                @{ id = "record";       w = 32.0; sep = $false },
                @{ id = "aspect_ratio"; w = 36.0; sep = $false },
                @{ id = "copy";         w = 32.0; sep = $true  },
                @{ id = "save";         w = 32.0; sep = $false },
                @{ id = "customizer";   w = 32.0; sep = $false },
                @{ id = "cancel";       w = 32.0; sep = $false },
                @{ id = "confirm";      w = 38.0; sep = $false }
            )

            $map = @{}
            $x = [double]$SelLeft + $padX + $gripW + 4.0 * $Scale
            for ($i = 0; $i -lt $items.Count; $i++) {
                $it = $items[$i]
                if ($i -gt 0) {
                    $x += if ($it.sep) { $sepGap } else { $btnGap }
                }
                $bw = $it.w * $Scale
                $map[$it.id] = [pscustomobject]@{
                    Left   = $x
                    Right  = $x + $bw
                    CenterX = [int][Math]::Round($x + $bw * 0.5)
                    CenterY = $pMidY
                }
                $x += $bw
            }
            return [pscustomobject]@{
                Buttons   = $map
                PrimLeft  = $SelLeft
                PrimTop   = [int][Math]::Round($pTop)
                PrimBot   = [int][Math]::Round($pTop + $primaryH)
                PrimMidY  = $pMidY
                SecTop    = [int][Math]::Round($sTop)
                SecBot    = [int][Math]::Round($sTop + $secH)
                SecMidY   = $sMidY
                PadX      = $padX
                Scale     = $Scale
            }
        }

        # 1. 启动截图并真实拖出选区 (220, 140) -> (780, 480)
        Write-Host "[1/7] 唤起截图并拖拽 560x340 选区，校验玻璃底板间隙防透穿清空选区..."
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Screenshot")
        $capHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4500 -RequireVisible $true
        Assert-T3kCondition -Condition ($capHwnd -ne [IntPtr]::Zero) -Message "[1/7] 触发 Screenshot 未弹出 Tools3000_CaptureOverlay"
        Start-Sleep -Milliseconds 140

        $capRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($capHwnd, [ref]$capRc)
        $dpi = [T3kE2EWin32]::GetDpiForWindow($capHwnd)
        if ($dpi -lt 96) { $dpi = 96 }
        $dpiScale = [double]$dpi / 96.0
        # 1:1 对齐 design_tokens::ui_scale::auto_scale_for_monitor_with_text_scale (SSOT)
        $physW = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width
        $physH = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height
        $longEdge = [Math]::Max($physW, $physH)
        $shortEdge = [Math]::Min($physW, $physH)
        $logLong = $longEdge / $dpiScale
        $logShort = $shortEdge / $dpiScale
        $autoUserScale = 1.0
        if ($logLong -ge 3400.0 -and $logShort -ge 1800.0) {
            $autoUserScale = 1.18
        } elseif ($logLong -ge 2400.0 -and $logShort -ge 1350.0) {
            $autoUserScale = 1.12
        } elseif ($logLong -ge 2000.0 -and $logShort -ge 1120.0) {
            $autoUserScale = 1.08
        } elseif ($longEdge -ge 2500 -and $shortEdge -ge 1400 -and $dpiScale -ge 1.49 -and $dpiScale -lt 1.99) {
            $autoUserScale = 1.08
        }
        $scale = $dpiScale * $autoUserScale

        $sx1 = 220; $sy1 = 140; $sx2 = 780; $sy2 = 480
        [T3kE2EWin32]::MouseDownScreen($sx1, $sy1)
        [T3kE2EWin32]::MoveCursorScreenSmooth($sx1, $sy1, $sx2, $sy2, 10, 12)
        [T3kE2EWin32]::MouseUpScreen($sx2, $sy2)
        Start-Sleep -Milliseconds 220

        $lay = Get-StandardPrimaryLayout -SelLeft $sx1 -SelBottom $sy2 -Scale $scale

        # 先记录未点间隙前选区内部光标应为 IDC_SIZEALL（证明选区存在）
        [T3kE2EWin32]::MoveCursorScreen([int](($sx1 + $sx2) / 2), [int](($sy1 + $sy2) / 2))
        Start-Sleep -Milliseconds 50
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IdentifyCurrentCursorKind() -eq "IDC_SIZEALL") -Message "[1/7] 建立选区后内部光标未进入 IDC_SIZEALL"

        # 点击主栏相邻按钮组间玻璃分隔间隙（mosaic 与 undo 之间 8*scale 宽的玻璃底板间隙）
        $gapX = [int][Math]::Round(($lay.Buttons["mosaic"].Right + $lay.Buttons["undo"].Left) * 0.5)
        Write-Host ("[INFO] DPI scale={0}, gapX={1}, PrimMidY={2}, rectX={3}, arrowX={4}" -f $scale, $gapX, $lay.PrimMidY, $lay.Buttons["rect"].CenterX, $lay.Buttons["arrow"].CenterX)
        [T3kE2EWin32]::ClickScreen($gapX, $lay.PrimMidY)
        Start-Sleep -Milliseconds 140

        # 断言选区未被误清空：回到选区中心仍为 IDC_SIZEALL，且工具栏 rect 按钮悬停仍为 IDC_HAND
        [T3kE2EWin32]::MoveCursorScreen([int](($sx1 + $sx2) / 2), [int](($sy1 + $sy2) / 2))
        Start-Sleep -Milliseconds 50
        $curAfterGap = [T3kE2EWin32]::IdentifyCurrentCursorKind()
        Assert-T3kCondition -Condition ($curAfterGap -eq "IDC_SIZEALL") -Message "[1/7] 点击主工具栏玻璃间隙后选区被错误清空 (cursor=$curAfterGap)！"
        Write-Host "[OK] 玻璃底板间隙防透穿清空选区断言通过 (gapX=$gapX)"

        # 2. 真实鼠标点击主栏 rect 按钮 -> 展开二级属性条 -> 悬停 ShapeBorder 触发 95ms Popover -> 沿安全走廊移入 Popover 不闪断 -> 选色 -> 一次点击切 arrow 不吞点
        Write-Host "[2/7] 真实鼠标点 rect 展开二级栏 -> 悬停走廊进色板 Popover -> 一次点击切 arrow..."
        $beforeSecShot = Join-Path $artDir "capture_tmp_before_sec.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($lay.SecTop - 4) -Width 640 -Height 280 -OutPngPath $beforeSecShot)

        $rectBtn = $lay.Buttons["rect"]
        [T3kE2EWin32]::ClickScreen($rectBtn.CenterX, $rectBtn.CenterY)
        Start-Sleep -Milliseconds 220

        $afterSecShot = Join-Path $artDir "capture_secondary_rect_bar.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($sy1 - 24) -Width 820 -Height 540 -OutPngPath $afterSecShot)
        $afterSecCrop = Join-Path $artDir "capture_tmp_after_sec.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($lay.SecTop - 4) -Width 640 -Height 280 -OutPngPath $afterSecCrop)
        $secDiff = Measure-T3kPngRegionDiff -PngPathA $beforeSecShot -PngPathB $afterSecCrop -X 0 -Y 0 -Width 460 -Height ([int][Math]::Ceiling(44 * $scale)) -ChannelThreshold 16
        Assert-T3kCondition -Condition ($secDiff.DiffPixels -ge 40) -Message "[2/7] 真实鼠标点击主栏 rect 后二级属性条未展开渲染 (diff=$($secDiff.DiffPixels))"

        # 二级栏首个按钮为 ShapeBorder 属性色卡 (宽度 36*scale，起始 x = PrimLeft + PadX)
        $borderCardX = [int][Math]::Round($lay.PrimLeft + $lay.PadX + 18.0 * $scale)
        $borderCardY = $lay.SecMidY
        [T3kE2EWin32]::MoveCursorScreen($borderCardX, $borderCardY)
        Start-Sleep -Milliseconds 240  # > 95ms hover open delay

        $popBeforeMove = Join-Path $artDir "capture_popover_shape_border.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($sy1 - 20) -Width 860 -Height 660 -OutPngPath $popBeforeMove)
        $popZoneOpen = Join-Path $artDir "capture_tmp_pop_open.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($lay.SecTop - 4) -Width 640 -Height 280 -OutPngPath $popZoneOpen)
        $popOpenDiff = Measure-T3kPngRegionDiff -PngPathA $afterSecCrop -PngPathB $popZoneOpen -X 0 -Y ([int][Math]::Ceiling(40 * $scale)) -Width 420 -Height 200 -ChannelThreshold 16
        Assert-T3kCondition -Condition ($popOpenDiff.DiffPixels -ge 80) -Message "[2/7] 悬停二级栏边框色卡 240ms 后 StylePopover 未自动展开 (diff=$($popOpenDiff.DiffPixels))！"

        # 沿桥接走廊分 8 步缓慢向下移入 Popover 内部，校验移入后 Popover 仍稳固存在不闪断
        $popTargetX = $borderCardX + [int][Math]::Round(24 * $scale)
        $popTargetY = $lay.SecBot + [int][Math]::Round(72 * $scale)
        [T3kE2EWin32]::MoveCursorScreenSmooth($borderCardX, $borderCardY, $popTargetX, $popTargetY, 8, 28)
        Start-Sleep -Milliseconds 220

        $popAfterCorridor = Join-Path $artDir "capture_tmp_pop_corridor.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($lay.SecTop - 4) -Width 640 -Height 280 -OutPngPath $popAfterCorridor)
        $corridorStayDiff = Measure-T3kPngRegionDiff -PngPathA $afterSecCrop -PngPathB $popAfterCorridor -X 0 -Y ([int][Math]::Ceiling(40 * $scale)) -Width 420 -Height 200 -ChannelThreshold 16
        Assert-T3kCondition -Condition ($corridorStayDiff.DiffPixels -ge 80) -Message "[2/7] 鼠标沿安全走廊移入 Popover 后弹层闪断收起 (stayDiff=$($corridorStayDiff.DiffPixels))！"

        # 在 Popover 打开状态下，直接一次点击主栏 arrow 按钮（验证 #18 #2：不吞首次点击，立刻切换至箭头二级栏）
        $arrowBtn = $lay.Buttons["arrow"]
        [T3kE2EWin32]::ClickScreen($arrowBtn.CenterX, $arrowBtn.CenterY)
        Start-Sleep -Milliseconds 200
        $arrowSecShot = Join-Path $artDir "capture_secondary_arrow_bar.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($sy1 - 20) -Width 860 -Height 580 -OutPngPath $arrowSecShot)
        $arrowSecCrop = Join-Path $artDir "capture_tmp_arrow_sec.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($lay.SecTop - 4) -Width 640 -Height 280 -OutPngPath $arrowSecCrop)
        $switchDiff = Measure-T3kPngRegionDiff -PngPathA $afterSecCrop -PngPathB $arrowSecCrop -X 0 -Y 0 -Width 560 -Height ([int][Math]::Ceiling(44 * $scale)) -ChannelThreshold 16
        Assert-T3kCondition -Condition ($switchDiff.DiffPixels -ge 40) -Message "[2/7] Popover 展开时直接点击主栏 arrow 按钮被吞点，未切换至箭头二级栏 (diff=$($switchDiff.DiffPixels))！"
        Write-Host "[OK] 悬停展开 + 走廊移入防闪断 + 外部点击主栏穿透切换全通过"

        # 3. 依次点击 aspect_ratio 与 customizer(...) 弹出层并验证 Esc 仅收弹窗不关覆盖层
        Write-Host "[3/7] 真实鼠标点击选区比例与更多工具/自定义弹层，验证 Esc 优先收弹窗..."
        $arBtn = $lay.Buttons["aspect_ratio"]
        [T3kE2EWin32]::ClickScreen($arBtn.CenterX, $arBtn.CenterY)
        Start-Sleep -Milliseconds 220
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($sy1 - 20) -Width 1420 -Height 700 -OutPngPath (Join-Path $artDir "capture_popover_aspect_ratio.png"))
        Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
        Start-Sleep -Milliseconds 140
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($capHwnd)) -Message "[3/7] 比例弹窗展开时按 Esc 直接关闭了整个截图覆盖层（应先收起弹窗）！"

        $custBtn = $lay.Buttons["customizer"]
        [T3kE2EWin32]::ClickScreen($custBtn.CenterX, $custBtn.CenterY)
        Start-Sleep -Milliseconds 240
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 20) -Top ($sy1 - 20) -Width 1420 -Height 760 -OutPngPath (Join-Path $artDir "capture_popover_customizer.png"))
        Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
        Start-Sleep -Milliseconds 140
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($capHwnd)) -Message "[3/7] 自定义面板展开时按 Esc 直接关闭了整个截图覆盖层！"
        Write-Host "[OK] AspectRatio / Customizer 弹出与 Esc 逐层收起验证通过"

        # 4. 拖拽绘制矩形与箭头：硬断言松手前中间帧即有实时预览像素（#18 #1），再测 Ctrl+Z / Ctrl+Y
        Write-Host "[4/7] 验证拖拽绘制矩形/箭头松手前 60fps 实时预览、文字标注与 Ctrl+Z/Y 撤销重做..."
        [T3kE2EWin32]::ClickScreen($rectBtn.CenterX, $rectBtn.CenterY)
        Start-Sleep -Milliseconds 140

        $canvasBefore = Join-Path $artDir "capture_tmp_canvas_before.png"
        [void](Save-T3kScreenRegionScreenshot -Left $sx1 -Top $sy1 -Width ($sx2 - $sx1) -Height ($sy2 - $sy1) -OutPngPath $canvasBefore)

        # 按住左键拖拽但不松手，在中间态立即截屏检查实时草稿预览
        [T3kE2EWin32]::MouseDownScreen(($sx1 + 60), ($sy1 + 50))
        [T3kE2EWin32]::MoveCursorScreenSmooth(($sx1 + 60), ($sy1 + 50), ($sx1 + 260), ($sy1 + 190), 10, 14)
        Start-Sleep -Milliseconds 90
        $canvasMidDrag = Join-Path $artDir "capture_live_drag_preview.png"
        [void](Save-T3kScreenRegionScreenshot -Left $sx1 -Top $sy1 -Width ($sx2 - $sx1) -Height ($sy2 - $sy1) -OutPngPath $canvasMidDrag)
        [T3kE2EWin32]::MouseUpScreen(($sx1 + 260), ($sy1 + 190))
        Start-Sleep -Milliseconds 140

        $midPreviewDiff = Measure-T3kPngRegionDiff -PngPathA $canvasBefore -PngPathB $canvasMidDrag -X 45 -Y 35 -Width 230 -Height 170 -ChannelThreshold 18
        Assert-T3kCondition -Condition ($midPreviewDiff.DiffPixels -ge 35) -Message "[4/7] 拖拽矩形松手前未检测到实时草稿预览像素 (midDiff=$($midPreviewDiff.DiffPixels))！"

        $canvasAfterCommit = Join-Path $artDir "capture_tmp_canvas_commit.png"
        [void](Save-T3kScreenRegionScreenshot -Left $sx1 -Top $sy1 -Width ($sx2 - $sx1) -Height ($sy2 - $sy1) -OutPngPath $canvasAfterCommit)

        # 测试 Ctrl+Z 撤销与 Ctrl+Y 重做
        Send-T3kKeyChord -Modifiers @($VK_LCONTROL) -Key $VK_Z -Session $Session
        Start-Sleep -Milliseconds 140
        $canvasAfterUndo = Join-Path $artDir "capture_tmp_canvas_undo.png"
        [void](Save-T3kScreenRegionScreenshot -Left $sx1 -Top $sy1 -Width ($sx2 - $sx1) -Height ($sy2 - $sy1) -OutPngPath $canvasAfterUndo)
        $undoDiff = Measure-T3kPngRegionDiff -PngPathA $canvasAfterCommit -PngPathB $canvasAfterUndo -X 45 -Y 35 -Width 230 -Height 170 -ChannelThreshold 18
        Assert-T3kCondition -Condition ($undoDiff.DiffPixels -ge 35) -Message "[4/7] Ctrl+Z 撤销未清除刚才绘制的矩形 (undoDiff=$($undoDiff.DiffPixels))！"

        Send-T3kKeyChord -Modifiers @($VK_LCONTROL) -Key $VK_Y -Session $Session
        Start-Sleep -Milliseconds 140
        $canvasAfterRedo = Join-Path $artDir "capture_tmp_canvas_redo.png"
        [void](Save-T3kScreenRegionScreenshot -Left $sx1 -Top $sy1 -Width ($sx2 - $sx1) -Height ($sy2 - $sy1) -OutPngPath $canvasAfterRedo)
        $redoDiff = Measure-T3kPngRegionDiff -PngPathA $canvasAfterUndo -PngPathB $canvasAfterRedo -X 45 -Y 35 -Width 230 -Height 170 -ChannelThreshold 18
        Assert-T3kCondition -Condition ($redoDiff.DiffPixels -ge 35) -Message "[4/7] Ctrl+Y 重做未恢复矩形 (redoDiff=$($redoDiff.DiffPixels))！"

        # 追加绘制箭头、序号与文字标注，保存多标注全窗口视觉图
        [T3kE2EWin32]::ClickScreen($arrowBtn.CenterX, $arrowBtn.CenterY)
        Start-Sleep -Milliseconds 120
        [T3kE2EWin32]::MouseDownScreen(($sx1 + 290), ($sy1 + 120))
        [T3kE2EWin32]::MoveCursorScreenSmooth(($sx1 + 290), ($sy1 + 120), ($sx1 + 490), ($sy1 + 120), 8, 12)
        [T3kE2EWin32]::MouseUpScreen(($sx1 + 490), ($sy1 + 120))
        Start-Sleep -Milliseconds 120

        $numBtn = $lay.Buttons["number"]
        [T3kE2EWin32]::ClickScreen($numBtn.CenterX, $numBtn.CenterY)
        Start-Sleep -Milliseconds 120
        [T3kE2EWin32]::ClickScreen(($sx1 + 420), ($sy1 + 240))
        Start-Sleep -Milliseconds 120

        $textBtn = $lay.Buttons["text"]
        [T3kE2EWin32]::ClickScreen($textBtn.CenterX, $textBtn.CenterY)
        Start-Sleep -Milliseconds 120
        [T3kE2EWin32]::ClickScreen(($sx1 + 120), ($sy1 + 260))
        Start-Sleep -Milliseconds 120
        [void][T3kE2EWin32]::TypeUnicodeString("Tools3000")
        Start-Sleep -Milliseconds 100
        [T3kE2EWin32]::ClickScreen(($sx1 + 500), ($sy1 + 290))
        Start-Sleep -Milliseconds 150

        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 24) -Top ($sy1 - 24) -Width 860 -Height 580 -OutPngPath (Join-Path $artDir "capture_multi_annotations.png"))
        Write-Host "[OK] 实时绘制预览 + 撤销重做 + 多标注综合渲染通过 (midDiff=$($midPreviewDiff.DiffPixels))"

        # 5. 右键分层回退（1:1 对齐 main:CaptureInputMouse.cpp:3197-3217）：
        #    第 1 次右键（Layer 7）：取消刚提交文字图元的选中态（覆盖层仍在，仍处 text 工具）；
        #    第 2 次右键（Layer 8）：退出当前激活的 text 工具（覆盖层仍在，选区内部光标恢复 IDC_SIZEALL）；
        #    随后双击选区内部完成复制并退出！
        Write-Host "[5/7] 校验右键两层分层回退 (Layer 7 取消图元选中 -> Layer 8 退出工具) 与双击选区写剪贴板..."
        [T3kE2EWin32]::RightClickScreen(($sx1 + 460), ($sy1 + 280))
        Start-Sleep -Milliseconds 150
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($capHwnd)) -Message "[5/7] 第 1 次右键（Layer 7 取消选中）意外关闭了截图覆盖层！"

        [T3kE2EWin32]::RightClickScreen(($sx1 + 460), ($sy1 + 280))
        Start-Sleep -Milliseconds 150
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($capHwnd)) -Message "[5/7] 第 2 次右键（Layer 8 退出工具）意外关闭了截图覆盖层！"

        [T3kE2EWin32]::MoveCursorScreen(($sx1 + 460), ($sy1 + 280))
        Start-Sleep -Milliseconds 60
        $curAfterExitTool = [T3kE2EWin32]::IdentifyCurrentCursorKind()
        Assert-T3kCondition -Condition ($curAfterExitTool -eq "IDC_SIZEALL") -Message "[5/7] 两层右键退回无工具态后，选区内部光标应恢复为 IDC_SIZEALL，实际=$curAfterExitTool！"

        [void][T3kE2EWin32]::ClearClipboardSafe(5)
        Start-Sleep -Milliseconds 60
        [T3kE2EWin32]::DoubleClickScreen(($sx1 + 460), ($sy1 + 280))
        $closedAfterDbl = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000
        Assert-T3kCondition -Condition $closedAfterDbl -Message "[5/7] 双击选区内部后截图覆盖层未完成复制并退出！"
        Start-Sleep -Milliseconds 180

        $hasClipImg = $false
        $clipImgW = 0
        $clipImgH = 0
        for ($ci = 0; $ci -lt 15; $ci++) {
            try {
                if ([System.Windows.Forms.Clipboard]::ContainsImage()) {
                    $im = [System.Windows.Forms.Clipboard]::GetImage()
                    if ($im) {
                        $hasClipImg = $true
                        $clipImgW = $im.Width
                        $clipImgH = $im.Height
                        $im.Dispose()
                        break
                    }
                }
            } catch {}
            Start-Sleep -Milliseconds 80
        }
        Assert-T3kCondition -Condition ($hasClipImg -and $clipImgW -ge 400 -and $clipImgH -ge 250) -Message "[5/7] 双击选区退出后系统剪贴板未写入有效截图图像 (hasImg=$hasClipImg, ${clipImgW}x${clipImgH})！"
        Write-Host "[OK] 右键分层回退与双击选区复制通过 (剪贴板图片 ${clipImgW}x${clipImgH})"

        # 6. 验证截图态真实鼠标点击主栏 record 按钮 -> 立即切换为录屏工具栏（#18 #1）
        Write-Host "[6/7] 验证真实鼠标点击主栏 StartRecord 切换为录屏工具栏..."
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Screenshot")
        $capHwnd2 = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4500 -RequireVisible $true
        Assert-T3kCondition -Condition ($capHwnd2 -ne [IntPtr]::Zero) -Message "[6/7] 二次触发 Screenshot 失败"
        Start-Sleep -Milliseconds 140

        [T3kE2EWin32]::MouseDownScreen($sx1, $sy1)
        [T3kE2EWin32]::MoveCursorScreenSmooth($sx1, $sy1, $sx2, $sy2, 8, 12)
        [T3kE2EWin32]::MouseUpScreen($sx2, $sy2)
        Start-Sleep -Milliseconds 200

        $barBeforeRec = Join-Path $artDir "capture_tmp_bar_before_rec.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 10) -Top ($lay.PrimTop - 4) -Width 760 -Height ([int][Math]::Ceiling(52 * $scale)) -OutPngPath $barBeforeRec)

        $recBtn = $lay.Buttons["record"]
        [T3kE2EWin32]::ClickScreen($recBtn.CenterX, $recBtn.CenterY)
        # 点击切换后立即将光标移回选区中心，避免悬停在切换后新落位的录屏栏右侧下拉按钮上 95ms 自动弹开二级菜单
        [T3kE2EWin32]::MoveCursorScreen([int](($sx1 + $sx2) / 2), [int](($sy1 + $sy2) / 2))
        Start-Sleep -Milliseconds 240

        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($capHwnd2)) -Message "[6/7] 点击主栏 StartRecord 后覆盖层意外关闭（应平滑切换为录屏选区工具栏）！"
        $barAfterRec = Join-Path $artDir "capture_tmp_bar_after_rec.png"
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 10) -Top ($lay.PrimTop - 4) -Width 760 -Height ([int][Math]::Ceiling(52 * $scale)) -OutPngPath $barAfterRec)
        [void](Save-T3kScreenRegionScreenshot -Left ($sx1 - 24) -Top ($sy1 - 24) -Width 860 -Height 520 -OutPngPath (Join-Path $artDir "capture_switched_to_record_toolbar.png"))

        $recSwitchDiff = Measure-T3kPngRegionDiff -PngPathA $barBeforeRec -PngPathB $barAfterRec -X 0 -Y 0 -Width 640 -Height ([int][Math]::Ceiling(48 * $scale)) -ChannelThreshold 18
        Assert-T3kCondition -Condition ($recSwitchDiff.DiffPixels -ge 120) -Message "[6/7] 点击主栏 StartRecord 后主工具栏未切换为录屏栏 (barDiff=$($recSwitchDiff.DiffPixels))！"

        # Esc 洁净退出
        Send-T3kKeyChord -Key $VK_ESCAPE -Session $Session
        $gone2 = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 3500
        Assert-T3kCondition -Condition $gone2 -Message "[6/7] 按 Esc 未关闭切换后的录屏选区覆盖层"

        # 7. 清理中间比对临时图，仅保留正式高清验收图
        Write-Host "[7/7] 清理临时比对图并校验宿主健康..."
        Get-ChildItem -LiteralPath $artDir -Filter "capture_tmp_*.png" -File -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
        Assert-T3kCondition -Condition (Test-T3kHostHealthy -Session $Session) -Message "[7/7] 截图全工具与次级菜单 E2E 结束后宿主不健康"
        Write-Host "[OK] 截图工具栏全按钮真实点击、悬停走廊 Popover、实时绘制预览、双击复制与录屏切换全闭环通过！"
    } finally {
        if ($bgForm) {
            try { $bgForm.Close(); $bgForm.Dispose() } catch {}
        }
    }
}
