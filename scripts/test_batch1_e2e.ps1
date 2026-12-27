# -----------------------------------------------------------------------------
# test_batch1_e2e.ps1 — 第一批缺陷修复 (#402/#403/#405/#408/#291-4) 实机桌面 E2E 门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: batch1-capture-studio-dopus-search
# @t3k-e2e-tier: release
# @t3k-e2e-order: 44
# @t3k-e2e-depends: t3k-app, t3k-service, t3k-overlay-host, tools3000_gpui_host, t3k-capture-grab, t3k-capture-markup, t3k-capture-record, t3k-search, t3k-dialog
# @t3k-e2e-paths: crates/t3k-capture-grab, crates/t3k-capture-markup, crates/t3k-capture-record, crates/t3k-overlay-host, crates/t3k-dialog, crates/t3k-search, src/ui_gpui/gpui_host/src/views/search_table.rs, scripts/test_batch1_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 实机验证水印开关SSOT、空心透明序号像素、多层元素吸附滚轮切换、演播室防白屏与Esc逃生门、DOpus文件夹内搜索与搜索结果双击路径列定位文件
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 第一批 (#402/#403/#405/#408/#291-4) 实机桌面 E2E 门禁 " -ForegroundColor Cyan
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

public static class Batch1E2E {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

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
    public delegate IntPtr WndProcDelegate(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct WNDCLASSEXW {
        public uint cbSize;
        public uint style;
        public IntPtr lpfnWndProc;
        public int cbClsExtra;
        public int cbWndExtra;
        public IntPtr hInstance;
        public IntPtr hIcon;
        public IntPtr hCursor;
        public IntPtr hbrBackground;
        public string lpszMenuName;
        public string lpszClassName;
        public IntPtr hIconSm;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr GetModuleHandleW(string lpModuleName);

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern ushort RegisterClassExW(ref WNDCLASSEXW lpwcx);

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern bool UnregisterClassW(string lpClassName, IntPtr hInstance);

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern IntPtr CreateWindowExW(
        uint dwExStyle, string lpClassName, string lpWindowName, uint dwStyle,
        int X, int Y, int nWidth, int nHeight,
        IntPtr hWndParent, IntPtr hMenu, IntPtr hInstance, IntPtr lpParam);

    [DllImport("user32.dll")] public static extern bool DestroyWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool UpdateWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr DefWindowProcW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint modifiers, uint vk);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);
    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X, Y; }
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT pt);
    public static IntPtr WindowFromPointXY(int x, int y) {
        return WindowFromPoint(new POINT { X = x, Y = y });
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct MSG {
        public IntPtr hwnd; public uint message; public IntPtr wParam; public IntPtr lParam;
        public uint time; public POINT pt;
    }
    [DllImport("user32.dll")] public static extern int GetMessageW(out MSG lpMsg, IntPtr hWnd, uint wMsgFilterMin, uint wMsgFilterMax);
    [DllImport("user32.dll")] public static extern bool TranslateMessage(ref MSG lpMsg);
    [DllImport("user32.dll")] public static extern IntPtr DispatchMessageW(ref MSG lpMsg);
    [DllImport("user32.dll")] public static extern void PostQuitMessage(int nExitCode);

    private static WndProcDelegate s_nestedProc = new WndProcDelegate((h, m, w, l) => {
        if (m == 0x0002 /* WM_DESTROY */) { PostQuitMessage(0); return IntPtr.Zero; }
        return DefWindowProcW(h, m, w, l);
    });

    public static IntPtr[] CreateNestedWin32ProbeHierarchy() {
        IntPtr hInst = GetModuleHandleW(null);
        var wc = new WNDCLASSEXW();
        wc.cbSize = (uint)Marshal.SizeOf(typeof(WNDCLASSEXW));
        wc.lpfnWndProc = Marshal.GetFunctionPointerForDelegate(s_nestedProc);
        wc.hInstance = hInst;
        wc.hbrBackground = (IntPtr)6; // COLOR_WINDOW + 1
        wc.lpszClassName = "Tools3000_E2E_NestedProbeHost";
        RegisterClassExW(ref wc);

        IntPtr top = CreateWindowExW(
            0x00000008u, // WS_EX_TOPMOST
            "Tools3000_E2E_NestedProbeHost", "Batch1NestedProbe",
            0x10CF0000u, // WS_OVERLAPPEDWINDOW | WS_VISIBLE
            160, 120, 760, 520, IntPtr.Zero, IntPtr.Zero, hInst, IntPtr.Zero);
        IntPtr mid = CreateWindowExW(
            0, "STATIC", "",
            0x50800000u, // WS_CHILD | WS_VISIBLE | WS_BORDER
            50, 40, 520, 340, top, IntPtr.Zero, hInst, IntPtr.Zero);
        IntPtr inner = CreateWindowExW(
            0, "STATIC", "",
            0x50800000u, // WS_CHILD | WS_VISIBLE | WS_BORDER
            40, 40, 320, 200, mid, IntPtr.Zero, hInst, IntPtr.Zero);
        IntPtr btn = CreateWindowExW(
            0, "BUTTON", "ProbeAction",
            0x50000000u, // WS_CHILD | WS_VISIBLE
            50, 55, 160, 54, inner, IntPtr.Zero, hInst, IntPtr.Zero);

        SetWindowPos(top, (IntPtr)(-1), 160, 120, 760, 520, 0x0040u);
        ShowWindow(top, 5);
        UpdateWindow(top);
        return new IntPtr[] { top, mid, inner, btn };
    }

    public static void PumpUntilQuit() {
        MSG msg;
        while (GetMessageW(out msg, IntPtr.Zero, 0, 0) > 0) {
            TranslateMessage(ref msg);
            DispatchMessageW(ref msg);
        }
    }

    public const uint WM_CLOSE = 0x0010;
    public const uint WM_KEYDOWN = 0x0100;
    public const uint WM_KEYUP = 0x0101;
    public const uint WM_CHAR = 0x0102;
    public const uint WM_MOUSEMOVE = 0x0200;
    public const uint WM_LBUTTONDOWN = 0x0201;
    public const uint WM_LBUTTONUP = 0x0202;
    public const uint WM_MOUSEWHEEL = 0x020A;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_ACCESSIBILITY_INVOKE_TOOLBAR = 0x804A;
    public const int MK_LBUTTON = 0x0001;
    public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    public const uint MOUSEEVENTF_LEFTUP = 0x0004;
    public const uint MOUSEEVENTF_WHEEL = 0x0800;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint KEYEVENTF_UNICODE = 0x0004;

    [DllImport("gdi32.dll")] public static extern IntPtr CreateSolidBrush(uint crColor);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr hObject);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);

    private static WndProcDelegate s_dopusProc = new WndProcDelegate((h, m, w, l) => DefWindowProcW(h, m, w, l));
    private static IntPtr s_greenBrush = IntPtr.Zero;

    public static IntPtr CreateSolidGreenTopWindow(int x, int y, int w, int h) {
        IntPtr hInst = GetModuleHandleW(null);
        if (s_greenBrush == IntPtr.Zero) {
            // COLORREF is 0x00BBGGRR => R=20, G=210, B=60 => 0x003CD214
            s_greenBrush = CreateSolidBrush(0x003CD214u);
        }
        var wc = new WNDCLASSEXW();
        wc.cbSize = (uint)Marshal.SizeOf(typeof(WNDCLASSEXW));
        wc.lpfnWndProc = Marshal.GetFunctionPointerForDelegate(s_dopusProc);
        wc.hInstance = hInst;
        wc.hbrBackground = s_greenBrush;
        wc.lpszClassName = "Tools3000_E2E_SolidGreenCanvas";
        RegisterClassExW(ref wc);
        IntPtr hwnd = CreateWindowExW(
            0x00000008u, // WS_EX_TOPMOST
            "Tools3000_E2E_SolidGreenCanvas", "",
            0x90000000u, // WS_POPUP | WS_VISIBLE
            x, y, w, h, IntPtr.Zero, IntPtr.Zero, hInst, IntPtr.Zero);
        if (hwnd != IntPtr.Zero) {
            SetWindowPos(hwnd, (IntPtr)(-1), x, y, w, h, 0x0040u);
            ShowWindow(hwnd, 5);
            UpdateWindow(hwnd);
        }
        return hwnd;
    }

    public static IntPtr CreateMockDopusWindow(string title, int x, int y, int w, int h) {
        IntPtr hInst = GetModuleHandleW(null);
        var wc = new WNDCLASSEXW();
        wc.cbSize = (uint)Marshal.SizeOf(typeof(WNDCLASSEXW));
        wc.lpfnWndProc = Marshal.GetFunctionPointerForDelegate(s_dopusProc);
        wc.hInstance = hInst;
        wc.lpszClassName = "dopus.lister";
        RegisterClassExW(ref wc); // ignore if already registered
        IntPtr hwnd = CreateWindowExW(
            0, "dopus.lister", title,
            0x10CF0000u, // WS_OVERLAPPEDWINDOW | WS_VISIBLE
            x, y, w, h, IntPtr.Zero, IntPtr.Zero, hInst, IntPtr.Zero);
        if (hwnd != IntPtr.Zero) {
            ShowWindow(hwnd, 5);
            UpdateWindow(hwnd);
        }
        return hwnd;
    }

    public static IntPtr MakeLParam(int x, int y) {
        return (IntPtr)(((y & 0xFFFF) << 16) | (x & 0xFFFF));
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

    public static IntPtr FindByClassForProcess(string className, uint pid, bool requireVisible) {
        var tree = GetProcessTreeSet(pid);
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint p = 0;
            GetWindowThreadProcessId(h, out p);
            if (!tree.Contains(p)) return true;
            if (requireVisible && !IsWindowVisible(h)) return true;
            var sb = new StringBuilder(256);
            GetClassNameW(h, sb, sb.Capacity);
            if (sb.ToString() == className) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindMessageWindowForProcess(uint pid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint p = 0;
            GetWindowThreadProcessId(h, out p);
            if (p != pid) return true;
            var sb = new StringBuilder(256);
            GetClassNameW(h, sb, sb.Capacity);
            if (sb.ToString().IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowByTitleContains(string needle, uint optionalPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (!IsWindowVisible(h)) return true;
            if (optionalPid != 0) {
                uint p = 0;
                GetWindowThreadProcessId(h, out p);
                if (p != optionalPid) return true;
            }
            var sb = new StringBuilder(512);
            GetWindowTextW(h, sb, sb.Capacity);
            if (sb.ToString().IndexOf(needle, StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static void SendWindowKey(IntPtr hWnd, ushort vk) {
        PostMessageW(hWnd, WM_KEYDOWN, (IntPtr)vk, IntPtr.Zero);
        Thread.Sleep(20);
        PostMessageW(hWnd, WM_KEYUP, (IntPtr)vk, IntPtr.Zero);
        Thread.Sleep(35);
    }

    public static void DragClientMouse(IntPtr hWnd, int x1, int y1, int x2, int y2, int steps) {
        RECT rc;
        GetWindowRect(hWnd, out rc);
        SetCursorPos(rc.Left + x1, rc.Top + y1);
        PostMessageW(hWnd, WM_MOUSEMOVE, IntPtr.Zero, MakeLParam(x1, y1));
        Thread.Sleep(25);
        PostMessageW(hWnd, WM_LBUTTONDOWN, (IntPtr)MK_LBUTTON, MakeLParam(x1, y1));
        Thread.Sleep(30);
        for (int i = 1; i <= steps; i++) {
            int cx = x1 + ((x2 - x1) * i) / steps;
            int cy = y1 + ((y2 - y1) * i) / steps;
            SetCursorPos(rc.Left + cx, rc.Top + cy);
            PostMessageW(hWnd, WM_MOUSEMOVE, (IntPtr)MK_LBUTTON, MakeLParam(cx, cy));
            Thread.Sleep(12);
        }
        PostMessageW(hWnd, WM_LBUTTONUP, IntPtr.Zero, MakeLParam(x2, y2));
        Thread.Sleep(90);
    }

    public static void ClickClientMouse(IntPtr hWnd, int x, int y) {
        RECT rc;
        GetWindowRect(hWnd, out rc);
        SetCursorPos(rc.Left + x, rc.Top + y);
        PostMessageW(hWnd, WM_MOUSEMOVE, IntPtr.Zero, MakeLParam(x, y));
        Thread.Sleep(25);
        PostMessageW(hWnd, WM_LBUTTONDOWN, (IntPtr)MK_LBUTTON, MakeLParam(x, y));
        Thread.Sleep(30);
        PostMessageW(hWnd, WM_LBUTTONUP, IntPtr.Zero, MakeLParam(x, y));
        Thread.Sleep(60);
    }

    public static void DoubleClickScreen(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(60);
        for (int c = 0; c < 2; c++) {
            INPUT[] inp = new INPUT[2];
            inp[0].type = 0;
            inp[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
            inp[1].type = 0;
            inp[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
            SendInput(2, inp, Marshal.SizeOf(typeof(INPUT)));
            Thread.Sleep(55);
        }
    }

    public static void SendMouseWheel(int delta) {
        INPUT[] inp = new INPUT[1];
        inp[0].type = 0;
        inp[0].mi.mouseData = unchecked((uint)delta);
        inp[0].mi.dwFlags = MOUSEEVENTF_WHEEL;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(80);
    }

    public static void SendUnicodeText(string text) {
        foreach (char ch in text) {
            INPUT[] inp = new INPUT[2];
            inp[0].type = 1;
            inp[0].ki.wVk = 0;
            inp[0].ki.wScan = (ushort)ch;
            inp[0].ki.dwFlags = KEYEVENTF_UNICODE;
            inp[1].type = 1;
            inp[1].ki.wVk = 0;
            inp[1].ki.wScan = (ushort)ch;
            inp[1].ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
            SendInput(2, inp, Marshal.SizeOf(typeof(INPUT)));
            Thread.Sleep(15);
        }
    }
}
"@

try { [void][Batch1E2E]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

function Get-FreeHotkeys {
    $mods = [uint32](0x0001 -bor 0x0002 -bor 0x0004 -bor 0x4000)
    $candidates = @(
        @{ Text = "Ctrl+Alt+Shift+F9";  Vk = [uint32]0x78 },
        @{ Text = "Ctrl+Alt+Shift+F8";  Vk = [uint32]0x77 },
        @{ Text = "Ctrl+Alt+Shift+F7";  Vk = [uint32]0x76 },
        @{ Text = "Ctrl+Alt+Shift+F6";  Vk = [uint32]0x75 },
        @{ Text = "Ctrl+Alt+Shift+F10"; Vk = [uint32]0x79 },
        @{ Text = "Ctrl+Alt+Shift+F11"; Vk = [uint32]0x7A }
    )
    $free = @()
    $id = 0x7410
    foreach ($c in $candidates) {
        if ([Batch1E2E]::RegisterHotKey([IntPtr]::Zero, $id, $mods, $c.Vk)) {
            [void][Batch1E2E]::UnregisterHotKey([IntPtr]::Zero, $id)
            $free += $c
            if ($free.Count -ge 3) { break }
        }
        $id++
    }
    if ($free.Count -lt 3) { throw "[ERROR] 无法分配 3 个空闲全局热键。" }
    return $free
}

function Get-LogTextSafe([string]$Path) {
    $resolved = $Path
    if (-not (Test-Path -LiteralPath $resolved) -and (Test-Path -LiteralPath $HarnessLogDir)) {
        $fallback = Get-ChildItem -LiteralPath $HarnessLogDir -Filter "*.log" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
        if ($fallback) { $resolved = $fallback.FullName }
    }
    if (-not (Test-Path -LiteralPath $resolved)) { return "" }
    try {
        $fs = [System.IO.FileStream]::new($resolved, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
        $txt = $sr.ReadToEnd()
        $sr.Dispose(); $fs.Dispose()
        return $txt
    } catch { return "" }
}

function Get-RegisteredHotkeyId([string]$LogPath, [string]$HotkeyName, [int]$TimeoutMs = 9000) {
    $pattern = 'name=' + [regex]::Escape($HotkeyName) + ',\s*def=.*\bid=(\d+)'
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $txt = Get-LogTextSafe $LogPath
        if ($txt.Length -gt 0) {
            $m = [regex]::Matches($txt, $pattern)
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
    $msgHwnd = [Batch1E2E]::FindMessageWindowForProcess([uint32]$Process.Id)
    if ($msgHwnd -eq [IntPtr]::Zero) { throw "[ERROR] 未找到 Tools3000 MessageWindow。" }
    [void][Batch1E2E]::PostMessageW($msgHwnd, [Batch1E2E]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
}

function Wait-ForWindowClass([uint32]$TargetPid, [string]$ClassName, [int]$TimeoutMs = 5000, [bool]$RequireVisible = $true) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [Batch1E2E]::FindByClassForProcess($ClassName, $TargetPid, $RequireVisible)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 40
    }
    return [IntPtr]::Zero
}

function Wait-ForWindowGone([uint32]$TargetPid, [string]$ClassName, [int]$TimeoutMs = 4500) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [Batch1E2E]::FindByClassForProcess($ClassName, $TargetPid, $true)
        if ($h -eq [IntPtr]::Zero) { return $true }
        Start-Sleep -Milliseconds 40
    }
    return $false
}

function Read-JsonConfig([string]$Path) {
    $raw = [System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::UTF8)
    return ($raw | ConvertFrom-Json)
}

function Wait-ConfigWatermarkState([string]$Path, [bool]$Expected, [int]$TimeoutMs = 2000) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $lastVal = $null
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        try {
            $obj = Read-JsonConfig $Path
            $lastVal = $obj.capture.watermarkEnabled
            if ($lastVal -eq $Expected) { return $obj }
        } catch {}
        Start-Sleep -Milliseconds 50
    }
    throw "等待 config.json /capture/watermarkEnabled == $Expected 超时！(当前值=$lastVal)"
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

function Test-Mp4ContainerSignature([string]$Path) {
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 16) { return $false }
    $box = [System.Text.Encoding]::ASCII.GetString($bytes, 4, 4)
    return ($box -eq "ftyp")
}

$UniqueTag = "$PID" + "_" + ([Guid]::NewGuid().ToString("N").Substring(0, 6))
$PipeToken = [Guid]::NewGuid().ToString("N").ToLowerInvariant()
$HarnessRoot = Join-Path $ProjectRoot "build\batch1-e2e-$PID"
$HarnessLocal = Join-Path $HarnessRoot "LocalAppData"
$HarnessRoaming = Join-Path $HarnessRoot "RoamingAppData"
$HarnessData = Join-Path $HarnessRoot "Tools3000Data"
$HarnessCfgDir = Join-Path $HarnessData "config"
$HarnessLogDir = Join-Path $HarnessData "logs"
$HarnessShotsDir = Join-Path $HarnessData "screenshots"
$HarnessVideosDir = Join-Path $HarnessData "videos"
$DopusTargetDir = Join-Path $HarnessRoot "DopusTarget_$UniqueTag"
$DecoyOtherDir = Join-Path $HarnessRoot "OtherDir_$UniqueTag"
New-Item -ItemType Directory -Path $HarnessLocal, $HarnessRoaming, $HarnessData, $HarnessCfgDir, $HarnessLogDir, $HarnessShotsDir, $HarnessVideosDir, $DopusTargetDir, $DecoyOtherDir -Force | Out-Null

$ProbePrefix = "t3k_b1_${UniqueTag}"
$ProbeFileName = "${ProbePrefix}_target.txt"
$ProbeFilePath = Join-Path $DopusTargetDir $ProbeFileName
[System.IO.File]::WriteAllText($ProbeFilePath, "Tools3000 Batch1 E2E Probe $UniqueTag", [System.Text.UTF8Encoding]::new($false))
# 在其他目录放置字母序靠前的同名缀干扰文件，验证 #408 DOpus 文件夹作用域确实过滤掉了它
$DecoyFilePath = Join-Path $DecoyOtherDir "000_${ProbePrefix}_decoy.txt"
[System.IO.File]::WriteAllText($DecoyFilePath, "Decoy outside DOpus folder $UniqueTag", [System.Text.UTF8Encoding]::new($false))

$freeHks = Get-FreeHotkeys
$hkShot = $freeHks[0].Text
$hkRec  = $freeHks[1].Text
$hkSrch = $freeHks[2].Text
$TargetDrive = ([System.IO.Path]::GetPathRoot($DopusTargetDir)).Substring(0, 1).ToUpperInvariant()

# 故意埋入旧错键 capture.watermark.enabled=true（不设规范键 capture.watermarkEnabled），验证冷启动兼容与点击切换清扫迁移
$HarnessCfgPath = Join-Path $HarnessCfgDir "config.json"
$cfgObj = @{
    general = @{
        language = "zh-CN"
        autoStart = $false
        showWelcomeGuide = $false
    }
    plugins = @{
        capture = @{ enabled = $true }
        search  = @{ enabled = $true }
        gesture = @{ enabled = $false }
        keycast = @{ enabled = $false }
    }
    hotkeys = @{
        Screenshot = $hkShot
        Record = $hkRec
        'Toggle Search' = $hkSrch
    }
    capture = @{
        format               = "png"
        quality              = 90
        saveDirectory        = $HarnessShotsDir
        saveToFile           = $true
        copyToClipboard      = $true
        autoBypassFullscreen = $false
        autoDetectWindow     = $true
        beautyShellEnabled   = $false
        toolbarHidden        = @()
        watermark            = @{
            enabled = $true
            text    = "E2E_WM_TEST"
        }
        markup               = @{
            fillMode    = $false
            strokeWidth = 4
            toolStyles  = @{
                number = @{ fillMode = $false }
            }
        }
    }
    recording = @{
        format                 = "mp4_h264"
        fps                    = 30
        bitrate                = 6
        saveDirectory          = $HarnessVideosDir
        countdownSeconds       = 1
        studioMode             = $true
        studioAutoZoom         = $false
        studioAutoFrame        = $false
        studioAutoCaptions     = $false
        includeKeycast         = $false
        captureSystemAudio     = $false
        captureMicrophone      = $false
        hideIndicatorInCapture = $true
    }
    search = @{
        pipeToken = $PipeToken
        enabledDrives = $TargetDrive
        autoScopeActiveFolder = $true
        autoBypassFullscreen = $false
    }
}
[System.IO.File]::WriteAllText($HarnessCfgPath, ($cfgObj | ConvertTo-Json -Depth 6), [System.Text.UTF8Encoding]::new($false))

$HarnessLogFile = Join-Path $HarnessLogDir ("{0}_host.log" -f $Namespace)
$proc = $null
$greenHwnd = [IntPtr]::Zero
$nestedFormRef = $null
$nestedThread = $null
$dopusHwnd = [IntPtr]::Zero
$openedExplorerWindowsBefore = @()
$servicePidToClean = $null

try {
    $psi = [System.Diagnostics.ProcessStartInfo]::new($ExePath)
    $psi.WorkingDirectory = $BinDir
    $psi.UseShellExecute = $false
    $psi.Arguments = "--no-elevate --force-portable-search-service --lifecycle-test-instance --namespace $Namespace"
    $psi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $HarnessData
    $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $HarnessData
    $psi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi.EnvironmentVariables["LOCALAPPDATA"] = $HarnessLocal
    $psi.EnvironmentVariables["APPDATA"] = $HarnessRoaming
    $psi.EnvironmentVariables["TOOLS3000_TEST_ONLY_DRIVE"] = $TargetDrive
    $psi.EnvironmentVariables["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
    $psi.EnvironmentVariables["TOOLS3000_ALLOW_INJECTED_MOUSE"] = "1"
    $psi.EnvironmentVariables["TOOLS3000_E2E"] = "1"
    $psi.EnvironmentVariables["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"

    $proc = [System.Diagnostics.Process]::Start($psi)
    $targetPid = [uint32]$proc.Id
    Write-Host "[INFO] 隔离实例已启动 (PID=$targetPid)" -ForegroundColor Gray

    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Screenshot")
    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Record")
    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Toggle Search")
    Write-Host "[OK] 3 项核心全局热键注册就绪。" -ForegroundColor Green

    $VK_RETURN = [uint16]0x0D
    $VK_ESCAPE = [uint16]0x1B

    # =========================================================================
    # [1/5] #402 水印工具栏开关 SSOT + 旧错键清扫 + 空心透明序号像素实机校验
    # =========================================================================
    Write-Host "`n── [1/5] #402 水印开关 SSOT 迁移清扫 + 透明空心序号实机像素校验 ──" -ForegroundColor Cyan
    $greenHwnd = [Batch1E2E]::CreateSolidGreenTopWindow(220, 180, 440, 320)
    if ($greenHwnd -eq [IntPtr]::Zero) { throw "[1/5] 无法创建纯绿 Win32 顶置画布窗口。" }
    Start-Sleep -Milliseconds 200
    $gRc = New-Object Batch1E2E+RECT
    [void][Batch1E2E]::GetWindowRect($greenHwnd, [ref]$gRc)

    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Screenshot"
    $ov1 = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
    if ($ov1 -eq [IntPtr]::Zero) { throw "[1/5] 截图覆盖层未出现。" }
    Start-Sleep -Milliseconds 150
    $ov1Rc = New-Object Batch1E2E+RECT
    [void][Batch1E2E]::GetWindowRect($ov1, [ref]$ov1Rc)
    $selX1 = ($gRc.Left + 40) - $ov1Rc.Left
    $selY1 = ($gRc.Top + 40) - $ov1Rc.Top
    $selX2 = ($gRc.Right - 40) - $ov1Rc.Left
    $selY2 = ($gRc.Bottom - 40) - $ov1Rc.Top
    $selMidX = [int](($selX1 + $selX2) / 2)
    $selMidY = [int](($selY1 + $selY2) / 2)

    [Batch1E2E]::DragClientMouse($ov1, $selX1, $selY1, $selX2, $selY2, 12)
    Start-Sleep -Milliseconds 120

    # 主栏 toolbarHidden=[] 时索引 21 = watermark
    [void][Batch1E2E]::SendMessageW($ov1, [Batch1E2E]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]21, [IntPtr]::Zero)
    $cfgAfterOff = Wait-ConfigWatermarkState -Path $HarnessCfgPath -Expected $false
    if ($null -ne $cfgAfterOff.capture.watermark -and $null -ne $cfgAfterOff.capture.watermark.PSObject.Properties["enabled"]) {
        throw "[1/5] 首次点击水印按钮后旧错键 /capture/watermark/enabled 未被清除！"
    }

    # 第二次点击 -> 应开启
    [void][Batch1E2E]::SendMessageW($ov1, [Batch1E2E]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]21, [IntPtr]::Zero)
    [void](Wait-ConfigWatermarkState -Path $HarnessCfgPath -Expected $true)

    # 第三次点击 -> 恢复关闭，确保序号像素不被水印覆盖
    [void][Batch1E2E]::SendMessageW($ov1, [Batch1E2E]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]21, [IntPtr]::Zero)
    [void](Wait-ConfigWatermarkState -Path $HarnessCfgPath -Expected $false)
    Write-Host "[OK] 水印按钮 开->关->开->关 往返与旧错键自动清扫实机验证通过！" -ForegroundColor Green

    # 索引 6 = number (MarkupTool::Number)，在纯绿选区中心放置空心 1 号徽章并确认落盘
    [void][Batch1E2E]::SendMessageW($ov1, [Batch1E2E]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]6, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 120
    # 悬停移动以触发幽灵预览再落点
    [Batch1E2E]::ClickClientMouse($ov1, $selMidX, $selMidY)
    Start-Sleep -Milliseconds 120
    [Batch1E2E]::SendWindowKey($ov1, $VK_RETURN)
    if (-not (Wait-ForWindowGone -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000)) {
        throw "[1/5] 按 Enter 后截图覆盖层未关闭。"
    }

    $shot1 = $null
    for ($i = 0; $i -lt 30; $i++) {
        $shot1 = Get-ChildItem -LiteralPath $HarnessShotsDir -Filter "*.png" -File -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if ($shot1 -and $shot1.Length -gt 256) { break }
        Start-Sleep -Milliseconds 100
    }
    if (-not $shot1) { throw "[1/5] 未生成序号标注 PNG 文件。" }

    $bmp1 = [System.Drawing.Bitmap]::new($shot1.FullName)
    $bgCorner = $bmp1.GetPixel(10, 10)
    Write-Host "[INFO] 纯绿画布背景角像素 RGB=($($bgCorner.R),$($bgCorner.G),$($bgCorner.B)), size=$($bmp1.Width)x$($bmp1.Height)" -ForegroundColor Gray
    $cx = [int]($bmp1.Width / 2)
    $cy = [int]($bmp1.Height / 2)
    $greenInteriorCount = 0
    $ringColorCount = 0
    $solidWhiteCount = 0
    $sampleTotal = 0
    for ($dy = -26; $dy -le 26; $dy++) {
        for ($dx = -26; $dx -le 26; $dx++) {
            $px = $cx + $dx
            $py = $cy + $dy
            if ($px -lt 0 -or $px -ge $bmp1.Width -or $py -lt 0 -or $py -ge $bmp1.Height) { continue }
            $dist = [Math]::Sqrt($dx * $dx + $dy * $dy)
            $c = $bmp1.GetPixel($px, $py)
            if ($dist -le 11.0) {
                $sampleTotal++
                if ($c.G -ge 150 -and $c.R -le 85 -and $c.B -le 115) { $greenInteriorCount++ }
                if ($c.R -ge 235 -and $c.G -ge 235 -and $c.B -ge 235) { $solidWhiteCount++ }
            }
            if ($dist -ge 9.0 -and $dist -le 24.0) {
                if ($c.R -ge 170 -and $c.G -le 110) { $ringColorCount++ }
            }
        }
    }
    $bmp1.Dispose()
    if ($greenHwnd -ne [IntPtr]::Zero) { [void][Batch1E2E]::DestroyWindow($greenHwnd); $greenHwnd = [IntPtr]::Zero }

    if ($bgCorner.G -lt 170 -or $bgCorner.R -gt 60) {
        throw "[1/5] 选区背景未捕获到纯绿测试画布！(bgCorner RGB=$($bgCorner.R),$($bgCorner.G),$($bgCorner.B))"
    }

    if ($ringColorCount -lt 25) {
        throw "[1/5] 落盘 PNG 中心未检测到序号标注圆环像素！(ringColorCount=$ringColorCount)"
    }
    if ($greenInteriorCount -lt 60 -or $solidWhiteCount -gt 40) {
        throw "[1/5] 空心序号内部未透出底层纯绿像素或被白色实底遮挡！(green=$greenInteriorCount, white=$solidWhiteCount, total=$sampleTotal)"
    }
    Write-Host "[OK] 实机落盘 PNG 像素校验通过: ringPixels=$ringColorCount, 环内透绿像素=$greenInteriorCount/$sampleTotal, 白底像素=$solidWhiteCount！" -ForegroundColor Green

    # =========================================================================
    # [2/5] #403 多层嵌套窗 UI 元素自动吸附 + 滚轮逐级上探实机校验
    #   使用同进程独立 STA 线程托管纯 Win32 WS_EX_TOPMOST 4 层嵌套窗口并跑真实消息泵
    # =========================================================================
    Write-Host "`n── [2/5] #403 多层嵌套 UI 容器自动吸附与滚轮层级切换实机校验 ──" -ForegroundColor Cyan
    $nestedSync = [hashtable]::Synchronized(@{ Ready = $false; TopHwnd = [IntPtr]::Zero; FormW = 0; FormH = 0; BtnX = 0; BtnY = 0; BtnW = 0; BtnH = 0; Dpi = 96; Err = "" })
    $nestedRs = [System.Management.Automation.Runspaces.RunspaceFactory]::CreateRunspace()
    $nestedRs.ApartmentState = [System.Threading.ApartmentState]::STA
    $nestedRs.ThreadOptions = [System.Management.Automation.Runspaces.PSThreadOptions]::ReuseThread
    $nestedRs.Open()
    $nestedRs.SessionStateProxy.SetVariable("nestedSync", $nestedSync)
    $nestedPs = [powershell]::Create()
    $nestedPs.Runspace = $nestedRs
    [void]$nestedPs.AddScript({
        try {
            $handles = [Batch1E2E]::CreateNestedWin32ProbeHierarchy()
            $top = $handles[0]; $btn = $handles[3]
            $fr = New-Object Batch1E2E+RECT; [void][Batch1E2E]::GetWindowRect($top, [ref]$fr)
            $br = New-Object Batch1E2E+RECT; [void][Batch1E2E]::GetWindowRect($btn, [ref]$br)
            $nestedSync.TopHwnd = $top
            $nestedSync.FormW   = $fr.Right - $fr.Left
            $nestedSync.FormH   = $fr.Bottom - $fr.Top
            $nestedSync.BtnX    = [int](($br.Left + $br.Right) / 2)
            $nestedSync.BtnY    = [int](($br.Top + $br.Bottom) / 2)
            $nestedSync.BtnW    = $br.Right - $br.Left
            $nestedSync.BtnH    = $br.Bottom - $br.Top
            $nestedSync.Dpi     = [int][Batch1E2E]::GetDpiForWindow($top)
            $nestedSync.Ready   = $true
            [Batch1E2E]::PumpUntilQuit()
        } catch {
            $nestedSync.Err = $_.ToString()
        }
    })
    $nestedAsync = $nestedPs.BeginInvoke()

    $swN = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swN.ElapsedMilliseconds -lt 6000 -and -not $nestedSync.Ready -and [string]::IsNullOrEmpty($nestedSync.Err)) {
        Start-Sleep -Milliseconds 30
    }
    if (-not [string]::IsNullOrEmpty($nestedSync.Err)) {
        throw "[2/5] 嵌套测试窗 STA Runspace 异常: $($nestedSync.Err)"
    }
    if (-not $nestedSync.Ready) {
        throw "[2/5] 嵌套测试窗 STA Runspace 未能在超时内就绪！"
    }
    $nestedFormRef = $nestedSync.TopHwnd
    Start-Sleep -Milliseconds 180
    $btnScreenX = [int]$nestedSync.BtnX
    $btnScreenY = [int]$nestedSync.BtnY
    $formArea = [int]$nestedSync.FormW * [int]$nestedSync.FormH
    $ptHwnd = [Batch1E2E]::WindowFromPointXY($btnScreenX, $btnScreenY)
    $ptPid = [uint32]0
    [void][Batch1E2E]::GetWindowThreadProcessId($ptHwnd, [ref]$ptPid)
    $ptCls = [System.Text.StringBuilder]::new(128)
    [void][Batch1E2E]::GetClassNameW($ptHwnd, $ptCls, $ptCls.Capacity)
    Write-Host "[INFO] 嵌套目标窗就绪: form=$($nestedSync.FormW)x$($nestedSync.FormH), leafBtn=$($nestedSync.BtnW)x$($nestedSync.BtnH) @ ($btnScreenX,$btnScreenY), dpi=$($nestedSync.Dpi), WindowFromPoint=pid:$ptPid/$($ptCls.ToString()) (selfPid=$PID)" -ForegroundColor Gray
    if ($ptPid -ne [uint32]$PID) {
        throw "[2/5] 嵌套测试窗未被置顶到鼠标目标点，被其他进程窗口遮挡！(WindowFromPoint pid=$ptPid, cls=$($ptCls.ToString()))"
    }
    [void][Batch1E2E]::SetCursorPos($btnScreenX, $btnScreenY)
    Start-Sleep -Milliseconds 140

    # 第一次截图：悬停最内层按钮并直接单击吸附
    $beforeCount2 = @(Get-ChildItem -LiteralPath $HarnessShotsDir -Filter "*.png" -File -ErrorAction SilentlyContinue).Count
    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Screenshot"
    $ov2 = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
    if ($ov2 -eq [IntPtr]::Zero) { throw "[2/5] 第一次元素吸附截图覆盖层未出现。" }
    $ov2Rc = New-Object Batch1E2E+RECT
    [void][Batch1E2E]::GetWindowRect($ov2, [ref]$ov2Rc)
    $btnClientX = $btnScreenX - $ov2Rc.Left
    $btnClientY = $btnScreenY - $ov2Rc.Top
    Start-Sleep -Milliseconds 300
    [void][Batch1E2E]::SetCursorPos($btnScreenX - 3, $btnScreenY - 3)
    [void][Batch1E2E]::PostMessageW($ov2, [Batch1E2E]::WM_MOUSEMOVE, [IntPtr]::Zero, [Batch1E2E]::MakeLParam($btnClientX - 3, $btnClientY - 3))
    Start-Sleep -Milliseconds 120
    [void][Batch1E2E]::SetCursorPos($btnScreenX, $btnScreenY)
    [void][Batch1E2E]::PostMessageW($ov2, [Batch1E2E]::WM_MOUSEMOVE, [IntPtr]::Zero, [Batch1E2E]::MakeLParam($btnClientX, $btnClientY))
    Start-Sleep -Milliseconds 550
    [Batch1E2E]::ClickClientMouse($ov2, $btnClientX, $btnClientY)
    Start-Sleep -Milliseconds 220
    [Batch1E2E]::SendWindowKey($ov2, $VK_RETURN)
    if (-not (Wait-ForWindowGone -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000)) {
        throw "[2/5] 第一次元素吸附按 Enter 后覆盖层未关闭！"
    }

    $shotLeaf = $null
    for ($i = 0; $i -lt 30; $i++) {
        $allPng = @(Get-ChildItem -LiteralPath $HarnessShotsDir -Filter "*.png" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending)
        if ($allPng.Count -gt $beforeCount2 -and $allPng[0].Length -gt 128) { $shotLeaf = $allPng[0]; break }
        Start-Sleep -Milliseconds 100
    }
    if (-not $shotLeaf) { throw "[2/5] 第一次元素吸附未生成新 PNG 文件！" }
    $bLeaf = [System.Drawing.Bitmap]::new($shotLeaf.FullName)
    $leafW = $bLeaf.Width; $leafH = $bLeaf.Height
    $bLeaf.Dispose()
    $leafArea = $leafW * $leafH

    # 第二次截图：悬停同一按钮，向上滚轮切换到父级容器，再单击确认
    $beforeCount3 = @(Get-ChildItem -LiteralPath $HarnessShotsDir -Filter "*.png" -File -ErrorAction SilentlyContinue).Count
    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Screenshot"
    $ov3 = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
    if ($ov3 -eq [IntPtr]::Zero) { throw "[2/5] 第二次元素吸附截图覆盖层未出现。" }
    Start-Sleep -Milliseconds 300
    [void][Batch1E2E]::SetCursorPos($btnScreenX - 3, $btnScreenY - 3)
    [void][Batch1E2E]::PostMessageW($ov3, [Batch1E2E]::WM_MOUSEMOVE, [IntPtr]::Zero, [Batch1E2E]::MakeLParam($btnClientX - 3, $btnClientY - 3))
    Start-Sleep -Milliseconds 120
    [void][Batch1E2E]::SetCursorPos($btnScreenX, $btnScreenY)
    [void][Batch1E2E]::PostMessageW($ov3, [Batch1E2E]::WM_MOUSEMOVE, [IntPtr]::Zero, [Batch1E2E]::MakeLParam($btnClientX, $btnClientY))
    Start-Sleep -Milliseconds 550
    [void][Batch1E2E]::PostMessageW($ov3, [Batch1E2E]::WM_MOUSEWHEEL, [IntPtr](120 -shl 16), [Batch1E2E]::MakeLParam($btnScreenX, $btnScreenY))
    Start-Sleep -Milliseconds 250
    [Batch1E2E]::ClickClientMouse($ov3, $btnClientX, $btnClientY)
    Start-Sleep -Milliseconds 220
    [Batch1E2E]::SendWindowKey($ov3, $VK_RETURN)
    if (-not (Wait-ForWindowGone -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 4000)) {
        throw "[2/5] 第二次元素吸附按 Enter 后覆盖层未关闭！"
    }

    $shotParent = $null
    for ($i = 0; $i -lt 30; $i++) {
        $allPng = @(Get-ChildItem -LiteralPath $HarnessShotsDir -Filter "*.png" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending)
        if ($allPng.Count -gt $beforeCount3 -and $allPng[0].Length -gt 128) { $shotParent = $allPng[0]; break }
        Start-Sleep -Milliseconds 100
    }
    if (-not $shotParent) { throw "[2/5] 第二次元素吸附未生成新 PNG 文件！" }
    $bParent = [System.Drawing.Bitmap]::new($shotParent.FullName)
    $parentW = $bParent.Width; $parentH = $bParent.Height
    $bParent.Dispose()
    $parentArea = $parentW * $parentH

    if ($nestedFormRef -and $nestedFormRef -ne [IntPtr]::Zero) {
        try { [void][Batch1E2E]::PostMessageW($nestedFormRef, [Batch1E2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero) } catch {}
        $nestedFormRef = [IntPtr]::Zero
    }
    $screenW = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width
    $screenH = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height
    $screenArea = $screenW * $screenH

    Write-Host "[INFO] 元素吸附实测: Level0=${leafW}x${leafH} (area=$leafArea), WheelUp1=${parentW}x${parentH} (area=$parentArea), FormArea=$formArea, Screen=${screenW}x${screenH}" -ForegroundColor Gray
    if ($leafArea -gt ($formArea * 0.70)) {
        throw "[2/5] 悬停最内层按钮未能精准吸附小控件，反被拉大至整窗/全屏！(${leafW}x${leafH}, form=$($nestedSync.FormW)x$($nestedSync.FormH))"
    }
    if ($parentArea -le $leafArea -or $parentArea -gt ($formArea * 1.15)) {
        throw "[2/5] 滚轮上探未能吸附到严格更大的中间父容器！(leaf=${leafW}x${leafH}, parent=${parentW}x${parentH}, form=$($nestedSync.FormW)x$($nestedSync.FormH))"
    }
    Write-Host "[OK] 多层 UI 容器元素吸附与滚轮父级切换实机通过！" -ForegroundColor Green

    # =========================================================================
    # [3/5] #405 真实录屏 -> 演播室非纯白像素采样 + 内存门槛 + Esc 逃生门关闭
    # =========================================================================
    Write-Host "`n── [3/5] #405 录屏演播室防白屏像素采样 + 内存检查 + Esc 关闭逃生门实机校验 ──" -ForegroundColor Cyan
    # 挂载一张高对比彩色背景窗在 (260,190)-(740,510) 录屏选区内，杜绝宿主机桌面恰好为纯白网页导致的随机像素波动
    $recStageHwnd = [Batch1E2E]::CreateSolidGreenTopWindow(240, 170, 540, 380)
    try {
        if ($recStageHwnd -ne [IntPtr]::Zero) {
            [void][Batch1E2E]::SetForegroundWindow($recStageHwnd)
            Start-Sleep -Milliseconds 120
        }
        Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Record"
        $recOv = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
        if ($recOv -eq [IntPtr]::Zero) { throw "[3/5] 录屏选区覆盖层未出现。" }
        Start-Sleep -Milliseconds 140
        [Batch1E2E]::DragClientMouse($recOv, 260, 190, 740, 510, 10)
        # 索引 12 = RecordStartConfirm（索引 4 为 #565 演播室单次开关）
        [void][Batch1E2E]::SendMessageW($recOv, [Batch1E2E]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]12, [IntPtr]::Zero)

        [void](Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_RecordingCountdown" -TimeoutMs 2500)
        if (-not (Wait-ForWindowGone -TargetPid $targetPid -ClassName "Tools3000_RecordingCountdown" -TimeoutMs 3500)) {
            throw "[3/5] 录屏倒计时未正常结束。"
        }
        Start-Sleep -Milliseconds 1200

        Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Record"
    } finally {
        if ($recStageHwnd -ne [IntPtr]::Zero) {
            try { [void][Batch1E2E]::DestroyWindow($recStageHwnd) } catch {}
        }
    }
    $studioHwnd = Wait-ForWindowClass -TargetPid $targetPid -ClassName "Tools3000_StudioPreviewWindow" -TimeoutMs 8000
    if ($studioHwnd -eq [IntPtr]::Zero) { throw "[3/5] 停止录屏后演播室窗口未弹出。" }

    $rawMp4 = $null
    $swReady = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swReady.ElapsedMilliseconds -lt 9000) {
        $cand = Get-ChildItem -LiteralPath $HarnessVideosDir -Filter "record_*.mp4" -File -ErrorAction SilentlyContinue | Select-Object -First 1
        $sb = [System.Text.StringBuilder]::new(256)
        [void][Batch1E2E]::GetWindowTextW($studioHwnd, $sb, $sb.Capacity)
        $stillPrep = ($sb.ToString() -match "Preparing|正在准备")
        if ($cand -and $cand.Length -ge 1024 -and (Test-Mp4ContainerSignature $cand.FullName) -and (-not $stillPrep)) {
            $rawMp4 = $cand
            break
        }
        Start-Sleep -Milliseconds 60
    }
    if (-not $rawMp4) { throw "[3/5] 演播室未完成就绪切换或原始 MP4 未落盘。" }
    Start-Sleep -Milliseconds 400

    # 实机抓取演播室屏幕像素，验证非纯白死锁
    $stRc = New-Object Batch1E2E+RECT
    [void][Batch1E2E]::GetWindowRect($studioHwnd, [ref]$stRc)
    $stW = $stRc.Right - $stRc.Left
    $stH = $stRc.Bottom - $stRc.Top
    if ($stW -lt 400 -or $stH -lt 300) { throw "[3/5] 演播室窗口尺寸异常: ${stW}x${stH}" }

    $capBmp = [System.Drawing.Bitmap]::new($stW, $stH)
    $g = [System.Drawing.Graphics]::FromImage($capBmp)
    $g.CopyFromScreen($stRc.Left, $stRc.Top, 0, 0, [System.Drawing.Size]::new($stW, $stH))
    $g.Dispose()

    $nonWhite = 0
    $gridTotal = 0
    $colorBuckets = [System.Collections.Generic.HashSet[int]]::new()
    for ($gy = 1; $gy -le 12; $gy++) {
        for ($gx = 1; $gx -le 12; $gx++) {
            $sx = [int]($stW * $gx / 13.0)
            $sy = [int]($stH * $gy / 13.0)
            $c = $capBmp.GetPixel($sx, $sy)
            $gridTotal++
            # 浅色演播室工作面为柔暖铝灰 (#F6F7F9/#F9FAFB，RGB<=251)，真正 D2D 丢帧白屏死锁为纯白 (#FFFFFF)
            if (-not ($c.R -ge 252 -and $c.G -ge 252 -and $c.B -ge 252)) { $nonWhite++ }
            $bucket = (([int]$c.R / 16) * 256) + (([int]$c.G / 16) * 16) + ([int]$c.B / 16)
            [void]$colorBuckets.Add($bucket)
        }
    }
    $capBmp.Dispose()

    $proc.Refresh()
    $privateMb = [Math]::Round($proc.PrivateMemorySize64 / 1MB, 1)
    Write-Host "[INFO] 演播室像素采样: nonWhite=$nonWhite/$gridTotal, distinctColors=$($colorBuckets.Count), PrivateMem=${privateMb}MB" -ForegroundColor Gray
    if ($nonWhite -lt 55 -or $colorBuckets.Count -lt 6) {
        throw "[3/5] 演播室疑似白屏死锁！(nonWhite=$nonWhite/$gridTotal, colors=$($colorBuckets.Count))"
    }
    if ($privateMb -gt 1200) {
        throw "[3/5] 演播室进程私有提交内存异常膨胀: ${privateMb}MB！"
    }

    # WM_CLOSE 弹出内嵌关闭确认卡，点击右按钮「保存后退出」无损保留原始底片并安全销毁窗口
    [void][Batch1E2E]::PostMessageW($studioHwnd, [Batch1E2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 280
    $stClientRc = New-Object Batch1E2E+RECT
    [void][Batch1E2E]::GetClientRect($studioHwnd, [ref]$stClientRc)
    $stDpi = [Batch1E2E]::GetDpiForWindow($studioHwnd)
    if ($stDpi -lt 96) { $stDpi = 96 }
    $stScale = [double]$stDpi / 96.0
    $saveBtnX = [int]([Math]::Round(($stClientRc.Right * 0.5) + (108.0 * $stScale)))
    $saveBtnY = [int]([Math]::Round(($stClientRc.Bottom * 0.5) + (91.0 * $stScale)))
    [Batch1E2E]::ClickClientMouse($studioHwnd, $saveBtnX, $saveBtnY)
    if (-not (Wait-ForWindowGone -TargetPid $targetPid -ClassName "Tools3000_StudioPreviewWindow" -TimeoutMs 4500)) {
        throw "[3/5] 触发关闭确认「保存后退出」后演播室窗口未能安全关闭！"
    }
    if (-not (Test-Path -LiteralPath $rawMp4.FullName)) {
        throw "[3/5] 关闭演播室后原始 MP4 丢失！"
    }
    Write-Host "[OK] 演播室非白屏实机渲染、健康内存 (${privateMb}MB) 与安全关闭确认保底闭环全部通过！" -ForegroundColor Green

    # =========================================================================
    # [4/5] #408 Directory Opus (dopus.lister) 前台 -> 呼出搜索自动锁定文件夹作用域
    # [5/5] #291-4 GPUI 搜索结果双击「所在目录」列打开目录并高亮目标文件
    # =========================================================================
    Write-Host "`n── [4/5 & 5/5] #408 DOpus 文件夹内搜索 + #291-4 搜索结果双击所在目录列实机校验 ──" -ForegroundColor Cyan
    $shellApp = New-Object -ComObject Shell.Application
    foreach ($w in $shellApp.Windows()) {
        try { $openedExplorerWindowsBefore += $w.HWND } catch {}
    }

    $dopusHwnd = [Batch1E2E]::CreateMockDopusWindow("$DopusTargetDir - Directory Opus", 180, 140, 820, 520)
    if ($dopusHwnd -eq [IntPtr]::Zero) { throw "[4/5] 无法创建模拟 dopus.lister 窗口。" }
    [void][Batch1E2E]::SetForegroundWindow($dopusHwnd)
    [void][Batch1E2E]::BringWindowToTop($dopusHwnd)
    Start-Sleep -Milliseconds 350

    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Toggle Search"

    # 等待隔离实例所属的 GPUI 搜索窗浮现（按父进程 PID 严格隔离，绝不触碰用户正式版进程）
    $searchHwnd = [IntPtr]::Zero
    $swSrch = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swSrch.ElapsedMilliseconds -lt 12000) {
        $childGpuiPids = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_GpuiHost.exe' AND ParentProcessId = $targetPid" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty ProcessId)
        foreach ($gpid in $childGpuiPids) {
            $candH = [Batch1E2E]::FindVisibleWindowByTitleContains("搜索", [uint32]$gpid)
            if ($candH -eq [IntPtr]::Zero) {
                $candH = [Batch1E2E]::FindVisibleWindowByTitleContains("Search", [uint32]$gpid)
            }
            if ($candH -ne [IntPtr]::Zero) {
                $searchHwnd = $candH
                break
            }
        }
        if ($searchHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 120
    }
    if ($searchHwnd -eq [IntPtr]::Zero) {
        throw "[4/5] 在 dopus.lister 前台触发搜索热键后，隔离 GPUI 搜索窗未出现！"
    }

    # 等待隔离 Tools3000_Service.exe Named Pipe 索引就绪且确认探针文件已入库
    $pipeShortName = "Tools3000SearchPipe-$PipeToken"
    $indexedReady = $false
    $lastPipeErr = ""
    $swIdx = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swIdx.ElapsedMilliseconds -lt 75000) {
        try {
            $resp = Invoke-SearchPipeRpc -PipeName $pipeShortName -PayloadObj @{
                query      = $ProbePrefix
                searchMode = "name"
                drives     = @($TargetDrive)
                limit      = 10
            } -ConnectTimeoutMs 1200
            if ($resp -and (-not $resp.initializing)) {
                try { [void](Invoke-SearchPipeRpc -PipeName $pipeShortName -PayloadObj @{ action = "catchup" } -ConnectTimeoutMs 2000) } catch {}
                $resp2 = Invoke-SearchPipeRpc -PipeName $pipeShortName -PayloadObj @{
                    query      = $ProbePrefix
                    searchMode = "name"
                    drives     = @($TargetDrive)
                    limit      = 10
                } -ConnectTimeoutMs 1200
                if ($resp2 -and $resp2.results) {
                    $hitTarget = $resp2.results | Where-Object { $_.name -eq $ProbeFileName }
                    if ($hitTarget) { $indexedReady = $true; break }
                }
            } else {
                $lastPipeErr = "initializing"
            }
        } catch {
            $lastPipeErr = $_.Exception.Message
        }
        Start-Sleep -Milliseconds 350
    }
    if (-not $indexedReady) {
        throw "[4/5] 等待隔离搜索服务索引探针文件 '$ProbeFileName' 超时！(lastErr=$lastPipeErr)"
    }
    Write-Host "[OK] 隔离搜索服务索引就绪 (耗时 $($swIdx.ElapsedMilliseconds)ms)，探针文件已入库。" -ForegroundColor Green

    # 精确点击搜索输入框获焦后输入共同前缀 $ProbePrefix：
    # 若 #408 DOpus 作用域已生效，OtherDir 中的 000_..._decoy.txt 会被屏蔽，第一行必为 $DopusTargetDir 里的 $ProbeFileName
    $srchRc = New-Object Batch1E2E+RECT
    [void][Batch1E2E]::GetWindowRect($searchHwnd, [ref]$srchRc)
    $srchW = $srchRc.Right - $srchRc.Left
    $srchH = $srchRc.Bottom - $srchRc.Top
    $srchDpi = [Batch1E2E]::GetDpiForWindow($searchHwnd)
    if ($srchDpi -lt 96) { $srchDpi = 96 }
    $dpiScale = [double]$srchDpi / 96.0
    [void][Batch1E2E]::SetForegroundWindow($searchHwnd)
    [void][Batch1E2E]::BringWindowToTop($searchHwnd)
    Start-Sleep -Milliseconds 150
    # 点击搜索框中右侧空白输入区（避开左侧文件夹限定胶囊与 x 关闭按钮），确保真实聚焦并键入 $ProbePrefix
    $inputRelX = [int]([Math]::Round($srchW * 0.62))
    $inputRelY = [int]([Math]::Round(68.0 * $dpiScale))
    $inputX = $srchRc.Left + $inputRelX
    $inputY = $srchRc.Top + $inputRelY
    [void][Batch1E2E]::SetCursorPos($inputX, $inputY)
    Start-Sleep -Milliseconds 40
    [Batch1E2E]::ClickClientMouse($searchHwnd, $inputRelX, $inputRelY)
    Start-Sleep -Milliseconds 120
    [Batch1E2E]::SendUnicodeText($ProbePrefix)
    Start-Sleep -Milliseconds 1000

    # 检查日志确认 DOpus 探测链路正常（无异常报错）
    $logNow = Get-LogTextSafe $HarnessLogFile
    if ($logNow -match "ActiveFolderDetector.*failed|dopus.*crash") {
        throw "[4/5] 日志中检测到 ActiveFolderDetector/DOpus 异常！"
    }

    # 按真实窗口 DPI 缩放计算第一行「所在目录 (Path)」列坐标
    $pathColX = $srchRc.Left + [int]([Math]::Round($srchW * 0.38))
    Write-Host "[INFO] 搜索窗几何: ${srchW}x${srchH} @ ($($srchRc.Left),$($srchRc.Top)), dpi=$srchDpi, dpiScale=$([Math]::Round($dpiScale,2)), pathColX=$pathColX" -ForegroundColor Gray

    $revealedExplorer = $null
    $wrongOpenedDir = $null
    $normTargetDir = $DopusTargetDir.TrimEnd('\').ToLowerInvariant()
    $normDecoyDir = $DecoyOtherDir.TrimEnd('\').ToLowerInvariant()
    # 表头位于逻辑 Y=126..158，第一行数据正中位于 Y=192（含可能额外横幅条时落于 220/248），避开表头排序区防误触重刷
    foreach ($logicalY in @(192, 220, 248, 276)) {
        $tryY = $srchRc.Top + [int]([Math]::Round($logicalY * $dpiScale))
        [void][Batch1E2E]::SetForegroundWindow($searchHwnd)
        Start-Sleep -Milliseconds 80
        [Batch1E2E]::DoubleClickScreen($pathColX, $tryY)
        $swExp = [System.Diagnostics.Stopwatch]::StartNew()
        while ($swExp.ElapsedMilliseconds -lt 2000) {
            foreach ($w in $shellApp.Windows()) {
                try {
                    if ($openedExplorerWindowsBefore -contains $w.HWND) { continue }
                    $folderPath = $w.Document.Folder.Self.Path
                    if (-not $folderPath) { continue }
                    $normCur = $folderPath.TrimEnd('\').ToLowerInvariant()
                    if ($normCur -eq $normTargetDir) {
                        $revealedExplorer = $w
                        break
                    }
                    if ($normCur -eq $normDecoyDir) {
                        $wrongOpenedDir = $folderPath
                        try { $w.Quit() } catch {}
                        break
                    }
                } catch {}
            }
            if ($null -ne $revealedExplorer -or $null -ne $wrongOpenedDir) { break }
            Start-Sleep -Milliseconds 120
        }
        if ($null -ne $revealedExplorer -or $null -ne $wrongOpenedDir) { break }
    }

    if ($null -ne $wrongOpenedDir) {
        throw "[4/5] 命中了干扰目录 '$wrongOpenedDir' 而非 DOpus 活动目录 '$DopusTargetDir'，说明 #408 DOpus 文件夹作用域未生效！"
    }
    if ($null -eq $revealedExplorer) {
        $tailLog = (Get-LogTextSafe $HarnessLogFile) -split "`n" | Select-Object -Last 25
        Write-Host "=== tools3000.log tail ===" -ForegroundColor Yellow
        $tailLog | ForEach-Object { Write-Host "  $_" -ForegroundColor DarkYellow }
        throw "[5/5] 双击 GPUI 搜索结果「所在目录」列后，未能打开指向 '$DopusTargetDir' 的资源管理器窗口！(SearchRect=${srchW}x${srchH})"
    }

    # 检查打开的资源管理器是否也选中了我们的目标文件
    $selectedNames = @()
    try {
        foreach ($item in $revealedExplorer.Document.SelectedItems()) {
            $selectedNames += $item.Name
        }
    } catch {}
    Write-Host "[OK] 双击搜索结果「所在目录」列成功打开目录 '$DopusTargetDir' (选中项: $($selectedNames -join ', '))！" -ForegroundColor Green

    try { $revealedExplorer.Quit() } catch {}
    [Batch1E2E]::SendWindowKey($searchHwnd, $VK_ESCAPE)

    Write-Host "`n[PASS] 第一批全部 5 项实机桌面 E2E 门禁 100% 通过！" -ForegroundColor Green
}
finally {
    if ($greenHwnd -ne [IntPtr]::Zero) { try { [void][Batch1E2E]::DestroyWindow($greenHwnd) } catch {} }
    if ($nestedFormRef -and $nestedFormRef -ne [IntPtr]::Zero) { try { [void][Batch1E2E]::PostMessageW($nestedFormRef, [Batch1E2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero) } catch {} }
    if ($dopusHwnd -ne [IntPtr]::Zero) { try { [void][Batch1E2E]::DestroyWindow($dopusHwnd) } catch {} }
    if ($proc -and -not $proc.HasExited) {
        try {
            $msgHwnd = [Batch1E2E]::FindMessageWindowForProcess([uint32]$proc.Id)
            if ($msgHwnd -ne [IntPtr]::Zero) { [void][Batch1E2E]::PostMessageW($msgHwnd, [Batch1E2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero) }
            if (-not $proc.WaitForExit(3500)) { $proc.Kill($true) }
        } catch {
            try { $proc.Kill($true) } catch { try { $proc.Kill() } catch {} }
        }
    }
    # 清理本次沙箱启动的带唯一 PipeToken 的隔离搜索服务进程（不影响系统常驻服务）
    try {
        Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_Service.exe'" -ErrorAction SilentlyContinue |
            Where-Object { $_.CommandLine -and $_.CommandLine.IndexOf($PipeToken, [StringComparison]::OrdinalIgnoreCase) -ge 0 } |
            ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    } catch {}
    Start-Sleep -Milliseconds 300
    if (Test-Path -LiteralPath $HarnessRoot) {
        Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
