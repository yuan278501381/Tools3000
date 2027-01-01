# -----------------------------------------------------------------------------
# test_v1_7_14_e2e.ps1 — v1.7.14 全新领域能力实机桌面 E2E 门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: v1-7-14-everything-hotcorner-pin-workflow-viewer
# @t3k-e2e-tier: release
# @t3k-e2e-order: 48
# @t3k-e2e-depends: t3k-app, t3k-service, tools3000_gpui_host, t3k-overlay-host, tools3000_picasa_viewer, t3k-search, t3k-gesture, t3k-capture-pin, t3k-actions, t3k-translate, t3k-update
# @t3k-e2e-paths: crates/t3k-search, crates/t3k-service, crates/t3k-gesture, crates/t3k-capture-pin, crates/t3k-actions, crates/t3k-translate, crates/t3k-update, crates/t3k-overlay-host, src/ui_gpui/gpui_host/src/window_placement.rs, src/viewer/src/print.rs, scripts/test_v1_7_14_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 实机验证 #416 触发角清空冷重启不复活、#418 Directory Opus Everything 1.4 IPC 兼容桥 (WM_USER 零唤醒 + WM_COPYDATA 查询)、独立翻译窗居中记忆、动作流 2.0 新积木与 #417 无边框贴图 B 键速切、#414 Picasa 看图器与设置中心渲染
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 v1.7.14 全新领域能力 实机桌面 E2E 门禁 " -ForegroundColor Cyan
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
$ExeDir = Split-Path -Parent $ExePath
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
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class V1714E2E {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X, Y; }

    [StructLayout(LayoutKind.Sequential)]
    public struct COPYDATASTRUCT {
        public IntPtr dwData;
        public uint cbData;
        public IntPtr lpData;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MSG {
        public IntPtr hwnd;
        public uint message;
        public IntPtr wParam;
        public IntPtr lParam;
        public uint time;
        public POINT pt;
    }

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

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT {
        public ushort wVk;
        public ushort wScan;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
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

    [StructLayout(LayoutKind.Explicit)]
    public struct INPUT {
        [FieldOffset(0)] public int type;
        [FieldOffset(8)] public MOUSEINPUT mi;
        [FieldOffset(8)] public KEYBDINPUT ki;
        [FieldOffset(32)] public long padEnd;
    }

    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT lpPoint);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr SendMessageTimeoutW(IntPtr hWnd, uint Msg, IntPtr wParam, ref COPYDATASTRUCT lParam, uint fuFlags, uint uTimeout, out IntPtr lpdwResult);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int maxCount);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int maxCount);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);
    [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll")] public static extern bool OpenClipboard(IntPtr hWndNewOwner);
    [DllImport("user32.dll")] public static extern bool CloseClipboard();
    [DllImport("user32.dll")] public static extern bool EmptyClipboard();
    [DllImport("user32.dll")] public static extern IntPtr GetClipboardData(uint uFormat);
    [DllImport("user32.dll")] public static extern IntPtr SetClipboardData(uint uFormat, IntPtr hMem);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern ushort RegisterClassExW(ref WNDCLASSEXW lpwcx);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern IntPtr CreateWindowExW(uint dwExStyle, string lpClassName, string lpWindowName, uint dwStyle, int x, int y, int w, int h, IntPtr hParent, IntPtr hMenu, IntPtr hInst, IntPtr lpParam);
    [DllImport("user32.dll")] public static extern bool DestroyWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr DefWindowProcW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool PeekMessageW(out MSG lpMsg, IntPtr hWnd, uint wMin, uint wMax, uint wRemoveMsg);
    [DllImport("user32.dll")] public static extern bool TranslateMessage(ref MSG lpMsg);
    [DllImport("user32.dll")] public static extern IntPtr DispatchMessageW(ref MSG lpMsg);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr GetModuleHandleW(string lpModuleName);
    [DllImport("kernel32.dll")] public static extern IntPtr GlobalAlloc(uint uFlags, UIntPtr dwBytes);
    [DllImport("kernel32.dll")] public static extern IntPtr GlobalLock(IntPtr hMem);
    [DllImport("kernel32.dll")] public static extern bool GlobalUnlock(IntPtr hMem);
    [DllImport("kernel32.dll")] public static extern IntPtr GlobalFree(IntPtr hMem);

    public const uint WM_CLOSE = 0x0010;
    public const uint WM_COPYDATA = 0x004A;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_USER = 0x0400;
    public const uint WM_TOOLS3000_SHOW_SETTINGS = 0x8065; // WM_APP + 101
    public const uint CF_UNICODETEXT = 13;
    public const uint GMEM_MOVEABLE = 0x0002;
    public const uint SMTO_ABORTIFHUNG = 0x0002;
    const uint PM_REMOVE = 0x0001;
    const uint WS_POPUP = 0x80000000u;

    const int INPUT_KEYBOARD = 1;
    const uint KEYEVENTF_KEYUP = 0x0002;

    public static void SendVirtualKey(ushort vk) {
        INPUT[] arr = new INPUT[2];
        arr[0].type = INPUT_KEYBOARD;
        arr[0].ki.wVk = vk;
        arr[0].ki.dwFlags = 0;
        arr[1].type = INPUT_KEYBOARD;
        arr[1].ki.wVk = vk;
        arr[1].ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(2, arr, Marshal.SizeOf(typeof(INPUT)));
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

    public static IntPtr FindWindowByClassForPid(string className, uint targetPid, bool requireVisible) {
        bool isMsgWindow = (className == "Tools3000_MessageWindow");
        var tree = (targetPid == 0 || isMsgWindow) ? null : GetProcessTreeSet(targetPid);
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (requireVisible && !IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (targetPid != 0) {
                if (isMsgWindow ? (pid != targetPid) : (!tree.Contains(pid))) return true;
            }
            StringBuilder cls = new StringBuilder(160);
            GetClassNameW(h, cls, cls.Capacity);
            string actual = cls.ToString();
            if (actual == className ||
                (isMsgWindow && actual.IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0)) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowByTitleExactForPid(string exactTitle, uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (!IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (targetPid != 0 && pid != targetPid) return true;
            StringBuilder ttl = new StringBuilder(256);
            GetWindowTextW(h, ttl, ttl.Capacity);
            if (string.Equals(ttl.ToString(), exactTitle, StringComparison.Ordinal)) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowByTitleContainsForPid(string needle, uint targetPid) {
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
                                if (SetClipboardData(CF_UNICODETEXT, hMem) != IntPtr.Zero) ok = true;
                                else GlobalFree(hMem);
                            } else GlobalFree(hMem);
                        }
                    }
                } finally { CloseClipboard(); }
                if (ok) return true;
            }
            Thread.Sleep(25);
        }
        return false;
    }

    // 真实 Win32 WM_COPYDATA Everything 1.4 QUERY2W 客户端（零 WinForms 依赖，模拟 Directory Opus 13.22）
    private static byte[] s_lastReplyBytes = null;
    private static uint s_expectedReplyId = 0;
    private static readonly WndProcDelegate s_replyWndProc = ReplyWndProc;
    private static bool s_replyClassRegistered = false;
    private const string kReplyClassName = "Tools3000E2EEverythingReplySink";

    private static IntPtr ReplyWndProc(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam) {
        if (msg == WM_COPYDATA && lParam != IntPtr.Zero) {
            var cds = (COPYDATASTRUCT)Marshal.PtrToStructure(lParam, typeof(COPYDATASTRUCT));
            if ((uint)cds.dwData.ToInt64() == s_expectedReplyId && cds.cbData > 0 && cds.lpData != IntPtr.Zero) {
                s_lastReplyBytes = new byte[cds.cbData];
                Marshal.Copy(cds.lpData, s_lastReplyBytes, 0, (int)cds.cbData);
                return new IntPtr(1);
            }
        }
        return DefWindowProcW(hWnd, msg, wParam, lParam);
    }

    public static string[] QueryEverythingIpcV2(IntPtr bridgeHwnd, string searchString, uint searchFlags, uint maxResults, int timeoutMs) {
        const uint kCopyDataQuery2W = 18;
        const uint kReqFileName = 0x00000001u;
        const uint kReqPath = 0x00000002u;
        const uint kReqFullPath = 0x00000004u;
        const uint kSortNameAsc = 1u;
        const uint replyMsgId = 0x54334B01u;

        byte[] captured = null;
        string error = null;

        var th = new Thread(() => {
            IntPtr replyHwnd = IntPtr.Zero;
            IntPtr unmanaged = IntPtr.Zero;
            try {
                IntPtr hInst = GetModuleHandleW(null);
                if (!s_replyClassRegistered) {
                    var wc = new WNDCLASSEXW {
                        cbSize = (uint)Marshal.SizeOf(typeof(WNDCLASSEXW)),
                        lpfnWndProc = Marshal.GetFunctionPointerForDelegate(s_replyWndProc),
                        hInstance = hInst,
                        lpszClassName = kReplyClassName
                    };
                    RegisterClassExW(ref wc);
                    s_replyClassRegistered = true;
                }
                s_lastReplyBytes = null;
                s_expectedReplyId = replyMsgId;
                replyHwnd = CreateWindowExW(0, kReplyClassName, "T3KReplySink", WS_POPUP, 0, 0, 0, 0, IntPtr.Zero, IntPtr.Zero, hInst, IntPtr.Zero);
                if (replyHwnd == IntPtr.Zero) {
                    error = "CreateWindowExW failed err=" + Marshal.GetLastWin32Error();
                    return;
                }
                uint replyHwnd32 = unchecked((uint)replyHwnd.ToInt64());
                byte[] strBytes = Encoding.Unicode.GetBytes(searchString + "\0");
                byte[] payload = new byte[28 + strBytes.Length];
                Buffer.BlockCopy(BitConverter.GetBytes(replyHwnd32), 0, payload, 0, 4);
                Buffer.BlockCopy(BitConverter.GetBytes(replyMsgId), 0, payload, 4, 4);
                Buffer.BlockCopy(BitConverter.GetBytes(searchFlags), 0, payload, 8, 4);
                Buffer.BlockCopy(BitConverter.GetBytes(0u), 0, payload, 12, 4);
                Buffer.BlockCopy(BitConverter.GetBytes(maxResults), 0, payload, 16, 4);
                Buffer.BlockCopy(BitConverter.GetBytes(kReqFileName | kReqPath | kReqFullPath), 0, payload, 20, 4);
                Buffer.BlockCopy(BitConverter.GetBytes(kSortNameAsc), 0, payload, 24, 4);
                Buffer.BlockCopy(strBytes, 0, payload, 28, strBytes.Length);

                unmanaged = Marshal.AllocHGlobal(payload.Length);
                Marshal.Copy(payload, 0, unmanaged, payload.Length);
                var cds = new COPYDATASTRUCT {
                    dwData = new IntPtr(kCopyDataQuery2W),
                    cbData = (uint)payload.Length,
                    lpData = unmanaged
                };
                IntPtr res;
                IntPtr sent = SendMessageTimeoutW(bridgeHwnd, WM_COPYDATA, replyHwnd, ref cds, SMTO_ABORTIFHUNG, (uint)timeoutMs, out res);
                if (sent == IntPtr.Zero) {
                    error = "SendMessageTimeoutW failed err=" + Marshal.GetLastWin32Error();
                    return;
                }
                int waited = 0;
                while (s_lastReplyBytes == null && waited < timeoutMs) {
                    MSG m;
                    while (PeekMessageW(out m, replyHwnd, 0, 0, PM_REMOVE)) {
                        TranslateMessage(ref m);
                        DispatchMessageW(ref m);
                    }
                    if (s_lastReplyBytes != null) break;
                    Thread.Sleep(15);
                    waited += 15;
                }
                captured = s_lastReplyBytes;
            } catch (Exception ex) {
                error = ex.ToString();
            } finally {
                if (unmanaged != IntPtr.Zero) Marshal.FreeHGlobal(unmanaged);
                if (replyHwnd != IntPtr.Zero) DestroyWindow(replyHwnd);
            }
        });
        th.IsBackground = true;
        th.Start();
        th.Join(timeoutMs + 5000);

        if (error != null) throw new InvalidOperationException("Everything IPC query error: " + error);
        if (captured == null || captured.Length < 20) {
            throw new InvalidOperationException("Everything IPC reply timeout or truncated bytes=" + (captured == null ? 0 : captured.Length));
        }

        uint numItems = BitConverter.ToUInt32(captured, 4);
        var list = new List<string>((int)numItems);
        for (uint i = 0; i < numItems; i++) {
            int itemOff = 20 + (int)i * 8;
            if (itemOff + 8 > captured.Length) break;
            int dataOff = (int)BitConverter.ToUInt32(captured, itemOff + 4);
            int cur = dataOff;
            string full = "";
            for (int field = 0; field < 3; field++) {
                if (cur + 4 > captured.Length) break;
                int charLen = (int)BitConverter.ToUInt32(captured, cur);
                cur += 4;
                int byteLen = (charLen + 1) * 2;
                if (cur + byteLen > captured.Length) break;
                string s = Encoding.Unicode.GetString(captured, cur, charLen * 2);
                if (field == 2) full = s;
                cur += byteLen;
            }
            if (!string.IsNullOrEmpty(full)) list.Add(full);
        }
        return list.ToArray();
    }
}
"@

