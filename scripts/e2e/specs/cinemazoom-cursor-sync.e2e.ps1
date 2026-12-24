# -----------------------------------------------------------------------------
# cinemazoom-cursor-sync.e2e.ps1 — #494 CinemaZoom 激活与 Esc 退出硬件光标零丢失实机 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: cinemazoom-cursor-sync
# @t3k-e2e-session: input-control
# @t3k-e2e-profile: input-control
# @t3k-e2e-tier: release
# @t3k-e2e-order: 26
# @t3k-e2e-depends: Tools3000, Tools3000Core
# @t3k-e2e-paths: src/ui/CinemaZoomEngine.h, src/ui/CinemaZoomEngine.cpp, src/ui/CinemaZoomInputPolicy.h, src/ui/SpotlightOverlay.h, src/ui/SpotlightOverlay.cpp, src/ui/SpotlightOverlayInputController.cpp, src/ui/SpotlightOverlayRenderer.cpp, scripts/e2e/specs/cinemazoom-cursor-sync.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: #494 CinemaZoom (cinema_zoom_ring) 经 Toggle Spotlight 热键激活、SpotlightOverlay 显现与 Esc 退出 100% 恢复 CURSOR_SHOWING 硬件光标实机 E2E
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $logOffset = (Read-T3kLogText -Session $Session).Length
    $workRc = [T3kE2EWin32]::GetMonitorWorkAreaAtCursor()
    $centerX = [int](($workRc.Left + $workRc.Right) / 2)
    $centerY = [int](($workRc.Top + $workRc.Bottom) / 2)

    try {
        Write-Host "[1/4] 校验初始硬件系统光标状态 CURSOR_SHOWING=true 并锚定屏幕中心..."
        [T3kE2EWin32]::NudgeMouseForVanishWake()
        Start-Sleep -Milliseconds 25
        Assert-T3kCondition -Condition ([T3kE2EWin32]::IsSystemCursorShowing()) -Message "测试前置条件失败：系统硬件光标在启动前已不可见！"
        [void][T3kE2EWin32]::SetCursorPos($centerX, $centerY)
        Start-Sleep -Milliseconds 60

        Write-Host "[2/4] 触发 Toggle Spotlight 热键进入 CinemaZoom (cinema_zoom_ring) 模式..."
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Spotlight")
        $spotHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_SpotlightOverlay" -TimeoutMs 4500 -RequireVisible $true
        Assert-T3kCondition -Condition ($spotHwnd -ne [IntPtr]::Zero) -Message "触发 Toggle Spotlight (cinema_zoom_ring) 后，Tools3000_SpotlightOverlay 未激活显现！"

        $spotRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($spotHwnd, [ref]$spotRc)
        $spotW = $spotRc.Right - $spotRc.Left
        $spotH = $spotRc.Bottom - $spotRc.Top
        Assert-T3kCondition -Condition ($spotW -ge 64 -and $spotH -ge 64) -Message "Tools3000_SpotlightOverlay 尺寸异常: ${spotW}x${spotH}"
        Write-Host "[OK] SpotlightOverlay 已激活 (${spotW}x${spotH}, HWND=0x$($spotHwnd.ToString('X8')))"

        # 轻微移动光标验证放大状态同步与宿主存活
        Start-Sleep -Milliseconds 220
        [void][T3kE2EWin32]::SetCursorPos($centerX + 42, $centerY + 26)
        Start-Sleep -Milliseconds 160
        Assert-T3kCondition -Condition (Test-T3kHostHealthy -Session $Session -TimeoutMs 1000) -Message "CinemaZoom 激活跟焦期间主程序失去响应！"

        Write-Host "[3/4] 发送 Esc 退出 CinemaZoom 并断言 SpotlightOverlay 洁净隐藏与倍率归零..."
        Send-T3kKeyChord -Key 0x1B -Session $Session
        $gone = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_SpotlightOverlay" -TimeoutMs 4500 -RequireVisible $true
        Assert-T3kCondition -Condition $gone -Message "按 Esc 后 Tools3000_SpotlightOverlay 未能退出隐藏！"

        # 若系统支持 Magnification（非 RDP/无头 MagInitialize 失败场景），断言 CinemaZoomEngine 干净收尾归零
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $magCleanOrUnsupported = $false
        while ($sw.ElapsedMilliseconds -lt 2500) {
            $fullLog = Read-T3kLogText -Session $Session
            $slice = if ($fullLog.Length -gt $logOffset) { $fullLog.Substring($logOffset) } else { $fullLog }
            if ($slice -match '\[CinemaZoom\] Session ended and reset to 1\.0x cleanly' -or
                $slice -match '\[CinemaZoom\] MagInitialize failed') {
                $magCleanOrUnsupported = $true
                break
            }
            Start-Sleep -Milliseconds 50
        }
        Assert-T3kCondition -Condition $magCleanOrUnsupported -Message "退出 CinemaZoom 后 2.5s 内未在日志中观测到 1.0x 归零收尾记录！"

        Write-Host "[4/4] 硬断言退出后系统硬件光标 100% 恢复可见 (CURSOR_SHOWING)..."
        $cursorRestored = $false
        $csw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($csw.ElapsedMilliseconds -lt 1500) {
            if ([T3kE2EWin32]::IsSystemCursorShowing()) {
                $cursorRestored = $true
                break
            }
            Start-Sleep -Milliseconds 40
        }
        Assert-T3kCondition -Condition $cursorRestored -Message "CinemaZoom 退出后系统硬件光标未恢复 CURSOR_SHOWING（存在光标永久丢失回归）！"
        Write-Host "[OK] #494 CinemaZoom 激活、光环渲染、Esc 退场与硬件光标恢复全闭环 (4/4) 100% 通过！"
    } finally {
        # 铁甲兜底：无论断言成功还是失败，绝不允许宿主机留下放大状态或隐藏光标
        $stillVis = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_SpotlightOverlay", [uint32]$Session.RootPid, $true)
        if ($stillVis -ne [IntPtr]::Zero) {
            try { Send-T3kKeyChord -Key 0x1B -Session $Session } catch {}
            Start-Sleep -Milliseconds 200
        }
        [void][T3kE2EWin32]::EnsureSystemCursorVisible()
    }
}
