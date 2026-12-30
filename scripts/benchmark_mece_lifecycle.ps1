<#
.SYNOPSIS
    Tools3000 全功能 MECE 自驱生命周期性能与内存遥测压测引擎 (跳过在线翻译避免触发外部限流)
.DESCRIPTION
    在完全隔离的沙箱环境中启动目标 Tools3000 实例（与宿主机正在运行的生产实例零冲突），
    按照 MECE 原则覆盖全生命周期 13 个阶段：
      S01 冷启动 12s & /DELAYLOAD 冷模块门禁
      S02 设置窗口打开 -> 关闭回落
      S03 截图框选 -> 矩形标注 -> 保存退出 -> 22s 回落
      S04 剪贴板连续写入 3 张 2K 图像 + 文本 -> 打开历史面板 -> 关闭回落
      S05 鼠标聚光灯触发 -> 移动光标 -> 切换关闭 -> 5s 显存回落
      S06 鼠标手势在安全空白窗连续绘制 3 组手势轨迹
      S07 WindowKit 独立隔离实机操作（置顶、透明度、QuickSwitch、焦点边框、静置回落）
      S08 极速搜索呼出（验证 DEMAND_START）-> 关闭回落
      S09 Picasa 独立看图器打开 2K PNG -> 关闭回收
      S10 短生命周期 Worker（file-dialog + media-probe）
      S11/S12 静置冷却期（观测惰性合成器释放、GPUI 原生宿主闲置退出、工作集收紧）
      S13 优雅关闭与零僵尸进程验证
.EXAMPLE
    pwsh -NoProfile -File scripts/benchmark_mece_lifecycle.ps1 -Label after_optimized -IdleCooldownSec 30
    pwsh -NoProfile -File scripts/benchmark_mece_lifecycle.ps1 -Label after_optimized -CompareBaseline "$env:TEMP\Tools3000_MECE_Bench\baseline.json"
#>
param(
    [string]$ExePath = "",
    [string]$Label = "local_run",
    [string]$OutDir = "",
    [int]$IdleCooldownSec = 30,
    [string]$CompareBaseline = "",
    [string]$Namespace = "Tools3000RustE2E"
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).Path
if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $c1 = Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"
    $c2 = Join-Path $ProjectRoot "target\release\Tools3000.exe"
    if (Test-Path -LiteralPath $c1) { $ExePath = $c1 }
    elseif (Test-Path -LiteralPath $c2) { $ExePath = $c2 }
    else { throw "[ERROR] 未找到纯 Rust Tools3000.exe (deploy_dist 或 target\release)，请先执行 cargo build --release 或 deploy.ps1。" }
}
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $env:TEMP "Tools3000_MECE_Bench"
}

$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$BinDir = Split-Path -Parent $ExePath
$PicasaExe = Join-Path $BinDir "Tools3000_Picasa_Viewer.exe"
$OverlayExe = Join-Path $BinDir "Tools3000_Overlay.exe"
$WorkerExe = Join-Path $BinDir "Tools3000_Worker.exe"
$BaselineScript = Join-Path $ProjectRoot "scripts\collect-performance-baseline.ps1"

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$ReportPath = Join-Path $OutDir ("report_{0}_{1}.json" -f $Label, (Get-Date).ToString("yyyyMMdd_HHmmss"))

