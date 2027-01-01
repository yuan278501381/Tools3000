# -----------------------------------------------------------------------------
# test_v1_7_15_clipboard_pin_order_e2e.ps1 — v1.7.15 #81 剪贴板多条置顶自定义排序实机桌面 E2E 门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: v1-7-15-clipboard-pin-order
# @t3k-e2e-tier: release
# @t3k-e2e-order: 49
# @t3k-e2e-depends: t3k-app, t3k-clipboard, t3k-clipboard-ui-core, tools3000_clipboard_rs, tools3000_gpui_host
# @t3k-e2e-paths: crates/t3k-clipboard, crates/t3k-clipboard-ui-core, src/clipboard, src/ui_gpui/gpui_host/src/views/clipboard, scripts/test_v1_7_15_clipboard_pin_order_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 实机验证 #81 剪贴板多条置顶自定义上下调序（舒适卡片/标准双行/紧凑单行全兼容、右键菜单+Alt+Up/Down/Home+左侧独立拖拽排序把手零按钮遮挡、复用置顶项顺序纹丝不动、重启后100%持久化）
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 v1.7.15 #81 剪贴板多条置顶自定义排序 实机桌面 E2E 门禁 " -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan

$ProjectRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $c1 = Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"
    $c2 = Join-Path $ProjectRoot "target\release\Tools3000.exe"
    if (Test-Path -LiteralPath $c1) { $ExePath = $c1 }
    elseif (Test-Path -LiteralPath $c2) { $ExePath = $c2 }
    else { throw "[ERROR] 未找到纯 Rust Tools3000.exe (deploy_dist 或 target\release)，请先执行 cargo build --release 或 deploy.ps1。" }
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$ExeDir = Split-Path -Parent $ExePath
$GpuiHostExe = Join-Path $ExeDir "Tools3000_GpuiHost.exe"
if (-not (Test-Path -LiteralPath $GpuiHostExe)) {
    throw "[ERROR] 缺少纯 Rust 剪贴板 GPUI 宿主: $GpuiHostExe"
}
Write-Host "[INFO] 待测程序: $ExePath" -ForegroundColor Gray
Write-Host "[INFO] 剪贴板宿主: $GpuiHostExe" -ForegroundColor Gray

if ($PSVersionTable.PSVersion.Major -ge 6) {
    foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives")) {
        try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
    }
} else {
    Add-Type -AssemblyName System.Drawing
}

