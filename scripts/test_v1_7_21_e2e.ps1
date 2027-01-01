# -----------------------------------------------------------------------------
# test_v1_7_21_e2e.ps1 — v1.7.21 实机操作系统级端到端门禁
# (#529 跨卷 dupe:/sizedupe: 重复检索、#532 非法 UTF-8 抗 0xc0000409 崩溃、
#  #527 QuickLook .pptx/.ppt 预览、#528 QuickLook 视频零句柄锁与零孤儿进程、
#  #533 键鼠统计长按连发默认过滤与本地统计独立停用)
# -----------------------------------------------------------------------------
# @t3k-e2e-id: v1-7-21-quicklook-stats-dupe
# @t3k-e2e-tier: release
# @t3k-e2e-order: 52
# @t3k-e2e-depends: t3k-app, t3k-service, tools3000_gpui_host, t3k-media-worker, t3k-search, t3k-hooks
# @t3k-e2e-paths: crates/t3k-search, crates/t3k-service, crates/t3k-hooks, crates/t3k-media-worker, crates/t3k-app, src/ui_gpui/gpui_host/src/views/quicklook, src/ui_gpui/gpui_host/src/views/stats_policy_bar.rs, src/ui_gpui/gpui_host/src/views/todo, scripts/test_v1_7_21_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 实机验证 v1.7.21 重复文件检索(dupe:/sizedupe:)、搜索服务非法字节抗崩溃、QuickLook PPTX/PPT/MP4 预览与零句柄锁及零孤儿进程、键鼠统计连发默认过滤与本地独立停用闭环
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 v1.7.21 (dupe/sizedupe + QuickLook PPT/Video + 键鼠统计) 实机 E2E " -ForegroundColor Cyan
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
$ServiceExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_Service.exe"))
$GpuiExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_GpuiHost.exe"))

if (-not (Test-Path -LiteralPath $ServiceExePath)) { throw "[ERROR] 缺少 Tools3000_Service.exe: $ServiceExePath" }
if (-not (Test-Path -LiteralPath $GpuiExePath)) { throw "[ERROR] 缺少 Tools3000_GpuiHost.exe: $GpuiExePath" }

Write-Host "[INFO] 主程序:   $ExePath" -ForegroundColor Gray
Write-Host "[INFO] 索引服务: $ServiceExePath" -ForegroundColor Gray
Write-Host "[INFO] GPUI宿主: $GpuiExePath" -ForegroundColor Gray

Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

if (-not ("V1721E2EWin32" -as [type])) {
    Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class V1721E2EWin32 {
    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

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

    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern uint RegisterWindowMessageW(string lpString);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint modifiers, uint virtualKey);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool UnregisterHotKey(IntPtr hWnd, int id);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint uCode, uint uMapType);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr CreateToolhelp32Snapshot(uint dwFlags, uint th32ProcessID);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern bool Process32FirstW(IntPtr hSnapshot, ref PROCESSENTRY32W lppe);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern bool Process32NextW(IntPtr hSnapshot, ref PROCESSENTRY32W lppe);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool CloseHandle(IntPtr hObject);

    public const uint INPUT_KEYBOARD = 1;
    public const uint KEYEVENTF_KEYUP = 0x0002;
    public const uint WM_CLOSE = 0x0010;
    public const uint WM_HOTKEY = 0x0312;

    public static IntPtr FindMessageWindowForPid(uint pid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint wp;
            GetWindowThreadProcessId(h, out wp);
            if (wp != pid) return true;
            var sb = new StringBuilder(128);
            GetClassNameW(h, sb, sb.Capacity);
            if (sb.ToString().IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static uint[] GetDescendantPids(uint rootPid) {
        var children = new Dictionary<uint, List<uint>>();
        IntPtr snap = CreateToolhelp32Snapshot(0x00000002u, 0);
        if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return new uint[0];
        try {
            var pe = new PROCESSENTRY32W();
            pe.dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32W));
            if (Process32FirstW(snap, ref pe)) {
                do {
                    List<uint> list;
                    if (!children.TryGetValue(pe.th32ParentProcessID, out list)) {
                        list = new List<uint>();
                        children[pe.th32ParentProcessID] = list;
                    }
                    list.Add(pe.th32ProcessID);
                } while (Process32NextW(snap, ref pe));
            }
        } finally {
            CloseHandle(snap);
        }

        var result = new List<uint>();
        var queue = new Queue<uint>();
        queue.Enqueue(rootPid);
        var visited = new HashSet<uint> { rootPid };
        while (queue.Count > 0) {
            uint cur = queue.Dequeue();
            List<uint> kids;
            if (children.TryGetValue(cur, out kids)) {
                foreach (uint k in kids) {
                    if (visited.Add(k)) {
                        result.Add(k);
                        queue.Enqueue(k);
                    }
                }
            }
        }
        return result.ToArray();
    }

    public static IntPtr FindVisibleWindowInTree(uint rootPid, int minW, int minH) {
        var pids = new HashSet<uint>(GetDescendantPids(rootPid));
        pids.Add(rootPid);
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint wp;
            GetWindowThreadProcessId(h, out wp);
            if (!pids.Contains(wp)) return true;
            if (!IsWindowVisible(h)) return true;
            RECT rc;
            if (!GetWindowRect(h, out rc)) return true;
            if ((rc.Right - rc.Left) < minW || (rc.Bottom - rc.Top) < minH) return true;
            found = h;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    public static void SendRawKeyEvent(ushort vk, bool keyUp) {
        var inp = new INPUT[1];
        inp[0].type = INPUT_KEYBOARD;
        inp[0].u.ki.wVk = vk;
        inp[0].u.ki.wScan = (ushort)MapVirtualKeyW(vk, 0);
        inp[0].u.ki.dwFlags = keyUp ? KEYEVENTF_KEYUP : 0u;
        inp[0].u.ki.time = 0;
        inp[0].u.ki.dwExtraInfo = IntPtr.Zero;
        SendInput(1, inp, Marshal.SizeOf(typeof(INPUT)));
    }
}
"@
}

