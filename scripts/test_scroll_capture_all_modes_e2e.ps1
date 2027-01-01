# -----------------------------------------------------------------------------
# test_scroll_capture_all_modes_e2e.ps1 — 长截图新交互全模式（1键直进手动 / 控制栏自动开关 / 实时切换横向自动 / 全向2D+Ctrl+Z撤回）实机 E2E 门禁
# -----------------------------------------------------------------------------
# @t3k-e2e-id: scroll-capture-all-modes
# @t3k-e2e-tier: release
# @t3k-e2e-order: 44
# @t3k-e2e-depends: t3k-app, t3k-overlay-host, t3k-capture-grab, t3k-capture-scroll
# @t3k-e2e-paths: crates/t3k-capture-scroll, crates/t3k-capture-grab, crates/t3k-overlay-host, scripts/test_scroll_capture_all_modes_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 1键直进纵向手动、悬浮控制栏独立自动滚动开关、实时切换横向并触发双通道横向自动滚动、以及带固定UI干扰的2D全向与Ctrl+Z撤回实机 E2E
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 长截图全模式 (1键直进 / 独立自动开关 / 横向自动 / 全向+撤回) 实机 E2E " -ForegroundColor Cyan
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
    foreach ($asmName in @("System.Drawing.Common", "System.Drawing.Primitives", "System.Windows.Forms", "System.Windows.Forms.Primitives", "System.ComponentModel.Primitives", "UIAutomationClient", "UIAutomationTypes")) {
        try { [void][System.Reflection.Assembly]::Load($asmName) } catch {}
    }
} else {
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -AssemblyName System.Drawing
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
}

$refMap = @{}
if (Test-Path "$PSHOME\ref") {
    foreach ($dll in (Get-ChildItem "$PSHOME\ref" -Filter "*.dll" -File)) {
        $refMap[$dll.Name.ToLowerInvariant()] = $dll.FullName
    }
}
foreach ($asm in @(
    [System.Windows.Forms.Form].Assembly,
    [System.Drawing.Bitmap].Assembly,
    [System.Drawing.Point].Assembly,
    [System.ComponentModel.Component].Assembly
)) {
    if ($asm.Location) {
        $fn = [System.IO.Path]::GetFileName($asm.Location).ToLowerInvariant()
        if (-not $refMap.ContainsKey($fn)) { $refMap[$fn] = $asm.Location }
    }
    foreach ($ra in $asm.GetReferencedAssemblies()) {
        try {
            $loaded = [System.Reflection.Assembly]::Load($ra)
            if ($loaded.Location) {
                $fn = [System.IO.Path]::GetFileName($loaded.Location).ToLowerInvariant()
                if (-not $refMap.ContainsKey($fn)) { $refMap[$fn] = $loaded.Location }
            }
        } catch {}
    }
}
foreach ($loaded in [AppDomain]::CurrentDomain.GetAssemblies()) {
    if (-not $loaded.IsDynamic -and -not [string]::IsNullOrWhiteSpace($loaded.Location) -and ($loaded.GetName().Name -like "System.Private.Windows.*" -or $loaded.GetName().Name -like "System.Drawing*" -or $loaded.GetName().Name -like "System.Windows.Forms*")) {
        $fn = [System.IO.Path]::GetFileName($loaded.Location).ToLowerInvariant()
        if (-not $refMap.ContainsKey($fn)) { $refMap[$fn] = $loaded.Location }
    }
}
$winFormsRefs = @($refMap.Values)

Add-Type -ReferencedAssemblies $winFormsRefs @"
using System;
using System.Text;
using System.Drawing;
using System.Windows.Forms;
using System.Runtime.InteropServices;
using System.Threading;

public sealed class ScrollTargetCanvasForm : Form {
    public int OffsetX = 0;
    public int OffsetY = 0;
    private readonly Bitmap _doc;
    private const int WM_MOUSEHWHEEL = 0x020E;

    protected override bool ShowWithoutActivation { get { return true; } }

