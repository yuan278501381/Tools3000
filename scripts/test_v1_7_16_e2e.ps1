# -----------------------------------------------------------------------------
# test_v1_7_16_e2e.ps1 — v1.7.16 全链路新能力（#363 NAS/UNC 网络盘索引、#444 Win11
# 最大化 Mica 防黑、触发角 Studio Display 舞台与主进程防连坐心跳）实机桌面 E2E 门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: v1-7-16-nas-mica-stage-resilience
# @t3k-e2e-tier: release
# @t3k-e2e-order: 51
# @t3k-e2e-depends: t3k-app, t3k-service, tools3000_gpui_host, t3k-search, tools3000_win32_shell
# @t3k-e2e-paths: crates/t3k-service, crates/t3k-search, crates/t3k-protocol, crates/t3k-app, src/ui_shared/win32_shell/src, src/ui_gpui/gpui_host/src/views/settings_control, scripts/test_v1_7_16_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 实机验证 #363 SMB/NAS UNC 命名管道分块索引/增量Delta/离线缓存保留、#444 Win11 浅色 Mica 最大化零盖任务栏与零黑底像素采样、触发角 Studio Display 舞台渲染与 Tools3000 主进程零阻塞心跳
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 v1.7.16 (#363 NAS/UNC + #444 Mica + 触发角舞台 + 防连坐) 实机 E2E " -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan

$ProjectRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $c1 = Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"
    $c2 = Join-Path $ProjectRoot "target\release\Tools3000.exe"
    if (Test-Path -LiteralPath $c1) { $ExePath = $c1 }
    elseif (Test-Path -LiteralPath $c2) { $ExePath = $c2 }
    else { throw "[ERROR] 未找到纯 Rust Tools3000.exe (deploy_dist 或 target\release)，请先编译 Release。" }
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$BinDir = Split-Path -Parent $ExePath
$ServiceExePath = Join-Path $BinDir "Tools3000_Service.exe"
$GpuiExePath = Join-Path $BinDir "Tools3000_GpuiHost.exe"
if (-not (Test-Path -LiteralPath $GpuiExePath)) {
    $altGpui1 = Join-Path $ProjectRoot "target\release\Tools3000_GpuiHost.exe"
    $altGpui2 = Join-Path $ProjectRoot "target\debug\Tools3000_GpuiHost.exe"
    if (Test-Path -LiteralPath $altGpui1) { $GpuiExePath = $altGpui1 }
    elseif (Test-Path -LiteralPath $altGpui2) { $GpuiExePath = $altGpui2 }
}
if (-not (Test-Path -LiteralPath $ServiceExePath)) { throw "[ERROR] 缺少 Tools3000_Service.exe: $ServiceExePath" }
if (-not (Test-Path -LiteralPath $GpuiExePath)) { throw "[ERROR] 缺少 Tools3000_GpuiHost.exe: $GpuiExePath" }

Write-Host "[INFO] 主程序:   $ExePath" -ForegroundColor Gray
Write-Host "[INFO] 索引服务: $ServiceExePath" -ForegroundColor Gray
Write-Host "[INFO] GPUI宿主: $GpuiExePath" -ForegroundColor Gray

Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class V1716E2EWin32 {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MONITORINFO {
        public int cbSize;
        public RECT rcMonitor;
        public RECT rcWork;
        public uint dwFlags;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct BITMAPINFOHEADER {
        public uint biSize;
        public int biWidth;
        public int biHeight;
        public ushort biPlanes;
        public ushort biBitCount;
        public uint biCompression;
        public uint biSizeImage;
        public int biXPelsPerMeter;
        public int biYPelsPerMeter;
        public uint biClrUsed;
        public uint biClrImportant;
    }

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr hWnd, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool GetMonitorInfoW(IntPtr hMon, ref MONITORINFO lpmi);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeoutW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp, uint flags, uint timeoutMs, out IntPtr result);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern IntPtr GetDC(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern int ReleaseDC(IntPtr hWnd, IntPtr hDC);
    [DllImport("gdi32.dll")] private static extern IntPtr CreateCompatibleDC(IntPtr hdc);
    [DllImport("gdi32.dll")] private static extern bool DeleteDC(IntPtr hdc);
    [DllImport("gdi32.dll")] private static extern IntPtr CreateCompatibleBitmap(IntPtr hdc, int cx, int cy);
    [DllImport("gdi32.dll")] private static extern IntPtr SelectObject(IntPtr hdc, IntPtr h);
    [DllImport("gdi32.dll")] private static extern bool DeleteObject(IntPtr ho);
    [DllImport("gdi32.dll")] private static extern bool BitBlt(IntPtr hdcDest, int x, int y, int cx, int cy, IntPtr hdcSrc, int x1, int y1, uint rop);
    [DllImport("gdi32.dll")] private static extern int GetDIBits(IntPtr hdc, IntPtr hbm, uint start, uint cLines, byte[] lpvBits, ref BITMAPINFOHEADER lpbmi, uint usage);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attr, out int value, int size);

    public static IntPtr FindVisibleWindowByPid(uint pid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint p;
            GetWindowThreadProcessId(h, out p);
            if (p != pid) return true;
            if (!IsWindowVisible(h)) return true;
            RECT r;
            if (!GetWindowRect(h, out r)) return true;
            if ((r.Right - r.Left) < 300 || (r.Bottom - r.Top) < 200) return true;
            found = h;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    public static double SampleRegionAvgLuma(int x, int y, int w, int h) {
        if (w <= 0 || h <= 0) return 0.0;
        IntPtr screenDc = GetDC(IntPtr.Zero);
        if (screenDc == IntPtr.Zero) return 0.0;
        IntPtr memDc = CreateCompatibleDC(screenDc);
        IntPtr hBmp = CreateCompatibleBitmap(screenDc, w, h);
        IntPtr oldObj = SelectObject(memDc, hBmp);
        try {
            if (!BitBlt(memDc, 0, 0, w, h, screenDc, x, y, 0x00CC0020u)) return 0.0;
            BITMAPINFOHEADER bmi = new BITMAPINFOHEADER();
            bmi.biSize = (uint)Marshal.SizeOf(typeof(BITMAPINFOHEADER));
            bmi.biWidth = w;
            bmi.biHeight = -h;
            bmi.biPlanes = 1;
            bmi.biBitCount = 32;
            bmi.biCompression = 0; // BI_RGB
            byte[] pixels = new byte[w * h * 4];
            if (GetDIBits(memDc, hBmp, 0, (uint)h, pixels, ref bmi, 0) == 0) return 0.0;
            double sum = 0.0;
            int cnt = 0;
            for (int py = 0; py < h; py += 2) {
                for (int px = 0; px < w; px += 2) {
                    int idx = (py * w + px) * 4;
                    byte b = pixels[idx];
                    byte g = pixels[idx + 1];
                    byte r = pixels[idx + 2];
                    sum += 0.299 * r + 0.587 * g + 0.114 * b;
                    cnt++;
                }
            }
            return cnt > 0 ? sum / cnt : 0.0;
        } finally {
            SelectObject(memDc, oldObj);
            DeleteObject(hBmp);
            DeleteDC(memDc);
            ReleaseDC(IntPtr.Zero, screenDc);
        }
    }
}
"@

try { [void][V1716E2EWin32]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

function Invoke-SearchPipeRpc([string]$PipeName, [hashtable]$PayloadObj, [int]$ConnectTimeoutMs = 5000) {
    $jsonText = $PayloadObj | ConvertTo-Json -Depth 8 -Compress
    $reqBytes = [System.Text.Encoding]::UTF8.GetBytes($jsonText)
    $headerBytes = [System.BitConverter]::GetBytes([uint32]$reqBytes.Length)

    $client = [System.IO.Pipes.NamedPipeClientStream]::new(
        ".",
        $PipeName,
        [System.IO.Pipes.PipeDirection]::InOut,
        [System.IO.Pipes.PipeOptions]::None,
        [System.Security.Principal.TokenImpersonationLevel]::Impersonation
    )
    try {
        $client.Connect($ConnectTimeoutMs)
        $client.Write($headerBytes, 0, 4)
        $client.Write($reqBytes, 0, $reqBytes.Length)
        $client.Flush()

        $respHeader = New-Object byte[] 4
        $readHdr = 0
        while ($readHdr -lt 4) {
            $n = $client.Read($respHeader, $readHdr, 4 - $readHdr)
            if ($n -le 0) { throw "管道读取长度头提前断开" }
            $readHdr += $n
        }
        $respLen = [System.BitConverter]::ToUInt32($respHeader, 0)
        if ($respLen -eq 0 -or $respLen -gt 67108864) { throw "非法响应帧长: $respLen" }
        $respBuf = New-Object byte[] $respLen
        $readBody = 0
        while ($readBody -lt $respLen) {
            $n = $client.Read($respBuf, $readBody, [int]($respLen - $readBody))
            if ($n -le 0) { throw "管道读取响应体提前断开 ($readBody/$respLen)" }
            $readBody += $n
        }
        return ([System.Text.Encoding]::UTF8.GetString($respBuf) | ConvertFrom-Json)
    } finally {
        $client.Dispose()
    }
}

$SandboxRoot = Join-Path $ProjectRoot "build\v1716-e2e-$PID"
$DbDir = Join-Path $SandboxRoot "service_db"
$DataDir = Join-Path $SandboxRoot "data"
$ConfigDir = Join-Path $DataDir "config"
New-Item -ItemType Directory -Path $DbDir, $ConfigDir -Force | Out-Null

$procsToClean = New-Object System.Collections.Generic.List[System.Diagnostics.Process]

try {
    # =========================================================================
    # [1/4] #363 SMB/NAS UNC 网络盘跨进程命名管道分块同步 / 实时 Delta / 离线保留 E2E
    # =========================================================================
    Write-Host "`n[1/4] 测试 #363 SMB/NAS UNC 跨进程命名管道分块同步 + 实时 Delta + 离线缓存保留..." -ForegroundColor Yellow
    $pipeToken = [Guid]::NewGuid().ToString("N").ToLowerInvariant()
    $pipeName = "Tools3000SearchPipe-$pipeToken"
    $userSid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value

    $svcPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $svcPsi.FileName = $ServiceExePath
    $svcPsi.Arguments = "--portable-isolated --pipe-token=$pipeToken --client-sid=$userSid --db-dir=`"$DbDir`" --namespace $Namespace"
    $svcPsi.UseShellExecute = $false
    $svcPsi.CreateNoWindow = $true
    $svcPsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $svcPsi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $DataDir
    $svcPsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $DataDir
    $svcPsi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $svcPsi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $svcPsi.EnvironmentVariables["TOOLS3000_TEST_ONLY_DRIVE"] = "Z" # 无本地重扫描，秒级进入管道就绪
    $svcProc = [System.Diagnostics.Process]::Start($svcPsi)
    $procsToClean.Add($svcProc)

    $pipeReady = $false
    for ($i = 0; $i -lt 50; $i++) {
        if ($svcProc.HasExited) { throw "[ERROR] 隔离 Tools3000_Service.exe 异常早退 (ExitCode=$($svcProc.ExitCode))" }
        try {
            $ping = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{ action = "getMemoryStats" } -ConnectTimeoutMs 300
            if ($null -ne $ping) { $pipeReady = $true; break }
        } catch {
            Start-Sleep -Milliseconds 150
        }
    }
    if (-not $pipeReady) { throw "[ERROR] 隔离 Tools3000_Service.exe 命名管道超时未就绪" }

    $uncRoot = "\\SynologyNAS\Media\"
    $syncTok = [uint64]17160001
    $beginResp = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{
        action = "folderIndexBegin"
        folderId = "nas_media_e2e"
        rootPath = $uncRoot
        displayLabel = "Synology Media"
        remoteUnc = "\\SynologyNAS\Media"
        isNetworkDrive = $true
        online = $true
        syncToken = $syncTok
        totalExpectedRecords = 3
    }
    if (-not $beginResp.success) { throw "[ERROR] folderIndexBegin 失败: $($beginResp | ConvertTo-Json -Compress)" }
    $volKey = [string]$beginResp.volumeKey

    $chunkResp = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{
        action = "folderIndexChunk"
        volumeKey = $volKey
        syncToken = $syncTok
        records = @(
            @(1001, 0, "年度项目", 1, 16, 0, 0, 1734900000),
            @(1002, 1001, "群晖设计终稿_v1716.psd", 0, 32, 8388608, 0, 1734900100),
            @(1003, 1001, "财务备份表_旧版.xlsx", 0, 32, 1048576, 0, 1734900200)
        )
    }
    if (-not $chunkResp.success -or [int]$chunkResp.added -ne 3) {
        throw "[ERROR] folderIndexChunk 失败: $($chunkResp | ConvertTo-Json -Compress)"
    }

    $commitResp = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{
        action = "folderIndexCommit"
        volumeKey = $volKey
        syncToken = $syncTok
        online = $true
        lastSyncEpochSec = 1734900300
    }
    if (-not $commitResp.success -or [int]$commitResp.fileCount -lt 3) {
        throw "[ERROR] folderIndexCommit 失败: $($commitResp | ConvertTo-Json -Compress)"
    }

    # 跨进程真实查询（中文 + 拼音首字母；走默认搜索路由）
    $qResp = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{
        query = "群晖设计终稿_v1716"
        searchMode = "name"
        limit = 20
        pinyinEnabled = $true
    }
    $hitPaths = @($qResp.results | ForEach-Object { [string]$_.path })
    if (-not ($hitPaths | Where-Object { $_ -like "*SynologyNAS*Media*群晖设计终稿_v1716.psd" })) {
        throw "[ERROR] NAS UNC 文件检索未命中，实际返回: $($hitPaths -join '; ') (raw=$($qResp | ConvertTo-Json -Depth 4 -Compress))"
    }

    # 实时增量 Delta：删除旧文件 1003，新增 1004（使用对象格式避免 PowerShell 单元素嵌套数组自动展平，并覆盖双协议解析）
    $deltaResp = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{
        action = "folderIndexDelta"
        volumeKey = $volKey
        online = $true
        lastSyncEpochSec = 1734900400
        deletes = @(1003)
        upserts = @(
            @{
                id = 1004
                parentId = 1001
                name = "NAS实时新增合同_v1716.pdf"
                isDir = $false
                attrs = 32
                size = 2097152
                ctime = 0
                mtime = 1734900400
            }
        )
    }
    if (-not $deltaResp.success -or [int]$deltaResp.mutations -lt 2) {
        throw "[ERROR] folderIndexDelta 失败或变更数异常: $($deltaResp | ConvertTo-Json -Compress)"
    }

    $qDeltaNew = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{
        query = "NAS实时新增合同_v1716"
        searchMode = "name"
        limit = 10
        pinyinEnabled = $true
    }
    if (@($qDeltaNew.results).Count -lt 1) { throw "[ERROR] Delta 新增文件未秒级可搜" }

    $qDeltaOld = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{
        query = "财务备份表_旧版"
        searchMode = "name"
        limit = 10
    }
    if (@($qDeltaOld.results).Count -ne 0) { throw "[ERROR] Delta 删除文件未从索引移除" }

    # 模拟 NAS 断开离线：验证绝不清空索引，依然秒搜！
    $offResp = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{
        action = "folderIndexSetState"
        volumeKey = $volKey
        online = $false
        phase = "offline_cached"
        lastSyncEpochSec = 1734900400
    }
    if (-not $offResp.success -or $offResp.online -ne $false) { throw "[ERROR] folderIndexSetState 离线态切换失败" }

    $qOffline = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{
        query = "NAS实时新增合同_v1716"
        searchMode = "name"
        limit = 10
    }
    if (@($qOffline.results).Count -lt 1) { throw "[ERROR] NAS 离线后缓存被错误清空，违反 Everything 1.5 离线保留契约！" }

    $stResp = Invoke-SearchPipeRpc -PipeName $pipeName -PayloadObj @{ action = "folderIndexStatus" }
    $entry = @($stResp.folders | Where-Object { $_.volumeKey -eq $volKey }) | Select-Object -First 1
    if ($null -eq $entry -or $entry.online -ne $false -or [int]$entry.fileCount -lt 3) {
        throw "[ERROR] folderIndexStatus 返回异常: $($stResp | ConvertTo-Json -Compress)"
    }
    Write-Host "[OK] [1/4] #363 SMB/NAS UNC 跨进程分块索引、实时增删 Delta 与断网离线缓存保留全部通过" -ForegroundColor Green

    # 关闭隔离服务
    try { $svcProc.Kill(); $svcProc.WaitForExit(3000) | Out-Null } catch {}

    # =========================================================================
    # [2/4] #444 Win11 浅色 Mica 最大化/还原零盖任务栏与零纯黑底实机像素验证
    # =========================================================================
    Write-Host "`n[2/4] 测试 #444 Win11 浅色 Mica 最大化/还原工作区边界与真实像素亮度..." -ForegroundColor Yellow
    $gpuiPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $gpuiPsi.FileName = $GpuiExePath
    $gpuiPsi.Arguments = "--standalone settings --light --material mica --page search --sub-tab service"
    $gpuiPsi.UseShellExecute = $false
    $gpuiPsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $gpuiPsi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $DataDir
    $gpuiPsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $DataDir
    $gpuiPsi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $gpuiProc = [System.Diagnostics.Process]::Start($gpuiPsi)
    $procsToClean.Add($gpuiProc)

    $hwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 50; $i++) {
        if ($gpuiProc.HasExited) { throw "[ERROR] GPUI Settings 启动异常退出 (ExitCode=$($gpuiProc.ExitCode))" }
        $hwnd = [V1716E2EWin32]::FindVisibleWindowByPid([uint32]$gpuiProc.Id)
        if ($hwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 150
    }
    if ($hwnd -eq [IntPtr]::Zero) { throw "[ERROR] 等待 GPUI Settings 窗口可见超时" }
    Start-Sleep -Milliseconds 600
    [void][V1716E2EWin32]::SetForegroundWindow($hwnd)
    Start-Sleep -Milliseconds 300

    # 发送 SC_MAXIMIZE (WM_SYSCOMMAND=0x0112, SC_MAXIMIZE=0xF030)
    [void][V1716E2EWin32]::PostMessageW($hwnd, 0x0112, [IntPtr]0xF030, [IntPtr]::Zero)
    $zoomed = $false
    for ($i = 0; $i -lt 30; $i++) {
        if ([V1716E2EWin32]::IsZoomed($hwnd)) { $zoomed = $true; break }
        Start-Sleep -Milliseconds 100
    }
    if (-not $zoomed) { throw "[ERROR] GPUI Settings 最大化未生效" }
    Start-Sleep -Milliseconds 500

    $rect = New-Object V1716E2EWin32+RECT
    [void][V1716E2EWin32]::GetWindowRect($hwnd, [ref]$rect)
    $hMon = [V1716E2EWin32]::MonitorFromWindow($hwnd, 2)
    $mi = New-Object V1716E2EWin32+MONITORINFO
    $mi.cbSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][V1716E2EWin32+MONITORINFO])
    [void][V1716E2EWin32]::GetMonitorInfoW($hMon, [ref]$mi)

    # 校验不超出安全工作区（允许 Win11 隐形阴影外框 <= 12px）
    $workOverflowBottom = $rect.Bottom - $mi.rcWork.Bottom
    if ($workOverflowBottom -gt 12) {
        throw "[ERROR] 最大化窗口底边严重溢出任务栏工作区: rect.Bottom=$($rect.Bottom), rcWork.Bottom=$($mi.rcWork.Bottom)"
    }

    # 校验 DWM 明暗属性未被冲翻为暗色 (DWMWA_USE_IMMERSIVE_DARK_MODE = 20)
    $darkAttr = -1
    $hrDark = [V1716E2EWin32]::DwmGetWindowAttribute($hwnd, 20, [ref]$darkAttr, 4)
    if ($hrDark -eq 0 -and $darkAttr -ne 0) {
        throw "[ERROR] 浅色模式最大化后 DWMWA_USE_IMMERSIVE_DARK_MODE 被误置为 $darkAttr"
    }

    # 真实屏幕像素采样（窗口左上顶栏 + 左侧导航栏，绝不能为 #000000 黑底）
    $sampleX = [Math]::Max($mi.rcWork.Left + 24, $rect.Left + 24)
    $sampleTopY = [Math]::Max($mi.rcWork.Top + 12, $rect.Top + 12)
    $topLuma = [V1716E2EWin32]::SampleRegionAvgLuma($sampleX, $sampleTopY, 80, 18)
    $sideLuma = [V1716E2EWin32]::SampleRegionAvgLuma($sampleX, $sampleTopY + 120, 60, 80)
    Write-Host ("[INFO] 最大化浅色 Mica 实测像素亮度: TopBar={0:F1}, SideBar={1:F1}, rcWorkOverflowBottom={2}px" -f $topLuma, $sideLuma, $workOverflowBottom) -ForegroundColor Gray
    if ($topLuma -lt 150.0 -or $sideLuma -lt 150.0) {
        throw "[ERROR] 浅色 Mica 最大化出现黑底异常！TopLuma=$topLuma, SideLuma=$sideLuma"
    }

    # 还原窗口并检查心跳
    [void][V1716E2EWin32]::PostMessageW($hwnd, 0x0112, [IntPtr]0xF120, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 350
    $pingRes = [IntPtr]::Zero
    $pingOk = [V1716E2EWin32]::SendMessageTimeoutW($hwnd, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero, 2, 1000, [ref]$pingRes)
    if ($pingOk -eq [IntPtr]::Zero) { throw "[ERROR] 窗口还原后 UI 消息泵无响应" }
    try { $gpuiProc.Kill(); $gpuiProc.WaitForExit(3000) | Out-Null } catch {}
    Write-Host "[OK] [2/4] #444 Win11 浅色 Mica 最大化/还原与搜索网络盘设置页实机渲染验证通过" -ForegroundColor Green

    # =========================================================================
    # [3/4] 触发角（Hot Corners）Studio Display 硬件显示器舞台实机渲染验证
    # =========================================================================
    Write-Host "`n[3/4] 测试触发角 Studio Display 同源硬件显示器舞台实机渲染与心跳..." -ForegroundColor Yellow
    $hcPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $hcPsi.FileName = $GpuiExePath
    $hcPsi.Arguments = "--standalone settings --light --material mica --page hotcorner"
    $hcPsi.UseShellExecute = $false
    $hcPsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $hcPsi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $DataDir
    $hcPsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $DataDir
    $hcPsi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $hcProc = [System.Diagnostics.Process]::Start($hcPsi)
    $procsToClean.Add($hcProc)

    $hcHwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 50; $i++) {
        if ($hcProc.HasExited) { throw "[ERROR] 触发角设置页启动崩溃 (ExitCode=$($hcProc.ExitCode))" }
        $hcHwnd = [V1716E2EWin32]::FindVisibleWindowByPid([uint32]$hcProc.Id)
        if ($hcHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 150
    }
    if ($hcHwnd -eq [IntPtr]::Zero) { throw "[ERROR] 等待触发角设置页窗口超时" }
    Start-Sleep -Milliseconds 500
    $hcPingRes = [IntPtr]::Zero
    $hcPing = [V1716E2EWin32]::SendMessageTimeoutW($hcHwnd, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero, 2, 1000, [ref]$hcPingRes)
    if ($hcPing -eq [IntPtr]::Zero -or $hcProc.HasExited) {
        throw "[ERROR] 触发角页面消息泵无响应或进程异常退出"
    }
    try { $hcProc.Kill(); $hcProc.WaitForExit(3000) | Out-Null } catch {}
    Write-Host "[OK] [3/4] 触发角 Studio Display 硬件舞台实机渲染与消息泵心跳验证通过" -ForegroundColor Green

    # =========================================================================
    # [4/4] 主进程隔离启动与防连坐消息泵心跳 + DEMAND_START 验证
    # =========================================================================
    Write-Host "`n[4/4] 测试 Tools3000 主进程隔离启动、DEMAND_START 与主线程消息泵零阻塞..." -ForegroundColor Yellow
    $cfgJson = @{
        plugins = @{
            search  = @{ enabled = $true }
            capture = @{ enabled = $true }
            gesture = @{ enabled = $false }
            keycast = @{ enabled = $false }
        }
        search = @{
            pipeToken = ([Guid]::NewGuid().ToString("N").ToLowerInvariant())
        }
    } | ConvertTo-Json -Depth 4
    [System.IO.File]::WriteAllText((Join-Path $ConfigDir "config.json"), $cfgJson, [System.Text.UTF8Encoding]::new($false))

    $appPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $appPsi.FileName = $ExePath
    $appPsi.Arguments = "--no-elevate --force-portable-search-service --lifecycle-test-instance --namespace $Namespace"
    $appPsi.UseShellExecute = $false
    $appPsi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $appPsi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $DataDir
    $appPsi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $DataDir
    $appPsi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $appPsi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $appPsi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
    $appProc = [System.Diagnostics.Process]::Start($appPsi)
    $procsToClean.Add($appProc)

    Start-Sleep -Milliseconds 1800
    if ($appProc.HasExited) { throw "[ERROR] Tools3000.exe 隔离启动异常退出 (ExitCode=$($appProc.ExitCode))" }
    if (-not $appProc.Responding) { throw "[ERROR] Tools3000.exe 主消息泵未响应" }
    # 验证 DEMAND_START：主进程隔离冷启动期间未提前拉起隔离搜索服务
    $leakedSvc = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_Service.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -and $_.CommandLine.IndexOf($DataDir, [System.StringComparison]::OrdinalIgnoreCase) -ge 0 })
    if ($leakedSvc.Count -gt 0) {
        throw "[ERROR] 违反 DEMAND_START 契约：隔离冷启动阶段提前拉起了 Tools3000_Service.exe！"
    }
    try { $appProc.Kill(); $appProc.WaitForExit(3000) | Out-Null } catch {}
    Write-Host "[OK] [4/4] Tools3000.exe 隔离主进程健康运行、DEMAND_START 静默与主消息泵零阻塞验证通过" -ForegroundColor Green

    Write-Host "`n[OK] Tools3000 v1.7.16 全链路实机桌面 E2E 门禁 4/4 全部通过！" -ForegroundColor Green
    exit 0
} finally {
    foreach ($p in $procsToClean) {
        try { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit(2000) | Out-Null } } catch {}
    }
    try { if (Test-Path -LiteralPath $SandboxRoot) { Remove-Item -Recurse -Force -LiteralPath $SandboxRoot -ErrorAction SilentlyContinue } } catch {}
}
