# -----------------------------------------------------------------------------
# test_batch2_e2e.ps1 — 第二批特性 (#412/#291/#404/#384/#115/设置页全局搜索导航) 实机桌面 E2E 门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: batch2-rustyfiles-gesture-workflow-macro-settings
# @t3k-e2e-tier: release
# @t3k-e2e-order: 45
# @t3k-e2e-depends: t3k-app, t3k-service, t3k-overlay-host, tools3000_gpui_host, t3k-capture-grab, t3k-ocr, t3k-gesture, t3k-search, t3k-dialog, t3k-actions, t3k-remapper, tools3000_kbd_remap_rs
# @t3k-e2e-paths: crates/t3k-dialog, crates/t3k-gesture, crates/t3k-actions, crates/t3k-remapper, crates/t3k-capture-grab, crates/t3k-ocr, crates/t3k-overlay-host, src/ui_gpui/gpui_host/src/views/settings_view, scripts/test_batch2_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 实机验证 RustyFiles 多通道目录探测、鼠标手势全局继承/覆盖/精准屏蔽/32点$1形状/一步静默OCR、动作流命名转换/内联Lua/UTF-8静默外部脚本、KeyboardRemapper多行模板无损粘贴/多步宏/触发动作流、设置页全局搜索点击左侧菜单清搜索并切换视图
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 第二批 (#412/#291/#404/#384/#115/设置页搜索导航) 实机桌面 E2E 门禁 " -ForegroundColor Cyan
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
Write-Host "[INFO] 待测程序: $ExePath" -ForegroundColor Gray

if ($PSVersionTable.PSVersion.Major -ge 6) {
    foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives", "System.Windows.Forms", "System.Windows.Forms.Primitives", "System.ComponentModel.Primitives")) {
        try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
    }
} else {
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -AssemblyName System.Drawing
}

Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
using System.Threading;

