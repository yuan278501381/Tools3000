# -----------------------------------------------------------------------------
# T3kE2EHarness.psm1 — Tools3000 共享会话 E2E 自动化底座模块 (SSOT)
#
# 核心架构职责:
#   1. 单次编译共享 Win32 P/Invoke 引擎 (T3kE2EWin32)，原生兼容 x64 / ARM64 64-bit ABI；
#   2. 托管隔离沙箱宿主进程生命周期 (Start-T3kSandboxHost / Stop-T3kSandboxHost)；
#   3. 提供 <100ms 瞬态窗口清扫与状态复位屏障 (Invoke-T3kResetBarrier)，配合故障隔离熔断；
#   4. 封装零样板 E2E 常用交互与断言原语，让新增任意业务域 E2E 仅需 30~80 行纯声明脚本。
#
# Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
# -----------------------------------------------------------------------------

Set-StrictMode -Version Latest

if ($PSVersionTable.PSVersion.Major -ge 6) {
    foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives", "System.Windows.Forms", "System.Windows.Forms.Primitives", "System.ComponentModel.Primitives")) {
        try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
    }
} else {
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -AssemblyName System.Drawing
}

if (-not ("T3kE2EWin32" -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class T3kE2EWin32 {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT {
        public int X;
        public int Y;
    }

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

    [StructLayout(LayoutKind.Sequential)]
    public struct HARDWAREINPUT {
        public uint uMsg;
        public ushort wParamL;
        public ushort wParamH;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct INPUT_UNION {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
        [FieldOffset(0)] public HARDWAREINPUT hi;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct INPUT {
        public uint type;
        public INPUT_UNION u;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct GUITHREADINFO {
        public uint cbSize;
        public uint flags;
        public IntPtr hwndActive;
        public IntPtr hwndFocus;
        public IntPtr hwndCapture;
        public IntPtr hwndMenuOwner;
        public IntPtr hwndMoveSize;
        public IntPtr hwndCaret;
        public RECT rcCaret;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct CURSORINFO {
        public uint cbSize;
        public uint flags;
        public IntPtr hCursor;
        public POINT ptScreenPos;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MONITORINFO {
        public uint cbSize;
        public RECT rcMonitor;
        public RECT rcWork;
        public uint dwFlags;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct PROCESS_MEMORY_COUNTERS_EX {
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

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr CreateToolhelp32Snapshot(uint dwFlags, uint th32ProcessID);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] public static extern bool Process32FirstW(IntPtr hSnapshot, ref PROCESSENTRY32W lppe);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] public static extern bool Process32NextW(IntPtr hSnapshot, ref PROCESSENTRY32W lppe);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool CloseHandle(IntPtr hObject);

    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr hParent, EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT lpPoint);
    [DllImport("user32.dll")] public static extern bool GetCursorInfo(ref CURSORINFO pci);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")]
    public static extern IntPtr SendMessageGetText(IntPtr hWnd, uint msg, IntPtr wp, StringBuilder lp);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr SendMessageTimeoutW(
        IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam,
        uint fuFlags, uint uTimeout, out UIntPtr lpdwResult);
    [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint idThread, ref GUITHREADINFO lpgui);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowDisplayAffinity(IntPtr hWnd, out uint pdwAffinity);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hWnd);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr hWnd, uint uCmd);
    [DllImport("user32.dll")] public static extern IntPtr MonitorFromPoint(POINT pt, uint dwFlags);
    [DllImport("user32.dll")] public static extern bool GetMonitorInfoW(IntPtr hMonitor, ref MONITORINFO lpmi);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint modifiers, uint vk);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vKey);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool OpenClipboard(IntPtr hWndNewOwner);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool CloseClipboard();
    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, uint dwProcessId);
    [DllImport("psapi.dll", SetLastError = true)] public static extern bool GetProcessMemoryInfo(IntPtr hProcess, out PROCESS_MEMORY_COUNTERS_EX ppsmemCounters, uint cb);
    [DllImport("user32.dll")] public static extern IntPtr LoadCursorW(IntPtr hInstance, IntPtr lpCursorName);
    [DllImport("user32.dll")] public static extern bool EmptyClipboard();
    [DllImport("magnification.dll")] public static extern bool MagInitialize();
    [DllImport("magnification.dll")] public static extern bool MagUninitialize();
    [DllImport("magnification.dll")] public static extern bool MagShowSystemCursor(bool fShowCursor);

    public const uint INPUT_MOUSE = 0;
    public const uint INPUT_KEYBOARD = 1;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint KEYEVENTF_UNICODE = 0x0004;
    public const uint MOUSEEVENTF_MOVE = 0x0001;
    public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    public const uint MOUSEEVENTF_LEFTUP = 0x0004;
    public const uint MOUSEEVENTF_RIGHTDOWN = 0x0008;
    public const uint MOUSEEVENTF_RIGHTUP = 0x0010;
    public const uint MOUSEEVENTF_WHEEL = 0x0800;

    public const uint WM_TOOLS3000_ACTIVATE = 0x8000 + 101;
    public const uint WM_TOOLS3000_QUIT = 0x8000 + 102;
    public const uint PROCESS_QUERY_LIMITED_INFO = 0x1000;
    public const uint PROCESS_VM_READ = 0x0010;

    public const uint WM_NULL = 0x0000;
    public const uint WM_GETTEXT = 0x000D;
    public const uint WM_CLOSE = 0x0010;
    public const uint WM_KEYDOWN = 0x0100;
    public const uint WM_KEYUP = 0x0101;
    public const uint WM_MOUSEMOVE = 0x0200;
    public const uint WM_LBUTTONDOWN = 0x0201;
    public const uint WM_LBUTTONUP = 0x0202;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_ACCESSIBILITY_INVOKE_TOOLBAR = 0x804A;
    public const uint WM_TOOLS3000_TEST_INJECT_KEY = 0x80BE;

    public const int MK_LBUTTON = 0x0001;
    public const uint SMTO_ABORTIFHUNG = 0x0002;
    public const uint GW_HWNDNEXT = 2;
    public const uint CURSOR_SHOWING = 0x00000001;
    public const uint MONITOR_DEFAULTTONEAREST = 0x00000002;
    public const uint GUI_INMENUMODE = 0x00000004;
    public const uint TH32CS_SNAPPROCESS = 0x00000002;
    public static readonly IntPtr TEST_EXTRA_INFO = (IntPtr)0x54455354;

    public static uint[] GetDescendantPids(uint rootPid) {
        var result = new List<uint>();
        if (rootPid == 0) return result.ToArray();
        IntPtr snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return result.ToArray();
        try {
            var pairs = new List<KeyValuePair<uint, uint>>();
            var pe = new PROCESSENTRY32W();
            pe.dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32W));
            if (Process32FirstW(snap, ref pe)) {
                do {
                    pairs.Add(new KeyValuePair<uint, uint>(pe.th32ProcessID, pe.th32ParentProcessID));
                } while (Process32NextW(snap, ref pe));
            }
            var visited = new HashSet<uint>();
            visited.Add(rootPid);
            bool changed = true;
            while (changed) {
                changed = false;
                foreach (var kv in pairs) {
                    if (kv.Key != 0 && !visited.Contains(kv.Key) && visited.Contains(kv.Value)) {
                        visited.Add(kv.Key);
                        result.Add(kv.Key);
                        changed = true;
                    }
                }
            }
        } finally {
            CloseHandle(snap);
        }
        return result.ToArray();
    }

    public static IntPtr MakeLParam(int x, int y) {
        return (IntPtr)(((y & 0xFFFF) << 16) | (x & 0xFFFF));
    }

    public static string GetClassNameSafe(IntPtr hWnd) {
        if (hWnd == IntPtr.Zero) return "";
        var sb = new StringBuilder(256);
        int len = GetClassNameW(hWnd, sb, sb.Capacity);
        return len > 0 ? sb.ToString(0, len) : "";
    }

    public static HashSet<uint> GetProcessTreeSet(uint rootPid) {
        var set = new HashSet<uint>();
        set.Add(rootPid);
        foreach (var child in GetDescendantPids(rootPid)) {
            set.Add(child);
        }
        return set;
    }

    public static IntPtr FindWindowByClassForPid(string className, uint pid, bool requireVisible) {
        var tree = GetProcessTreeSet(pid);
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint p = 0;
            GetWindowThreadProcessId(h, out p);
            if (!tree.Contains(p)) return true;
            if (requireVisible && !IsWindowVisible(h)) return true;
            if (GetClassNameSafe(h) == className) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr[] FindAllWindowsByClassForPid(string className, uint pid, bool requireVisible) {
        var tree = GetProcessTreeSet(pid);
        var list = new List<IntPtr>();
        EnumWindows((h, lp) => {
            uint p = 0;
            GetWindowThreadProcessId(h, out p);
            if (!tree.Contains(p)) return true;
            if (requireVisible && !IsWindowVisible(h)) return true;
            if (string.IsNullOrEmpty(className) || GetClassNameSafe(h) == className) {
                list.Add(h);
            }
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }

    public static IntPtr FindMessageWindowForPid(uint pid) {
        IntPtr exact = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint p = 0;
            GetWindowThreadProcessId(h, out p);
            if (p != pid) return true;
            if (GetClassNameSafe(h) == "Tools3000_MessageWindow") {
                exact = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        if (exact != IntPtr.Zero) return exact;
        IntPtr fallback = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint p = 0;
            GetWindowThreadProcessId(h, out p);
            if (p != pid) return true;
            if (GetClassNameSafe(h).IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0) {
                fallback = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return fallback;
    }

    public static bool PingWindowResponsive(IntPtr hWnd, uint timeoutMs) {
        if (hWnd == IntPtr.Zero || !IsWindow(hWnd)) return false;
        UIntPtr result;
        IntPtr ret = SendMessageTimeoutW(hWnd, WM_NULL, IntPtr.Zero, IntPtr.Zero, SMTO_ABORTIFHUNG, timeoutMs, out result);
        return ret != IntPtr.Zero;
    }

    public static bool IsWindowAboveInZOrder(IntPtr upperHwnd, IntPtr lowerHwnd) {
        if (upperHwnd == IntPtr.Zero || lowerHwnd == IntPtr.Zero || upperHwnd == lowerHwnd) return false;
        IntPtr cur = upperHwnd;
        int guard = 0;
        while (cur != IntPtr.Zero && guard < 4096) {
            cur = GetWindow(cur, GW_HWNDNEXT);
            if (cur == lowerHwnd) return true;
            guard++;
        }
        return false;
    }

    public static RECT GetMonitorWorkAreaAtCursor() {
        POINT pt;
        if (!GetCursorPos(out pt)) {
            pt.X = 0;
            pt.Y = 0;
        }
        return GetMonitorWorkAreaAtPoint(pt.X, pt.Y);
    }

    public static RECT GetMonitorWorkAreaAtPoint(int x, int y) {
        POINT pt = new POINT { X = x, Y = y };
        IntPtr mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        var mi = new MONITORINFO();
        mi.cbSize = (uint)Marshal.SizeOf(typeof(MONITORINFO));
        if (mon != IntPtr.Zero && GetMonitorInfoW(mon, ref mi)) {
            return mi.rcWork;
        }
        return new RECT { Left = 0, Top = 0, Right = 1920, Bottom = 1040 };
    }

    public static string ReadFirstEditChildText(IntPtr parentHwnd) {
        string text = "";
        EnumChildWindows(parentHwnd, (h, lp) => {
            if (string.Equals(GetClassNameSafe(h), "Edit", StringComparison.OrdinalIgnoreCase)) {
                var sb = new StringBuilder(1024);
                SendMessageGetText(h, WM_GETTEXT, (IntPtr)sb.Capacity, sb);
                text = sb.ToString();
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return text;
    }

    public static string DescribeThreadFocus(IntPtr hwnd) {
        uint pid;
        uint tid = GetWindowThreadProcessId(hwnd, out pid);
        var gti = new GUITHREADINFO();
        gti.cbSize = (uint)Marshal.SizeOf(typeof(GUITHREADINFO));
        if (!GetGUIThreadInfo(tid, ref gti)) return "GetGUIThreadInfo=false";
        string clsFocus = GetClassNameSafe(gti.hwndFocus);
        string clsActive = GetClassNameSafe(gti.hwndActive);
        return string.Format(
            "tid={0} active=0x{1:X}({2}) focus=0x{3:X}({4}) caret=0x{5:X} focusEnabled={6}",
            tid, gti.hwndActive.ToInt64(), clsActive, gti.hwndFocus.ToInt64(), clsFocus,
            gti.hwndCaret.ToInt64(), gti.hwndFocus != IntPtr.Zero && IsWindowEnabled(gti.hwndFocus));
    }

    public static bool HasActiveMenuOwner(IntPtr hwnd) {
        uint pid = 0;
        uint tid = GetWindowThreadProcessId(hwnd, out pid);
        var gti = new GUITHREADINFO();
        gti.cbSize = (uint)Marshal.SizeOf(typeof(GUITHREADINFO));
        if (!GetGUIThreadInfo(tid, ref gti)) return false;
        return gti.hwndMenuOwner != IntPtr.Zero || (gti.flags & GUI_INMENUMODE) != 0;
    }

    public static void DragClientMouse(IntPtr hwnd, int x1, int y1, int x2, int y2, int steps) {
        int safeSteps = Math.Max(1, steps);
        PostMessageW(hwnd, WM_MOUSEMOVE, IntPtr.Zero, MakeLParam(x1, y1));
        Thread.Sleep(25);
        PostMessageW(hwnd, WM_LBUTTONDOWN, (IntPtr)MK_LBUTTON, MakeLParam(x1, y1));
        Thread.Sleep(35);
        for (int i = 1; i <= safeSteps; i++) {
            int cx = x1 + ((x2 - x1) * i) / safeSteps;
            int cy = y1 + ((y2 - y1) * i) / safeSteps;
            PostMessageW(hwnd, WM_MOUSEMOVE, (IntPtr)MK_LBUTTON, MakeLParam(cx, cy));
            Thread.Sleep(12);
        }
        PostMessageW(hwnd, WM_LBUTTONUP, IntPtr.Zero, MakeLParam(x2, y2));
        Thread.Sleep(60);
    }

    public static void ClickScreen(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(55);
        int cbSize = Marshal.SizeOf(typeof(INPUT));
        INPUT[] down = new INPUT[1];
        down[0].type = INPUT_MOUSE;
        down[0].u.mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        SendInput(1, down, cbSize);
        Thread.Sleep(28);
        INPUT[] up = new INPUT[1];
        up[0].type = INPUT_MOUSE;
        up[0].u.mi.dwFlags = MOUSEEVENTF_LEFTUP;
        SendInput(1, up, cbSize);
        Thread.Sleep(65);
    }

    public static void DoubleClickScreen(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(45);
        int cbSize = Marshal.SizeOf(typeof(INPUT));
        for (int i = 0; i < 2; i++) {
            INPUT[] down = new INPUT[1];
            down[0].type = INPUT_MOUSE;
            down[0].u.mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
            SendInput(1, down, cbSize);
            Thread.Sleep(18);
            INPUT[] up = new INPUT[1];
            up[0].type = INPUT_MOUSE;
            up[0].u.mi.dwFlags = MOUSEEVENTF_LEFTUP;
            SendInput(1, up, cbSize);
            if (i == 0) Thread.Sleep(55);
        }
        Thread.Sleep(65);
    }

    public static void MouseDownScreen(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(35);
        INPUT[] down = new INPUT[1];
        down[0].type = INPUT_MOUSE;
        down[0].u.mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(30);
    }

    public static void MouseUpScreen(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(25);
        INPUT[] up = new INPUT[1];
        up[0].type = INPUT_MOUSE;
        up[0].u.mi.dwFlags = MOUSEEVENTF_LEFTUP;
        SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(45);
    }

    public static void MoveCursorScreenSmooth(int x1, int y1, int x2, int y2, int steps, int stepDelayMs) {
        int safeSteps = Math.Max(1, steps);
        int safeDelay = Math.Max(5, stepDelayMs);
        SetCursorPos(x1, y1);
        Thread.Sleep(safeDelay);
        for (int i = 1; i <= safeSteps; i++) {
            int cx = x1 + ((x2 - x1) * i) / safeSteps;
            int cy = y1 + ((y2 - y1) * i) / safeSteps;
            SetCursorPos(cx, cy);
            Thread.Sleep(safeDelay);
        }
    }

    public static void SendKeyChordHoldMod(ushort modVk, ushort keyVk, int holdAfterMs, IntPtr fallbackMsgWnd) {
        EmitKeyStep(fallbackMsgWnd, modVk, false);
        Thread.Sleep(25);
        EmitKeyStep(fallbackMsgWnd, keyVk, false);
        Thread.Sleep(24);
        EmitKeyStep(fallbackMsgWnd, keyVk, true);
        if (holdAfterMs > 0) Thread.Sleep(holdAfterMs);
        EmitKeyStep(fallbackMsgWnd, modVk, true);
        Thread.Sleep(24);
    }

    public static void SendMouseWheel(int delta) {
        INPUT[] inp = new INPUT[1];
        inp[0].type = INPUT_MOUSE;
        inp[0].u.mi.mouseData = unchecked((uint)delta);
        inp[0].u.mi.dwFlags = MOUSEEVENTF_WHEEL;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void SetVirtualKeyState(ushort vk, ushort scanCode, bool down) {
        INPUT[] inp = new INPUT[1];
        inp[0].type = INPUT_KEYBOARD;
        inp[0].u.ki.wVk = vk;
        inp[0].u.ki.wScan = scanCode;
        inp[0].u.ki.dwFlags = down ? 0u : KEYEVENTF_KEYUP;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
    }

    private static void EmitKeyStep(IntPtr fallbackMsgWnd, ushort vk, bool isKeyUp) {
        INPUT[] inp = new INPUT[1];
        inp[0].type = INPUT_KEYBOARD;
        inp[0].u.ki.wVk = vk;
        inp[0].u.ki.dwFlags = isKeyUp ? KEYEVENTF_KEYUP : 0u;
        inp[0].u.ki.dwExtraInfo = TEST_EXTRA_INFO;
        uint sent = SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
        if (sent == 0 && fallbackMsgWnd != IntPtr.Zero) {
            int wp = ((isKeyUp ? 1 : 0) << 16) | (vk & 0xFFFF);
            SendMessageW(fallbackMsgWnd, WM_TOOLS3000_TEST_INJECT_KEY, (IntPtr)wp, IntPtr.Zero);
        }
    }

    public static void TapVirtualKey(ushort vk, IntPtr fallbackMsgWnd) {
        EmitKeyStep(fallbackMsgWnd, vk, false);
        Thread.Sleep(18);
        EmitKeyStep(fallbackMsgWnd, vk, true);
        Thread.Sleep(24);
    }

    public static void SendKeyChord(ushort[] modifiers, ushort key, IntPtr fallbackMsgWnd) {
        if (modifiers != null) {
            for (int i = 0; i < modifiers.Length; i++) {
                EmitKeyStep(fallbackMsgWnd, modifiers[i], false);
                Thread.Sleep(15);
            }
        }
        EmitKeyStep(fallbackMsgWnd, key, false);
        Thread.Sleep(24);
        EmitKeyStep(fallbackMsgWnd, key, true);
        Thread.Sleep(15);
        if (modifiers != null) {
            for (int i = modifiers.Length - 1; i >= 0; i--) {
                EmitKeyStep(fallbackMsgWnd, modifiers[i], true);
                Thread.Sleep(12);
            }
        }
        Thread.Sleep(20);
    }

    public static uint TypeUnicodeString(string text) {
        uint totalSent = 0;
        int cbSize = Marshal.SizeOf(typeof(INPUT));
        foreach (char ch in text) {
            INPUT[] pair = new INPUT[2];
            pair[0].type = INPUT_KEYBOARD;
            pair[0].u.ki.wVk = 0;
            pair[0].u.ki.wScan = (ushort)ch;
            pair[0].u.ki.dwFlags = KEYEVENTF_UNICODE;
            pair[1].type = INPUT_KEYBOARD;
            pair[1].u.ki.wVk = 0;
            pair[1].u.ki.wScan = (ushort)ch;
            pair[1].u.ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
            totalSent += SendInput(2, pair, cbSize);
            Thread.Sleep(18);
        }
        return totalSent;
    }

    public static bool IsSystemCursorShowing() {
        var ci = new CURSORINFO();
        ci.cbSize = (uint)Marshal.SizeOf(typeof(CURSORINFO));
        if (!GetCursorInfo(ref ci)) return false;
        return (ci.flags & CURSOR_SHOWING) != 0;
    }

    public static void NudgeMouseForVanishWake() {
        // 唤醒 Windows 默认开启的 SPI_SETMOUSEVANISH（"打字时隐藏指针"），净位移严格为 0px
        int cbSize = Marshal.SizeOf(typeof(INPUT));
        INPUT[] nudge = new INPUT[2];
        nudge[0].type = INPUT_MOUSE;
        nudge[0].u.mi.dx = 1;
        nudge[0].u.mi.dy = 0;
        nudge[0].u.mi.dwFlags = MOUSEEVENTF_MOVE;
        nudge[1].type = INPUT_MOUSE;
        nudge[1].u.mi.dx = -1;
        nudge[1].u.mi.dy = 0;
        nudge[1].u.mi.dwFlags = MOUSEEVENTF_MOVE;
        SendInput(2, nudge, cbSize);
    }

    public static bool EnsureSystemCursorVisible() {
        if (IsSystemCursorShowing()) return true;
        // 1. 先以 0 净位移相对微移唤醒 Windows "打字时隐藏指针" (SPI_SETMOUSEVANISH)
        NudgeMouseForVanishWake();
        Thread.Sleep(25);
        if (IsSystemCursorShowing()) return true;
        // 2. 兜底通过合法初始化的 Magnification API 恢复潜在的放大镜隐藏光标
        try {
            if (MagInitialize()) {
                try { MagShowSystemCursor(true); } finally { MagUninitialize(); }
            } else {
                MagShowSystemCursor(true);
            }
        } catch { }
        Thread.Sleep(40);
        if (!IsSystemCursorShowing()) {
            NudgeMouseForVanishWake();
            Thread.Sleep(25);
        }
        return IsSystemCursorShowing();
    }

    public static bool ClearClipboardSafe(int retries) {
        int attempts = Math.Max(1, retries);
        for (int i = 0; i < attempts; i++) {
            if (OpenClipboard(IntPtr.Zero)) {
                try {
                    EmptyClipboard();
                    return true;
                } finally {
                    CloseClipboard();
                }
            }
            Thread.Sleep(20);
        }
        return false;
    }

    public static void MoveCursorScreen(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(35);
    }

    public static void RightClickScreen(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(55);
        int cbSize = Marshal.SizeOf(typeof(INPUT));
        INPUT[] down = new INPUT[1];
        down[0].type = INPUT_MOUSE;
        down[0].u.mi.dwFlags = MOUSEEVENTF_RIGHTDOWN;
        SendInput(1, down, cbSize);
        Thread.Sleep(28);
        INPUT[] up = new INPUT[1];
        up[0].type = INPUT_MOUSE;
        up[0].u.mi.dwFlags = MOUSEEVENTF_RIGHTUP;
        SendInput(1, up, cbSize);
        Thread.Sleep(65);
    }

    public static string IdentifyCurrentCursorKind() {
        var ci = new CURSORINFO();
        ci.cbSize = (uint)Marshal.SizeOf(typeof(CURSORINFO));
        if (!GetCursorInfo(ref ci)) return "UNKNOWN";
        if ((ci.flags & CURSOR_SHOWING) == 0 || ci.hCursor == IntPtr.Zero) return "HIDDEN";
        var map = new KeyValuePair<int, string>[] {
            new KeyValuePair<int, string>(32512, "IDC_ARROW"),
            new KeyValuePair<int, string>(32513, "IDC_IBEAM"),
            new KeyValuePair<int, string>(32515, "IDC_CROSS"),
            new KeyValuePair<int, string>(32642, "IDC_SIZENWSE"),
            new KeyValuePair<int, string>(32643, "IDC_SIZENESW"),
            new KeyValuePair<int, string>(32644, "IDC_SIZEWE"),
            new KeyValuePair<int, string>(32645, "IDC_SIZENS"),
            new KeyValuePair<int, string>(32646, "IDC_SIZEALL"),
            new KeyValuePair<int, string>(32649, "IDC_HAND")
        };
        foreach (var kv in map) {
            if (ci.hCursor == LoadCursorW(IntPtr.Zero, (IntPtr)kv.Key)) {
                return kv.Value;
            }
        }
        return "CUSTOM_0x" + ci.hCursor.ToInt64().ToString("X");
    }

    public static string GetWindowTitleSafe(IntPtr hWnd) {
        if (hWnd == IntPtr.Zero) return "";
        var sb = new StringBuilder(512);
        int len = GetWindowTextW(hWnd, sb, sb.Capacity);
        return len > 0 ? sb.ToString(0, len) : "";
    }

    public static IntPtr FindWindowByTitleContainsForPid(string titleSubstring, uint rootPid, bool requireVisible) {
        var tree = GetProcessTreeSet(rootPid);
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint p = 0;
            GetWindowThreadProcessId(h, out p);
            if (!tree.Contains(p)) return true;
            if (requireVisible && !IsWindowVisible(h)) return true;
            string title = GetWindowTitleSafe(h);
            if (!string.IsNullOrEmpty(title) && title.IndexOf(titleSubstring, StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static double[] GetProcessMemoryMb(uint pid) {
        IntPtr hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFO | PROCESS_VM_READ, false, pid);
        if (hProc == IntPtr.Zero) hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFO, false, pid);
        if (hProc == IntPtr.Zero) return new double[] { -1.0, -1.0 };
        try {
            var pmc = new PROCESS_MEMORY_COUNTERS_EX();
            pmc.cb = (uint)Marshal.SizeOf(typeof(PROCESS_MEMORY_COUNTERS_EX));
            if (GetProcessMemoryInfo(hProc, out pmc, pmc.cb)) {
                double priv = Math.Round(pmc.PrivateUsage.ToUInt64() / (1024.0 * 1024.0), 2);
                double ws = Math.Round(pmc.WorkingSetSize.ToUInt64() / (1024.0 * 1024.0), 2);
                return new double[] { priv, ws };
            }
        } finally {
            CloseHandle(hProc);
        }
        return new double[] { -1.0, -1.0 };
    }

    public static void ReleaseStuckModifiers() {
        ushort[] mods = new ushort[] { 0xA4, 0xA5, 0xA2, 0xA3, 0xA0, 0xA1 };
        foreach (ushort vk in mods) {
            if ((GetAsyncKeyState(vk) & 0x8000) != 0) {
                SetVirtualKeyState(vk, 0, false);
            }
        }
    }
}
"@
}

try { [void][T3kE2EWin32]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

# -----------------------------------------------------------------------------
# 常量表 (SSOT): 瞬态可关闭窗口类 vs 常驻复用浮层窗口类
# -----------------------------------------------------------------------------
$script:T3kTransientClosableClasses = @(
    "Tools3000_CaptureOverlay",
    "Tools3000_PinWindow",
    "Tools3000_PinNotePopup",
    "Tools3000_PinNoteCaptionWindow",
    "Tools3000_PinNoteCaption",
    "Tools3000_PinFloatingBarWindow",
    "Tools3000_PinFloatingBar",
    "Tools3000_PinContextMenuRoot",
    "Tools3000_PinContextMenuSub",
    "Tools3000_PinZoomStage",
    "Tools3000_OcrResult",
    "Tools3000_StudioPreviewWindow",
    "Tools3000_RecordingCountdown",
    "Tools3000_RecordingIndicator",
    "Tools3000_ScrollCaptureOverlay",
    "Tools3000_ScrollCaptureControlBar",
    "Tools3000_ScrollCaptureDock",
    "Tools3000_ScrollStatusBanner",
    "Tools3000_CollageEditor",
    "Tools3000_QuickTranslatePopup",
    "Tools3000_SelectionTranslateBadge",
    "Tools3000_TransientResultOverlay",
    "Tools3000_ClipboardHoverPreviewWnd",
    "Tools3000_FileLocksmithWindow",
    "Tools3000_DialogRibbonOverlay",
    "Tools3000_PinTranslateBarWindow",
    "Tools3000_PasteQueueOverlay"
)

# 严禁对常驻复用单例浮层发 WM_CLOSE，仅在可见时按 Esc 退场或等待自动淡出
$script:T3kPersistentEscDismissClasses = @(
    "Tools3000_SpotlightOverlay",
    "Tools3000_ScreenAnnotatorOverlay"
)

# 接受 WM_CLOSE 后通过 SW_HIDE 复用的常驻工作台单例（不可按 HWND Destroy 检查，须按可见性检查归零）
$script:T3kPersistentCloseHideClasses = @(
    "Tools3000_OcrResultWindow",
    "Tools3000_ToastOverlay"
)

$script:T3kPersistentAutoFadeClasses = @(
    "Tools3000_KeycastOverlay"
)

$script:T3kSandboxSequence = 0

function Resolve-T3kProjectRoot {
    param([string]$HintPath = "")
    if (-not [string]::IsNullOrWhiteSpace($HintPath) -and (Test-Path -LiteralPath $HintPath)) {
        return (Resolve-Path -LiteralPath $HintPath).Path
    }
    # 当前模块位于 scripts/e2e/harness/T3kE2EHarness.psm1 -> 上溯 3 层到达仓库根目录
    return (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..\..\..")).Path
}

function ConvertTo-T3kDeepHashtable {
    param([object]$InputObject)
    if ($null -eq $InputObject) { return $null }
    if ($InputObject -is [System.Collections.IDictionary]) {
        $ht = @{}
        foreach ($k in $InputObject.Keys) {
            $ht[$k] = ConvertTo-T3kDeepHashtable -InputObject $InputObject[$k]
        }
        return $ht
    }
    if ($InputObject -is [System.Management.Automation.PSCustomObject]) {
        $ht = @{}
        foreach ($prop in $InputObject.PSObject.Properties) {
            $ht[$prop.Name] = ConvertTo-T3kDeepHashtable -InputObject $prop.Value
        }
        return $ht
    }
    if ($InputObject -is [System.Collections.IEnumerable] -and -not ($InputObject -is [string])) {
        $arr = @()
        foreach ($item in $InputObject) {
            $arr += ,(ConvertTo-T3kDeepHashtable -InputObject $item)
        }
        return $arr
    }
    return $InputObject
}

function Merge-T3kHashtable {
    param(
        [Parameter(Mandatory = $true)][hashtable]$Base,
        [Parameter(Mandatory = $true)][hashtable]$Patch
    )
    $merged = ConvertTo-T3kDeepHashtable -InputObject $Base
    foreach ($key in $Patch.Keys) {
        $pVal = $Patch[$key]
        if ($merged.ContainsKey($key) -and ($merged[$key] -is [hashtable]) -and ($pVal -is [hashtable])) {
            $merged[$key] = Merge-T3kHashtable -Base $merged[$key] -Patch $pVal
        } else {
            $merged[$key] = ConvertTo-T3kDeepHashtable -InputObject $pVal
        }
    }
    return $merged
}

function Get-T3kFreeHotkey {
    <#
    .SYNOPSIS
        探测并返回当前桌面未被占用的安全全局热键文本（支持排除已分配组合）。
    #>
    [CmdletBinding()]
    param(
        [string[]]$ExcludeTexts = @(),
        [int]$ProbeAtomId = 0x7390
    )
    $excludeSet = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)
    foreach ($e in $ExcludeTexts) {
        if (-not [string]::IsNullOrWhiteSpace($e)) { [void]$excludeSet.Add($e) }
    }

    # Ctrl+Alt+Shift+F1..F24 (MOD_ALT|MOD_CONTROL|MOD_SHIFT|MOD_NOREPEAT)
    $mods = [uint32](0x0001 -bor 0x0002 -bor 0x0004 -bor 0x4000)
    $candidates = @(
        @{ Text = "Ctrl+Alt+Shift+F9";  Vk = [uint32]0x78 },
        @{ Text = "Ctrl+Alt+Shift+F8";  Vk = [uint32]0x77 },
        @{ Text = "Ctrl+Alt+Shift+F7";  Vk = [uint32]0x76 },
        @{ Text = "Ctrl+Alt+Shift+F6";  Vk = [uint32]0x75 },
        @{ Text = "Ctrl+Alt+Shift+F10"; Vk = [uint32]0x79 },
        @{ Text = "Ctrl+Alt+Shift+F22"; Vk = [uint32]0x85 },
        @{ Text = "Ctrl+Alt+Shift+F21"; Vk = [uint32]0x84 },
        @{ Text = "Ctrl+Alt+Shift+F20"; Vk = [uint32]0x83 },
        @{ Text = "Ctrl+Alt+Shift+F19"; Vk = [uint32]0x82 },
        @{ Text = "Ctrl+Alt+Shift+F18"; Vk = [uint32]0x81 },
        @{ Text = "Ctrl+Alt+Shift+F17"; Vk = [uint32]0x80 },
        @{ Text = "Ctrl+Alt+Shift+F16"; Vk = [uint32]0x7F },
        @{ Text = "Ctrl+Alt+Shift+F15"; Vk = [uint32]0x7E },
        @{ Text = "Ctrl+Alt+Shift+F14"; Vk = [uint32]0x7D },
        @{ Text = "Ctrl+Alt+Shift+F13"; Vk = [uint32]0x7C },
        @{ Text = "Ctrl+Alt+Shift+F11"; Vk = [uint32]0x7A },
        @{ Text = "Ctrl+Alt+Shift+F5";  Vk = [uint32]0x74 },
        @{ Text = "Ctrl+Alt+Shift+F4";  Vk = [uint32]0x73 },
        @{ Text = "Ctrl+Alt+Shift+F3";  Vk = [uint32]0x72 },
        @{ Text = "Ctrl+Alt+Shift+F2";  Vk = [uint32]0x71 },
        @{ Text = "Ctrl+Alt+Shift+F1";  Vk = [uint32]0x70 },
        @{ Text = "Ctrl+Alt+Shift+F24"; Vk = [uint32]0x87 },
        @{ Text = "Ctrl+Alt+Shift+F23"; Vk = [uint32]0x86 }
    )

    foreach ($cand in $candidates) {
        if ($excludeSet.Contains($cand.Text)) { continue }
        if ([T3kE2EWin32]::RegisterHotKey([IntPtr]::Zero, $ProbeAtomId, $mods, $cand.Vk)) {
            [void][T3kE2EWin32]::UnregisterHotKey([IntPtr]::Zero, $ProbeAtomId)
            return $cand.Text
        }
    }
    throw "[ERROR] 无法分配空闲全局测试热键（全部候选键已被占用）。"
}

function New-T3kE2ESessionProfileConfig {
    <#
    .SYNOPSIS
        按领域 Session Profile 生成安全、零污染的沙箱 config.json 配置与环境变量覆写包。
    #>
    [CmdletBinding()]
    param(
        [ValidateSet("capture-studio", "input-control", "search-workspace", "r7-capture", "r7-desktop", "default")]
        [string]$Profile = "default",
        [string]$RecordingsDir = "",
        [string]$ScreenshotsDir = "",
        [hashtable]$ConfigPatch = $null
    )

    $allocated = @{}
    $usedTexts = New-Object 'System.Collections.Generic.List[string]'

    $allocKey = {
        param([string]$LogicalName, [int]$ProbeId)
        $txt = Get-T3kFreeHotkey -ExcludeTexts $usedTexts.ToArray() -ProbeAtomId $ProbeId
        $usedTexts.Add($txt) | Out-Null
        $allocated[$LogicalName] = $txt
        return $txt
    }

    $envOverrides = @{}
    $cfg = @{
        general = @{
            runAsAdmin     = $false
            logLevel       = "debug"
            fullscreenMode = "off"
        }
        remote_boost = @{
            enabled = $false
        }
        plugins = @{
            capture      = @{ enabled = $true }
            gesture      = @{ enabled = $false }
            keycast      = @{ enabled = $false }
            remote_boost = @{ enabled = $false }
            remote       = @{ enabled = $false }
        }
        hotkeys = @{}
    }

    switch ($Profile.ToLowerInvariant()) {
        "capture-studio" {
            $cfg.hotkeys["Screenshot"] = & $allocKey "Screenshot" 0x7391
            $cfg.hotkeys["Pin Paste"]  = & $allocKey "Pin Paste"  0x7392
            $cfg.hotkeys["Record"]     = & $allocKey "Record"     0x7393
            $cfg.capture = @{
                autoBypassFullscreen = $false
                autoDetectWindow     = $false
                beautyShellEnabled   = $false
                pinAlwaysOnTop       = $true
                pinShowShadow        = $true
                pinAutoFitOversized  = $true
                pinBorderStyle       = "soft_glow"
            }
            if (-not [string]::IsNullOrWhiteSpace($RecordingsDir)) {
                $cfg.recording = @{
                    includeKeycast       = $false
                    format               = "mp4_h264"
                    fps                  = 30
                    countdownSeconds     = 0
                    saveDirectory        = $RecordingsDir
                    studioMode           = $false
                    autoBypassFullscreen = $false
                }
            }
        }
        "input-control" {
            $cfg.plugins.capture.enabled = $true
            $cfg.plugins.keycast.enabled = $true
            $cfg.hotkeys["Record"]           = & $allocKey "Record"           0x7394
            $cfg.hotkeys["Toggle Spotlight"] = & $allocKey "Toggle Spotlight" 0x7395
            $cfg.capture = @{
                autoBypassFullscreen = $false
                autoDetectWindow     = $false
            }
            $cfg.recording = @{
                includeKeycast       = $true
                format               = "mp4_h264"
                fps                  = 30
                countdownSeconds     = 0
                saveDirectory        = $RecordingsDir
                studioMode           = $false
                autoBypassFullscreen = $false
            }
            $cfg.keycast = @{
                enabled              = $true
                showKeyboard         = $true
                filterMode           = "smart_shortcuts"
                autoBypassFullscreen = $false
            }
            $cfg.spotlight = @{
                enabled              = $true
                triggerDoubleCtrl    = $true
                doubleCtrlMode       = "cinema_zoom_ring"
                zoomLevel            = 2.0
                zoomFollowCursor     = $true
                zoomWheelAdjust      = $true
                autoBypassFullscreen = $false
            }
            $envOverrides["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
            $envOverrides["TOOLS3000_ALLOW_INJECTED_MOUSE"]    = "1"
        }
        "search-workspace" {
            $cfg.plugins.capture.enabled = $false
            $cfg.plugins.keycast.enabled = $false
            $cfg.hotkeys["Toggle Search"] = & $allocKey "Toggle Search" 0x7396
        }
        "r7-capture" {
            $cfg.plugins.capture.enabled = $true
            $cfg.plugins.keycast.enabled = $true
            $cfg.plugins.gesture.enabled = $true
            $cfg.hotkeys["Screenshot"]       = & $allocKey "Screenshot"       0x7391
            $cfg.hotkeys["Pin Paste"]        = & $allocKey "Pin Paste"        0x7392
            $cfg.hotkeys["Record"]           = & $allocKey "Record"           0x7393
            $cfg.hotkeys["Toggle Clipboard"] = & $allocKey "Toggle Clipboard" 0x7394
            $cfg.hotkeys["OCR"]              = & $allocKey "OCR"              0x7395
            $cfg.hotkeys["Open Translator"]  = & $allocKey "Open Translator"  0x7396
            $cfg.hotkeys["Toggle Screen Annotator"] = & $allocKey "Toggle Screen Annotator" 0x7398
            $cfg.hotkeys["Toggle Spotlight"] = & $allocKey "Toggle Spotlight" 0x7399
            $cfg.capture = @{
                format               = "png"
                saveToFile           = $true
                copyToClipboard      = $true
                saveDirectory        = $ScreenshotsDir
                autoBypassFullscreen = $false
                autoDetectWindow     = $false
                beautyShellEnabled   = $false
            }
            if (-not [string]::IsNullOrWhiteSpace($RecordingsDir)) {
                $cfg.recording = @{
                    includeKeycast       = $true
                    format               = "mp4_h264"
                    fps                  = 30
                    countdownSeconds     = 1
                    saveDirectory        = $RecordingsDir
                    studioMode           = $false
                    autoBypassFullscreen = $false
                }
            }
            $cfg.keycast = @{
                enabled              = $true
                showKeyboard         = $true
                showMouse            = $true
                filterMode           = "smart_shortcuts"
                autoBypassFullscreen = $false
            }
            $cfg.gesture = @{
                enabled                    = $true
                trailVisible               = $true
                trailFadeEnabled           = $true
                showActionHint             = $true
                autoBypassFullscreen       = $false
                autoBypassProRightClickApps = $false
                pauseCancelEnabled         = $false
            }
            $envOverrides["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
            $envOverrides["TOOLS3000_ALLOW_INJECTED_MOUSE"]    = "1"
        }
        "r7-desktop" {
            $cfg.plugins.capture.enabled = $true
            $cfg.plugins.clipboard = @{ enabled = $true }
            $cfg.plugins.search    = @{ enabled = $true }
            $cfg.plugins.todo      = @{ enabled = $true }
            $cfg.plugins.translate = @{ enabled = $true }
            $cfg.plugins.quick_look = @{ enabled = $true }
            $cfg.plugins.window_manager = @{ enabled = $true }
            $cfg.plugins.text_expander  = @{ enabled = $true }
            $cfg.hotkeys["Toggle Clipboard"] = & $allocKey "Toggle Clipboard" 0x73A1
            $cfg.hotkeys["Open Translator"]  = & $allocKey "Open Translator"  0x73A2
            $cfg.hotkeys["Open To Do"]       = & $allocKey "Open To Do"       0x73A3
            $cfg.hotkeys["Super Panel"]      = & $allocKey "Super Panel"      0x73A4
            $cfg.hotkeys["Toggle Search"]                = & $allocKey "Toggle Search"                0x73A5
            $cfg.hotkeys["WindowKit: Open Workspace Hub"] = & $allocKey "WindowKit: Open Workspace Hub" 0x73A6
            $cfg.windowManager = @{
                enabled = $true
                settings = @{
                    enabled = $true
                    features = @{
                        quickSwitch  = $true
                        snapZones    = $true
                        alwaysOnTop  = $true
                        opacity      = $true
                        workspaces   = $true
                    }
                }
            }
            $envOverrides["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
            $envOverrides["TOOLS3000_ALLOW_INJECTED_MOUSE"]    = "1"
        }
        default {
            $cfg.hotkeys["Screenshot"] = & $allocKey "Screenshot" 0x7397
            $cfg.capture = @{
                autoBypassFullscreen = $false
                autoDetectWindow     = $false
            }
        }
    }

    if ($ConfigPatch) {
        $cfg = Merge-T3kHashtable -Base $cfg -Patch $ConfigPatch
    }

    return [pscustomobject]@{
        Profile          = $Profile.ToLowerInvariant()
        Config           = $cfg
        AllocatedHotkeys = $allocated
        EnvOverrides     = $envOverrides
    }
}

function Resolve-T3kSessionLogPath {
    [CmdletBinding()]
    param([Parameter(Mandatory = $true)][psobject]$Session)
    $path = $Session.LogFile
    if (-not [string]::IsNullOrWhiteSpace($path) -and (Test-Path -LiteralPath $path)) { return $path }
    if ($Session.LogDir -and (Test-Path -LiteralPath $Session.LogDir)) {
        $ns = if ($Session.Namespace) { [string]$Session.Namespace } else { "Tools3000RustE2E" }
        $nsLog = Join-Path $Session.LogDir ("{0}_host.log" -f $ns)
        if (Test-Path -LiteralPath $nsLog) { return $nsLog }
        $legacyLog = Join-Path $Session.LogDir "tools3000.log"
        if (Test-Path -LiteralPath $legacyLog) { return $legacyLog }
        $anyLog = Get-ChildItem -LiteralPath $Session.LogDir -Filter "*.log" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
        if ($anyLog) { return $anyLog.FullName }
    }
    return ""
}

function Read-T3kLogText {
    <#
    .SYNOPSIS
        以读写共享模式安全读取当前会话日志全文，绝不锁住主程序写句柄。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session
    )
    $path = Resolve-T3kSessionLogPath -Session $Session
    if ([string]::IsNullOrWhiteSpace($path) -or -not (Test-Path -LiteralPath $path)) { return "" }
    try {
        $fs = [System.IO.FileStream]::new(
            $path,
            [System.IO.FileMode]::Open,
            [System.IO.FileAccess]::Read,
            [System.IO.FileShare]::ReadWrite
        )
        $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
        try {
            return $sr.ReadToEnd()
        } finally {
            $sr.Dispose()
            $fs.Dispose()
        }
    } catch {
        return ""
    }
}

function Test-T3kHostHealthy {
    <#
    .SYNOPSIS
        校验宿主进程存活且 Tools3000_MessageWindow 在 1000ms 内响应 WM_NULL。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [int]$TimeoutMs = 1000
    )
    if ($null -eq $Session -or $null -eq $Session.Process) { return $false }
    try {
        if ($Session.Process.HasExited) { return $false }
    } catch {
        return $false
    }

    $msgHwnd = $Session.MessageHwnd
    if ($msgHwnd -eq [IntPtr]::Zero -or -not [T3kE2EWin32]::IsWindow($msgHwnd)) {
        $msgHwnd = [T3kE2EWin32]::FindMessageWindowForPid([uint32]$Session.RootPid)
        $Session.MessageHwnd = $msgHwnd
    }
    if ($msgHwnd -eq [IntPtr]::Zero) { return $false }
    return [T3kE2EWin32]::PingWindowResponsive($msgHwnd, [uint32]$TimeoutMs)
}

function Start-T3kSandboxHost {
    <#
    .SYNOPSIS
        在完全隔离的便携沙箱目录中启动 Tools3000.exe，等待消息窗口就绪并返回会话上下文。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][string]$ExePath,
        [string]$SessionName = "default",
        [string]$Profile = "",
        [string]$ProjectRoot = "",
        [string]$Namespace = "Tools3000RustE2E",
        [hashtable]$ConfigPatch = $null,
        [hashtable]$EnvOverrides = $null,
        [int]$StartupTimeoutMs = 12000
    )

    $resolvedExe = (Resolve-Path -LiteralPath $ExePath).Path
    $binDir = Split-Path -Parent $resolvedExe
    $repoRoot = Resolve-T3kProjectRoot -HintPath $ProjectRoot
    $effectiveProfile = if ([string]::IsNullOrWhiteSpace($Profile)) { $SessionName } else { $Profile }
    if ($effectiveProfile -notin @("capture-studio", "input-control", "search-workspace", "r7-capture", "r7-desktop", "default")) {
        $effectiveProfile = "default"
    }

    $script:T3kSandboxSequence++
    $safeSessionTag = ($SessionName -replace '[^a-zA-Z0-9_-]', '_')
    $sandboxRoot = Join-Path $repoRoot ("build\e2e-session-{0}-{1}-{2}" -f $safeSessionTag, $PID, $script:T3kSandboxSequence)
    $localAppData = Join-Path $sandboxRoot "LocalAppData"
    $roamingAppData = Join-Path $sandboxRoot "RoamingAppData"
    $dataDir = Join-Path $sandboxRoot "Tools3000Data"
    $configDir = Join-Path $dataDir "config"
    $logDir = Join-Path $dataDir "logs"
    $recordingsDir = Join-Path $sandboxRoot "Recordings"
    $screenshotsDir = Join-Path $sandboxRoot "Screenshots"
    $configPath = Join-Path $configDir "config.json"
    $logFile = Join-Path $logDir ("{0}_host.log" -f $Namespace)

    New-Item -ItemType Directory -Path $localAppData, $roamingAppData, $dataDir, $configDir, $logDir, $recordingsDir, $screenshotsDir -Force | Out-Null

    $profileSpec = New-T3kE2ESessionProfileConfig -Profile $effectiveProfile -RecordingsDir $recordingsDir -ScreenshotsDir $screenshotsDir -ConfigPatch $ConfigPatch
    $jsonText = $profileSpec.Config | ConvertTo-Json -Depth 8
    [System.IO.File]::WriteAllText($configPath, $jsonText, [System.Text.UTF8Encoding]::new($false))

    $mergedEnv = @{}
    foreach ($k in $profileSpec.EnvOverrides.Keys) { $mergedEnv[$k] = $profileSpec.EnvOverrides[$k] }
    if ($EnvOverrides) {
        foreach ($k in $EnvOverrides.Keys) { $mergedEnv[$k] = $EnvOverrides[$k] }
    }

    $origCursor = [System.Windows.Forms.Cursor]::Position

    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $resolvedExe
    $psi.WorkingDirectory = $binDir
    $psi.UseShellExecute = $false
    $psi.Arguments = "--silent --no-elevate --force-portable-search-service --lifecycle-test-instance --namespace $Namespace"
    $psi.EnvironmentVariables["LOCALAPPDATA"] = $localAppData
    $psi.EnvironmentVariables["APPDATA"] = $roamingAppData
    $psi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $repoRoot
    $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $dataDir
    $psi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $dataDir
    $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
    $psi.EnvironmentVariables["TOOLS3000_SKIP_AUTOSTART"] = "1"
    $psi.EnvironmentVariables["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
    foreach ($ek in $mergedEnv.Keys) {
        $psi.EnvironmentVariables[$ek] = [string]$mergedEnv[$ek]
    }

    $proc = [System.Diagnostics.Process]::Start($psi)
    if ($null -eq $proc -or $proc.HasExited) {
        Remove-Item -LiteralPath $sandboxRoot -Recurse -Force -ErrorAction SilentlyContinue
        throw "[ERROR] 沙箱宿主启动失败: $resolvedExe"
    }

    $rootPid = [uint32]$proc.Id
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $msgHwnd = [IntPtr]::Zero
    while ($sw.ElapsedMilliseconds -lt $StartupTimeoutMs) {
        if ($proc.HasExited) {
            $exitCode = $proc.ExitCode
            Remove-Item -LiteralPath $sandboxRoot -Recurse -Force -ErrorAction SilentlyContinue
            throw "[ERROR] 沙箱宿主在启动握手阶段提前退出 (PID=$rootPid, ExitCode=$exitCode)"
        }
        $cand = [T3kE2EWin32]::FindMessageWindowForPid($rootPid)
        if ($cand -ne [IntPtr]::Zero -and [T3kE2EWin32]::PingWindowResponsive($cand, 500)) {
            $msgHwnd = $cand
            break
        }
        Start-Sleep -Milliseconds 50
    }

    if ($msgHwnd -eq [IntPtr]::Zero) {
        try { $proc.Kill($true) } catch {}
        try { [void]$proc.WaitForExit(3000) } catch {}
        Remove-Item -LiteralPath $sandboxRoot -Recurse -Force -ErrorAction SilentlyContinue
        throw "[ERROR] 等待沙箱宿主 Tools3000_MessageWindow 响应超时 (${StartupTimeoutMs}ms, PID=$rootPid)"
    }

    $session = [pscustomobject]@{
        ExePath          = $resolvedExe
        BinDir           = $binDir
        ProjectRoot      = $repoRoot
        Process          = $proc
        RootPid          = $rootPid
        MessageHwnd      = $msgHwnd
        SandboxRoot      = $sandboxRoot
        LocalAppData     = $localAppData
        RoamingAppData   = $roamingAppData
        DataDir          = $dataDir
        ConfigPath       = $configPath
        LogDir           = $logDir
        LogFile          = $logFile
        Namespace        = $Namespace
        RecordingsDir    = $recordingsDir
        ScreenshotsDir   = $screenshotsDir
        SessionName      = $SessionName
        Profile          = $effectiveProfile
        AllocatedHotkeys = $profileSpec.AllocatedHotkeys
        HotkeyIdCache    = @{}
        EnvOverrides     = $mergedEnv
        OrigCursorPos          = $origCursor
        LastResetBarrierReason = ""
        State                  = @{}
    }

    # 等待所有 Profile 预分配的全局热键在日志中完成注册，避免首个 spec 抢跑
    if ($profileSpec.AllocatedHotkeys.Count -gt 0) {
        $hkDeadline = [System.Diagnostics.Stopwatch]::StartNew()
        while ($hkDeadline.ElapsedMilliseconds -lt 6000) {
            if ($proc.HasExited) {
                Stop-T3kSandboxHost -Session $session
                throw "[ERROR] 沙箱宿主在等待热键注册阶段异常退出 (PID=$rootPid)"
            }
            $allReady = $true
            foreach ($hkName in $profileSpec.AllocatedHotkeys.Keys) {
                $id = Get-T3kHotkeyIdByLogName -Session $session -HotkeyName $hkName -TimeoutMs 0 -NoThrow
                if ($id -lt 0) { $allReady = $false; break }
            }
            if ($allReady) { break }
            Start-Sleep -Milliseconds 60
        }
    }

    Write-Host ("[INFO] [Harness/{0}] 沙箱宿主已就绪 (PID={1}, Profile={2}, Boot={3}ms)" -f $SessionName, $rootPid, $effectiveProfile, [int]$sw.ElapsedMilliseconds) -ForegroundColor Gray
    return $session
}

function Stop-T3kSandboxHost {
    <#
    .SYNOPSIS
        优雅关闭沙箱宿主（兜底恢复光标与杀进程树）并清理临时沙箱目录。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [switch]$KeepSandboxDir
    )
    if ($null -eq $Session) { return }

    try { [T3kE2EWin32]::ReleaseStuckModifiers() } catch {}
    try { [void][T3kE2EWin32]::EnsureSystemCursorVisible() } catch {}
    try {
        if ($Session.OrigCursorPos) {
            [void][T3kE2EWin32]::SetCursorPos($Session.OrigCursorPos.X, $Session.OrigCursorPos.Y)
        }
    } catch {}

    $rootPid = [uint32]$Session.RootPid
    $knownDescendants = New-Object 'System.Collections.Generic.HashSet[uint32]'
    try {
        foreach ($dp in [T3kE2EWin32]::GetDescendantPids($rootPid)) { [void]$knownDescendants.Add($dp) }
    } catch {}

    $proc = $Session.Process
    if ($proc -and -not $proc.HasExited) {
        try {
            $msgHwnd = $Session.MessageHwnd
            if ($msgHwnd -eq [IntPtr]::Zero -or -not [T3kE2EWin32]::IsWindow($msgHwnd)) {
                $msgHwnd = [T3kE2EWin32]::FindMessageWindowForPid($rootPid)
            }
            if ($msgHwnd -ne [IntPtr]::Zero) {
                [void][T3kE2EWin32]::PostMessageW($msgHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
                [void]$proc.WaitForExit(3500)
            }
        } catch {}

        try {
            foreach ($dp in [T3kE2EWin32]::GetDescendantPids($rootPid)) { [void]$knownDescendants.Add($dp) }
        } catch {}

        if (-not $proc.HasExited) {
            try { $proc.Kill($true) } catch {
                try { $proc.Kill() } catch {}
            }
            try { [void]$proc.WaitForExit(3000) } catch {}
        }
    }

    # 等待并清扫所有已登记的子孙进程（例如异步退出的 Tools3000_GpuiHost.exe / --worker=*），杜绝孤儿残留
    if ($knownDescendants.Count -gt 0) {
        $waitChildSw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($waitChildSw.ElapsedMilliseconds -lt 1500) {
            $anyAlive = $false
            foreach ($cpid in $knownDescendants) {
                $cp = Get-Process -Id ([int]$cpid) -ErrorAction SilentlyContinue
                if ($cp -and -not $cp.HasExited) { $anyAlive = $true; break }
            }
            if (-not $anyAlive) { break }
            Start-Sleep -Milliseconds 50
        }
        foreach ($cpid in $knownDescendants) {
            $cp = Get-Process -Id ([int]$cpid) -ErrorAction SilentlyContinue
            if ($cp -and -not $cp.HasExited) {
                try { $cp.Kill($true) } catch { try { $cp.Kill() } catch {} }
                try { [void]$cp.WaitForExit(1500) } catch {}
            }
        }
    }

    if (-not $KeepSandboxDir -and -not [string]::IsNullOrWhiteSpace($Session.SandboxRoot) -and (Test-Path -LiteralPath $Session.SandboxRoot)) {
        for ($retry = 0; $retry -lt 5; $retry++) {
            try {
                Remove-Item -LiteralPath $Session.SandboxRoot -Recurse -Force -ErrorAction Stop
                break
            } catch {
                Start-Sleep -Milliseconds 120
            }
        }
    }
}

function Invoke-T3kResetBarrier {
    <#
    .SYNOPSIS
        高速 (<100ms 常规路径) 会话内重置屏障：关闭瞬态窗口、退场可见常驻浮层、
        释放卡键、兜底恢复系统光标、清空剪贴板并验活宿主进程。
        返回 $true 表示会话洁净可复用，$false 表示需要熔断重启宿主。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [int]$WindowCloseTimeoutMs = 1500
    )

    $Session.LastResetBarrierReason = ""
    if (-not (Test-T3kHostHealthy -Session $Session -TimeoutMs 1000)) {
        $exited = $false
        try { $exited = $Session.Process.HasExited } catch {}
        $Session.LastResetBarrierReason = "host_unhealthy_before_barrier (hasExited=$exited)"
        return $false
    }

    $targetPid = [uint32]$Session.RootPid

    # 1. 先检查并退场处于可见状态的常驻复用浮层（如 SpotlightOverlay / ScreenAnnotatorOverlay）
    $hadPersistentEscOverlay = $false
    foreach ($cls in $script:T3kPersistentEscDismissClasses) {
        $vis = [T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $true)
        if ($vis.Length -gt 0) {
            $hadPersistentEscOverlay = $true
            break
        }
    }
    if ($hadPersistentEscOverlay) {
        [T3kE2EWin32]::TapVirtualKey(0x1B, $Session.MessageHwnd) # VK_ESCAPE
    }

    # 2. 对所有仍存活的瞬态窗口及可见的 SW_HIDE 单例窗广播 WM_CLOSE
    $hadTransient = $false
    foreach ($cls in $script:T3kTransientClosableClasses) {
        $hwnds = [T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $false)
        foreach ($h in $hwnds) {
            if ([T3kE2EWin32]::IsWindow($h)) {
                $hadTransient = $true
                [void][T3kE2EWin32]::PostMessageW($h, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            }
        }
    }
    $hadPersistentCloseHide = $false
    foreach ($cls in $script:T3kPersistentCloseHideClasses) {
        $vis = [T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $true)
        foreach ($h in $vis) {
            if ([T3kE2EWin32]::IsWindow($h)) {
                $hadPersistentCloseHide = $true
                [void][T3kE2EWin32]::PostMessageW($h, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            }
        }
    }

    # 3. 轮询等待瞬态窗口全部销毁且常驻浮层/单例窗隐藏（无窗口时 0ms 零等待直通）
    $cleanWindows = $true
    if ($hadTransient -or $hadPersistentEscOverlay -or $hadPersistentCloseHide) {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw.ElapsedMilliseconds -lt $WindowCloseTimeoutMs) {
            $anyLeft = $false
            foreach ($cls in $script:T3kTransientClosableClasses) {
                $rem = [T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $false)
                if ($rem.Length -gt 0) {
                    $anyLeft = $true
                    break
                }
            }
            if (-not $anyLeft) {
                foreach ($cls in $script:T3kPersistentEscDismissClasses) {
                    $remVis = [T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $true)
                    if ($remVis.Length -gt 0) {
                        $anyLeft = $true
                        break
                    }
                }
            }
            if (-not $anyLeft) {
                foreach ($cls in $script:T3kPersistentCloseHideClasses) {
                    $remVis = [T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $true)
                    if ($remVis.Length -gt 0) {
                        $anyLeft = $true
                        break
                    }
                }
            }
            if (-not $anyLeft) { break }
            Start-Sleep -Milliseconds 25
        }

        foreach ($cls in $script:T3kTransientClosableClasses) {
            if (([T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $false)).Length -gt 0) {
                $cleanWindows = $false
                $Session.LastResetBarrierReason = "lingering_transient_window=$cls"
                Write-Host "[WARN] [ResetBarrier] 瞬态窗口 $cls 未能在 ${WindowCloseTimeoutMs}ms 内关闭，触发宿主熔断重建。" -ForegroundColor Yellow
                break
            }
        }
        if ($cleanWindows) {
            foreach ($cls in $script:T3kPersistentEscDismissClasses) {
                if (([T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $true)).Length -gt 0) {
                    $cleanWindows = $false
                    $Session.LastResetBarrierReason = "lingering_persistent_overlay=$cls"
                    Write-Host "[WARN] [ResetBarrier] 常驻浮层 $cls 未能在 ${WindowCloseTimeoutMs}ms 内退场，触发宿主熔断重建。" -ForegroundColor Yellow
                    break
                }
            }
        }
        if ($cleanWindows) {
            foreach ($cls in $script:T3kPersistentCloseHideClasses) {
                if (([T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $true)).Length -gt 0) {
                    $cleanWindows = $false
                    $Session.LastResetBarrierReason = "lingering_visible_singleton=$cls"
                    Write-Host "[WARN] [ResetBarrier] 常驻单例窗 $cls 未能在 ${WindowCloseTimeoutMs}ms 内隐藏，触发宿主熔断重建。" -ForegroundColor Yellow
                    break
                }
            }
        }
    }

    # 若 GPUI 常驻窗体仍可见，逐一温和发送 WM_CLOSE 隐藏，防止跨 Spec 遮挡
    if ($cleanWindows) {
        foreach ($titleKey in @(
            "Tools3000_ClipboardUi",
            "Tools3000 设置中心",
            "Tools3000 To Do",
            "Tools3000 翻译",
            "Tools3000 超级面板",
            "Tools3000 托盘菜单"
        )) {
            $gh = [T3kE2EWin32]::FindWindowByTitleContainsForPid($titleKey, $targetPid, $true)
            if ($gh -ne [IntPtr]::Zero) {
                [void][T3kE2EWin32]::PostMessageW($gh, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
                Start-Sleep -Milliseconds 60
            }
        }
    }

    # 若按键回显浮层正在淡出，等待其自然隐藏避免污染下一个用例（无可见则 0ms 跳过）
    if ($cleanWindows) {
        foreach ($cls in $script:T3kPersistentAutoFadeClasses) {
            if (([T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $true)).Length -gt 0) {
                $fadeSw = [System.Diagnostics.Stopwatch]::StartNew()
                while ($fadeSw.ElapsedMilliseconds -lt 2800) {
                    if (([T3kE2EWin32]::FindAllWindowsByClassForPid($cls, $targetPid, $true)).Length -eq 0) { break }
                    Start-Sleep -Milliseconds 40
                }
            }
        }
    }

    # 4. 释放潜在卡住的修饰键、确保系统硬件光标可见、安全清空剪贴板、复位 State
    [T3kE2EWin32]::ReleaseStuckModifiers()
    $cursorVisible = [T3kE2EWin32]::EnsureSystemCursorVisible()
    [void][T3kE2EWin32]::ClearClipboardSafe(5)
    $Session.State.Clear()

    if (-not $cursorVisible) {
        $Session.LastResetBarrierReason = "system_cursor_hidden"
        Write-Host "[WARN] [ResetBarrier] 系统硬件光标仍处于隐藏状态，触发宿主熔断重建。" -ForegroundColor Yellow
        return $false
    }

    if (-not $cleanWindows) { return $false }
    $healthyAfter = Test-T3kHostHealthy -Session $Session -TimeoutMs 1000
    if (-not $healthyAfter) {
        $Session.LastResetBarrierReason = "host_unhealthy_after_barrier"
    }
    return $healthyAfter
}

function Update-T3kSessionConfig {
    <#
    .SYNOPSIS
        将配置补丁深合并写入沙箱 config.json (UTF-8 无 BOM)；按需支持 -RestartHost 完整冷重载。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [Parameter(Mandatory = $true)][hashtable]$Patch,
        [switch]$RestartHost
    )

    $existing = @{}
    if (Test-Path -LiteralPath $Session.ConfigPath) {
        $raw = [System.IO.File]::ReadAllText($Session.ConfigPath, [System.Text.Encoding]::UTF8)
        if (-not [string]::IsNullOrWhiteSpace($raw)) {
            $parsed = $raw | ConvertFrom-Json
            $existing = ConvertTo-T3kDeepHashtable -InputObject $parsed
        }
    }

    $merged = Merge-T3kHashtable -Base $existing -Patch $Patch
    $jsonOut = $merged | ConvertTo-Json -Depth 8
    [System.IO.File]::WriteAllText($Session.ConfigPath, $jsonOut, [System.Text.UTF8Encoding]::new($false))

    if ($RestartHost) {
        Stop-T3kSandboxHost -Session $Session -KeepSandboxDir

        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $Session.ExePath
        $psi.WorkingDirectory = $Session.BinDir
        $psi.UseShellExecute = $false
        $ns = if ($Session.Namespace) { [string]$Session.Namespace } else { "Tools3000RustE2E" }
        $psi.Arguments = "--silent --no-elevate --force-portable-search-service --lifecycle-test-instance --namespace $ns"
        $psi.EnvironmentVariables["LOCALAPPDATA"] = $Session.LocalAppData
        $psi.EnvironmentVariables["APPDATA"] = $Session.RoamingAppData
        $psi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $ns
        $psi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
        $psi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $Session.ProjectRoot
        $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $Session.DataDir
        $psi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $Session.DataDir
        $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_SKIP_AUTOSTART"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
        foreach ($ek in $Session.EnvOverrides.Keys) {
            $psi.EnvironmentVariables[$ek] = [string]$Session.EnvOverrides[$ek]
        }

        $proc = [System.Diagnostics.Process]::Start($psi)
        if ($null -eq $proc -or $proc.HasExited) {
            throw "[ERROR] Update-T3kSessionConfig -RestartHost 启动失败。"
        }
        $Session.Process = $proc
        $Session.RootPid = [uint32]$proc.Id
        $Session.MessageHwnd = [IntPtr]::Zero
        $Session.HotkeyIdCache.Clear()

        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw.ElapsedMilliseconds -lt 10000) {
            if ($proc.HasExited) {
                throw "[ERROR] 重启宿主在握手阶段异常退出 (ExitCode=$($proc.ExitCode))"
            }
            $cand = [T3kE2EWin32]::FindMessageWindowForPid([uint32]$proc.Id)
            if ($cand -ne [IntPtr]::Zero -and [T3kE2EWin32]::PingWindowResponsive($cand, 500)) {
                $Session.MessageHwnd = $cand
                break
            }
            Start-Sleep -Milliseconds 50
        }
        if ($Session.MessageHwnd -eq [IntPtr]::Zero) {
            throw "[ERROR] Update-T3kSessionConfig -RestartHost 等待消息窗口超时。"
        }
    }
}

function Find-T3kWindowsByClass {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [Parameter(Mandatory = $true)][string]$ClassName,
        [bool]$RequireVisible = $true
    )
    return @([T3kE2EWin32]::FindAllWindowsByClassForPid($ClassName, [uint32]$Session.RootPid, $RequireVisible))
}

function Wait-T3kWindow {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [Parameter(Mandatory = $true)][string]$ClassName,
        [int]$TimeoutMs = 4500,
        [bool]$RequireVisible = $true,
        [int]$PollIntervalMs = 35
    )
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $targetPid = [uint32]$Session.RootPid
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [T3kE2EWin32]::FindWindowByClassForPid($ClassName, $targetPid, $RequireVisible)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds $PollIntervalMs
    }
    return [IntPtr]::Zero
}

function Wait-T3kWindowGone {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [Parameter(Mandatory = $true)][string]$ClassName,
        [int]$TimeoutMs = 4000,
        [bool]$RequireVisible = $true,
        [int]$PollIntervalMs = 35
    )
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $targetPid = [uint32]$Session.RootPid
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [T3kE2EWin32]::FindWindowByClassForPid($ClassName, $targetPid, $RequireVisible)
        if ($h -eq [IntPtr]::Zero) { return $true }
        Start-Sleep -Milliseconds $PollIntervalMs
    }
    return $false
}

function Get-T3kHotkeyIdByLogName {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [Parameter(Mandatory = $true)][string]$HotkeyName,
        [int]$TimeoutMs = 6000,
        [switch]$NoThrow
    )

    if ($Session.HotkeyIdCache.ContainsKey($HotkeyName)) {
        return [int]$Session.HotkeyIdCache[$HotkeyName]
    }

    $escaped = [regex]::Escape($HotkeyName)
    $pattern = "name=$escaped,\s*def=.*\bid=(\d+)"
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    do {
        $txt = Read-T3kLogText -Session $Session
        $matches = [regex]::Matches($txt, $pattern)
        if ($matches.Count -gt 0) {
            $id = [int]$matches[$matches.Count - 1].Groups[1].Value
            $Session.HotkeyIdCache[$HotkeyName] = $id
            return $id
        }
        if ($TimeoutMs -le 0) { break }
        Start-Sleep -Milliseconds 80
    } while ($sw.ElapsedMilliseconds -lt $TimeoutMs)

    if ($NoThrow) { return -1 }
    throw "[ERROR] 未在会话日志中找到热键 '$HotkeyName' 的注册 ID (Timeout=${TimeoutMs}ms)。"
}

function Invoke-T3kHotkeyByLogName {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [Parameter(Mandatory = $true)][string]$HotkeyName,
        [int]$TimeoutMs = 6000
    )
    $hkId = Get-T3kHotkeyIdByLogName -Session $Session -HotkeyName $HotkeyName -TimeoutMs $TimeoutMs
    if ($Session.MessageHwnd -eq [IntPtr]::Zero -or -not [T3kE2EWin32]::IsWindow($Session.MessageHwnd)) {
        $Session.MessageHwnd = [T3kE2EWin32]::FindMessageWindowForPid([uint32]$Session.RootPid)
    }
    if ($Session.MessageHwnd -eq [IntPtr]::Zero) {
        throw "[ERROR] 宿主 Tools3000_MessageWindow 无效，无法触发热键 '$HotkeyName'。"
    }
    [void][T3kE2EWin32]::PostMessageW($Session.MessageHwnd, [T3kE2EWin32]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
    return $hkId
}

function Send-T3kKeyChord {
    [CmdletBinding()]
    param(
        [uint16[]]$Modifiers = @(),
        [Parameter(Mandatory = $true)][uint16]$Key,
        [psobject]$Session = $null
    )
    $fallback = if ($Session -and $Session.MessageHwnd) { $Session.MessageHwnd } else { [IntPtr]::Zero }
    if ($Modifiers.Count -eq 0) {
        [T3kE2EWin32]::TapVirtualKey($Key, $fallback)
    } else {
        [T3kE2EWin32]::SendKeyChord($Modifiers, $Key, $fallback)
    }
}

function Send-T3kMouseDrag {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][IntPtr]$Hwnd,
        [Parameter(Mandatory = $true)][int]$X1,
        [Parameter(Mandatory = $true)][int]$Y1,
        [Parameter(Mandatory = $true)][int]$X2,
        [Parameter(Mandatory = $true)][int]$Y2,
        [int]$Steps = 10
    )
    [T3kE2EWin32]::DragClientMouse($Hwnd, $X1, $Y1, $X2, $Y2, $Steps)
}

