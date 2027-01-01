# -----------------------------------------------------------------------------
# test_fault_isolation_e2e.ps1 — L3 物理进程隔离故障注入与毫秒级自愈 E2E 门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: fault-isolation-resilience
# @t3k-e2e-tier: release
# @t3k-e2e-order: 56
# @t3k-e2e-depends: t3k-app, tools3000_gpui_host, t3k-overlay-host, t3k-media-worker, t3k-service
# @t3k-e2e-paths: crates/t3k-app/src/supervisor.rs, crates/t3k-app/src/managed_registry.rs, crates/t3k-overlay-host/src/main.rs, crates/t3k-media-worker/src/watchdog.rs, scripts/test_fault_isolation_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 在 TOOLS3000_RUNTIME_NS=Tools3000RustE2E 下依次强杀沙箱 P2/P3/P4/P5 PID，实锤 P1 主核 0 崩溃、其余功能 0 连坐、P3 快速重建与 0 跨目录误杀
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 L3 故障注入与物理进程隔离自愈 (P2/P3/P4/P5 依次强杀) 实机 E2E " -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan

$ProjectRoot = (Resolve-Path -LiteralPath (Split-Path -Parent $PSScriptRoot)).Path
$RepoNorm = $ProjectRoot.Replace('/', '\').TrimEnd('\') + '\'

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $candidates = @(
        (Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"),
        (Join-Path $ProjectRoot "target\release\Tools3000.exe")
    ) | Where-Object { Test-Path -LiteralPath $_ } |
        ForEach-Object { Get-Item -LiteralPath $_ } |
        Sort-Object LastWriteTimeUtc -Descending
    if ($candidates.Count -gt 0) { $ExePath = $candidates[0].FullName }
    else { throw "[ERROR] 未找到纯 Rust Tools3000.exe (deploy_dist 或 target\release)，请先编译或部署。" }
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$BinDir = Split-Path -Parent $ExePath
$BinNorm = $BinDir.Replace('/', '\').TrimEnd('\') + '\'
$WorkerExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_Worker.exe"))
$ServiceExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_Service.exe"))
$OverlayExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_Overlay.exe"))

foreach ($req in @($WorkerExePath, $ServiceExePath, $OverlayExePath)) {
    if (-not (Test-Path -LiteralPath $req -PathType Leaf)) {
        throw "[ERROR] 缺少必需纯 Rust 产物: $req"
    }
}

Write-Host "[INFO] P1 主程序: $ExePath" -ForegroundColor Gray
Write-Host "[INFO] 隔离前缀:  $BinNorm (ns=$Namespace)" -ForegroundColor Gray

if (-not ("FaultIsoE2EWin32" -as [type])) {
    Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class FaultIsoE2EWin32 {
    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
    public const uint WM_CLOSE = 0x0010;
    public const uint WM_NULL = 0x0000;
    public const uint WM_KEYDOWN = 0x0100;
    public const uint WM_KEYUP = 0x0101;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_TOOLS3000_SHOW_SETTINGS = 0x8065;
    public const uint SMTO_ABORTIFHUNG = 0x0002;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct PROCESSENTRY32W {
        public uint dwSize;
        public uint cntUsage;
        public uint th32ProcessID;
        public IntPtr th32DefaultHeapID;
        public uint th32ModuleID;
        public uint cntThreads;
        public uint th32ParentProcessID;
        public int pcPriClassBase;
        public uint dwFlags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)]
        public string szExeFile;
    }

    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr CreateToolhelp32Snapshot(uint dwFlags, uint th32ProcessID);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern bool Process32FirstW(IntPtr hSnapshot, ref PROCESSENTRY32W lppe);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern bool Process32NextW(IntPtr hSnapshot, ref PROCESSENTRY32W lppe);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool CloseHandle(IntPtr hObject);

    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr SendMessageTimeoutW(IntPtr hWnd, uint msg, UIntPtr wp, IntPtr lp, uint flags, uint timeoutMs, out UIntPtr res);

    [DllImport("user32.dll", SetLastError = true)] public static extern bool OpenClipboard(IntPtr hWndNewOwner);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool CloseClipboard();
    [DllImport("user32.dll", SetLastError = true)] public static extern bool EmptyClipboard();
    [DllImport("user32.dll", SetLastError = true)] public static extern IntPtr SetClipboardData(uint uFormat, IntPtr hMem);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr GlobalAlloc(uint uFlags, UIntPtr dwBytes);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr GlobalLock(IntPtr hMem);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool GlobalUnlock(IntPtr hMem);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr GlobalFree(IntPtr hMem);

    public static bool SetClipboardBitmapDIB(int width, int height) {
        const uint CF_DIB = 8;
        const uint GMEM_MOVEABLE = 0x0002;
        int stride = width * 4;
        int headerSize = 40;
        int totalBytes = headerSize + stride * height;
        byte[] dib = new byte[totalBytes];
        BitConverter.GetBytes(headerSize).CopyTo(dib, 0);
        BitConverter.GetBytes(width).CopyTo(dib, 4);
        BitConverter.GetBytes(-height).CopyTo(dib, 8);
        BitConverter.GetBytes((ushort)1).CopyTo(dib, 12);
        BitConverter.GetBytes((ushort)32).CopyTo(dib, 14);
        BitConverter.GetBytes(stride * height).CopyTo(dib, 20);
        for (int y = 0; y < height; y++) {
            for (int x = 0; x < width; x++) {
                int off = headerSize + y * stride + x * 4;
                dib[off] = (byte)(30 + (x % 180));
                dib[off + 1] = (byte)(90 + (y % 120));
                dib[off + 2] = 220;
                dib[off + 3] = 255;
            }
        }
        for (int attempt = 0; attempt < 10; attempt++) {
            if (OpenClipboard(IntPtr.Zero)) {
                bool ok = false;
                try {
                    if (EmptyClipboard()) {
                        IntPtr hMem = GlobalAlloc(GMEM_MOVEABLE, (UIntPtr)totalBytes);
                        if (hMem != IntPtr.Zero) {
                            IntPtr ptr = GlobalLock(hMem);
                            if (ptr != IntPtr.Zero) {
                                Marshal.Copy(dib, 0, ptr, totalBytes);
                                GlobalUnlock(hMem);
                                if (SetClipboardData(CF_DIB, hMem) != IntPtr.Zero) ok = true;
                                else GlobalFree(hMem);
                            } else {
                                GlobalFree(hMem);
                            }
                        }
                    }
                } finally {
                    CloseClipboard();
                }
                if (ok) return true;
            }
            System.Threading.Thread.Sleep(30);
        }
        return false;
    }

    public static HashSet<uint> GetProcessTreeSet(uint rootPid) {
        var visited = new HashSet<uint>();
        if (rootPid == 0) return visited;
        visited.Add(rootPid);
        IntPtr snap = CreateToolhelp32Snapshot(0x00000002u, 0u);
        if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return visited;
        try {
            var pairs = new List<KeyValuePair<uint, uint>>();
            var pe = new PROCESSENTRY32W();
            pe.dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32W));
            if (Process32FirstW(snap, ref pe)) {
                do {
                    pairs.Add(new KeyValuePair<uint, uint>(pe.th32ProcessID, pe.th32ParentProcessID));
                } while (Process32NextW(snap, ref pe));
            }
            bool changed = true;
            while (changed) {
                changed = false;
                foreach (var kv in pairs) {
                    if (kv.Key != 0 && !visited.Contains(kv.Key) && visited.Contains(kv.Value)) {
                        visited.Add(kv.Key);
                        changed = true;
                    }
                }
            }
        } finally {
            CloseHandle(snap);
        }
        return visited;
    }

    public static IntPtr FindMessageWindowForPid(uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (pid != targetPid) return true;
            var sb = new StringBuilder(160);
            GetClassNameW(h, sb, sb.Capacity);
            if (sb.ToString().IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowByClassInTree(string className, uint rootPid) {
        var tree = GetProcessTreeSet(rootPid);
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (!IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (!tree.Contains(pid)) return true;
            var sb = new StringBuilder(160);
            GetClassNameW(h, sb, sb.Capacity);
            if (string.Equals(sb.ToString(), className, StringComparison.Ordinal)) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowForPid(uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (!IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (pid == targetPid) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static bool IsWindowResponsive(IntPtr hWnd, uint timeoutMs) {
        if (hWnd == IntPtr.Zero) return false;
        UIntPtr res;
        return SendMessageTimeoutW(hWnd, WM_NULL, UIntPtr.Zero, IntPtr.Zero, SMTO_ABORTIFHUNG, timeoutMs, out res) != IntPtr.Zero;
    }
}
"@
}

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw "[FAIL] 断言失败: $Message" }
    Write-Host "  [OK] $Message" -ForegroundColor Green
}

function Get-SandboxChildProcesses {
    param(
        [Parameter(Mandatory = $true)][int]$ParentPid,
        [Parameter(Mandatory = $true)][string]$ExeFileName
    )
    return @(Get-CimInstance Win32_Process -Filter "Name = '$ExeFileName' AND ParentProcessId = $ParentPid" -ErrorAction SilentlyContinue | Where-Object {
        $ep = [string]$_.ExecutablePath
        (-not [string]::IsNullOrWhiteSpace($ep)) -and $ep.Replace('/', '\').StartsWith($BinNorm, [System.StringComparison]::OrdinalIgnoreCase)
    })
}

function Stop-SandboxPidStrict {
    param(
        [Parameter(Mandatory = $true)][int]$TargetPid,
        [Parameter(Mandatory = $true)][string]$ExpectedExeName
    )
    $cim = Get-CimInstance Win32_Process -Filter "ProcessId = $TargetPid" -ErrorAction SilentlyContinue
    if (-not $cim) { return }
    $ep = [string]$cim.ExecutablePath
    if ([string]::IsNullOrWhiteSpace($ep) -or
        -not $ep.Replace('/', '\').StartsWith($BinNorm, [System.StringComparison]::OrdinalIgnoreCase) -or
        -not ([System.IO.Path]::GetFileName($ep)).Equals($ExpectedExeName, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "[SECURITY] 拒绝强杀非沙箱归属进程 PID=$TargetPid ($ep)"
    }
    Stop-Process -Id $TargetPid -Force -ErrorAction Stop
}

function Get-IdleHotkeys {
    param([int]$Count = 2)
    $mods = [uint32](0x0001 -bor 0x0002 -bor 0x0004 -bor 0x4000)
    $picked = [System.Collections.Generic.List[string]]::new()
    foreach ($cand in @(
        @{ Text = "Ctrl+Alt+Shift+F24"; Vk = [uint32]0x87 },
        @{ Text = "Ctrl+Alt+Shift+F23"; Vk = [uint32]0x86 },
        @{ Text = "Ctrl+Alt+Shift+F22"; Vk = [uint32]0x85 },
        @{ Text = "Ctrl+Alt+Shift+F21"; Vk = [uint32]0x84 }
    )) {
        if ([FaultIsoE2EWin32]::RegisterHotKey([IntPtr]::Zero, 0x7450 + $picked.Count, $mods, $cand.Vk)) {
            [void][FaultIsoE2EWin32]::UnregisterHotKey([IntPtr]::Zero, 0x7450 + $picked.Count)
            $picked.Add($cand.Text)
            if ($picked.Count -ge $Count) { break }
        }
    }
    while ($picked.Count -lt $Count) {
        $picked.Add(("Ctrl+Alt+Shift+F{0}" -f (24 - $picked.Count)))
    }
    return @($picked)
}

function Read-LogTextSafe([string]$LogDir) {
    $chunks = [System.Collections.Generic.List[string]]::new()
    foreach ($lf in @(Get-ChildItem -LiteralPath $LogDir -Filter "*.log" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTimeUtc -Descending)) {
        try {
            $fs = [System.IO.FileStream]::new($lf.FullName, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
            $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
            try { $chunks.Add($sr.ReadToEnd()) } finally { $sr.Dispose(); $fs.Dispose() }
        } catch {}
    }
    return ($chunks -join "`n")
}

$WorkRoot = Join-Path $ProjectRoot ("build\fault-isolation-e2e-" + $PID)
$LocalDir = Join-Path $WorkRoot "LocalAppData"
$RoamDir  = Join-Path $WorkRoot "RoamingAppData"
$DataDir  = Join-Path $WorkRoot "Tools3000Data"
$CfgDir   = Join-Path $DataDir "config"
$LogDir   = Join-Path $DataDir "logs"
$SvcDbDir = Join-Path $WorkRoot "service_db"
New-Item -ItemType Directory -Path $LocalDir, $RoamDir, $DataDir, $CfgDir, $LogDir, $SvcDbDir -Force | Out-Null

$PipeToken = [Guid]::NewGuid().ToString("N").ToLowerInvariant()
$IdleHks = Get-IdleHotkeys -Count 2
$ShotHotkey = $IdleHks[0]
$PinPasteHotkey = $IdleHks[1]
$cfgJson = @{
    general = @{ language = "zh-CN"; checkUpdates = $false; autoStart = $false }
    plugins = @{
        capture = @{ enabled = $true }
        search  = @{ enabled = $true }
        gesture = @{ enabled = $false }
        keycast = @{ enabled = $false }
    }
    hotkeys = @{
        Screenshot  = $ShotHotkey
        "Pin Paste" = $PinPasteHotkey
    }
    search = @{
        pipeToken = $PipeToken
    }
} | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText((Join-Path $CfgDir "config.json"), $cfgJson, [System.Text.UTF8Encoding]::new($false))

$mainProc = $null
$extraProcs = New-Object 'System.Collections.Generic.List[System.Diagnostics.Process]'
$ocrPipeServer = $null

try {
    # =========================================================================
    # Stage 1: 启动沙箱 P1 (Tools3000.exe) 并确认消息泵与隔离命名空间就绪
    # =========================================================================
    Write-Host "`n[Stage 1/5] 启动隔离沙箱 P1 (Tools3000.exe, ns=$Namespace)..." -ForegroundColor Yellow
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.Arguments = "--no-elevate --force-portable-search-service --lifecycle-test-instance --namespace $Namespace"
    $psi.WorkingDirectory = $BinDir
    $psi.UseShellExecute = $false
    $psi.Environment["LOCALAPPDATA"] = $LocalDir
    $psi.Environment["APPDATA"] = $RoamDir
    $psi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi.Environment["TOOLS3000_DATA_DIR"] = $DataDir
    $psi.Environment["TOOLS3000_DATA_ROOT"] = $DataDir
    $psi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi.Environment["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi.Environment["TOOLS3000_TEST_MODE"] = "1"
    $psi.Environment["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
    $mainProc = [System.Diagnostics.Process]::Start($psi)

    $msgHwnd = [IntPtr]::Zero
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt 12000) {
        if ($mainProc.HasExited) { throw "[FAIL] P1 启动即崩溃退出 (ExitCode=$($mainProc.ExitCode))" }
        $msgHwnd = [FaultIsoE2EWin32]::FindMessageWindowForPid([uint32]$mainProc.Id)
        if ($msgHwnd -ne [IntPtr]::Zero -and [FaultIsoE2EWin32]::IsWindowResponsive($msgHwnd, 500)) { break }
        Start-Sleep -Milliseconds 80
    }
    Assert-True ($msgHwnd -ne [IntPtr]::Zero) "P1 主核消息窗口就绪 (PID=$($mainProc.Id))"

    # =========================================================================
    # Stage 2: 注入 P2 崩溃 (强杀 Tools3000_GpuiHost.exe) -> 验证 P1 0 崩溃 + P2 自愈重建
    # =========================================================================
    Write-Host "`n[Stage 2/5] 故障注入 P2: 强杀沙箱 Tools3000_GpuiHost.exe..." -ForegroundColor Yellow
    [void][FaultIsoE2EWin32]::PostMessageW($msgHwnd, [FaultIsoE2EWin32]::WM_TOOLS3000_SHOW_SETTINGS, [IntPtr]::Zero, [IntPtr]::Zero)
    $p2Pid = 0
    $swP2 = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swP2.ElapsedMilliseconds -lt 12000) {
        $p2List = @(Get-SandboxChildProcesses -ParentPid $mainProc.Id -ExeFileName "Tools3000_GpuiHost.exe")
        if ($p2List.Count -gt 0) {
            $candId = [int]$p2List[0].ProcessId
            if ([FaultIsoE2EWin32]::FindVisibleWindowForPid([uint32]$candId) -ne [IntPtr]::Zero) {
                $p2Pid = $candId
                break
            }
        }
        Start-Sleep -Milliseconds 100
    }
    Assert-True ($p2Pid -gt 0) "沙箱 P2 (Tools3000_GpuiHost.exe) 设置窗已拉起 (PID=$p2Pid)"

    Stop-SandboxPidStrict -TargetPid $p2Pid -ExpectedExeName "Tools3000_GpuiHost.exe"
    Start-Sleep -Milliseconds 250
    Assert-True ((-not $mainProc.HasExited) -and [FaultIsoE2EWin32]::IsWindowResponsive($msgHwnd, 1500)) `
        "P2 被强杀后 P1 主核 0 崩溃且消息循环持续响应"

    [void][FaultIsoE2EWin32]::PostMessageW($msgHwnd, [FaultIsoE2EWin32]::WM_TOOLS3000_SHOW_SETTINGS, [IntPtr]::Zero, [IntPtr]::Zero)
    $p2RebuiltPid = 0
    $swRebuildP2 = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swRebuildP2.ElapsedMilliseconds -lt 12000) {
        $p2List2 = @(Get-SandboxChildProcesses -ParentPid $mainProc.Id -ExeFileName "Tools3000_GpuiHost.exe")
        foreach ($item in $p2List2) {
            $cid = [int]$item.ProcessId
            if ($cid -ne $p2Pid -and [FaultIsoE2EWin32]::FindVisibleWindowForPid([uint32]$cid) -ne [IntPtr]::Zero) {
                $p2RebuiltPid = $cid
                break
            }
        }
        if ($p2RebuiltPid -gt 0) { break }
        Start-Sleep -Milliseconds 100
    }
    Assert-True ($p2RebuiltPid -gt 0) "P2 故障后按需自愈重建成功 (oldPid=$p2Pid -> newPid=$p2RebuiltPid)"

    # =========================================================================
    # Stage 3: 创建活跃 PinWindow -> 强杀 P3 (Tools3000_Overlay.exe) ->
    #          验证 P1/P2 0 连坐 + 自动 overlay.restoreLedger (<= 50ms) 无手工重触发原地恢复 PinWindow
    # =========================================================================
    Write-Host "`n[Stage 3/5] 故障注入 P3: 创建活跃 PinWindow 后强杀沙箱 Tools3000_Overlay.exe..." -ForegroundColor Yellow
    $pinHkId = -1
    $swHk = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swHk.ElapsedMilliseconds -lt 8000) {
        $lt = Read-LogTextSafe -LogDir $LogDir
        $m = [regex]::Matches($lt, 'name=(?:Pin Paste|Pin From Clipboard),\s*def=.*\bid=(\d+)')
        if ($m.Count -gt 0) { $pinHkId = [int]$m[$m.Count - 1].Groups[1].Value; break }
        Start-Sleep -Milliseconds 100
    }
    Assert-True ($pinHkId -ge 0) "Pin Paste 热键注册完成 (id=$pinHkId)"

    Assert-True ([FaultIsoE2EWin32]::SetClipboardBitmapDIB(320, 240)) "写入 320x240 测试位图到系统剪贴板"
    Start-Sleep -Milliseconds 80

    [void][FaultIsoE2EWin32]::PostMessageW($msgHwnd, [FaultIsoE2EWin32]::WM_HOTKEY, [IntPtr]$pinHkId, [IntPtr]::Zero)
    $pinHwnd = [IntPtr]::Zero
    $p3Pid = 0
    $swP3 = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swP3.ElapsedMilliseconds -lt 8000) {
        $p3List = @(Get-SandboxChildProcesses -ParentPid $mainProc.Id -ExeFileName "Tools3000_Overlay.exe")
        if ($p3List.Count -gt 0) {
            $p3Pid = [int]$p3List[0].ProcessId
            $pinHwnd = [FaultIsoE2EWin32]::FindVisibleWindowByClassInTree("Tools3000_PinWindow", [uint32]$mainProc.Id)
            if ($pinHwnd -ne [IntPtr]::Zero) { break }
        }
        Start-Sleep -Milliseconds 50
    }
    Assert-True ($p3Pid -gt 0 -and $pinHwnd -ne [IntPtr]::Zero) "沙箱 P3 (Tools3000_Overlay.exe) 已拉起并显示活跃贴图 Tools3000_PinWindow (PID=$p3Pid)"

    # 等待 P1 收到 pin.upsertBgraFrame 上账完毕，确保 OverlaySessionLedger 已登记活跃贴图
    Start-Sleep -Milliseconds 300
    $preCrashLogLen = (Read-LogTextSafe -LogDir $LogDir).Length

    Stop-SandboxPidStrict -TargetPid $p3Pid -ExpectedExeName "Tools3000_Overlay.exe"

    # 不发送任何人工热键！直接校验 P1 退出监视看门狗自动拉起新 P3 并经 overlay.restoreLedger 原地重建 PinWindow
    $autoRebuildSw = [System.Diagnostics.Stopwatch]::StartNew()
    $p3RebuiltPid = 0
    $pinRestoredHwnd = [IntPtr]::Zero
    while ($autoRebuildSw.ElapsedMilliseconds -lt 6000) {
        $p3List2 = @(Get-SandboxChildProcesses -ParentPid $mainProc.Id -ExeFileName "Tools3000_Overlay.exe")
        foreach ($item in $p3List2) {
            $cid = [int]$item.ProcessId
            if ($cid -ne $p3Pid) {
                $p3RebuiltPid = $cid
                $pinRestoredHwnd = [FaultIsoE2EWin32]::FindVisibleWindowByClassInTree("Tools3000_PinWindow", [uint32]$mainProc.Id)
                if ($pinRestoredHwnd -ne [IntPtr]::Zero) { break }
            }
        }
        if ($p3RebuiltPid -gt 0 -and $pinRestoredHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 15
    }
    $autoRebuildSw.Stop()

    $p2StillAlive = @(Get-SandboxChildProcesses -ParentPid $mainProc.Id -ExeFileName "Tools3000_GpuiHost.exe" | Where-Object { [int]$_.ProcessId -eq $p2RebuiltPid }).Count -eq 1
    Assert-True ((-not $mainProc.HasExited) -and [FaultIsoE2EWin32]::IsWindowResponsive($msgHwnd, 1500) -and $p2StillAlive) `
        "P3 被强杀后 P1 主核 0 崩溃且 P2 兄弟进程 0 连坐"

    Assert-True ($p3RebuiltPid -gt 0 -and $pinRestoredHwnd -ne [IntPtr]::Zero) `
        ("P3 强杀后无需手工热键即自动重建并原地恢复 Tools3000_PinWindow (oldPid={0} -> newPid={1}, 端到端观测={2}ms)" -f $p3Pid, $p3RebuiltPid, [int]$autoRebuildSw.ElapsedMilliseconds)

    # 校验证据日志：P3 账本原地重建耗时 <= 50ms 且零磁盘解码
    $ledgerMatched = $false
    $ledgerUs = -1
    $swLedgerLog = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swLedgerLog.ElapsedMilliseconds -lt 2000) {
        $allLog = Read-LogTextSafe -LogDir $LogDir
        $deltaLog = if ($allLog.Length -gt $preCrashLogLen) { $allLog.Substring($preCrashLogLen) } else { $allLog }
        $lm = [regex]::Match($deltaLog, 'P3 原地重建账本完成:\s*pins=([1-9]\d*),\s*failed=0,.*elapsed=(\d+)us\s*\(zero_disk_decode=true\)')
        if ($lm.Success) {
            $ledgerMatched = $true
            $ledgerUs = [int]$lm.Groups[2].Value
            break
        }
        Start-Sleep -Milliseconds 40
    }
    Assert-True ($ledgerMatched -and $ledgerUs -le 50000) `
        ("P3 overlay.restoreLedger 账本零磁盘原地重建耗时 {0}us <= 50000us (50ms)" -f $ledgerUs)

    [void][FaultIsoE2EWin32]::PostMessageW($pinRestoredHwnd, [FaultIsoE2EWin32]::WM_KEYDOWN, [IntPtr]0x1B, [IntPtr]::Zero)
    [void][FaultIsoE2EWin32]::PostMessageW($pinRestoredHwnd, [FaultIsoE2EWin32]::WM_KEYUP, [IntPtr]0x1B, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 150

    # =========================================================================
    # Stage 4: 注入 P4 崩溃 (强杀 Tools3000_Worker.exe) -> 验证 P1/P2/P3 0 崩溃 0 连坐
    # =========================================================================
    Write-Host "`n[Stage 4/5] 故障注入 P4: 强杀沙箱 Tools3000_Worker.exe..." -ForegroundColor Yellow
    $ocrPipeShort = "Tools3000RustE2E_FaultOcr_$PID"
    $ocrPipeFull = "\\.\pipe\$ocrPipeShort"
    $ocrPipeServer = [System.IO.Pipes.NamedPipeServerStream]::new(
        $ocrPipeShort,
        [System.IO.Pipes.PipeDirection]::InOut,
        1,
        [System.IO.Pipes.PipeTransmissionMode]::Byte,
        [System.IO.Pipes.PipeOptions]::Asynchronous
    )
    $waitConn = $ocrPipeServer.BeginWaitForConnection($null, $null)

    $wPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $wPsi.FileName = $WorkerExePath
    $wPsi.Arguments = "--worker=ocr --pipe=`"$ocrPipeFull`" --idle-seconds=15 --parent-pid=$($mainProc.Id) --namespace=$Namespace"
    $wPsi.WorkingDirectory = $BinDir
    $wPsi.UseShellExecute = $false
    $wPsi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $wPsi.Environment["TOOLS3000_DATA_DIR"] = $DataDir
    $wPsi.Environment["TOOLS3000_DATA_ROOT"] = $DataDir
    $wPsi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $wProc = [System.Diagnostics.Process]::Start($wPsi)
    [void]$extraProcs.Add($wProc)

    $connected = $waitConn.AsyncWaitHandle.WaitOne(5000)
    Assert-True ($connected -and (-not $wProc.HasExited)) "沙箱 P4 (Tools3000_Worker.exe) 已连入隔离管道待命 (PID=$($wProc.Id))"

    Stop-SandboxPidStrict -TargetPid $wProc.Id -ExpectedExeName "Tools3000_Worker.exe"
    Start-Sleep -Milliseconds 200
    $p2AliveAfterP4 = @(Get-SandboxChildProcesses -ParentPid $mainProc.Id -ExeFileName "Tools3000_GpuiHost.exe" | Where-Object { [int]$_.ProcessId -eq $p2RebuiltPid }).Count -eq 1
    Assert-True ((-not $mainProc.HasExited) -and [FaultIsoE2EWin32]::IsWindowResponsive($msgHwnd, 1500) -and $p2AliveAfterP4) `
        "P4 Worker 被强杀后 P1 主核 0 崩溃且 P2 兄弟进程 0 连坐"

    # =========================================================================
    # Stage 5: 注入 P5 崩溃 (强杀隔离便携 Tools3000_Service.exe) -> 验证 P1/P2 0 连坐与管道可重建
    # =========================================================================
    Write-Host "`n[Stage 5/5] 故障注入 P5: 强杀沙箱便携 Tools3000_Service.exe..." -ForegroundColor Yellow
    $userSid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $svcPipeShort = "Tools3000SearchPipe-$PipeToken"

    $svcPsi = [System.Diagnostics.ProcessStartInfo]::new()
    $svcPsi.FileName = $ServiceExePath
    $svcPsi.Arguments = "--portable-isolated --pipe-token=$PipeToken --client-sid=$userSid --db-dir=`"$SvcDbDir`" --namespace $Namespace"
    $svcPsi.WorkingDirectory = $BinDir
    $svcPsi.UseShellExecute = $false
    $svcPsi.CreateNoWindow = $true
    $svcPsi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $svcPsi.Environment["TOOLS3000_DATA_DIR"] = $DataDir
    $svcPsi.Environment["TOOLS3000_DATA_ROOT"] = $DataDir
    $svcPsi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $svcPsi.Environment["TOOLS3000_TEST_ONLY_DRIVE"] = "Z"
    $svcProc = [System.Diagnostics.Process]::Start($svcPsi)
    [void]$extraProcs.Add($svcProc)

    $pipeReady = $false
    $swSvc = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swSvc.ElapsedMilliseconds -lt 8000) {
        if ($svcProc.HasExited) { throw "[FAIL] 沙箱 P5 异常早退 (ExitCode=$($svcProc.ExitCode))" }
        $client = [System.IO.Pipes.NamedPipeClientStream]::new(".", $svcPipeShort, [System.IO.Pipes.PipeDirection]::InOut)
        try {
            $client.Connect(250)
            $pipeReady = $true
            break
        } catch {} finally {
            $client.Dispose()
        }
        Start-Sleep -Milliseconds 100
    }
    Assert-True $pipeReady "沙箱 P5 (Tools3000_Service.exe) 便携实例就绪 (PID=$($svcProc.Id))"

    Stop-SandboxPidStrict -TargetPid $svcProc.Id -ExpectedExeName "Tools3000_Service.exe"
    Start-Sleep -Milliseconds 200
    $p2AliveAfterP5 = @(Get-SandboxChildProcesses -ParentPid $mainProc.Id -ExeFileName "Tools3000_GpuiHost.exe" | Where-Object { [int]$_.ProcessId -eq $p2RebuiltPid }).Count -eq 1
    Assert-True ((-not $mainProc.HasExited) -and [FaultIsoE2EWin32]::IsWindowResponsive($msgHwnd, 1500) -and $p2AliveAfterP5) `
        "P5 便携服务被强杀后 P1 主核 0 崩溃且 P2 兄弟进程 0 连坐"

    # 验证独立重建 P5 后管道恢复可连接
    $svcProc2 = [System.Diagnostics.Process]::Start($svcPsi)
    [void]$extraProcs.Add($svcProc2)
    $pipeReady2 = $false
    $swSvc2 = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swSvc2.ElapsedMilliseconds -lt 8000) {
        if ($svcProc2.HasExited) { break }
        $client2 = [System.IO.Pipes.NamedPipeClientStream]::new(".", $svcPipeShort, [System.IO.Pipes.PipeDirection]::InOut)
        try {
            $client2.Connect(250)
            $pipeReady2 = $true
            break
        } catch {} finally {
            $client2.Dispose()
        }
        Start-Sleep -Milliseconds 100
    }
    Assert-True $pipeReady2 "P5 崩溃后隔离便携服务可洁净重启并重新接通管道 (PID=$($svcProc2.Id))"

    # 优雅收尾 P1 主进程
    [void][FaultIsoE2EWin32]::PostMessageW($msgHwnd, [FaultIsoE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    if (-not $mainProc.WaitForExit(5000)) {
        $mainProc.Kill($true)
        [void]$mainProc.WaitForExit(3000)
    }
    Assert-True $mainProc.HasExited "全轮故障注入后 P1 主核仍可优雅关闭归零"

    Write-Host "`n===============================================================================" -ForegroundColor Green
    Write-Host " [PASS] L3 故障注入 (P2/P3/P4/P5 依次强杀 0 崩溃/0 连坐/自愈重建) E2E 全部通过！" -ForegroundColor Green
    Write-Host "===============================================================================" -ForegroundColor Green
} finally {
    if ($ocrPipeServer) {
        try { $ocrPipeServer.Dispose() } catch {}
    }
    foreach ($ep in $extraProcs) {
        if ($ep -and -not $ep.HasExited) {
            try { $ep.Kill(); [void]$ep.WaitForExit(1500) } catch {}
        }
    }
    if ($mainProc -and -not $mainProc.HasExited) {
        try { $mainProc.Kill($true); [void]$mainProc.WaitForExit(3000) } catch {}
    }
    if (Test-Path -LiteralPath $WorkRoot) {
        Start-Sleep -Milliseconds 300
        Remove-Item -LiteralPath $WorkRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