function Get-IdleHotkeyText {
    $modifiers = [uint32](0x0001 -bor 0x0002 -bor 0x0004 -bor 0x4000)
    foreach ($cand in @(
        @{ Text = 'Ctrl+Alt+Shift+F24'; Key = [uint32]0x87 },
        @{ Text = 'Ctrl+Alt+Shift+F23'; Key = [uint32]0x86 },
        @{ Text = 'Ctrl+Alt+Shift+F21'; Key = [uint32]0x84 }
    )) {
        if ([V1721E2EWin32]::RegisterHotKey([IntPtr]::Zero, 0x7361, $modifiers, $cand.Key)) {
            [void][V1721E2EWin32]::UnregisterHotKey([IntPtr]::Zero, 0x7361)
            return $cand.Text
        }
    }
    return "Ctrl+Alt+Shift+F24"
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
    try {
        $fs = [System.IO.FileStream]::new($resolved, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
            try { return $sr.ReadToEnd() } finally { $sr.Dispose() }
        } finally { $fs.Dispose() }
    } catch { return "" }
}

function Invoke-SearchPipeRpc([string]$PipeName, [hashtable]$PayloadObj, [int]$ConnectTimeoutMs = 4000) {
    $jsonText = $PayloadObj | ConvertTo-Json -Depth 6 -Compress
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
            if ($n -le 0) { throw "搜索管道在读取响应头时提前断开" }
            $readHdr += $n
        }
        $respLen = [System.BitConverter]::ToUInt32($respHeader, 0)
        if ($respLen -eq 0 -or $respLen -gt 67108864) {
            throw "搜索管道返回非法帧长度: $respLen"
        }

        $respBuf = New-Object byte[] $respLen
        $readBody = 0
        while ($readBody -lt $respLen) {
            $n = $client.Read($respBuf, $readBody, [int]($respLen - $readBody))
            if ($n -le 0) { throw "搜索管道在读取响应体时提前断开 ($readBody / $respLen)" }
            $readBody += $n
        }
        $respJson = [System.Text.Encoding]::UTF8.GetString($respBuf)
        return ($respJson | ConvertFrom-Json)
    } finally {
        $client.Dispose()
    }
}

function New-MinimalPptxFile([string]$OutPath) {
    if (Test-Path -LiteralPath $OutPath) { Remove-Item -LiteralPath $OutPath -Force }
    $zip = [System.IO.Compression.ZipFile]::Open($OutPath, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        $entries = @{
            "[Content_Types].xml" = @'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
</Types>
'@
            "_rels/.rels" = @'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>
'@
            "ppt/presentation.xml" = @'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
</p:presentation>
'@
            "ppt/_rels/presentation.xml.rels" = @'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>
'@
            "ppt/slides/slide1.xml" = @'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree>
    <p:sp>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Tools3000 v1.7.21 QuickLook PPTX Slide One</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>
'@
        }
        foreach ($kv in $entries.GetEnumerator()) {
            $e = $zip.CreateEntry($kv.Key)
            $sw = [System.IO.StreamWriter]::new($e.Open(), [System.Text.UTF8Encoding]::new($false))
            try { $sw.Write($kv.Value) } finally { $sw.Dispose() }
        }
    } finally {
        $zip.Dispose()
    }
}