function Set-T3kClipboardBitmap {
    <#
    .SYNOPSIS
        生成指定像素尺寸的真实位图并安全写入 Windows 系统剪贴板（带重试防瞬时锁争抢）。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][int]$Width,
        [Parameter(Mandatory = $true)][int]$Height,
        [int]$Retries = 6
    )

    $bmp = New-Object System.Drawing.Bitmap($Width, $Height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $g.Clear([System.Drawing.Color]::FromArgb(255, 24, 34, 52))
            $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(255, 59, 130, 246), 8)
            try {
                $g.DrawRectangle($pen, 16, 16, $Width - 32, $Height - 32)
                $g.DrawLine($pen, 0, 0, $Width, $Height)
            } finally {
                $pen.Dispose()
            }
        } finally {
            $g.Dispose()
        }

        $written = $false
        for ($attempt = 1; $attempt -le $Retries; $attempt++) {
            try {
                [System.Windows.Forms.Clipboard]::SetImage($bmp)
                $written = $true
                break
            } catch {
                Start-Sleep -Milliseconds 60
            }
        }
        if (-not $written) {
            throw "[ERROR] 无法向系统剪贴板写入 ${Width}x${Height} 测试位图（剪贴板可能被外部进程持续锁定）。"
        }
    } finally {
        $bmp.Dispose()
    }
}