if ($PSVersionTable.PSVersion.Major -ge 6) {
    foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives", "System.Windows.Forms", "System.Windows.Forms.Primitives", "System.ComponentModel.Primitives")) {
        try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
    }
} else {
    Add-Type -AssemblyName System.Drawing
    Add-Type -AssemblyName System.Windows.Forms
}

Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class MeceBenchNative {
    public const uint PROCESS_QUERY_INFORMATION = 0x0400;
    public const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;
    public const uint PROCESS_VM_READ = 0x0010;
    public const uint GR_GDIOBJECTS = 0;
    public const uint GR_USEROBJECTS = 1;

    public const uint WM_CLOSE = 0x0010;
    public const uint WM_KEYDOWN = 0x0100;
    public const uint WM_KEYUP = 0x0101;
    public const uint WM_MOUSEMOVE = 0x0200;
    public const uint WM_LBUTTONDOWN = 0x0201;
    public const uint WM_LBUTTONUP = 0x0202;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_TOOLS3000_SHOW_SETTINGS = 0x8000 + 101;
    public const uint WM_ACCESSIBILITY_INVOKE_TOOLBAR = 0x8000 + 74;
    public const uint WM_WK_EXEC_ACTION = 0x8000 + 2;
    public const int MK_LBUTTON = 0x0001;

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct PROCESS_MEMORY_COUNTERS_EX2 {
        public uint cb;
        public uint PageFaultCount;
        public UIntPtr PeakWorkingSetSize;
        public UIntPtr WorkingSetSize;
        public UIntPtr QuotaPeakPagedPoolUsage;
        public UIntPtr QuotaPagedPoolUsage;
        public UIntPtr QuotaPeakNonPagedPoolUsage;
        public UIntPtr QuotaNonPagedPoolUsage;
        public UIntPtr PagefileUsage;
        public UIntPtr PeakPagefileUsage;
        public UIntPtr PrivateUsage;
        public UIntPtr PrivateWorkingSetSize;
        public ulong SharedCommitUsage;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct IO_COUNTERS {
        public ulong ReadOperationCount, WriteOperationCount, OtherOperationCount;
        public ulong ReadTransferCount, WriteTransferCount, OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FILETIME { public uint dwLowDateTime, dwHighDateTime; }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct PROCESSENTRY32W {
        public uint dwSize, cntUsage, th32ProcessID;
        public IntPtr th32DefaultHeapID;
        public uint th32ModuleID, cntThreads, th32ParentProcessID;
        public int pcPriClassBase;
        public uint dwFlags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)]
        public string szExeFile;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct INPUT {
        public uint type;
        public InputUnion u;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct InputUnion {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT {
        public int dx, dy;
        public uint mouseData, dwFlags, time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT {
        public ushort wVk, wScan;
        public uint dwFlags, time;
        public IntPtr dwExtraInfo;
    }

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool CloseHandle(IntPtr h);
    [DllImport("psapi.dll", SetLastError = true)] public static extern bool GetProcessMemoryInfo(IntPtr h, out PROCESS_MEMORY_COUNTERS_EX2 c, uint cb);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint GetGuiResources(IntPtr h, uint flags);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool GetProcessHandleCount(IntPtr h, out uint count);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool GetProcessIoCounters(IntPtr h, out IO_COUNTERS io);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool GetProcessTimes(IntPtr h, out FILETIME c, out FILETIME e, out FILETIME k, out FILETIME u);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] public static extern bool Process32FirstW(IntPtr s, ref PROCESSENTRY32W pe);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] public static extern bool Process32NextW(IntPtr s, ref PROCESSENTRY32W pe);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern uint SendInput(uint n, INPUT[] inputs, int cbSize);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool RegisterHotKey(IntPtr h, int id, uint mod, uint vk);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool UnregisterHotKey(IntPtr h, int id);
    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr val);

    public class ProcNode { public int Pid, Ppid, Threads; public string Name; }

    public static List<ProcNode> SnapshotProcs() {
        var list = new List<ProcNode>();
        IntPtr snap = CreateToolhelp32Snapshot(2, 0);
        if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return list;
        try {
            var pe = new PROCESSENTRY32W { dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32W)) };
            if (Process32FirstW(snap, ref pe)) {
                do {
                    list.Add(new ProcNode { Pid = (int)pe.th32ProcessID, Ppid = (int)pe.th32ParentProcessID, Threads = (int)pe.cntThreads, Name = pe.szExeFile });
                } while (Process32NextW(snap, ref pe));
            }
        } finally { CloseHandle(snap); }
        return list;
    }

    public class Metrics {
        public bool Ok;
        public double WsMB, PrivWsMB, PrivCommitMB, CpuSec, ReadMB, WriteMB;
        public uint Gdi, User, Handles, PageFaults;
        public ulong ReadOps, WriteOps;
    }

    public static Metrics Query(int pid) {
        var m = new Metrics();
        IntPtr h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid);
        if (h == IntPtr.Zero) h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
        if (h == IntPtr.Zero) return m;
        try {
            var mc = new PROCESS_MEMORY_COUNTERS_EX2 { cb = (uint)Marshal.SizeOf(typeof(PROCESS_MEMORY_COUNTERS_EX2)) };
            if (GetProcessMemoryInfo(h, out mc, mc.cb)) {
                m.WsMB = Math.Round(mc.WorkingSetSize.ToUInt64() / 1048576.0, 2);
                m.PrivWsMB = Math.Round(mc.PrivateWorkingSetSize.ToUInt64() / 1048576.0, 2);
                m.PrivCommitMB = Math.Round(mc.PrivateUsage.ToUInt64() / 1048576.0, 2);
                m.PageFaults = mc.PageFaultCount;
                m.Ok = true;
            }
            m.Gdi = GetGuiResources(h, GR_GDIOBJECTS);
            m.User = GetGuiResources(h, GR_USEROBJECTS);
            uint hnd;
            if (GetProcessHandleCount(h, out hnd)) m.Handles = hnd;
            IO_COUNTERS io;
            if (GetProcessIoCounters(h, out io)) {
                m.ReadOps = io.ReadOperationCount;
                m.WriteOps = io.WriteOperationCount;
                m.ReadMB = Math.Round(io.ReadTransferCount / 1048576.0, 2);
                m.WriteMB = Math.Round(io.WriteTransferCount / 1048576.0, 2);
            }
            FILETIME c, e, k, u;
            if (GetProcessTimes(h, out c, out e, out k, out u)) {
                ulong kt = (((ulong)k.dwHighDateTime) << 32) | k.dwLowDateTime;
                ulong ut = (((ulong)u.dwHighDateTime) << 32) | u.dwLowDateTime;
                m.CpuSec = Math.Round((kt + ut) / 10000000.0, 3);
            }
        } finally { CloseHandle(h); }
        return m;
    }

    public static IntPtr FindWindowByClass(string cls, int pid = 0, bool visibleOnly = false) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            if (pid > 0) {
                uint p; GetWindowThreadProcessId(h, out p);
                if ((int)p != pid) return true;
            }
            if (visibleOnly && !IsWindowVisible(h)) return true;
            var sb = new StringBuilder(256);
            GetClassNameW(h, sb, 256);
            if (sb.ToString() == cls) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowByTitleContains(string titleSub, int pid = 0) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            if (pid > 0) {
                uint p; GetWindowThreadProcessId(h, out p);
                if ((int)p != pid) return true;
            }
            if (!IsWindowVisible(h)) return true;
            var sb = new StringBuilder(256);
            GetWindowTextW(h, sb, 256);
            if (sb.ToString().IndexOf(titleSub, StringComparison.OrdinalIgnoreCase) >= 0) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static void SendHotkeyChord(ushort vk, bool ctrl, bool alt, bool shift) {
        var seq = new List<INPUT>();
        Action<ushort, bool> add = (k, up) => {
            var inp = new INPUT { type = 1 };
            inp.u.ki = new KEYBDINPUT { wVk = k, dwFlags = up ? 2u : 0u };
            seq.Add(inp);
        };
        if (ctrl) add(0x11, false);
        if (alt) add(0x12, false);
        if (shift) add(0x10, false);
        add(vk, false);
        add(vk, true);
        if (shift) add(0x10, true);
        if (alt) add(0x12, true);
        if (ctrl) add(0x11, true);
        SendInput((uint)seq.Count, seq.ToArray(), Marshal.SizeOf(typeof(INPUT)));
    }

    public static void SendKey(ushort vk) {
        SendHotkeyChord(vk, false, false, false);
    }

    public static IntPtr MakeLParam(int x, int y) {
        return (IntPtr)(((y & 0xFFFF) << 16) | (x & 0xFFFF));
    }

    public static void DragClient(IntPtr hWnd, int x1, int y1, int x2, int y2, int steps = 12) {
        RECT rc; GetWindowRect(hWnd, out rc);
        SetCursorPos(rc.Left + x1, rc.Top + y1);
        PostMessageW(hWnd, WM_MOUSEMOVE, IntPtr.Zero, MakeLParam(x1, y1));
        Thread.Sleep(25);
        PostMessageW(hWnd, WM_LBUTTONDOWN, (IntPtr)MK_LBUTTON, MakeLParam(x1, y1));
        Thread.Sleep(25);
        for (int i = 1; i <= steps; i++) {
            int cx = x1 + (x2 - x1) * i / steps;
            int cy = y1 + (y2 - y1) * i / steps;
            SetCursorPos(rc.Left + cx, rc.Top + cy);
            PostMessageW(hWnd, WM_MOUSEMOVE, (IntPtr)MK_LBUTTON, MakeLParam(cx, cy));
            Thread.Sleep(12);
        }
        PostMessageW(hWnd, WM_LBUTTONUP, IntPtr.Zero, MakeLParam(x2, y2));
        Thread.Sleep(50);
    }

    public static void RightDragScreen(int x1, int y1, int x2, int y2, int steps = 14) {
        SetCursorPos(x1, y1);
        Thread.Sleep(30);
        var down = new INPUT[] { new INPUT { type = 0, u = new InputUnion { mi = new MOUSEINPUT { dwFlags = 0x0008 } } } };
        SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(25);
        for (int i = 1; i <= steps; i++) {
            int cx = x1 + (x2 - x1) * i / steps;
            int cy = y1 + (y2 - y1) * i / steps;
            SetCursorPos(cx, cy);
            Thread.Sleep(14);
        }
        var up = new INPUT[] { new INPUT { type = 0, u = new InputUnion { mi = new MOUSEINPUT { dwFlags = 0x0010 } } } };
        SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(60);
    }
}
"@

[void][MeceBenchNative]::SetProcessDpiAwarenessContext([IntPtr](-4))

$script:ExtraTrackedPids = [System.Collections.Generic.HashSet[int]]::new()