function Set-ClipboardSolidBitmap([int]$Width, [int]$Height, [int]$R, [int]$G, [int]$B) {
    $bmp = [System.Drawing.Bitmap]::new($Width, $Height, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    try {
        $gfx = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $gfx.Clear([System.Drawing.Color]::FromArgb($R, $G, $B))
            $brush = [System.Drawing.SolidBrush]::new([System.Drawing.Color]::FromArgb(245, 245, 245))
            try { $gfx.FillRectangle($brush, 20, 20, [Math]::Max(10, $Width - 40), [Math]::Max(10, $Height - 40)) }
            finally { $brush.Dispose() }
        } finally { $gfx.Dispose() }
        [System.Windows.Forms.Clipboard]::SetImage($bmp)
    } finally { $bmp.Dispose() }
}

function Get-LogTextSafe([string]$Path) {
    $resolved = $Path
    if (-not (Test-Path -LiteralPath $resolved)) {
        $dir = Split-Path -Parent $resolved
        if ($dir -and (Test-Path -LiteralPath $dir)) {
            $fallback = Get-ChildItem -LiteralPath $dir -Filter "*.log" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
            if ($fallback) { $resolved = $fallback.FullName }
        }
    }
    if (-not (Test-Path -LiteralPath $resolved)) { return "" }
    $fs = [System.IO.File]::Open($resolved, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try {
        $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
        return $sr.ReadToEnd()
    } finally { $fs.Dispose() }
}

function Get-FreeHotkeys([int]$Count = 6) {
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
        @{ Text = "Ctrl+Alt+F12";       Mod = 3; Vk = 0x7B }
    )
    $free = @()
    $id = 0x7300
    foreach ($c in $candidates) {
        if ([V1714E2E]::RegisterHotKey([IntPtr]::Zero, $id, [uint32]$c.Mod, [uint32]$c.Vk)) {
            [void][V1714E2E]::UnregisterHotKey([IntPtr]::Zero, $id)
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
            if ($m.Count -gt 0) { return [int]$m[$m.Count - 1].Groups[1].Value }
        }
        Start-Sleep -Milliseconds 100
    }
    throw "[ERROR] 等待热键 '$HotkeyName' 注册超时。"
}