function Get-T3kArtifactsDir {
    [CmdletBinding()]
    param(
        [psobject]$Session = $null,
        [string]$SubDir = "r7"
    )
    $root = if ($Session -and $Session.ProjectRoot) { [string]$Session.ProjectRoot } else { Resolve-T3kProjectRoot }
    $dir = Join-Path $root (Join-Path ".sandbox\e2e_artifacts" $SubDir)
    if (-not (Test-Path -LiteralPath $dir)) {
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
    }
    return $dir
}

function Save-T3kScreenRegionScreenshot {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][int]$Left,
        [Parameter(Mandatory = $true)][int]$Top,
        [Parameter(Mandatory = $true)][int]$Width,
        [Parameter(Mandatory = $true)][int]$Height,
        [Parameter(Mandatory = $true)][string]$OutPngPath
    )
    $safeW = [Math]::Max(1, $Width)
    $safeH = [Math]::Max(1, $Height)
    $parent = Split-Path -Parent $OutPngPath
    if (-not [string]::IsNullOrWhiteSpace($parent) -and -not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $bmp = New-Object System.Drawing.Bitmap($safeW, $safeH, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $g.CopyFromScreen($Left, $Top, 0, 0, (New-Object System.Drawing.Size($safeW, $safeH)))
        } finally {
            $g.Dispose()
        }
        $bmp.Save($OutPngPath, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $bmp.Dispose()
    }
    return $OutPngPath
}