function Get-FreeHotkeys([int]$Count) {
    $mod = [uint32](0x0001 -bor 0x0002 -bor 0x0004 -bor 0x4000)
    $cands = @(
        @{ Text = 'Ctrl+Alt+Shift+F24'; Vk = [uint16]0x87 },
        @{ Text = 'Ctrl+Alt+Shift+F23'; Vk = [uint16]0x86 },
        @{ Text = 'Ctrl+Alt+Shift+F22'; Vk = [uint16]0x85 },
        @{ Text = 'Ctrl+Alt+Shift+F21'; Vk = [uint16]0x84 },
        @{ Text = 'Ctrl+Alt+Shift+F20'; Vk = [uint16]0x83 },
        @{ Text = 'Ctrl+Alt+Shift+F19'; Vk = [uint16]0x82 }
    )
    $picked = @(); $ids = @()
    try {
        foreach ($c in $cands) {
            $id = 0x7200 + $picked.Count
            if ([MeceBenchNative]::RegisterHotKey([IntPtr]::Zero, $id, $mod, $c.Vk)) {
                $picked += $c; $ids += $id
                if ($picked.Count -eq $Count) { break }
            }
        }
    } finally {
        foreach ($id in $ids) { [void][MeceBenchNative]::UnregisterHotKey([IntPtr]::Zero, $id) }
    }
    if ($picked.Count -lt $Count) { throw "Cannot allocate $Count free test hotkeys" }
    return $picked
}

$hk = Get-FreeHotkeys 4
$hkShot = $hk[0]
$hkSearch = $hk[1]
$hkClip = $hk[2]
$hkSpot = $hk[3]

$SandboxRoot = Join-Path $env:TEMP ("T3K_MECE_LIFECYCLE_" + $PID)
$LocalApp = Join-Path $SandboxRoot "LocalAppData"
$RoamApp  = Join-Path $SandboxRoot "RoamingAppData"
$DataRoot = Join-Path $LocalApp "Tools3000"
$CfgDir   = Join-Path $DataRoot "config"
$ShotsDir = Join-Path $SandboxRoot "Screenshots"
$CorpusDir = Join-Path $SandboxRoot "Corpus"
New-Item -ItemType Directory -Force -Path $LocalApp, $RoamApp, $DataRoot, $CfgDir, $ShotsDir, $CorpusDir | Out-Null

