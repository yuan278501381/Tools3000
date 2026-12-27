# -----------------------------------------------------------------------------
# pin-autofit-border-and-guide.e2e.ps1 — F1 引导覆盖层 + F3 超大 4K 贴图 85% 自动适配实机 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: pin-autofit-border-and-guide
# @t3k-e2e-session: capture-studio
# @t3k-e2e-profile: capture-studio
# @t3k-e2e-tier: release
# @t3k-e2e-order: 41
# @t3k-e2e-depends: Tools3000, Tools3000Core, Plugin_Capture
# @t3k-e2e-paths: src/capture/pin/PinAutoFitPolicy.h, src/capture/pin/PinBorderChromeWindow.h, src/capture/pin/PinBorderChromeWindow.cpp, src/capture/core/CaptureFirstRunGuide.h, src/capture/pin/PinWindow.cpp, src/capture/pin/PinPasteCoordinator.cpp, scripts/e2e/specs/pin-autofit-border-and-guide.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: F1 首次截图覆盖层启停 + F3 超大 3840x2160 剪贴板图自动适配 85% 工作区不越界与 Esc 洁净关闭闭环 E2E
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    Write-Host "[1/4] 触发 Screenshot 热键验证截屏覆盖层 (含首次微引导管线) 正常唤起与 Esc 洁净退出..."
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Screenshot")
    $overlay = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
    Assert-T3kCondition -Condition ($overlay -ne [IntPtr]::Zero) -Message "触发 Screenshot 后 Tools3000_CaptureOverlay 未出现！"

    $ovRc = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($overlay, [ref]$ovRc)
    $ovW = $ovRc.Right - $ovRc.Left
    $ovH = $ovRc.Bottom - $ovRc.Top
    Assert-T3kCondition -Condition ($ovW -ge 640 -and $ovH -ge 400) -Message "截屏覆盖层尺寸异常过小: ${ovW}x${ovH}"
    Write-Host "[OK] 截屏覆盖层已就绪 (${ovW}x${ovH})，发送 Esc 退出..."

    Start-Sleep -Milliseconds 120
    $preEscLogLen = (Read-T3kLogText -Session $Session).Length
    Send-T3kKeyChord -Key 0x1B -Session $Session
    $ovGone = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000
    Assert-T3kCondition -Condition $ovGone -Message "按 Esc 后 Tools3000_CaptureOverlay 未能洁净关闭！"
    # 确定性屏障：等待主线程完成 CaptureModal 全局热键解挂后再发 Pin Paste，消除高负载下窗口先隐、热键后恢复的竞态
    $hkRestored = $false
    $restoreDeadline = [Environment]::TickCount64 + 3000
    while ([Environment]::TickCount64 -lt $restoreDeadline) {
        $curLog = Read-T3kLogText -Session $Session
        $deltaLog = if ($curLog.Length -gt $preEscLogLen) { $curLog.Substring($preEscLogLen) } else { "" }
        if ($deltaLog -match 'Global hotkeys restored after closing capture overlay') {
            $hkRestored = $true
            break
        }
        Start-Sleep -Milliseconds 30
    }
    Assert-T3kCondition -Condition $hkRestored -Message "关闭截屏覆盖层后未在 3s 内恢复全局热键（CaptureModal 解挂超时）！"

    Write-Host "[2/4] 向系统剪贴板写入超大 3840x2160 (4K) 位图并触发 F3 (Pin Paste)..."
    $workRc = [T3kE2EWin32]::GetMonitorWorkAreaAtCursor()
    $workW = $workRc.Right - $workRc.Left
    $workH = $workRc.Bottom - $workRc.Top
    $workCx = [int](($workRc.Left + $workRc.Right) / 2)
    $workCy = [int](($workRc.Top + $workRc.Bottom) / 2)
    [void][T3kE2EWin32]::SetCursorPos($workCx, $workCy)
    Start-Sleep -Milliseconds 40

    Set-T3kClipboardBitmap -Width 3840 -Height 2160
    Start-Sleep -Milliseconds 80

    $prePinLogLen = (Read-T3kLogText -Session $Session).Length
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Pin Paste")
    $pinHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 5000
    if ($pinHwnd -eq [IntPtr]::Zero) {
        $hasExited = $Session.Process.HasExited
        $exitCode = if ($hasExited) { "0x{0:X8}" -f ($Session.Process.ExitCode -band 0xFFFFFFFF) } else { "running" }
        $tailLog = Read-T3kLogText -Session $Session
        $pinDelta = if ($tailLog.Length -gt $prePinLogLen) { $tailLog.Substring($prePinLogLen) } else { $tailLog }
        Write-Host "[DIAG] hasExited=$hasExited exitCode=$exitCode | Pin Paste 后沙箱日志增量:`n$pinDelta"
    }
    Assert-T3kCondition -Condition ($pinHwnd -ne [IntPtr]::Zero) -Message "向剪贴板写入 3840x2160 位图后触发 Pin Paste，Tools3000_PinWindow 未出现！"
    Start-Sleep -Milliseconds 160

    Write-Host "[3/4] 校验超大贴图自动适配至工作区 85% 上限内、保持 16:9 比例且不溢出屏幕..."
    $pinRc = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($pinHwnd, [ref]$pinRc)
    $pinW = $pinRc.Right - $pinRc.Left
    $pinH = $pinRc.Bottom - $pinRc.Top

    $maxFitW = [Math]::Max(240, [int][Math]::Round($workW * 0.85))
    $maxFitH = [Math]::Max(240, [int][Math]::Round($workH * 0.85))
    Write-Host "[INFO] 工作区=${workW}x${workH} (85%上限=${maxFitW}x${maxFitH}) | 贴图实测=${pinW}x${pinH} rect=($($pinRc.Left),$($pinRc.Top))-($($pinRc.Right),$($pinRc.Bottom))"

    Assert-T3kCondition -Condition ($pinW -ge 200 -and $pinH -ge 100) -Message "贴图尺寸异常过小: ${pinW}x${pinH}"
    Assert-T3kCondition -Condition ($pinW -le ($maxFitW + 24) -and $pinH -le ($maxFitH + 24)) -Message "4K 贴图未自动适配至工作区 85% 以内！实测=${pinW}x${pinH}, 85%上限=${maxFitW}x${maxFitH}"

    if ($workW -lt 3840 -or $workH -lt 2160) {
        Assert-T3kCondition -Condition ($pinW -lt 3840 -and $pinH -lt 2160) -Message "4K 原图在 ${workW}x${workH} 屏幕上未发生缩小 (实测 ${pinW}x${pinH})！"
    }

    # 比例保真校验 (3840/2160 = 1.7778，允许像素取整误差 <= 0.08)
    $aspect = [double]$pinW / [double]$pinH
    $expectedAspect = 3840.0 / 2160.0
    Assert-T3kCondition -Condition ([Math]::Abs($aspect - $expectedAspect) -le 0.08) -Message ("4K 贴图自动缩放后纵横比失真: 实测={0:N3}, 期望={1:N3}" -f $aspect, $expectedAspect)

    # 边界防溢出校验：不得飞出当前工作区外导致无法关闭或拖拽
    $withinBounds = ($pinRc.Left -ge ($workRc.Left - 16)) -and ($pinRc.Top -ge ($workRc.Top - 16)) -and
                    ($pinRc.Right -le ($workRc.Right + 16)) -and ($pinRc.Bottom -le ($workRc.Bottom + 16))
    Assert-T3kCondition -Condition $withinBounds -Message "自动适配后的贴图越界溢出工作区！pin=($($pinRc.Left),$($pinRc.Top))-($($pinRc.Right),$($pinRc.Bottom)), work=($($workRc.Left),$($workRc.Top))-($($workRc.Right),$($workRc.Bottom))"
    Write-Host "[OK] 4K 超大贴图自动适配 85% 工作区与防越界校验全部通过！"

    Write-Host "[4/4] 激活贴图并按 Esc 验证贴图洁净关闭不残留..."
    $pinCx = [int](($pinRc.Left + $pinRc.Right) / 2)
    $pinCy = [int](($pinRc.Top + $pinRc.Bottom) / 2)
    [T3kE2EWin32]::ClickScreen($pinCx, $pinCy)
    Start-Sleep -Milliseconds 100
    Send-T3kKeyChord -Key 0x1B -Session $Session
    $pinGone = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_PinWindow" -TimeoutMs 4000 -RequireVisible $false
    Assert-T3kCondition -Condition $pinGone -Message "激活贴图后按 Esc 未能洁净关闭 Tools3000_PinWindow！"
    Write-Host "[OK] pin-autofit-border-and-guide 全闭环 (4/4) 100% 通过！"
}