function Save-T3kWindowScreenshot {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][IntPtr]$Hwnd,
        [Parameter(Mandatory = $true)][string]$OutPngPath
    )
    $rc = New-Object T3kE2EWin32+RECT
    Assert-T3kCondition -Condition ([T3kE2EWin32]::GetWindowRect($Hwnd, [ref]$rc)) -Message "Save-T3kWindowScreenshot: GetWindowRect 失败"
    $w = $rc.Right - $rc.Left
    $h = $rc.Bottom - $rc.Top
    return Save-T3kScreenRegionScreenshot -Left $rc.Left -Top $rc.Top -Width $w -Height $h -OutPngPath $OutPngPath
}

function Test-T3kPngHasLargeBlackRectangle {
    <#
    .SYNOPSIS
        检测 PNG 图像中是否含有连续纯黑矩形块（防止 R4 Keycast 1804x376 纯黑框回退）。
        返回 @{ HasBlackBox=$bool; BlackFraction=$double; SampleCount=$int }
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][string]$PngPath,
        [double]$MaxAllowedBlackFraction = 0.72
    )
    $bmp = [System.Drawing.Bitmap]::new($PngPath)
    try {
        $total = 0
        $black = 0
        $stepX = [Math]::Max(1, [int]($bmp.Width / 64))
        $stepY = [Math]::Max(1, [int]($bmp.Height / 32))
        for ($y = 0; $y -lt $bmp.Height; $y += $stepY) {
            for ($x = 0; $x -lt $bmp.Width; $x += $stepX) {
                $c = $bmp.GetPixel($x, $y)
                $total++
                if ($c.R -le 4 -and $c.G -le 4 -and $c.B -le 4) { $black++ }
            }
        }
        $frac = if ($total -gt 0) { [double]$black / [double]$total } else { 0.0 }
        return [pscustomobject]@{
            HasBlackBox   = ($frac -gt $MaxAllowedBlackFraction)
            BlackFraction = [Math]::Round($frac, 4)
            SampleCount   = $total
            Width         = $bmp.Width
            Height        = $bmp.Height
        }
    } finally {
        $bmp.Dispose()
    }
}

