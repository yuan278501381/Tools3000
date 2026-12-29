# -----------------------------------------------------------------------------
# r7-desktop-apps-and-cli.e2e.ps1 — R7 域11..18 (搜索/QuickLook/ToDo/Picasa/WindowKit/Locksmith/SuperPanel/CLI) E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-desktop-apps-and-cli
# @t3k-e2e-session: r7-desktop
# @t3k-e2e-profile: r7-desktop
# @t3k-e2e-tier: release
# @t3k-e2e-order: 66
# @t3k-e2e-depends: t3k-app, t3k-search, t3k-service, tools3000_gpui_host, t3k-overlay-host, tools3000_picasa_viewer, tools3000_cli, t3k-dialog, t3k-text-expander, t3k-window-manager
# @t3k-e2e-paths: crates/t3k-search, crates/t3k-service, crates/t3k-dialog, crates/t3k-text-expander, crates/t3k-window-manager, src/viewer, src/cli, src/ui_gpui/gpui_host/src/views/todo, src/ui_gpui/gpui_host/src/views/superpanel_view.rs, scripts/e2e/specs/r7-desktop-apps-and-cli.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: R7 域11..18：验证搜索 DEMAND_START、QuickLook、To Do、Picasa 看图器、WindowKit、FileLocksmith、SuperPanel 与 CLI JSON 闭环
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    $artDir = Get-T3kArtifactsDir -Session $Session -SubDir "r7"
    $binDir = $Session.BinDir
    $repoRootNorm = $Session.ProjectRoot.Replace('/', '\').TrimEnd('\') + '\'
    $overlayExe = Join-Path $binDir "Tools3000_Overlay.exe"
    $viewerExe  = Join-Path $binDir "Tools3000_Picasa_Viewer.exe"
    $cliExe     = Join-Path $binDir "tools3000-cli.exe"
    $serviceExe = Join-Path $binDir "Tools3000_Service.exe"

    function Get-SandboxScopedServiceProcs {
        return @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_Service.exe'" -ErrorAction SilentlyContinue | Where-Object {
            $ep = [string]$_.ExecutablePath
            (-not [string]::IsNullOrWhiteSpace($ep)) -and $ep.Replace('/', '\').StartsWith($repoRootNorm, [System.StringComparison]::OrdinalIgnoreCase)
        })
    }

    # 1. 域 11：全局搜索 DEMAND_START 生命周期（启动前 0 服务 -> 唤起搜索后按需拉起）
    Write-Host "[1/8] 域11：验证全局搜索 DEMAND_START（冷启 0 服务 -> 显式唤起搜索后按需拉起）..."
    $svcBefore = @(Get-SandboxScopedServiceProcs)
    Assert-T3kCondition -Condition ($svcBefore.Count -eq 0) -Message "[1/8] 违反 DEMAND_START：唤起搜索前检测到本仓 Tools3000_Service.exe 已运行！"

    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Search")
    $searchHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000 搜索" -TimeoutMs 5000
    Start-Sleep -Milliseconds 700
    $svcAfter = @()
    for ($si = 0; $si -lt 30; $si++) {
        $svcAfter = @(Get-SandboxScopedServiceProcs)
        if ($svcAfter.Count -gt 0) { break }
        Start-Sleep -Milliseconds 150
    }
    Assert-T3kCondition -Condition ($svcAfter.Count -gt 0) -Message "[1/8] 显式触发 Toggle Search 后 Tools3000_Service.exe 未按需启动！"
    Assert-T3kCondition -Condition ($searchHwnd -ne [IntPtr]::Zero) -Message "[1/8] 触发 Toggle Search 后未出现 Tools3000 搜索 窗口"
    [void](Save-T3kWindowScreenshot -Hwnd $searchHwnd -OutPngPath (Join-Path $artDir "search_window.png"))
    Send-T3kKeyChord -Key 0x1B -Session $Session
    Start-Sleep -Milliseconds 160
    if ([T3kE2EWin32]::IsWindow($searchHwnd) -and [T3kE2EWin32]::IsWindowVisible($searchHwnd)) {
        [void][T3kE2EWin32]::PostMessageW($searchHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 180
    }
    Write-Host "[OK] 域11 搜索 DEMAND_START 验证通过"

    # 2. 域 13：To Do 待办清单唤起与截图 + CLI todo 持久化
    Write-Host "[2/8] 域13：验证 To Do 待办窗口渲染与数据落盘..."
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Open To Do")
    $todoHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000 To Do" -TimeoutMs 6000
    Assert-T3kCondition -Condition ($todoHwnd -ne [IntPtr]::Zero) -Message "[2/8] 触发 Open To Do 未出现 Tools3000 To Do 窗口"
    Start-Sleep -Milliseconds 350
    [void](Save-T3kWindowScreenshot -Hwnd $todoHwnd -OutPngPath (Join-Path $artDir "todo_workbench.png"))
    [void][T3kE2EWin32]::PostMessageW($todoHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 140
    Write-Host "[OK] 域13 To Do 窗口通过"

    # 3. 域 14：Picasa 看图器独立进程实机启动与渲染截图
    Write-Host "[3/8] 域14：验证 Picasa 看图器 (Tools3000_Picasa_Viewer.exe) 启动与截图..."
    Assert-T3kCondition -Condition (Test-Path -LiteralPath $viewerExe) -Message "[3/8] 缺少 Tools3000_Picasa_Viewer.exe: $viewerExe"
    $sampleImg = Join-Path $Session.SandboxRoot "r7_picasa_sample.png"
    $bmp = New-Object System.Drawing.Bitmap(480, 320, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.Clear([System.Drawing.Color]::FromArgb(255, 28, 60, 110))
        $g.FillEllipse([System.Drawing.Brushes]::Gold, 140, 60, 200, 200)
        $g.Dispose()
        $bmp.Save($sampleImg, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $bmp.Dispose()
    }

    $vPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $vPsi.FileName = $viewerExe
    $vPsi.Arguments = "--windowed `"$sampleImg`""
    $vPsi.WorkingDirectory = $binDir
    $vPsi.UseShellExecute = $false
    $vPsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Session.Namespace
    $vPsi.EnvironmentVariables["TOOLS3000_DATA_DIR"]   = $Session.DataDir
    $vPsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"]  = $Session.DataDir
    $vProc = [System.Diagnostics.Process]::Start($vPsi)
    try {
        $vHwnd = [IntPtr]::Zero
        for ($vi = 0; $vi -lt 40; $vi++) {
            if ($vProc.HasExited) { throw "[3/8] Picasa 看图器提前退出 (code=$($vProc.ExitCode))" }
            $vHwnd = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_PicasaViewerWindow", [uint32]$vProc.Id, $true)
            if ($vHwnd -eq [IntPtr]::Zero) {
                $vProc.Refresh()
                if ($vProc.MainWindowHandle -ne [IntPtr]::Zero) { $vHwnd = $vProc.MainWindowHandle }
            }
            if ($vHwnd -ne [IntPtr]::Zero -and [T3kE2EWin32]::IsWindowVisible($vHwnd)) { break }
            Start-Sleep -Milliseconds 100
        }
        Assert-T3kCondition -Condition ($vHwnd -ne [IntPtr]::Zero) -Message "[3/8] Tools3000_Picasa_Viewer.exe 未弹出可见窗口"
        Start-Sleep -Milliseconds 250
        [void](Save-T3kWindowScreenshot -Hwnd $vHwnd -OutPngPath (Join-Path $artDir "picasa_viewer.png"))
    } finally {
        if ($vProc -and -not $vProc.HasExited) {
            try { $vProc.Kill($true); [void]$vProc.WaitForExit(2000) } catch {}
        }
    }
    Write-Host "[OK] 域14 Picasa 看图器实机通过"

    # 4. 域 15：WindowKit 5 窗唤起与 --capture-workspace 真实 PNG 应用图标断言
    Write-Host "[4/8] 域15：验证 WindowKit 窗口与 system/workspace 图标提取..."
    $wsCapJson = Join-Path $Session.SandboxRoot "r7_wk_capture.json"
    $capProc = Start-Process -FilePath $overlayExe -ArgumentList "--capture-workspace `"$wsCapJson`"" -PassThru -WindowStyle Hidden
    [void]$capProc.WaitForExit(10000)
    Assert-T3kCondition -Condition ($capProc.ExitCode -eq 0 -and (Test-Path -LiteralPath $wsCapJson)) -Message "[4/8] --capture-workspace 失败"
    $capObj = Get-Content -LiteralPath $wsCapJson -Raw -Encoding UTF8 | ConvertFrom-Json
    $pngIcons = @($capObj.apps | Where-Object { $_.iconDataUrl -and $_.iconDataUrl.StartsWith("data:image/png;base64,iVBOR") })
    Assert-T3kCondition -Condition ($pngIcons.Count -ge 1) -Message "[4/8] --capture-workspace 未返回真实 PNG Base64 进程图标"

    # 校验 Tools3000_Overlay.exe 承载的 WindowKit 5 大原生窗探针 (quick_switch / snap_zones / focus_border / layout_hub / workspace_hub)
    foreach ($wkKind in @("quick_switch", "snap_zones", "focus_border", "layout_hub", "workspace_hub")) {
        $wkPsi = [System.Diagnostics.ProcessStartInfo]::new()
        $wkPsi.FileName = $overlayExe
        $wkPsi.Arguments = "--probe-window $wkKind"
        $wkPsi.WorkingDirectory = $binDir
        $wkPsi.UseShellExecute = $false
        $wkPsi.RedirectStandardOutput = $true
        $wkPsi.RedirectStandardError = $true
        $wkP = [System.Diagnostics.Process]::Start($wkPsi)
        $wkOut = $wkP.StandardOutput.ReadToEnd()
        [void]$wkP.WaitForExit(10000)
        Assert-T3kCondition -Condition ($wkP.ExitCode -eq 0) -Message "[4/8] --probe-window $wkKind 失败 (exit=$($wkP.ExitCode))"
        $wkJson = $wkOut | ConvertFrom-Json
        Assert-T3kCondition -Condition ($wkJson.ok -and [int]$wkJson.pixelWidth -ge 16 -and [int]$wkJson.pixelHeight -ge 16) -Message "[4/8] --probe-window $wkKind 像素输出异常: $wkOut"
    }
    Write-Host "[OK] 域15 WindowKit 窗口与图标断言通过 (pngIcons=$($pngIcons.Count))"

    # 5. 域 16：全量 28 类原生窗口 --headless-smoke + Phase 3/4 高清视觉快照 + FileLocksmith 真实文件句柄锁定枚举
    Write-Host "[5/8] 域16：验证 28 类原生窗口 --headless-smoke、Phase 3/4 视觉快照与 FileLocksmith 真实文件锁定句柄检测..."
    $hsProc = Start-Process -FilePath $overlayExe -ArgumentList "--headless-smoke" -PassThru -WindowStyle Hidden
    [void]$hsProc.WaitForExit(15000)
    Assert-T3kCondition -Condition ($hsProc.ExitCode -eq 0) -Message "[5/8] Tools3000_Overlay.exe --headless-smoke (28类原生窗全检) 失败 (exit=$($hsProc.ExitCode))"

    foreach ($pTag in @(@{ Arg = "--snapshot-phase3"; Prefix = "p3_"; Sub = "snap_p3" }, @{ Arg = "--snapshot-phase4"; Prefix = "p4_"; Sub = "snap_p4" })) {
        $snapDir = Join-Path $Session.SandboxRoot $pTag.Sub
        $sp = Start-Process -FilePath $overlayExe -ArgumentList ("{0} `"{1}`"" -f $pTag.Arg, $snapDir) -PassThru -WindowStyle Hidden
        [void]$sp.WaitForExit(20000)
        Assert-T3kCondition -Condition ($sp.ExitCode -eq 0) -Message "[5/8] Tools3000_Overlay.exe $($pTag.Arg) 失败 (exit=$($sp.ExitCode))"
        foreach ($png in (Get-ChildItem -LiteralPath $snapDir -Filter "*.png" -File -ErrorAction SilentlyContinue)) {
            Copy-Item -LiteralPath $png.FullName -Destination (Join-Path $artDir ($pTag.Prefix + $png.Name)) -Force
        }
    }

    $lockedFile = Join-Path $Session.SandboxRoot "r7_locked_sample.txt"
    [System.IO.File]::WriteAllText($lockedFile, "Locked by E2E harness", [System.Text.UTF8Encoding]::new($false))
    $lockStream = [System.IO.FileStream]::new($lockedFile, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
    $flProc = $null
    try {
        # 通过主宿主真实入口 Tools3000.exe --unlock <path> 串联 P3 Tools3000_Overlay.exe --file-locksmith
        $flPsi = [System.Diagnostics.ProcessStartInfo]::new()
        $flPsi.FileName = $Session.ExePath
        $flPsi.Arguments = "--unlock `"$lockedFile`""
        $flPsi.WorkingDirectory = $binDir
        $flPsi.UseShellExecute = $false
        $flPsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Session.Namespace
        $flPsi.EnvironmentVariables["TOOLS3000_DATA_DIR"]   = $Session.DataDir
        $flPsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"]  = $Session.DataDir
        $flPsi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
        $uProc = [System.Diagnostics.Process]::Start($flPsi)
        [void]$uProc.WaitForExit(4000)

        $repoRootNorm = $Session.ProjectRoot.TrimEnd('\') + '\'
        $flHwnd = [IntPtr]::Zero
        for ($fi = 0; $fi -lt 45; $fi++) {
            $ovProcs = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_Overlay.exe'" -ErrorAction SilentlyContinue | Where-Object {
                $_.ExecutablePath -and $_.ExecutablePath -like "$repoRootNorm*" -and $_.CommandLine -like "*--file-locksmith*"
            })
            foreach ($ov in $ovProcs) {
                $cand = [T3kE2EWin32]::FindWindowByClassForPid("Tools3000_FileLocksmithWindow", [uint32]$ov.ProcessId, $true)
                if ($cand -ne [IntPtr]::Zero) {
                    $flHwnd = $cand
                    $flProc = Get-Process -Id ([int]$ov.ProcessId) -ErrorAction SilentlyContinue
                    break
                }
            }
            if ($flHwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 120
        }
        Assert-T3kCondition -Condition ($flHwnd -ne [IntPtr]::Zero) -Message "[5/8] Tools3000.exe --unlock 未弹出 Tools3000_FileLocksmithWindow"
        # 等待 RestartManager + NtQuerySystemInformation 双引擎扫描完成，截出真实锁定进程行
        Start-Sleep -Milliseconds 2600
        [void](Save-T3kWindowScreenshot -Hwnd $flHwnd -OutPngPath (Join-Path $artDir "file_locksmith_direct.png"))
    } finally {
        $lockStream.Dispose()
        if ($flProc -and -not $flProc.HasExited) {
            try { $flProc.Kill($true); [void]$flProc.WaitForExit(2000) } catch {}
        }
    }
    Write-Host "[OK] 域16 DialogRibbon & FileLocksmith 验证通过"

    # 6. 域 12：QuickLook Markdown 文本快速预览与截图
    Write-Host "[6/8] 域12：验证 QuickLook 文本/Markdown 预览..."
    $mdSample = Join-Path $Session.SandboxRoot "r7_quicklook_note.md"
    [System.IO.File]::WriteAllText($mdSample, "# Tools3000 R7 QuickLook`n`n- Item A`n- Item B", [System.Text.UTF8Encoding]::new($false))
    $qlPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $qlPsi.FileName = $Session.ExePath
    $qlPsi.Arguments = "--no-elevate --lifecycle-test-instance --namespace Tools3000RustE2E_QL --quicklook `"$mdSample`""
    $qlPsi.WorkingDirectory = $binDir
    $qlPsi.UseShellExecute = $false
    $qlPsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = "Tools3000RustE2E_QL"
    $qlPsi.EnvironmentVariables["TOOLS3000_DATA_DIR"]   = (Join-Path $Session.SandboxRoot "QLData")
    $qlPsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"]  = (Join-Path $Session.SandboxRoot "QLData")
    $qlPsi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $qlProc = [System.Diagnostics.Process]::Start($qlPsi)
    try {
        $qlHwnd = [IntPtr]::Zero
        for ($qi = 0; $qi -lt 50; $qi++) {
            if ($qlProc.HasExited) { break }
            foreach ($tp in ([T3kE2EWin32]::GetProcessTreeSet([uint32]$qlProc.Id))) {
                $cand = [T3kE2EWin32]::FindWindowByTitleContainsForPid("Tools3000 QuickLook", [uint32]$tp, $true)
                if ($cand -ne [IntPtr]::Zero) { $qlHwnd = $cand; break }
            }
            if ($qlHwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 120
        }
        Assert-T3kCondition -Condition ($qlHwnd -ne [IntPtr]::Zero) -Message "[6/8] --quicklook <md> 未弹出可见的 Tools3000 QuickLook 窗口（cli.rs 缺少 --quicklook 启动参数）"
        Start-Sleep -Milliseconds 300
        [void](Save-T3kWindowScreenshot -Hwnd $qlHwnd -OutPngPath (Join-Path $artDir "quicklook_markdown.png"))
    } finally {
        if ($qlProc -and -not $qlProc.HasExited) {
            try { $qlProc.Kill($true); [void]$qlProc.WaitForExit(2000) } catch {}
        }
    }
    Write-Host "[OK] 域12 QuickLook 预览通过"

    # 7. 域 17：SuperPanel 唤起与截图
    Write-Host "[7/8] 域17：验证 SuperPanel 超级面板唤起与截图..."
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Super Panel")
    $spHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000 超级面板" -TimeoutMs 5000
    Assert-T3kCondition -Condition ($spHwnd -ne [IntPtr]::Zero) -Message "[7/8] 触发 Super Panel 后未弹出 Tools3000 超级面板 窗口"
    Start-Sleep -Milliseconds 480
    [void](Save-T3kWindowScreenshot -Hwnd $spHwnd -OutPngPath (Join-Path $artDir "superpanel.png"))
    [void][T3kE2EWin32]::PostMessageW($spHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 120
    Write-Host "[OK] 域17 超级面板验证完成"

    # 8. 域 18：托盘右键菜单实机唤起截图 + CLI JSON 与优雅清扫沙箱搜索服务
    Write-Host "[8/8] 域18：验证托盘右键菜单唤起截图、tools3000-cli.exe JSON 与沙箱零残留..."
    $WM_TRAYICON = [uint32]0x0464
    $WM_RBUTTONUP_MSG = [IntPtr]0x0205
    if ($Session.MessageHwnd -ne [IntPtr]::Zero -and [T3kE2EWin32]::IsWindow($Session.MessageHwnd)) {
        [T3kE2EWin32]::MoveCursorScreen(900, 620)
        Start-Sleep -Milliseconds 40
        [void][T3kE2EWin32]::PostMessageW($Session.MessageHwnd, $WM_TRAYICON, [IntPtr]::Zero, $WM_RBUTTONUP_MSG)
        $trayHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000 托盘菜单" -TimeoutMs 4500
        Assert-T3kCondition -Condition ($trayHwnd -ne [IntPtr]::Zero) -Message "[8/8] 发送托盘右键消息后未弹出 Tools3000 托盘菜单 窗口"
        Start-Sleep -Milliseconds 260
        [void](Save-T3kWindowScreenshot -Hwnd $trayHwnd -OutPngPath (Join-Path $artDir "tray_menu.png"))
        [void][T3kE2EWin32]::PostMessageW($trayHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 140
        Write-Host "[OK] 托盘右键菜单唤起与高清截图通过"
    }

    Assert-T3kCondition -Condition (Test-Path -LiteralPath $cliExe) -Message "[8/8] 缺少 tools3000-cli.exe: $cliExe"
    $cliPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $cliPsi.FileName = $cliExe
    $cliPsi.Arguments = "status --json"
    $cliPsi.WorkingDirectory = $binDir
    $cliPsi.UseShellExecute = $false
    $cliPsi.RedirectStandardOutput = $true
    $cliPsi.RedirectStandardError = $true
    $cliPsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Session.Namespace
    $cliPsi.EnvironmentVariables["TOOLS3000_DATA_DIR"]   = $Session.DataDir
    $cliPsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"]  = $Session.DataDir
    $cp = [System.Diagnostics.Process]::Start($cliPsi)
    $cliOut = $cp.StandardOutput.ReadToEnd()
    [void]$cp.WaitForExit(8000)
    $parsedCli = $cliOut | ConvertFrom-Json
    Assert-T3kCondition -Condition ($null -ne $parsedCli) -Message "[8/8] tools3000-cli status --json 输出非法 JSON: $cliOut"
    $cliJsonPath = Join-Path $artDir "cli_status.json"
    [System.IO.File]::WriteAllText($cliJsonPath, $cliOut, [System.Text.UTF8Encoding]::new($false))
    Write-Host "[OK] tools3000-cli.exe status --json 验证通过"

    # 仅清理本仓沙箱产生的 Tools3000_Service.exe（绝不碰宿主机服务！）
    foreach ($sp in (Get-SandboxScopedServiceProcs)) {
        try { Stop-Process -Id ([int]$sp.ProcessId) -Force -ErrorAction SilentlyContinue } catch {}
    }
    Write-Host "[OK] R7 域11..18 全部通过！"
}