Add-Type @"
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class ClipPinOrderE2E {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X, Y; }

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

    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int maxCount);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int maxCount);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    public static void EnablePerMonitorDpiV2() {
        try { SetProcessDpiAwarenessContext(new IntPtr(-4)); } catch {}
    }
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

    public const uint WM_CLOSE = 0x0010;
    public const uint WM_HOTKEY = 0x0312;
    public const uint CF_UNICODETEXT = 13;
    public const uint GMEM_MOVEABLE = 0x0002;

    const int INPUT_MOUSE = 0;
    const int INPUT_KEYBOARD = 1;
    const uint KEYEVENTF_EXTENDEDKEY = 0x0001;
    const uint KEYEVENTF_KEYUP = 0x0002;
    const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    const uint MOUSEEVENTF_LEFTUP = 0x0004;
    const uint MOUSEEVENTF_RIGHTDOWN = 0x0008;
    const uint MOUSEEVENTF_RIGHTUP = 0x0010;

    public const ushort VK_RETURN = 0x0D;
    public const ushort VK_CONTROL = 0x11;
    public const ushort VK_MENU = 0x12;
    public const ushort VK_HOME = 0x24;
    public const ushort VK_UP = 0x26;
    public const ushort VK_DOWN = 0x28;
    public const ushort VK_P = 0x50;

    private static bool IsExtendedKey(ushort vk) {
        return vk == VK_UP || vk == VK_DOWN || vk == VK_HOME || vk == 0x23 || vk == 0x25 || vk == 0x27;
    }

    public static void SendKey(ushort vk) {
        uint ext = IsExtendedKey(vk) ? KEYEVENTF_EXTENDEDKEY : 0u;
        INPUT[] arr = new INPUT[2];
        arr[0].type = INPUT_KEYBOARD;
        arr[0].ki.wVk = vk;
        arr[0].ki.dwFlags = ext;
        arr[1].type = INPUT_KEYBOARD;
        arr[1].ki.wVk = vk;
        arr[1].ki.dwFlags = ext | KEYEVENTF_KEYUP;
        SendInput(2, arr, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void SendCombo(ushort modVk, ushort keyVk) {
        uint keyExt = IsExtendedKey(keyVk) ? KEYEVENTF_EXTENDEDKEY : 0u;
        INPUT[] down = new INPUT[1];
        down[0].type = INPUT_KEYBOARD;
        down[0].ki.wVk = modVk;
        SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(25);

        INPUT[] key = new INPUT[2];
        key[0].type = INPUT_KEYBOARD;
        key[0].ki.wVk = keyVk;
        key[0].ki.dwFlags = keyExt;
        key[1].type = INPUT_KEYBOARD;
        key[1].ki.wVk = keyVk;
        key[1].ki.dwFlags = keyExt | KEYEVENTF_KEYUP;
        SendInput(2, key, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(25);

        INPUT[] up = new INPUT[1];
        up[0].type = INPUT_KEYBOARD;
        up[0].ki.wVk = modVk;
        up[0].ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void LeftClick(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(45);
        INPUT[] arr = new INPUT[2];
        arr[0].type = INPUT_MOUSE;
        arr[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        arr[1].type = INPUT_MOUSE;
        arr[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
        SendInput(2, arr, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void RightClick(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(45);
        INPUT[] arr = new INPUT[2];
        arr[0].type = INPUT_MOUSE;
        arr[0].mi.dwFlags = MOUSEEVENTF_RIGHTDOWN;
        arr[1].type = INPUT_MOUSE;
        arr[1].mi.dwFlags = MOUSEEVENTF_RIGHTUP;
        SendInput(2, arr, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void SmoothLeftDrag(int startX, int startY, int endX, int endY, int steps) {
        SetCursorPos(startX, startY);
        Thread.Sleep(60);
        INPUT[] down = new INPUT[1];
        down[0].type = INPUT_MOUSE;
        down[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(60);

        int n = Math.Max(6, steps);
        for (int i = 1; i <= n; i++) {
            int cx = startX + (int)Math.Round((endX - startX) * (double)i / n);
            int cy = startY + (int)Math.Round((endY - startY) * (double)i / n);
            SetCursorPos(cx, cy);
            Thread.Sleep(18);
        }
        Thread.Sleep(70);

        INPUT[] up = new INPUT[1];
        up[0].type = INPUT_MOUSE;
        up[0].mi.dwFlags = MOUSEEVENTF_LEFTUP;
        SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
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
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (requireVisible && !IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (targetPid != 0 && pid != targetPid) return true;
            StringBuilder cls = new StringBuilder(160);
            GetClassNameW(h, cls, cls.Capacity);
            string actual = cls.ToString();
            if (actual == className ||
                (className == "Tools3000_MessageWindow" && actual.IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0)) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr FindVisibleWindowByTitleExactForPid(string exactTitle, uint targetPid) {
        var tree = GetProcessTreeSet(targetPid);
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            if (!IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (targetPid != 0 && !tree.Contains(pid)) return true;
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

    public sealed class SnapshotRecord {
        public ulong Id;
        public bool Pinned;
        public long PinOrder;
        public ulong UpdatedMs;
        public long DeletedAtMs;
        public string Text;
    }

    public sealed class SnapshotInfo {
        public uint Version;
        public List<SnapshotRecord> Entries = new List<SnapshotRecord>();
    }

    private static ulong Fnv1a64(byte[] data, int len) {
        ulong h = 0xcbf29ce484222325UL;
        for (int i = 0; i < len; i++) {
            h ^= data[i];
            h *= 0x00000100000001b3UL;
        }
        return h;
    }

    private static string ReadStr(byte[] data, ref int pos) {
        if (pos + 4 > data.Length) throw new InvalidDataException("eof str len");
        int len = (int)BitConverter.ToUInt32(data, pos);
        pos += 4;
        if (len < 0 || pos + len > data.Length) throw new InvalidDataException("eof str body");
        string s = Encoding.UTF8.GetString(data, pos, len);
        pos += len;
        return s;
    }

    public static SnapshotInfo ReadHistorySnapshot(string path) {
        if (!File.Exists(path)) return null;
        byte[] raw;
        using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite)) {
            raw = new byte[fs.Length];
            int read = 0;
            while (read < raw.Length) {
                int r = fs.Read(raw, read, raw.Length - read);
                if (r <= 0) break;
                read += r;
            }
        }
        if (raw.Length < 32) return null;
        int bodyLen = raw.Length - 8;
        ulong storedSum = BitConverter.ToUInt64(raw, bodyLen);
        if (Fnv1a64(raw, bodyLen) != storedSum) return null;
        string magic = Encoding.ASCII.GetString(raw, 0, 8);
        if (magic != "T3KCLIP1") return null;

        int pos = 8;
        uint ver = BitConverter.ToUInt32(raw, pos); pos += 4;
        pos += 8; // next_id
        pos += 8; // next_group_id
        uint groupCount = BitConverter.ToUInt32(raw, pos); pos += 4;
        for (uint g = 0; g < groupCount; g++) {
            ReadStr(raw, ref pos);
            ReadStr(raw, ref pos);
            pos += 8; // created_ms
        }
        uint count = BitConverter.ToUInt32(raw, pos); pos += 4;
        var info = new SnapshotInfo { Version = ver };
        for (uint i = 0; i < count; i++) {
            ulong id = BitConverter.ToUInt64(raw, pos); pos += 8;
            pos += 1; // kind
            bool pinned = raw[pos++] != 0;
            pos += 4; // copy_count
            pos += 4; // w
            pos += 4; // h
            pos += 8; // byte_size
            pos += 8; // created_ms
            ulong updatedMs = BitConverter.ToUInt64(raw, pos); pos += 8;
            string text = ReadStr(raw, ref pos);
            ReadStr(raw, ref pos); // image_rel_path
            ReadStr(raw, ref pos); // content_hash
            ReadStr(raw, ref pos); // source_app
            ReadStr(raw, ref pos); // color_hex
            ReadStr(raw, ref pos); // group_id
            ReadStr(raw, ref pos); // html_rel_path
            ReadStr(raw, ref pos); // rtf_rel_path
            if (ver >= 2) ReadStr(raw, ref pos); // note
            long deletedAt = 0;
            if (ver >= 3) { deletedAt = BitConverter.ToInt64(raw, pos); pos += 8; }
            long pinOrder = 0;
            if (ver >= 4) { pinOrder = BitConverter.ToInt64(raw, pos); pos += 8; }
            if (ver >= 5) { ReadStr(raw, ref pos); } // source_group_key
            if (deletedAt == 0) {
                info.Entries.Add(new SnapshotRecord {
                    Id = id, Pinned = pinned, PinOrder = pinOrder, UpdatedMs = updatedMs, DeletedAtMs = deletedAt, Text = text
                });
            }
        }
        info.Entries.Sort((a, b) => {
            int c = b.Pinned.CompareTo(a.Pinned);
            if (c != 0) return c;
            if (a.Pinned && b.Pinned) {
                c = b.PinOrder.CompareTo(a.PinOrder);
                if (c != 0) return c;
            }
            c = b.UpdatedMs.CompareTo(a.UpdatedMs);
            if (c != 0) return c;
            return b.Id.CompareTo(a.Id);
        });
        return info;
    }
}
"@

function Get-LogTextSafe([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "" }
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try {
        $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
        return $sr.ReadToEnd()
    } finally { $fs.Dispose() }
}

function Get-FreeHotkey {
    $candidates = @(
        @{ Text = "Ctrl+Alt+Shift+F9";  Mod = 7; Vk = 0x78 },
        @{ Text = "Ctrl+Alt+Shift+F10"; Mod = 7; Vk = 0x79 },
        @{ Text = "Ctrl+Alt+Shift+F11"; Mod = 7; Vk = 0x7A },
        @{ Text = "Ctrl+Alt+Shift+F12"; Mod = 7; Vk = 0x7B },
        @{ Text = "Ctrl+Alt+F9";        Mod = 3; Vk = 0x78 },
        @{ Text = "Ctrl+Alt+F10";       Mod = 3; Vk = 0x79 }
    )
    $id = 0x7410
    foreach ($c in $candidates) {
        if ([ClipPinOrderE2E]::RegisterHotKey([IntPtr]::Zero, $id, [uint32]$c.Mod, [uint32]$c.Vk)) {
            [void][ClipPinOrderE2E]::UnregisterHotKey([IntPtr]::Zero, $id)
            return $c.Text
        }
        $id++
    }
    throw "[ERROR] 无法分配空闲测试热键。"
}

function Resolve-IsolatedLogPath {
    $nsLog = Join-Path $HarnessLogDir ("{0}_host.log" -f $Namespace)
    if (Test-Path -LiteralPath $nsLog) { return $nsLog }
    $legacyLog = Join-Path $HarnessLogDir "tools3000.log"
    if (Test-Path -LiteralPath $legacyLog) { return $legacyLog }
    $anyLog = Get-ChildItem -LiteralPath $HarnessLogDir -Filter "*.log" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    if ($anyLog) { return $anyLog.FullName }
    return $nsLog
}

function Get-RegisteredHotkeyId([string]$LogPath, [string]$HotkeyName, [int]$TimeoutMs = 15000) {
    $pattern = 'name=' + [regex]::Escape($HotkeyName) + ',\s*def=.*\bid=(\d+)'
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $resolved = Resolve-IsolatedLogPath
        $text = Get-LogTextSafe $resolved
        if ($text) {
            $m = [regex]::Matches($text, $pattern)
            if ($m.Count -gt 0) { return [int]$m[$m.Count - 1].Groups[1].Value }
        }
        Start-Sleep -Milliseconds 100
    }
    throw "[ERROR] 等待热键 '$HotkeyName' 注册超时。"
}

function Measure-WindowColorDiversity([IntPtr]$Hwnd) {
    $rc = New-Object ClipPinOrderE2E+RECT
    if (-not [ClipPinOrderE2E]::GetWindowRect($Hwnd, [ref]$rc)) { return 0 }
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

function Start-IsolatedInstance([string]$Density) {
    $cfgObj = @{
        general = @{
            language = "zh-CN"
            autoStart = $false
            checkUpdateOnStart = $false
            telemetryEnabled = $false
            uiScale = 1.0
        }
        appearance = @{
            uiScale = 1.0
        }
        plugins = @{
            search = @{ enabled = $false }
            gesture = @{ enabled = $false }
            capture = @{ enabled = $false }
            todo = @{ enabled = $false }
            clipboard = @{ enabled = $true }
            window_manager = @{ enabled = $false }
        }
        hotkeys = @{
            "Toggle Clipboard" = $ClipHotkey
            "Paste Queue Next" = ""
            "Toggle Paste Queue Recording" = ""
            "Paste Queue Auto-Fill Tab" = ""
        }
        clipboard = @{
            enabled = $true
            hotkey = $ClipHotkey
            maxItems = 500
            maxDays = 30
            autoPaste = $false
            plainTextByDefault = $false
            dedupEnabled = $true
            promoteOnPaste = $true
            hidePinnedInOtherCategories = $false
            hideOnBlur = $false
            hideOnPaste = $false
            keepOpenAfterDrag = $true
            singleClickPaste = $false
            autoFocusSearchOnShow = $false
            listDensity = $Density
            showPreviewPane = $true
            minimalMode = $false
            hoverPreviewMode = "off"
            windowPositionMode = "follow_mouse"
            windowWidthDip = 760
            splitPaneWidthDip = 760
            windowHeightDip = 560
            lockWindowBounds = $false
        }
    }
    $cfgJson = $cfgObj | ConvertTo-Json -Depth 10
    [System.IO.File]::WriteAllText($HarnessCfgPath, $cfgJson, [System.Text.UTF8Encoding]::new($false))

    Get-ChildItem -LiteralPath $HarnessLogDir -Filter "*.log" -File -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue

    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.Arguments = "--no-elevate --lifecycle-test-instance --namespace $Namespace"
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
    $proc = [System.Diagnostics.Process]::Start($psi)

    # 等待剪贴板热键注册就绪
    $null = Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Toggle Clipboard" -TimeoutMs 15000
    Start-Sleep -Milliseconds 350
    return $proc
}

function Stop-IsolatedInstance([System.Diagnostics.Process]$Proc) {
    if ($Proc -and -not $Proc.HasExited) {
        $msgHwnd = [ClipPinOrderE2E]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$Proc.Id, $false)
        if ($msgHwnd -ne [IntPtr]::Zero) {
            [void][ClipPinOrderE2E]::PostMessageW($msgHwnd, [ClipPinOrderE2E]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            $Proc.WaitForExit(6000) | Out-Null
        }
        if (-not $Proc.HasExited) {
            Stop-ChildProcessTree -ParentPid $Proc.Id
            try { $Proc.Kill(); $Proc.WaitForExit(3000) | Out-Null } catch {}
        }
    }
    Start-Sleep -Milliseconds 250
}

function Show-ClipboardWindow([System.Diagnostics.Process]$Proc) {
    $hkId = Get-RegisteredHotkeyId -LogPath $HarnessLogFile -HotkeyName "Toggle Clipboard" -TimeoutMs 10000
    $msgHwnd = [ClipPinOrderE2E]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$Proc.Id, $false)
    if ($msgHwnd -eq [IntPtr]::Zero) { throw "[ERROR] 未找到隔离 Tools3000_MessageWindow。" }
    [void][ClipPinOrderE2E]::PostMessageW($msgHwnd, [ClipPinOrderE2E]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)

    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt 12000) {
        $hwnd = [ClipPinOrderE2E]::FindVisibleWindowByTitleExactForPid("Tools3000_ClipboardUi", [uint32]$Proc.Id)
        if ($hwnd -ne [IntPtr]::Zero) {
            Start-Sleep -Milliseconds 400
            $colors = Measure-WindowColorDiversity $hwnd
            if ($colors -lt 3) {
                throw "[ERROR] 剪贴板窗口渲染色彩多样性不足 ($colors)，疑似空白窗。"
            }
            return $hwnd
        }
        Start-Sleep -Milliseconds 80
    }
    throw "[ERROR] 呼出纯 Rust GPUI 剪贴板窗口 Tools3000_ClipboardUi 超时。"
}

function DipToScreenPoint([IntPtr]$Hwnd, [double]$DipX, [double]$DipY) {
    $rc = New-Object ClipPinOrderE2E+RECT
    if (-not [ClipPinOrderE2E]::GetWindowRect($Hwnd, [ref]$rc)) {
        throw "[ERROR] GetWindowRect 失败。"
    }
    $dpi = [ClipPinOrderE2E]::GetDpiForWindow($Hwnd)
    if ($dpi -lt 96) { $dpi = 96 }
    $scale = [double]$dpi / 96.0
    $sx = $rc.Left + [int][Math]::Round($DipX * $scale)
    $sy = $rc.Top + [int][Math]::Round($DipY * $scale)
    return @{ X = $sx; Y = $sy; Rect = $rc; Scale = $scale }
}

function Get-ClipLayoutMetrics([IntPtr]$Hwnd, [double]$BaseRowH, [bool]$IsCompact) {
    $pt0 = DipToScreenPoint -Hwnd $Hwnd -DipX 0 -DipY 0
    $winWDip = ($pt0.Rect.Right - $pt0.Rect.Left) / $pt0.Scale
    $winHDip = ($pt0.Rect.Bottom - $pt0.Rect.Top) / $pt0.Scale
    $uiScale = [Math]::Max(0.85, [Math]::Min(1.50, $winWDip / 760.0))
    $headerH = [Math]::Round(48.0 * $uiScale)
    $filterH = [Math]::Round(40.0 * $uiScale)
    $listTop = $headerH + $filterH + 4.0
    $rowH = [Math]::Round($BaseRowH * $uiScale)
    $handleHalf = if ($IsCompact) { 8.0 } else { 9.0 }
    $handleX = 10.0 + 4.0 + [Math]::Round($handleHalf * $uiScale)
    return @{
        WinWDip = $winWDip
        WinHDip = $winHDip
        UiScale = $uiScale
        ListTop = $listTop
        RowH    = $rowH
        HandleX = $handleX
    }
}

function Wait-SnapshotCondition([scriptblock]$Predicate, [string]$Desc, [int]$TimeoutMs = 8000) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $lastSnap = $null
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        try {
            $snap = [ClipPinOrderE2E]::ReadHistorySnapshot($HistoryPath)
            if ($null -ne $snap) {
                $lastSnap = $snap
                if (& $Predicate $snap) {
                    return $snap
                }
            }
        } catch {}
        Start-Sleep -Milliseconds 90
    }
    $diag = if ($null -ne $lastSnap) {
        ($lastSnap.Entries | ForEach-Object { "$($_.Text)[pin=$($_.Pinned),ord=$($_.PinOrder)]" }) -join ", "
    } else {
        "<no snapshot>"
    }
    throw "[ERROR] 等待快照断言失败 ($Desc)，当前快照: $diag"
}

function Assert-PinnedOrder([string[]]$ExpectedTexts, [string]$StageLabel) {
    $snap = Wait-SnapshotCondition -Desc "$StageLabel => [$($ExpectedTexts -join ', ')]" -Predicate {
        param($s)
        $pinned = @($s.Entries | Where-Object { $_.Pinned } | ForEach-Object { $_.Text })
        if ($pinned.Count -ne $ExpectedTexts.Count) { return $false }
        for ($i = 0; $i -lt $ExpectedTexts.Count; $i++) {
            if ($pinned[$i] -ne $ExpectedTexts[$i]) { return $false }
        }
        return $true
    }
    if ($snap.Version -lt 4) {
        throw "[ERROR] 期望 V4+ 快照格式，实际版本=$($snap.Version)"
    }
    $orders = @($snap.Entries | Where-Object { $_.Pinned } | ForEach-Object { "$($_.Text):$($_.PinOrder)" })
    Write-Host "[OK] $StageLabel 实测顺序准确: $($orders -join ' > ')" -ForegroundColor Green
}

# ── 隔离测试沙箱 ──────────────────────────────────────────────────────────────
$PipeToken = [Guid]::NewGuid().ToString("N").ToLowerInvariant()
$HarnessRoot = Join-Path $ProjectRoot "build\v1715-clip-pin-e2e-$PID"
$HarnessLocal = Join-Path $HarnessRoot "LocalAppData"
$HarnessRoaming = Join-Path $HarnessRoot "RoamingAppData"
$HarnessData = Join-Path $HarnessRoot "Tools3000Data"
$HarnessCfgDir = Join-Path $HarnessData "config"
$HarnessLogDir = Join-Path $HarnessData "logs"
$HarnessCfgPath = Join-Path $HarnessCfgDir "config.json"
$HarnessLogFile = Join-Path $HarnessLogDir ("{0}_host.log" -f $Namespace)
$HistoryPath = Join-Path $HarnessData "clipboard\history.t3k"
New-Item -ItemType Directory -Path $HarnessLocal, $HarnessRoaming, $HarnessData, $HarnessCfgDir, $HarnessLogDir -Force | Out-Null

$ClipHotkey = Get-FreeHotkey
[ClipPinOrderE2E]::EnablePerMonitorDpiV2()
$origClipboard = [ClipPinOrderE2E]::GetClipboardText()
$activeProc = $null

$ItemA = "T3K_PIN_ALPHA_$PID"
$ItemB = "T3K_PIN_BETA_$PID"
$ItemC = "T3K_PIN_GAMMA_$PID"

try {
    # =========================================================================
    # 阶段 1：启动隔离实例 (舒适卡片 116px) -> 采集 3 条剪贴板记录 -> 逐条置顶
    # =========================================================================
    Write-Host "[INFO] 阶段 1: 启动舒适卡片模式 (comfortable 116px) 并写入 3 条测试剪贴板内容..." -ForegroundColor Yellow
    $activeProc = Start-IsolatedInstance -Density "comfortable"

    foreach ($txt in @($ItemA, $ItemB, $ItemC)) {
        if (-not [ClipPinOrderE2E]::SetClipboardText($txt)) {
            throw "[ERROR] 写入系统剪贴板失败: $txt"
        }
        $null = Wait-SnapshotCondition -Desc "采集剪贴板条目 $txt" -Predicate {
            param($s)
            return (@($s.Entries | Where-Object { $_.Text -eq $txt }).Count -ge 1)
        }
        Start-Sleep -Milliseconds 120
    }
    Write-Host "[OK] 3 条测试条目已由真实监听管道采集并落盘 history.t3k" -ForegroundColor Green

    $clipHwnd = Show-ClipboardWindow -Proc $activeProc
    Start-Sleep -Milliseconds 300
    $mComf = Get-ClipLayoutMetrics -Hwnd $clipHwnd -BaseRowH 116.0 -IsCompact $false
    Write-Host ("[INFO] 舒适卡片布局指标: win={0:N0}x{1:N0} DIP, uiScale={2:N2}, listTop={3}, rowH={4}, handleX={5}" -f $mComf.WinWDip, $mComf.WinHDip, $mComf.UiScale, $mComf.ListTop, $mComf.RowH, $mComf.HandleX) -ForegroundColor Gray

    # 依次点击 row0/row1/row2 并按 Ctrl+P 置顶（初始未置顶顺序 [ItemC, ItemB, ItemA]）
    $pRow0 = DipToScreenPoint -Hwnd $clipHwnd -DipX 150 -DipY ($mComf.ListTop + 0.5 * $mComf.RowH)
    [ClipPinOrderE2E]::LeftClick($pRow0.X, $pRow0.Y)
    Start-Sleep -Milliseconds 200
    [ClipPinOrderE2E]::SendCombo([ClipPinOrderE2E]::VK_CONTROL, [ClipPinOrderE2E]::VK_P) # 置顶 ItemC (ord=1)
    Start-Sleep -Milliseconds 260

    $pRow1 = DipToScreenPoint -Hwnd $clipHwnd -DipX 150 -DipY ($mComf.ListTop + 1.5 * $mComf.RowH)
    [ClipPinOrderE2E]::LeftClick($pRow1.X, $pRow1.Y)
    Start-Sleep -Milliseconds 200
    [ClipPinOrderE2E]::SendCombo([ClipPinOrderE2E]::VK_CONTROL, [ClipPinOrderE2E]::VK_P) # 置顶 ItemB (ord=2)
    Start-Sleep -Milliseconds 260

    $pRow2 = DipToScreenPoint -Hwnd $clipHwnd -DipX 150 -DipY ($mComf.ListTop + 2.5 * $mComf.RowH)
    [ClipPinOrderE2E]::LeftClick($pRow2.X, $pRow2.Y)
    Start-Sleep -Milliseconds 200
    [ClipPinOrderE2E]::SendCombo([ClipPinOrderE2E]::VK_CONTROL, [ClipPinOrderE2E]::VK_P) # 置顶 ItemA (ord=3)
    Start-Sleep -Milliseconds 260

    # 后置顶自动居首：[ItemA, ItemB, ItemC]
    Assert-PinnedOrder -ExpectedTexts @($ItemA, $ItemB, $ItemC) -StageLabel "初始3条置顶(后置顶居首)"

    # =========================================================================
    # 阶段 2：舒适卡片模式 (116px) — 键盘 Alt+Home/Down/Up + 左侧独立拖拽把手实测
    # =========================================================================
    Write-Host "[INFO] 阶段 2: 舒适卡片模式验证 Alt+Home/Alt+Down/Alt+Up 键盘速调与左侧 6 点把手拖拽..." -ForegroundColor Yellow

    # 选中第 3 条 ItemC (row=2)，按 Alt+Home 一键移至最顶 -> [ItemC, ItemA, ItemB]
    [ClipPinOrderE2E]::LeftClick($pRow2.X, $pRow2.Y)
    Start-Sleep -Milliseconds 160
    [ClipPinOrderE2E]::SendCombo([ClipPinOrderE2E]::VK_MENU, [ClipPinOrderE2E]::VK_HOME)
    Assert-PinnedOrder -ExpectedTexts @($ItemC, $ItemA, $ItemB) -StageLabel "舒适卡片 Alt+Home 第3条一键移至最顶"

    # 焦点应已自动跟随 ItemC 到达第 0 行：紧接着按 Alt+Down 下移 -> [ItemA, ItemC, ItemB]
    Start-Sleep -Milliseconds 160
    [ClipPinOrderE2E]::SendCombo([ClipPinOrderE2E]::VK_MENU, [ClipPinOrderE2E]::VK_DOWN)
    Assert-PinnedOrder -ExpectedTexts @($ItemA, $ItemC, $ItemB) -StageLabel "舒适卡片 Alt+Down 焦点跟随下移一位"

    # 紧接着按 Alt+Up 上移回来 -> [ItemC, ItemA, ItemB]
    Start-Sleep -Milliseconds 160
    [ClipPinOrderE2E]::SendCombo([ClipPinOrderE2E]::VK_MENU, [ClipPinOrderE2E]::VK_UP)
    Assert-PinnedOrder -ExpectedTexts @($ItemC, $ItemA, $ItemB) -StageLabel "舒适卡片 Alt+Up 焦点跟随上移一位"

    # 左侧独立拖拽把手实测：摁住第 3 条 ItemB (row=2) 最左侧把手拖至第 0 行上半部
    $dragStartComf = DipToScreenPoint -Hwnd $clipHwnd -DipX $mComf.HandleX -DipY ($mComf.ListTop + 2.5 * $mComf.RowH)
    $dragEndComf   = DipToScreenPoint -Hwnd $clipHwnd -DipX $mComf.HandleX -DipY ($mComf.ListTop + 0.25 * $mComf.RowH)
    [ClipPinOrderE2E]::SmoothLeftDrag($dragStartComf.X, $dragStartComf.Y, $dragEndComf.X, $dragEndComf.Y, 16)
    Assert-PinnedOrder -ExpectedTexts @($ItemB, $ItemC, $ItemA) -StageLabel "舒适卡片左侧独立把手拖拽(第3条->第1位)"

    Stop-IsolatedInstance -Proc $activeProc
    $activeProc = $null

    # =========================================================================
    # 阶段 3：标准双行模式 (standard 68px) — 重启持久化 + 右键菜单「移至最顶」+ 左侧把手拖拽
    # =========================================================================
    Write-Host "[INFO] 阶段 3: 切换标准双行模式 (standard 68px) 并验证右键菜单与左侧把手..." -ForegroundColor Yellow
    $activeProc = Start-IsolatedInstance -Density "standard"
    Assert-PinnedOrder -ExpectedTexts @($ItemB, $ItemC, $ItemA) -StageLabel "重启后(标准双行)持久化保持"

    $clipHwnd = Show-ClipboardWindow -Proc $activeProc
    Start-Sleep -Milliseconds 250
    $mStd = Get-ClipLayoutMetrics -Hwnd $clipHwnd -BaseRowH 68.0 -IsCompact $false

    # 右键点击第 3 条 ItemA (row=2) 主体唤起菜单，再点击「移至最顶」
    $stdRow2ClickY = $mStd.ListTop + 2.5 * $mStd.RowH
    $pStdRow2 = DipToScreenPoint -Hwnd $clipHwnd -DipX 150 -DipY $stdRow2ClickY
    [ClipPinOrderE2E]::RightClick($pStdRow2.X, $pStdRow2.Y)
    Start-Sleep -Milliseconds 280

    $menuRowH = [Math]::Round(30.0 * $mStd.UiScale)
    $menuTotalH = 12.0 + 10.0 * $menuRowH + 13.0 * 2.0 + 12.0
    $menuTopDip = [Math]::Min($stdRow2ClickY, [Math]::Max(8.0, $mStd.WinHDip - $menuTotalH - 8.0))
    $moveTopOffsetY = 6.0 + 6.0 * $menuRowH + 9.0 * 2.0 + 0.5 * $menuRowH
    $pMenuMoveTop = DipToScreenPoint -Hwnd $clipHwnd -DipX 230 -DipY ($menuTopDip + $moveTopOffsetY)
    [ClipPinOrderE2E]::LeftClick($pMenuMoveTop.X, $pMenuMoveTop.Y)
    Assert-PinnedOrder -ExpectedTexts @($ItemA, $ItemB, $ItemC) -StageLabel "标准双行右键菜单「移至最顶」(第3条->第1位)"

    # 标准双行左侧把手拖拽：把第 3 条 ItemC (row=2) 拖至第 0 行上半部 -> [ItemC, ItemA, ItemB]
    Start-Sleep -Milliseconds 180
    $dragStartStd = DipToScreenPoint -Hwnd $clipHwnd -DipX $mStd.HandleX -DipY ($mStd.ListTop + 2.5 * $mStd.RowH)
    $dragEndStd   = DipToScreenPoint -Hwnd $clipHwnd -DipX $mStd.HandleX -DipY ($mStd.ListTop + 0.25 * $mStd.RowH)
    [ClipPinOrderE2E]::SmoothLeftDrag($dragStartStd.X, $dragStartStd.Y, $dragEndStd.X, $dragEndStd.Y, 14)
    Assert-PinnedOrder -ExpectedTexts @($ItemC, $ItemA, $ItemB) -StageLabel "标准双行左侧独立把手拖拽(第3条->第1位)"

    Stop-IsolatedInstance -Proc $activeProc
    $activeProc = $null

    # =========================================================================
    # 阶段 4：紧凑单行模式 (compact 34px) — 重启持久化 + 左侧把手拖拽 + Alt+Down + 复用第2条顺序不乱
    # =========================================================================
    Write-Host "[INFO] 阶段 4: 切换紧凑单行模式 (compact 34px) 并验证拖拽、微调与复用稳定..." -ForegroundColor Yellow
    $activeProc = Start-IsolatedInstance -Density "compact"
    Assert-PinnedOrder -ExpectedTexts @($ItemC, $ItemA, $ItemB) -StageLabel "重启后(紧凑单行)持久化保持"

    $clipHwnd = Show-ClipboardWindow -Proc $activeProc
    Start-Sleep -Milliseconds 250
    $mCmp = Get-ClipLayoutMetrics -Hwnd $clipHwnd -BaseRowH 34.0 -IsCompact $true

    # 紧凑单行左侧把手拖拽：把第 3 条 ItemB (row=2) 拖至第 0 行上半部 -> [ItemB, ItemC, ItemA]
    $dragStartCmp = DipToScreenPoint -Hwnd $clipHwnd -DipX $mCmp.HandleX -DipY ($mCmp.ListTop + 2.5 * $mCmp.RowH)
    $dragEndCmp   = DipToScreenPoint -Hwnd $clipHwnd -DipX $mCmp.HandleX -DipY ($mCmp.ListTop + 0.25 * $mCmp.RowH)
    [ClipPinOrderE2E]::SmoothLeftDrag($dragStartCmp.X, $dragStartCmp.Y, $dragEndCmp.X, $dragEndCmp.Y, 12)
    Assert-PinnedOrder -ExpectedTexts @($ItemB, $ItemC, $ItemA) -StageLabel "紧凑单行左侧独立把手拖拽(第3条->第1位)"

    # 紧凑单行 Alt+Down 微调：焦点已跟随 ItemB 在第 0 行 -> 下移至第 2 位 -> [ItemC, ItemB, ItemA]
    Start-Sleep -Milliseconds 180
    [ClipPinOrderE2E]::SendCombo([ClipPinOrderE2E]::VK_MENU, [ClipPinOrderE2E]::VK_DOWN)
    Assert-PinnedOrder -ExpectedTexts @($ItemC, $ItemB, $ItemA) -StageLabel "紧凑单行 Alt+Down 焦点跟随下移"

    # 复用第 2 条 (ItemB)：按 Enter 写回系统剪贴板（此时 promoteOnPaste=true 触发 touch_item），
    # 再主动用系统剪贴板重复制 ItemB 触发去重更新 updated_ms -> 断言置顶顺序纹丝不动！
    Start-Sleep -Milliseconds 180
    [ClipPinOrderE2E]::SendKey([ClipPinOrderE2E]::VK_RETURN)
    Start-Sleep -Milliseconds 320
    $clipAfterEnter = [ClipPinOrderE2E]::GetClipboardText()
    if ($clipAfterEnter -ne $ItemB) {
        throw "[ERROR] 回车复用第 2 条置顶项失败：期望系统剪贴板='$ItemB'，实际='$clipAfterEnter'"
    }
    Write-Host "[OK] 回车复用第 2 条置顶项成功写回系统剪贴板: $clipAfterEnter" -ForegroundColor Green

    # 再通过外部复制动作命中第 3 条 ItemA，验证 updated_ms 刷新也绝不篡改 pin_order
    [void][ClipPinOrderE2E]::SetClipboardText($ItemA)
    Start-Sleep -Milliseconds 450
    Assert-PinnedOrder -ExpectedTexts @($ItemC, $ItemB, $ItemA) -StageLabel "复用第2条及重复制第3条后置顶顺序纹丝不动"

    Stop-IsolatedInstance -Proc $activeProc
    $activeProc = $null

    # =========================================================================
    # 阶段 5：最终冷重启持久化验证
    # =========================================================================
    Write-Host "[INFO] 阶段 5: 最终冷重启验证自定义置顶顺序 100% 持久化保持..." -ForegroundColor Yellow
    $activeProc = Start-IsolatedInstance -Density "comfortable"
    Assert-PinnedOrder -ExpectedTexts @($ItemC, $ItemB, $ItemA) -StageLabel "最终冷重启磁盘快照100%持久化保持"
    $clipHwnd = Show-ClipboardWindow -Proc $activeProc
    Write-Host "[OK] 冷重启后剪贴板窗口正常呼出渲染 (hwnd=0x$($clipHwnd.ToInt64().ToString('X')))" -ForegroundColor Green

    Stop-IsolatedInstance -Proc $activeProc
    $activeProc = $null

    Write-Host "===============================================================================" -ForegroundColor Green
    Write-Host "[OK] Tools3000 v1.7.15 #81 剪贴板多条置顶自定义排序实机 E2E 全部通过!" -ForegroundColor Green
    Write-Host "===============================================================================" -ForegroundColor Green
} finally {
    if ($null -ne $activeProc) {
        Stop-IsolatedInstance -Proc $activeProc
    }
    if ($null -ne $origClipboard) {
        [void][ClipPinOrderE2E]::SetClipboardText($origClipboard)
    }
    if (Test-Path -LiteralPath $HarnessRoot) {
        Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