function New-MinimalLegacyPptFile([string]$OutPath) {
    # 构造 4 扇区合法 OLE2/CFBF 头（512B 扇区：Header + FAT + Directory + PowerPoint Document 流）
    $buf = New-Object byte[] (512 * 4)
    # OLE2 signature
    [byte[]]$sig = @(0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1)
    [Array]::Copy($sig, 0, $buf, 0, 8)
    # Minor=0x003E, Major=0x0003, ByteOrder=0xFFFE, SectorShift=9 (512), MiniShift=6 (64)
    [BitConverter]::GetBytes([uint16]0x003E).CopyTo($buf, 0x18)
    [BitConverter]::GetBytes([uint16]0x0003).CopyTo($buf, 0x1A)
    [BitConverter]::GetBytes([uint16]0xFFFE).CopyTo($buf, 0x1C)
    [BitConverter]::GetBytes([uint16]0x0009).CopyTo($buf, 0x1E)
    [BitConverter]::GetBytes([uint16]0x0006).CopyTo($buf, 0x20)
    # NumFatSectors = 1, FirstDirSector = 1, MiniStreamCutoff = 4096, FirstMiniFat = ENDOFCHAIN, FirstDifat = ENDOFCHAIN
    [BitConverter]::GetBytes([uint32]1).CopyTo($buf, 0x2C)
    [BitConverter]::GetBytes([uint32]1).CopyTo($buf, 0x30)
    [BitConverter]::GetBytes([uint32]4096).CopyTo($buf, 0x38)
    [BitConverter]::GetBytes([uint32]0xFFFFFFFEu).CopyTo($buf, 0x3C)
    [BitConverter]::GetBytes([uint32]0xFFFFFFFEu).CopyTo($buf, 0x44)
    # DIFAT[0] = 0 (FAT in sector 0), rest FREESECT
    [BitConverter]::GetBytes([uint32]0).CopyTo($buf, 0x4C)
    for ($i = 1; $i -lt 109; $i++) {
        [BitConverter]::GetBytes([uint32]0xFFFFFFFFu).CopyTo($buf, 0x4C + $i * 4)
    }
    # Sector 0 (offset 512): FAT -> [0]=FATSECT, [1]=ENDOFCHAIN (dir), [2]=ENDOFCHAIN (ppt stream)
    [BitConverter]::GetBytes([uint32]0xFFFFFFFDu).CopyTo($buf, 512 + 0)
    [BitConverter]::GetBytes([uint32]0xFFFFFFFEu).CopyTo($buf, 512 + 4)
    [BitConverter]::GetBytes([uint32]0xFFFFFFFEu).CopyTo($buf, 512 + 8)
    for ($i = 3; $i -lt 128; $i++) {
        [BitConverter]::GetBytes([uint32]0xFFFFFFFFu).CopyTo($buf, 512 + $i * 4)
    }
    # Sector 1 (offset 1024): Directory Entry 0 (Root Entry) & Entry 1 ("PowerPoint Document")
    $rootName = [System.Text.Encoding]::Unicode.GetBytes("Root Entry`0")
    [Array]::Copy($rootName, 0, $buf, 1024, $rootName.Length)
    [BitConverter]::GetBytes([uint16]$rootName.Length).CopyTo($buf, 1024 + 0x40)
    $buf[1024 + 0x42] = 5 # Root Storage
    $buf[1024 + 0x43] = 1 # Black
    [BitConverter]::GetBytes([uint32]0xFFFFFFFFu).CopyTo($buf, 1024 + 0x44)
    [BitConverter]::GetBytes([uint32]0xFFFFFFFFu).CopyTo($buf, 1024 + 0x48)
    [BitConverter]::GetBytes([uint32]1).CopyTo($buf, 1024 + 0x4C) # Child = 1
    [BitConverter]::GetBytes([uint32]0xFFFFFFFEu).CopyTo($buf, 1024 + 0x74)

    $pptEntryOff = 1024 + 128
    $streamName = [System.Text.Encoding]::Unicode.GetBytes("PowerPoint Document`0")
    [Array]::Copy($streamName, 0, $buf, $pptEntryOff, $streamName.Length)
    [BitConverter]::GetBytes([uint16]$streamName.Length).CopyTo($buf, $pptEntryOff + 0x40)
    $buf[$pptEntryOff + 0x42] = 2 # Stream
    $buf[$pptEntryOff + 0x43] = 1
    [BitConverter]::GetBytes([uint32]0xFFFFFFFFu).CopyTo($buf, $pptEntryOff + 0x44)
    [BitConverter]::GetBytes([uint32]0xFFFFFFFFu).CopyTo($buf, $pptEntryOff + 0x48)
    [BitConverter]::GetBytes([uint32]0xFFFFFFFFu).CopyTo($buf, $pptEntryOff + 0x4C)
    [BitConverter]::GetBytes([uint32]2).CopyTo($buf, $pptEntryOff + 0x74) # Start sector = 2
    [BitConverter]::GetBytes([uint32]512).CopyTo($buf, $pptEntryOff + 0x78) # Size = 512

    # Sector 2 (offset 1536): PowerPoint TextCharsAtom (type=0x0FA0)
    $slideText = [System.Text.Encoding]::Unicode.GetBytes("Tools3000 Legacy PPT Slide One")
    [BitConverter]::GetBytes([uint16]0x0000).CopyTo($buf, 1536 + 0)
    [BitConverter]::GetBytes([uint16]0x0FA0).CopyTo($buf, 1536 + 2)
    [BitConverter]::GetBytes([uint32]$slideText.Length).CopyTo($buf, 1536 + 4)
    [Array]::Copy($slideText, 0, $buf, 1536 + 8, $slideText.Length)

    [System.IO.File]::WriteAllBytes($OutPath, $buf)
}

function New-MinimalMp4File([string]$OutPath) {
    # 优先使用本机 ffmpeg 生成真实可播放 0.4s H.264 MP4；若无 ffmpeg 则写入标准 ftyp+moov 头部样本供 MFPlay 容错/回退闭环验证
    $ffmpeg = Get-Command "ffmpeg" -ErrorAction SilentlyContinue
    if ($ffmpeg) {
        & $ffmpeg.Source -y -f lavfi -i "color=c=0x224488:s=160x120:d=0.5" -c:v libx264 -pix_fmt yuv420p -movflags +faststart "$OutPath" 2>$null
        if ($LASTEXITCODE -eq 0 -and (Test-Path -LiteralPath $OutPath) -and (Get-Item -LiteralPath $OutPath).Length -gt 256) {
            return
        }
    }
    [byte[]]$ftyp = @(
        0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70,
        0x69, 0x73, 0x6F, 0x6D, 0x00, 0x00, 0x02, 0x00,
        0x69, 0x73, 0x6F, 0x6D, 0x69, 0x73, 0x6F, 0x32,
        0x00, 0x00, 0x00, 0x08, 0x66, 0x72, 0x65, 0x65
    )
    [System.IO.File]::WriteAllBytes($OutPath, $ftyp)
}

function Get-HarnessServiceProcesses {
    return @(Get-Process -Name "Tools3000_Service" -ErrorAction SilentlyContinue | Where-Object {
        try {
            ([System.IO.Path]::GetFullPath([string]$_.Path)).Equals($ServiceExePath, [System.StringComparison]::OrdinalIgnoreCase)
        } catch { $false }
    })
}

