#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Tools3000 L1/L2 统一 SSOT 内核资源卫生审计引擎 (Kernel Resource Hygiene Auditor)

.DESCRIPTION
    通过原生 Win32/NT P/Invoke (原生兼容 x64 与 ARM64 64 位 ABI) 零外部依赖审计 Tools3000 进程树资源卫生：
      1. 动态 ObjectTypeIndex 解析 (NtQuerySystemInformation(64) + NtQueryObject(2))，跨 Windows 10/11 Build 零硬编码；
      2. 0 自有进程僵尸线程/进程句柄门禁 (EXITED_ZOMBIE 归属 Tools3000/CRT/系统/未知一律 HARD FAIL；
         归属已知第三方输入法如 SogouPY.ime 则精确归因标注 [WARN] 透明透出)；
      3. 0 主进程托管 CLR / WebView2 / 第三方网盘 Shell 扩展污染校验 (+ SmokeCold 额外校验 /DELAYLOAD 冷模块)；
      4. 0 孤儿残留子进程守卫 (严格遵守 Tools3000_Service.exe DEMAND_START 按需常驻服务契约)；
      5. 输出完整 HandleTypeHistogram (含 Event 句柄精确计数) 供 L2 N 轮 OLS 斜率测漏引擎消费，
         严禁以不合理的冷态低句柄硬门槛倒逼主程序回收温热缓存。