function Get-T3kWindowDisplayAffinity {
    [CmdletBinding()]
    param([Parameter(Mandatory = $true)][IntPtr]$Hwnd)
    [uint32]$aff = 999
    $ok = [T3kE2EWin32]::GetWindowDisplayAffinity($Hwnd, [ref]$aff)
    if (-not $ok) { return -1 }
    return [int]$aff
}

function Get-T3kProcessTreeMemoryMb {
    [CmdletBinding()]
    param([Parameter(Mandatory = $true)][psobject]$Session)
    $rootPid = [uint32]$Session.RootPid
    $tree = [T3kE2EWin32]::GetProcessTreeSet($rootPid)
    $totalPriv = 0.0
    $totalWs = 0.0
    $details = @{}
    foreach ($p in $tree) {
        $mem = [T3kE2EWin32]::GetProcessMemoryMb($p)
        if ($mem[0] -ge 0) {
            $totalPriv += $mem[0]
            $totalWs += $mem[1]
            $procName = try { (Get-Process -Id ([int]$p) -ErrorAction SilentlyContinue).ProcessName } catch { "pid_$p" }
            $details["${procName}_${p}"] = [pscustomobject]@{ PrivateMB = $mem[0]; WorkingSetMB = $mem[1] }
        }
    }
    return [pscustomobject]@{
        TotalPrivateMB    = [Math]::Round($totalPriv, 2)
        TotalWorkingSetMB = [Math]::Round($totalWs, 2)
        Processes         = $details
    }
}