function Stop-IsolatedProcessTree([System.Diagnostics.Process]$Proc) {
    if (-not $Proc) { return }
    try {
        if (-not $Proc.HasExited) {
            $msgWnd = [V1721E2EWin32]::FindMessageWindowForPid([uint32]$Proc.Id)
            if ($msgWnd -ne [IntPtr]::Zero) {
                [void][V1721E2EWin32]::PostMessageW($msgWnd, [V1721E2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            }
            if (-not $Proc.WaitForExit(4000)) {
                $Proc.Kill($true)
                [void]$Proc.WaitForExit(3000)
            }
        }
    } catch {}
    Start-Sleep -Milliseconds 150
}

function Assert-ZeroExclusiveFileLock([string]$Path, [int]$Retries = 15) {
    for ($i = 0; $i -lt $Retries; $i++) {
        try {
            $fs = [System.IO.FileStream]::new(
                $Path,
                [System.IO.FileMode]::Open,
                [System.IO.FileAccess]::ReadWrite,
                [System.IO.FileShare]::None
            )
            $fs.Dispose()
            return
        } catch {
            Start-Sleep -Milliseconds 120
        }
    }
    throw "[FAIL] 关闭 QuickLook 预览后文件仍被进程句柄锁死（独占打开失败）: $Path"
}

$UniqueTag = "$PID" + "_" + ([Guid]::NewGuid().ToString("N").Substring(0, 6))
$HarnessRoot = Join-Path $ProjectRoot "build\v1-7-21-e2e-$UniqueTag"
New-Item -ItemType Directory -Path $HarnessRoot -Force | Out-Null

$activeProcs = New-Object 'System.Collections.Generic.List[System.Diagnostics.Process]'

try {
    # =========================================================================
    # [1/4] #529 跨目录 dupe:/sizedupe: 重复文件检索 + #532 非法 UTF-8 抗崩溃
    # =========================================================================
    Write-Host "`n── [1/4] E2E #529 dupe:/sizedupe: 重复检索与 #532 非法 UTF-8 抗 0xc0000409 崩溃 ──" -ForegroundColor Cyan
    $PipeToken = [Guid]::NewGuid().ToString("N").ToLowerInvariant()
    $PipeShortName = "Tools3000SearchPipe-$PipeToken"

    $s1Root = Join-Path $HarnessRoot "stage1_search"
    $s1Local = Join-Path $s1Root "LocalAppData"
    $s1Roam = Join-Path $s1Root "RoamingAppData"
    $s1Data = Join-Path $s1Root "Tools3000Data"
    $s1Cfg = Join-Path $s1Data "config"
    $s1Logs = Join-Path $s1Data "logs"
    $corpusDir = Join-Path $s1Root "Corpus_$UniqueTag"
    $subA = Join-Path $corpusDir "subA"
    $subB = Join-Path $corpusDir "subB"
    New-Item -ItemType Directory -Path $s1Local, $s1Roam, $s1Data, $s1Cfg, $s1Logs, $subA, $subB -Force | Out-Null

    # 同名组（不同大小，命中 dupe:，不命中 sizedupe:）
    $dupeName = "t3k_dupe_name_$UniqueTag.txt"
    [System.IO.File]::WriteAllText((Join-Path $subA $dupeName), ("A" * 111), [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $subB $dupeName), ("B" * 222), [System.Text.UTF8Encoding]::new($false))

    # 同大小组（不同文件名，精确 1357 字节，命中 sizedupe:，不命中 dupe:）
    $sizeNameA = "t3k_size_alpha_$UniqueTag.dat"
    $sizeNameB = "t3k_size_beta_$UniqueTag.dat"
    [System.IO.File]::WriteAllText((Join-Path $subA $sizeNameA), ("X" * 1357), [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $subB $sizeNameB), ("Y" * 1357), [System.Text.UTF8Encoding]::new($false))

    # 唯一干扰文件（97 字节，绝不得被 dupe: 或 sizedupe: 命中）
    $uniqueName = "t3k_unique_only_$UniqueTag.txt"
    [System.IO.File]::WriteAllText((Join-Path $subA $uniqueName), ("U" * 97), [System.Text.UTF8Encoding]::new($false))

    # 非法 UTF-8 混合文本样本（验证 #532 PipeWorkerThread 永不抛 type_error -> 0xc0000409）
    $badUtf8Name = "t3k_bad_utf8_$UniqueTag.txt"
    $badSentinel = "T3K_BADUTF8_SENTINEL_$UniqueTag"
    $prefixBytes = [System.Text.Encoding]::UTF8.GetBytes("header $badSentinel ")
    [byte[]]$invalidBytes = @(0xFF, 0xFE, 0x80, 0xC0, 0xAF, 0xED, 0xA0, 0x80, 0x0A)
    $suffixBytes = [System.Text.Encoding]::UTF8.GetBytes("tail ok`n")
    $combinedBad = New-Object byte[] ($prefixBytes.Length + $invalidBytes.Length + $suffixBytes.Length)
    [Array]::Copy($prefixBytes, 0, $combinedBad, 0, $prefixBytes.Length)
    [Array]::Copy($invalidBytes, 0, $combinedBad, $prefixBytes.Length, $invalidBytes.Length)
    [Array]::Copy($suffixBytes, 0, $combinedBad, $prefixBytes.Length + $invalidBytes.Length, $suffixBytes.Length)
    [System.IO.File]::WriteAllBytes((Join-Path $subB $badUtf8Name), $combinedBad)

    $corpusDrive = ([System.IO.Path]::GetPathRoot($corpusDir)).Substring(0, 1).ToUpperInvariant()
    $searchHotkey = Get-IdleHotkeyText
    $s1ConfigJson = @{
        general = @{ runAsAdmin = $false; autoStart = $false }
        updates = @{ autoCheck = $false }
        plugins = @{
            search  = @{ enabled = $true }
            capture = @{ enabled = $false }
            gesture = @{ enabled = $false }
            keycast = @{ enabled = $false }
        }
        hotkeys = @{ 'Toggle Search' = $searchHotkey }
        search  = @{
            pipeToken            = $PipeToken
            enabledDrives        = $corpusDrive
            pinyinEnabled        = $true
            autoBypassFullscreen = $false
        }
    } | ConvertTo-Json -Depth 5
    [System.IO.File]::WriteAllText((Join-Path $s1Cfg "config.json"), $s1ConfigJson, [System.Text.UTF8Encoding]::new($false))

    Get-HarnessServiceProcesses | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 250

    $psi1 = [System.Diagnostics.ProcessStartInfo]::new()
    $psi1.FileName = $ExePath
    $psi1.WorkingDirectory = $BinDir
    $psi1.UseShellExecute = $false
    $psi1.Arguments = "--no-elevate --force-portable-search-service --lifecycle-test-instance --namespace $Namespace"
    $psi1.EnvironmentVariables["LOCALAPPDATA"] = $s1Local
    $psi1.EnvironmentVariables["APPDATA"] = $s1Roam
    $psi1.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi1.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $s1Data
    $psi1.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $s1Data
    $psi1.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi1.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi1.EnvironmentVariables["TOOLS3000_TEST_ONLY_DRIVE"] = $corpusDrive
    $psi1.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
    $proc1 = [System.Diagnostics.Process]::Start($psi1)
    [void]$activeProcs.Add($proc1)

    $s1LogPath = Join-Path $s1Logs ("{0}_host.log" -f $Namespace)
    $searchHkId = -1
    for ($i = 0; $i -lt 40; $i++) {
        $lt = Get-LogTextSafe $s1LogPath
        $m = [regex]::Matches($lt, 'name=Toggle Search,\s*def=.*\bid=(\d+)')
        if ($m.Count -gt 0) { $searchHkId = [int]$m[$m.Count - 1].Groups[1].Value; break }
        Start-Sleep -Milliseconds 100
    }
    if ($searchHkId -lt 0) { throw "[1/4] 未能读取 Toggle Search 热键 ID！" }
    $msgWnd1 = [V1721E2EWin32]::FindMessageWindowForPid([uint32]$proc1.Id)
    [void][V1721E2EWin32]::PostMessageW($msgWnd1, [V1721E2EWin32]::WM_HOTKEY, [IntPtr]$searchHkId, [IntPtr]::Zero)

    $ready = $false
    $swReady = [System.Diagnostics.Stopwatch]::StartNew()
    while ($swReady.Elapsed.TotalSeconds -lt 90) {
        try {
            $probe = Invoke-SearchPipeRpc -PipeName $PipeShortName -PayloadObj @{
                query      = $UniqueTag
                searchMode = "name"
                drives     = @($corpusDrive)
                limit      = 10
            } -ConnectTimeoutMs 1500
            if (-not $probe.initializing -and -not $probe.error) { $ready = $true; break }
        } catch {}
        Start-Sleep -Milliseconds 250
    }
    if (-not $ready) { throw "[1/4] 搜索服务未在 90s 内就绪！" }
    [void](Invoke-SearchPipeRpc -PipeName $PipeShortName -PayloadObj @{ action = "catchup" } -ConnectTimeoutMs 3000)

    # 1A. dupe: 同名重复检索
    $dupeRes = Invoke-SearchPipeRpc -PipeName $PipeShortName -PayloadObj @{
        action = "openViewport"
        query  = "`"$corpusDir`" dupe:"
        drives = @($corpusDrive)
        limit  = 50
    } -ConnectTimeoutMs 5000
    if (-not $dupeRes.success) { throw "[1/4] dupe: openViewport 返回失败！" }
    if ($dupeRes.duplicateMode -ne "name") { throw "[1/4] dupe: 未返回 duplicateMode=name，实际=$($dupeRes.duplicateMode)" }
    if ([int]$dupeRes.duplicateGroups -lt 1) { throw "[1/4] dupe: duplicateGroups 异常=$($dupeRes.duplicateGroups)" }
    $dupeNames = @($dupeRes.results | ForEach-Object { [string]$_.name })
    $dupeHits = @($dupeNames | Where-Object { $_ -eq $dupeName })
    if ($dupeHits.Count -ne 2) { throw "[1/4] dupe: 预期命中 2 条 $dupeName，实际=$($dupeHits.Count)，全结果=$($dupeNames -join ',')" }
    if ($dupeNames -contains $uniqueName) { throw "[1/4] dupe: 误召回了唯一文件 $uniqueName！" }
    Write-Host "  [OK] dupe: 精准命中同名重复组 (groups=$($dupeRes.duplicateGroups), hits=$($dupeHits.Count), 零误召回唯一文件)！" -ForegroundColor Green

    # 1B. sizedupe: 同大小重复检索
    $sizeRes = Invoke-SearchPipeRpc -PipeName $PipeShortName -PayloadObj @{
        action = "openViewport"
        query  = "`"$corpusDir`" sizedupe:"
        drives = @($corpusDrive)
        limit  = 50
    } -ConnectTimeoutMs 5000
    if (-not $sizeRes.success) { throw "[1/4] sizedupe: openViewport 返回失败！" }
    if ($sizeRes.duplicateMode -ne "size") { throw "[1/4] sizedupe: 未返回 duplicateMode=size，实际=$($sizeRes.duplicateMode)" }
    $sizeNames = @($sizeRes.results | ForEach-Object { [string]$_.name })
    if (($sizeNames -notcontains $sizeNameA) -or ($sizeNames -notcontains $sizeNameB)) {
        throw "[1/4] sizedupe: 未同时命中 $sizeNameA 与 $sizeNameB，实际=$($sizeNames -join ',')"
    }
    if ($sizeNames -contains $uniqueName) { throw "[1/4] sizedupe: 误召回了唯一文件 $uniqueName！" }
    Write-Host "  [OK] sizedupe: 精准命中 1357B 同大小重复组 (groups=$($sizeRes.duplicateGroups))！" -ForegroundColor Green

    # 1C. #532 非法 UTF-8 内容搜索抗 0xc0000409 崩溃
    $badRes = Invoke-SearchPipeRpc -PipeName $PipeShortName -PayloadObj @{
        query      = "`"$corpusDir`" content:$badSentinel"
        searchMode = "content"
        drives     = @($corpusDrive)
        limit      = 20
    } -ConnectTimeoutMs 8000
    $aliveProbe = Invoke-SearchPipeRpc -PipeName $PipeShortName -PayloadObj @{ action = "getDbStats" } -ConnectTimeoutMs 2000
    if ([int64]$aliveProbe.totalRecords -lt 10) {
        throw "[1/4] 非法 UTF-8 全文检索后搜索服务探活异常！"
    }
    Write-Host "  [OK] #532 非法 UTF-8 全文检索返回合法 JSON 且服务零崩溃持续响应 (records=$($aliveProbe.totalRecords))！" -ForegroundColor Green

    Stop-IsolatedProcessTree -Proc $proc1
    Get-HarnessServiceProcesses | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 200

    # =========================================================================
    # [2/4] & [3/4] #527 QuickLook .pptx/.ppt + #528 .mp4 实机预览、零句柄锁与零孤儿
    # =========================================================================
    Write-Host "`n── [2/4] & [3/4] E2E #527/.pptx/.ppt & #528/.mp4 QuickLook 预览、零句柄锁死与零孤儿进程 ──" -ForegroundColor Cyan
    $s2Root = Join-Path $HarnessRoot "stage2_quicklook"
    $s2Local = Join-Path $s2Root "LocalAppData"
    $s2Roam = Join-Path $s2Root "RoamingAppData"
    $s2Data = Join-Path $s2Root "Tools3000Data"
    $s2Cfg = Join-Path $s2Data "config"
    $s2Logs = Join-Path $s2Data "logs"
    $mediaDir = Join-Path $s2Root "media"
    New-Item -ItemType Directory -Path $s2Local, $s2Roam, $s2Data, $s2Cfg, $s2Logs, $mediaDir -Force | Out-Null

    $pptxPath = Join-Path $mediaDir "sample_deck_$UniqueTag.pptx"
    $pptPath  = Join-Path $mediaDir "legacy_deck_$UniqueTag.ppt"
    $mp4Path  = Join-Path $mediaDir "sample_clip_$UniqueTag.mp4"
    New-MinimalPptxFile -OutPath $pptxPath
    New-MinimalLegacyPptFile -OutPath $pptPath
    New-MinimalMp4File -OutPath $mp4Path

    $s2ConfigJson = @{
        general   = @{ runAsAdmin = $false; autoStart = $false }
        updates   = @{ autoCheck = $false }
        quicklook = @{ enabled = $true }
        plugins   = @{
            quick_look = @{ enabled = $true }
            capture    = @{ enabled = $false }
            gesture    = @{ enabled = $false }
            keycast    = @{ enabled = $false }
            search     = @{ enabled = $false }
        }
    } | ConvertTo-Json -Depth 5
    [System.IO.File]::WriteAllText((Join-Path $s2Cfg "config.json"), $s2ConfigJson, [System.Text.UTF8Encoding]::new($false))

    $psi2 = [System.Diagnostics.ProcessStartInfo]::new()
    $psi2.FileName = $ExePath
    $psi2.WorkingDirectory = $BinDir
    $psi2.UseShellExecute = $false
    $psi2.Arguments = "--no-elevate --lifecycle-test-instance --namespace $Namespace --quicklook `"$pptxPath`""
    $psi2.EnvironmentVariables["LOCALAPPDATA"] = $s2Local
    $psi2.EnvironmentVariables["APPDATA"] = $s2Roam
    $psi2.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi2.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $s2Data
    $psi2.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $s2Data
    $psi2.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi2.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi2.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
    $proc2 = [System.Diagnostics.Process]::Start($psi2)
    [void]$activeProcs.Add($proc2)

    $qlHwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 60; $i++) {
        if ($proc2.HasExited) { throw "[2/4] 唤起 .pptx QuickLook 期间主进程异常退出 (exit=$($proc2.ExitCode))！" }
        $qlHwnd = [V1721E2EWin32]::FindVisibleWindowInTree([uint32]$proc2.Id, 320, 220)
        if ($qlHwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 120
    }
    if ($qlHwnd -eq [IntPtr]::Zero) { throw "[2/4] 启动 --quicklook <pptx> 后未弹出可见的 GPUI QuickLook 窗口！" }
    Write-Host ("  [OK] .pptx QuickLook 窗口真实弹出可见 (HWND=0x{0:X8})！" -f $qlHwnd.ToInt64()) -ForegroundColor Green

    $msgWnd2 = [V1721E2EWin32]::FindMessageWindowForPid([uint32]$proc2.Id)
    $wmShellAction = [V1721E2EWin32]::RegisterWindowMessageW("Tools3000_ShellAction_Request")
    $cliShellFile = Join-Path $s2Cfg "cli_shell_action.json"

    # 热切换至旧版二进制 .ppt 样本
    $pptActionJson = @{ action = "quicklook"; path = $pptPath } | ConvertTo-Json -Compress
    [System.IO.File]::WriteAllText($cliShellFile, $pptActionJson, [System.Text.UTF8Encoding]::new($false))
    [void][V1721E2EWin32]::PostMessageW($msgWnd2, $wmShellAction, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 900
    if ($proc2.HasExited) { throw "[2/4] 切换预览 .ppt 后主进程崩溃 (exit=$($proc2.ExitCode))！" }
    Write-Host "  [OK] 旧版二进制 .ppt 热切换预览稳定零崩溃！" -ForegroundColor Green

    # 热切换至 .mp4 视频样本
    $mp4ActionJson = @{ action = "quicklook"; path = $mp4Path } | ConvertTo-Json -Compress
    [System.IO.File]::WriteAllText($cliShellFile, $mp4ActionJson, [System.Text.UTF8Encoding]::new($false))
    [void][V1721E2EWin32]::PostMessageW($msgWnd2, $wmShellAction, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 1200
    if ($proc2.HasExited) { throw "[3/4] 切换预览 .mp4 后主进程崩溃 (exit=$($proc2.ExitCode))！" }
    Write-Host "  [OK] .mp4 QuickLook 视频预览与 MFPlay/故事板管线稳定零崩溃！" -ForegroundColor Green

    # 优雅关闭主进程并校验：0 CRITICAL/FATAL + 0 孤儿 worker + 0 文件句柄锁死
    # 严格按进程 StartTime >= root.StartTime 过滤，彻底免疫 Windows 已回收 ParentPID 被开机常驻系统进程（如 csrss）误匹配
    $rootStartTime = $null
    try { $rootStartTime = $proc2.StartTime } catch {}
    $descBeforeClose = @()
    foreach ($candPid in [V1721E2EWin32]::GetDescendantPids([uint32]$proc2.Id)) {
        $candProc = Get-Process -Id $candPid -ErrorAction SilentlyContinue
        if (-not $candProc) { continue }
        $candStart = $null
        try { $candStart = $candProc.StartTime } catch { continue }
        if ($rootStartTime -and $candStart -lt $rootStartTime) { continue }
        $descBeforeClose += [PSCustomObject]@{ Id = $candPid; StartTime = $candStart; Name = $candProc.ProcessName }
    }
    Stop-IsolatedProcessTree -Proc $proc2
    Start-Sleep -Milliseconds 400

    foreach ($desc in $descBeforeClose) {
        $stillAlive = Get-Process -Id $desc.Id -ErrorAction SilentlyContinue
        if ($stillAlive) {
            $liveStart = $null
            try { $liveStart = $stillAlive.StartTime } catch {}
            if ($liveStart -and $liveStart -ne $desc.StartTime) { continue }
            try { Stop-Process -Id $desc.Id -Force -ErrorAction SilentlyContinue } catch {}
            throw "[3/4] 检测到 QuickLook 子进程/隔离 Worker 退出后残留孤儿进程 (PID=$($desc.Id), Name=$($stillAlive.ProcessName))！"
        }
    }
    Assert-ZeroExclusiveFileLock -Path $pptxPath
    Assert-ZeroExclusiveFileLock -Path $pptPath
    Assert-ZeroExclusiveFileLock -Path $mp4Path
    $s2LogText = Get-LogTextSafe (Join-Path $s2Logs ("{0}_host.log" -f $Namespace))
    if ($s2LogText -match '\[critical\]|\[FATAL\]') {
        $critLines = ($s2LogText -split "`r?`n" | Where-Object { $_ -match '\[critical\]|\[FATAL\]' }) -join "`n"
        throw "[3/4] QuickLook 日志中发现 CRITICAL/FATAL 级异常:`n$critLines"
    }
    Write-Host "  [OK] QuickLook 退出后 0 孤儿 Worker 进程残留且 .pptx/.ppt/.mp4 独占打开 0 句柄锁死！" -ForegroundColor Green

    # =========================================================================
    # [4/4] #533 键鼠统计 OS 级实机闭环：长按连发默认过滤 + 本地独立停用开关
    # =========================================================================
    Write-Host "`n── [4/4] E2E #533 键鼠统计真实 WH_KEYBOARD_LL 连发过滤与本地开关独立停用 ──" -ForegroundColor Cyan
    $VK_F22 = [uint16]0x85 # 133：无副作用功能键

    # 4A: 默认 enabled=true, countKeyRepeat=false -> 1 次按下 + 4 次长按连发 KEYDOWN + 1 次 KEYUP => 必须精确记 1 次
    $s4aRoot = Join-Path $HarnessRoot "stage4a_stats_repeat"
    $s4aLocal = Join-Path $s4aRoot "LocalAppData"
    $s4aRoam = Join-Path $s4aRoot "RoamingAppData"
    $s4aData = Join-Path $s4aRoot "Tools3000Data"
    $s4aCfg = Join-Path $s4aData "config"
    $s4aLogs = Join-Path $s4aData "logs"
    New-Item -ItemType Directory -Path $s4aLocal, $s4aRoam, $s4aData, $s4aCfg, $s4aLogs -Force | Out-Null

    $s4aConfigJson = @{
        general = @{ runAsAdmin = $false; autoStart = $false }
        updates = @{ autoCheck = $false }
        stats   = @{ enabled = $true; countKeyRepeat = $false }
        plugins = @{ capture = @{ enabled = $false }; gesture = @{ enabled = $false }; keycast = @{ enabled = $false }; search = @{ enabled = $false } }
    } | ConvertTo-Json -Depth 5
    [System.IO.File]::WriteAllText((Join-Path $s4aCfg "config.json"), $s4aConfigJson, [System.Text.UTF8Encoding]::new($false))

    $psi4a = [System.Diagnostics.ProcessStartInfo]::new()
    $psi4a.FileName = $ExePath
    $psi4a.WorkingDirectory = $BinDir
    $psi4a.UseShellExecute = $false
    $psi4a.Arguments = "--no-elevate --lifecycle-test-instance --namespace $Namespace"
    $psi4a.EnvironmentVariables["LOCALAPPDATA"] = $s4aLocal
    $psi4a.EnvironmentVariables["APPDATA"] = $s4aRoam
    $psi4a.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi4a.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $s4aData
    $psi4a.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $s4aData
    $psi4a.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi4a.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi4a.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
    $psi4a.EnvironmentVariables["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
    $proc4a = [System.Diagnostics.Process]::Start($psi4a)
    [void]$activeProcs.Add($proc4a)

    # 等待键盘钩子安装完成
    $hookReady = $false
    for ($i = 0; $i -lt 50; $i++) {
        $lt = Get-LogTextSafe (Join-Path $s4aLogs ("{0}_host.log" -f $Namespace))
        if ($lt -match "键盘钩子|KeyboardHook|按键统计管理器初始化成功|全局独立高优先级输入线程已启动[^\r\n]*kb_hook=true") {
            $msgCheck = [V1721E2EWin32]::FindMessageWindowForPid([uint32]$proc4a.Id)
            if ($msgCheck -ne [IntPtr]::Zero) { $hookReady = $true; break }
        }
        Start-Sleep -Milliseconds 100
    }
    if (-not $hookReady) { throw "[4/4-A] 隔离宿主未在 5s 内完成键钩初始化！" }
    Start-Sleep -Milliseconds 200

    # 模拟 1 次物理长按（连续 5 次 KEYDOWN + 1 次 KEYUP）
    for ($rep = 0; $rep -lt 5; $rep++) {
        [V1721E2EWin32]::SendRawKeyEvent($VK_F22, $false)
        Start-Sleep -Milliseconds 30
    }
    [V1721E2EWin32]::SendRawKeyEvent($VK_F22, $true)
    Start-Sleep -Milliseconds 150

    Stop-IsolatedProcessTree -Proc $proc4a
    $statsFile4a = Join-Path $s4aData "stats\stats.json"
    if (-not (Test-Path -LiteralPath $statsFile4a)) {
        throw "[4/4-A] 优雅退出后未在沙箱生成 stats/stats.json: $statsFile4a"
    }
    $todayKey = (Get-Date).ToString("yyyy-MM-dd")
    $statsObj4a = (Get-Content -LiteralPath $statsFile4a -Raw -Encoding UTF8) | ConvertFrom-Json
    $todayObj4a = $statsObj4a.$todayKey
    $f22Count4a = if ($todayObj4a -and $todayObj4a.keyMap -and $todayObj4a.keyMap.PSObject.Properties["133"]) {
        [int64]$todayObj4a.keyMap."133"
    } else { 0 }
    if ($f22Count4a -ne 1) {
        throw "[4/4-A] 默认去连发模式注入 5 次连发 F22 KEYDOWN + 1 次 KEYUP，预期计 1 次，实际=$f22Count4a！"
    }
    Write-Host "  [OK] #533 真实 WH_KEYBOARD_LL 5 连发长按 F22 精确去重计为 1 次！" -ForegroundColor Green

    # 4B: 关闭本地统计开关 enabled=false（不触碰任何隐私/遥测配置）-> 独立敲击 3 次 F22 必须 0 计入
    $s4bRoot = Join-Path $HarnessRoot "stage4b_stats_disabled"
    $s4bLocal = Join-Path $s4bRoot "LocalAppData"
    $s4bRoam = Join-Path $s4bRoot "RoamingAppData"
    $s4bData = Join-Path $s4bRoot "Tools3000Data"
    $s4bCfg = Join-Path $s4bData "config"
    $s4bLogs = Join-Path $s4bData "logs"
    New-Item -ItemType Directory -Path $s4bLocal, $s4bRoam, $s4bData, $s4bCfg, $s4bLogs -Force | Out-Null

    $s4bConfigJson = @{
        general = @{ runAsAdmin = $false; autoStart = $false }
        updates = @{ autoCheck = $false }
        stats   = @{ enabled = $false; countKeyRepeat = $false }
        plugins = @{ capture = @{ enabled = $false }; gesture = @{ enabled = $false }; keycast = @{ enabled = $false }; search = @{ enabled = $false } }
    } | ConvertTo-Json -Depth 5
    [System.IO.File]::WriteAllText((Join-Path $s4bCfg "config.json"), $s4bConfigJson, [System.Text.UTF8Encoding]::new($false))

    $psi4b = [System.Diagnostics.ProcessStartInfo]::new()
    $psi4b.FileName = $ExePath
    $psi4b.WorkingDirectory = $BinDir
    $psi4b.UseShellExecute = $false
    $psi4b.Arguments = "--no-elevate --lifecycle-test-instance --namespace $Namespace"
    $psi4b.EnvironmentVariables["LOCALAPPDATA"] = $s4bLocal
    $psi4b.EnvironmentVariables["APPDATA"] = $s4bRoam
    $psi4b.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
    $psi4b.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $s4bData
    $psi4b.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $s4bData
    $psi4b.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
    $psi4b.EnvironmentVariables["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
    $psi4b.EnvironmentVariables["TOOLS3000_TEST_MODE"] = "1"
    $psi4b.EnvironmentVariables["TOOLS3000_ALLOW_INJECTED_KEYBOARD"] = "1"
    $proc4b = [System.Diagnostics.Process]::Start($psi4b)
    [void]$activeProcs.Add($proc4b)

    $hookReadyB = $false
    for ($i = 0; $i -lt 50; $i++) {
        $msgCheckB = [V1721E2EWin32]::FindMessageWindowForPid([uint32]$proc4b.Id)
        if ($msgCheckB -ne [IntPtr]::Zero) { $hookReadyB = $true; break }
        Start-Sleep -Milliseconds 100
    }
    if (-not $hookReadyB) { throw "[4/4-B] 隔离宿主未在 5s 内完成初始化！" }
    Start-Sleep -Milliseconds 250

    for ($tap = 0; $tap -lt 3; $tap++) {
        [V1721E2EWin32]::SendRawKeyEvent($VK_F22, $false)
        Start-Sleep -Milliseconds 30
        [V1721E2EWin32]::SendRawKeyEvent($VK_F22, $true)
        Start-Sleep -Milliseconds 40
    }
    Start-Sleep -Milliseconds 120

    Stop-IsolatedProcessTree -Proc $proc4b
    $statsFile4b = Join-Path $s4bData "stats\stats.json"
    $f22Count4b = 0
    if (Test-Path -LiteralPath $statsFile4b) {
        $statsObj4b = (Get-Content -LiteralPath $statsFile4b -Raw -Encoding UTF8) | ConvertFrom-Json
        $todayObj4b = $statsObj4b.$todayKey
        if ($todayObj4b -and $todayObj4b.keyMap -and $todayObj4b.keyMap.PSObject.Properties["133"]) {
            $f22Count4b = [int64]$todayObj4b.keyMap."133"
        }
    }
    if ($f22Count4b -ne 0) {
        throw "[4/4-B] 关闭 /stats/enabled=false 后仍记录了 F22 敲击次数=$f22Count4b！"
    }
    Write-Host "  [OK] #533 本地键鼠统计关闭后 3 次真实 F22 敲击严格 0 计入！" -ForegroundColor Green

    Write-Host "`n===============================================================================" -ForegroundColor Cyan
    Write-Host " [PASS] Tools3000 v1.7.21 实机端到端门禁 (4/4 关卡) 100% 全部通过！" -ForegroundColor Green
    Write-Host "===============================================================================" -ForegroundColor Cyan
}
finally {
    foreach ($p in $activeProcs) {
        Stop-IsolatedProcessTree -Proc $p
    }
    Get-HarnessServiceProcesses | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 200
    try {
        Remove-Item -LiteralPath $HarnessRoot -Recurse -Force -ErrorAction SilentlyContinue
    } catch {}
}