function Invoke-E2EHotkey([System.Diagnostics.Process]$Process, [string]$LogPath, [string]$HotkeyName) {
    $hkId = Get-RegisteredHotkeyId -LogPath $LogPath -HotkeyName $HotkeyName
    $msgHwnd = [V1714E2E]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$Process.Id, $false)
    if ($msgHwnd -eq [IntPtr]::Zero) { throw "[ERROR] 未找到隔离 Tools3000 MessageWindow。" }
    [void][V1714E2E]::PostMessageW($msgHwnd, [V1714E2E]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
}

function Measure-WindowColorDiversity([IntPtr]$Hwnd) {
    $rc = New-Object V1714E2E+RECT
    if (-not [V1714E2E]::GetWindowRect($Hwnd, [ref]$rc)) { return 0 }
    $w = $rc.Right - $rc.Left
    $h = $rc.Bottom - $rc.Top
    if ($w -lt 80 -or $h -lt 80) { return 0 }
    $bmp = [System.Drawing.Bitmap]::new($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $g.CopyFromScreen($rc.Left, $rc.Top, 0, 0, [System.Drawing.Size]::new($w, $h))
        $colors = New-Object 'System.Collections.Generic.HashSet[int]'
        $stepX = [Math]::Max(1, [int]($w / 24))
        $stepY = [Math]::Max(1, [int]($h / 18))
        for ($y = 8; $y -lt ($h - 8); $y += $stepY) {
            for ($x = 8; $x -lt ($w - 8); $x += $stepX) {
                $c = $bmp.GetPixel($x, $y)
                $key = (([int]($c.R / 16)) -shl 8) -bor (([int]($c.G / 16)) -shl 4) -bor ([int]($c.B / 16))
                [void]$colors.Add($key)
            }
        }
        return $colors.Count
    } finally {
        $g.Dispose()
        $bmp.Dispose()
    }
}