function Wait-T3kWindowByTitleContains {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [Parameter(Mandatory = $true)][string]$TitleSubstring,
        [int]$TimeoutMs = 5000,
        [bool]$RequireVisible = $true,
        [int]$PollIntervalMs = 40
    )
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $targetPid = [uint32]$Session.RootPid
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $h = [T3kE2EWin32]::FindWindowByTitleContainsForPid($TitleSubstring, $targetPid, $RequireVisible)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds $PollIntervalMs
    }
    return [IntPtr]::Zero
}

function Invoke-T3kActivateAction {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][psobject]$Session,
        [Parameter(Mandatory = $true)][int]$ActionCode
    )
    if ($Session.MessageHwnd -eq [IntPtr]::Zero -or -not [T3kE2EWin32]::IsWindow($Session.MessageHwnd)) {
        $Session.MessageHwnd = [T3kE2EWin32]::FindMessageWindowForPid([uint32]$Session.RootPid)
    }
    Assert-T3kCondition -Condition ($Session.MessageHwnd -ne [IntPtr]::Zero) -Message "Tools3000_MessageWindow 无效"
    [void][T3kE2EWin32]::PostMessageW($Session.MessageHwnd, [T3kE2EWin32]::WM_TOOLS3000_ACTIVATE, [IntPtr]$ActionCode, [IntPtr]::Zero)
}