$SamplePng = Join-Path $CorpusDir "sample_2k_benchmark.png"
$bmp = New-Object System.Drawing.Bitmap(2560, 1440, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.Clear([System.Drawing.Color]::FromArgb(255, 24, 34, 52))
$g.DrawString("Tools3000 MECE Lifecycle Benchmark 2560x1440", (New-Object System.Drawing.Font("Segoe UI", 48)), [System.Drawing.Brushes]::White, 120, 200)
$g.Dispose()
$bmp.Save($SamplePng, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Set-Content -Path (Join-Path $CorpusDir "benchmark_note.md") -Value "# Tools3000 MECE Lifecycle Note`nUniqueToken_Alpha9981" -Encoding UTF8

$PipeToken = [Guid]::NewGuid().ToString("N").ToLowerInvariant()

$cfgObj = @{
    app = @{ onboardingCompleted = $true; lastSeenVersion = "1.6.9" }
    general = @{ language = "zh-CN"; theme = "system"; showOnboarding = $false; keycastEnabled = $true; shellMenuLocksmithEnabled = $true }
    plugins = @{
        capture = @{ enabled = $true }
        search = @{ enabled = $true }
        clipboard = @{ enabled = $true }
        gesture = @{ enabled = $true }
        spotlight = @{ enabled = $true }
        keycast = @{ enabled = $true }
        keyboard_remapper = @{ enabled = $true }
        text_expander = @{ enabled = $true }
        dialog_enhancer = @{ enabled = $true }
        quick_look = @{ enabled = $true }
        picasa_viewer = @{ enabled = $true }
        window_manager = @{ enabled = $false }
    }
    hotkeys = @{
        Screenshot = $hkShot.Text
        "Toggle Search" = $hkSearch.Text
        "Toggle Spotlight" = $hkSpot.Text
    }
    capture = @{
        format = "png"; quality = 90; saveToFile = $true; copyToClipboard = $true
        saveDirectory = $ShotsDir; autoBypassFullscreen = $false; autoDetectWindow = $false
    }
    clipboard = @{ enabled = $true; hotkey = $hkClip.Text }
    spotlight = @{ enabled = $true }
    quicklook = @{ enabled = $true }
    gesture = @{ enabled = $true; paused = $false; triggerButton = "right"; trailVisible = $true; autoBypassFullscreen = $false }
    search = @{ enabled = $true; pipeToken = $PipeToken; residentInBackground = $false; liveRefreshEnabled = $false }
    windowManager = @{
        enabled = $false
        settings = @{
            features = @{
                snapZones = $true; workspaces = $true; quickSwitch = $true; alwaysOnTop = $true
                opacity = $true; altDrag = $true; focusBorder = $true; multiMonitor = $true
            }
            focusBorder = @{ color = "#8b5cf6"; cornerRadius = 10; thickness = 2 }
            alwaysOnTop = @{ borderColor = "#0ea5e9"; borderThickness = 2; showBorder = $true }
            quickSwitch = @{ replaceAltTab = $false; showPreview = $true; enablePinyinSearch = $true }
        }
    }
}
[System.IO.File]::WriteAllText((Join-Path $CfgDir "config.json"), ($cfgObj | ConvertTo-Json -Depth 10), [System.Text.UTF8Encoding]::new($false))

$roleCache = @{}
function Get-ProcRole([int]$PidNum, [string]$Exe) {
    if ($roleCache.ContainsKey($PidNum)) { return $roleCache[$PidNum] }
    $role = $Exe
    $isTrackedChild = $false
    if ($Exe -like "*Tools3000*") {
        try {
            $w = Get-CimInstance Win32_Process -Filter "ProcessId=$PidNum" -ErrorAction SilentlyContinue
            $cmd = if ($w) { [string]$w.CommandLine } else { "" }
            $exePath = if ($w) { [string]$w.ExecutablePath } else { "" }
            if ($Exe -ieq "Tools3000_GpuiHost.exe") {
                $isTrackedChild = ($exePath -like "$BinDir*") -or ($cmd -like "*$SandboxRoot*")
                $role = "gpui-host"
            } elseif ($Exe -ieq "Tools3000_Service.exe") {
                $isTrackedChild = ($cmd -like "*$PipeToken*") -or ($cmd -like "*$SandboxRoot*")
                $role = "search-service"
            } elseif ($cmd -match '--worker=([a-z0-9\-]+)') {
                $role = "worker:" + $Matches[1]
            }
        } catch {}
    }
    $res = @{ role = $role; isTrackedChild = $isTrackedChild }
    $roleCache[$PidNum] = $res
    return $res
}

function Query-GpuMap([int[]]$Pids) {
    $map = @{}
    if ($Pids.Count -eq 0) { return $map }
    $set = [System.Collections.Generic.HashSet[int]]::new($Pids)
    try {
        $samples = (Get-Counter '\GPU Process Memory(*)\Dedicated Usage','\GPU Process Memory(*)\Shared Usage' -ErrorAction SilentlyContinue).CounterSamples
        foreach ($s in $samples) {
            if ($s.InstanceName -match 'pid_(\d+)_') {
                $p = [int]$Matches[1]
                if ($set.Contains($p)) {
                    if (-not $map.ContainsKey($p)) { $map[$p] = @{ ded = 0.0; shr = 0.0 } }
                    if ($s.Path -like '*\dedicated usage') { $map[$p].ded += [math]::Round($s.CookedValue / 1MB, 2) }
                    elseif ($s.Path -like '*\shared usage') { $map[$p].shr += [math]::Round($s.CookedValue / 1MB, 2) }
                }
            }
        }
    } catch {}
    return $map
}

function Take-TreeSnapshot([string]$Stage, [int]$RootPid, [string]$Note = "") {
    $snap = [MeceBenchNative]::SnapshotProcs()
    $byPid = @{}
    foreach ($p in $snap) { $byPid[$p.Pid] = $p }
    $set = [System.Collections.Generic.HashSet[int]]::new()
    if ($RootPid -gt 0 -and $byPid.ContainsKey($RootPid)) { [void]$set.Add($RootPid) }
    foreach ($ep in $script:ExtraTrackedPids) {
        if ($byPid.ContainsKey($ep)) { [void]$set.Add($ep) }
    }
    $changed = $true
    while ($changed) {
        $changed = $false
        foreach ($p in $snap) {
            if (-not $set.Contains($p.Pid)) {
                if ($set.Contains($p.Ppid)) {
                    [void]$set.Add($p.Pid); $changed = $true
                } elseif ($p.Name -ieq "Tools3000_GpuiHost.exe" -or $p.Name -ieq "Tools3000_Service.exe") {
                    $ri = Get-ProcRole $p.Pid $p.Name
                    if ($ri.isTrackedChild) { [void]$set.Add($p.Pid); $changed = $true }
                }
            }
        }
    }

    $gpu = Query-GpuMap @($set)
    $rows = @()
    $totPws = 0.0; $totWs = 0.0; $totPriv = 0.0; $totCpu = 0.0
    $totGdi = 0; $totUsr = 0; $totHnd = 0; $totThr = 0
    $totRM = 0.0; $totWM = 0.0; $totROps = 0L; $totWOps = 0L
    $totGDed = 0.0; $totGShr = 0.0
    $gpuiCount = 0; $gpuiPriv = 0.0; $gpuiPws = 0.0
    $hostPws = 0.0; $hostPriv = 0.0; $hostThr = 0; $hostHnd = 0; $hostGdi = 0; $hostUsr = 0
    $wkPws = 0.0; $wkPriv = 0.0; $wkWs = 0.0; $svcAlive = $false

    foreach ($pidVal in ($set | Sort-Object)) {
        $node = $byPid[$pidVal]
        $ri = Get-ProcRole $pidVal $node.Name
        $m = [MeceBenchNative]::Query($pidVal)
        if (-not $m.Ok) { continue }
        $gd = if ($gpu.ContainsKey($pidVal)) { [math]::Round($gpu[$pidVal].ded, 2) } else { 0.0 }
        $gs = if ($gpu.ContainsKey($pidVal)) { [math]::Round($gpu[$pidVal].shr, 2) } else { 0.0 }

        $totPws += $m.PrivWsMB; $totWs += $m.WsMB; $totPriv += $m.PrivCommitMB; $totCpu += $m.CpuSec
        $totGdi += $m.Gdi; $totUsr += $m.User; $totHnd += $m.Handles; $totThr += $node.Threads
        $totRM += $m.ReadMB; $totWM += $m.WriteMB; $totROps += [long]$m.ReadOps; $totWOps += [long]$m.WriteOps
        $totGDed += $gd; $totGShr += $gs

        if ($ri.role -eq "gpui-host") { $gpuiCount++; $gpuiPriv += $m.PrivCommitMB; $gpuiPws += $m.PrivWsMB }
        if ($pidVal -eq $RootPid) {
            $hostPws = $m.PrivWsMB; $hostPriv = $m.PrivCommitMB; $hostThr = $node.Threads
            $hostHnd = $m.Handles; $hostGdi = $m.Gdi; $hostUsr = $m.User
        }
        if ($node.Name -ieq "Tools3000_Overlay.exe") { $wkPws = $m.PrivWsMB; $wkPriv = $m.PrivCommitMB; $wkWs = $m.WsMB }
        if ($node.Name -ieq "Tools3000_Service.exe") { $svcAlive = $true }

        $rows += [ordered]@{
            pid = $pidVal; role = $ri.role; pws = $m.PrivWsMB; ws = $m.WsMB; priv = $m.PrivCommitMB
            cpuSec = $m.CpuSec; gdi = $m.Gdi; usr = $m.User; hnd = $m.Handles; thr = $node.Threads
            pf = $m.PageFaults; rMB = $m.ReadMB; wMB = $m.WriteMB; rOps = $m.ReadOps; wOps = $m.WriteOps
            gDed = $gd; gShr = $gs
        }
    }

    $rec = [ordered]@{
        stage = $Stage
        ts = (Get-Date).ToString("o")
        note = $Note
        procCount = $rows.Count
        gpuiCount = $gpuiCount
        svcAlive = $svcAlive
        host = [ordered]@{ pws = [math]::Round($hostPws,2); priv = [math]::Round($hostPriv,2); gdi = $hostGdi; usr = $hostUsr; hnd = $hostHnd; thr = $hostThr }
        windowKit = [ordered]@{ pws = [math]::Round($wkPws,2); ws = [math]::Round($wkWs,2); priv = [math]::Round($wkPriv,2) }
        gpui = [ordered]@{ count = $gpuiCount; pws = [math]::Round($gpuiPws,2); priv = [math]::Round($gpuiPriv,2) }
        total = [ordered]@{
            pws = [math]::Round($totPws,2); ws = [math]::Round($totWs,2); priv = [math]::Round($totPriv,2)
            cpuSec = [math]::Round($totCpu,3); gdi = $totGdi; usr = $totUsr; hnd = $totHnd; thr = $totThr
            rMB = [math]::Round($totRM,2); wMB = [math]::Round($totWM,2); rOps = $totROps; wOps = $totWOps
            gDed = [math]::Round($totGDed,2); gShr = [math]::Round($totGShr,2)
        }
        procs = $rows
    }
    Write-Host ("[{0,-28}] Procs={1,2} (GPUI={2}) | Tot PWS={3,6:N1}MB Priv={4,6:N1}MB | Host PWS={5,5:N1} Priv={6,5:N1} Thr={7,2} Hnd={8,4} GDI={9,3} | WK PWS={10,5:N1} Priv={11,5:N1} | GPUI Priv={12,5:N1} | VRAM={13,4:N1}/{14,4:N1}MB | IO R/W={15,5:N1}/{16,5:N1}MB" -f `
        $Stage, $rec.procCount, $gpuiCount, $rec.total.pws, $rec.total.priv, $hostPws, $hostPriv, $hostThr, $hostHnd, $hostGdi, $wkPws, $wkPriv, $gpuiPriv, $rec.total.gDed, $rec.total.gShr, $rec.total.rMB, $rec.total.wMB)
    return $rec
}

$stages = @()
$hostProc = $null
$wkProc = $null
$coldModGate = $null
$timings = [ordered]@{}
$targetForm = $null
$SavedSandboxEnv = @{
    TOOLS3000_RUNTIME_NS          = $env:TOOLS3000_RUNTIME_NS
    TOOLS3000_DATA_DIR            = $env:TOOLS3000_DATA_DIR
    TOOLS3000_DATA_ROOT           = $env:TOOLS3000_DATA_ROOT
    TOOLS3000_ALLOW_SCM_SERVICE   = $env:TOOLS3000_ALLOW_SCM_SERVICE
    TOOLS3000_REPO_ISOLATION_ROOT = $env:TOOLS3000_REPO_ISOLATION_ROOT
}

try {
    $env:TOOLS3000_RUNTIME_NS = $Namespace
    $env:TOOLS3000_DATA_DIR = $DataRoot
    $env:TOOLS3000_DATA_ROOT = $DataRoot
    $env:TOOLS3000_ALLOW_SCM_SERVICE = "0"
    $env:TOOLS3000_REPO_ISOLATION_ROOT = $ProjectRoot
    Write-Host "===========================================================================================================" -ForegroundColor Cyan
    Write-Host " Tools3000 MECE Full-Lifecycle Autonomous Benchmark ($Label)" -ForegroundColor Cyan
    Write-Host " Exe: $ExePath" -ForegroundColor Gray
    Write-Host "===========================================================================================================" -ForegroundColor Cyan

    $swBoot = [System.Diagnostics.Stopwatch]::StartNew()
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.WorkingDirectory = $BinDir
    $psi.UseShellExecute = $false
    foreach ($a in @("--silent", "--no-elevate", "--force-portable-search-service", "--lifecycle-test-instance", "--namespace", $Namespace)) {
        [void]$psi.ArgumentList.Add($a)
    }
    $psi.Environment["LOCALAPPDATA"] = $LocalApp
    $psi.Environment["APPDATA"] = $RoamApp
    $psi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi.Environment["TOOLS3000_DATA_DIR"] = $DataRoot
    $psi.Environment["TOOLS3000_DATA_ROOT"] = $DataRoot
    $psi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi.Environment["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi.Environment["TOOLS3000_E2E"] = "1"
    $psi.Environment["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
    $psi.Environment["TOOLS3000_ALLOW_INJECTED_MOUSE"] = "1"
    $psi.Environment["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
    $hostProc = [System.Diagnostics.Process]::Start($psi)

    $HarnessLogFile = Join-Path (Join-Path $DataRoot "logs") "tools3000.log"
    function Get-LogTextSafe([string]$Path) {
        if (-not (Test-Path -LiteralPath $Path)) { return "" }
        try {
            $fs = [System.IO.FileStream]::new($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
            $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
            $txt = $sr.ReadToEnd(); $sr.Dispose(); $fs.Dispose(); return $txt
        } catch { return "" }
    }
    function Invoke-HostHotkey([IntPtr]$MsgWnd, [string]$HotkeyName) {
        $pattern = 'name=' + [regex]::Escape($HotkeyName) + ',\s*def=.*\bid=(\d+)'
        for ($i = 0; $i -lt 30; $i++) {
            $txt = Get-LogTextSafe $HarnessLogFile
            if ($txt.Length -gt 0) {
                $m = [regex]::Matches($txt, $pattern)
                if ($m.Count -gt 0) {
                    $id = [int]$m[$m.Count - 1].Groups[1].Value
                    [void][MeceBenchNative]::PostMessageW($MsgWnd, [MeceBenchNative]::WM_HOTKEY, [IntPtr]$id, [IntPtr]::Zero)
                    return $true
                }
            }
            Start-Sleep -Milliseconds 100
        }
        return $false
    }

    $msgHwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 100; $i++) {
        $msgHwnd = [MeceBenchNative]::FindWindowByClass("Tools3000_MessageWindow", $hostProc.Id, $false)
        if ($msgHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    $timings["msgWindowReadyMs"] = $swBoot.ElapsedMilliseconds
    if ($msgHwnd -eq [IntPtr]::Zero) { throw "Tools3000_MessageWindow not ready" }

    Start-Sleep -Seconds 12
    $s01 = Take-TreeSnapshot "S01_ColdStart_12s" $hostProc.Id ("msgReady=" + $timings["msgWindowReadyMs"] + "ms")
    $stages += $s01

    if (Test-Path -LiteralPath $BaselineScript) {
        $modJson = & pwsh -NoProfile -File $BaselineScript -Action CheckColdModules -TargetPid $hostProc.Id
        $coldModGate = $modJson | ConvertFrom-Json
        Write-Host ("[INFO] ColdModuleGate passed={0}, totalLoadedModules={1}, violations={2}" -f $coldModGate.passed, $coldModGate.totalLoadedModules, ($coldModGate.violations -join ','))
    }

    # S02: Settings Window (Tools3000_GpuiHost.exe)
    $swSet = [System.Diagnostics.Stopwatch]::StartNew()
    [void][MeceBenchNative]::PostMessageW($msgHwnd, [MeceBenchNative]::WM_TOOLS3000_SHOW_SETTINGS, [IntPtr]::Zero, [IntPtr]::Zero)
    $setHwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 80; $i++) {
        foreach ($gp in @(Get-Process -Name "Tools3000_GpuiHost" -ErrorAction SilentlyContinue)) {
            $setHwnd = [MeceBenchNative]::FindVisibleWindowByTitleContains("Tools3000 设置中心", $gp.Id)
            if ($setHwnd -ne [IntPtr]::Zero) { break }
        }
        if ($setHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    $timings["settingsOpenMs"] = $swSet.ElapsedMilliseconds
    Start-Sleep -Milliseconds 2500
    $stages += Take-TreeSnapshot "S02a_Settings_Open" $hostProc.Id ("openMs=" + $timings["settingsOpenMs"])
    if ($setHwnd -ne [IntPtr]::Zero) {
        [void][MeceBenchNative]::SetForegroundWindow($setHwnd)
        Start-Sleep -Milliseconds 150
        [MeceBenchNative]::SendKey(0x1B)
        Start-Sleep -Milliseconds 400
        if ([MeceBenchNative]::IsWindowVisible($setHwnd)) {
            [void][MeceBenchNative]::PostMessageW($setHwnd, [MeceBenchNative]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        }
    }
    Start-Sleep -Seconds 5
    $stages += Take-TreeSnapshot "S02b_Settings_Closed_5s" $hostProc.Id

    # S03: Capture -> Rectangle -> Save -> 22s settle
    $swCap = [System.Diagnostics.Stopwatch]::StartNew()
    if (-not (Invoke-HostHotkey $msgHwnd "Screenshot")) {
        [MeceBenchNative]::SendHotkeyChord($hkShot.Vk, $true, $true, $true)
    }
    $capHwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 50; $i++) {
        $capHwnd = [MeceBenchNative]::FindWindowByClass("Tools3000_CaptureOverlay", $hostProc.Id, $true)
        if ($capHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 80
    }
    $timings["captureOpenMs"] = $swCap.ElapsedMilliseconds
    if ($capHwnd -ne [IntPtr]::Zero) {
        Start-Sleep -Milliseconds 250
        [MeceBenchNative]::DragClient($capHwnd, 220, 180, 780, 560, 10)
        Start-Sleep -Milliseconds 250
        [void][MeceBenchNative]::PostMessageW($capHwnd, [MeceBenchNative]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]1, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 150
        [MeceBenchNative]::DragClient($capHwnd, 300, 240, 620, 440, 8)
        Start-Sleep -Milliseconds 250
        $stages += Take-TreeSnapshot "S03a_Capture_Active" $hostProc.Id ("openMs=" + $timings["captureOpenMs"])
        [void][MeceBenchNative]::PostMessageW($capHwnd, [MeceBenchNative]::WM_KEYDOWN, [IntPtr]0x0D, [IntPtr]::Zero)
        [void][MeceBenchNative]::PostMessageW($capHwnd, [MeceBenchNative]::WM_KEYUP, [IntPtr]0x0D, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 800
        if ([MeceBenchNative]::IsWindowVisible($capHwnd)) {
            [void][MeceBenchNative]::PostMessageW($capHwnd, [MeceBenchNative]::WM_KEYDOWN, [IntPtr]0x1B, [IntPtr]::Zero)
            [void][MeceBenchNative]::PostMessageW($capHwnd, [MeceBenchNative]::WM_KEYUP, [IntPtr]0x1B, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 400
        }
        $capRem = [MeceBenchNative]::FindWindowByClass("Tools3000_CaptureOverlay", $hostProc.Id, $true)
        $timings["captureClosedClean"] = ($capRem -eq [IntPtr]::Zero)
    } else {
        $stages += Take-TreeSnapshot "S03a_Capture_Missed" $hostProc.Id "overlay not visible"
    }
    Start-Sleep -Seconds 22
    $stages += Take-TreeSnapshot "S03b_Capture_Closed_22s" $hostProc.Id

    # S04: Clipboard 3x 2K Images + Text -> Open -> Close -> 5s settle
    $staJob = Start-Job -ScriptBlock {
        if ($PSVersionTable.PSVersion.Major -ge 6) {
            foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives", "System.Windows.Forms", "System.Windows.Forms.Primitives", "System.ComponentModel.Primitives")) {
                try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
            }
        } else {
            Add-Type -AssemblyName System.Drawing
            Add-Type -AssemblyName System.Windows.Forms
        }
        for ($idx = 1; $idx -le 3; ++$idx) {
            $b = New-Object System.Drawing.Bitmap(2560, 1440, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
            $gr = [System.Drawing.Graphics]::FromImage($b)
            $gr.Clear([System.Drawing.Color]::FromArgb(255, (40*$idx)%255, (80*$idx)%255, 160))
            $gr.DrawString("Clipboard 2K Bench #$idx " + [guid]::NewGuid(), (New-Object System.Drawing.Font("Arial", 42)), [System.Drawing.Brushes]::White, 100, 120*$idx)
            $gr.Dispose()
            for ($r=0; $r -lt 10; $r++) {
                try { [System.Windows.Forms.Clipboard]::SetImage($b); break } catch { Start-Sleep -Milliseconds 60 }
            }
            $b.Dispose()
            Start-Sleep -Milliseconds 350
        }
        try { [System.Windows.Forms.Clipboard]::SetText("MECE Clipboard Text Item " + (Get-Date)) } catch {}
    }
    $doneSta = Wait-Job $staJob -Timeout 20
    if (-not $doneSta) {
        Stop-Job $staJob -ErrorAction SilentlyContinue
        Remove-Job $staJob -Force -ErrorAction SilentlyContinue
        throw "[ERROR] STA 剪贴板 2K 图像推流作业在 20 秒内超时"
    }
    Receive-Job $staJob | Out-Null; Remove-Job $staJob -Force
    Start-Sleep -Milliseconds 1500
    # Verify generated thumbnail files in sandbox blobs dir
    $blobThumbs = @(Get-ChildItem -Path (Join-Path $DataRoot "clipboard\blobs") -Filter "*_thumb.jpg" -ErrorAction SilentlyContinue)
    $timings["clipboardThumbCount"] = $blobThumbs.Count

    $swClip = [System.Diagnostics.Stopwatch]::StartNew()
    if (-not (Invoke-HostHotkey $msgHwnd "Toggle Clipboard")) {
        [MeceBenchNative]::SendHotkeyChord($hkClip.Vk, $true, $true, $true)
    }
    $clipHwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 60; $i++) {
        $clipHwnd = [MeceBenchNative]::FindWindowByClass("Window Class", $hostProc.Id, $true)
        if ($clipHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    $timings["clipboardOpenMs"] = $swClip.ElapsedMilliseconds
    Start-Sleep -Milliseconds 2000
    $stages += Take-TreeSnapshot "S04a_Clipboard_Open" $hostProc.Id ("openMs=" + $timings["clipboardOpenMs"] + " thumbs=" + $timings["clipboardThumbCount"])
    if ($clipHwnd -ne [IntPtr]::Zero) {
        [void][MeceBenchNative]::SetForegroundWindow($clipHwnd)
        Start-Sleep -Milliseconds 120
        [MeceBenchNative]::SendKey(0x1B)
        Start-Sleep -Milliseconds 300
        if ([MeceBenchNative]::IsWindowVisible($clipHwnd)) {
            [void][MeceBenchNative]::PostMessageW($clipHwnd, [MeceBenchNative]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        }
    }
    Start-Sleep -Seconds 5
    $stages += Take-TreeSnapshot "S04b_Clipboard_Closed_5s" $hostProc.Id

    # S05: Spotlight toggle -> move cursor -> toggle off -> 5s settle (covers FadeOut + 3s SwapChain release)
    if (-not (Invoke-HostHotkey $msgHwnd "Toggle Spotlight")) {
        [MeceBenchNative]::SendHotkeyChord($hkSpot.Vk, $true, $true, $true)
    }
    Start-Sleep -Milliseconds 700
    [void][MeceBenchNative]::SetCursorPos(640, 420)
    Start-Sleep -Milliseconds 350
    [void][MeceBenchNative]::SetCursorPos(820, 500)
    Start-Sleep -Milliseconds 350
    $stages += Take-TreeSnapshot "S05a_Spotlight_Active" $hostProc.Id
    # Toggle off cleanly via Toggle Spotlight hotkey
    [void](Invoke-HostHotkey $msgHwnd "Toggle Spotlight")
    Start-Sleep -Seconds 5
    $spotRem = [MeceBenchNative]::FindWindowByClass("Tools3000_SpotlightOverlay", $hostProc.Id, $true)
    $timings["spotlightClosedClean"] = ($spotRem -eq [IntPtr]::Zero)
    $stages += Take-TreeSnapshot "S05b_Spotlight_Closed_5s" $hostProc.Id ("closed=" + $timings["spotlightClosedClean"])

    # S06: Gesture Right-Drag on safe blank target window
    $targetForm = New-Object System.Windows.Forms.Form
    $targetForm.Text = "Tools3000_MECE_SafeTarget"
    $targetForm.StartPosition = "Manual"
    $targetForm.Location = New-Object System.Drawing.Point(240, 180)
    $targetForm.Size = New-Object System.Drawing.Size(720, 480)
    $targetForm.Show()
    [System.Windows.Forms.Application]::DoEvents()
    [void][MeceBenchNative]::SetForegroundWindow($targetForm.Handle)
    Start-Sleep -Milliseconds 300

    [MeceBenchNative]::RightDragScreen(420, 340, 620, 340, 12)
    Start-Sleep -Milliseconds 200
    [MeceBenchNative]::RightDragScreen(620, 340, 420, 340, 12)
    Start-Sleep -Milliseconds 200
    [MeceBenchNative]::RightDragScreen(500, 260, 500, 440, 12)
    Start-Sleep -Milliseconds 400
    $stages += Take-TreeSnapshot "S06_Gesture_After3Drags" $hostProc.Id

    # S07: P3 Overlay (WindowKit 5 windows) isolated live actions
    $wkExe = $OverlayExe
    if (Test-Path -LiteralPath $wkExe) {
        $wkCfgPath = Join-Path $SandboxRoot "windowkit_isolated_config.json"
        $wkCfgObj = @{
            enabled = $true
            features = @{
                snapZones = $true; workspaces = $true; quickSwitch = $true; alwaysOnTop = $true
                opacity = $true; altDrag = $true; focusBorder = $true; multiMonitor = $true
            }
            focusBorder = @{ color = "#8b5cf6"; cornerRadius = 10; thickness = 2 }
            alwaysOnTop = @{ borderColor = "#0ea5e9"; borderThickness = 2; showBorder = $true }
            quickSwitch = @{ replaceAltTab = $false; showPreview = $true; enablePinyinSearch = $true }
        }
        [System.IO.File]::WriteAllText($wkCfgPath, ($wkCfgObj | ConvertTo-Json -Depth 6), [System.Text.UTF8Encoding]::new($false))
        $wkPsi = [System.Diagnostics.ProcessStartInfo]::new()
        $wkPsi.FileName = $wkExe
        $wkPsi.WorkingDirectory = $BinDir
        $wkPsi.UseShellExecute = $false
        foreach ($wa in @("--managed", "--isolated", "--config", $wkCfgPath, "--parent-pid", "$($hostProc.Id)")) {
            [void]$wkPsi.ArgumentList.Add($wa)
        }
        $wkPsi.Environment["LOCALAPPDATA"] = $LocalApp
        $wkPsi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
        $wkPsi.Environment["TOOLS3000_DATA_DIR"] = $DataRoot
        $wkPsi.Environment["TOOLS3000_DATA_ROOT"] = $DataRoot
        $wkPsi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
        $wkPsi.Environment["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
        $wkProc = [System.Diagnostics.Process]::Start($wkPsi)
        [void]$script:ExtraTrackedPids.Add($wkProc.Id)
        $wkCtrl = [IntPtr]::Zero
        for ($i = 0; $i -lt 50; $i++) {
            $wkCtrl = [MeceBenchNative]::FindWindowByClass("Tools3000_WindowKit_Control", $wkProc.Id, $false)
            if ($wkCtrl -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 100
        }
        Start-Sleep -Milliseconds 800
        $stages += Take-TreeSnapshot "S07_WindowKit_ColdStart" $hostProc.Id ("wkPid=" + $wkProc.Id)
        if ($wkCtrl -ne [IntPtr]::Zero) {
            [void][MeceBenchNative]::SetForegroundWindow($targetForm.Handle)
            Start-Sleep -Milliseconds 150
            [void][MeceBenchNative]::PostMessageW($wkCtrl, [MeceBenchNative]::WM_WK_EXEC_ACTION, [IntPtr]1, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 350
            [void][MeceBenchNative]::PostMessageW($wkCtrl, [MeceBenchNative]::WM_WK_EXEC_ACTION, [IntPtr]3, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 250
            [void][MeceBenchNative]::PostMessageW($wkCtrl, [MeceBenchNative]::WM_WK_EXEC_ACTION, [IntPtr]13, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 900
            $stages += Take-TreeSnapshot "S07a_WindowKit_Active" $hostProc.Id
            [MeceBenchNative]::SendKey(0x1B)
            Start-Sleep -Milliseconds 300
            [void][MeceBenchNative]::PostMessageW($wkCtrl, [MeceBenchNative]::WM_WK_EXEC_ACTION, [IntPtr]4, [IntPtr]::Zero)
            [void][MeceBenchNative]::PostMessageW($wkCtrl, [MeceBenchNative]::WM_WK_EXEC_ACTION, [IntPtr]1, [IntPtr]::Zero)
            Start-Sleep -Seconds 3
            $stages += Take-TreeSnapshot "S07b_WindowKit_Settled_3s" $hostProc.Id
        }
    }
    $targetForm.Close()
    $targetForm.Dispose()
    $targetForm = $null

    # S08: Search Window Open (Tools3000_GpuiHost.exe + DEMAND_START check) -> Close -> 5s settle
    $swSch = [System.Diagnostics.Stopwatch]::StartNew()
    if (-not (Invoke-HostHotkey $msgHwnd "Toggle Search")) {
        [MeceBenchNative]::SendHotkeyChord($hkSearch.Vk, $true, $true, $true)
    }
    $schHwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 60; $i++) {
        foreach ($gp in @(Get-Process -Name "Tools3000_GpuiHost" -ErrorAction SilentlyContinue)) {
            $schHwnd = [MeceBenchNative]::FindVisibleWindowByTitleContains("Tools3000 搜索", $gp.Id)
            if ($schHwnd -ne [IntPtr]::Zero) { break }
        }
        if ($schHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    $timings["searchOpenMs"] = $swSch.ElapsedMilliseconds
    Start-Sleep -Milliseconds 2500
    $stages += Take-TreeSnapshot "S08a_Search_Open" $hostProc.Id ("openMs=" + $timings["searchOpenMs"])
    if ($schHwnd -ne [IntPtr]::Zero) {
        [void][MeceBenchNative]::SetForegroundWindow($schHwnd)
        Start-Sleep -Milliseconds 120
        [MeceBenchNative]::SendKey(0x1B)
        Start-Sleep -Milliseconds 300
        if ([MeceBenchNative]::IsWindowVisible($schHwnd)) {
            [void][MeceBenchNative]::PostMessageW($schHwnd, [MeceBenchNative]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        }
    }
    Start-Sleep -Seconds 5
    $stages += Take-TreeSnapshot "S08b_Search_Closed_5s" $hostProc.Id

    # S09: Picasa Standalone Viewer
    if (Test-Path -LiteralPath $PicasaExe) {
        $swPic = [System.Diagnostics.Stopwatch]::StartNew()
        $picProc = Start-Process -FilePath $PicasaExe -ArgumentList @("`"$SamplePng`"") -PassThru
        [void]$script:ExtraTrackedPids.Add($picProc.Id)
        Start-Sleep -Milliseconds 2200
        $timings["picasaSampledAtMs"] = $swPic.ElapsedMilliseconds
        $stages += Take-TreeSnapshot "S09a_Picasa_2K_Open" $hostProc.Id ("picPid=" + $picProc.Id)
        if (-not $picProc.HasExited) {
            if ($picProc.MainWindowHandle -ne [IntPtr]::Zero) {
                [void][MeceBenchNative]::PostMessageW($picProc.MainWindowHandle, [MeceBenchNative]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            }
            if (-not $picProc.WaitForExit(3000)) { Stop-Process -Id $picProc.Id -Force -ErrorAction SilentlyContinue }
        }
        [void]$script:ExtraTrackedPids.Remove($picProc.Id)
        Start-Sleep -Milliseconds 1000
        $stages += Take-TreeSnapshot "S09b_Picasa_Closed" $hostProc.Id
    }

    # S10: Short-lived Workers (file-dialog + media-probe; zero network!)
    $dlgIn = Join-Path $SandboxRoot "dlg_in.json"
    $dlgOut = Join-Path $SandboxRoot "dlg_out.json"
    @{
        request = @{ mode = 1; ownerHwnd = 0; title = "MECE Worker"; defaultExtension = "png"; defaultFileName = "out.png"; initialDirectory = $SandboxRoot; filters = @(@{ label = "PNG"; pattern = "*.png" }); initialFilterIndex = 1; dontAddToRecent = $true; autoSelectPathForTest = (Join-Path $SandboxRoot "picked.png") }
        outputPath = $dlgOut
    } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $dlgIn -Encoding UTF8
    $workerTargetExe = if (Test-Path -LiteralPath $WorkerExe -PathType Leaf) { $WorkerExe } else { $ExePath }
    $w1 = Start-Process -FilePath $workerTargetExe -ArgumentList @("--worker=file-dialog", "--job=$dlgIn") -WorkingDirectory $BinDir -NoNewWindow -Wait -PassThru
    $timings["workerFileDialogExit"] = $w1.ExitCode

    $sampleWav = Get-ChildItem -Path (Join-Path $env:WINDIR "Media") -Filter "*.wav" -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName
    if ($sampleWav) {
        $probeIn = Join-Path $SandboxRoot "probe_in.json"
        $probeOut = Join-Path $SandboxRoot "probe_out.json"
        @{ inputPath = $sampleWav; outputPath = $probeOut; maxFrames = 1; maxThumbWidth = 240 } | ConvertTo-Json -Compress | Set-Content -LiteralPath $probeIn -Encoding UTF8
        $w2 = Start-Process -FilePath $workerTargetExe -ArgumentList @("--worker=media-probe", "--job=$probeIn") -WorkingDirectory $BinDir -NoNewWindow -Wait -PassThru
        $timings["workerMediaProbeExit"] = $w2.ExitCode
    }
    $stages += Take-TreeSnapshot "S10_After_Workers" $hostProc.Id

    # S11/S12: Quiet Idle Cooldown
    $half = [math]::Max(15, [int]($IdleCooldownSec / 2))
    Start-Sleep -Seconds $half
    $stages += Take-TreeSnapshot ("S11_IdleCooldown_{0}s" -f $half) $hostProc.Id
    Start-Sleep -Seconds ([math]::Max(1, $IdleCooldownSec - $half))
    $stages += Take-TreeSnapshot ("S12_IdleCooldown_{0}s" -f $IdleCooldownSec) $hostProc.Id

    # S13: Graceful Shutdown & Zero Residue verification
    $swExit = [System.Diagnostics.Stopwatch]::StartNew()
    [void][MeceBenchNative]::PostMessageW($msgHwnd, [MeceBenchNative]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    $exitedClean = $hostProc.WaitForExit(8000)
    $timings["gracefulShutdownMs"] = $swExit.ElapsedMilliseconds
    $timings["gracefulShutdownClean"] = $exitedClean
    Start-Sleep -Milliseconds 1500
    $stages += Take-TreeSnapshot "S13_After_Shutdown" 0 ("clean=$exitedClean ms=" + $timings["gracefulShutdownMs"])
}
finally {
    if ($targetForm) { try { $targetForm.Close(); $targetForm.Dispose() } catch {} }
    if ($wkProc -and -not $wkProc.HasExited) {
        $wkCtrl2 = [MeceBenchNative]::FindWindowByClass("Tools3000_WindowKit_Control", $wkProc.Id, $false)
        if ($wkCtrl2 -ne [IntPtr]::Zero) {
            [void][MeceBenchNative]::PostMessageW($wkCtrl2, 0x8000 + 4, [IntPtr]::Zero, [IntPtr]::Zero)
            [void]$wkProc.WaitForExit(4000)
        }
        if (-not $wkProc.HasExited) { Stop-Process -Id $wkProc.Id -Force -ErrorAction SilentlyContinue }
    }
    if ($hostProc -and -not $hostProc.HasExited) {
        Stop-Process -Id $hostProc.Id -Force -ErrorAction SilentlyContinue
    }
    Get-CimInstance Win32_Process -Filter "Name='Tools3000_Service.exe'" -ErrorAction SilentlyContinue | ForEach-Object {
        if ($_.CommandLine -like "*$PipeToken*" -or $_.CommandLine -like "*$SandboxRoot*") {
            Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue
        }
    }
    Start-Sleep -Milliseconds 600
    Remove-Item -LiteralPath $SandboxRoot -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($kv in $SavedSandboxEnv.GetEnumerator()) {
        if ($null -eq $kv.Value) {
            Remove-Item ("Env:" + $kv.Key) -ErrorAction SilentlyContinue
        } else {
            Set-Item ("Env:" + $kv.Key) $kv.Value
        }
    }
}

$report = [ordered]@{
    label = $Label
    generatedAt = (Get-Date).ToString("o")
    executable = $ExePath
    timings = $timings
    coldModuleGate = $coldModGate
    stages = $stages
}
$report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $ReportPath -Encoding UTF8
Write-Host "`n[OK] Benchmark report written: $ReportPath" -ForegroundColor Green

if (-not [string]::IsNullOrWhiteSpace($CompareBaseline) -and (Test-Path -LiteralPath $CompareBaseline)) {
    $base = Get-Content -LiteralPath $CompareBaseline -Raw -Encoding UTF8 | ConvertFrom-Json
    $baseMap = @{}
    foreach ($st in $base.stages) { $baseMap[$st.stage] = $st }
    Write-Host "`n===========================================================================================================" -ForegroundColor Yellow
    Write-Host (" A/B Delta Comparison: Baseline ({0}) -> Current ({1})" -f $base.label, $Label) -ForegroundColor Yellow
    Write-Host "===========================================================================================================" -ForegroundColor Yellow
    foreach ($cur in $stages) {
        $b = $baseMap[$cur.stage]
        if (-not $b) { continue }
        $dPriv = [math]::Round($cur.total.priv - $b.total.priv, 2)
        $dHostPriv = [math]::Round($cur.host.priv - $b.host.priv, 2)
        $dWkPriv = [math]::Round($cur.windowKit.priv - $b.windowKit.priv, 2)
        $dVram = [math]::Round($cur.total.gShr - $b.total.gShr, 2)
        Write-Host ("[{0,-28}] TotPriv: {1,6:N1} -> {2,6:N1} ({3:+0.0;-0.0;0.0}MB) | HostPriv: {4,5:N1} -> {5,5:N1} ({6:+0.0;-0.0;0.0}) | WKPriv: {7,4:N1} -> {8,4:N1} ({9:+0.0;-0.0;0.0}) | ShVRAM: {10,5:N1} -> {11,5:N1} ({12:+0.0;-0.0;0.0})" -f `
            $cur.stage, $b.total.priv, $cur.total.priv, $dPriv, $b.host.priv, $cur.host.priv, $dHostPriv, $b.windowKit.priv, $cur.windowKit.priv, $dWkPriv, $b.total.gShr, $cur.total.gShr, $dVram)
    }
}