public static class Batch2E2E {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X, Y; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT {
        public int dx;
        public int dy;
        public uint mouseData;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT {
        public ushort wVk;
        public ushort wScan;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct INPUT {
        [FieldOffset(0)] public int type;
        [FieldOffset(8)] public MOUSEINPUT mi;
        [FieldOffset(8)] public KEYBDINPUT ki;
        [FieldOffset(32)] public long padEnd;
    }

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT lpPoint);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", EntryPoint = "SendMessageW", CharSet = CharSet.Unicode)]
    public static extern IntPtr SendMessageWStr(IntPtr hWnd, uint msg, IntPtr wp, string lp);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern IntPtr SetFocus(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);
    [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr hWnd, bool fAltTab);
    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int maxCount);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int maxCount);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int nIndex);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);
    [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll")] public static extern bool OpenClipboard(IntPtr hWndNewOwner);
    [DllImport("user32.dll")] public static extern bool CloseClipboard();
    [DllImport("user32.dll")] public static extern bool EmptyClipboard();
    [DllImport("user32.dll")] public static extern IntPtr GetClipboardData(uint uFormat);
    [DllImport("user32.dll")] public static extern IntPtr SetClipboardData(uint uFormat, IntPtr hMem);
    [DllImport("kernel32.dll")] public static extern IntPtr GlobalAlloc(uint uFlags, UIntPtr dwBytes);
    [DllImport("kernel32.dll")] public static extern IntPtr GlobalLock(IntPtr hMem);
    [DllImport("kernel32.dll")] public static extern bool GlobalUnlock(IntPtr hMem);
    [DllImport("kernel32.dll")] public static extern IntPtr GlobalFree(IntPtr hMem);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindowExW(IntPtr hWndParent, IntPtr hWndChildAfter, string lpszClass, string lpszWindow);

    public const uint WM_CLOSE = 0x0010;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_TOOLS3000_SHOW_SETTINGS = 0x8065; // WM_APP + 101
    public const uint WM_SETTEXT = 0x000C;
    public const uint CF_UNICODETEXT = 13;
    public const uint GMEM_MOVEABLE = 0x0002;

    const int INPUT_MOUSE = 0;
    const int INPUT_KEYBOARD = 1;
    const uint MOUSEEVENTF_MOVE = 0x0001;
    const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    const uint MOUSEEVENTF_LEFTUP = 0x0004;
    const uint MOUSEEVENTF_RIGHTDOWN = 0x0008;
    const uint MOUSEEVENTF_RIGHTUP = 0x0010;
    const uint MOUSEEVENTF_VIRTUALDESK = 0x4000;
    const uint MOUSEEVENTF_ABSOLUTE = 0x8000;
    const uint KEYEVENTF_KEYUP = 0x0002;
    const uint KEYEVENTF_UNICODE = 0x0004;

    public static void SendMouseAbs(int x, int y, uint flags) {
        int vx = GetSystemMetrics(76);
        int vy = GetSystemMetrics(77);
        int vw = Math.Max(1, GetSystemMetrics(78));
        int vh = Math.Max(1, GetSystemMetrics(79));
        int ax = (int)Math.Round(((double)(x - vx) * 65535.0) / Math.Max(1, vw - 1));
        int ay = (int)Math.Round(((double)(y - vy) * 65535.0) / Math.Max(1, vh - 1));
        INPUT[] arr = new INPUT[1];
        arr[0].type = INPUT_MOUSE;
        arr[0].mi.dx = ax;
        arr[0].mi.dy = ay;
        arr[0].mi.dwFlags = flags | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        SendInput(1, arr, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void ClickScreen(int x, int y) {
        SendMouseAbs(x, y, MOUSEEVENTF_MOVE);
        Thread.Sleep(25);
        SendMouseAbs(x, y, MOUSEEVENTF_LEFTDOWN);
        Thread.Sleep(30);
        SendMouseAbs(x, y, MOUSEEVENTF_LEFTUP);
    }

    public static bool ForceTopmostAndActivate(IntPtr hwnd, int safeClickRelX, int safeClickRelY) {
        if (hwnd == IntPtr.Zero || !IsWindow(hwnd)) return false;
        const uint SWP_NOSIZE = 0x0001u;
        const uint SWP_NOMOVE = 0x0002u;
        const uint SWP_SHOWWINDOW = 0x0040u;
        // 置于所有 HWND_TOPMOST 窗口之顶（防止宿主桌面已有置顶贴图/窗口遮挡测试窗）
        SetWindowPos(hwnd, (IntPtr)(-1), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        uint curTid = GetCurrentThreadId();
        IntPtr fg = GetForegroundWindow();
        uint dummyPid;
        uint fgTid = (fg != IntPtr.Zero) ? GetWindowThreadProcessId(fg, out dummyPid) : 0u;
        uint tgtTid = GetWindowThreadProcessId(hwnd, out dummyPid);
        bool attFg = (fgTid != 0 && fgTid != curTid) && AttachThreadInput(curTid, fgTid, true);
        bool attTgt = (tgtTid != 0 && tgtTid != curTid && tgtTid != fgTid) && AttachThreadInput(curTid, tgtTid, true);
        try {
            SwitchToThisWindow(hwnd, true);
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
        } finally {
            if (attTgt) AttachThreadInput(curTid, tgtTid, false);
            if (attFg) AttachThreadInput(curTid, fgTid, false);
        }
        Thread.Sleep(60);
        if (GetForegroundWindow() != hwnd && safeClickRelX > 0 && safeClickRelY > 0) {
            RECT rc;
            if (GetWindowRect(hwnd, out rc)) {
                ClickScreen(rc.Left + safeClickRelX, rc.Top + safeClickRelY);
                Thread.Sleep(80);
            }
        }
        return GetForegroundWindow() == hwnd;
    }

    public static void DemoteTopmost(IntPtr hwnd) {
        if (hwnd == IntPtr.Zero || !IsWindow(hwnd)) return;
        const uint SWP_NOSIZE = 0x0001u;
        const uint SWP_NOMOVE = 0x0002u;
        const uint SWP_NOACTIVATE = 0x0010u;
        SetWindowPos(hwnd, (IntPtr)(-2), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }

    public static void DoubleClickScreen(int x, int y) {
        SendMouseAbs(x, y, MOUSEEVENTF_MOVE);
        Thread.Sleep(30);
        SendMouseAbs(x, y, MOUSEEVENTF_LEFTDOWN);
        Thread.Sleep(22);
        SendMouseAbs(x, y, MOUSEEVENTF_LEFTUP);
        Thread.Sleep(55);
        SendMouseAbs(x, y, MOUSEEVENTF_LEFTDOWN);
        Thread.Sleep(22);
        SendMouseAbs(x, y, MOUSEEVENTF_LEFTUP);
    }

    public static void RightDragLine(int x1, int y1, int x2, int y2, int steps) {
        SendMouseAbs(x1, y1, MOUSEEVENTF_MOVE);
        Thread.Sleep(40);
        SendMouseAbs(x1, y1, MOUSEEVENTF_RIGHTDOWN);
        Thread.Sleep(45);
        for (int i = 1; i <= steps; i++) {
            double t = (double)i / steps;
            int cx = x1 + (int)Math.Round((x2 - x1) * t);
            int cy = y1 + (int)Math.Round((y2 - y1) * t);
            SendMouseAbs(cx, cy, MOUSEEVENTF_MOVE);
            Thread.Sleep(12);
        }
        Thread.Sleep(35);
        SendMouseAbs(x2, y2, MOUSEEVENTF_RIGHTUP);
    }

    public static void RightDrawCircle(int cx, int cy, int radius, int steps) {
        int sx = cx + radius;
        int sy = cy;
        SendMouseAbs(sx, sy, MOUSEEVENTF_MOVE);
        Thread.Sleep(45);
        SendMouseAbs(sx, sy, MOUSEEVENTF_RIGHTDOWN);
        Thread.Sleep(45);
        for (int i = 1; i <= steps; i++) {
            double angle = (2.0 * Math.PI * i) / steps;
            int px = cx + (int)Math.Round(radius * Math.Cos(angle));
            int py = cy + (int)Math.Round(radius * Math.Sin(angle));
            SendMouseAbs(px, py, MOUSEEVENTF_MOVE);
            Thread.Sleep(12);
        }
        Thread.Sleep(35);
        SendMouseAbs(sx, sy, MOUSEEVENTF_RIGHTUP);
    }

    public static void KeyTap(ushort vk) {
        INPUT[] arr = new INPUT[2];
        arr[0].type = INPUT_KEYBOARD; arr[0].ki.wVk = vk; arr[0].ki.dwFlags = 0;
        arr[1].type = INPUT_KEYBOARD; arr[1].ki.wVk = vk; arr[1].ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(2, arr, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void SendKeyCombo(ushort[] mods, ushort vk) {
        int n = mods.Length;
        for (int i = 0; i < n; i++) {
            INPUT[] down = new INPUT[1];
            down[0].type = INPUT_KEYBOARD; down[0].ki.wVk = mods[i]; down[0].ki.dwFlags = 0;
            SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
            Thread.Sleep(15);
        }
        INPUT[] kdown = new INPUT[1];
        kdown[0].type = INPUT_KEYBOARD; kdown[0].ki.wVk = vk; kdown[0].ki.dwFlags = 0;
        SendInput(1, kdown, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(35);
        INPUT[] kup = new INPUT[1];
        kup[0].type = INPUT_KEYBOARD; kup[0].ki.wVk = vk; kup[0].ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(1, kup, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(15);
        for (int i = n - 1; i >= 0; i--) {
            INPUT[] up = new INPUT[1];
            up[0].type = INPUT_KEYBOARD; up[0].ki.wVk = mods[i]; up[0].ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
            Thread.Sleep(15);
        }
    }

    public static void SendUnicodeText(string text) {
        foreach (char ch in text) {
            INPUT[] arr = new INPUT[2];
            arr[0].type = INPUT_KEYBOARD; arr[0].ki.wScan = ch; arr[0].ki.dwFlags = KEYEVENTF_UNICODE;
            arr[1].type = INPUT_KEYBOARD; arr[1].ki.wScan = ch; arr[1].ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
            SendInput(2, arr, Marshal.SizeOf(typeof(INPUT)));
            Thread.Sleep(16);
        }
    }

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

    public static System.Collections.Generic.HashSet<uint> GetProcessTreeSet(uint rootPid) {
        var visited = new System.Collections.Generic.HashSet<uint>();
        if (rootPid == 0) return visited;
        visited.Add(rootPid);
        IntPtr snap = CreateToolhelp32Snapshot(0x00000002u, 0u);
        if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return visited;
        try {
            var pairs = new System.Collections.Generic.List<System.Collections.Generic.KeyValuePair<uint, uint>>();
            var pe = new PROCESSENTRY32W();
            pe.dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32W));
            if (Process32FirstW(snap, ref pe)) {
                do {
                    pairs.Add(new System.Collections.Generic.KeyValuePair<uint, uint>(pe.th32ProcessID, pe.th32ParentProcessID));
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

    public static IntPtr FindMessageWindowForProcess(uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (pid != targetPid) return true;
            StringBuilder cls = new StringBuilder(128);
            GetClassNameW(h, cls, cls.Capacity);
            if (cls.ToString().IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindByClassForProcess(string className, uint targetPid, bool requireVisible) {
        var tree = GetProcessTreeSet(targetPid);
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (requireVisible && !IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (targetPid != 0 && !tree.Contains(pid)) return true;
            StringBuilder cls = new StringBuilder(128);
            GetClassNameW(h, cls, cls.Capacity);
            if (cls.ToString() == className) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowByTitleContains(string needle, uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (!IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (targetPid != 0 && pid != targetPid) return true;
            StringBuilder ttl = new StringBuilder(256);
            GetWindowTextW(h, ttl, ttl.Capacity);
            if (ttl.ToString().IndexOf(needle, StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static string GetClipboardText() {
        for (int attempt = 0; attempt < 8; attempt++) {
            if (OpenClipboard(IntPtr.Zero)) {
                try {
                    IntPtr h = GetClipboardData(CF_UNICODETEXT);
                    if (h == IntPtr.Zero) return "";
                    IntPtr ptr = GlobalLock(h);
                    if (ptr == IntPtr.Zero) return "";
                    try { return Marshal.PtrToStringUni(ptr) ?? ""; }
                    finally { GlobalUnlock(h); }
                } finally { CloseClipboard(); }
            }
            Thread.Sleep(25);
        }
        return "";
    }

    public static bool SetClipboardText(string text) {
        for (int attempt = 0; attempt < 8; attempt++) {
            if (OpenClipboard(IntPtr.Zero)) {
                bool ok = false;
                try {
                    if (EmptyClipboard()) {
                        byte[] bytes = Encoding.Unicode.GetBytes(text + "\0");
                        IntPtr hMem = GlobalAlloc(GMEM_MOVEABLE, (UIntPtr)bytes.Length);
                        if (hMem != IntPtr.Zero) {
                            IntPtr ptr = GlobalLock(hMem);
                            if (ptr != IntPtr.Zero) {
                                Marshal.Copy(bytes, 0, ptr, bytes.Length);
                                GlobalUnlock(hMem);
                                if (SetClipboardData(CF_UNICODETEXT, hMem) != IntPtr.Zero) {
                                    ok = true;
                                } else {
                                    GlobalFree(hMem);
                                }
                            } else {
                                GlobalFree(hMem);
                            }
                        }
                    }
                } finally { CloseClipboard(); }
                if (ok) return true;
            }
            Thread.Sleep(25);
        }
        return false;
    }
}
"@

# 必须启用 Per-Monitor V2 DPI 感知（与 Tools3000 / GPUI 宿主和 test_batch1_e2e.ps1 保持物理像素坐标 100% 一致，防止 150%+ 高分屏下双重缩放偏移）
try { [void][Batch2E2E]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

function Get-LogTextSafe([string]$Path) {
    $resolved = $Path
    if (-not (Test-Path -LiteralPath $resolved) -and (Test-Path -LiteralPath $HarnessLogDir)) {
        $fallback = Get-ChildItem -LiteralPath $HarnessLogDir -Filter "*.log" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
        if ($fallback) { $resolved = $fallback.FullName }
    }
    if (-not (Test-Path -LiteralPath $resolved)) { return "" }
    $fs = [System.IO.File]::Open($resolved, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try {
        $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
        return $sr.ReadToEnd()
    } finally { $fs.Dispose() }
}

function Get-FreeHotkeys([int]$Count = 8) {
    # 从高号 F 键与 Alt+Ctrl+Shift 组合池动态申请空闲全局热键（绝不与用户/系统冲突）
    $candidates = @(
        @{ Text = "Ctrl+Alt+Shift+F9";  Mod = 7; Vk = 0x78 },
        @{ Text = "Ctrl+Alt+Shift+F10"; Mod = 7; Vk = 0x79 },
        @{ Text = "Ctrl+Alt+Shift+F11"; Mod = 7; Vk = 0x7A },
        @{ Text = "Ctrl+Alt+Shift+F12"; Mod = 7; Vk = 0x7B },
        @{ Text = "Ctrl+Alt+Shift+F7";  Mod = 7; Vk = 0x76 },
        @{ Text = "Ctrl+Alt+Shift+F8";  Mod = 7; Vk = 0x77 },
        @{ Text = "Ctrl+Alt+F9";        Mod = 3; Vk = 0x78 },
        @{ Text = "Ctrl+Alt+F10";       Mod = 3; Vk = 0x79 },
        @{ Text = "Ctrl+Alt+F11";       Mod = 3; Vk = 0x7A },
        @{ Text = "Ctrl+Alt+F12";       Mod = 3; Vk = 0x7B },
        @{ Text = "Ctrl+Alt+Shift+F5";  Mod = 7; Vk = 0x74 },
        @{ Text = "Ctrl+Alt+Shift+F6";  Mod = 7; Vk = 0x75 }
    )
    $free = @()
    $id = 0x7200
    foreach ($c in $candidates) {
        if ([Batch2E2E]::RegisterHotKey([IntPtr]::Zero, $id, [uint32]$c.Mod, [uint32]$c.Vk)) {
            [void][Batch2E2E]::UnregisterHotKey([IntPtr]::Zero, $id)
            $free += $c
            if ($free.Count -ge $Count) { break }
        }
        $id++
    }
    if ($free.Count -lt $Count) { throw "[ERROR] 无法分配 $Count 个空闲测试热键。" }
    return $free
}

function Get-RegisteredHotkeyId([string]$LogPath, [string]$HotkeyName, [int]$TimeoutMs = 15000) {
    $pattern = 'name=' + [regex]::Escape($HotkeyName) + ',\s*def=.*\bid=(\d+)'
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $text = Get-LogTextSafe $LogPath
        if ($text) {
            $m = [regex]::Matches($text, $pattern)
            if ($m.Count -gt 0) {
                return [int]$m[$m.Count - 1].Groups[1].Value
            }
        }
        Start-Sleep -Milliseconds 100
    }
    throw "[ERROR] 等待热键 '$HotkeyName' 注册超时。"
}

function Invoke-E2EHotkey([System.Diagnostics.Process]$Process, [string]$LogPath, [string]$HotkeyName) {
    $hkId = Get-RegisteredHotkeyId -LogPath $LogPath -HotkeyName $HotkeyName
    $msgHwnd = [Batch2E2E]::FindMessageWindowForProcess([uint32]$Process.Id)
    if ($msgHwnd -eq [IntPtr]::Zero) { throw "[ERROR] 未找到隔离 Tools3000 MessageWindow。" }
    [void][Batch2E2E]::PostMessageW($msgHwnd, [Batch2E2E]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
}

function Wait-ClipboardEquals([string]$Expected, [int]$TimeoutMs = 6000) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $last = ""
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $last = [Batch2E2E]::GetClipboardText()
        if ($last -eq $Expected) { return $true }
        Start-Sleep -Milliseconds 60
    }
    throw "等待剪贴板变为 '$Expected' 超时！(当前值='$last')"
}

function Invoke-SearchPipeRpc([string]$PipeName, [hashtable]$PayloadObj, [int]$ConnectTimeoutMs = 2000) {
    $jsonText = $PayloadObj | ConvertTo-Json -Depth 6 -Compress
    $reqBytes = [System.Text.Encoding]::UTF8.GetBytes($jsonText)
    $headerBytes = [System.BitConverter]::GetBytes([uint32]$reqBytes.Length)
    $client = [System.IO.Pipes.NamedPipeClientStream]::new(
        ".", $PipeName, [System.IO.Pipes.PipeDirection]::InOut,
        [System.IO.Pipes.PipeOptions]::None,
        [System.Security.Principal.TokenImpersonationLevel]::Impersonation)
    try {
        $client.Connect($ConnectTimeoutMs)
        $client.Write($headerBytes, 0, 4)
        $client.Write($reqBytes, 0, $reqBytes.Length)
        $client.Flush()
        $hdr = New-Object byte[] 4
        $r = 0; while ($r -lt 4) { $n = $client.Read($hdr, $r, 4 - $r); if ($n -le 0) { throw "pipe eof" }; $r += $n }
        $len = [System.BitConverter]::ToUInt32($hdr, 0)
        $buf = New-Object byte[] $len
        $r = 0; while ($r -lt $len) { $n = $client.Read($buf, $r, [int]($len - $r)); if ($n -le 0) { throw "pipe body eof" }; $r += $n }
        return ([System.Text.Encoding]::UTF8.GetString($buf) | ConvertFrom-Json)
    } finally { $client.Dispose() }
}

function Capture-ScreenRegion([int]$X, [int]$Y, [int]$W, [int]$H) {
    $bmp = [System.Drawing.Bitmap]::new([Math]::Max(1, $W), [Math]::Max(1, $H))
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $g.CopyFromScreen($X, $Y, 0, 0, [System.Drawing.Size]::new([Math]::Max(1, $W), [Math]::Max(1, $H)))
    } finally { $g.Dispose() }
    return $bmp
}

function Measure-BitmapDiffRatio([System.Drawing.Bitmap]$A, [System.Drawing.Bitmap]$B) {
    $w = [Math]::Min($A.Width, $B.Width)
    $h = [Math]::Min($A.Height, $B.Height)
    if ($w -le 0 -or $h -le 0) { return 0.0 }
    $stepX = [Math]::Max(1, [int]($w / 60))
    $stepY = [Math]::Max(1, [int]($h / 40))
    $total = 0
    $diff = 0
    for ($y = 0; $y -lt $h; $y += $stepY) {
        for ($x = 0; $x -lt $w; $x += $stepX) {
            $ca = $A.GetPixel($x, $y)
            $cb = $B.GetPixel($x, $y)
            $total++
            $dr = [Math]::Abs([int]$ca.R - [int]$cb.R)
            $dg = [Math]::Abs([int]$ca.G - [int]$cb.G)
            $db = [Math]::Abs([int]$ca.B - [int]$cb.B)
            if (($dr + $dg + $db) -gt 24) { $diff++ }
        }
    }
    if ($total -eq 0) { return 0.0 }
    return ([double]$diff / [double]$total)
}

function Compile-MockRustyFilesExe([string]$OutExePath) {
    $csc = @(
        "C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe",
        "C:\Windows\Microsoft.NET\Framework\v4.0.30319\csc.exe"
    ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $csc) { throw "[ERROR] 未找到 .NET Framework csc.exe，无法构建模拟 rustyfiles.exe 宿主。" }
    $csPath = [System.IO.Path]::ChangeExtension($OutExePath, ".cs")
    $src = @"
using System;
using System.Drawing;
using System.Windows.Forms;
public static class Program {
    [STAThread]
    public static void Main(string[] args) {
        Application.EnableVisualStyles();
        string title = (args.Length > 0 && !string.IsNullOrEmpty(args[0])) ? args[0] : "RustyFiles";
        var f = new Form {
            Text = title,
            StartPosition = FormStartPosition.Manual,
            Location = new Point(200, 150),
            Size = new Size(760, 460),
            TopMost = true,
            BackColor = Color.FromArgb(245, 247, 250)
        };
        Application.Run(f);
    }
}
"@
    [System.IO.File]::WriteAllText($csPath, $src, [System.Text.UTF8Encoding]::new($false))
    & $csc /nologo /target:winexe /out:$OutExePath /reference:System.Windows.Forms.dll /reference:System.Drawing.dll $csPath | Out-Null
    if ($LASTEXITCODE -ne 0 -or (-not (Test-Path -LiteralPath $OutExePath))) {
        throw "[ERROR] 编译模拟 rustyfiles.exe 失败 (exit=$LASTEXITCODE)。"
    }
}

# ── 准备隔离测试沙箱 ──────────────────────────────────────────────────────────
$UniqueTag = "$PID" + "_" + ([Guid]::NewGuid().ToString("N").Substring(0, 6))
$PipeToken = [Guid]::NewGuid().ToString("N").ToLowerInvariant()
$HarnessRoot = Join-Path $ProjectRoot "build\batch2-e2e-$PID"
$HarnessLocal = Join-Path $HarnessRoot "LocalAppData"
$HarnessRoaming = Join-Path $HarnessRoot "RoamingAppData"
$HarnessData = Join-Path $HarnessRoot "Tools3000Data"
$HarnessCfgDir = Join-Path $HarnessData "config"
$HarnessLogDir = Join-Path $HarnessData "logs"
$HarnessShotsDir = Join-Path $HarnessData "screenshots"
$RustyCfgDir = Join-Path $HarnessRoot "RustyFilesCfg"
$RustyTargetDir = Join-Path $HarnessRoot "RustyTarget_$UniqueTag"
$DecoyOtherDir = Join-Path $HarnessRoot "OtherDir_$UniqueTag"
New-Item -ItemType Directory -Path $HarnessLocal, $HarnessRoaming, $HarnessData, $HarnessCfgDir, $HarnessLogDir, $HarnessShotsDir, $RustyCfgDir, $RustyTargetDir, $DecoyOtherDir -Force | Out-Null

# 准备 #412 RustyFiles 探针文件与多标签会话状态（仅在 session.json 中存完整路径，窗口标题故意只放文件夹名验证通道 2 多标签消歧！）
$ProbePrefix = "t3k_b2_${UniqueTag}"
$ProbeFileName = "${ProbePrefix}_rusty.txt"
[System.IO.File]::WriteAllText((Join-Path $RustyTargetDir $ProbeFileName), "Tools3000 Batch2 RustyFiles Probe $UniqueTag", [System.Text.UTF8Encoding]::new($false))
[System.IO.File]::WriteAllText((Join-Path $DecoyOtherDir "000_${ProbePrefix}_decoy.txt"), "Decoy outside RustyFiles folder $UniqueTag", [System.Text.UTF8Encoding]::new($false))

$rustySessionJson = @{
    active_tab = 1
    tabs = @(
        @{ path = $DecoyOtherDir; title = (Split-Path -Leaf $DecoyOtherDir) },
        @{ path = $RustyTargetDir; title = (Split-Path -Leaf $RustyTargetDir) }
    )
} | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText((Join-Path $RustyCfgDir "session.json"), $rustySessionJson, [System.Text.UTF8Encoding]::new($false))

$MockRustyExe = Join-Path $HarnessRoot "rustyfiles.exe"
Compile-MockRustyFilesExe $MockRustyExe
Write-Host "[OK] 已准备隔离模拟进程: $MockRustyExe (RUSTYFILES_CONFIG_DIR=$RustyCfgDir)" -ForegroundColor Green

# 分配 8 个完全不冲突的测试热键
$freeHks = Get-FreeHotkeys 8
$hkSearch   = $freeHks[0].Text
$hkWfCase   = $freeHks[1].Text
$hkWfLua    = $freeHks[2].Text
$hkWfExt    = $freeHks[3].Text
# KeyboardRemapper 规则直接走 WH_KEYBOARD_LL，使用不与上面冲突的空闲热键组合
$rmTmplHk   = $freeHks[4]
$rmMacroHk  = $freeHks[5]
$rmWfHk     = $freeHks[6]
$TargetDrive = ([System.IO.Path]::GetPathRoot($RustyTargetDir)).Substring(0, 1).ToUpperInvariant()

# 构造隔离 config.json，一次性配置全部第二批测试场景
$TargetClassName = "Tools3000Batch2TargetWindow_$PID"
$HarnessCfgPath = Join-Path $HarnessCfgDir "config.json"
$cfgObj = @{
    general = @{
        language = "zh-CN"
        autoStart = $false
        showWelcomeGuide = $false
    }
    plugins = @{
        capture           = @{ enabled = $true }
        search            = @{ enabled = $true }
        gesture           = @{ enabled = $true }
        keyboard_remapper = @{ enabled = $true }
        keycast           = @{ enabled = $false }
        dialog_enhancer   = @{ enabled = $true }
    }
    hotkeys = @{
        'Toggle Search' = $hkSearch
    }
    search = @{
        pipeToken             = $PipeToken
        enabledDrives         = $TargetDrive
        autoScopeActiveFolder = $true
        autoBypassFullscreen  = $false
        stopServiceOnExit     = $true
        idleStopMinutes       = 0
    }
    capture = @{
        saveDirectory        = $HarnessShotsDir
        autoBypassFullscreen = $false
        autoDetectWindow     = $false
        beautyShellEnabled   = $false
    }
    gesture = @{
        enabled                                = $true
        paused                                 = $false
        triggerButton                          = "right"
        trailVisible                           = $true
        showActionHint                         = $false
        autoBypassFullscreen                   = $false
        autoBypassProRightClickApps            = $false
        enableScribbleCancel                   = $false
        initialTimeoutMs                       = 600
        minSegmentDistance                     = 18
        shapeMatchThreshold                    = 70
        enableRockerGestures                   = $false
        edgeBrightnessPresetV1Migrated         = $true
        edgeAppVolumePresetV1Migrated          = $true
        rockerPresetsV1Migrated                = $true
        taskbarRightClickPassthroughV1Migrated = $true
        quickTranslateDefaultV1Migrated        = $true
        goldenPresetsV170Migrated              = $true
        profiles = @(
            @{
                name = "default"
                mappings = @(
                    @{
                        id = "g-r"; enabled = $true; instantExecute = $false; silentToast = $true
                        gestureCode = "R"
                        action = @{ type = 6; name = "Global R"; description = ""; text = "GLOBAL_R_OK" }
                    },
                    @{
                        id = "g-l"; enabled = $true; instantExecute = $false; silentToast = $true
                        gestureCode = "L"
                        action = @{ type = 6; name = "Global L"; description = ""; text = "GLOBAL_L_OK" }
                    },
                    @{
                        id = "g-d"; enabled = $true; instantExecute = $false; silentToast = $true
                        gestureCode = "D"
                        action = @{ type = 6; name = "Global D"; description = ""; text = "GLOBAL_D_OK" }
                    },
                    @{
                        id = "g-circle"; enabled = $true; instantExecute = $false; silentToast = $true
                        gestureCode = "SHAPE:circle"
                        action = @{ type = 6; name = "Shape Circle"; description = ""; text = "SHAPE_CIRCLE_OK" }
                    },
                    @{
                        id = "g-u-ocr"; enabled = $true; instantExecute = $false; silentToast = $true
                        gestureCode = "U"
                        action = @{ type = 2; name = "Quick OCR Silent Copy"; description = ""; builtinCmd = 59 }
                    }
                )
                triggerStates = @{}
            },
            @{
                name = "batch2_app"
                mappings = @(
                    @{
                        id = "a-l"; enabled = $true; instantExecute = $false; silentToast = $true
                        gestureCode = "L"
                        action = @{ type = 6; name = "App Override L"; description = ""; text = "APP_OVERRIDE_L_OK" }
                    },
                    @{
                        id = "a-d-disable"; enabled = $false; instantExecute = $false; silentToast = $true
                        gestureCode = "D"
                        action = @{ type = 5; name = "App Disable D"; description = "" }
                    }
                )
                triggerStates = @{}
            }
        )
        scopeRules = @(
            @{
                id = "sr-batch2-target"
                name = "Batch2 Target App"
                enabled = $true
                processName = ""
                windowClass = $TargetClassName
                windowTitle = ""
                matchMode = 0
                effect = 2
                profileName = "batch2_app"
            }
        )
    }
    workflows = @{
        items = @(
            @{
                id = "wf_b2_case"
                name = "Batch2 Snake Case"
                description = "E2E case transform"
                enabled = $true
                input = "clipboard"
                steps = @("to_snake_case")
                output = "copy_clipboard"
                hotkey = $hkWfCase
            },
            @{
                id = "wf_b2_lua"
                name = "Batch2 Inline Lua"
                description = "E2E inline lua 5.5"
                enabled = $true
                input = "clipboard"
                steps = @("lua_inline")
                output = "copy_clipboard"
                luaScript = "return 'LUA_' .. string.upper(input) .. '_OK'"
                hotkey = $hkWfLua
            },
            @{
                id = "wf_b2_ext"
                name = "Batch2 External PS"
                description = "E2E utf8 silent external script"
                enabled = $true
                input = "clipboard"
                steps = @("external_script")
                output = "copy_clipboard"
                externalScript = @{
                    interpreter = "powershell"
                    scriptCode = '$t = [Console]::In.ReadToEnd(); [Console]::Out.Write("EXT_中文_" + $t.Trim().ToUpper())'
                    timeoutMs = 10000
                }
                hotkey = $hkWfExt
            }
        )
    }
    keyboardRemapper = @{
        enabled = $true
        excludedApps = @()
        passthroughShortcuts = @()
        keyRules = @()
        shortcutRules = @(
            @{
                id = "rm-template"
                enabled = $true
                trigger = $rmTmplHk.Text
                targetType = "text"
                targetValue = "LineA_{{date}}`nLineB_OK"
                description = "Batch2 multiline template"
            },
            @{
                id = "rm-macro"
                enabled = $true
                trigger = $rmMacroHk.Text
                targetType = "macro"
                targetValue = ""
                macroSteps = @(
                    @{ kind = "text"; value = "MACRO_1"; delayMs = 0 },
                    @{ kind = "delay"; value = ""; delayMs = 40 },
                    @{ kind = "key"; value = "Space"; delayMs = 0 },
                    @{ kind = "text"; value = "MACRO_2"; delayMs = 0 }
                )
                description = "Batch2 multi-step macro"
            },
            @{
                id = "rm-workflow"
                enabled = $true
                trigger = $rmWfHk.Text
                targetType = "workflow"
                targetValue = "wf_b2_case"
                workflowId = "wf_b2_case"
                description = "Batch2 trigger workflow"
            }
        )
        capsLayer = @{
            enabled = $false
            tapAction = "toggle_caps"
            shiftCapsTogglesNative = $true
            rules = @()
        }
        appProfiles = @()
    }
} | ConvertTo-Json -Depth 12
[System.IO.File]::WriteAllText($HarnessCfgPath, $cfgObj, [System.Text.UTF8Encoding]::new($false))
$HarnessLogFile = Join-Path $HarnessLogDir ("{0}_host.log" -f $Namespace)

$origFg = [Batch2E2E]::GetForegroundWindow()
$origClip = [Batch2E2E]::GetClipboardText()
$origCur = New-Object Batch2E2E+POINT
[void][Batch2E2E]::GetCursorPos([ref]$origCur)

$proc = $null
$rustyProc = $null
$targetRunspace = $null
$targetPs = $null
$targetHwnd = [IntPtr]::Zero
$targetEditHwnd = [IntPtr]::Zero
$openedExplorerWindowsBefore = @()

function Stop-ChildProcessTree([int]$ParentPid) {
    $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $ParentPid" -ErrorAction SilentlyContinue)
    foreach ($c in $children) {
        Stop-ChildProcessTree -ParentPid ([int]$c.ProcessId)
        try { Stop-Process -Id ([int]$c.ProcessId) -Force -ErrorAction SilentlyContinue } catch {}
    }
}

function Convert-ModBitsToVkArray([int]$ModBits) {
    $list = New-Object System.Collections.Generic.List[uint16]
    if (($ModBits -band 2) -ne 0) { $list.Add(0xA2) } # VK_LCONTROL
    if (($ModBits -band 1) -ne 0) { $list.Add(0xA4) } # VK_LMENU (Alt)
    if (($ModBits -band 4) -ne 0) { $list.Add(0xA0) } # VK_LSHIFT
    return $list.ToArray()
}

function Clear-TargetEditText([IntPtr]$EditHwnd) {
    [void][Batch2E2E]::SendMessageWStr($EditHwnd, [Batch2E2E]::WM_SETTEXT, [IntPtr]::Zero, "")
    Start-Sleep -Milliseconds 50
}

function Read-TargetEditText([IntPtr]$EditHwnd) {
    $sb = [System.Text.StringBuilder]::new(4096)
    [void][Batch2E2E]::GetWindowTextW($EditHwnd, $sb, $sb.Capacity)
    return $sb.ToString()
}

function Wait-TargetEditContains([IntPtr]$EditHwnd, [string]$Needle, [int]$TimeoutMs = 3500) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $cur = ""
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $cur = Read-TargetEditText $EditHwnd
        if ($cur.Contains($Needle)) { return $cur }
        Start-Sleep -Milliseconds 50
    }
    throw "等待靶板 EDIT 包含 '$Needle' 超时！(当前内容='$cur')"
}

try {
    # 启动隔离沙箱 Tools3000.exe
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.Arguments = "--no-elevate --lifecycle-test-instance --force-portable-search-service --namespace $Namespace"
    $psi.WorkingDirectory = Split-Path -Parent $ExePath
    $psi.UseShellExecute = $false
    $psi.Environment["LOCALAPPDATA"] = $HarnessLocal
    $psi.Environment["APPDATA"] = $HarnessRoaming
    $psi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi.Environment["TOOLS3000_DATA_DIR"] = $HarnessData
    $psi.Environment["TOOLS3000_DATA_ROOT"] = $HarnessData
    $psi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi.Environment["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi.Environment["TOOLS3000_E2E"] = "1"
    $psi.Environment["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
    $psi.Environment["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
    $psi.Environment["TOOLS3000_ALLOW_INJECTED_MOUSE"] = "1"
    $psi.Environment["TOOLS3000_PIPE_TOKEN"] = $PipeToken
    $psi.Environment["TOOLS3000_TEST_ONLY_DRIVE"] = $TargetDrive

    Write-Host "[INFO] 启动隔离沙箱 Tools3000.exe (Drive=$TargetDrive, Search=$hkSearch, WfCase=$hkWfCase, WfLua=$hkWfLua, WfExt=$hkWfExt)..." -ForegroundColor Cyan
    $proc = [System.Diagnostics.Process]::Start($psi)
    $targetPid = [uint32]$proc.Id
    Write-Host "[INFO] 隔离进程 PID=$targetPid" -ForegroundColor Gray

    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Toggle Search" -TimeoutMs 18000)
    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Workflow: wf_b2_case" -TimeoutMs 10000)
    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Workflow: wf_b2_lua" -TimeoutMs 10000)
    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Workflow: wf_b2_ext" -TimeoutMs 10000)
    Start-Sleep -Milliseconds 600
    Write-Host "[OK] 隔离 Tools3000 已就绪，核心热键与 3 条自定义动作流热键全部注册完成。" -ForegroundColor Green

    # =========================================================================
    # [1/5] #412 RustyFiles (rustyfiles.exe) 跨进程多通道目录探测 + 搜索自动锁定文件夹
    # =========================================================================
    Write-Host "`n── [1/5] #412 RustyFiles 多通道目录探测 -> 搜索自动锁定当前文件夹作用域实机校验 ──" -ForegroundColor Cyan
    $shellApp = New-Object -ComObject Shell.Application
    foreach ($w in $shellApp.Windows()) {
        try { $openedExplorerWindowsBefore += $w.HWND } catch {}
    }

    $rpsi = [System.Diagnostics.ProcessStartInfo]::new()
    $rpsi.FileName = $MockRustyExe
    # 窗口标题故意只给目录名（无完整路径），迫使 RustyFilesFolderHelper 通过跨进程 PEB 读取 RUSTYFILES_CONFIG_DIR 并消歧 session.json 多标签！
    $rustyTitle = "$(Split-Path -Leaf $RustyTargetDir) - RustyFiles"
    $rpsi.Arguments = "`"$rustyTitle`""
    $rpsi.WorkingDirectory = $HarnessRoot
    $rpsi.UseShellExecute = $false
    $rpsi.Environment["RUSTYFILES_CONFIG_DIR"] = $RustyCfgDir
    $rustyProc = [System.Diagnostics.Process]::Start($rpsi)
    $rustyHwnd = [IntPtr]::Zero
    $swR = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swR.ElapsedMilliseconds -lt 6000) {
        $rustyHwnd = [Batch2E2E]::FindVisibleWindowByTitleContains("RustyFiles", [uint32]$rustyProc.Id)
        if ($rustyHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 60
    }
    if ($rustyHwnd -eq [IntPtr]::Zero) { throw "[1/5] 模拟 rustyfiles.exe 窗口未能出现。" }
    if (-not [Batch2E2E]::ForceTopmostAndActivate($rustyHwnd, 80, 80)) {
        Start-Sleep -Milliseconds 150
        [void][Batch2E2E]::ForceTopmostAndActivate($rustyHwnd, 120, 120)
    }
    Start-Sleep -Milliseconds 250
    if ([Batch2E2E]::GetForegroundWindow() -ne $rustyHwnd) {
        throw "[1/5] 无法将模拟 rustyfiles.exe 窗口激活到前台 (fg=$([Batch2E2E]::GetForegroundWindow()), rusty=$rustyHwnd)！"
    }

    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Toggle Search"

    $searchHwnd = [IntPtr]::Zero
    $swSrch = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swSrch.ElapsedMilliseconds -lt 12000) {
        $childGpuiPids = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_GpuiHost.exe' AND ParentProcessId = $targetPid" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty ProcessId)
        foreach ($gpid in $childGpuiPids) {
            $candH = [Batch2E2E]::FindVisibleWindowByTitleContains("搜索", [uint32]$gpid)
            if ($candH -eq [IntPtr]::Zero) {
                $candH = [Batch2E2E]::FindVisibleWindowByTitleContains("Search", [uint32]$gpid)
            }
            if ($candH -ne [IntPtr]::Zero) { $searchHwnd = $candH; break }
        }
        if ($searchHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 120
    }
    if ($searchHwnd -eq [IntPtr]::Zero) { throw "[1/5] 在 rustyfiles.exe 前台触发搜索热键后，隔离 GPUI 搜索窗未出现！" }
    # Toggle Search 已完成同步目录探测并把 folderScope 传给搜索窗；立刻降级并隐藏模拟 rustyfiles.exe，避免其 TopMost 遮挡搜索框点击！
    [Batch2E2E]::DemoteTopmost($rustyHwnd)
    [void][Batch2E2E]::ShowWindow($rustyHwnd, 0)

    # 等待隔离搜索服务索引探针文件入库
    $pipeShortName = "Tools3000SearchPipe-$PipeToken"
    $indexedReady = $false
    $lastPipeErr = ""
    $swIdx = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swIdx.ElapsedMilliseconds -lt 75000) {
        try {
            $resp = Invoke-SearchPipeRpc -PipeName $pipeShortName -PayloadObj @{
                query = $ProbePrefix; searchMode = "name"; drives = @($TargetDrive); limit = 10
            } -ConnectTimeoutMs 1200
            if ($resp -and (-not $resp.initializing)) {
                try { [void](Invoke-SearchPipeRpc -PipeName $pipeShortName -PayloadObj @{ action = "catchup" } -ConnectTimeoutMs 2000) } catch {}
                $resp2 = Invoke-SearchPipeRpc -PipeName $pipeShortName -PayloadObj @{
                    query = $ProbePrefix; searchMode = "name"; drives = @($TargetDrive); limit = 10
                } -ConnectTimeoutMs 1200
                if ($resp2 -and $resp2.results) {
                    if ($resp2.results | Where-Object { $_.name -eq $ProbeFileName }) {
                        $indexedReady = $true; break
                    }
                }
            } else {
                $lastPipeErr = "initializing"
            }
        } catch {
            $lastPipeErr = $_.Exception.Message
        }
        Start-Sleep -Milliseconds 350
    }
    if (-not $indexedReady) { throw "[1/5] 等待隔离搜索服务索引 RustyFiles 探针文件超时！(lastErr=$lastPipeErr)" }

    $srchRc = New-Object Batch2E2E+RECT
    [void][Batch2E2E]::GetWindowRect($searchHwnd, [ref]$srchRc)
    $srchW = $srchRc.Right - $srchRc.Left
    $srchDpi = [Batch2E2E]::GetDpiForWindow($searchHwnd)
    if ($srchDpi -lt 96) { $srchDpi = 96 }
    $dpiScale = [double]$srchDpi / 96.0
    $logicalW = [double]$srchW / $dpiScale
    # 避开左侧文件夹作用域胶囊（宽约 47..268px，含清除按钮 x）与右侧操作按钮，精准点中输入框中央
    $inputLogicalX = [Math]::Min([Math]::Max(360.0, $logicalW * 0.48), [Math]::Max(360.0, $logicalW - 220.0))
    $inputRelX = [int]([Math]::Round($inputLogicalX * $dpiScale))
    $inputRelY = [int]([Math]::Round(68.0 * $dpiScale))
    # 临时置顶搜索窗，防止宿主桌面已有的置顶贴图/窗口遮挡输入点击与结果双击
    [void][Batch2E2E]::ForceTopmostAndActivate($searchHwnd, $inputRelX, $inputRelY)
    Start-Sleep -Milliseconds 120
    [Batch2E2E]::ClickScreen($srchRc.Left + $inputRelX, $srchRc.Top + $inputRelY)
    Start-Sleep -Milliseconds 120
    [Batch2E2E]::SendUnicodeText($ProbePrefix)
    Start-Sleep -Milliseconds 950

    $pathColX = $srchRc.Left + [int]([Math]::Round($srchW * 0.38))
    $revealedExplorer = $null
    $wrongOpenedDir = $null
    $normTargetDir = $RustyTargetDir.TrimEnd('\').ToLowerInvariant()
    $normDecoyDir = $DecoyOtherDir.TrimEnd('\').ToLowerInvariant()
    foreach ($logicalY in @(185, 212, 238, 165, 265)) {
        $tryY = $srchRc.Top + [int]([Math]::Round($logicalY * $dpiScale))
        [void][Batch2E2E]::SetForegroundWindow($searchHwnd)
        Start-Sleep -Milliseconds 80
        [Batch2E2E]::DoubleClickScreen($pathColX, $tryY)
        $swExp = [System.Diagnostics.Stopwatch]::StartNew()
        while ($swExp.ElapsedMilliseconds -lt 2000) {
            foreach ($w in $shellApp.Windows()) {
                try {
                    if ($openedExplorerWindowsBefore -contains $w.HWND) { continue }
                    $folderPath = $w.Document.Folder.Self.Path
                    if (-not $folderPath) { continue }
                    $normCur = $folderPath.TrimEnd('\').ToLowerInvariant()
                    if ($normCur -eq $normTargetDir) { $revealedExplorer = $w; break }
                    if ($normCur -eq $normDecoyDir) { $wrongOpenedDir = $folderPath; try { $w.Quit() } catch {}; break }
                } catch {}
            }
            if ($null -ne $revealedExplorer -or $null -ne $wrongOpenedDir) { break }
            Start-Sleep -Milliseconds 120
        }
        if ($null -ne $revealedExplorer -or $null -ne $wrongOpenedDir) { break }
    }
    if ($null -ne $wrongOpenedDir) {
        throw "[1/5] 命中了干扰目录 '$wrongOpenedDir' 而非 RustyFiles 活动标签目录 '$RustyTargetDir'，说明 #412 目录作用域未生效！"
    }
    if ($null -eq $revealedExplorer) {
        throw "[1/5] 未能从 RustyFiles 文件夹作用域搜索结果中定位打开 '$RustyTargetDir'！"
    }
    try { $revealedExplorer.Quit() } catch {}
    # 按 Esc 隐藏搜索窗，并关闭模拟 rustyfiles.exe
    [void][Batch2E2E]::ForceTopmostAndActivate($searchHwnd, 0, 0)
    [Batch2E2E]::DemoteTopmost($searchHwnd)
    [Batch2E2E]::KeyTap(0x1B)
    Start-Sleep -Milliseconds 180
    try { if ($rustyProc -and -not $rustyProc.HasExited) { $rustyProc.Kill() } } catch {}
    $rustyProc = $null
    Write-Host "[OK] [1/5] #412 RustyFiles (PEB 环境变量 + session.json 多标签标题消歧 -> 文件夹内搜索作用域) 实机闭环通过！" -ForegroundColor Green

    # =========================================================================
    # 启动独立 STA 靶板窗口（指定类名 $TargetClassName，内嵌多行 EDIT 控件，同时供 [2/5] 与 [4/5] 使用）
    # =========================================================================
    $sharedBox = [hashtable]::Synchronized(@{ Ready = $false; FormHwnd = [IntPtr]::Zero; EditHwnd = [IntPtr]::Zero; CloseNow = $false; Err = "" })
    $targetRunspace = [System.Management.Automation.Runspaces.RunspaceFactory]::CreateRunspace()
    $targetRunspace.ApartmentState = [System.Threading.ApartmentState]::STA
    $targetRunspace.ThreadOptions = [System.Management.Automation.Runspaces.PSThreadOptions]::ReuseThread
    $targetRunspace.Open()
    $targetPs = [PowerShell]::Create()
    $targetPs.Runspace = $targetRunspace
    [void]$targetPs.AddScript({
        param($Box, $ClsName)
        try {
            if ($PSVersionTable.PSVersion.Major -ge 6) {
                foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives", "System.Windows.Forms", "System.Windows.Forms.Primitives", "System.ComponentModel.Primitives")) {
                    try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
                }
            } else {
                Add-Type -AssemblyName System.Windows.Forms
                Add-Type -AssemblyName System.Drawing
            }
            Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class TargetWndHost {
    public delegate IntPtr WndProcDelegate(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct WNDCLASSEXW {
        public uint cbSize, style;
        public IntPtr lpfnWndProc;
        public int cbClsExtra, cbWndExtra;
        public IntPtr hInstance, hIcon, hCursor, hbrBackground;
        public string lpszMenuName, lpszClassName;
        public IntPtr hIconSm;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct MSG { public IntPtr hwnd; public uint message; public IntPtr wParam, lParam; public uint time; public int ptX, ptY; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr GetModuleHandleW(string s);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern ushort RegisterClassExW(ref WNDCLASSEXW w);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr CreateWindowExW(uint ex, string cls, string ttl, uint st, int x, int y, int w, int h, IntPtr p, IntPtr m, IntPtr i, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
    [DllImport("user32.dll")] public static extern bool UpdateWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr DefWindowProcW(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool DestroyWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool PeekMessageW(out MSG m, IntPtr h, uint mn, uint mx, uint rm);
    [DllImport("user32.dll")] public static extern bool TranslateMessage(ref MSG m);
    [DllImport("user32.dll")] public static extern IntPtr DispatchMessageW(ref MSG m);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateSolidBrush(uint c);
    private static WndProcDelegate _proc;
    public static IntPtr CreateHost(string clsName, out IntPtr editHwnd) {
        IntPtr hInst = GetModuleHandleW(null);
        _proc = (h, m, w, l) => DefWindowProcW(h, m, w, l);
        var wc = new WNDCLASSEXW {
            cbSize = (uint)Marshal.SizeOf(typeof(WNDCLASSEXW)),
            lpfnWndProc = Marshal.GetFunctionPointerForDelegate(_proc),
            hInstance = hInst,
            hbrBackground = CreateSolidBrush(0x00FAFAFA),
            lpszClassName = clsName
        };
        RegisterClassExW(ref wc);
        IntPtr form = CreateWindowExW(0x00000008, clsName, "Batch2 E2E Target Canvas", 0x10CF0000, 180, 120, 760, 560, IntPtr.Zero, IntPtr.Zero, hInst, IntPtr.Zero);
        // 顶部小区域放置多行 EDIT 接收文本，下方大面积空白画布供鼠标右键自由划手势/画圆
        editHwnd = CreateWindowExW(0x00000200, "EDIT", "", 0x50200044, 20, 16, 700, 120, form, IntPtr.Zero, hInst, IntPtr.Zero);
        ShowWindow(form, 5);
        UpdateWindow(form);
        return form;
    }
}
"@
            $eh = [IntPtr]::Zero
            $fh = [TargetWndHost]::CreateHost($ClsName, [ref]$eh)
            $Box.FormHwnd = $fh
            $Box.EditHwnd = $eh
            $Box.Ready = $true
            $msg = New-Object TargetWndHost+MSG
            while (-not $Box.CloseNow) {
                while ([TargetWndHost]::PeekMessageW([ref]$msg, [IntPtr]::Zero, 0, 0, 1)) {
                    [void][TargetWndHost]::TranslateMessage([ref]$msg)
                    [void][TargetWndHost]::DispatchMessageW([ref]$msg)
                }
                [System.Threading.Thread]::Sleep(8)
            }
            if ($fh -ne [IntPtr]::Zero) { [void][TargetWndHost]::DestroyWindow($fh) }
        } catch {
            $Box.Err = $_.Exception.ToString()
            $Box.Ready = $true
        }
    }).AddArgument($sharedBox).AddArgument($TargetClassName)
    $null = $targetPs.BeginInvoke()
    $swT = [System.Diagnostics.Stopwatch]::StartNew()
    while (-not $sharedBox.Ready -and $swT.ElapsedMilliseconds -lt 6000) { Start-Sleep -Milliseconds 30 }
    if ($sharedBox.Err) { throw "启动 STA 靶板窗口失败: $($sharedBox.Err)" }
    $targetHwnd = $sharedBox.FormHwnd
    $targetEditHwnd = $sharedBox.EditHwnd
    if ($targetHwnd -eq [IntPtr]::Zero -or $targetEditHwnd -eq [IntPtr]::Zero) { throw "STA 靶板或 EDIT 句柄为空。" }

    $tRc = New-Object Batch2E2E+RECT
    [void][Batch2E2E]::GetWindowRect($targetHwnd, [ref]$tRc)
    # 鼠标右键手势画布中心位于靶板窗下半部安全空白区，点击顶部 EDIT 保证焦点
    $editClickX = $tRc.Left + 140
    $editClickY = $tRc.Top + 72
    $canvasCx = $tRc.Left + 380
    $canvasCy = $tRc.Top + 360

    function Focus-TargetEdit {
        [void][Batch2E2E]::ForceTopmostAndActivate($targetHwnd, 0, 0)
        Start-Sleep -Milliseconds 80
        [Batch2E2E]::ClickScreen($editClickX, $editClickY)
        Start-Sleep -Milliseconds 80
    }

    # =========================================================================
    # [2/5] #291 鼠标手势 3 项增强实机闭环（全局继承 + 应用覆写 + 应用屏蔽 + SHAPE:circle + 一步静默 OCR #59）
    # =========================================================================
    Write-Host "`n── [2/5] #291 鼠标手势全局继承/覆盖/精准屏蔽 + `$1 自由形状(SHAPE:circle) + 一步静默OCR(#59) 实机校验 ──" -ForegroundColor Cyan

    # 2.1 全局继承：batch2_app 未定义 R -> 必须自动继承 default 的 R -> SendText("GLOBAL_R_OK")
    Focus-TargetEdit
    Clear-TargetEditText $targetEditHwnd
    [Batch2E2E]::RightDragLine($canvasCx - 90, $canvasCy, $canvasCx + 90, $canvasCy, 14)
    $rText = Wait-TargetEditContains -EditHwnd $targetEditHwnd -Needle "GLOBAL_R_OK" -TimeoutMs 3500
    Write-Host "  [OK] (1/5) 应用配置集自动继承全局手势 R -> '$rText'" -ForegroundColor Green

    # 2.2 应用覆写：batch2_app 覆写了 L -> SendText("APP_OVERRIDE_L_OK")，绝不触发 GLOBAL_L_OK
    Focus-TargetEdit
    Clear-TargetEditText $targetEditHwnd
    [Batch2E2E]::RightDragLine($canvasCx + 90, $canvasCy, $canvasCx - 90, $canvasCy, 14)
    $lText = Wait-TargetEditContains -EditHwnd $targetEditHwnd -Needle "APP_OVERRIDE_L_OK" -TimeoutMs 3500
    if ($lText.Contains("GLOBAL_L_OK")) { throw "[2/5] 应用覆写 L 误回退执行了全局动作！" }
    Write-Host "  [OK] (2/5) 应用优先覆写全局手势 L -> '$lText'" -ForegroundColor Green

    # 2.3 应用精准屏蔽：batch2_app 将 D 设为 enabled=false -> 必须精准阻断，绝不回退执行 GLOBAL_D_OK
    Focus-TargetEdit
    Clear-TargetEditText $targetEditHwnd
    [Batch2E2E]::RightDragLine($canvasCx, $canvasCy - 90, $canvasCx, $canvasCy + 90, 14)
    Start-Sleep -Milliseconds 600
    $dText = Read-TargetEditText $targetEditHwnd
    if ($dText.Contains("GLOBAL_D_OK")) { throw "[2/5] 应用精准禁用 D 失效，竟回退执行了全局动作 '$dText'！" }
    Write-Host "  [OK] (3/5) 应用精准屏蔽 D 生效，未回退全局（EDIT='$dText'）" -ForegroundColor Green

    # 2.4 $1 自由形状匹配：手绘 36 点顺时针圆 -> 命中 SHAPE:circle -> SendText("SHAPE_CIRCLE_OK")
    Focus-TargetEdit
    Clear-TargetEditText $targetEditHwnd
    [Batch2E2E]::RightDrawCircle($canvasCx, $canvasCy, 85, 36)
    $cText = Wait-TargetEditContains -EditHwnd $targetEditHwnd -Needle "SHAPE_CIRCLE_OK" -TimeoutMs 4000
    Write-Host "  [OK] (4/5) 32 点 `$1 自由形状手势 SHAPE:circle 实机命中 -> '$cText'" -ForegroundColor Green

    # 2.5 内置命令 #59 一步框选 OCR 并静默复制：划 U -> 唤起 Tools3000_CaptureOverlay，随后按 Esc 退出
    Focus-TargetEdit
    [Batch2E2E]::RightDragLine($canvasCx, $canvasCy + 90, $canvasCx, $canvasCy - 90, 14)
    $ocrOverlay = [IntPtr]::Zero
    $swOcr = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swOcr.ElapsedMilliseconds -lt 5000) {
        $ocrOverlay = [Batch2E2E]::FindByClassForProcess("Tools3000_CaptureOverlay", $targetPid, $true)
        if ($ocrOverlay -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 50
    }
    if ($ocrOverlay -eq [IntPtr]::Zero) {
        throw "[2/5] 划动绑定了 BuiltinCommand #59 (CaptureRegionOcrSilentCopy) 的手势 U 后，未弹出 Tools3000_CaptureOverlay！"
    }
    Start-Sleep -Milliseconds 200
    [void][Batch2E2E]::SetForegroundWindow($ocrOverlay)
    Start-Sleep -Milliseconds 60
    [void][Batch2E2E]::PostMessageW($ocrOverlay, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero)
    [Batch2E2E]::KeyTap(0x1B)
    $overlayGone = $false
    $swGone = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swGone.ElapsedMilliseconds -lt 4000) {
        if ([Batch2E2E]::FindByClassForProcess("Tools3000_CaptureOverlay", $targetPid, $true) -eq [IntPtr]::Zero) {
            $overlayGone = $true
            break
        }
        Start-Sleep -Milliseconds 60
    }
    if (-not $overlayGone) {
        throw "[2/5] 按 Esc 后 Tools3000_CaptureOverlay 未能关闭！"
    }
    Start-Sleep -Milliseconds 200
    Write-Host "  [OK] (5/5) 手势 U 触发 BuiltinCommand #59 (一步框选 OCR 并复制) 成功唤起并安全退出框选层！" -ForegroundColor Green
    Write-Host "[OK] [2/5] #291 鼠标手势 3 项增强全部实机闭环通过！" -ForegroundColor Green

    # =========================================================================
    # [3/5] #404 动作流（命名转换 + 内联 Lua 5.5 + UTF-8 静默外部脚本）实机闭环
    # =========================================================================
    Write-Host "`n── [3/5] #404 动作流命名转换 / 内联 Lua 5.5 / UTF-8 静默外部脚本实机校验 ──" -ForegroundColor Cyan
    Focus-TargetEdit
    Start-Sleep -Milliseconds 250

    # 3.1 命名转换 to_snake_case
    [void][Batch2E2E]::SetClipboardText("HTTPServerURL")
    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Workflow: wf_b2_case"
    [void](Wait-ClipboardEquals -Expected "http_server_url" -TimeoutMs 5000)
    Write-Host "  [OK] (1/3) 动作流命名转换 to_snake_case: 'HTTPServerURL' -> 'http_server_url'" -ForegroundColor Green

    # 3.2 内联 Lua 5.5 沙箱脚本
    [void][Batch2E2E]::SetClipboardText("helloTools")
    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Workflow: wf_b2_lua"
    [void](Wait-ClipboardEquals -Expected "LUA_HELLOTOOLS_OK" -TimeoutMs 5000)
    Write-Host "  [OK] (2/3) 动作流内联 Lua 5.5 沙箱: 'helloTools' -> 'LUA_HELLOTOOLS_OK'" -ForegroundColor Green

    # 3.3 UTF-8 静默外部脚本管道 (PowerShell stdin -> stdout 含中文)
    [void][Batch2E2E]::SetClipboardText("batch2_utf8")
    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Workflow: wf_b2_ext"
    [void](Wait-ClipboardEquals -Expected "EXT_中文_BATCH2_UTF8" -TimeoutMs 10000)
    Write-Host "  [OK] (3/3) 动作流 UTF-8 静默外部脚本管道: 'batch2_utf8' -> 'EXT_中文_BATCH2_UTF8'" -ForegroundColor Green
    Write-Host "[OK] [3/5] #404 动作流脚本化 3 项实机闭环全部通过！" -ForegroundColor Green

    # =========================================================================
    # [4/5] #384 + #115 KeyboardRemapper（多行模板无损粘贴 + 多步键序宏 + 触发动作流）实机闭环
    # =========================================================================
    Write-Host "`n── [4/5] #384+#115 KeyboardRemapper 多行模板无损粘贴 / 多步宏 / 触发动作流实机校验 ──" -ForegroundColor Cyan

    # 4.1 多行模板 ({{date}}) + 无损还原用户原剪贴板
    $sentinelClip = "CLIP_SENTINEL_PRESERVE_$UniqueTag"
    $todayStr = (Get-Date).ToString("yyyy-MM-dd")
    [void][Batch2E2E]::SetClipboardText($sentinelClip)
    Focus-TargetEdit
    Clear-TargetEditText $targetEditHwnd
    [Batch2E2E]::SendKeyCombo((Convert-ModBitsToVkArray $rmTmplHk.Mod), [uint16]$rmTmplHk.Vk)
    $tmplOut = Wait-TargetEditContains -EditHwnd $targetEditHwnd -Needle "LineB_OK" -TimeoutMs 4000
    if (-not $tmplOut.Contains("LineA_$todayStr")) {
        throw "[4/5] 多行模板未正确展开当日日期 ($todayStr)，实际输出='$tmplOut'"
    }
    # 等待无损剪贴板异步快照还原完成
    [void](Wait-ClipboardEquals -Expected $sentinelClip -TimeoutMs 3500)
    Write-Host "  [OK] (1/3) 多行模板展开成功 (含 LineA_$todayStr + LineB_OK)，且原剪贴板无损恢复！" -ForegroundColor Green

    # 4.2 多步键序宏 (text -> delay -> key(Space) -> text)
    Focus-TargetEdit
    Clear-TargetEditText $targetEditHwnd
    [Batch2E2E]::SendKeyCombo((Convert-ModBitsToVkArray $rmMacroHk.Mod), [uint16]$rmMacroHk.Vk)
    $macroOut = Wait-TargetEditContains -EditHwnd $targetEditHwnd -Needle "MACRO_1 MACRO_2" -TimeoutMs 4000
    Write-Host "  [OK] (2/3) 多步键序宏回放成功 -> '$macroOut'" -ForegroundColor Green

    # 4.3 KeyboardRemapper 直接绑定并触发动作流 (workflow: wf_b2_case)
    [void][Batch2E2E]::SetClipboardText("MyFirstVariableName")
    Focus-TargetEdit
    [Batch2E2E]::SendKeyCombo((Convert-ModBitsToVkArray $rmWfHk.Mod), [uint16]$rmWfHk.Vk)
    [void](Wait-ClipboardEquals -Expected "my_first_variable_name" -TimeoutMs 5000)
    Write-Host "  [OK] (3/3) KeyboardRemapper 快捷键直接触发动作流 -> 'my_first_variable_name'" -ForegroundColor Green
    Write-Host "[OK] [4/5] #384 + #115 键盘映射增强 3 项实机闭环全部通过！" -ForegroundColor Green

    # 先关闭靶板窗口，避免顶置遮挡接下来的 GPUI 设置窗截图采样
    $sharedBox.CloseNow = $true
    Start-Sleep -Milliseconds 180

    # =========================================================================
    # [5/5] 设置页全局搜索态点击左侧导航自动清搜索框并切换右侧视图实机闭环
    # =========================================================================
    Write-Host "`n── [5/5] 设置页全局搜索态点击左侧导航自动清搜索框并切换右侧页面实机校验 ──" -ForegroundColor Cyan
    $msgHwnd = [Batch2E2E]::FindMessageWindowForProcess($targetPid)
    if ($msgHwnd -eq [IntPtr]::Zero) { throw "[5/5] 未找到隔离 Tools3000 MessageWindow。" }
    [void][Batch2E2E]::PostMessageW($msgHwnd, [Batch2E2E]::WM_TOOLS3000_SHOW_SETTINGS, [IntPtr]::Zero, [IntPtr]::Zero)

    $settingsHwnd = [IntPtr]::Zero
    $swSet = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swSet.ElapsedMilliseconds -lt 12000) {
        $childGpuiPids = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_GpuiHost.exe' AND ParentProcessId = $targetPid" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty ProcessId)
        foreach ($gpid in $childGpuiPids) {
            $candH = [Batch2E2E]::FindVisibleWindowByTitleContains("设置", [uint32]$gpid)
            if ($candH -eq [IntPtr]::Zero) {
                $candH = [Batch2E2E]::FindVisibleWindowByTitleContains("Settings", [uint32]$gpid)
            }
            if ($candH -ne [IntPtr]::Zero) { $settingsHwnd = $candH; break }
        }
        if ($settingsHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 120
    }
    if ($settingsHwnd -eq [IntPtr]::Zero) { throw "[5/5] 发送 WM_TOOLS3000_SHOW_SETTINGS 后隔离 GPUI 设置窗未弹出！" }

    [void][Batch2E2E]::ForceTopmostAndActivate($settingsHwnd, 0, 0)
    Start-Sleep -Milliseconds 700

    $setRc = New-Object Batch2E2E+RECT
    [void][Batch2E2E]::GetWindowRect($settingsHwnd, [ref]$setRc)
    $setW = $setRc.Right - $setRc.Left
    $setH = $setRc.Bottom - $setRc.Top
    $setDpi = [Batch2E2E]::GetDpiForWindow($settingsHwnd)
    if ($setDpi -lt 96) { $setDpi = 96 }
    $setScale = [double]$setDpi / 96.0
    Write-Host "[INFO] 设置窗几何: ${setW}x${setH} @ ($($setRc.Left),$($setRc.Top)), dpi=$setDpi, scale=$([Math]::Round($setScale,2))" -ForegroundColor Gray

    # 采样区域定义：左上搜索框 (x:14..216, y:42..74) + 右侧主内容纸张区 (x:260..860, y:52..480)
    $sbX = $setRc.Left + [int]([Math]::Round(14.0 * $setScale))
    $sbY = $setRc.Top  + [int]([Math]::Round(42.0 * $setScale))
    $sbW = [int]([Math]::Round(202.0 * $setScale))
    $sbH = [int]([Math]::Round(32.0 * $setScale))

    $ctX = $setRc.Left + [int]([Math]::Round(260.0 * $setScale))
    $ctY = $setRc.Top  + [int]([Math]::Round(52.0 * $setScale))
    $ctW = [Math]::Min([int]([Math]::Round(620.0 * $setScale)), [Math]::Max(200, $setW - [int]([Math]::Round(280.0 * $setScale))))
    $ctH = [Math]::Min([int]([Math]::Round(440.0 * $setScale)), [Math]::Max(200, $setH - [int]([Math]::Round(90.0 * $setScale))))

    $bmpSearchBoxInitial = Capture-ScreenRegion $sbX $sbY $sbW $sbH
    $bmpContentInitial   = Capture-ScreenRegion $ctX $ctY $ctW $ctH

    # 1. 点击搜索框并输入 "双击" 进入全局搜索态
    [Batch2E2E]::ClickScreen($setRc.Left + [int]([Math]::Round(110.0 * $setScale)), $setRc.Top + [int]([Math]::Round(58.0 * $setScale)))
    Start-Sleep -Milliseconds 150
    [Batch2E2E]::SendUnicodeText("双击")
    Start-Sleep -Milliseconds 650

    $bmpSearchBoxQuery = Capture-ScreenRegion $sbX $sbY $sbW $sbH
    $bmpContentQuery   = Capture-ScreenRegion $ctX $ctY $ctW $ctH

    $diffInitialVsQuery = Measure-BitmapDiffRatio $bmpContentInitial $bmpContentQuery
    $diffBoxInitialVsQuery = Measure-BitmapDiffRatio $bmpSearchBoxInitial $bmpSearchBoxQuery
    Write-Host "[INFO] 进入全局搜索态像素差异: 右侧内容=$([Math]::Round($diffInitialVsQuery*100,2))%, 搜索框=$([Math]::Round($diffBoxInitialVsQuery*100,2))%" -ForegroundColor Gray
    if ($diffInitialVsQuery -lt 0.02) {
        throw "[5/5] 在设置页搜索框输入 '双击' 后右侧内容未进入全局搜索视图！(diff=$diffInitialVsQuery)"
    }

    # 2. 全局搜索态下点击左侧菜单「功能模块」(Y=155, X=100 逻辑坐标)
    [Batch2E2E]::ClickScreen($setRc.Left + [int]([Math]::Round(100.0 * $setScale)), $setRc.Top + [int]([Math]::Round(155.0 * $setScale)))
    Start-Sleep -Milliseconds 700

    $bmpSearchBoxAfterNav = Capture-ScreenRegion $sbX $sbY $sbW $sbH
    $bmpContentAfterNav   = Capture-ScreenRegion $ctX $ctY $ctW $ctH

    $diffQueryVsAfterNav = Measure-BitmapDiffRatio $bmpContentQuery $bmpContentAfterNav
    $diffInitialVsAfterNav = Measure-BitmapDiffRatio $bmpContentInitial $bmpContentAfterNav
    $diffBoxQueryVsAfterNav = Measure-BitmapDiffRatio $bmpSearchBoxQuery $bmpSearchBoxAfterNav

    $bmpSearchBoxInitial.Dispose(); $bmpContentInitial.Dispose()
    $bmpSearchBoxQuery.Dispose(); $bmpContentQuery.Dispose()
    $bmpSearchBoxAfterNav.Dispose(); $bmpContentAfterNav.Dispose()

    Write-Host "[INFO] 点击左侧菜单后像素差异: 搜索态->新页=$([Math]::Round($diffQueryVsAfterNav*100,2))%, 初始页->新页=$([Math]::Round($diffInitialVsAfterNav*100,2))%, 搜索框变动=$([Math]::Round($diffBoxQueryVsAfterNav*100,2))%" -ForegroundColor Gray
    if ($diffQueryVsAfterNav -lt 0.025) {
        throw "[5/5] 全局搜索态下点击左侧菜单后，右侧视图未退出搜索或未切换！(diffQueryVsAfterNav=$diffQueryVsAfterNav)"
    }
    if ($diffBoxQueryVsAfterNav -lt 0.008) {
        throw "[5/5] 全局搜索态下点击左侧菜单后，左上搜索框未自动清空！(diffBoxQueryVsAfterNav=$diffBoxQueryVsAfterNav)"
    }
    [Batch2E2E]::DemoteTopmost($settingsHwnd)
    Write-Host "[OK] [5/5] 设置页全局搜索态点击左侧导航自动清空搜索框并即时切换右侧视图实机闭环通过！" -ForegroundColor Green

    Write-Host "`n===============================================================================" -ForegroundColor Green
    Write-Host " [PASS] 第二批全量实机桌面 E2E 门禁 5/5 全部通过！" -ForegroundColor Green
    Write-Host "===============================================================================" -ForegroundColor Green
    exit 0
}
catch {
    Write-Host "`n=== tools3000.log key lines (ActiveFolder/Rusty/folderScope/search.openFolder) ===" -ForegroundColor Yellow
    try {
        (Get-LogTextSafe $HarnessLogFile) -split "`r?`n" | Where-Object {
            ($_ -match 'Rusty|folderScope|ActiveFolder|目录|作用域|openFolder|reveal|Toggle Search|showSearch|applyScope|search\.openFile') -and ($_ -notmatch 'search\.openViewport')
        } | Select-Object -Last 60 | ForEach-Object {
            Write-Host "  $_" -ForegroundColor DarkCyan
        }
    } catch {}
    Write-Host "`n=== shellApp.Windows() current paths ===" -ForegroundColor Yellow
    try {
        foreach ($w in $shellApp.Windows()) {
            try {
                $isBefore = $openedExplorerWindowsBefore -contains $w.HWND
                Write-Host ("  hwnd={0} before={1} path={2}" -f $w.HWND, $isBefore, $w.Document.Folder.Self.Path) -ForegroundColor DarkCyan
            } catch {}
        }
    } catch {}
    Write-Host "`n=== tools3000.log tail (last 40 lines) ===" -ForegroundColor Yellow
    try {
        (Get-LogTextSafe $HarnessLogFile) -split "`r?`n" | Select-Object -Last 40 | ForEach-Object {
            Write-Host "  $_" -ForegroundColor DarkYellow
        }
    } catch {}
    throw
}
finally {
    try {
        if ($sharedBox) { $sharedBox.CloseNow = $true }
        if ($targetPs) { $targetPs.Dispose() }
        if ($targetRunspace) { $targetRunspace.Close(); $targetRunspace.Dispose() }
    } catch {}
    try {
        if ($rustyProc -and -not $rustyProc.HasExited) { $rustyProc.Kill() }
    } catch {}
    try {
        if ($proc -and -not $proc.HasExited) {
            Stop-ChildProcessTree -ParentPid $proc.Id
            $proc.Kill()
            $proc.WaitForExit(3000) | Out-Null
        }
        Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_Service.exe'" -ErrorAction SilentlyContinue |
            Where-Object { $_.CommandLine -and $_.CommandLine.Contains($PipeToken) } |
            ForEach-Object { try { Stop-Process -Id ([int]$_.ProcessId) -Force -ErrorAction SilentlyContinue } catch {} }
    } catch {}
    # 恢复原剪贴板、原鼠标位置与原前台窗口
    try {
        if ($null -ne $origClip) { [void][Batch2E2E]::SetClipboardText($origClip) }
        [void][Batch2E2E]::SetCursorPos($origCur.X, $origCur.Y)
        if ($origFg -ne [IntPtr]::Zero -and [Batch2E2E]::IsWindow($origFg)) {
            [void][Batch2E2E]::SetForegroundWindow($origFg)
        }
    } catch {}
    Start-Sleep -Milliseconds 300
    if (Test-Path -LiteralPath $HarnessRoot) {
        Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