function Measure-T3kPngRegionDiff {
    <#
    .SYNOPSIS
        计算两张同尺寸 PNG 图像在指定区域内的像素差异计数与差异占比（用于断言实时绘制预览/弹窗展开/撤销重做生效）。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][string]$PngPathA,
        [Parameter(Mandatory = $true)][string]$PngPathB,
        [int]$X = 0,
        [int]$Y = 0,
        [int]$Width = -1,
        [int]$Height = -1,
        [int]$ChannelThreshold = 20,
        [int]$Stride = 2
    )
    $bmpA = [System.Drawing.Bitmap]::new($PngPathA)
    $bmpB = [System.Drawing.Bitmap]::new($PngPathB)
    try {
        $maxW = [Math]::Min($bmpA.Width, $bmpB.Width)
        $maxH = [Math]::Min($bmpA.Height, $bmpB.Height)
        $x0 = [Math]::Max(0, [Math]::Min($X, $maxW - 1))
        $y0 = [Math]::Max(0, [Math]::Min($Y, $maxH - 1))
        $x1 = if ($Width -gt 0) { [Math]::Min($maxW, $x0 + $Width) } else { $maxW }
        $y1 = if ($Height -gt 0) { [Math]::Min($maxH, $y0 + $Height) } else { $maxH }
        $step = [Math]::Max(1, $Stride)
        $diff = 0
        $total = 0
        for ($py = $y0; $py -lt $y1; $py += $step) {
            for ($px = $x0; $px -lt $x1; $px += $step) {
                $ca = $bmpA.GetPixel($px, $py)
                $cb = $bmpB.GetPixel($px, $py)
                $total++
                if ([Math]::Abs([int]$ca.R - [int]$cb.R) -ge $ChannelThreshold -or
                    [Math]::Abs([int]$ca.G - [int]$cb.G) -ge $ChannelThreshold -or
                    [Math]::Abs([int]$ca.B - [int]$cb.B) -ge $ChannelThreshold) {
                    $diff++
                }
            }
        }
        $ratio = if ($total -gt 0) { [Math]::Round([double]$diff / [double]$total, 5) } else { 0.0 }
        return [pscustomobject]@{
            DiffPixels   = $diff
            SampledCount = $total
            DiffRatio    = $ratio
        }
    } finally {
        $bmpA.Dispose()
        $bmpB.Dispose()
    }
}