function Stop-ChildProcessTree([int]$ParentPid) {
    $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $ParentPid" -ErrorAction SilentlyContinue)
    foreach ($c in $children) {
        Stop-ChildProcessTree -ParentPid ([int]$c.ProcessId)
        try { Stop-Process -Id ([int]$c.ProcessId) -Force -ErrorAction SilentlyContinue } catch {}
    }
}

function Start-IsolatedTools3000([string]$HarnessLocal, [string]$HarnessRoaming, [string]$HarnessData, [string]$PipeToken, [string]$TargetDrive, [string]$EverythingClass) {
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.Arguments = "--no-elevate --lifecycle-test-instance --force-portable-search-service --namespace $Namespace"
    $psi.WorkingDirectory = $ExeDir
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
    $psi.Environment["TOOLS3000_EVERYTHING_IPC_CLASS_OVERRIDE"] = $EverythingClass
    return [System.Diagnostics.Process]::Start($psi)
}

function Stop-IsolatedTools3000([System.Diagnostics.Process]$Proc, [string]$PipeToken) {
    if ($Proc -and -not $Proc.HasExited) {
        $msgHwnd = [V1714E2E]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$Proc.Id, $false)
        if ($msgHwnd -ne [IntPtr]::Zero) {
            [void][V1714E2E]::PostMessageW($msgHwnd, [V1714E2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            $Proc.WaitForExit(6000) | Out-Null
        }
        if (-not $Proc.HasExited) {
            Stop-ChildProcessTree -ParentPid $Proc.Id
            try { $Proc.Kill(); $Proc.WaitForExit(3000) | Out-Null } catch {}
        }
    }
    Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_Service.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -and $_.CommandLine.Contains($PipeToken) } |
        ForEach-Object { try { Stop-Process -Id ([int]$_.ProcessId) -Force -ErrorAction SilentlyContinue } catch {} }
}

function Find-ChildGpuiWindowByTitle([uint32]$ParentPid, [string]$TitleExact, [int]$TimeoutMs = 14000) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $gpuiPids = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_GpuiHost.exe' AND ParentProcessId = $ParentPid" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty ProcessId)
        foreach ($gpid in $gpuiPids) {
            $h = [V1714E2E]::FindVisibleWindowByTitleExactForPid($TitleExact, [uint32]$gpid)
            if ($h -ne [IntPtr]::Zero) { return $h }
        }
        Start-Sleep -Milliseconds 100
    }
    return [IntPtr]::Zero
}

# ── 准备隔离测试沙箱 ──────────────────────────────────────────────────────────
$UniqueTag = "v1714_" + $PID + "_" + ([Guid]::NewGuid().ToString("N").Substring(0, 6))
$PipeToken = [Guid]::NewGuid().ToString("N").ToLowerInvariant()
$EverythingClass = "EVERYTHING_TASKBAR_NOTIFICATION_E2E_$PID"
$HarnessRoot = Join-Path $ProjectRoot "build\v1714-e2e-$PID"
$HarnessLocal = Join-Path $HarnessRoot "LocalAppData"
$HarnessRoaming = Join-Path $HarnessRoot "RoamingAppData"
$HarnessData = Join-Path $HarnessRoot "Tools3000Data"
$HarnessCfgDir = Join-Path $HarnessData "config"
$HarnessLogDir = Join-Path $HarnessData "logs"
$ProbeDir = Join-Path $HarnessRoot "DOpusProbe_$UniqueTag"
$ProbeSubDir = Join-Path $ProbeDir "sub"
$OtherDir = Join-Path $HarnessRoot "OtherDecoy_$UniqueTag"
New-Item -ItemType Directory -Path $HarnessLocal, $HarnessRoaming, $HarnessData, $HarnessCfgDir, $HarnessLogDir, $ProbeDir, $ProbeSubDir, $OtherDir -Force | Out-Null

# 准备 #418 Directory Opus 真实磁盘探针文件
$FileOpenCv = "opencv_core4_${UniqueTag}.dll"
$FileOpenH264 = "openh264_7_${UniqueTag}.dll"
$FileNested = "open_nested_${UniqueTag}.dll"
$FileDecoy = "open_decoy_${UniqueTag}.dll"
[System.IO.File]::WriteAllText((Join-Path $ProbeDir $FileOpenCv), "probe-cv", [System.Text.UTF8Encoding]::new($false))
[System.IO.File]::WriteAllText((Join-Path $ProbeDir $FileOpenH264), "probe-h264", [System.Text.UTF8Encoding]::new($false))
[System.IO.File]::WriteAllText((Join-Path $ProbeSubDir $FileNested), "probe-nested", [System.Text.UTF8Encoding]::new($false))
[System.IO.File]::WriteAllText((Join-Path $OtherDir $FileDecoy), "probe-decoy", [System.Text.UTF8Encoding]::new($false))

# 准备 #414 Picasa 看图器测试 PNG
$ViewerSamplePng = Join-Path $HarnessRoot "viewer_sample.png"
$tmpBmp = [System.Drawing.Bitmap]::new(240, 160)
$tmpG = [System.Drawing.Graphics]::FromImage($tmpBmp)
$tmpG.Clear([System.Drawing.Color]::FromArgb(30, 88, 168))
$tmpG.FillRectangle([System.Drawing.Brushes]::White, 30, 30, 180, 100)
$tmpG.Dispose()
$tmpBmp.Save($ViewerSamplePng, [System.Drawing.Imaging.ImageFormat]::Png)
$tmpBmp.Dispose()

