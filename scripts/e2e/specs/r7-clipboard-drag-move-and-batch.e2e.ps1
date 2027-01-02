# -----------------------------------------------------------------------------
# r7-clipboard-drag-move-and-batch.e2e.ps1 — 历史剪贴板跨 UIPI 顶底栏无焦拖窗、
# 单条/多选保序混合批量拖放（记事本 .txt / High-IL 多模态靶窗 / Chrome 地址栏与网页）实机 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: r7-clipboard-drag-move-and-batch
# @t3k-e2e-session: r7-desktop
# @t3k-e2e-profile: r7-desktop
# @t3k-e2e-tier: release
# @t3k-e2e-order: 64
# @t3k-e2e-depends: t3k-app, t3k-clipboard, t3k-clipboard-ui-core, tools3000_gpui_host, tools3000_win32_shell
# @t3k-e2e-paths: src/ui_shared/win32_shell/src/drag_move.rs, crates/t3k-app/src/clipboard_ui_bridge, src/ui_gpui/gpui_host/src/views/clipboard, scripts/e2e/specs/r7-clipboard-drag-move-and-batch.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: 实机验证 High-IL 前景下顶栏[历史剪贴板]与底栏无焦直拖、激活态拖窗、以及单条与4项混选保序拖入记事本.txt / High-IL跨UIPI靶窗(AGY模型) / Chrome地址栏与网页框
# -----------------------------------------------------------------------------

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    if (-not ("T3kBatchDragE2EHelper" -as [type])) {
        $refs = @(
            "System.Runtime",
            "System.Threading.Thread",
            "System.Collections",
            "System.Windows.Forms",
            "System.Windows.Forms.Primitives",
            "System.Drawing.Common",
            "System.Drawing.Primitives",
            "System.Collections.Specialized",
            "System.ComponentModel.Primitives",
            "System.Private.Windows.GdiPlus",
            "System.Private.Windows.Core"
        ) | Where-Object {
            try { [void][System.Reflection.Assembly]::Load($_); $true } catch { $false }
        }
        Add-Type -ReferencedAssemblies $refs -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

public class T3kMultimodalPasteBox : TextBox {
    public readonly List<string> RecordedPastes = new List<string>();
    private const int WM_PASTE = 0x0302;
    private uint _lastPasteSeq = 0;
    private long _lastPasteTick = 0;

    [DllImport("user32.dll")]
    private static extern uint GetClipboardSequenceNumber();
    [DllImport("user32.dll")]
    private static extern bool OpenClipboard(IntPtr h);
    [DllImport("user32.dll")]
    private static extern bool CloseClipboard();
    [DllImport("user32.dll")]
    private static extern IntPtr GetClipboardData(uint fmt);
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern uint DragQueryFileW(IntPtr hDrop, uint idx, System.Text.StringBuilder sb, uint cch);

    private static List<string> ReadNativeClipboardFileDropList() {
        var list = new List<string>();
        for (int attempt = 0; attempt < 5; attempt++) {
            if (!OpenClipboard(IntPtr.Zero)) {
                Thread.Sleep(10);
                continue;
            }
            try {
                IntPtr hDrop = GetClipboardData(15); // CF_HDROP
                if (hDrop != IntPtr.Zero) {
                    uint count = DragQueryFileW(hDrop, 0xFFFFFFFFu, null, 0);
                    for (uint i = 0; i < count; i++) {
                        uint need = DragQueryFileW(hDrop, i, null, 0);
                        if (need > 0 && need < 4096) {
                            var sb = new System.Text.StringBuilder((int)need + 2);
                            if (DragQueryFileW(hDrop, i, sb, (uint)sb.Capacity) > 0) {
                                list.Add(sb.ToString());
                            }
                        }
                    }
                }
            } finally {
                CloseClipboard();
            }
            if (list.Count > 0) break;
            Thread.Sleep(10);
        }
        return list;
    }

    private void RecordCurrentClipboardPaste() {
        uint seq = GetClipboardSequenceNumber();
        long now = Environment.TickCount64;
        if (seq != 0 && seq == _lastPasteSeq && (now - _lastPasteTick) < 60) {
            return;
        }
        _lastPasteSeq = seq;
        _lastPasteTick = now;
        try {
            if (Clipboard.ContainsImage()) {
                using (var img = Clipboard.GetImage()) {
                    if (img != null) {
                        RecordedPastes.Add("IMAGE:" + img.Width + "x" + img.Height);
                        this.AppendText("[IMAGE " + img.Width + "x" + img.Height + "]\r\n");
                        return;
                    }
                }
            }
            if (Clipboard.ContainsFileDropList()) {
                var nativeFiles = ReadNativeClipboardFileDropList();
                if (nativeFiles.Count > 0) {
                    string joined = string.Join("|", nativeFiles);
                    RecordedPastes.Add("FILES:" + joined);
                    this.AppendText("[FILES " + joined + "]\r\n");
                    return;
                }
                StringCollection files = Clipboard.GetFileDropList();
                var list = new List<string>();
                foreach (string f in files) list.Add(f);
                string joinedFallback = string.Join("|", list);
                RecordedPastes.Add("FILES:" + joinedFallback);
                this.AppendText("[FILES " + joinedFallback + "]\r\n");
                return;
            }
            if (Clipboard.ContainsText()) {
                string t = Clipboard.GetText();
                RecordedPastes.Add("TEXT:" + t.Replace("\r\n", "\n"));
                this.AppendText(t + "\r\n");
                return;
            }
        } catch (Exception ex) {
            RecordedPastes.Add("ERR:" + ex.Message);
        }
    }

    protected override bool ProcessCmdKey(ref Message msg, Keys keyData) {
        if (keyData == (Keys.Control | Keys.V)) {
            RecordCurrentClipboardPaste();
            return true;
        }
        return base.ProcessCmdKey(ref msg, keyData);
    }

    protected override void WndProc(ref Message m) {
        if (m.Msg == WM_PASTE) {
            RecordCurrentClipboardPaste();
            return;
        }
        base.WndProc(ref m);
    }
}

public static class T3kBatchDragE2EHelper {
    [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT {
        public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo;
    }
    [StructLayout(LayoutKind.Sequential)] public struct KEYBDINPUT {
        public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo;
    }
    [StructLayout(LayoutKind.Explicit)] public struct INPUT_U {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
    }
    [StructLayout(LayoutKind.Sequential)] public struct INPUT {
        public uint type; public INPUT_U u;
    }

    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, System.Text.StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern uint SendInput(uint n, INPUT[] p, int sz);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr ins, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtrW(IntPtr h, int idx);

    public static IntPtr FindVisibleWindowByTitleContains(string sub) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            if (!IsWindowVisible(h)) return true;
            var sb = new System.Text.StringBuilder(512);
            GetWindowTextW(h, sb, sb.Capacity);
            if (sb.ToString().IndexOf(sub, StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    static void MouseFlag(uint flag) {
        var inp = new INPUT[1];
        inp[0].type = 0;
        inp[0].u.mi.dwFlags = flag;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
    }

    static void KeyFlag(ushort vk, uint flag) {
        var inp = new INPUT[1];
        inp[0].type = 1;
        inp[0].u.ki.wVk = vk;
        inp[0].u.ki.dwFlags = flag;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
    }

    public static void DragRealMouse(int sx, int sy, int tx, int ty, int steps, int stepDelayMs) {
        SetCursorPos(sx, sy);
        Thread.Sleep(55);
        MouseFlag(0x0002); // MOUSEEVENTF_LEFTDOWN
        Thread.Sleep(65);
        int n = Math.Max(4, steps);
        for (int i = 1; i <= n; i++) {
            int cx = sx + ((tx - sx) * i) / n;
            int cy = sy + ((ty - sy) * i) / n;
            SetCursorPos(cx, cy);
            Thread.Sleep(stepDelayMs);
        }
        Thread.Sleep(55);
        MouseFlag(0x0004); // MOUSEEVENTF_LEFTUP
        Thread.Sleep(80);
    }

    public static void CtrlDown() {
        KeyFlag(0xA2, 0);
        Thread.Sleep(40);
    }

    public static void CtrlUp() {
        KeyFlag(0xA2, 0x0002);
        Thread.Sleep(60);
    }

    public static void ClickAtPoint(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(45);
        MouseFlag(0x0002);
        Thread.Sleep(30);
        MouseFlag(0x0004);
        Thread.Sleep(65);
    }

    public static void CtrlClickScreen(int x, int y) {
        CtrlDown();
        ClickAtPoint(x, y);
        CtrlUp();
    }

    public static void SendCtrlKey(ushort vk) {
        KeyFlag(0xA2, 0);
        Thread.Sleep(20);
        KeyFlag(vk, 0);
        Thread.Sleep(20);
        KeyFlag(vk, 0x0002);
        Thread.Sleep(20);
        KeyFlag(0xA2, 0x0002);
        Thread.Sleep(45);
    }

    public static void SendSingleKey(ushort vk) {
        KeyFlag(vk, 0);
        Thread.Sleep(20);
        KeyFlag(vk, 0x0002);
        Thread.Sleep(45);
    }
}
"@
    }

    $VK_ESCAPE = [uint16]0x1B
    $VK_A      = [uint16]0x41
    $VK_C      = [uint16]0x43
    $VK_S      = [uint16]0x53
    $VK_W      = [uint16]0x57
    $VK_DELETE = [uint16]0x2E

    $tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("t3k_batch_drag_e2e_" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
    New-Item -ItemType Directory -Path $tempRoot -Force | Out-Null

    $samplePngPath = Join-Path $tempRoot "t3k_e2e_sample_4.png"
    $sampleTxtPath = Join-Path $tempRoot "t3k_e2e_drop_target.txt"
    [System.IO.File]::WriteAllText($sampleTxtPath, "", [System.Text.Encoding]::UTF8)

    # 生成真实有效的 32x24 样本图片文件（供文件条目④使用）
    $bmpFile = New-Object System.Drawing.Bitmap(32, 24)
    $gFile = [System.Drawing.Graphics]::FromImage($bmpFile)
    $gFile.Clear([System.Drawing.Color]::FromArgb(40, 140, 230))
    $gFile.Dispose()
    $bmpFile.Save($samplePngPath, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmpFile.Dispose()

    $highIlForm = $null
    $highIlBox  = $null
    $chromeProc = $null
    $chromeHwnd = [IntPtr]::Zero
    $httpListener = $null
    $httpEvents = [System.Collections.Concurrent.ConcurrentQueue[string]]::new()
    $httpRunspace = $null
    $httpPs = $null

    function Set-ClipboardRetry {
        param([scriptblock]$Action)
        for ($r = 0; $r -lt 10; $r++) {
            try { & $Action; return } catch { Start-Sleep -Milliseconds 50 }
        }
        throw "[ERROR] 写入系统剪贴板重试 10 次仍失败"
    }

    function Get-ClipboardTextRetry {
        for ($r = 0; $r -lt 10; $r++) {
            try {
                if ([System.Windows.Forms.Clipboard]::ContainsText()) {
                    return [System.Windows.Forms.Clipboard]::GetText()
                }
                return ""
            } catch { Start-Sleep -Milliseconds 40 }
        }
        return ""
    }

    function Place-ClipboardOnRight {
        param([IntPtr]$ClipHwnd)
        $work = [T3kE2EWin32]::GetMonitorWorkAreaAtPoint(200, 200)
        $dpi = [T3kE2EWin32]::GetDpiForWindow($ClipHwnd)
        if ($dpi -lt 96) { $dpi = 96 }
        $scale = [double]$dpi / 96.0
        $targetW = [int][Math]::Round(680.0 * $scale)
        $targetH = [int][Math]::Round(680.0 * $scale)
        $maxH = ($work.Bottom - $work.Top) - 40
        if ($targetH -gt $maxH) { $targetH = $maxH }
        $targetX = $work.Right - $targetW - 24
        $targetY = $work.Top + 40
        # SWP_NOZORDER(0x4) | SWP_NOACTIVATE(0x10)
        [void][T3kBatchDragE2EHelper]::SetWindowPos($ClipHwnd, [IntPtr]::Zero, $targetX, $targetY, $targetW, $targetH, 0x0014)
        Start-Sleep -Milliseconds 220
    }

    function Seed-FourOrderedItems {
        # 按倒序写入/提权 4 条异构记录，确保顶部 4 行恒为：
        #   Row 0: Image (64x48)
        #   Row 1: T3K_ORDER_2_cw1234
        #   Row 2: T3K_ORDER_3_8804
        #   Row 3: t3k_e2e_sample_4.png (Files)
        Set-ClipboardRetry {
            $sc = New-Object System.Collections.Specialized.StringCollection
            [void]$sc.Add($samplePngPath)
            [System.Windows.Forms.Clipboard]::SetFileDropList($sc)
        }
        Start-Sleep -Milliseconds 340
        Set-ClipboardRetry { [System.Windows.Forms.Clipboard]::SetText("T3K_ORDER_3_8804") }
        Start-Sleep -Milliseconds 320
        Set-ClipboardRetry { [System.Windows.Forms.Clipboard]::SetText("T3K_ORDER_2_cw1234") }
        Start-Sleep -Milliseconds 320
        $bmpClip = New-Object System.Drawing.Bitmap(64, 48)
        $gClip = [System.Drawing.Graphics]::FromImage($bmpClip)
        $gClip.Clear([System.Drawing.Color]::FromArgb(220, 75, 55))
        $gClip.Dispose()
        Set-ClipboardRetry { [System.Windows.Forms.Clipboard]::SetImage($bmpClip) }
        $bmpClip.Dispose()
        Start-Sleep -Milliseconds 520
    }

    function Get-CardCenterPoint {
        param(
            [IntPtr]$ClipHwnd,
            [int]$RowIndex,
            [bool]$BatchBarVisible
        )
        $rc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($ClipHwnd, [ref]$rc)
        $dpi = [T3kE2EWin32]::GetDpiForWindow($ClipHwnd)
        if ($dpi -lt 96) { $dpi = 96 }
        $scale = [double]$dpi / 96.0
        # top bar (48) + filter bar (38) + optional batch selection bar (38)
        $topChromeDip = 48.0 + 38.0 + $(if ($BatchBarVisible) { 38.0 } else { 0.0 })
        # default comfortable density row height = 116 DIP
        $rowHeightDip = 116.0
        $x = $rc.Left + [int][Math]::Round(150.0 * $scale)
        $y = $rc.Top + [int][Math]::Round(($topChromeDip + ($RowIndex + 0.5) * $rowHeightDip) * $scale)
        return @($x, $y)
    }

    function Clear-BatchSelectionIfAny {
        param([IntPtr]$ClipHwnd)
        # 按 Esc 清空可能残留的多选状态（不关窗时仅清选）
        $rc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($ClipHwnd, [ref]$rc)
        $dpi = [T3kE2EWin32]::GetDpiForWindow($ClipHwnd)
        if ($dpi -lt 96) { $dpi = 96 }
        $scale = [double]$dpi / 96.0
        # 普通单击第 0 行（无 Ctrl/Shift），如果处于非多选态会自动清空勾选
        $pt = Get-CardCenterPoint -ClipHwnd $ClipHwnd -RowIndex 0 -BatchBarVisible $false
        [T3kE2EWin32]::ClickScreen($pt[0], $pt[1])
        Start-Sleep -Milliseconds 120
    }

    function Select-OrderedFourRows {
        param([IntPtr]$ClipHwnd)
        # 故意采用非列表顺序：Row 0 (Image) -> Row 2 (8804) -> Row 1 (cw1234) -> Row 3 (file.png)
        # 全程按住 1 次 Ctrl 连续点选（贴合真实人类多选手法，且绝不误触用户现网 Double-Ctrl 电影运镜）
        [T3kBatchDragE2EHelper]::CtrlDown()
        try {
            $p0 = Get-CardCenterPoint -ClipHwnd $ClipHwnd -RowIndex 0 -BatchBarVisible $false
            [T3kBatchDragE2EHelper]::ClickAtPoint($p0[0], $p0[1])
            Start-Sleep -Milliseconds 130
            $p2 = Get-CardCenterPoint -ClipHwnd $ClipHwnd -RowIndex 2 -BatchBarVisible $true
            [T3kBatchDragE2EHelper]::ClickAtPoint($p2[0], $p2[1])
            Start-Sleep -Milliseconds 110
            $p1 = Get-CardCenterPoint -ClipHwnd $ClipHwnd -RowIndex 1 -BatchBarVisible $true
            [T3kBatchDragE2EHelper]::ClickAtPoint($p1[0], $p1[1])
            Start-Sleep -Milliseconds 110
            $p3 = Get-CardCenterPoint -ClipHwnd $ClipHwnd -RowIndex 3 -BatchBarVisible $true
            [T3kBatchDragE2EHelper]::ClickAtPoint($p3[0], $p3[1])
            Start-Sleep -Milliseconds 120
        } finally {
            [T3kBatchDragE2EHelper]::CtrlUp()
        }
        Start-Sleep -Milliseconds 80
        # 返回被勾选卡片 Row 2 的中心坐标作为起拖点
        return $p2
    }

    function Focus-WinFormsTarget {
        param($Form, $Box)
        $Form.TopMost = $true
        $Form.BringToFront()
        $Form.Activate()
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 40
        $pt = $Box.PointToScreen([System.Drawing.Point]::new(80, 60))
        [T3kE2EWin32]::ClickScreen($pt.X, $pt.Y)
        [System.Windows.Forms.Application]::DoEvents()
        $Box.Focus() | Out-Null
        $Form.TopMost = $false
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 60
        if ([T3kE2EWin32]::GetForegroundWindow() -ne $Form.Handle) {
            [void][T3kE2EWin32]::SetForegroundWindow($Form.Handle)
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 60
        }
    }

    try {
        # 构造真实 High-IL 多模态接收靶窗（位于屏幕左侧，模拟 High-IL Antigravity 聊天窗）
        $highIlForm = New-Object System.Windows.Forms.Form
        $highIlForm.Text = "T3K_HighIL_AGY_Model_Target"
        $highIlForm.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
        $highIlForm.Bounds = [System.Drawing.Rectangle]::new(40, 80, 580, 520)
        $highIlForm.BackColor = [System.Drawing.Color]::White
        $highIlBox = New-Object T3kMultimodalPasteBox
        $highIlBox.Multiline = $true
        $highIlBox.Dock = [System.Windows.Forms.DockStyle]::Fill
        $highIlBox.Font = New-Object System.Drawing.Font("Consolas", 11)
        $highIlForm.Controls.Add($highIlBox)
        $highIlForm.Show()
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 120

        Write-Host "[INFO] 正在写入 4 条异构测试条目（文件 / 文本x2 / 256桶图片）..."
        Seed-FourOrderedItems

        # =====================================================================
        # [1/4] 跨 UIPI High-IL 前景下无焦拖窗（顶栏[历史剪贴板] + 底栏）与激活态拖窗
        # =====================================================================
        Write-Host "[1/4] 验证 High-IL 前景无焦态及激活态下拖移 [历史剪贴板] 顶栏与底栏..."
        Focus-WinFormsTarget -Form $highIlForm -Box $highIlBox
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 6000
        Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[1/4] 唤起 Tools3000_ClipboardUi 失败"
        Start-Sleep -Milliseconds 320
        Place-ClipboardOnRight -ClipHwnd $clipHwnd

        $dpi = [T3kE2EWin32]::GetDpiForWindow($clipHwnd)
        if ($dpi -lt 96) { $dpi = 96 }
        $scale = [double]$dpi / 96.0

        # 确认当前 High-IL 靶窗仍稳居前台
        Assert-T3kCondition -Condition ([T3kE2EWin32]::GetForegroundWindow() -eq $highIlForm.Handle) -Message "[1/4] 剪贴板唤起后 High-IL 前景窗丢失焦点！"

        # 1a. 无焦态按住 [历史剪贴板] 标题区向左下拖移 (-110, +70)
        $r0 = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($clipHwnd, [ref]$r0)
        $titleX = $r0.Left + [int][Math]::Round(62.0 * $scale)
        $titleY = $r0.Top + [int][Math]::Round(28.0 * $scale)
        [T3kBatchDragE2EHelper]::DragRealMouse($titleX, $titleY, $titleX - 110, $titleY + 70, 14, 18)
        [System.Windows.Forms.Application]::DoEvents()
        $r1 = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($clipHwnd, [ref]$r1)
        $dx1 = $r1.Left - $r0.Left
        $dy1 = $r1.Top - $r0.Top
        Assert-T3kCondition -Condition ([Math]::Abs($dx1 - (-110)) -le 20 -and [Math]::Abs($dy1 - 70) -le 20) -Message "[1/4] High-IL 前景无焦态拖移顶栏 [历史剪贴板] 失败！预期(-110,70)，实际($dx1,$dy1)"
        Assert-T3kCondition -Condition ([T3kE2EWin32]::GetForegroundWindow() -eq $highIlForm.Handle) -Message "[1/4] 无焦拖移顶栏抢占了 High-IL 前景窗焦点！"
        Write-Host "[OK] 1a. High-IL 前景无焦态拖移 [历史剪贴板] 顶栏通过: delta=($dx1,$dy1)"

        # 1b. 无焦态按住底栏 clip-footer-bar 向右上拖移 (+90, -50)
        $footerX = $r1.Left + [int][Math]::Round(130.0 * $scale)
        $footerY = $r1.Bottom - [int][Math]::Round(18.0 * $scale)
        [T3kBatchDragE2EHelper]::DragRealMouse($footerX, $footerY, $footerX + 90, $footerY - 50, 14, 18)
        [System.Windows.Forms.Application]::DoEvents()
        $r2 = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($clipHwnd, [ref]$r2)
        $dx2 = $r2.Left - $r1.Left
        $dy2 = $r2.Top - $r1.Top
        Assert-T3kCondition -Condition ([Math]::Abs($dx2 - 90) -le 20 -and [Math]::Abs($dy2 - (-50)) -le 20) -Message "[1/4] High-IL 前景无焦态拖移底栏失败！预期(90,-50)，实际($dx2,$dy2)"
        Assert-T3kCondition -Condition ([T3kE2EWin32]::GetForegroundWindow() -eq $highIlForm.Handle) -Message "[1/4] 无焦拖移底栏抢占了 High-IL 前景窗焦点！"
        Write-Host "[OK] 1b. High-IL 前景无焦态拖移底栏通过: delta=($dx2,$dy2)"

        # 1c. 点击搜索框进入激活态后再拖顶栏与底栏
        $searchX = $r2.Left + [int][Math]::Round(240.0 * $scale)
        $searchY = $r2.Top + [int][Math]::Round(28.0 * $scale)
        [T3kE2EWin32]::ClickScreen($searchX, $searchY)
        Start-Sleep -Milliseconds 180
        $rAct0 = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($clipHwnd, [ref]$rAct0)
        $actTitleX = $rAct0.Left + [int][Math]::Round(62.0 * $scale)
        $actTitleY = $rAct0.Top + [int][Math]::Round(28.0 * $scale)
        [T3kBatchDragE2EHelper]::DragRealMouse($actTitleX, $actTitleY, $actTitleX - 60, $actTitleY + 40, 12, 18)
        $rAct1 = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($clipHwnd, [ref]$rAct1)
        $dxAct = $rAct1.Left - $rAct0.Left
        $dyAct = $rAct1.Top - $rAct0.Top
        Assert-T3kCondition -Condition ([Math]::Abs($dxAct - (-60)) -le 20 -and [Math]::Abs($dyAct - 40) -le 20) -Message "[1/4] 激活态拖移顶栏 [历史剪贴板] 失败！实际($dxAct,$dyAct)"
        Write-Host "[OK] 1c. 激活态拖移顶栏通过: delta=($dxAct,$dyAct)"

        # 归位至右侧便于后续拖放测试
        Place-ClipboardOnRight -ClipHwnd $clipHwnd

        # =====================================================================
        # [2/4] 跨 UIPI High-IL 多模态靶窗（AGY 模型）：单图拖入 + 4 项混选保序拖入
        # =====================================================================
        Write-Host "[2/4] 验证跨 UIPI High-IL 多模态靶窗（AGY 聊天窗模型）单图与 4 项混选保序拖入..."
        $highIlBox.RecordedPastes.Clear()
        $highIlBox.Text = ""
        Focus-WinFormsTarget -Form $highIlForm -Box $highIlBox
        if (-not [T3kE2EWin32]::IsWindowVisible($clipHwnd)) {
            [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
            $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
            Start-Sleep -Milliseconds 260
            Place-ClipboardOnRight -ClipHwnd $clipHwnd
        }

        $dropHighPt = $highIlBox.PointToScreen([System.Drawing.Point]::new(220, 180))

        # 2a. 单张 256 桶图片从 Medium-IL 剪贴板拖入 High-IL 靶窗
        Clear-BatchSelectionIfAny -ClipHwnd $clipHwnd
        $imgCardPt = Get-CardCenterPoint -ClipHwnd $clipHwnd -RowIndex 0 -BatchBarVisible $false
        [T3kBatchDragE2EHelper]::DragRealMouse($imgCardPt[0], $imgCardPt[1], $dropHighPt.X, $dropHighPt.Y, 16, 18)
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        while ($sw.ElapsedMilliseconds -lt 3200 -and $highIlBox.RecordedPastes.Count -lt 1) {
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 40
        }
        Assert-T3kCondition -Condition ($highIlBox.RecordedPastes.Count -ge 1 -and $highIlBox.RecordedPastes[0] -eq "IMAGE:64x48") -Message "[2/4] 单张图片跨 UIPI 拖入 High-IL 靶窗失败！实际事件=[$($highIlBox.RecordedPastes -join '; ')]"
        Write-Host "[OK] 2a. 单张 256 桶图片跨 UIPI 拖入 High-IL 靶窗成功: $($highIlBox.RecordedPastes[0])"

        # 2b. 4 项混选按用户勾选顺序 (1:Image -> 2:8804 -> 3:cw1234 -> 4:file.png) 拖入 High-IL 靶窗
        $highIlBox.RecordedPastes.Clear()
        $highIlBox.Text = ""
        Focus-WinFormsTarget -Form $highIlForm -Box $highIlBox
        if (-not [T3kE2EWin32]::IsWindowVisible($clipHwnd)) {
            [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
            $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
            Start-Sleep -Milliseconds 260
            Place-ClipboardOnRight -ClipHwnd $clipHwnd
        }
        $dragStartPt = Select-OrderedFourRows -ClipHwnd $clipHwnd
        [T3kBatchDragE2EHelper]::DragRealMouse($dragStartPt[0], $dragStartPt[1], $dropHighPt.X, $dropHighPt.Y, 16, 18)
        $sw.Restart()
        while ($sw.ElapsedMilliseconds -lt 4500 -and $highIlBox.RecordedPastes.Count -lt 3) {
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 12
        }
        $evSummary = $highIlBox.RecordedPastes -join " || "
        Assert-T3kCondition -Condition ($highIlBox.RecordedPastes.Count -eq 3) -Message "[2/4] 4 项混选跨 UIPI 拖入 High-IL 靶窗步骤数不符！预期 3 步(Image -> Text -> Files)，实际($($highIlBox.RecordedPastes.Count)): $evSummary"
        Assert-T3kCondition -Condition ($highIlBox.RecordedPastes[0] -eq "IMAGE:64x48") -Message "[2/4] 混选第 1 步应为 IMAGE:64x48，实际: $evSummary"
        Assert-T3kCondition -Condition ($highIlBox.RecordedPastes[1] -eq "TEXT:T3K_ORDER_3_8804`nT3K_ORDER_2_cw1234") -Message "[2/4] 混选第 2 步文本顺序错误（必须严格 8804 在前、cw1234 在后），实际: $evSummary"
        Assert-T3kCondition -Condition ($highIlBox.RecordedPastes[2].StartsWith("FILES:") -and $highIlBox.RecordedPastes[2].Contains("t3k_e2e_sample_4.png")) -Message "[2/4] 混选第 3 步文件未送达，实际: $evSummary"
        Write-Host "[OK] 2b. 4 项混选保序跨 UIPI 拖入 High-IL 靶窗全部精准落位: $evSummary"

        # 隐藏 High-IL 辅助窗，避免遮挡后续 Notepad / Chrome
        $highIlForm.Hide()
        [System.Windows.Forms.Application]::DoEvents()

        # =====================================================================
        # [3/4] 真实记事本 notepad.exe (.txt)：单条文本 + 4 项混选保序拖入（0 图片占位垃圾词）
        # =====================================================================
        Write-Host "[3/4] 验证真实记事本 notepad.exe (.txt) 单条与 4 项混选保序拖入..."
        Start-Process -FilePath "notepad.exe" -ArgumentList "`"$sampleTxtPath`"" | Out-Null
        $notepadHwnd = [IntPtr]::Zero
        $sw.Restart()
        while ($sw.ElapsedMilliseconds -lt 6000) {
            $fg = [T3kE2EWin32]::GetForegroundWindow()
            if ($fg -ne [IntPtr]::Zero) {
                $sb = New-Object System.Text.StringBuilder 256
                [void][T3kE2EWin32]::GetWindowTextW($fg, $sb, 256)
                if ($sb.ToString().IndexOf("t3k_e2e_drop_target", [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    $notepadHwnd = $fg
                    break
                }
            }
            Start-Sleep -Milliseconds 100
        }
        Assert-T3kCondition -Condition ($notepadHwnd -ne [IntPtr]::Zero) -Message "[3/4] 启动 notepad.exe 打开临时 .txt 未能定位到目标窗口"
        try {
            # 将记事本定位在左侧，不遮挡右侧剪贴板
            [void][T3kBatchDragE2EHelper]::SetWindowPos($notepadHwnd, [IntPtr]::Zero, 40, 80, 620, 540, 0x0004)
            Start-Sleep -Milliseconds 220
            $npRc = New-Object T3kE2EWin32+RECT
            [void][T3kE2EWin32]::GetWindowRect($notepadHwnd, [ref]$npRc)
            $npDropX = $npRc.Left + 240
            $npDropY = $npRc.Top + 260

            # 关闭剪贴板并重新校准 4 条顶部顺序（防止上一轮 promote_on_paste 重排），然后测 3a
            if ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) {
                [void][T3kE2EWin32]::PostMessageW($clipHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
                Start-Sleep -Milliseconds 180
            }
            Seed-FourOrderedItems

            # 3a. 拖入单条文本 Row 1 (T3K_ORDER_2_cw1234) 至 .txt
            [T3kE2EWin32]::ClickScreen($npDropX, $npDropY)
            Start-Sleep -Milliseconds 140
            [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
            $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
            Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[3/4] 记事本阶段唤起剪贴板失败"
            Start-Sleep -Milliseconds 260
            Place-ClipboardOnRight -ClipHwnd $clipHwnd
            $row1Pt = Get-CardCenterPoint -ClipHwnd $clipHwnd -RowIndex 1 -BatchBarVisible $false
            [T3kBatchDragE2EHelper]::DragRealMouse($row1Pt[0], $row1Pt[1], $npDropX, $npDropY, 16, 18)
            Start-Sleep -Milliseconds 500
            [T3kE2EWin32]::ClickScreen($npDropX, $npDropY)
            Start-Sleep -Milliseconds 100
            [T3kBatchDragE2EHelper]::SendCtrlKey($VK_S)
            Start-Sleep -Milliseconds 350
            $txtSingle = [System.IO.File]::ReadAllText($sampleTxtPath, [System.Text.Encoding]::UTF8)
            Assert-T3kCondition -Condition ($txtSingle.Contains("T3K_ORDER_2_cw1234")) -Message "[3/4] 单条文本拖入真实记事本 .txt 失败！文件内容='$txtSingle'"
            Write-Host "[OK] 3a. 单条文本拖入真实记事本 .txt 通过: '$($txtSingle.Trim())'"

            # 清空记事本并重校准顶部 4 行，准备测 4 项混选保序拖入
            [T3kE2EWin32]::ClickScreen($npDropX, $npDropY)
            Start-Sleep -Milliseconds 120
            [T3kBatchDragE2EHelper]::SendCtrlKey($VK_A)
            Start-Sleep -Milliseconds 60
            [T3kBatchDragE2EHelper]::SendSingleKey($VK_DELETE)
            Start-Sleep -Milliseconds 80
            [T3kBatchDragE2EHelper]::SendCtrlKey($VK_S)
            Start-Sleep -Milliseconds 260
            if ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) {
                [void][T3kE2EWin32]::PostMessageW($clipHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
                Start-Sleep -Milliseconds 180
            }
            Seed-FourOrderedItems
            [T3kE2EWin32]::ClickScreen($npDropX, $npDropY)
            Start-Sleep -Milliseconds 120

            if (-not [T3kE2EWin32]::IsWindowVisible($clipHwnd)) {
                [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
                $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
                Start-Sleep -Milliseconds 260
                Place-ClipboardOnRight -ClipHwnd $clipHwnd
            }
            $npDragPt = Select-OrderedFourRows -ClipHwnd $clipHwnd
            [T3kBatchDragE2EHelper]::DragRealMouse($npDragPt[0], $npDragPt[1], $npDropX, $npDropY, 16, 18)
            Start-Sleep -Milliseconds 700
            [T3kE2EWin32]::ClickScreen($npDropX, $npDropY)
            Start-Sleep -Milliseconds 120
            [T3kBatchDragE2EHelper]::SendCtrlKey($VK_S)
            Start-Sleep -Milliseconds 350
            $txtBatch = [System.IO.File]::ReadAllText($sampleTxtPath, [System.Text.Encoding]::UTF8)
            $idx8804 = $txtBatch.IndexOf("T3K_ORDER_3_8804")
            $idxCw   = $txtBatch.IndexOf("T3K_ORDER_2_cw1234")
            $idxFile = $txtBatch.IndexOf("t3k_e2e_sample_4.png")
            Assert-T3kCondition -Condition (-not $txtBatch.Contains("Image 64x48")) -Message "[3/4] 混选拖入 .txt 泄漏了伪文本 Image 64x48！内容='$txtBatch'"
            Assert-T3kCondition -Condition ($idx8804 -ge 0 -and $idxCw -gt $idx8804 -and $idxFile -gt $idxCw) -Message "[3/4] 4 项混选拖入 .txt 未按勾选顺序 (8804 -> cw1234 -> file.png) 落位！实际='$txtBatch'"
            Write-Host "[OK] 3b. 4 项混选保序拖入真实记事本 .txt 通过（跳过纯图占位、顺序 8804 -> cw1234 -> file.png 严格吻合）"
        } finally {
            # 保存并仅关闭当前临时标签页 (Ctrl+W)，绝不碰用户其他记事本标签！
            try {
                [void][T3kE2EWin32]::SetForegroundWindow($notepadHwnd)
                Start-Sleep -Milliseconds 100
                [T3kBatchDragE2EHelper]::SendCtrlKey($VK_S)
                Start-Sleep -Milliseconds 120
                [T3kBatchDragE2EHelper]::SendCtrlKey($VK_W)
                Start-Sleep -Milliseconds 200
            } catch {}
        }

        # =====================================================================
        # [4/4] 真实隔离 Google Chrome：地址栏 Omnibox 保序压平 + 网页多模态框 4 项混选保序拖入
        # =====================================================================
        $chromeExe = "C:\Program Files\Google\Chrome\Application\chrome.exe"
        if (-not (Test-Path -LiteralPath $chromeExe)) {
            $chromeExe = "C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"
        }
        Assert-T3kCondition -Condition (Test-Path -LiteralPath $chromeExe) -Message "[4/4] 本机未找到 Chrome 可执行文件，无法完成 Chrome 实机 E2E"

        Write-Host "[4/4] 启动隔离实例 Google Chrome 验证地址栏 Omnibox 与网页多模态框保序拖入..."
        # 选择空闲本地端口启动轻量 HttpListener 采集网页真实 paste 事件
        $tcpTmp = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
        $tcpTmp.Start()
        $port = $tcpTmp.LocalEndpoint.Port
        $tcpTmp.Stop()

        $htmlPage = @"
<!doctype html>
<html>
<head><meta charset="utf-8"><title>T3K_Chrome_Drop_E2E_Target</title>
<style>
  body { margin: 0; padding: 20px; font-family: sans-serif; background: #f8fafc; }
  #box { width: 92%; height: 420px; border: 2px solid #2563eb; border-radius: 10px; padding: 16px; background: #fff; font-size: 16px; outline: none; }
</style>
</head>
<body>
  <div id="box" contenteditable="true" tabindex="0"></div>
  <script>
    const box = document.getElementById('box');
    box.addEventListener('paste', (ev) => {
      const cd = ev.clipboardData;
      if (!cd) return;
      let reported = false;
      if (cd.files && cd.files.length > 0) {
        for (const f of cd.files) {
          const tag = (f.type && f.type.startsWith('image/'))
            ? ('IMAGE_OR_FILE:' + (f.name || 'blob') + ':' + f.type + ':' + f.size)
            : ('FILE:' + (f.name || 'file') + ':' + f.size);
          fetch('/record', { method: 'POST', body: tag });
          reported = true;
        }
      }
      if (!reported) {
        const txt = cd.getData('text/plain');
        if (txt) {
          fetch('/record', { method: 'POST', body: 'TEXT:' + txt.replace(/\r\n/g, '\n') });
        }
      }
    });
  </script>
</body>
</html>
"@

        $httpListener = [System.Net.HttpListener]::new()
        $httpListener.Prefixes.Add("http://127.0.0.1:$port/")
        $httpListener.Start()

        $httpRunspace = [runspacefactory]::CreateRunspace()
        $httpRunspace.Open()
        $httpPs = [powershell]::Create()
        $httpPs.Runspace = $httpRunspace
        [void]$httpPs.AddScript({
            param($Listener, $Html, $Queue)
            while ($Listener.IsListening) {
                try {
                    $ctx = $Listener.GetContext()
                    $req = $ctx.Request
                    $resp = $ctx.Response
                    if ($req.HttpMethod -eq "POST" -and $req.Url.AbsolutePath -eq "/record") {
                        $sr = New-Object System.IO.StreamReader($req.InputStream, [System.Text.Encoding]::UTF8)
                        $body = $sr.ReadToEnd()
                        $sr.Close()
                        $Queue.Enqueue($body)
                        $buf = [System.Text.Encoding]::UTF8.GetBytes("ok")
                        $resp.StatusCode = 200
                        $resp.OutputStream.Write($buf, 0, $buf.Length)
                    } else {
                        $buf = [System.Text.Encoding]::UTF8.GetBytes($Html)
                        $resp.ContentType = "text/html; charset=utf-8"
                        $resp.StatusCode = 200
                        $resp.OutputStream.Write($buf, 0, $buf.Length)
                    }
                    $resp.Close()
                } catch {
                    break
                }
            }
        }).AddArgument($httpListener).AddArgument($htmlPage).AddArgument($httpEvents)
        $httpAsync = $httpPs.BeginInvoke()

        $chromeProfileDir = Join-Path $tempRoot "chrome_profile"
        $chromeArgs = "--user-data-dir=`"$chromeProfileDir`" --no-first-run --no-default-browser-check --disable-features=Translate --new-window --window-position=40,60 --window-size=860,680 `"http://127.0.0.1:$port/`""
        $chromeProc = Start-Process -FilePath $chromeExe -ArgumentList $chromeArgs -PassThru

        # 等待隔离 Chrome 窗口就绪（跨进程枚举所有可见顶层窗匹配页面标题 T3K_Chrome_Drop_E2E_Target）
        $chromeHwnd = [IntPtr]::Zero
        $sw.Restart()
        while ($sw.ElapsedMilliseconds -lt 12000) {
            $chromeHwnd = [T3kBatchDragE2EHelper]::FindVisibleWindowByTitleContains("T3K_Chrome_Drop_E2E_Target")
            if ($chromeHwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 150
        }
        Assert-T3kCondition -Condition ($chromeHwnd -ne [IntPtr]::Zero) -Message "[4/4] 隔离 Chrome 测试页未能在 12 秒内就绪"
        Start-Sleep -Milliseconds 500

        $chRc = New-Object T3kE2EWin32+RECT
        [void][T3kE2EWin32]::GetWindowRect($chromeHwnd, [ref]$chRc)
        $chDpi = [T3kE2EWin32]::GetDpiForWindow($chromeHwnd)
        if ($chDpi -lt 96) { $chDpi = 96 }
        $chScale = [double]$chDpi / 96.0

        # 4a. 先验证 Chrome 网页多模态框 4 项混选保序拖入 (Row 0=Image -> Row 2=8804 -> Row 1=cw1234 -> Row 3=file.png)
        $discard = ""
        while ($httpEvents.TryDequeue([ref]$discard)) {}

        $webDropX = $chRc.Left + [int][Math]::Round(340.0 * $chScale)
        $webDropY = $chRc.Top + [int][Math]::Round(260.0 * $chScale)
        if ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) {
            [void][T3kE2EWin32]::PostMessageW($clipHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 180
        }
        Seed-FourOrderedItems
        [T3kE2EWin32]::ClickScreen($webDropX, $webDropY)
        Start-Sleep -Milliseconds 180
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[4/4] Chrome 网页测试阶段唤起剪贴板失败"
        Start-Sleep -Milliseconds 280
        Place-ClipboardOnRight -ClipHwnd $clipHwnd

        $webDragPt = Select-OrderedFourRows -ClipHwnd $clipHwnd
        [T3kBatchDragE2EHelper]::DragRealMouse($webDragPt[0], $webDragPt[1], $webDropX, $webDropY, 16, 18)

        $chromeRec = New-Object 'System.Collections.Generic.List[string]'
        $sw.Restart()
        while ($sw.ElapsedMilliseconds -lt 5500 -and $chromeRec.Count -lt 3) {
            $itemStr = ""
            while ($httpEvents.TryDequeue([ref]$itemStr)) {
                $chromeRec.Add($itemStr) | Out-Null
            }
            Start-Sleep -Milliseconds 50
        }
        $chSummary = $chromeRec -join " || "
        Assert-T3kCondition -Condition ($chromeRec.Count -eq 3) -Message "[4/4] 4 项混选拖入 Chrome 网页框步骤数不符！预期 3 步(Image -> Text -> File)，实际($($chromeRec.Count)): $chSummary"
        Assert-T3kCondition -Condition ($chromeRec[0].StartsWith("IMAGE_OR_FILE:") -and $chromeRec[0].Contains("image/")) -Message "[4/4] Chrome 网页框第 1 步应为图像粘贴，实际: $chSummary"
        Assert-T3kCondition -Condition ($chromeRec[1] -eq "TEXT:T3K_ORDER_3_8804`nT3K_ORDER_2_cw1234") -Message "[4/4] Chrome 网页框第 2 步文本未按勾选保序 (8804 -> cw1234)，实际: $chSummary"
        Assert-T3kCondition -Condition ($chromeRec[2].Contains("t3k_e2e_sample_4.png")) -Message "[4/4] Chrome 网页框第 3 步本地文件 t3k_e2e_sample_4.png 未送达，实际: $chSummary"
        Write-Host "[OK] 4a. 4 项混选保序拖入 Chrome 网页多模态框全部精准落位: $chSummary"

        # 4b. 再验证批量有序文本 (Row 2: 8804 -> Row 1: cw1234) 拖入 Chrome 地址栏 (Omnibox: rel_y_dip ~ 60)
        $omniX = $chRc.Left + [int][Math]::Round(280.0 * $chScale)
        $omniY = $chRc.Top + [int][Math]::Round(60.0 * $chScale)
        if ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) {
            [void][T3kE2EWin32]::PostMessageW($clipHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 180
        }
        Seed-FourOrderedItems
        [T3kE2EWin32]::ClickScreen($omniX, $omniY)
        Start-Sleep -Milliseconds 160
        [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Toggle Clipboard")
        $clipHwnd = Wait-T3kWindowByTitleContains -Session $Session -TitleSubstring "Tools3000_ClipboardUi" -TimeoutMs 5000
        Assert-T3kCondition -Condition ($clipHwnd -ne [IntPtr]::Zero) -Message "[4/4] Chrome 地址栏测试阶段唤起剪贴板失败"
        Start-Sleep -Milliseconds 280
        Place-ClipboardOnRight -ClipHwnd $clipHwnd

        [T3kBatchDragE2EHelper]::CtrlDown()
        try {
            $oPt2 = Get-CardCenterPoint -ClipHwnd $clipHwnd -RowIndex 2 -BatchBarVisible $false
            [T3kBatchDragE2EHelper]::ClickAtPoint($oPt2[0], $oPt2[1])
            Start-Sleep -Milliseconds 130
            $oPt1 = Get-CardCenterPoint -ClipHwnd $clipHwnd -RowIndex 1 -BatchBarVisible $true
            [T3kBatchDragE2EHelper]::ClickAtPoint($oPt1[0], $oPt1[1])
            Start-Sleep -Milliseconds 120
        } finally {
            [T3kBatchDragE2EHelper]::CtrlUp()
        }
        Start-Sleep -Milliseconds 80
        [T3kBatchDragE2EHelper]::DragRealMouse($oPt1[0], $oPt1[1], $omniX, $omniY, 16, 18)
        Start-Sleep -Milliseconds 650

        [T3kBatchDragE2EHelper]::SendCtrlKey($VK_A)
        [T3kBatchDragE2EHelper]::SendCtrlKey($VK_C)
        Start-Sleep -Milliseconds 220
        $omniText = Get-ClipboardTextRetry
        Assert-T3kCondition -Condition ($omniText.Trim() -eq "T3K_ORDER_3_8804 T3K_ORDER_2_cw1234") -Message "[4/4] 批量文本拖入 Chrome 地址栏 Omnibox 结果不符！预期='T3K_ORDER_3_8804 T3K_ORDER_2_cw1234'，实际='$omniText'"
        Write-Host "[OK] 4b. 批量有序文本拖入 Chrome 地址栏 (Omnibox) 通过: '$($omniText.Trim())'"

        # 关掉剪贴板窗口供 ResetBarrier 洁净收尾
        if ([T3kE2EWin32]::IsWindowVisible($clipHwnd)) {
            [void][T3kE2EWin32]::PostMessageW($clipHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 150
        }
        Assert-T3kCondition -Condition (Test-T3kHostHealthy -Session $Session) -Message "E2E 收尾阶段宿主健康检查失败"
        Write-Host "[OK] 全部 4 大实机 E2E 域（跨UIPI拖窗 + High-IL AGY模型 + Notepad .txt + Chrome Omnibox与网页）100% 通过！"
    } finally {
        if ($chromeHwnd -ne [IntPtr]::Zero) {
            try { [void][T3kE2EWin32]::PostMessageW($chromeHwnd, [T3kE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero) } catch {}
            Start-Sleep -Milliseconds 250
        }
        if ($chromeProc) {
            try { if (-not $chromeProc.HasExited) { $chromeProc.Kill() } } catch {}
            try { $chromeProc.Dispose() } catch {}
        }
        if ($httpListener) {
            try { $httpListener.Stop(); $httpListener.Close() } catch {}
        }
        if ($httpPs) {
            try { $httpPs.Dispose() } catch {}
        }
        if ($httpRunspace) {
            try { $httpRunspace.Close(); $httpRunspace.Dispose() } catch {}
        }
        if ($highIlForm) {
            try { $highIlForm.Close(); $highIlForm.Dispose() } catch {}
        }
        try {
            if (Test-Path -LiteralPath $tempRoot) {
                Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
            }
        } catch {}
    }
}