function Get-T3kRepoSandboxProcessCount {
    <#
    .SYNOPSIS
        只读统计当前位于本仓库目录树下的 Tools3000 沙箱进程数（绝不触碰宿主机进程）。
    #>
    [CmdletBinding()]
    param([string]$ProjectRoot = "")
    $root = Resolve-T3kProjectRoot -HintPath $ProjectRoot
    $normRoot = $root.Replace('/', '\').TrimEnd('\') + '\'
    $procs = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'Tools3000%' OR Name = 'tools3000-cli.exe'" -ErrorAction SilentlyContinue | Where-Object {
        $ep = [string]$_.ExecutablePath
        (-not [string]::IsNullOrWhiteSpace($ep)) -and $ep.Replace('/', '\').StartsWith($normRoot, [System.StringComparison]::OrdinalIgnoreCase)
    })
    return $procs.Count
}

function Stop-T3kRepoSandboxProcessesOnly {
    <#
    .SYNOPSIS
        严格按 ExecutablePath 前缀仅终止位于本仓库目录树下的沙箱进程，
        绝对禁止触碰宿主机 C:\Program Files\Tools3000\ 或平行 c:\repo\Tools3000 进程！
    #>
    [CmdletBinding()]
    param([string]$ProjectRoot = "")
    $root = Resolve-T3kProjectRoot -HintPath $ProjectRoot
    $normRoot = $root.Replace('/', '\').TrimEnd('\') + '\'
    $procs = Get-CimInstance Win32_Process -Filter "Name LIKE 'Tools3000%' OR Name = 'tools3000-cli.exe'" -ErrorAction SilentlyContinue
    if (-not $procs) { return 0 }
    $killed = 0
    foreach ($p in $procs) {
        $ep = [string]$p.ExecutablePath
        if (-not [string]::IsNullOrWhiteSpace($ep) -and $ep.Replace('/', '\').StartsWith($normRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
            try {
                Stop-Process -Id ([int]$p.ProcessId) -Force -ErrorAction Stop
                $killed++
            } catch {}
        }
    }
    return $killed
}

function Assert-T3kCondition {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][bool]$Condition,
        [Parameter(Mandatory = $true)][string]$Message
    )
    if (-not $Condition) {
        throw "[FAIL] $Message"
    }
}

Export-ModuleMember -Function @(
    'Get-T3kFreeHotkey',
    'New-T3kE2ESessionProfileConfig',
    'Start-T3kSandboxHost',
    'Stop-T3kSandboxHost',
    'Test-T3kHostHealthy',
    'Invoke-T3kResetBarrier',
    'Update-T3kSessionConfig',
    'Read-T3kLogText',
    'Find-T3kWindowsByClass',
    'Wait-T3kWindow',
    'Wait-T3kWindowGone',
    'Wait-T3kWindowByTitleContains',
    'Get-T3kHotkeyIdByLogName',
    'Invoke-T3kHotkeyByLogName',
    'Invoke-T3kActivateAction',
    'Send-T3kKeyChord',
    'Send-T3kMouseDrag',
    'Set-T3kClipboardBitmap',
    'Get-T3kArtifactsDir',
    'Save-T3kScreenRegionScreenshot',
    'Save-T3kWindowScreenshot',
    'Test-T3kPngHasLargeBlackRectangle',
    'Get-T3kWindowDisplayAffinity',
    'Get-T3kProcessTreeMemoryMb',
    'Measure-T3kPngRegionDiff',
    'Get-T3kRepoSandboxProcessCount',
    'Stop-T3kRepoSandboxProcessesOnly',
    'Assert-T3kCondition'
)