$TargetDrive = ([System.IO.Path]::GetPathRoot($ProbeDir)).Substring(0, 1).ToUpperInvariant()
$freeHks = Get-FreeHotkeys 4
$hkTranslator = $freeHks[0].Text
$hkWfDedupe   = $freeHks[1].Text
$hkPinPaste   = $freeHks[2].Text

$HarnessCfgPath = Join-Path $HarnessCfgDir "config.json"
$HarnessLogFile = Join-Path $HarnessLogDir ("{0}_host.log" -f $Namespace)

$emptyZone = @{
    hover  = @{ actionType = "none"; commandIndex = -1; keyStroke = ""; commandParam = "" }
    lclick = @{ actionType = "none"; commandIndex = -1; keyStroke = ""; commandParam = "" }
    rclick = @{ actionType = "none"; commandIndex = -1; keyStroke = ""; commandParam = "" }
    mclick = @{ actionType = "none"; commandIndex = -1; keyStroke = ""; commandParam = "" }
    wheelUp = @{ actionType = "none"; commandIndex = -1; keyStroke = ""; commandParam = "" }
    wheelDown = @{ actionType = "none"; commandIndex = -1; keyStroke = ""; commandParam = "" }
}

$cfgObj = @{
    general = @{
        language = "zh-CN"
        autoStart = $false
        checkUpdateOnStart = $false
        telemetryEnabled = $false
    }
    plugins = @{
        search = @{ enabled = $true }
        gesture = @{ enabled = $true }
        capture = @{ enabled = $true }
        todo = @{ enabled = $true }
        clipboard = @{ enabled = $false }
        window_manager = @{ enabled = $false }
    }
    search = @{
        everythingIpcCompat = $true
        autoStartService = $true
        stopServiceOnExit = $true
        drives = @($TargetDrive)
    }
    capture = @{
        pin = @{
            borderStyle = "none"
            showShadow = $false
            showGroupBorder = $false
            doubleClickAction = "close"
        }
    }
    gesture = @{
        enabled = $true
        hotCorners = @{
            enabled = $true
            schemaInitialized = $true
            topLeft = ""
            topRight = ""
            bottomLeft = ""
            bottomRight = ""
            shared = @{
                topLeft = $emptyZone
                topRight = $emptyZone
                bottomLeft = $emptyZone
                bottomRight = $emptyZone
                topEdge = $emptyZone
                bottomEdge = $emptyZone
                leftEdge = $emptyZone
                rightEdge = $emptyZone
            }
            monitors = @{}
        }
    }
    hotkeys = @{
        "Open Translator" = $hkTranslator
        "Pin Paste" = $hkPinPaste
    }
    workflows = @{
        items = @(
            @{
                id = "wf_v1714_dedupe_sort"
                name = "V1714 Dedupe Sort"
                enabled = $true
                trigger = "clipboard"
                steps = @("dedupe_lines", "sort_lines")
                output = "copy_clipboard"
                hotkey = $hkWfDedupe
            }
        )
    }
} | ConvertTo-Json -Depth 14
[System.IO.File]::WriteAllText($HarnessCfgPath, $cfgObj, [System.Text.UTF8Encoding]::new($false))

$origFg = [V1714E2E]::GetForegroundWindow()
$origClip = [V1714E2E]::GetClipboardText()
$origCur = New-Object V1714E2E+POINT
[void][V1714E2E]::GetCursorPos([ref]$origCur)
$proc = $null
$viewerProc = $null

