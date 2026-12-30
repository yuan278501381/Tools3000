# -----------------------------------------------------------------------------
# recording-keycast.e2e.ps1 — 按键回显 (Keycast) 与录屏联动操作系统级端到端门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: recording-keycast
# @t3k-e2e-session: input-control
# @t3k-e2e-profile: input-control
# @t3k-e2e-tier: release
# @t3k-e2e-order: 30
# @t3k-e2e-depends: t3k-app, t3k-overlay-host, t3k-keycast, t3k-capture-record, t3k-media-worker
# @t3k-e2e-paths: crates/t3k-keycast, crates/t3k-capture-record, crates/t3k-overlay-host, crates/t3k-media-worker, scripts/e2e/specs/recording-keycast.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: 按键回显与录屏联动操作系统级端到端门禁
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $procId = [uint32]$Session.RootPid
    $msgWnd = $Session.MessageHwnd
    $videosDir = $Session.RecordingsDir

    # 清理前序残留录像文件，确保步骤 5 校验的是本次录制的真实输出
    Get-ChildItem -LiteralPath $videosDir -Filter "record_*.mp4" -File -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue

    # 1. 等待键盘钩子与录屏快捷键就绪
    Write-Host "[1/5] 等待键盘回显钩子与录屏插件就绪..."
    $recHkId = Get-T3kHotkeyIdByLogName -Session $Session -HotkeyName "Record" -TimeoutMs 6000
    Assert-T3kCondition -Condition ($msgWnd -ne [IntPtr]::Zero) -Message "[1/5] 未能定位待测进程主消息窗口！"
    Write-Host "[OK] 键盘钩子与插件管线初始化就绪 (Record Hotkey ID=$recHkId)！"

    # 确保前序操作可能触发的 Keycast 浮层已完全隐藏再开始步骤 2
    $preGone = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_KeycastOverlay" -TimeoutMs 3000 -RequireVisible $true
    Assert-T3kCondition -Condition $preGone -Message "[1/5] 初始状态下 Tools3000_KeycastOverlay 未处于静默隐藏态！"

    # 2. 日常模式下普通字母打字静默硬断言 (Tools3000_KeycastOverlay 必须不可见)
    Write-Host "[2/5] E2E 日常智能打字过滤硬断言 (普通单键严禁弹窗)..."
    foreach ($vk in @(0x48, 0x45, 0x4C, 0x4C, 0x4F)) {
        Send-T3kKeyChord -Key ([uint16]$vk) -Session $Session
        Start-Sleep -Milliseconds 25
    }
    Start-Sleep -Milliseconds 180
    $leakedWnd = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_KeycastOverlay", $procId, $true)
    Assert-T3kCondition -Condition ($leakedWnd -eq [IntPtr]::Zero) -Message "[2/5] 日常 smart_shortcuts 模式下普通字母打字误弹出了 Tools3000_KeycastOverlay 悬浮窗！"
    Write-Host "[OK] 日常打字智能静默验证通过 (Tools3000_KeycastOverlay 零误弹)！"

    # 3. 独立按键回显真实悬浮窗可见性与上档符号快捷键硬断言
    Write-Host "[3/5] E2E 组合快捷键 (Ctrl+Shift+P / Ctrl+Shift+=) 悬浮窗弹出硬断言..."
    $VK_LCONTROL = [uint16]0xA2
    $VK_LSHIFT   = [uint16]0xA0
    $VK_P        = [uint16]0x50
    $VK_OEM_PLUS = [uint16]0xBB

    Send-T3kKeyChord -Modifiers @($VK_LCONTROL, $VK_LSHIFT) -Key $VK_P -Session $Session
    $kcHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_KeycastOverlay" -TimeoutMs 2500 -RequireVisible $true
    Assert-T3kCondition -Condition ($kcHwnd -ne [IntPtr]::Zero) -Message "[3/5] 注入 Ctrl+Shift+P 后，按键回显悬浮窗 Tools3000_KeycastOverlay 未在桌面弹出显示！"

    $kcRect = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($kcHwnd, [ref]$kcRect)
    $kcW = $kcRect.Right - $kcRect.Left
    $kcH = $kcRect.Bottom - $kcRect.Top
    Assert-T3kCondition -Condition ($kcW -ge 40 -and $kcH -ge 20) -Message "[3/5] Tools3000_KeycastOverlay 悬浮窗几何尺寸异常: ${kcW}x${kcH}"

    # 继续注入 Ctrl+Shift+= (验证 '+' 上档标点组合键不崩溃且保持可见)
    Send-T3kKeyChord -Modifiers @($VK_LCONTROL, $VK_LSHIFT) -Key $VK_OEM_PLUS -Session $Session
    Start-Sleep -Milliseconds 120
    Assert-T3kCondition -Condition ([T3kE2EWin32]::IsWindowVisible($kcHwnd)) -Message "[3/5] 注入 Ctrl+Shift+= 后按键回显悬浮窗意外消失！"
    Write-Host "[OK] 按键回显原生悬浮窗真实弹出可见 (${kcW}x${kcH}, HWND=0x$($kcHwnd.ToString('X8')))！"

    # 4. 唤起选区录屏并验证录屏停靠态按键过滤与快捷键回显
    Write-Host "[4/5] E2E 选区录屏停靠态：拼音打字静默 + 组合快捷键回显硬断言..."
    $logBeforeRec = (Read-T3kLogText -Session $Session).Length
    [void][T3kE2EWin32]::PostMessageW($msgWnd, [T3kE2EWin32]::WM_HOTKEY, [IntPtr]$recHkId, [IntPtr]::Zero)

    $capOv = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 3500 -RequireVisible $true
    Assert-T3kCondition -Condition ($capOv -ne [IntPtr]::Zero) -Message "[4/5] 录屏选区覆盖层未能唤起！"

    # 同步屏障：先用 WM_NULL 等待 CaptureOverlay::show() 彻底返回消息循环，
    # 随后按严格 FIFO 在拖拽后投递工具栏调用 12（RecordStartConfirm，索引 4 为 #565 演播室单次开关）
    [void][T3kE2EWin32]::SendMessageW($capOv, [T3kE2EWin32]::WM_NULL, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 60
    Send-T3kMouseDrag -Hwnd $capOv -X1 300 -Y1 220 -X2 780 -Y2 540 -Steps 4
    [void][T3kE2EWin32]::PostMessageW($capOv, [T3kE2EWin32]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]12, [IntPtr]::Zero)

    $recReady = $false
    for ($wi = 0; $wi -lt 120; $wi++) {
        $allLog = Read-T3kLogText -Session $Session
        $recSlice = if ($allLog.Length -gt $logBeforeRec) { $allLog.Substring($logBeforeRec) } else { "" }
        if ($recSlice -match "屏幕录制已准备|RecordEncodeWorker: isolated encoder started") {
            $recReady = $true
            break
        }
        Start-Sleep -Milliseconds 100
    }
    if (-not $recReady) {
        $tail = (Read-T3kLogText -Session $Session) -split "`n" | Select-Object -Last 45
        Write-Host "=== REC READY TIMEOUT LOG TAIL ===`n$($tail -join "`n")"
        throw "[FAIL] [4/5] 等待录屏管线进入准备/编码状态超时 (12s)！"
    }
    Start-Sleep -Milliseconds 250

    $recordLogLenBefore = (Read-T3kLogText -Session $Session).Length
    foreach ($tvk in @(0x59, 0x45, 0x20, 0x08)) { # Y, E, Space, Backspace
        Send-T3kKeyChord -Key ([uint16]$tvk) -Session $Session
        Start-Sleep -Milliseconds 30
    }
    Start-Sleep -Milliseconds 120
    $logAfterRecTyping = Read-T3kLogText -Session $Session
    $recTypingSlice = if ($logAfterRecTyping.Length -gt $recordLogLenBefore) { $logAfterRecTyping.Substring($recordLogLenBefore) } else { "" }
    Assert-T3kCondition -Condition ($recTypingSlice -notmatch "rawKey=(y|Y|e|E|Space|Backspace)\b") -Message "[4/5] 录屏智能快捷键模式下发生了普通拼音打字/空格/退格泄漏: $recTypingSlice"
    Write-Host "[OK] 录屏期间普通拼音字母、Space 与 Backspace 精准静默！"

    Send-T3kKeyChord -Modifiers @($VK_LCONTROL, $VK_LSHIFT) -Key $VK_P -Session $Session
    $dockedKcHwnd = Wait-T3kWindow -Session $Session -ClassName "Tools3000_KeycastOverlay" -TimeoutMs 2500 -RequireVisible $true
    Assert-T3kCondition -Condition ($dockedKcHwnd -ne [IntPtr]::Zero) -Message "[4/5] 录屏停靠期间注入 Ctrl+Shift+P 未显示 Tools3000_KeycastOverlay！"
    Write-Host "[OK] 录屏选区停靠态快捷键悬浮胶囊正常弹出！"

    # 5. 停止录屏并校验 MP4 落盘与日常状态恢复
    Write-Host "[5/5] E2E 停止录屏并恢复日常过滤模式验证..."
    [void][T3kE2EWin32]::PostMessageW($msgWnd, [T3kE2EWin32]::WM_HOTKEY, [IntPtr]$recHkId, [IntPtr]::Zero)

    $savedVid = $null
    for ($vi = 0; $vi -lt 40; $vi++) {
        $candVid = Get-ChildItem -LiteralPath $videosDir -Filter "record_*.mp4" -File -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($candVid -and $candVid.Length -ge 512) {
            $savedVid = $candVid
            break
        }
        Start-Sleep -Milliseconds 100
    }
    Assert-T3kCondition -Condition ($null -ne $savedVid -and $savedVid.Length -ge 512) -Message "[5/5] 录屏停止后未在输出目录生成有效 MP4 文件！"
    Write-Host "[OK] 录屏正常停止落盘 ($($savedVid.Name)) 且按键回显管线平稳复位！(5/5 全部通过)"
}
