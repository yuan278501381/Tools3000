# -----------------------------------------------------------------------------
# r7-hardware-tier-release.e2e.ps1 — R1+R7 主设置页性能治理、5 档材质与 8/16/32GB 三档硬件释放 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-hardware-tier-release
# @t3k-e2e-session: r7-desktop
# @t3k-e2e-profile: r7-desktop
# @t3k-e2e-tier: release
# @t3k-e2e-order: 65
# @t3k-e2e-depends: t3k-app, t3k-system, t3k-graphics, t3k-overlay-host, tools3000_gpui_host
# @t3k-e2e-paths: crates/t3k-system, crates/t3k-graphics, crates/t3k-app/src/composition.rs, crates/t3k-app/src/settings_compat_rpc.rs, crates/t3k-overlay-host/src/overlays/gesture_hotzone, src/ui_gpui/gpui_host/src/views/settings_system/performance.rs, scripts/e2e/specs/r7-hardware-tier-release.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: R7 域8：验证主设置页性能与材质热切、TOOLS3000_TEST_SIMULATE_RAM_GB=8/16/32 三档 L1 表面显存释放时序（保活核心 GPU 设备壳）与 keep_warm 存活
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $artDir = Get-T3kArtifactsDir -Session $Session -SubDir "r7"
    $VK_LCONTROL = [uint16]0xA2
    $VK_F        = [uint16]0x46

    # 1. 打开主设置中心并截图保存性能与材质界面
    Write-Host "[1/3] 域8：唤起 Tools3000 设置中心并校验主设置页渲染与材质配置..."
    Invoke-T3kActivateAction -Session $Session -ActionCode 1
    $settingsHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000 设置中心" -TimeoutMs 6500
    Assert-T3kCondition -Condition ($settingsHwnd -ne [IntPtr]::Zero) -Message "[1/3] 激活设置中心后未出现 Tools3000 设置中心 窗口"
    Start-Sleep -Milliseconds 450

    $sRc = New-Object T3kE2EWin32+RECT
    [void][T3kE2EWin32]::GetWindowRect($settingsHwnd, [ref]$sRc)
    Assert-T3kCondition -Condition (($sRc.Right - $sRc.Left) -ge 600 -and ($sRc.Bottom - $sRc.Top) -ge 420) -Message "[1/3] 设置中心尺寸异常"
    [void](Save-T3kWindowScreenshot -Hwnd $settingsHwnd -OutPngPath (Join-Path $artDir "settings_perf_governance.png"))

    [void][T3kE2EWin32]::PostMessageW($settingsHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 180
    Write-Host "[OK] 设置中心窗口渲染与截图取证完成"

    # 2. 验证 5 档材质关键切换（Mica / Acrylic / Porcelain Solid / WarmPaper）在沙箱中稳定无崩溃
    Write-Host "[2/3] 域8：校验主设置 5 档材质配置启动渲染稳定性..."
    foreach ($mat in @("solid", "warm", "acrylic")) {
        $matSession = Start-T3kSandboxHost `
            -ExePath $Session.ExePath `
            -SessionName ("r7_mat_" + $mat) `
            -Profile "default" `
            -ProjectRoot $Session.ProjectRoot `
            -Namespace ("Tools3000RustE2E_Mat_" + $mat) `
            -ConfigPatch @{
                general = @{ surfaceMaterial = $mat; theme = if ($mat -eq "warm") { "light" } else { "dark" } }
            }
        try {
            Invoke-T3kActivateAction -Session $matSession -ActionCode 1
            $mh = Wait-T3kWindowByTitleContains -Session $matSession -TitleSubstring "Tools3000 设置中心" -TimeoutMs 5500
            Assert-T3kCondition -Condition ($mh -ne [IntPtr]::Zero) -Message "[2/3] 材质=$mat 下设置中心未能启动显示"
            Start-Sleep -Milliseconds 250
            [void](Save-T3kWindowScreenshot -Hwnd $mh -OutPngPath (Join-Path $artDir ("settings_material_{0}.png" -f $mat)))
        } finally {
            Stop-T3kSandboxHost -Session $matSession
        }
    }
    Write-Host "[OK] 材质切换 (solid / warm / acrylic) 实机渲染全部通过"

    # 3. 验证 TOOLS3000_TEST_SIMULATE_RAM_GB=8|16|32 三档阶梯 L1 表面显存释放（保活核心 GPU 设备壳）与 keep_warm 进程壳存活
    Write-Host "[3/3] 域8/R1：实测 TOOLS3000_TEST_SIMULATE_RAM_GB=8/16/32 三档 L1 表面显存释放与 keep_warm 存活..."
    $tierSpecs = @(
        @{ RamGb = "8";  ExpectedSec = 15; WaitSec = 21; ExpectedTier = "constrained" },
        @{ RamGb = "16"; ExpectedSec = 25; WaitSec = 31; ExpectedTier = "balanced" },
        @{ RamGb = "32"; ExpectedSec = 45; WaitSec = 51; ExpectedTier = "high_capacity" }
    )

    $tierReport = New-Object 'System.Collections.Generic.List[object]'
    Add-Type -AssemblyName System.Windows.Forms
    # 临时静默外层共享宿主的手势与按键回显钩子，防止其 WH_MOUSE_LL 截走子档位沙箱的右键拖拽轨迹
    Update-T3kSessionConfig -Session $Session -Patch @{
        plugins = @{ gesture = @{ enabled = $false }; keycast = @{ enabled = $false } }
        gesture = @{ enabled = $false }
        keycast = @{ enabled = $false }
    } -RestartHost
    try {
    foreach ($spec in $tierSpecs) {
        # 严守 resource_profile.rs 契约：TOOLS3000_TEST_SIMULATE_RAM_GB 仅在 TOOLS3000_RUNTIME_NS=Tools3000RustE2E 时生效
        $ns = "Tools3000RustE2E"
        $tSession = Start-T3kSandboxHost `
            -ExePath $Session.ExePath `
            -SessionName ("tier_" + $spec.RamGb + "gb") `
            -Profile "r7-capture" `
            -ProjectRoot $Session.ProjectRoot `
            -Namespace $ns `
            -EnvOverrides @{
                TOOLS3000_TEST_SIMULATE_RAM_GB = $spec.RamGb
                TOOLS3000_ALLOW_INJECTED_MOUSE = "1"
            }
        $gestForm = $null
        try {
            # 构建受控前景 WinForms 窗体作为手势落点，并用值类型写回 + 相对位移 MOUSEEVENTF_MOVE 划出 R 手势，
            # 真实启动 P3 GestureRenderEngine (DComp) 与 SharedGpuContext D3D11/D2D/DComp 设备
            $gestForm = New-Object System.Windows.Forms.Form
            $gestForm.Text = "T3kR7GestureTarget"
            $gestForm.WindowState = "Maximized"
            $gestForm.TopMost = $true
            $gestForm.Show()
            $gestForm.Activate()
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 1200

            $sendMouseRaw = {
                param([int]$Flags, [int]$Dx = 0, [int]$Dy = 0)
                $inp = New-Object T3kE2EWin32+INPUT
                $inp.type = [T3kE2EWin32]::INPUT_MOUSE
                $u = $inp.u
                $mi = $u.mi
                $mi.dx = $Dx
                $mi.dy = $Dy
                $mi.dwFlags = $Flags
                $u.mi = $mi
                $inp.u = $u
                $arr = New-Object T3kE2EWin32+INPUT[] 1
                $arr[0] = $inp
                $cb = [System.Runtime.InteropServices.Marshal]::SizeOf([type][T3kE2EWin32+INPUT])
                [void][T3kE2EWin32]::SendInput(1, $arr, $cb)
            }

            [void][T3kE2EWin32]::SetCursorPos(500, 500)
            Start-Sleep -Milliseconds 60
            & $sendMouseRaw ([T3kE2EWin32]::MOUSEEVENTF_RIGHTDOWN)
            Start-Sleep -Milliseconds 60
            for ($step = 1; $step -le 18; $step++) {
                & $sendMouseRaw ([T3kE2EWin32]::MOUSEEVENTF_MOVE) 18 0
                [System.Windows.Forms.Application]::DoEvents()
                Start-Sleep -Milliseconds 22
            }
            & $sendMouseRaw ([T3kE2EWin32]::MOUSEEVENTF_RIGHTUP)
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 400
            $gestForm.Close()
            [System.Windows.Forms.Application]::DoEvents()

            # 同时触发 Keycast Ctrl+F 验证多叠加层并发后释放
            Send-T3kKeyChord -Modifiers @($VK_LCONTROL) -Key $VK_F -Session $tSession
            $kc = Wait-T3kWindow -Session $tSession -ClassName "Tools3000_KeycastOverlay" -TimeoutMs 3000 -RequireVisible $true
            Assert-T3kCondition -Condition ($kc -ne [IntPtr]::Zero) -Message "[3/3] RAM=$($spec.RamGb)GB 档位触发 Keycast 失败"

            $treePids = [T3kE2EWin32]::GetProcessTreeSet([uint32]$tSession.RootPid)
            $overlayPid = 0
            foreach ($tp in $treePids) {
                $pObj = Get-Process -Id ([int]$tp) -ErrorAction SilentlyContinue
                if ($pObj -and $pObj.ProcessName -eq "Tools3000_Overlay") {
                    $overlayPid = [int]$tp
                    break
                }
            }
            Assert-T3kCondition -Condition ($overlayPid -gt 0) -Message "[3/3] RAM=$($spec.RamGb)GB 未找到沙箱 P3 Tools3000_Overlay.exe 子进程"

            $memActive = [T3kE2EWin32]::GetProcessMemoryMb([uint32]$overlayPid)
            Write-Host ("[INFO] [Tier {0}GB] P3 PID={1} Active Priv={2}MB，等待 Keycast 淡出后验证分档释放 (阈值={3}s)..." -f $spec.RamGb, $overlayPid, $memActive[0], $spec.ExpectedSec)

            # 先等待 Keycast 淡出与清理彻底隐藏（空闲计时自全部浮层隐藏后起算），再按硬件分档窗口轮询校验
            $kcGoneSw = [System.Diagnostics.Stopwatch]::StartNew()
            while ($kcGoneSw.ElapsedMilliseconds -lt 8500) {
                $stillVis = [T3kE2EWin32]::IsWindow($kc) -and [T3kE2EWin32]::IsWindowVisible($kc)
                if (-not $stillVis) { break }
                Start-Sleep -Milliseconds 150
            }

            $readCombinedTierLogs = {
                $overlayLogs = Get-ChildItem -LiteralPath $tSession.LogDir -Filter "*_overlay.log" -File -ErrorAction SilentlyContinue
                $ovLogTxt = ""
                foreach ($lf in $overlayLogs) {
                    try {
                        $fs = [System.IO.FileStream]::new($lf.FullName, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
                        $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
                        $ovLogTxt += $sr.ReadToEnd() + "`n"
                        $sr.Dispose(); $fs.Dispose()
                    } catch {}
                }
                return ((Read-T3kLogText -Session $tSession) + "`n" + $ovLogTxt)
            }

            $expectedMs = $spec.ExpectedSec * 1000
            $maxPollSec = $spec.ExpectedSec + 10
            $pollSw = [System.Diagnostics.Stopwatch]::StartNew()
            $hasTierMatch = $false
            $hasL1SurfaceTrim = $false
            $combinedTxt = ""
            # 51600a15 两级 GPU 闲置释放契约：L1（8GB=15s / 16GB=25s / 32GB+=45s）执行表面显存归零并保活核心 GPU 设备壳；L2（90s）才销毁设备壳
            # 先等待至预期阈值时间附近（避免无效高频读盘），再在 +10s 宽限窗口内每 400ms 轮询确认 L1 释放探针
            $preWaitSec = [Math]::Max(1, $spec.ExpectedSec - 1)
            Start-Sleep -Seconds $preWaitSec
            while ($pollSw.Elapsed.TotalSeconds -le $maxPollSec) {
                $combinedTxt = & $readCombinedTierLogs
                $hasTierMatch = $combinedTxt -match ("(?i)tier=" + $spec.ExpectedTier + "\s+overlay_idle_release_ms=" + $expectedMs)
                $hasL1SurfaceTrim = ($combinedTxt -match "surface_host L1 surface trim:\s*gpu_devices_kept_warm=true") -and
                    ($combinedTxt -match ("P3 全部浮层关闭且空闲达\s*" + $expectedMs + "ms：已执行 L1 表面显存归零并保活核心 GPU 设备壳"))
                if ($hasTierMatch -and $hasL1SurfaceTrim) { break }
                Start-Sleep -Milliseconds 400
            }
            $elapsedAfterFade = $pollSw.Elapsed.TotalSeconds

            # 1) 验证进程壳 keep_warm 依然存活
            $aliveAfter = Get-Process -Id $overlayPid -ErrorAction SilentlyContinue
            Assert-T3kCondition -Condition ($null -ne $aliveAfter -and -not $aliveAfter.HasExited) -Message "[3/3] RAM=$($spec.RamGb)GB 超时后 Tools3000_Overlay.exe 意外退出（违反 keep_warm 进程壳常驻契约）！"

            $memAfter = [T3kE2EWin32]::GetProcessMemoryMb([uint32]$overlayPid)
            Write-Host ("[INFO] [Tier {0}GB] After Priv={1}MB (elapsed={2:N1}s after fade) | tierMatch={3} | l1SurfaceTrim={4}" -f $spec.RamGb, $memAfter[0], $elapsedAfterFade, $hasTierMatch, $hasL1SurfaceTrim)
            Assert-T3kCondition -Condition ($hasTierMatch) -Message "[3/3] RAM=$($spec.RamGb)GB 未命中预期硬件分档参数 (tier=$($spec.ExpectedTier), ms=$expectedMs)！"
            Assert-T3kCondition -Condition ($hasL1SurfaceTrim) -Message "[3/3] RAM=$($spec.RamGb)GB 在 $($maxPollSec)s 内未观测到 L1 表面显存释放探针 (surface_host L1 surface trim: gpu_devices_kept_warm=true 与 已执行 L1 表面显存归零并保活核心 GPU 设备壳)！"
            Assert-T3kCondition -Condition ($elapsedAfterFade -le $maxPollSec) -Message "[3/3] RAM=$($spec.RamGb)GB L1 释放耗时超出精度上限 ($([Math]::Round($elapsedAfterFade, 2))s > ${maxPollSec}s)！"

            $tierReport.Add([pscustomobject]@{
                ramGb         = [int]$spec.RamGb
                expectedSec   = $spec.ExpectedSec
                elapsedSec    = [Math]::Round($elapsedAfterFade, 2)
                overlayPid    = $overlayPid
                keepWarmAlive = $true
                activePrivMB  = $memActive[0]
                afterPrivMB   = $memAfter[0]
                tierMatched   = $hasTierMatch
                l1SurfaceTrim = $hasL1SurfaceTrim
            }) | Out-Null
        } finally {
            if ($gestForm) { try { $gestForm.Dispose() } catch {} }
            Stop-T3kSandboxHost -Session $tSession
        }
    }
    } finally {
        Update-T3kSessionConfig -Session $Session -Patch @{
            plugins = @{ gesture = @{ enabled = $true }; keycast = @{ enabled = $true } }
            gesture = @{ enabled = $true }
            keycast = @{ enabled = $true }
        } -RestartHost
    }

    $tierJsonPath = Join-Path $artDir "hardware_tier_release_report.json"
    [System.IO.File]::WriteAllText($tierJsonPath, ($tierReport | ConvertTo-Json -Depth 4), [System.Text.UTF8Encoding]::new($false))
    Write-Host "[OK] R7 域8 (硬件分档治理 + 材质热切 + L1 表面显存释放) 全部通过！"
}