try {
    # =========================================================================
    # [1/5] #416 触发角清空冷重启防复活实机闭环
    # =========================================================================
    Write-Host "`n── [1/5] #416 触发角清空冷重启不复活实机验证 ──" -ForegroundColor Cyan
    $proc = Start-IsolatedTools3000 $HarnessLocal $HarnessRoaming $HarnessData $PipeToken $TargetDrive $EverythingClass
    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Open Translator" -TimeoutMs 20000)
    Start-Sleep -Milliseconds 500
    Stop-IsolatedTools3000 -Proc $proc -PipeToken $PipeToken
    $proc = $null
    Start-Sleep -Milliseconds 300

    $cfgAfterRestart = Get-Content -LiteralPath $HarnessCfgPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $hc = $cfgAfterRestart.gesture.hotCorners
    if (-not $hc.schemaInitialized) { throw "[1/5] 冷重启后 hotCorners.schemaInitialized 丢失！" }
    foreach ($slot in @("topLeft", "topRight", "bottomLeft", "bottomRight")) {
        $legacyVal = [string]$hc.$slot
        if (-not [string]::IsNullOrWhiteSpace($legacyVal)) {
            throw "[1/5] 触发角 $slot 复活为 '$legacyVal'！"
        }
        $hoverType = [string]$hc.shared.$slot.hover.actionType
        if ($hoverType -and $hoverType -ne "none") {
            throw "[1/5] 触发角 shared.$slot.hover 复活为 '$hoverType'！"
        }
    }
    Write-Host "[OK] [1/5] 触发角全清空配置经真实进程冷重启后保持为空，零复活！" -ForegroundColor Green

    # 启动主测试隔离实例（复用后续 [2/5]..[5/5]）
    $proc = Start-IsolatedTools3000 $HarnessLocal $HarnessRoaming $HarnessData $PipeToken $TargetDrive $EverythingClass
    $targetPid = [uint32]$proc.Id
    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Open Translator" -TimeoutMs 20000)
    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Pin Paste" -TimeoutMs 10000)
    [void](Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Workflow: wf_v1714_dedupe_sort" -TimeoutMs 10000)
    Start-Sleep -Milliseconds 500

    # =========================================================================
    # [2/5] #418 Directory Opus 13.22 Everything 1.4 IPC 兼容桥真机闭环
    # =========================================================================
    Write-Host "`n── [2/5] #418 Everything 1.4 IPC 兼容桥 (DEMAND_START + WM_USER + DOpus WM_COPYDATA) ──" -ForegroundColor Cyan
    $bridgeHwnd = [IntPtr]::Zero
    $swBr = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swBr.ElapsedMilliseconds -lt 8000) {
        $bridgeHwnd = [V1714E2E]::FindWindowByClassForPid($EverythingClass, $targetPid, $false)
        if ($bridgeHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    if ($bridgeHwnd -eq [IntPtr]::Zero) {
        throw "[2/6] 未找到隔离进程的 Everything 兼容桥窗口 ($EverythingClass)！"
    }

    # 2a. WM_USER 版本与 409..415 / 419 能力探测
    $major = [V1714E2E]::SendMessageW($bridgeHwnd, [V1714E2E]::WM_USER, [IntPtr]0, [IntPtr]::Zero).ToInt64()
    $minor = [V1714E2E]::SendMessageW($bridgeHwnd, [V1714E2E]::WM_USER, [IntPtr]1, [IntPtr]::Zero).ToInt64()
    if ($major -ne 1 -or $minor -ne 4) { throw "[2/6] Everything 兼容版本异常: $major.$minor" }
    for ($cmd = 409; $cmd -le 415; $cmd++) {
        $v = [V1714E2E]::SendMessageW($bridgeHwnd, [V1714E2E]::WM_USER, [IntPtr]$cmd, [IntPtr]::Zero).ToInt64()
        if ($v -ne 1) { throw "[2/6] WM_USER($cmd) 应返回 1，实际=$v" }
    }
    foreach ($fi in @(1, 3, 4, 5, 6)) {
        $v = [V1714E2E]::SendMessageW($bridgeHwnd, [V1714E2E]::WM_USER, [IntPtr]419, [IntPtr]$fi).ToInt64()
        if ($v -ne 1) { throw "[2/6] WM_USER(419, $fi) 应返回 1，实际=$v" }
    }
    $vFolderSize = [V1714E2E]::SendMessageW($bridgeHwnd, [V1714E2E]::WM_USER, [IntPtr]419, [IntPtr]2).ToInt64()
    if ($vFolderSize -ne 0) { throw "[2/6] WM_USER(419, FOLDER_SIZE=2) 应返回 0，实际=$vFolderSize" }

    # 严格验证 DEMAND_START：至此隔离搜索服务绝不能被启动
    $svcBefore = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_Service.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -and $_.CommandLine.Contains($PipeToken) })
    if ($svcBefore.Count -ne 0) {
        throw "[2/6] 违反 DEMAND_START 契约：仅 WM_USER 能力探测不应启动搜索服务！"
    }

    # 2b. 真实 WM_COPYDATA 发送 DOpus 13.22 查询（在未打开 Tools3000 搜索窗时自动按需唤醒搜索服务！）
    $dopusQuery1 = "`"$ProbeDir\`" <*open*_${UniqueTag}*>"
    $hits1 = @()
    $swQ1 = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swQ1.ElapsedMilliseconds -lt 75000) {
        $hits1 = [V1714E2E]::QueryEverythingIpcV2($bridgeHwnd, $dopusQuery1, 0, 50, 12000)
        if ($hits1.Count -ge 3) { break }
        Start-Sleep -Milliseconds 600
    }
    Write-Host "[INFO] DOpus 查询 1 命中 ($($hits1.Count)): $($hits1 -join '; ')" -ForegroundColor Gray
    if (-not ($hits1 | Where-Object { $_.EndsWith($FileOpenCv, [StringComparison]::OrdinalIgnoreCase) })) {
        throw "[2/6] DOpus 分组查询未命中 $FileOpenCv！"
    }
    if (-not ($hits1 | Where-Object { $_.EndsWith($FileOpenH264, [StringComparison]::OrdinalIgnoreCase) })) {
        throw "[2/6] DOpus 分组查询未命中 $FileOpenH264！"
    }
    if (-not ($hits1 | Where-Object { $_.EndsWith($FileNested, [StringComparison]::OrdinalIgnoreCase) })) {
        throw "[2/6] DOpus 分组查询未命中 $FileNested！"
    }
    if ($hits1 | Where-Object { $_.EndsWith($FileDecoy, [StringComparison]::OrdinalIgnoreCase) }) {
        throw "[2/6] DOpus 分组查询错误泄漏外部目录干扰文件 $FileDecoy！"
    }

    # 2c. DOpus 多修饰符堆叠 (nopath:nocase:wildcards:)
    $dopusQuery2 = "`"$ProbeDir\`" nopath:nocase:wildcards:*OPENCV*_${UniqueTag}*"
    $hits2 = [V1714E2E]::QueryEverythingIpcV2($bridgeHwnd, $dopusQuery2, 0, 50, 10000)
    Write-Host "[INFO] DOpus 查询 2 命中 ($($hits2.Count)): $($hits2 -join '; ')" -ForegroundColor Gray
    if ($hits2.Count -ne 1 -or -not $hits2[0].EndsWith($FileOpenCv, [StringComparison]::OrdinalIgnoreCase)) {
        throw "[2/6] DOpus 多修饰符堆叠查询结果异常: $($hits2 -join '; ')"
    }

    # 2d. infolder: 仅直接子文件（绝不含 sub\open_nested）
    $dopusQuery3 = "infolder:`"$ProbeDir`" <*open*_${UniqueTag}*>"
    $hits3 = [V1714E2E]::QueryEverythingIpcV2($bridgeHwnd, $dopusQuery3, 0, 50, 10000)
    Write-Host "[INFO] DOpus 查询 3 命中 ($($hits3.Count)): $($hits3 -join '; ')" -ForegroundColor Gray
    if (-not ($hits3 | Where-Object { $_.EndsWith($FileOpenCv, [StringComparison]::OrdinalIgnoreCase) }) -or
        -not ($hits3 | Where-Object { $_.EndsWith($FileOpenH264, [StringComparison]::OrdinalIgnoreCase) })) {
        throw "[2/6] infolder: 查询漏掉直接子文件！"
    }
    if ($hits3 | Where-Object { $_.EndsWith($FileNested, [StringComparison]::OrdinalIgnoreCase) }) {
        throw "[2/6] infolder: 错误包含了孙目录文件 $FileNested！"
    }
    Write-Host "[OK] [2/5] #418 Everything 1.4 IPC 兼容桥 (DEMAND_START + WM_USER + DOpus 3 组查询) 全链路通过！" -ForegroundColor Green

    # =========================================================================
    # [3/5] @ShineLinQ 独立翻译工作台首次居中与跨屏位置记忆实机闭环
    # =========================================================================
    Write-Host "`n── [3/5] 独立翻译工作台 (Tools3000 翻译) 居中首发与几何记忆验证 ──" -ForegroundColor Cyan
    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Open Translator"
    $trHwnd = Find-ChildGpuiWindowByTitle -ParentPid $targetPid -TitleExact "Tools3000 翻译" -TimeoutMs 12000
    if ($trHwnd -eq [IntPtr]::Zero) { throw "[3/5] 触发 Open Translator 热键后未出现独立翻译窗口！" }
    Start-Sleep -Milliseconds 450
    $trRc = New-Object V1714E2E+RECT
    [void][V1714E2E]::GetWindowRect($trHwnd, [ref]$trRc)
    $scr = [System.Windows.Forms.Screen]::FromRectangle([System.Drawing.Rectangle]::FromLTRB($trRc.Left, $trRc.Top, $trRc.Right, $trRc.Bottom))
    $winCenterX = ($trRc.Left + $trRc.Right) / 2.0
    $scrCenterX = ($scr.WorkingArea.Left + $scr.WorkingArea.Right) / 2.0
    $xBiasRatio = [Math]::Abs($winCenterX - $scrCenterX) / [Math]::Max(1.0, [double]$scr.WorkingArea.Width)
    Write-Host "[INFO] 独立翻译窗首显居中水平偏移比=$([Math]::Round($xBiasRatio*100,2))%" -ForegroundColor Gray
    [void][V1714E2E]::PostMessageW($trHwnd, [V1714E2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    # #456 真便携模式 SSOT：设置了 TOOLS3000_DATA_ROOT 时窗口几何必须落盘至数据根目录，严禁泄漏到 LOCALAPPDATA\Tools3000
    $trPlacementPath = Join-Path $HarnessData "translator_window_placement.json"
    $legacyLeakedPath = Join-Path $HarnessLocal "Tools3000\translator_window_placement.json"
    $swTp = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swTp.ElapsedMilliseconds -lt 6000) {
        if ((Test-Path -LiteralPath $trPlacementPath) -and (-not [V1714E2E]::IsWindowVisible($trHwnd))) { break }
        Start-Sleep -Milliseconds 100
    }
    if ($xBiasRatio -gt 0.12) { throw "[3/5] 独立翻译窗首次弹出水平偏离工作区中心超过 12% ($xBiasRatio)！" }
    if (-not (Test-Path -LiteralPath $trPlacementPath)) { throw "[3/5] 关闭独立翻译窗后未落盘 $trPlacementPath！" }
    if (Test-Path -LiteralPath $legacyLeakedPath) { throw "[3/5] 违反 #456 真便携契约：translator_window_placement.json 泄漏至 $legacyLeakedPath！" }
    Write-Host "[OK] [3/5] 独立翻译窗居中首发、位置记忆与 #456 便携零泄漏实机闭环通过！" -ForegroundColor Green

    # =========================================================================
    # [4/5] 动作流 2.0 新积木 (dedupe_lines -> sort_lines) + #417 无边框贴图 & B 键速切
    # =========================================================================
    Write-Host "`n── [4/5] 动作流 2.0 多步新积木与 #417 贴图无边框模式 B 键速切实机验证 ──" -ForegroundColor Cyan
    [void][V1714E2E]::SetClipboardText("zeta`nalpha`nzeta`nbeta")
    Start-Sleep -Milliseconds 120
    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Workflow: wf_v1714_dedupe_sort"
    $swWf = [System.Diagnostics.Stopwatch]::StartNew()
    $wfResult = ""
    while ($swWf.ElapsedMilliseconds -lt 6000) {
        $wfResult = ([V1714E2E]::GetClipboardText() -replace "`r`n", "`n").Trim()
        if ($wfResult -eq "alpha`nbeta`nzeta") { break }
        Start-Sleep -Milliseconds 80
    }
    if ($wfResult -ne "alpha`nbeta`nzeta") {
        throw "[4/5] 动作流 2.0 (dedupe_lines -> sort_lines) 输出异常: '$wfResult'"
    }

    # #417 贴图无边框实机验证
    Set-ClipboardSolidBitmap -Width 160 -Height 120 -R 42 -G 108 -B 224
    Start-Sleep -Milliseconds 180
    Invoke-E2EHotkey -Process $proc -LogPath $HarnessLogFile -HotkeyName "Pin Paste"
    $pinHwnd = [IntPtr]::Zero
    $swPin = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swPin.ElapsedMilliseconds -lt 8000) {
        $pinHwnd = [V1714E2E]::FindWindowByClassForPid("Tools3000_PinWindow", $targetPid, $true)
        if ($pinHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 80
    }
    if ($pinHwnd -eq [IntPtr]::Zero) { throw "[4/5] Pin Paste 未在桌面生成可见贴图窗口！" }
    Start-Sleep -Milliseconds 250
    [void][V1714E2E]::SetForegroundWindow($pinHwnd)
    Start-Sleep -Milliseconds 120
    # 发送物理 B 键速切纯无边框模式两次并校验窗口持续健康存活
    [V1714E2E]::SendVirtualKey(0x42) # 'B'
    Start-Sleep -Milliseconds 220
    if (-not [V1714E2E]::IsWindowVisible($pinHwnd)) { throw "[4/5] 按 B 键切换无边框模式后贴图窗口意外消失！" }
    [V1714E2E]::SendVirtualKey(0x42) # 'B'
    Start-Sleep -Milliseconds 220
    if (-not [V1714E2E]::IsWindowVisible($pinHwnd)) { throw "[4/5] 二次按 B 键恢复后贴图窗口意外消失！" }
    [void][V1714E2E]::PostMessageW($pinHwnd, [V1714E2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 250
    Write-Host "[OK] [4/5] 动作流 2.0 新积木流水线与 #417 贴图无边框 B 键速切实机闭环通过！" -ForegroundColor Green

    # =========================================================================
    # [5/5] #414 Picasa 看图器与设置中心无崩溃渲染巡检
    # =========================================================================
    Write-Host "`n── [5/5] #414 Picasa 看图器实机启动与设置中心渲染巡检 ──" -ForegroundColor Cyan
    $viewerExe = Join-Path $ExeDir "Tools3000_Picasa_Viewer.exe"
    if (Test-Path -LiteralPath $viewerExe) {
        $vpsi = [System.Diagnostics.ProcessStartInfo]::new()
        $vpsi.FileName = $viewerExe
        $vpsi.Arguments = "`"$ViewerSamplePng`""
        $vpsi.WorkingDirectory = $ExeDir
        $vpsi.UseShellExecute = $false
        $viewerProc = [System.Diagnostics.Process]::Start($vpsi)
        $viewerHwnd = [IntPtr]::Zero
        $swV = [System.Diagnostics.Stopwatch]::StartNew()
        while ($swV.ElapsedMilliseconds -lt 8000) {
            if ($viewerProc.HasExited) { throw "[5/5] Picasa 看图器启动后立即崩溃退出 (code=$($viewerProc.ExitCode))！" }
            $viewerHwnd = [V1714E2E]::FindVisibleWindowByTitleContainsForPid("", [uint32]$viewerProc.Id)
            if ($viewerHwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 100
        }
        if ($viewerHwnd -eq [IntPtr]::Zero) { throw "[5/5] Picasa 看图器未能出现可见窗口！" }
        Start-Sleep -Milliseconds 350
        [void][V1714E2E]::PostMessageW($viewerHwnd, [V1714E2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
        $viewerProc.WaitForExit(4000) | Out-Null
        if (-not $viewerProc.HasExited) { $viewerProc.Kill() }
        $viewerProc = $null
        Write-Host "[OK] Picasa 看图器实机启动与退出通过。" -ForegroundColor Green
    } else {
        Write-Host "[WARN] 未在 $ExeDir 发现 Tools3000_Picasa_Viewer.exe，跳过看图器窗口校验。" -ForegroundColor Yellow
    }

    # 呼出设置中心校验正常渲染并退出
    $msgHwnd = [V1714E2E]::FindWindowByClassForPid("Tools3000_MessageWindow", $targetPid, $false)
    [void][V1714E2E]::PostMessageW($msgHwnd, [V1714E2E]::WM_TOOLS3000_SHOW_SETTINGS, [IntPtr]::Zero, [IntPtr]::Zero)
    $settingsHwnd = [IntPtr]::Zero
    $swSet = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swSet.ElapsedMilliseconds -lt 12000) {
        $gpuiPids = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_GpuiHost.exe' AND ParentProcessId = $targetPid" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty ProcessId)
        foreach ($gpid in $gpuiPids) {
            $cand = [V1714E2E]::FindVisibleWindowByTitleContainsForPid("设置", [uint32]$gpid)
            if ($cand -eq [IntPtr]::Zero) { $cand = [V1714E2E]::FindVisibleWindowByTitleContainsForPid("Settings", [uint32]$gpid) }
            if ($cand -ne [IntPtr]::Zero) { $settingsHwnd = $cand; break }
        }
        if ($settingsHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    if ($settingsHwnd -eq [IntPtr]::Zero) { throw "[5/5] 呼出设置中心窗口失败！" }
    Start-Sleep -Milliseconds 500
    $sDiversity = Measure-WindowColorDiversity $settingsHwnd
    Write-Host "[INFO] 设置中心渲染色桶数=$sDiversity" -ForegroundColor Gray
    [void][V1714E2E]::PostMessageW($settingsHwnd, [V1714E2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 250
    if ($sDiversity -lt 3) { throw "[5/5] 设置中心疑似纯色白屏/黑屏 (diversity=$sDiversity)！" }
    Write-Host "[OK] [5/5] Picasa 看图器与设置中心实机渲染巡检通过！" -ForegroundColor Green

    Write-Host "`n===============================================================================" -ForegroundColor Green
    Write-Host " [PASS] v1.7.14 全新领域能力实机桌面 E2E 5/5 全部通过！" -ForegroundColor Green
    Write-Host "===============================================================================" -ForegroundColor Green
    exit 0
}
catch {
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
        if ($viewerProc -and -not $viewerProc.HasExited) { $viewerProc.Kill() }
    } catch {}
    try {
        Stop-IsolatedTools3000 -Proc $proc -PipeToken $PipeToken
    } catch {}
    try {
        if ($null -ne $origClip) { [void][V1714E2E]::SetClipboardText($origClip) }
        [void][V1714E2E]::SetCursorPos($origCur.X, $origCur.Y)
        if ($origFg -ne [IntPtr]::Zero -and [V1714E2E]::IsWindow($origFg)) {
            [void][V1714E2E]::SetForegroundWindow($origFg)
        }
    } catch {}
    Start-Sleep -Milliseconds 300
    if (Test-Path -LiteralPath $HarnessRoot) {
        Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