#>
[CmdletBinding()]
param(
    [ValidateSet("LiveTree", "PostExitOrphanCheck", "WatchE2eSidecar")]
    [string]$Mode = "LiveTree",

    [ValidateSet("SmokeCold", "E2eActive", "LeakSlope")]
    [string]$Profile = "E2eActive",

    [int]$RootPid = 0,
    [string[]]$ExcludePids = @(),
    [string]$BinDirectory = "",
    [string]$StopSignalFile = "",
    [int]$PollIntervalMs = 1500,
    [int]$DeepAuditEveryN = 3,
    [string]$ReportPath = "",
    [switch]$EmitJson,
    [switch]$KillOrphans
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

# 统一展开 -ExcludePids（兼容 PowerShell 原生数组 @(1,2) 与跨进程 pwsh -File 传入的 "1,2"）
$ParsedExcludePids = New-Object System.Collections.Generic.List[int]
if ($ExcludePids) {
    foreach ($entry in $ExcludePids) {
        if ([string]::IsNullOrWhiteSpace($entry)) { continue }
        foreach ($tok in ($entry -split '[,;\s]+')) {
            $parsed = 0
            if ([int]::TryParse($tok.Trim(), [ref]$parsed) -and $parsed -gt 0) {
                $ParsedExcludePids.Add($parsed) | Out-Null
            }
        }
    }
}
[int[]]$NormalizedExcludePids = $ParsedExcludePids.ToArray()

# ==============================================================================
# 统一禁用 DLL 与三方 IME 透明归因规则表 (SSOT)
# ==============================================================================
$AlwaysForbiddenHostDlls = @(
    "clr.dll",
    "mscoree.dll",
    "mscoreei.dll",
    "coreclr.dll",
    "mscorlib.ni.dll",
    "msedgewebview2.dll",
    "WebView2Loader.dll"
)

# 第三方网盘 / 同步盘 Shell 扩展污染通配模式（主进程 Tools3000.exe 零容忍）
$ForbiddenShellExtRegexes = @(
    '^YunShellExt.*\.dll$',
    '^BaiduNetdiskShellExt.*\.dll$',
    '^QuarkShellExt.*\.dll$',
    '^AliyunDriveShellExt.*\.dll$',
    '^OneDriveShellExt.*\.dll$',
    '^FileSyncShell.*\.dll$',
    '^NutstoreShellExt.*\.dll$',
    '^iCloudShellExt.*\.dll$',
    '^DropboxExt.*\.dll$'
)

# P1 (Tools3000.exe) 全生命期严禁加载的重型 GPU / 编解码 / 视觉 / 推理 DLL 前缀（静/延迟导入表及运行期全适用）
$HostZeroHeavyDllPrefixes = @(
    "d3d11",
    "dxgi",
    "d2d1",
    "dcomp",
    "onnxruntime",
    "avcodec",
    "avformat",
    "avutil",
    "swscale",
    "swresample",
    "opencv",
    "webview2loader"
)

# SmokeCold 额外禁止冷启动提前加载的 /DELAYLOAD 重型媒体/视觉模块
$SmokeColdForbiddenDlls = @(
    "avcodec-62.dll",
    "avformat-62.dll",
    "avutil-60.dll",
    "swscale-9.dll",
    "swresample-6.dll",
    "libwebp.dll",
    "libwebpmux.dll",
    "opencv_imgproc4.dll",
    "opencv_imgcodecs4.dll",
    "opencv_photo4.dll",
    "opencv_dnn4.dll",
    "opencv_objdetect4.dll",
    "libprotobuf.dll",
    "directml.dll"
)

# 分档防灾难性爆炸安全阀（遵循响应速度红线：绝不以冷态低上限逼迫回收温热 D3D11/DComp/字体缓存，
# 温热增量泄漏由 L2 N 轮 OLS 斜率 + ΔEvent/N 引擎精确把关）
$ProfileBudgets = @{
    "SmokeCold" = @{
        MaxHostConcRTThreads = 0
        MaxHostHandles       = 2500
        MaxHostGdi           = 250
        MaxHostUser          = 250
        MaxHostThreads       = 60
        MaxTreeHandles       = 4500
        MaxTreeGdi           = 450
        MaxTreeUser          = 400
        MaxTreeThreads       = 110
    }
    "E2eActive" = @{
        MaxHostConcRTThreads = 12
        MaxHostHandles       = 6000
        MaxHostGdi           = 800
        MaxHostUser          = 600
        MaxHostThreads       = 120
        MaxTreeHandles       = 10000
        MaxTreeGdi           = 1200
        MaxTreeUser          = 1000
        MaxTreeThreads       = 220
    }
    "LeakSlope" = @{
        MaxHostConcRTThreads = 16
        MaxHostHandles       = 8000
        MaxHostGdi           = 1000
        MaxHostUser          = 800
        MaxHostThreads       = 150
        MaxTreeHandles       = 12000
        MaxTreeGdi           = 1500
        MaxTreeUser          = 1200
        MaxTreeThreads       = 260
    }
}

# ==============================================================================
# C# Win32/NT 内核 P/Invoke 审计核心 (原生兼容 x64 与 ARM64 64 位 ABI)
# ==============================================================================
if (-not ("Tools3000KernelHygiene" -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;

public static class Tools3000KernelHygiene {
    private const int SystemExtendedHandleInformation = 64;
    private const int ObjectTypeInformation = 2;
    private const int ThreadQuerySetWin32StartAddress = 9;
    private const uint STATUS_INFO_LENGTH_MISMATCH = 0xC0000004;
    private const uint STILL_ACTIVE = 259;
    public const long ZombieExitGraceMs = 1500;

    [StructLayout(LayoutKind.Sequential)]
    private struct FILETIME_RAW {
        public uint dwLowDateTime;
        public uint dwHighDateTime;
        public long ToInt64() {
            return (((long)dwHighDateTime) << 32) | (uint)dwLowDateTime;
        }
    }

    private const uint PROCESS_DUP_HANDLE = 0x0040;
    private const uint PROCESS_QUERY_INFORMATION = 0x0400;
    private const uint PROCESS_VM_READ = 0x0010;
    private const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;
    private const uint THREAD_QUERY_INFORMATION = 0x0040;
    private const uint THREAD_QUERY_LIMITED_INFORMATION = 0x0800;
    private const uint DUPLICATE_SAME_ACCESS = 0x00000002;
    private const uint TH32CS_SNAPTHREAD = 0x00000004;
    private const uint LIST_MODULES_ALL = 0x03;

    [StructLayout(LayoutKind.Sequential)]
    private struct SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX {
        public IntPtr Object;
        public UIntPtr UniqueProcessId;
        public UIntPtr HandleValue;
        public uint GrantedAccess;
        public ushort CreatorBackTraceIndex;
        public ushort ObjectTypeIndex;
        public uint HandleAttributes;
        public uint Reserved;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct UNICODE_STRING {
        public ushort Length;
        public ushort MaximumLength;
        public IntPtr Buffer;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MODULEINFO {
        public IntPtr lpBaseOfDll;
        public uint SizeOfImage;
        public IntPtr EntryPoint;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct THREADENTRY32 {
        public uint dwSize;
        public uint cntUsage;
        public uint th32ThreadID;
        public uint th32OwnerProcessID;
        public int tpBasePri;
        public int tpDeltaPri;
        public uint dwFlags;
    }

    [DllImport("ntdll.dll")]
    private static extern uint NtQuerySystemInformation(
        int SystemInformationClass,
        IntPtr SystemInformation,
        int SystemInformationLength,
        out int ReturnLength);

    [DllImport("ntdll.dll")]
    private static extern uint NtQueryObject(
        IntPtr Handle,
        int ObjectInformationClass,
        IntPtr ObjectInformation,
        int ObjectInformationLength,
        out int ReturnLength);

    [DllImport("ntdll.dll")]
    private static extern uint NtQueryInformationThread(
        IntPtr ThreadHandle,
        int ThreadInformationClass,
        ref IntPtr ThreadInformation,
        int ThreadInformationLength,
        out int ReturnLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, uint dwProcessId);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenThread(uint dwDesiredAccess, bool bInheritHandle, uint dwThreadId);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    [DllImport("kernel32.dll")]
    private static extern IntPtr GetCurrentProcess();

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool DuplicateHandle(
        IntPtr hSourceProcessHandle,
        IntPtr hSourceHandle,
        IntPtr hTargetProcessHandle,
        out IntPtr lpTargetHandle,
        uint dwDesiredAccess,
        bool bInheritHandle,
        uint dwOptions);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetExitCodeThread(IntPtr hThread, out uint lpExitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetExitCodeProcess(IntPtr hProcess, out uint lpExitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetThreadTimes(
        IntPtr hThread,
        out FILETIME_RAW lpCreationTime,
        out FILETIME_RAW lpExitTime,
        out FILETIME_RAW lpKernelTime,
        out FILETIME_RAW lpUserTime);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetProcessTimes(
        IntPtr hProcess,
        out FILETIME_RAW lpCreationTime,
        out FILETIME_RAW lpExitTime,
        out FILETIME_RAW lpKernelTime,
        out FILETIME_RAW lpUserTime);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint GetThreadId(IntPtr Thread);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint GetProcessId(IntPtr Process);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetProcessHandleCount(IntPtr hProcess, out uint pdwHandleCount);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool QueryFullProcessImageNameW(
        IntPtr hProcess,
        uint dwFlags,
        StringBuilder lpExeName,
        ref uint lpdwSize);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr CreateToolhelp32Snapshot(uint dwFlags, uint th32ProcessID);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool Thread32First(IntPtr hSnapshot, ref THREADENTRY32 lpte);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool Thread32Next(IntPtr hSnapshot, ref THREADENTRY32 lpte);

    [DllImport("user32.dll")]
    private static extern uint GetGuiResources(IntPtr hProcess, uint uiFlags);

    [DllImport("psapi.dll", SetLastError = true)]
    private static extern bool EnumProcessModulesEx(
        IntPtr hProcess,
        [Out] IntPtr[] lphModule,
        uint cb,
        out uint lpcbNeeded,
        uint dwFilterFlag);

    [DllImport("psapi.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern uint GetModuleFileNameExW(
        IntPtr hProcess,
        IntPtr hModule,
        StringBuilder lpFilename,
        uint nSize);

    [DllImport("psapi.dll", SetLastError = true)]
    private static extern bool GetModuleInformation(
        IntPtr hProcess,
        IntPtr hModule,
        out MODULEINFO lpmodinfo,
        uint cb);

    public sealed class ModuleRange {
        public ulong BaseAddr;
        public ulong EndAddr;
        public string Name;
        public string Path;
    }

    public sealed class ZombieThreadRecord {
        public uint OwnerPid;
        public uint ThreadId;
        public ulong HandleValue;
        public uint ExitCode;
        public string StartAddressHex;
        public string OwnerModuleName;
        public string OwnerModulePath;
        public string Attribution; // "self" | "third_party_ime"
    }

    public sealed class ZombieProcessRecord {
        public uint OwnerPid;
        public uint TargetPid;
        public ulong HandleValue;
        public uint ExitCode;
        public string TargetImagePath;
    }

    public sealed class ProcessBasicMetrics {
        public uint Pid;
        public bool AccessDenied;
        public int Win32Error;
        public uint HandleCount;
        public uint GdiObjects;
        public uint UserObjects;
        public uint ActiveThreadCount;
        public uint ConcRtActiveThreads;
        public List<string> LoadedModuleNames = new List<string>();
        public List<string> LoadedModulePaths = new List<string>();
    }

    public sealed class KernelAuditResult {
        public bool QueryOk;
        public string QueryError = "";
        public Dictionary<string, int> HandleTypeHistogram = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
        public List<ZombieThreadRecord> SelfOwnedZombieThreads = new List<ZombieThreadRecord>();
        public List<ZombieThreadRecord> ThirdPartyImeZombieThreads = new List<ZombieThreadRecord>();
        public List<ZombieProcessRecord> SelfOwnedZombieProcesses = new List<ZombieProcessRecord>();
        public List<uint> SkippedAccessDeniedPids = new List<uint>();
        public Dictionary<uint, ProcessBasicMetrics> ProcessMetrics = new Dictionary<uint, ProcessBasicMetrics>();
    }

    private static List<ModuleRange> GetProcessModules(IntPtr hProcess) {
        var result = new List<ModuleRange>();
        uint needed = 0;
        IntPtr[] mods = new IntPtr[512];
        uint cb = (uint)(mods.Length * IntPtr.Size);
        if (!EnumProcessModulesEx(hProcess, mods, cb, out needed, LIST_MODULES_ALL)) {
            return result;
        }
        int count = (int)(needed / (uint)IntPtr.Size);
        if (count > mods.Length) {
            mods = new IntPtr[count];
            cb = (uint)(mods.Length * IntPtr.Size);
            if (!EnumProcessModulesEx(hProcess, mods, cb, out needed, LIST_MODULES_ALL)) {
                return result;
            }
            count = (int)(needed / (uint)IntPtr.Size);
        }
        var sb = new StringBuilder(1024);
        for (int i = 0; i < count; i++) {
            MODULEINFO mi;
            if (!GetModuleInformation(hProcess, mods[i], out mi, (uint)Marshal.SizeOf(typeof(MODULEINFO)))) {
                continue;
            }
            sb.Clear();
            uint len = GetModuleFileNameExW(hProcess, mods[i], sb, (uint)sb.Capacity);
            string fullPath = len > 0 ? sb.ToString(0, (int)len) : "";
            string modName = string.IsNullOrEmpty(fullPath) ? "<unknown>" : System.IO.Path.GetFileName(fullPath);
            ulong start = (ulong)mi.lpBaseOfDll.ToInt64();
            result.Add(new ModuleRange {
                BaseAddr = start,
                EndAddr = start + mi.SizeOfImage,
                Name = modName,
                Path = fullPath
            });
        }
        return result;
    }

    private static ModuleRange ResolveAddressOwner(ulong addr, List<ModuleRange> modules) {
        if (addr == 0 || modules == null) return null;
        for (int i = 0; i < modules.Count; i++) {
            var m = modules[i];
            if (addr >= m.BaseAddr && addr < m.EndAddr) return m;
        }
        return null;
    }

    private static string QueryObjectTypeName(IntPtr dupHandle) {
        int bufSize = 1024;
        IntPtr buf = Marshal.AllocHGlobal(bufSize);
        try {
            int retLen = 0;
            uint status = NtQueryObject(dupHandle, ObjectTypeInformation, buf, bufSize, out retLen);
            if (status == STATUS_INFO_LENGTH_MISMATCH && retLen > bufSize && retLen <= 65536) {
                Marshal.FreeHGlobal(buf);
                bufSize = retLen;
                buf = Marshal.AllocHGlobal(bufSize);
                status = NtQueryObject(dupHandle, ObjectTypeInformation, buf, bufSize, out retLen);
            }
            if (status != 0) return "";
            var ustr = Marshal.PtrToStructure<UNICODE_STRING>(buf);
            if (ustr.Length == 0 || ustr.Buffer == IntPtr.Zero) return "";
            return Marshal.PtrToStringUni(ustr.Buffer, ustr.Length / 2) ?? "";
        } finally {
            Marshal.FreeHGlobal(buf);
        }
    }

    private static readonly Regex ThirdPartyImeRegex = new Regex(
        @"(^|\\)(Sogou|Baidu|WeType|QQPinyin|Rime|iFly|Huayu|GooglePinyin|BingIME)[^\\]*$|\\(IME|SogouInput|SogouPY|BaiduPinyin|QQPinyin|WeType|iFlyIME|Weasel|Rime)\\|\.ime$",
        RegexOptions.IgnoreCase | RegexOptions.Compiled);

    private static readonly Regex SystemOrSelfDllRegex = new Regex(
        @"^(Tools3000|Plugin_|ucrtbase|msvcp|vcruntime|concrt140|ntdll|kernel32|kernelbase|combase|ole32|user32|shcore|shell32|advapi32|gdi32|win32u|rpcrt4|sechost|crypt32|d3d11|d2d1|dxgi|dcomp)",
        RegexOptions.IgnoreCase | RegexOptions.Compiled);

    public static string ClassifyZombieThreadAttribution(string modName, string modPath, string binDir) {
        // Fail-Closed：地址不可解析、模块已卸载或路径缺失一律归入 self 阻断，绝不静默放行
        if (string.IsNullOrEmpty(modName) || modName == "<unknown>" || string.IsNullOrEmpty(modPath)) {
            return "self";
        }
        if (!string.IsNullOrEmpty(binDir) && modPath.StartsWith(binDir, StringComparison.OrdinalIgnoreCase)) {
            return "self";
        }
        if (SystemOrSelfDllRegex.IsMatch(modName)) {
            return "self";
        }
        if (ThirdPartyImeRegex.IsMatch(modName) || ThirdPartyImeRegex.IsMatch(modPath)) {
            return "third_party_ime";
        }
        return "self";
    }

    private static bool IsProcessStillActive(IntPtr hProc) {
        if (hProc == IntPtr.Zero) return false;
        uint code = 0;
        return GetExitCodeProcess(hProc, out code) && code == STILL_ACTIVE;
    }

    public static bool IsExitedBeyondGrace(long exitFileTimeUtc, long nowFileTimeUtc, long graceMs) {
        if (exitFileTimeUtc <= 0) return false;
        long elapsedTicks = nowFileTimeUtc - exitFileTimeUtc;
        return elapsedTicks >= graceMs * 10000L;
    }

    public static ProcessBasicMetrics InspectProcessBasic(uint pid) {
        var m = new ProcessBasicMetrics { Pid = pid };
        IntPtr hProc = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid);
        bool fullAccess = (hProc != IntPtr.Zero);
        if (!fullAccess) {
            hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
        }
        if (hProc == IntPtr.Zero) {
            m.AccessDenied = true;
            m.Win32Error = Marshal.GetLastWin32Error();
            return m;
        }
        try {
            uint hc = 0;
            if (GetProcessHandleCount(hProc, out hc)) m.HandleCount = hc;
            m.GdiObjects = GetGuiResources(hProc, 0);
            m.UserObjects = GetGuiResources(hProc, 1);

            List<ModuleRange> mods = fullAccess ? GetProcessModules(hProc) : new List<ModuleRange>();
            foreach (var mod in mods) {
                m.LoadedModuleNames.Add(mod.Name);
                m.LoadedModulePaths.Add(mod.Path);
            }

            // 统计活跃线程数与 CONCRT140 线程数
            IntPtr snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if (snap != IntPtr.Zero && snap != (IntPtr)(-1)) {
                try {
                    var te = new THREADENTRY32 { dwSize = (uint)Marshal.SizeOf(typeof(THREADENTRY32)) };
                    if (Thread32First(snap, ref te)) {
                        do {
                            if (te.th32OwnerProcessID != pid) continue;
                            m.ActiveThreadCount++;
                            if (mods.Count > 0) {
                                // ThreadQuerySetWin32StartAddress (9) 需要 THREAD_QUERY_INFORMATION (0x0040)
                                IntPtr hThr = OpenThread(THREAD_QUERY_INFORMATION, false, te.th32ThreadID);
                                if (hThr == IntPtr.Zero) {
                                    hThr = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, te.th32ThreadID);
                                }
                                if (hThr != IntPtr.Zero) {
                                    try {
                                        IntPtr startAddr = IntPtr.Zero;
                                        int retLen = 0;
                                        if (NtQueryInformationThread(hThr, ThreadQuerySetWin32StartAddress, ref startAddr, IntPtr.Size, out retLen) == 0) {
                                            var owner = ResolveAddressOwner((ulong)startAddr.ToInt64(), mods);
                                            if (owner != null && owner.Name.Equals("concrt140.dll", StringComparison.OrdinalIgnoreCase)) {
                                                m.ConcRtActiveThreads++;
                                            }
                                        }
                                    } finally {
                                        CloseHandle(hThr);
                                    }
                                }
                            }
                        } while (Thread32Next(snap, ref te));
                    }
                } finally {
                    CloseHandle(snap);
                }
            }
            return m;
        } finally {
            CloseHandle(hProc);
        }
    }

    public static KernelAuditResult RunDeepHandleAudit(uint[] targetPids, string binDir) {
        var result = new KernelAuditResult { QueryOk = true };
        var targetSet = new HashSet<uint>();
        if (targetPids != null) {
            foreach (uint p in targetPids) {
                if (p > 4) targetSet.Add(p);
            }
        }
        if (targetSet.Count == 0) return result;

        var procHandles = new Dictionary<uint, IntPtr>();
        var procModules = new Dictionary<uint, List<ModuleRange>>();
        try {
            foreach (uint pid in targetSet) {
                var basic = InspectProcessBasic(pid);
                result.ProcessMetrics[pid] = basic;

                IntPtr hDup = OpenProcess(PROCESS_DUP_HANDLE | PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid);
                if (hDup == IntPtr.Zero) {
                    hDup = OpenProcess(PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
                }
                if (hDup == IntPtr.Zero) {
                    int err = Marshal.GetLastWin32Error();
                    if (err == 5) {
                        result.SkippedAccessDeniedPids.Add(pid);
                    }
                    continue;
                }
                if (!IsProcessStillActive(hDup)) {
                    CloseHandle(hDup);
                    continue;
                }
                procHandles[pid] = hDup;
                procModules[pid] = GetProcessModules(hDup);
            }

            if (procHandles.Count == 0) return result;

            int bufSize = 16 * 1024 * 1024;
            const int maxBufSize = 256 * 1024 * 1024;
            IntPtr buf = IntPtr.Zero;
            uint status = 0;
            int retLen = 0;

            try {
                while (bufSize <= maxBufSize) {
                    buf = Marshal.AllocHGlobal(bufSize);
                    status = NtQuerySystemInformation(SystemExtendedHandleInformation, buf, bufSize, out retLen);
                    if (status == STATUS_INFO_LENGTH_MISMATCH) {
                        Marshal.FreeHGlobal(buf);
                        buf = IntPtr.Zero;
                        bufSize = Math.Max(bufSize * 2, retLen + 4 * 1024 * 1024);
                        continue;
                    }
                    break;
                }
                if (status != 0 || buf == IntPtr.Zero) {
                    result.QueryOk = false;
                    result.QueryError = string.Format("NtQuerySystemInformation(64) failed: 0x{0:X8}", status);
                    return result;
                }

                long numHandles = (long)Marshal.ReadIntPtr(buf);
                int headerSize = IntPtr.Size * 2;
                int entrySize = Marshal.SizeOf(typeof(SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX));

                var typeIndexToName = new Dictionary<ushort, string>();
                var typeResolveAttempts = new Dictionary<ushort, int>();
                IntPtr curProc = GetCurrentProcess();

                for (long i = 0; i < numHandles; i++) {
                    IntPtr entryPtr = IntPtr.Add(buf, checked(headerSize + (int)(i * entrySize)));
                    uint ownerPid = (uint)(ulong)Marshal.ReadIntPtr(entryPtr, IntPtr.Size).ToInt64();
                    if (!procHandles.ContainsKey(ownerPid)) continue;

                    var entry = Marshal.PtrToStructure<SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX>(entryPtr);
                    IntPtr hSrcProc = procHandles[ownerPid];
                    if (!IsProcessStillActive(hSrcProc)) continue;

                    string typeName;
                    if (!typeIndexToName.TryGetValue(entry.ObjectTypeIndex, out typeName)) {
                        int attempts = 0;
                        typeResolveAttempts.TryGetValue(entry.ObjectTypeIndex, out attempts);
                        string resolved = "";
                        if (attempts < 4) {
                            typeResolveAttempts[entry.ObjectTypeIndex] = attempts + 1;
                            IntPtr dupForType = IntPtr.Zero;
                            bool dupOk = DuplicateHandle(hSrcProc, (IntPtr)(long)entry.HandleValue.ToUInt64(), curProc, out dupForType, 0, false, 0);
                            if (!dupOk) {
                                dupOk = DuplicateHandle(hSrcProc, (IntPtr)(long)entry.HandleValue.ToUInt64(), curProc, out dupForType, 0, false, DUPLICATE_SAME_ACCESS);
                            }
                            if (dupOk) {
                                try {
                                    resolved = QueryObjectTypeName(dupForType);
                                } finally {
                                    CloseHandle(dupForType);
                                }
                            }
                        }
                        if (!string.IsNullOrEmpty(resolved)) {
                            typeName = resolved;
                            typeIndexToName[entry.ObjectTypeIndex] = typeName;
                        } else {
                            typeName = string.Format("Type_{0}", entry.ObjectTypeIndex);
                            if (attempts + 1 >= 4) {
                                typeIndexToName[entry.ObjectTypeIndex] = typeName;
                            }
                        }
                    }

                    int prevCnt;
                    result.HandleTypeHistogram[typeName] = result.HandleTypeHistogram.TryGetValue(typeName, out prevCnt) ? prevCnt + 1 : 1;

                    if (typeName.Equals("Thread", StringComparison.OrdinalIgnoreCase)) {
                        // ThreadQuerySetWin32StartAddress (9) 需要 THREAD_QUERY_INFORMATION (0x0040)，
                        // 仅用 THREAD_QUERY_LIMITED_INFORMATION (0x0800) 会返回 STATUS_ACCESS_DENIED 导致 Start=0x0 误判
                        IntPtr dupThr = IntPtr.Zero;
                        bool dupThrOk = DuplicateHandle(hSrcProc, (IntPtr)(long)entry.HandleValue.ToUInt64(), curProc, out dupThr, THREAD_QUERY_INFORMATION, false, 0);
                        if (!dupThrOk) {
                            dupThrOk = DuplicateHandle(hSrcProc, (IntPtr)(long)entry.HandleValue.ToUInt64(), curProc, out dupThr, THREAD_QUERY_LIMITED_INFORMATION, false, 0);
                        }
                        if (dupThrOk) {
                            try {
                                uint exitCode = STILL_ACTIVE;
                                if (GetExitCodeThread(dupThr, out exitCode) && exitCode != STILL_ACTIVE) {
                                    // 过滤正常 ExitProcess / std::thread::join 瞬态收尾竞态（仅放行退出未满宽限期的瞬态句柄，绝不放行真实长期泄漏）
                                    if (!IsProcessStillActive(hSrcProc)) continue;
                                    FILETIME_RAW ftCreate, ftExit, ftKernel, ftUser;
                                    if (GetThreadTimes(dupThr, out ftCreate, out ftExit, out ftKernel, out ftUser)) {
                                        long nowFt = DateTime.UtcNow.ToFileTimeUtc();
                                        if (!IsExitedBeyondGrace(ftExit.ToInt64(), nowFt, ZombieExitGraceMs)) {
                                            continue;
                                        }
                                    }
                                    uint tid = GetThreadId(dupThr);
                                    IntPtr startAddr = IntPtr.Zero;
                                    int rLen = 0;
                                    ulong startAddrVal = 0;
                                    if (NtQueryInformationThread(dupThr, ThreadQuerySetWin32StartAddress, ref startAddr, IntPtr.Size, out rLen) == 0) {
                                        startAddrVal = (ulong)startAddr.ToInt64();
                                    }
                                    var ownerMod = ResolveAddressOwner(startAddrVal, procModules[ownerPid]);
                                    string modName = ownerMod != null ? ownerMod.Name : "<unknown>";
                                    string modPath = ownerMod != null ? ownerMod.Path : "";
                                    string attr = ClassifyZombieThreadAttribution(modName, modPath, binDir);

                                    var rec = new ZombieThreadRecord {
                                        OwnerPid = ownerPid,
                                        ThreadId = tid,
                                        HandleValue = entry.HandleValue.ToUInt64(),
                                        ExitCode = exitCode,
                                        StartAddressHex = string.Format("0x{0:X}", startAddrVal),
                                        OwnerModuleName = modName,
                                        OwnerModulePath = modPath,
                                        Attribution = attr
                                    };
                                    if (attr == "third_party_ime") {
                                        result.ThirdPartyImeZombieThreads.Add(rec);
                                    } else {
                                        result.SelfOwnedZombieThreads.Add(rec);
                                    }
                                }
                            } finally {
                                CloseHandle(dupThr);
                            }
                        }
                    } else if (typeName.Equals("Process", StringComparison.OrdinalIgnoreCase)) {
                        IntPtr dupProc = IntPtr.Zero;
                        if (DuplicateHandle(hSrcProc, (IntPtr)(long)entry.HandleValue.ToUInt64(), curProc, out dupProc, PROCESS_QUERY_LIMITED_INFORMATION, false, 0)) {
                            try {
                                uint exitCode = STILL_ACTIVE;
                                if (GetExitCodeProcess(dupProc, out exitCode) && exitCode != STILL_ACTIVE) {
                                    // 过滤正常子进程退出后 WaitForSingleObject + CloseHandle 瞬态窗口
                                    if (!IsProcessStillActive(hSrcProc)) continue;
                                    FILETIME_RAW ftCreate, ftExit, ftKernel, ftUser;
                                    if (GetProcessTimes(dupProc, out ftCreate, out ftExit, out ftKernel, out ftUser)) {
                                        long nowFt = DateTime.UtcNow.ToFileTimeUtc();
                                        if (!IsExitedBeyondGrace(ftExit.ToInt64(), nowFt, ZombieExitGraceMs)) {
                                            continue;
                                        }
                                    }
                                    uint targetPid = GetProcessId(dupProc);
                                    var sb = new StringBuilder(1024);
                                    uint sz = (uint)sb.Capacity;
                                    string imgPath = QueryFullProcessImageNameW(dupProc, 0, sb, ref sz)
                                        ? sb.ToString(0, (int)sz)
                                        : "<unknown>";
                                    result.SelfOwnedZombieProcesses.Add(new ZombieProcessRecord {
                                        OwnerPid = ownerPid,
                                        TargetPid = targetPid,
                                        HandleValue = entry.HandleValue.ToUInt64(),
                                        ExitCode = exitCode,
                                        TargetImagePath = imgPath
                                    });
                                }
                            } finally {
                                CloseHandle(dupProc);
                            }
                        }
                    }
                }
            } finally {
                if (buf != IntPtr.Zero) Marshal.FreeHGlobal(buf);
            }
        } finally {
            foreach (var kv in procHandles) {
                CloseHandle(kv.Value);
            }
        }
        return result;
    }
}
"@ -ErrorAction Stop
}

# ==============================================================================
# 进程树发现与角色归类（严格遵守 DEMAND_START 按需常驻服务契约）
# ==============================================================================
function Get-ScopedTools3000Processes {
    param(
        [int]$TargetRootPid,
        [int[]]$ExcludePidList,
        [string]$TargetBinDir,
        [switch]$IncludeService
    )

    $excludeSet = [System.Collections.Generic.HashSet[int]]::new()
    if ($ExcludePidList) {
        foreach ($ep in $ExcludePidList) { if ($ep -gt 0) { [void]$excludeSet.Add($ep) } }
    }

    $normBinDir = ""
    if (-not [string]::IsNullOrWhiteSpace($TargetBinDir)) {
        try { $normBinDir = [System.IO.Path]::GetFullPath($TargetBinDir).TrimEnd('\') + '\' } catch { $normBinDir = $TargetBinDir }
    }

    $allProcs = if (($PSVersionTable.PSVersion.Major -lt 6) -or $IsWindows) {
        @(Get-CimInstance Win32_Process -Filter "Name LIKE 'Tools3000%' OR Name = 'tools3000-cli.exe'" -ErrorAction SilentlyContinue)
    } else {
        @()
    }
    $byPid = @{}
    foreach ($p in $allProcs) { $byPid[[int]$p.ProcessId] = $p }

    $selectedIds = [System.Collections.Generic.HashSet[int]]::new()

    if ($TargetRootPid -gt 0) {
        if ($byPid.ContainsKey($TargetRootPid)) {
            [void]$selectedIds.Add($TargetRootPid)
        }
        # 无论根进程是否已退出，均收拢其所有残留子孙（包括 ParentProcessId == TargetRootPid）
        $changed = $true
        while ($changed) {
            $changed = $false
            foreach ($p in $allProcs) {
                $pidInt = [int]$p.ProcessId
                $ppidInt = [int]$p.ParentProcessId
                if ($excludeSet.Contains($pidInt)) { continue }
                if (-not $selectedIds.Contains($pidInt) -and ($ppidInt -eq $TargetRootPid -or $selectedIds.Contains($ppidInt))) {
                    [void]$selectedIds.Add($pidInt)
                    $changed = $true
                }
            }
        }
    }

    foreach ($p in $allProcs) {
        $pidInt = [int]$p.ProcessId
        if ($excludeSet.Contains($pidInt)) { continue }
        $isService = ($p.Name -ieq 'Tools3000_Service.exe')
        if ($isService -and -not $IncludeService) { continue }

        $exePath = [string]$p.ExecutablePath
        $cmdLine = [string]$p.CommandLine
        $matchesBin = (-not [string]::IsNullOrEmpty($normBinDir)) -and (-not [string]::IsNullOrEmpty($exePath)) -and $exePath.StartsWith($normBinDir, [StringComparison]::OrdinalIgnoreCase)
        $matchesSandbox = ($cmdLine -match '--lifecycle-test-instance') -or ($cmdLine -match 'tools3000_(cattia|smoke|e2e|leak)')

        if ($TargetRootPid -le 0) {
            if ([string]::IsNullOrEmpty($normBinDir) -or $matchesBin -or $matchesSandbox) {
                [void]$selectedIds.Add($pidInt)
            }
        } elseif ($matchesBin) {
            [void]$selectedIds.Add($pidInt)
        }
    }

    $list = New-Object System.Collections.Generic.List[object]
    foreach ($pidInt in $selectedIds) {
        if (-not $byPid.ContainsKey($pidInt)) { continue }
        $p = $byPid[$pidInt]
        $cmd = [string]$p.CommandLine
        $isHost = ($p.Name -ieq 'Tools3000.exe')
        $role = if ($p.Name -ieq 'Tools3000_Service.exe') {
            'search-service'
        } elseif ($p.Name -ieq 'Tools3000_GpuiHost.exe') {
            'gpui-host'
        } elseif ($p.Name -ieq 'Tools3000_Overlay.exe') {
            'overlay-host'
        } elseif ($p.Name -ieq 'Tools3000_Worker.exe') {
            if ($cmd -match '--worker=([a-zA-Z0-9_-]+)') { "worker:$($Matches[1])" } else { 'worker' }
        } elseif ($p.Name -ieq 'Tools3000_Picasa_Viewer.exe') {
            'picasa-viewer'
        } elseif ($p.Name -ieq 'tools3000-cli.exe') {
            'cli'
        } elseif ($p.Name -ieq 'Tools3000.exe') {
            'host'
        } else {
            $p.Name
        }

        $list.Add([PSCustomObject]@{
            pid            = $pidInt
            parentPid      = [int]$p.ParentProcessId
            name           = [string]$p.Name
            role           = $role
            isHost         = $isHost
            executablePath = [string]$p.ExecutablePath
            commandLine    = $cmd
        })
    }
    return @($list.ToArray())
}

function Test-IsForbiddenHostHeavyDll {
    param([string]$DllName)
    if ([string]::IsNullOrWhiteSpace($DllName)) { return $false }
    $base = [System.IO.Path]::GetFileName($DllName.Trim()).ToLowerInvariant()
    $stem = if ($base.EndsWith(".dll")) { $base.Substring(0, $base.Length - 4) } else { $base }
    foreach ($prefix in $HostZeroHeavyDllPrefixes) {
        if ($stem -eq $prefix -or $stem.StartsWith($prefix)) {
            return $true
        }
    }
    return $false
}

function Get-PeImportedDllNames {
    param([string]$ExePath)
    if ([string]::IsNullOrWhiteSpace($ExePath) -or -not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
        return @()
    }
    try {
        $bytes = [System.IO.File]::ReadAllBytes($ExePath)
        if ($bytes.Length -lt 0x40 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) { return @() }
        $eLfanew = [BitConverter]::ToInt32($bytes, 0x3C)
        if ($eLfanew -le 0 -or ($eLfanew + 24) -gt $bytes.Length) { return @() }
        if ($bytes[$eLfanew] -ne 0x50 -or $bytes[$eLfanew + 1] -ne 0x45 -or $bytes[$eLfanew + 2] -ne 0 -or $bytes[$eLfanew + 3] -ne 0) {
            return @()
        }
        $coffOff = $eLfanew + 4
        $numSections = [int][BitConverter]::ToUInt16($bytes, $coffOff + 2)
        $optHdrSize = [int][BitConverter]::ToUInt16($bytes, $coffOff + 16)
        $optOff = $coffOff + 20
        if ($optOff + $optHdrSize -gt $bytes.Length -or $optHdrSize -lt 0x70) { return @() }
        $magic = [BitConverter]::ToUInt16($bytes, $optOff)
        $dataDirOff = if ($magic -eq 0x010B) { $optOff + 96 } elseif ($magic -eq 0x020B) { $optOff + 112 } else { return @() }
        $numDirs = [int][BitConverter]::ToUInt32($bytes, $dataDirOff - 4)
        $secOff = $optOff + $optHdrSize
        $sections = New-Object System.Collections.Generic.List[object]
        for ($i = 0; $i -lt $numSections; $i++) {
            $s = $secOff + ($i * 40)
            if ($s + 40 -gt $bytes.Length) { break }
            $sections.Add([PSCustomObject]@{
                va      = [uint32][BitConverter]::ToUInt32($bytes, $s + 12)
                vsize   = [uint32][BitConverter]::ToUInt32($bytes, $s + 8)
                rawPtr  = [uint32][BitConverter]::ToUInt32($bytes, $s + 20)
                rawSize = [uint32][BitConverter]::ToUInt32($bytes, $s + 16)
            })
        }
        $rvaToOff = {
            param([uint32]$rva)
            foreach ($sec in $sections) {
                $span = [Math]::Max($sec.vsize, $sec.rawSize)
                if ($rva -ge $sec.va -and $rva -lt ($sec.va + $span)) {
                    $delta = $rva - $sec.va
                    if ($delta -lt $sec.rawSize) { return [int]($sec.rawPtr + $delta) }
                }
            }
            return -1
        }
        $readCStr = {
            param([int]$off)
            if ($off -lt 0 -or $off -ge $bytes.Length) { return "" }
            $end = $off
            $maxEnd = [Math]::Min($bytes.Length, $off + 260)
            while ($end -lt $maxEnd -and $bytes[$end] -ne 0) { $end++ }
            if ($end -le $off) { return "" }
            return [System.Text.Encoding]::ASCII.GetString($bytes, $off, $end - $off)
        }

        $dlls = New-Object System.Collections.Generic.HashSet[string]([StringComparer]::OrdinalIgnoreCase)
        if ($numDirs -gt 1) {
            $impRva = [BitConverter]::ToUInt32($bytes, $dataDirOff + 8)
            if ($impRva -ne 0) {
                $descOff = & $rvaToOff $impRva
                while ($descOff -ge 0 -and ($descOff + 20) -le $bytes.Length) {
                    $oft = [BitConverter]::ToUInt32($bytes, $descOff)
                    $nameRva = [BitConverter]::ToUInt32($bytes, $descOff + 12)
                    $ft = [BitConverter]::ToUInt32($bytes, $descOff + 16)
                    if ($oft -eq 0 -and $nameRva -eq 0 -and $ft -eq 0) { break }
                    if ($nameRva -ne 0) {
                        $n = & $readCStr (& $rvaToOff $nameRva)
                        if (-not [string]::IsNullOrWhiteSpace($n)) { [void]$dlls.Add($n) }
                    }
                    $descOff += 20
                }
            }
        }
        if ($numDirs -gt 13) {
            $delayRva = [BitConverter]::ToUInt32($bytes, $dataDirOff + 13 * 8)
            if ($delayRva -ne 0) {
                $descOff = & $rvaToOff $delayRva
                while ($descOff -ge 0 -and ($descOff + 32) -le $bytes.Length) {
                    $attrs = [BitConverter]::ToUInt32($bytes, $descOff)
                    $nameRva = [BitConverter]::ToUInt32($bytes, $descOff + 4)
                    $modRva = [BitConverter]::ToUInt32($bytes, $descOff + 8)
                    if ($attrs -eq 0 -and $nameRva -eq 0 -and $modRva -eq 0) { break }
                    if ($nameRva -ne 0) {
                        $n = & $readCStr (& $rvaToOff $nameRva)
                        if (-not [string]::IsNullOrWhiteSpace($n)) { [void]$dlls.Add($n) }
                    }
                    $descOff += 32
                }
            }
        }
        return @($dlls)
    } catch {
        return @()
    }
}

function Find-ForbiddenHostDlls {
    param(
        [string[]]$LoadedModuleNames,
        [string]$AuditProfile,
        [string]$HostExePath = ""
    )

    $hits = New-Object System.Collections.Generic.List[string]
    if (-not $LoadedModuleNames) { $LoadedModuleNames = @() }

    $loadedSet = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($n in $LoadedModuleNames) {
        if (-not [string]::IsNullOrWhiteSpace($n)) { [void]$loadedSet.Add($n) }
    }

    foreach ($dll in $AlwaysForbiddenHostDlls) {
        if ($loadedSet.Contains($dll)) { $hits.Add($dll) }
    }
    foreach ($n in $loadedSet) {
        if (Test-IsForbiddenHostHeavyDll -DllName $n) {
            $hits.Add($n)
            continue
        }
        foreach ($rx in $ForbiddenShellExtRegexes) {
            if ($n -match $rx) {
                $hits.Add($n)
                break
            }
        }
    }
    if ($AuditProfile -eq "SmokeCold") {
        foreach ($dll in $SmokeColdForbiddenDlls) {
            if ($loadedSet.Contains($dll)) { $hits.Add($dll) }
        }
    }
    if (-not [string]::IsNullOrWhiteSpace($HostExePath)) {
        foreach ($peDll in @(Get-PeImportedDllNames -ExePath $HostExePath)) {
            if (Test-IsForbiddenHostHeavyDll -DllName $peDll) {
                $hits.Add("PE:$peDll")
            }
        }
    }
    return @($hits | Select-Object -Unique)
}

function Invoke-SingleLiveAudit {
    param(
        [object[]]$ScopedProcs,
        [string]$AuditProfile,
        [string]$TargetBinDir,
        [switch]$LightweightOnly
    )

    $budget = $ProfileBudgets[$AuditProfile]
    $violations = New-Object System.Collections.Generic.List[string]
    $warnings = New-Object System.Collections.Generic.List[string]
    $forbiddenDllHits = New-Object System.Collections.Generic.List[object]

    $pids = @($ScopedProcs | ForEach-Object { [uint32]$_.pid })
    $deepRes = $null
    if ($pids.Count -gt 0) {
        if ($LightweightOnly) {
            $deepRes = [Tools3000KernelHygiene+KernelAuditResult]::new()
            $deepRes.QueryOk = $true
            foreach ($p in $pids) {
                $deepRes.ProcessMetrics[$p] = [Tools3000KernelHygiene]::InspectProcessBasic($p)
            }
        } else {
            $deepRes = [Tools3000KernelHygiene]::RunDeepHandleAudit($pids, $TargetBinDir)
            if (-not $deepRes.QueryOk) {
                $warnings.Add("[WARN] NtQuerySystemInformation(64) 查询降级: $($deepRes.QueryError)")
            }
        }
    }

    $procSummaries = New-Object System.Collections.Generic.List[object]
    $treeHandles = 0
    $treeGdi = 0
    $treeUser = 0
    $treeThreads = 0
    $hostConcRt = 0

    foreach ($sp in $ScopedProcs) {
        $uPid = [uint32]$sp.pid
        $pm = if ($deepRes -and $deepRes.ProcessMetrics.ContainsKey($uPid)) { $deepRes.ProcessMetrics[$uPid] } else { $null }
        if (-not $pm) { continue }
        if ($pm.AccessDenied) {
            if ($sp.role -eq 'search-service') {
                $warnings.Add("[INFO] 跳过高权限系统服务 PID=$($sp.pid) (AccessDenied=$($pm.Win32Error))")
            }
            continue
        }

        $treeHandles += [int]$pm.HandleCount
        $treeGdi += [int]$pm.GdiObjects
        $treeUser += [int]$pm.UserObjects
        $treeThreads += [int]$pm.ActiveThreadCount

        $dllViolations = @()
        if ($sp.isHost) {
            $hostConcRt += [int]$pm.ConcRtActiveThreads
            $dllViolations = @(Find-ForbiddenHostDlls -LoadedModuleNames $pm.LoadedModuleNames.ToArray() -AuditProfile $AuditProfile -HostExePath $sp.executablePath)
            foreach ($dv in $dllViolations) {
                $forbiddenDllHits.Add([PSCustomObject]@{ pid = $sp.pid; dll = $dv })
                $violations.Add("[HOST_DLL_POLLUTION] 主进程 Tools3000.exe (PID=$($sp.pid)) 检测到禁用模块: $dv (Profile=$AuditProfile)")
            }
            if ($pm.ConcRtActiveThreads -gt $budget.MaxHostConcRTThreads) {
                $violations.Add("[CONCRT_THREAD_OVERFLOW] 主进程 PID=$($sp.pid) CONCRT140 活跃线程=$($pm.ConcRtActiveThreads) > 预算 $($budget.MaxHostConcRTThreads)")
            }
            if ($pm.HandleCount -gt $budget.MaxHostHandles) {
                $violations.Add("[HOST_HANDLES_OVERFLOW] 主进程 PID=$($sp.pid) Handles=$($pm.HandleCount) > 安全阀 $($budget.MaxHostHandles)")
            }
            if ($pm.GdiObjects -gt $budget.MaxHostGdi) {
                $violations.Add("[HOST_GDI_OVERFLOW] 主进程 PID=$($sp.pid) GDI=$($pm.GdiObjects) > 安全阀 $($budget.MaxHostGdi)")
            }
            if ($pm.UserObjects -gt $budget.MaxHostUser) {
                $violations.Add("[HOST_USER_OVERFLOW] 主进程 PID=$($sp.pid) USER=$($pm.UserObjects) > 安全阀 $($budget.MaxHostUser)")
            }
            if ($pm.ActiveThreadCount -gt $budget.MaxHostThreads) {
                $violations.Add("[HOST_THREADS_OVERFLOW] 主进程 PID=$($sp.pid) Threads=$($pm.ActiveThreadCount) > 安全阀 $($budget.MaxHostThreads)")
            }
        }

        $procSummaries.Add([PSCustomObject]@{
            pid             = $sp.pid
            name            = $sp.name
            role            = $sp.role
            isHost          = $sp.isHost
            handles         = [int]$pm.HandleCount
            gdi             = [int]$pm.GdiObjects
            user            = [int]$pm.UserObjects
            threads         = [int]$pm.ActiveThreadCount
            concRtThreads   = [int]$pm.ConcRtActiveThreads
            loadedDllCount  = $pm.LoadedModuleNames.Count
            forbiddenDlls   = $dllViolations
        })
    }

    if ($treeHandles -gt $budget.MaxTreeHandles) {
        $violations.Add("[TREE_HANDLES_OVERFLOW] 进程树总 Handles=$treeHandles > 安全阀 $($budget.MaxTreeHandles)")
    }
    if ($treeGdi -gt $budget.MaxTreeGdi) {
        $violations.Add("[TREE_GDI_OVERFLOW] 进程树总 GDI=$treeGdi > 安全阀 $($budget.MaxTreeGdi)")
    }
    if ($treeUser -gt $budget.MaxTreeUser) {
        $violations.Add("[TREE_USER_OVERFLOW] 进程树总 USER=$treeUser > 安全阀 $($budget.MaxTreeUser)")
    }
    if ($treeThreads -gt $budget.MaxTreeThreads) {
        $violations.Add("[TREE_THREADS_OVERFLOW] 进程树总 Threads=$treeThreads > 安全阀 $($budget.MaxTreeThreads)")
    }

    $selfZombieThreads = @()
    $imeZombieThreads = @()
    $selfZombieProcs = @()
    $histogram = @{}
    $skippedPids = @()

    if ($deepRes) {
        $selfZombieThreads = @($deepRes.SelfOwnedZombieThreads | ForEach-Object {
            [PSCustomObject]@{
                ownerPid        = [int]$_.OwnerPid
                threadId        = [int]$_.ThreadId
                handleValue     = [uint64]$_.HandleValue
                exitCode        = [uint32]$_.ExitCode
                startAddressHex = $_.StartAddressHex
                ownerModuleName = $_.OwnerModuleName
                ownerModulePath = $_.OwnerModulePath
            }
        })
        $imeZombieThreads = @($deepRes.ThirdPartyImeZombieThreads | ForEach-Object {
            [PSCustomObject]@{
                ownerPid        = [int]$_.OwnerPid
                threadId        = [int]$_.ThreadId
                handleValue     = [uint64]$_.HandleValue
                exitCode        = [uint32]$_.ExitCode
                startAddressHex = $_.StartAddressHex
                ownerModuleName = $_.OwnerModuleName
                ownerModulePath = $_.OwnerModulePath
            }
        })
        $selfZombieProcs = @($deepRes.SelfOwnedZombieProcesses | ForEach-Object {
            [PSCustomObject]@{
                ownerPid        = [int]$_.OwnerPid
                targetPid       = [int]$_.TargetPid
                handleValue     = [uint64]$_.HandleValue
                exitCode        = [uint32]$_.ExitCode
                targetImagePath = $_.TargetImagePath
            }
        })
        foreach ($kv in $deepRes.HandleTypeHistogram.GetEnumerator()) {
            $histogram[$kv.Key] = [int]$kv.Value
        }
        $skippedPids = @($deepRes.SkippedAccessDeniedPids | ForEach-Object { [int]$_ })
    }

    foreach ($zt in $selfZombieThreads) {
        $violations.Add("[SELF_ZOMBIE_THREAD] PID=$($zt.ownerPid) 持有已退出僵尸线程句柄 TID=$($zt.threadId) (ExitCode=$($zt.exitCode), Start=$($zt.startAddressHex), Module=$($zt.ownerModuleName), Path=$($zt.ownerModulePath))")
    }
    foreach ($zp in $selfZombieProcs) {
        $violations.Add("[SELF_ZOMBIE_PROCESS] PID=$($zp.ownerPid) 持有已退出僵尸进程句柄 TargetPID=$($zp.targetPid) (ExitCode=$($zp.exitCode), Image=$($zp.targetImagePath))")
    }
    foreach ($it in $imeZombieThreads) {
        $warnings.Add("[WARN] [THIRD_PARTY_IME_ZOMBIE_THREAD] PID=$($it.ownerPid) 存在第三方输入法注入僵尸线程 TID=$($it.threadId) (ExitCode=$($it.exitCode), Module=$($it.ownerModuleName), Path=$($it.ownerModulePath))")
    }

    $eventHandles = if ($histogram.ContainsKey("Event")) { [int]$histogram["Event"] } else { 0 }

    return [PSCustomObject]@{
        timestampUtc               = [DateTime]::UtcNow.ToString("o")
        mode                       = $Mode
        profile                    = $AuditProfile
        arch                       = [System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()
        passed                     = ($violations.Count -eq 0)
        processCount               = $procSummaries.Count
        totals                     = [PSCustomObject]@{
            handles       = $treeHandles
            eventHandles  = $eventHandles
            gdi           = $treeGdi
            user          = $treeUser
            threads       = $treeThreads
            hostConcRt    = $hostConcRt
        }
        processes                  = @($procSummaries.ToArray())
        forbiddenDlls              = @($forbiddenDllHits.ToArray())
        selfOwnedZombieThreads     = $selfZombieThreads
        thirdPartyImeZombieThreads = $imeZombieThreads
        selfOwnedZombieProcesses   = $selfZombieProcs
        handleTypeHistogram        = $histogram
        skippedSystemPids          = $skippedPids
        violations                 = @($violations.ToArray())
        warnings                   = @($warnings.ToArray())
    }
}

function Get-SafeCount {
    param($Value)
    if ($null -eq $Value) { return 0 }
    if ($Value -is [System.Collections.ICollection]) { return $Value.Count }
    return @($Value).Count
}

function Write-ReportOutput {
    param([PSCustomObject]$Report)

    $jsonText = $Report | ConvertTo-Json -Depth 8
    if (-not [string]::IsNullOrWhiteSpace($ReportPath)) {
        $parentDir = Split-Path -Parent $ReportPath
        if (-not [string]::IsNullOrWhiteSpace($parentDir)) {
            New-Item -ItemType Directory -Path $parentDir -Force | Out-Null
        }
        $tmpPath = "$ReportPath.tmp.$PID"
        [System.IO.File]::WriteAllText($tmpPath, $jsonText, [System.Text.UTF8Encoding]::new($false))
        [System.IO.File]::Move($tmpPath, $ReportPath, $true)
    }

    if ($EmitJson) {
        Write-Output $jsonText
        return
    }

    foreach ($w in @($Report.warnings)) {
        if (-not [string]::IsNullOrWhiteSpace([string]$w)) {
            Write-Host $w -ForegroundColor Yellow
        }
    }
    $imeWarnCount = Get-SafeCount $Report.thirdPartyImeZombieThreads
    $violationCount = Get-SafeCount $Report.violations
    if ($Report.passed) {
        Write-Host ("[OK] [HYGIENE/{0}/{1}] 资源卫生审计通过 (procs={2}, handles={3}, event={4}, gdi={5}, user={6}, threads={7}, selfZombieThr=0, selfZombieProc=0, forbiddenDlls=0, imeWarn={8})" -f `
            $Report.mode, $Report.profile, $Report.processCount, $Report.totals.handles, $Report.totals.eventHandles, `
            $Report.totals.gdi, $Report.totals.user, $Report.totals.threads, $imeWarnCount) -ForegroundColor Green
    } else {
        Write-Host ("[ERROR] [HYGIENE/{0}/{1}] 内核资源卫生门禁拦截 {2} 项硬违规:" -f $Report.mode, $Report.profile, $violationCount) -ForegroundColor Red
        foreach ($v in @($Report.violations)) {
            if (-not [string]::IsNullOrWhiteSpace([string]$v)) {
                Write-Host "  - $v" -ForegroundColor Red
            }
        }
        if ($Report.handleTypeHistogram -and (Get-SafeCount $Report.handleTypeHistogram) -gt 0) {
            $topHist = ($Report.handleTypeHistogram.GetEnumerator() | Sort-Object Value -Descending | Select-Object -First 8 | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ", "
            Write-Host "  [DIAG] Top Handle Types: $topHist" -ForegroundColor Yellow
        }
    }
}

# ==============================================================================
# 模式主分发
# ==============================================================================
switch ($Mode) {
    "LiveTree" {
        $procs = @(Get-ScopedTools3000Processes -TargetRootPid $RootPid -ExcludePidList $NormalizedExcludePids -TargetBinDir $BinDirectory)
        $report = Invoke-SingleLiveAudit -ScopedProcs $procs -AuditProfile $Profile -TargetBinDir $BinDirectory
        Write-ReportOutput -Report $report
        if (-not $report.passed) { exit 1 }
        exit 0
    }

    "PostExitOrphanCheck" {
        # 严格遵守 DEMAND_START 按需服务契约：绝不将 Tools3000_Service.exe 误判为残留孤儿
        $orphans = @(Get-ScopedTools3000Processes -TargetRootPid $RootPid -ExcludePidList $NormalizedExcludePids -TargetBinDir $BinDirectory)
        $violations = New-Object System.Collections.Generic.List[string]
        $warnings = New-Object System.Collections.Generic.List[string]
        $orphanAudit = $null

        if ($orphans.Count -gt 0) {
            $orphanAudit = Invoke-SingleLiveAudit -ScopedProcs $orphans -AuditProfile $Profile -TargetBinDir $BinDirectory
            foreach ($o in $orphans) {
                $violations.Add("[ORPHAN_PROCESS] 退出后仍存在残留孤儿进程: $($o.name) (PID=$($o.pid), Role=$($o.role), Path=$($o.executablePath))")
            }
            foreach ($ov in $orphanAudit.violations) {
                $violations.Add($ov)
            }
            foreach ($ow in $orphanAudit.warnings) {
                $warnings.Add($ow)
            }
            if ($KillOrphans) {
                foreach ($o in $orphans) {
                    try {
                        Stop-Process -Id $o.pid -Force -ErrorAction SilentlyContinue
                        $warnings.Add("[INFO] 已强制清理残留孤儿进程 PID=$($o.pid) ($($o.name))")
                    } catch {}
                }
            }
        }

        $report = [PSCustomObject]@{
            timestampUtc               = [DateTime]::UtcNow.ToString("o")
            mode                       = "PostExitOrphanCheck"
            profile                    = $Profile
            arch                       = [System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()
            passed                     = ($violations.Count -eq 0)
            processCount               = $orphans.Count
            totals                     = if ($orphanAudit) { $orphanAudit.totals } else { [PSCustomObject]@{ handles = 0; eventHandles = 0; gdi = 0; user = 0; threads = 0; hostConcRt = 0 } }
            orphans                    = @($orphans)
            processes                  = @(if ($orphanAudit) { $orphanAudit.processes })
            forbiddenDlls              = @(if ($orphanAudit) { $orphanAudit.forbiddenDlls })
            selfOwnedZombieThreads     = @(if ($orphanAudit) { $orphanAudit.selfOwnedZombieThreads })
            thirdPartyImeZombieThreads = @(if ($orphanAudit) { $orphanAudit.thirdPartyImeZombieThreads })
            selfOwnedZombieProcesses   = @(if ($orphanAudit) { $orphanAudit.selfOwnedZombieProcesses })
            handleTypeHistogram        = if ($orphanAudit) { $orphanAudit.handleTypeHistogram } else { @{} }
            skippedSystemPids          = @(if ($orphanAudit) { $orphanAudit.skippedSystemPids })
            violations                 = @($violations.ToArray())
            warnings                   = @($warnings.ToArray())
        }
        Write-ReportOutput -Report $report
        if (-not $report.passed) { exit 1 }
        exit 0
    }

    "WatchE2eSidecar" {
        $tick = 0
        $seenAnyTarget = $false
        $allViolations = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        $allWarnings = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        $peakHandles = 0
        $peakEventHandles = 0
        $peakGdi = 0
        $peakUser = 0
        $peakThreads = 0
        $peakHostConcRt = 0
        $peakProcs = 0
        $lastHist = @{}
        $lastProcs = @()
        $lastForbidden = @()
        $lastSelfZThr = @()
        $lastImeZThr = @()
        $lastSelfZProc = @()

        while ($true) {
            if (-not [string]::IsNullOrWhiteSpace($StopSignalFile) -and (Test-Path -LiteralPath $StopSignalFile)) {
                break
            }
            $tick++
            $procs = @(Get-ScopedTools3000Processes -TargetRootPid $RootPid -ExcludePidList $NormalizedExcludePids -TargetBinDir $BinDirectory)
            if ($procs.Count -gt 0) {
                $runDeep = (-not $seenAnyTarget) -or (($tick % [Math]::Max(1, $DeepAuditEveryN)) -eq 0)
                $seenAnyTarget = $true
                $snap = Invoke-SingleLiveAudit -ScopedProcs $procs -AuditProfile $Profile -TargetBinDir $BinDirectory -LightweightOnly:(-not $runDeep)

                if ($snap.processCount -gt $peakProcs) { $peakProcs = $snap.processCount }
                if ($snap.totals.handles -gt $peakHandles) { $peakHandles = $snap.totals.handles }
                if ($snap.totals.eventHandles -gt $peakEventHandles) { $peakEventHandles = $snap.totals.eventHandles }
                if ($snap.totals.gdi -gt $peakGdi) { $peakGdi = $snap.totals.gdi }
                if ($snap.totals.user -gt $peakUser) { $peakUser = $snap.totals.user }
                if ($snap.totals.threads -gt $peakThreads) { $peakThreads = $snap.totals.threads }
                if ($snap.totals.hostConcRt -gt $peakHostConcRt) { $peakHostConcRt = $snap.totals.hostConcRt }

                $lastProcs = @($snap.processes)
                if ($runDeep) { $lastHist = $snap.handleTypeHistogram }
                if ((Get-SafeCount $snap.forbiddenDlls) -gt 0) { $lastForbidden = @($snap.forbiddenDlls) }
                if ((Get-SafeCount $snap.selfOwnedZombieThreads) -gt 0) { $lastSelfZThr = @($snap.selfOwnedZombieThreads) }
                if ((Get-SafeCount $snap.thirdPartyImeZombieThreads) -gt 0) { $lastImeZThr = @($snap.thirdPartyImeZombieThreads) }
                if ((Get-SafeCount $snap.selfOwnedZombieProcesses) -gt 0) { $lastSelfZProc = @($snap.selfOwnedZombieProcesses) }

                foreach ($v in $snap.violations) { [void]$allViolations.Add($v) }
                foreach ($w in $snap.warnings) { [void]$allWarnings.Add($w) }
            }
            Start-Sleep -Milliseconds ([Math]::Max(200, $PollIntervalMs))
        }

        $finalReport = [PSCustomObject]@{
            timestampUtc               = [DateTime]::UtcNow.ToString("o")
            mode                       = "WatchE2eSidecar"
            profile                    = $Profile
            arch                       = [System.Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()
            passed                     = ($allViolations.Count -eq 0)
            ticks                      = $tick
            observedTargetTree         = $seenAnyTarget
            processCount               = $peakProcs
            totals                     = [PSCustomObject]@{
                handles       = $peakHandles
                eventHandles  = $peakEventHandles
                gdi           = $peakGdi
                user          = $peakUser
                threads       = $peakThreads
                hostConcRt    = $peakHostConcRt
            }
            processes                  = $lastProcs
            forbiddenDlls              = $lastForbidden
            selfOwnedZombieThreads     = $lastSelfZThr
            thirdPartyImeZombieThreads = $lastImeZThr
            selfOwnedZombieProcesses   = $lastSelfZProc
            handleTypeHistogram        = $lastHist
            skippedSystemPids          = @()
            violations                 = @($allViolations)
            warnings                   = @($allWarnings)
        }
        Write-ReportOutput -Report $finalReport
        if (-not $finalReport.passed) { exit 1 }
        exit 0
    }
}