    protected override CreateParams CreateParams {
        get {
            CreateParams cp = base.CreateParams;
            cp.ExStyle |= 0x00000008; // WS_EX_TOPMOST（避免后台进程 Form.Show 触发 Foreground Lock 剥离置顶）
            return cp;
        }
    }

    public ScrollTargetCanvasForm() {
        DoubleBuffered = true;
        FormBorderStyle = FormBorderStyle.None;
        StartPosition = FormStartPosition.Manual;
        Bounds = new Rectangle(180, 120, 620, 440);
        Text = "Tools3000_ScrollTargetCanvas";

        // 构造 1600x1600 高纹理 2D 网格文档（含唯一编号色块与文字行，绝无重复纯白区）
        _doc = new Bitmap(1600, 1600);
        using (var g = Graphics.FromImage(_doc)) {
            g.Clear(Color.FromArgb(248, 250, 253));
            using (var gridPen = new Pen(Color.FromArgb(212, 220, 232), 1))
            using (var font = new Font("Consolas", 13f, FontStyle.Bold))
            using (var textBrush = new SolidBrush(Color.FromArgb(28, 34, 46))) {
                for (int y = 0; y < 1600; y += 44) g.DrawLine(gridPen, 0, y, 1600, y);
                for (int x = 0; x < 1600; x += 120) g.DrawLine(gridPen, x, 0, x, 1600);
                for (int r = 0; r < 34; r++) {
                    for (int c = 0; c < 12; c++) {
                        int px = c * 130 + 12;
                        int py = r * 44 + 8;
                        int hash = (r * 37 + c * 91) % 210;
                        using (var chip = new SolidBrush(Color.FromArgb((hash * 3) % 200 + 30, (hash * 5) % 200 + 30, (hash * 7) % 200 + 30))) {
                            g.FillRectangle(chip, px, py, 20, 24);
                        }
                        g.DrawString(string.Format("R{0:D2}C{1:D2}", r, c), font, textBrush, px + 26, py + 2);
                    }
                }
            }
        }
    }

    public void ResetScroll() {
        OffsetX = 0;
        OffsetY = 0;
        Invalidate();
        Update();
    }

    public void PanBy(int dx, int dy) {
        OffsetX = Math.Max(0, Math.Min(920, OffsetX + dx));
        OffsetY = Math.Max(0, Math.Min(1100, OffsetY + dy));
        Invalidate();
        Update();
    }

    protected override void OnMouseWheel(MouseEventArgs e) {
        base.OnMouseWheel(e);
        int step = (e.Delta < 0) ? 110 : -110;
        if ((Control.ModifierKeys & Keys.Shift) != 0) {
            PanBy(step, 0);
        } else {
            PanBy(0, step);
        }
    }

    protected override void WndProc(ref Message m) {
        if (m.Msg == WM_MOUSEHWHEEL) {
            short delta = unchecked((short)((m.WParam.ToInt64() >> 16) & 0xFFFF));
            int step = (delta > 0) ? 120 : -120;
            PanBy(step, 0);
            m.Result = IntPtr.Zero;
            return;
        }
        base.WndProc(ref m);
    }

    protected override void OnPaint(PaintEventArgs e) {
        var g = e.Graphics;
        g.DrawImage(_doc, new Rectangle(0, 0, Width, Height),
                    new Rectangle(OffsetX, OffsetY, Width, Height), GraphicsUnit.Pixel);
        // 真实复刻网页顶部 40px 固定吸顶栏 + 右下角固定悬浮控件（专门测试抗固定 UI 干扰能力）
        using (var navBg = new SolidBrush(Color.FromArgb(30, 35, 44)))
        using (var navFg = new SolidBrush(Color.White))
        using (var fnt = new Font("Segoe UI", 10f, FontStyle.Bold)) {
            g.FillRectangle(navBg, 0, 0, Width, 40);
            g.DrawString("FIXED STICKY HEADER · TOOLS3000 E2E", fnt, navFg, 14, 11);
        }
        using (var fabBg = new SolidBrush(Color.FromArgb(240, 244, 250)))
        using (var fabPen = new Pen(Color.FromArgb(148, 163, 184), 1))
        using (var fabFg = new SolidBrush(Color.FromArgb(30, 41, 59)))
        using (var fnt = new Font("Consolas", 11f, FontStyle.Bold)) {
            g.FillRectangle(fabBg, Width - 62, Height - 52, 50, 40);
            g.DrawRectangle(fabPen, Width - 62, Height - 52, 50, 40);
            g.DrawString("+/-", fnt, fabFg, Width - 52, Height - 41);
        }
    }

    protected override void Dispose(bool disposing) {
        if (disposing) _doc.Dispose();
        base.Dispose(disposing);
    }
}

public static class ScrollE2ENative {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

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
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint modifiers, uint vk);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll", SetLastError=true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(System.Drawing.Point pt);
    [DllImport("user32.dll", SetLastError=true)] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    public const uint SWP_NOACTIVATE = 0x0010;
    public const uint SWP_SHOWWINDOW = 0x0040;

    public static void EnsureTopMostNoActivate(IntPtr hwnd, int x, int y, int w, int h) {
        ShowWindow(hwnd, 4); // SW_SHOWNOACTIVATE
        SetWindowPos(hwnd, (IntPtr)(-1), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }

    public static void DragScreenRectOnOverlay(IntPtr overlayHwnd, int sx1, int sy1, int sx2, int sy2, int steps) {
        RECT r;
        int ox = 0, oy = 0;
        if (GetWindowRect(overlayHwnd, out r)) {
            ox = r.Left;
            oy = r.Top;
        }
        DragClientMouse(overlayHwnd, sx1 - ox, sy1 - oy, sx2 - ox, sy2 - oy, steps);
    }

    public const uint WM_MOUSEMOVE = 0x0200;
    public const uint WM_LBUTTONDOWN = 0x0201;
    public const uint WM_LBUTTONUP = 0x0202;
    public const uint WM_HOTKEY = 0x0312;
    public const uint WM_ACCESSIBILITY_INVOKE_TOOLBAR = 0x804A;
    public const uint WM_QUERY_SCROLL_CTRL_BTN_CENTER = 0x8052;
    public const int MK_LBUTTON = 0x0001;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    public const uint MOUSEEVENTF_LEFTUP = 0x0004;
    public const uint MOUSEEVENTF_WHEEL = 0x0800;

    public static IntPtr MakeLParam(int x, int y) {
        return (IntPtr)((y << 16) | (x & 0xFFFF));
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
        bool isMsgWindow = (className == "Tools3000_MessageWindow");
        var tree = isMsgWindow ? null : GetProcessTreeSet(pid);
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint p = 0;
            GetWindowThreadProcessId(h, out p);
            if (isMsgWindow ? (p != pid) : (!tree.Contains(p))) return true;
            if (requireVisible && !IsWindowVisible(h)) return true;
            var sb = new StringBuilder(128);
            GetClassNameW(h, sb, sb.Capacity);
            string actual = sb.ToString();
            if (actual == className ||
                (isMsgWindow && actual.IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0)) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static void DragClientMouse(IntPtr hwnd, int x1, int y1, int x2, int y2, int steps) {
        PostMessageW(hwnd, WM_MOUSEMOVE, IntPtr.Zero, MakeLParam(x1, y1));
        Thread.Sleep(30);
        PostMessageW(hwnd, WM_LBUTTONDOWN, (IntPtr)MK_LBUTTON, MakeLParam(x1, y1));
        Thread.Sleep(40);
        for (int i = 1; i <= steps; i++) {
            int cx = x1 + ((x2 - x1) * i) / steps;
            int cy = y1 + ((y2 - y1) * i) / steps;
            PostMessageW(hwnd, WM_MOUSEMOVE, (IntPtr)MK_LBUTTON, MakeLParam(cx, cy));
            Thread.Sleep(12);
        }
        PostMessageW(hwnd, WM_LBUTTONUP, IntPtr.Zero, MakeLParam(x2, y2));
        Thread.Sleep(90);
    }

    public static void TapKey(ushort vk) {
        INPUT[] pair = new INPUT[2];
        pair[0].type = 1; pair[0].ki.wVk = vk;
        pair[1].type = 1; pair[1].ki.wVk = vk; pair[1].ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(2, pair, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(40);
    }

    public static void TapChord(ushort modVk, ushort keyVk) {
        HoldModifier(modVk, true);
        try {
            TapKey(keyVk);
        } finally {
            HoldModifier(modVk, false);
        }
    }

    public static void SendRealLeftClick() {
        INPUT[] down = new INPUT[1];
        down[0].type = 0;
        down[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
        SendInput(1, down, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(35);
        INPUT[] up = new INPUT[1];
        up[0].type = 0;
        up[0].mi.dwFlags = MOUSEEVENTF_LEFTUP;
        SendInput(1, up, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(70);
    }

    public static void HoldModifier(ushort vk, bool down) {
        INPUT[] arr = new INPUT[1];
        arr[0].type = 1; arr[0].ki.wVk = vk;
        arr[0].ki.dwFlags = down ? 0u : KEYEVENTF_KEYUP;
        SendInput(1, arr, Marshal.SizeOf(typeof(INPUT)));
        Thread.Sleep(25);
    }

    public static void SendWheel(int delta) {
        INPUT[] arr = new INPUT[1];
        arr[0].type = 0; arr[0].mi.dwFlags = MOUSEEVENTF_WHEEL;
        arr[0].mi.mouseData = unchecked((uint)delta);
        SendInput(1, arr, Marshal.SizeOf(typeof(INPUT)));
    }
}
"@

try { [void][ScrollE2ENative]::SetProcessDpiAwarenessContext([IntPtr](-4)) } catch {}

function Get-FreeScreenshotHotkey {
    $mods = 0x0001 -bor 0x0002 -bor 0x0004 -bor 0x4000
    foreach ($cand in @(
        @{ Text = "Ctrl+Alt+Shift+F9"; Vk = 0x78 },
        @{ Text = "Ctrl+Alt+Shift+F8"; Vk = 0x77 },
        @{ Text = "Ctrl+Alt+Shift+F7"; Vk = 0x76 },
        @{ Text = "Ctrl+Alt+Shift+F6"; Vk = 0x75 }
    )) {
        if ([ScrollE2ENative]::RegisterHotKey([IntPtr]::Zero, 0x7401, $mods, $cand.Vk)) {
            [void][ScrollE2ENative]::UnregisterHotKey([IntPtr]::Zero, 0x7401)
            return $cand
        }
    }
    throw "[ERROR] 无法分配空闲截图全局热键。"
}

function Get-LogTextSafe([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "" }
    try {
        $fs = [System.IO.FileStream]::new($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
        $txt = $sr.ReadToEnd()
        $sr.Dispose(); $fs.Dispose()
        return $txt
    } catch { return "" }
}

function Wait-ForClass([uint32]$TargetPid, [string]$ClassName, [int]$TimeoutMs = 5000, [bool]$Visible = $true) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        [System.Windows.Forms.Application]::DoEvents()
        $h = [ScrollE2ENative]::FindByClassForProcess($ClassName, $TargetPid, $Visible)
        if ($h -ne [IntPtr]::Zero) { return $h }
        Start-Sleep -Milliseconds 40
    }
    return [IntPtr]::Zero
}

function Pump-Sleep([int]$Ms) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $Ms) {
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 20
    }
}

function Click-ScrollControlButton([uint32]$TargetPid, [int]$SlotIndex) {
    $barHwnd = Wait-ForClass -TargetPid $TargetPid -ClassName "Tools3000_ScrollCaptureControlBar" -TimeoutMs 4000
    if ($barHwnd -eq [IntPtr]::Zero) {
        throw "[ERROR] 未找到长截图悬浮控制栏 Tools3000_ScrollCaptureControlBar"
    }
    $barRect = New-Object ScrollE2ENative+RECT
    [void][ScrollE2ENative]::GetWindowRect($barHwnd, [ref]$barRect)
    $packed = [ScrollE2ENative]::SendMessageW($barHwnd, [ScrollE2ENative]::WM_QUERY_SCROLL_CTRL_BTN_CENTER, [IntPtr]$SlotIndex, [IntPtr]::Zero).ToInt64()
    if ($packed -eq 0) {
        throw "[ERROR] 控制栏尚未完成布局，无法获取按钮 slot=$SlotIndex 坐标"
    }
    $cx = [int]($packed -band 0xFFFF)
    $cy = [int](($packed -shr 16) -band 0xFFFF)
    $sx = $barRect.Left + $cx
    $sy = $barRect.Top + $cy
    $hitAtBtn = [ScrollE2ENative]::WindowFromPoint([System.Drawing.Point]::new($sx, $sy))
    Write-Host "[INFO] Click-ScrollControlButton slot=$SlotIndex barHwnd=$barHwnd bar=($($barRect.Left),$($barRect.Top),$($barRect.Right),$($barRect.Bottom)) click=($sx,$sy) hit=$hitAtBtn" -ForegroundColor DarkGray
    [void][ScrollE2ENative]::SetCursorPos($sx, $sy)
    Pump-Sleep 60
    [ScrollE2ENative]::SendRealLeftClick()
    Pump-Sleep 120
}

function Select-ControlBarDirection([uint32]$TargetPid, [int]$DirectionItemIndex) {
    # 0=纵向, 1=横向, 2=全向
    Click-ScrollControlButton -TargetPid $TargetPid -SlotIndex 0
    $popHwnd = Wait-ForClass -TargetPid $TargetPid -ClassName "Tools3000_ScrollPopover" -TimeoutMs 3000
    if ($popHwnd -eq [IntPtr]::Zero) {
        throw "[ERROR] 点击方向切换胶囊后未弹出玻璃菜单 Tools3000_ScrollPopover"
    }
    $popRect = New-Object ScrollE2ENative+RECT
    [void][ScrollE2ENative]::GetWindowRect($popHwnd, [ref]$popRect)
    $popW = $popRect.Right - $popRect.Left
    $popH = $popRect.Bottom - $popRect.Top
    # 方向 Popover 固定 3 行等高 (padY=6, rowH=30, totalH=102)
    $relY = (6.0 + ($DirectionItemIndex + 0.5) * 30.0) / 102.0
    $sx = $popRect.Left + [int]($popW * 0.5)
    $sy = $popRect.Top + [int]($popH * $relY)
    [void][ScrollE2ENative]::SetCursorPos($sx, $sy)
    Pump-Sleep 60
    [ScrollE2ENative]::SendRealLeftClick()
    Pump-Sleep 180
}

$hk = Get-FreeScreenshotHotkey
$origCursor = [System.Windows.Forms.Cursor]::Position
$canvasForm = $null
$HarnessRoot = Join-Path $ProjectRoot "build\scroll-capture-modes-e2e-$PID"

function Invoke-ScrollModeSession {
    param(
        [string]$ModeLabel,
        [bool]$ScrollAutoStart = $false,
        [scriptblock]$DriveAction,
        [int]$MinExpectedWidth,
        [int]$MinExpectedHeight
    )

    Write-Host "`n── 验证模式: $ModeLabel ──" -ForegroundColor Cyan
    $subRoot = Join-Path $HarnessRoot ($ModeLabel -replace '[^a-zA-Z0-9_-]', '_')
    $localDir = Join-Path $subRoot "LocalAppData"
    $roamDir  = Join-Path $subRoot "RoamingAppData"
    $dataDir  = Join-Path $subRoot "Tools3000Data"
    $cfgDir   = Join-Path $dataDir "config"
    $logDir   = Join-Path $dataDir "logs"
    $shotsDir = Join-Path $subRoot "Shots"
    New-Item -ItemType Directory -Path $localDir, $roamDir, $dataDir, $cfgDir, $logDir, $shotsDir -Force | Out-Null

    $cfg = @{
        plugins = @{
            capture = @{ enabled = $true }
            gesture = @{ enabled = $false }
            keycast = @{ enabled = $false }
        }
        hotkeys = @{ Screenshot = $hk.Text }
        capture = @{
            format = "png"
            saveToFile = $true
            copyToClipboard = $true
            saveDirectory = $shotsDir
            autoBypassFullscreen = $false
            autoDetectWindow = $false
            beautyShellEnabled = $false
            scrollAutoStart = $ScrollAutoStart
            scrollShowEditorOnFinish = $false
        }
    } | ConvertTo-Json -Depth 6
    [System.IO.File]::WriteAllText((Join-Path $cfgDir "config.json"), $cfg, [System.Text.UTF8Encoding]::new($false))

    $canvasForm.ResetScroll()
    [ScrollE2ENative]::EnsureTopMostNoActivate($canvasForm.Handle, $canvasForm.Left, $canvasForm.Top, $canvasForm.Width, $canvasForm.Height)
    Pump-Sleep 80
    $probePt = [System.Drawing.Point]::new($canvasForm.Left + 280, $canvasForm.Top + 200)
    $hitHwnd = [ScrollE2ENative]::WindowFromPoint($probePt)
    if ($hitHwnd -ne $canvasForm.Handle) {
        throw "[$ModeLabel] 靶窗未处于屏幕最顶层 (WindowFromPoint=$hitHwnd, 期望=$($canvasForm.Handle))，中止以防误拍桌面背景窗口。"
    }
    [void][ScrollE2ENative]::SetCursorPos($canvasForm.Left + 280, $canvasForm.Top + 200)
    Pump-Sleep 60
    [ScrollE2ENative]::SendRealLeftClick()
    Pump-Sleep 120

    $proc = $null
    try {
        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $ExePath
        $psi.WorkingDirectory = (Split-Path -Parent $ExePath)
        $psi.UseShellExecute = $false
        $psi.Arguments = "--silent --no-elevate --force-portable-search-service --lifecycle-test-instance --namespace $Namespace"
        $psi.EnvironmentVariables["LOCALAPPDATA"] = $localDir
        $psi.EnvironmentVariables["APPDATA"] = $roamDir
        $psi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
        $psi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $dataDir
        $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $dataDir
        $psi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
        $psi.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
        $psi.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
        $psi.EnvironmentVariables["TOOLS3000_DISABLE_UPDATE_CHECK"] = "1"
        $proc = [System.Diagnostics.Process]::Start($psi)
        $targetPid = [uint32]$proc.Id
        $logFile = Join-Path $logDir ("{0}_host.log" -f $Namespace)

        $hkId = -1
        for ($i = 0; $i -lt 60; $i++) {
            Pump-Sleep 80
            $resolvedLog = if (Test-Path -LiteralPath $logFile) { $logFile } else {
                $any = Get-ChildItem -LiteralPath $logDir -Filter "*.log" -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
                if ($any) { $any.FullName } else { $logFile }
            }
            $txt = Get-LogTextSafe $resolvedLog
            $m = [regex]::Matches($txt, 'name=Screenshot,\s*def=.*\bid=(\d+)')
            if ($m.Count -gt 0) { $hkId = [int]$m[$m.Count - 1].Groups[1].Value; break }
        }
        if ($hkId -lt 0) { throw "[$ModeLabel] 未检测到 Screenshot 热键注册。" }

        $msgWnd = [ScrollE2ENative]::FindByClassForProcess("Tools3000_MessageWindow", $targetPid, $false)
        [void][ScrollE2ENative]::PostMessageW($msgWnd, [ScrollE2ENative]::WM_HOTKEY, [IntPtr]$hkId, [IntPtr]::Zero)
        $overlay = Wait-ForClass -TargetPid $targetPid -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
        if ($overlay -eq [IntPtr]::Zero) { throw "[$ModeLabel] 截图覆盖层未弹出。" }
        Pump-Sleep 140

        # 框选靶窗中央 520x340（包含固定吸顶栏和右下角 FAB）
        $x1 = $canvasForm.Left + 40
        $y1 = $canvasForm.Top + 10
        $x2 = $canvasForm.Left + 560
        $y2 = $canvasForm.Top + 350
        [ScrollE2ENative]::DragScreenRectOnOverlay($overlay, $x1, $y1, $x2, $y2, 10)

        # 全新 1 键直入长截图（零进入前下拉菜单，直接点工具栏长截图按钮立刻进入）
        [void][ScrollE2ENative]::SendMessageW($overlay, [ScrollE2ENative]::WM_ACCESSIBILITY_INVOKE_TOOLBAR, [IntPtr]13, [IntPtr]::Zero)

        $scOverlay = Wait-ForClass -TargetPid $targetPid -ClassName "Tools3000_ScrollCaptureOverlay" -TimeoutMs 5000
        if ($scOverlay -eq [IntPtr]::Zero) {
            $tail = Get-LogTextSafe $logFile
            if ($tail.Length -gt 1200) { $tail = $tail.Substring($tail.Length - 1200) }
            throw "[$ModeLabel] 长截图覆盖层 Tools3000_ScrollCaptureOverlay 未出现！日志尾部:`n$tail"
        }
        $ctrlBar = Wait-ForClass -TargetPid $targetPid -ClassName "Tools3000_ScrollCaptureControlBar" -TimeoutMs 4000
        if ($ctrlBar -eq [IntPtr]::Zero) {
            throw "[$ModeLabel] 紧凑悬浮控制栏 Tools3000_ScrollCaptureControlBar 未出现！"
        }

        [void][ScrollE2ENative]::SetCursorPos($canvasForm.Left + 280, $canvasForm.Top + 200)
        Pump-Sleep 260

        # 执行各模式真实控制栏操作与滚动/平移驱动
        & $DriveAction $targetPid
        Write-Host "[INFO] [$ModeLabel] 靶窗滚动/平移终态: Offset=($($canvasForm.OffsetX), $($canvasForm.OffsetY))" -ForegroundColor Gray

        Pump-Sleep 350
        [ScrollE2ENative]::TapKey(0x0D)

        Pump-Sleep 400
        $edWnd = [ScrollE2ENative]::FindByClassForProcess("Tools3000_CaptureOverlay", $targetPid, $true)
        if ($edWnd -ne [IntPtr]::Zero) {
            [ScrollE2ENative]::TapKey(0x0D)
        }

        $png = $null
        for ($w = 0; $w -lt 45; $w++) {
            Pump-Sleep 100
            $png = Get-ChildItem -LiteralPath $shotsDir -Filter "*.png" -File -ErrorAction SilentlyContinue | Select-Object -First 1
            if ($png -and $png.Length -gt 512) { break }
        }
        if (-not $png) {
            $tail = (Get-LogTextSafe $logFile)
            if ($tail.Length -gt 1200) { $tail = $tail.Substring($tail.Length - 1200) }
            throw "[$ModeLabel] 完成长截图后未产出 PNG 文件！日志尾部:`n$tail"
        }

        $bmp = [System.Drawing.Bitmap]::new($png.FullName)
        $wOut = $bmp.Width
        $hOut = $bmp.Height
        $bmp.Dispose()
        Write-Host "[INFO] [$ModeLabel] 产出实拍长图尺寸: ${wOut}x${hOut} ($($png.Length) bytes)" -ForegroundColor Gray
        if ($wOut -lt $MinExpectedWidth -or $hOut -lt $MinExpectedHeight) {
            $tail = Get-LogTextSafe $logFile
            if ($tail.Length -gt 1200) { $tail = $tail.Substring($tail.Length - 1200) }
            throw "[$ModeLabel] 拼接尺寸未达标！期望 >= ${MinExpectedWidth}x${MinExpectedHeight}，实际 ${wOut}x${hOut}`n日志尾部:`n$tail"
        }
        Write-Host "[OK] [$ModeLabel] 实机拼接验证通过 (${wOut}x${hOut})！" -ForegroundColor Green
    } finally {
        if ($proc -and -not $proc.HasExited) {
            try { $proc.Kill($true) } catch {}
            try { $proc.WaitForExit(3000) | Out-Null } catch {}
        }
    }
}

try {
    $canvasForm = New-Object ScrollTargetCanvasForm
    $canvasForm.Show()
    Pump-Sleep 200

    # 1. 默认 1 键直进纵向手动就绪态（scrollAutoStart=false）-> 真实物理滚轮向下扩高
    Invoke-ScrollModeSession -ModeLabel "VerticalManualDirect" -ScrollAutoStart $false -MinExpectedWidth 500 -MinExpectedHeight 520 -DriveAction {
        param([uint32]$targetPid)
        for ($s = 0; $s -lt 4; $s++) {
            [ScrollE2ENative]::SendWheel(-120)
            Pump-Sleep 280
        }
    }

    # 2. 默认 1 键直进后，真实点击紧凑悬浮控制栏的独立自动滚动开关 [AutoDown] (slot 1) -> 自动向下拼接
    Invoke-ScrollModeSession -ModeLabel "VerticalAutoToggle" -ScrollAutoStart $false -MinExpectedWidth 500 -MinExpectedHeight 520 -DriveAction {
        param([uint32]$targetPid)
        Click-ScrollControlButton -TargetPid $targetPid -SlotIndex 1
        [void][ScrollE2ENative]::SetCursorPos($canvasForm.Left + 280, $canvasForm.Top + 200)
        Pump-Sleep 1950
    }

    # 3. 控制栏方向切换胶囊 [↕ 纵向 ⌄] -> 实时切换至「横向」-> 点击独立自动滚动开关 [AutoRight] -> 验证双通道横向自动滚动
    Invoke-ScrollModeSession -ModeLabel "HorizontalLiveSwitchAndAuto" -ScrollAutoStart $false -MinExpectedWidth 720 -MinExpectedHeight 320 -DriveAction {
        param([uint32]$targetPid)
        Select-ControlBarDirection -TargetPid $targetPid -DirectionItemIndex 1
        Click-ScrollControlButton -TargetPid $targetPid -SlotIndex 1
        [void][ScrollE2ENative]::SetCursorPos($canvasForm.Left + 340, $canvasForm.Top + 200)
        Pump-Sleep 1900
        if ($canvasForm.OffsetX -lt 200) {
            throw "[HorizontalLiveSwitchAndAuto] 双通道横向自动滚动未驱动靶窗水平滚动 (OffsetX=$($canvasForm.OffsetX))！"
        }
    }

    # 4. 控制栏方向切换胶囊 -> 实时切换至「全向」-> 固定吸顶栏/悬浮控件干扰下 2D 自由平移 + Ctrl+Z 撤回验证
    Invoke-ScrollModeSession -ModeLabel "OmniLiveSwitchAndUndo" -ScrollAutoStart $false -MinExpectedWidth 700 -MinExpectedHeight 500 -DriveAction {
        param([uint32]$targetPid)
        Select-ControlBarDirection -TargetPid $targetPid -DirectionItemIndex 2
        [void][ScrollE2ENative]::SetCursorPos($canvasForm.Left + 280, $canvasForm.Top + 200)
        for ($s = 0; $s -lt 3; $s++) {
            $canvasForm.PanBy(140, 0)
            Pump-Sleep 280
        }
        for ($s = 0; $s -lt 3; $s++) {
            $canvasForm.PanBy(0, 120)
            Pump-Sleep 280
        }
        # 额外向右扩 1 步后按 Ctrl+Z 撤回，验证全向模式 Undo 链路稳定无崩且已拼主体尺寸完好
        $canvasForm.PanBy(120, 0)
        Pump-Sleep 280
        [ScrollE2ENative]::TapChord(0x11, 0x5A)
        Pump-Sleep 280
    }

    Write-Host "`n[OK] 长截图全 4 模式 (1键直进 / 独立自动开关 / 横向双通道自动 / 全向2D+撤回) 实机 E2E 门禁 100% 通过！" -ForegroundColor Green
} finally {
    try { [void][ScrollE2ENative]::SetCursorPos($origCursor.X, $origCursor.Y) } catch {}
    if ($canvasForm) { try { $canvasForm.Close(); $canvasForm.Dispose() } catch {} }
    Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
}
