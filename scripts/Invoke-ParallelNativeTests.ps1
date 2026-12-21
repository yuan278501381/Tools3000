#!/usr/bin/env pwsh
<#
.SYNOPSIS
Tools3000 原生 C++ 单元测试调度器 (兼容多领域 CAT-TIA 矩阵与传统单体回退)

.DESCRIPTION
优先通过 scripts/cat-tia/engine.mjs 调度由 CMake 自动注册的多领域测试套件
(Tools3000Tests_Core / Gesture / Search / Dialog / Ui / Capture / Ocr 及未来新增任意领域)，
享受编译器 .tlog 级精确 TIA、资源池隔离并发与版本无关内容寻址缓存；
若运行在旧单体构建树或无 Node.js 环境，自动无缝回退至原生沙箱执行，绝不漏测任何一条 GTest 断言。
#>
param(
    [string]$TestExePath = "",
    [string]$TraceId = "gtest",
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [ValidateSet("Debug", "Release", "RelWithDebInfo", "MinSizeRel")]
    [string]$Config = "Release",
    [switch]$NoCache = $false,
    [int]$MaxMinutes = 13,
    [string[]]$ExcludeDomains = @()
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$BuildDirName = if ($Arch -eq "x64") { "build" } else { "build-$Arch" }
$RegistryPath = Join-Path $ProjectRoot "$BuildDirName\tools3000_test_registry.json"
$CatTiaEngine = Join-Path $ProjectRoot "scripts\cat-tia\engine.mjs"

function Invoke-IsolatedJobProcess {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [Parameter(Mandatory = $true)][string[]]$ArgumentList,
        [Parameter(Mandatory = $true)][string]$WorkingDirectory,
        [int]$TimeoutSeconds = 780
    )

    if (-not ([System.Management.Automation.PSTypeName]'Tools3000.CiIsolatedNativeRunner').Type) {
        $cs = @'
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace Tools3000 {
    public static class CiIsolatedNativeRunner {
        private const uint GENERIC_READ = 0x80000000;
        private const uint GENERIC_WRITE = 0x40000000;
        private const uint FILE_SHARE_READ = 0x00000001;
        private const uint FILE_SHARE_WRITE = 0x00000002;
        private const uint FILE_SHARE_DELETE = 0x00000004;
        private const uint CREATE_ALWAYS = 2;
        private const uint OPEN_EXISTING = 3;
        private const uint FILE_ATTRIBUTE_NORMAL = 0x80;
        private const uint STARTF_USESTDHANDLES = 0x00000100;
        private const uint CREATE_SUSPENDED = 0x00000004;
        private const uint CREATE_NO_WINDOW = 0x08000000;
        private const uint EXTENDED_STARTUPINFO_PRESENT = 0x00080000;
        private const int PROC_THREAD_ATTRIBUTE_HANDLE_LIST = 0x00020002;
        private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;
        private const int JobObjectExtendedLimitInformation = 9;
        private const uint WAIT_OBJECT_0 = 0x00000000;
        private static readonly IntPtr INVALID_HANDLE_VALUE = new IntPtr(-1);

        [StructLayout(LayoutKind.Sequential)]
        private struct SECURITY_ATTRIBUTES {
            public int nLength;
            public IntPtr lpSecurityDescriptor;
            [MarshalAs(UnmanagedType.Bool)]
            public bool bInheritHandle;
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct STARTUPINFO {
            public int cb;
            public string lpReserved;
            public string lpDesktop;
            public string lpTitle;
            public int dwX;
            public int dwY;
            public int dwXSize;
            public int dwYSize;
            public int dwXCountChars;
            public int dwYCountChars;
            public int dwFillAttribute;
            public uint dwFlags;
            public short wShowWindow;
            public short cbReserved2;
            public IntPtr lpReserved2;
            public IntPtr hStdInput;
            public IntPtr hStdOutput;
            public IntPtr hStdError;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct STARTUPINFOEX {
            public STARTUPINFO StartupInfo;
            public IntPtr lpAttributeList;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct PROCESS_INFORMATION {
            public IntPtr hProcess;
            public IntPtr hThread;
            public uint dwProcessId;
            public uint dwThreadId;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct JOBOBJECT_BASIC_LIMIT_INFORMATION {
            public long PerProcessUserTimeLimit;
            public long PerJobUserTimeLimit;
            public uint LimitFlags;
            public UIntPtr MinimumWorkingSetSize;
            public UIntPtr MaximumWorkingSetSize;
            public uint ActiveProcessLimit;
            public UIntPtr Affinity;
            public uint PriorityClass;
            public uint SchedulingClass;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct IO_COUNTERS {
            public ulong ReadOperationCount;
            public ulong WriteOperationCount;
            public ulong OtherOperationCount;
            public ulong ReadTransferCount;
            public ulong WriteTransferCount;
            public ulong OtherTransferCount;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
            public IO_COUNTERS IoInfo;
            public UIntPtr ProcessMemoryLimit;
            public UIntPtr JobMemoryLimit;
            public UIntPtr PeakProcessMemoryUsed;
            public UIntPtr PeakJobMemoryUsed;
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern IntPtr CreateFileW(
            string lpFileName, uint dwDesiredAccess, uint dwShareMode,
            ref SECURITY_ATTRIBUTES lpSecurityAttributes, uint dwCreationDisposition,
            uint dwFlagsAndAttributes, IntPtr hTemplateFile);

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern IntPtr CreateJobObjectW(IntPtr lpJobAttributes, string lpName);

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool SetInformationJobObject(
            IntPtr hJob, int JobObjectInfoClass, IntPtr lpJobObjectInfo, uint cbJobObjectInfoLength);

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool AssignProcessToJobObject(IntPtr hJob, IntPtr hProcess);

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool TerminateJobObject(IntPtr hJob, uint uExitCode);

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool InitializeProcThreadAttributeList(
            IntPtr lpAttributeList, int dwAttributeCount, int dwFlags, ref IntPtr lpSize);

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool UpdateProcThreadAttribute(
            IntPtr lpAttributeList, uint dwFlags, IntPtr Attribute,
            IntPtr lpValue, IntPtr cbSize, IntPtr lpPreviousValue, IntPtr lpReturnSize);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern void DeleteProcThreadAttributeList(IntPtr lpAttributeList);

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool CreateProcessW(
            string lpApplicationName, StringBuilder lpCommandLine,
            IntPtr lpProcessAttributes, IntPtr lpThreadAttributes,
            [MarshalAs(UnmanagedType.Bool)] bool bInheritHandles, uint dwCreationFlags,
            IntPtr lpEnvironment, string lpCurrentDirectory,
            ref STARTUPINFOEX lpStartupInfo, out PROCESS_INFORMATION lpProcessInformation);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern uint ResumeThread(IntPtr hThread);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern uint WaitForSingleObject(IntPtr hHandle, uint dwMilliseconds);

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool GetExitCodeProcess(IntPtr hProcess, out uint lpExitCode);

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool TerminateProcess(IntPtr hProcess, uint uExitCode);

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool CloseHandle(IntPtr hObject);

        private static string QuoteArg(string arg) {
            if (string.IsNullOrEmpty(arg)) return "\"\"";
            if (arg.IndexOfAny(new[] { ' ', '\t', '\n', '\v', '"' }) < 0) return arg;
            var sb = new StringBuilder();
            sb.Append('"');
            int backslashes = 0;
            foreach (char ch in arg) {
                if (ch == '\\') {
                    backslashes++;
                } else if (ch == '"') {
                    sb.Append('\\', backslashes * 2 + 1);
                    sb.Append('"');
                    backslashes = 0;
                } else {
                    if (backslashes > 0) {
                        sb.Append('\\', backslashes);
                        backslashes = 0;
                    }
                    sb.Append(ch);
                }
            }
            if (backslashes > 0) sb.Append('\\', backslashes * 2);
            sb.Append('"');
            return sb.ToString();
        }

        private static void DrainLogFile(FileStream reader, ref long pos, byte[] buf, Decoder utf8Decoder, char[] charBuf) {
            reader.Seek(pos, SeekOrigin.Begin);
            while (true) {
                int n = reader.Read(buf, 0, buf.Length);
                if (n <= 0) break;
                pos += n;
                int charCount = utf8Decoder.GetChars(buf, 0, n, charBuf, 0, false);
                if (charCount > 0) {
                    Console.Out.Write(charBuf, 0, charCount);
                }
            }
            Console.Out.Flush();
        }

        public static int Run(string exePath, string[] args, string workingDir, int timeoutSeconds) {
            string logPath = Path.Combine(
                Path.GetTempPath(),
                "tools3000_isolated_" + Process.GetCurrentProcess().Id + "_" + Guid.NewGuid().ToString("N").Substring(0, 8) + ".log");

            IntPtr hLog = INVALID_HANDLE_VALUE;
            IntPtr hNul = INVALID_HANDLE_VALUE;
            IntPtr hJob = IntPtr.Zero;
            IntPtr attrList = IntPtr.Zero;
            IntPtr handleListMem = IntPtr.Zero;
            bool attrInitialized = false;
            PROCESS_INFORMATION pi = new PROCESS_INFORMATION();

            try {
                var sa = new SECURITY_ATTRIBUTES {
                    nLength = Marshal.SizeOf(typeof(SECURITY_ATTRIBUTES)),
                    lpSecurityDescriptor = IntPtr.Zero,
                    bInheritHandle = true
                };

                hLog = CreateFileW(
                    logPath,
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    ref sa,
                    CREATE_ALWAYS,
                    FILE_ATTRIBUTE_NORMAL,
                    IntPtr.Zero);
                if (hLog == INVALID_HANDLE_VALUE) {
                    throw new InvalidOperationException("CreateFileW(log) failed: " + Marshal.GetLastWin32Error());
                }

                hNul = CreateFileW(
                    "NUL",
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    ref sa,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    IntPtr.Zero);

                hJob = CreateJobObjectW(IntPtr.Zero, null);
                if (hJob != IntPtr.Zero) {
                    var info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
                    // 故意不设置 BREAKAWAY_OK：严禁任何测试子进程/孙进程脱离测试沙箱 Job Object
                    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                    int sz = Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
                    IntPtr mem = Marshal.AllocHGlobal(sz);
                    try {
                        Marshal.StructureToPtr(info, mem, false);
                        SetInformationJobObject(hJob, JobObjectExtendedLimitInformation, mem, (uint)sz);
                    } finally {
                        Marshal.FreeHGlobal(mem);
                    }
                }

                IntPtr attrSize = IntPtr.Zero;
                InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref attrSize);
                attrList = Marshal.AllocHGlobal(attrSize);
                if (!InitializeProcThreadAttributeList(attrList, 1, 0, ref attrSize)) {
                    throw new InvalidOperationException("InitializeProcThreadAttributeList failed: " + Marshal.GetLastWin32Error());
                }
                attrInitialized = true;

                IntPtr[] inheritedHandles = (hNul != INVALID_HANDLE_VALUE)
                    ? new[] { hLog, hNul }
                    : new[] { hLog };
                int handleBytes = inheritedHandles.Length * IntPtr.Size;
                handleListMem = Marshal.AllocHGlobal(handleBytes);
                Marshal.Copy(inheritedHandles, 0, handleListMem, inheritedHandles.Length);

                if (!UpdateProcThreadAttribute(
                        attrList, 0, new IntPtr(PROC_THREAD_ATTRIBUTE_HANDLE_LIST),
                        handleListMem, new IntPtr(handleBytes), IntPtr.Zero, IntPtr.Zero)) {
                    throw new InvalidOperationException("UpdateProcThreadAttribute(HANDLE_LIST) failed: " + Marshal.GetLastWin32Error());
                }

                var siEx = new STARTUPINFOEX();
                siEx.StartupInfo.cb = Marshal.SizeOf(typeof(STARTUPINFOEX));
                siEx.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                siEx.StartupInfo.hStdInput = (hNul != INVALID_HANDLE_VALUE) ? hNul : IntPtr.Zero;
                siEx.StartupInfo.hStdOutput = hLog;
                siEx.StartupInfo.hStdError = hLog;
                siEx.lpAttributeList = attrList;

                var cmdLine = new StringBuilder();
                cmdLine.Append(QuoteArg(exePath));
                if (args != null) {
                    foreach (var a in args) {
                        cmdLine.Append(' ');
                        cmdLine.Append(QuoteArg(a));
                    }
                }

                uint flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW;
                if (!CreateProcessW(
                        exePath, cmdLine, IntPtr.Zero, IntPtr.Zero, true, flags,
                        IntPtr.Zero, workingDir, ref siEx, out pi)) {
                    throw new InvalidOperationException("CreateProcessW failed: " + Marshal.GetLastWin32Error());
                }

                if (hJob != IntPtr.Zero) {
                    AssignProcessToJobObject(hJob, pi.hProcess);
                }

                ResumeThread(pi.hThread);
                CloseHandle(pi.hThread);
                pi.hThread = IntPtr.Zero;

                // 父进程立刻释放可继承写句柄，防止自身延长文件占用
                CloseHandle(hLog);
                hLog = INVALID_HANDLE_VALUE;
                if (hNul != INVALID_HANDLE_VALUE) {
                    CloseHandle(hNul);
                    hNul = INVALID_HANDLE_VALUE;
                }

                var sw = Stopwatch.StartNew();
                long readPos = 0;
                byte[] buf = new byte[8192];
                char[] charBuf = new char[8192];
                Decoder decoder = Encoding.UTF8.GetDecoder();
                bool timedOut = false;

                using (var reader = new FileStream(logPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) {
                    while (true) {
                        uint wait = WaitForSingleObject(pi.hProcess, 200);
                        DrainLogFile(reader, ref readPos, buf, decoder, charBuf);
                        if (wait == WAIT_OBJECT_0) {
                            break;
                        }
                        if (timeoutSeconds > 0 && sw.Elapsed.TotalSeconds >= timeoutSeconds) {
                            timedOut = true;
                            Console.Error.WriteLine("[ERROR] [IsolatedJobRunner] 总执行时长超过 " + timeoutSeconds + "s 上限，正通过 Windows Job Object 原子终止整棵测试进程树...");
                            Console.Error.Flush();
                            if (hJob != IntPtr.Zero) {
                                TerminateJobObject(hJob, 124);
                            }
                            TerminateProcess(pi.hProcess, 124);
                            WaitForSingleObject(pi.hProcess, 3000);
                            DrainLogFile(reader, ref readPos, buf, decoder, charBuf);
                            break;
                        }
                    }

                    // 无论正常结束还是超时，立刻终止并回收 Job 内一切残留孙进程，再做最后一次排空
                    if (hJob != IntPtr.Zero) {
                        TerminateJobObject(hJob, timedOut ? 124u : 0u);
                    }
                    Thread.Sleep(50);
                    DrainLogFile(reader, ref readPos, buf, decoder, charBuf);
                }

                if (timedOut) {
                    return 124;
                }
                uint exitCode = 1;
                GetExitCodeProcess(pi.hProcess, out exitCode);
                return unchecked((int)exitCode);
            } finally {
                if (pi.hThread != IntPtr.Zero) CloseHandle(pi.hThread);
                if (pi.hProcess != IntPtr.Zero) CloseHandle(pi.hProcess);
                if (hJob != IntPtr.Zero) CloseHandle(hJob);
                if (hLog != INVALID_HANDLE_VALUE) CloseHandle(hLog);
                if (hNul != INVALID_HANDLE_VALUE) CloseHandle(hNul);
                if (attrInitialized) DeleteProcThreadAttributeList(attrList);
                if (attrList != IntPtr.Zero) Marshal.FreeHGlobal(attrList);
                if (handleListMem != IntPtr.Zero) Marshal.FreeHGlobal(handleListMem);
                try { if (File.Exists(logPath)) File.Delete(logPath); } catch {}
            }
        }
    }
}
'@
        Add-Type -TypeDefinition $cs -Language CSharp | Out-Null
    }

    return [Tools3000.CiIsolatedNativeRunner]::Run($FilePath, $ArgumentList, $WorkingDirectory, $TimeoutSeconds)
}

# 1. 优先走多领域 CAT-TIA 测试引擎（支持内容寻址缓存 + 编译期 .tlog 依赖图 + 资源池并发 + GTest 全量用例数学防漏对账）
$nodeCmd = Get-Command "node" -ErrorAction SilentlyContinue
if ((Test-Path -LiteralPath $CatTiaEngine -PathType Leaf) -and
    (Test-Path -LiteralPath $RegistryPath -PathType Leaf) -and
    $nodeCmd) {
    $EngineArgs = @(
        $CatTiaEngine,
        "--root", $ProjectRoot,
        "--mode", "release",
        "--scope", "cpp",
        "--arch", $Arch,
        "--config", $Config
    )
    if ($NoCache -or $env:CI -eq 'true' -or $env:GITHUB_ACTIONS -eq 'true') {
        $EngineArgs += "--no-cache"
    }
    if ($ExcludeDomains -and $ExcludeDomains.Count -gt 0) {
        $excludeUnitIds = ($ExcludeDomains | ForEach-Object { $_.Trim().ToLowerInvariant() } | Where-Object { $_ } | ForEach-Object { if ($_ -like "cpp:*") { $_ } else { "cpp:$_" } }) -join ","
        if (-not [string]::IsNullOrWhiteSpace($excludeUnitIds)) {
            $EngineArgs += @("--exclude-units", $excludeUnitIds)
        }
    }
    Write-Host "[TEST] 启动 CAT-TIA 多领域 C++ 单元测试矩阵调度器 (Arch=$Arch, Config=$Config, NoCache=$NoCache, JobIsolated=True)..." -ForegroundColor Cyan
    $timeoutSec = [Math]::Max(60, $MaxMinutes * 60)
    $exitCode = Invoke-IsolatedJobProcess -FilePath $nodeCmd.Source -ArgumentList $EngineArgs -WorkingDirectory $ProjectRoot -TimeoutSeconds $timeoutSec
    if ($exitCode -ne 0) {
        throw "CAT-TIA 多领域 C++ 单元测试门禁失败！退出码: $exitCode"
    }
    return
}

# 2. 无 Node.js 或注册表直接扫描多领域 EXE 兜底运行
$BinDir = Join-Path $ProjectRoot "$BuildDirName\bin\$Config"
$DomainExes = @()
if (Test-Path -LiteralPath $BinDir -PathType Container) {
    $DomainExes = @(Get-ChildItem -LiteralPath $BinDir -Filter "Tools3000Tests_*.exe" -File | Sort-Object Name)
}
if ($DomainExes.Count -gt 0) {
    $wallSw = [System.Diagnostics.Stopwatch]::StartNew()
    $totalRan = 0
    Write-Host "[TEST] 启动无 Node 兜底模式：依次在独立沙箱中执行 $($DomainExes.Count) 个领域 C++ 测试套件..." -ForegroundColor Yellow
    foreach ($exe in $DomainExes) {
        $sandboxDir = Join-Path ([System.IO.Path]::GetTempPath()) ("tools3000_gtest_" + $TraceId + "_" + [guid]::NewGuid().ToString("N").Substring(0, 6))
        New-Item -ItemType Directory -Path $sandboxDir -Force | Out-Null
        $hostModels = Join-Path $env:LOCALAPPDATA "Tools3000\models"
        $juncPath = Join-Path $sandboxDir "models"
        try {
            if (Test-Path -LiteralPath $hostModels -PathType Container) {
                $null = New-Item -ItemType Junction -Path $juncPath -Target $hostModels
            }
            $prevRoot = $env:TOOLS3000_DATA_ROOT
            $prevMode = $env:TOOLS3000_TEST_MODE
            $env:TOOLS3000_DATA_ROOT = $sandboxDir
            $env:TOOLS3000_TEST_MODE = "1"
            try {
                $sw = [System.Diagnostics.Stopwatch]::StartNew()
                $out = & $exe.FullName --gtest_brief=1 2>&1
                $exitCode = $LASTEXITCODE
                $sw.Stop()
                if ($exitCode -ne 0) {
                    $out | ForEach-Object { Write-Host $_ }
                    throw "C++ 领域测试失败: $($exe.Name) (exit=$exitCode)"
                }
                $m = [regex]::Match(($out -join "`n"), '\[==========\] (\d+) tests? from \d+ test suites? ran')
                $ran = if ($m.Success) { [int]$m.Groups[1].Value } else { 0 }
                $totalRan += $ran
                Write-Host ("[TEST] [OK] {0,-28} : {1,3} tests passed ({2:N2}s)" -f $exe.BaseName, $ran, $sw.Elapsed.TotalSeconds) -ForegroundColor Green
            } finally {
                if ($null -eq $prevRoot) { Remove-Item Env:TOOLS3000_DATA_ROOT -ErrorAction SilentlyContinue } else { $env:TOOLS3000_DATA_ROOT = $prevRoot }
                if ($null -eq $prevMode) { Remove-Item Env:TOOLS3000_TEST_MODE -ErrorAction SilentlyContinue } else { $env:TOOLS3000_TEST_MODE = $prevMode }
            }
        } finally {
            if (Test-Path -LiteralPath $juncPath) { try { [System.IO.Directory]::Delete($juncPath) } catch {} }
            Remove-Item -LiteralPath $sandboxDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    $wallSw.Stop()
    Write-Host ("[TEST] [OK] 全量 {0} 个原生 C++ 单元测试 100% 通过 (耗时: {1:N2}s)" -f $totalRan, $wallSw.Elapsed.TotalSeconds) -ForegroundColor Green
    return
}

# 3. 兼容旧版单体 Tools3000Tests.exe
if ([string]::IsNullOrWhiteSpace($TestExePath) -or -not (Test-Path -LiteralPath $TestExePath -PathType Leaf)) {
    throw "找不到任何 C++ 单元测试可执行文件 (Tools3000Tests_*.exe 或 $TestExePath)"
}
$sandboxDir = Join-Path ([System.IO.Path]::GetTempPath()) ("tools3000_gtest_legacy_" + $TraceId)
New-Item -ItemType Directory -Path $sandboxDir -Force | Out-Null
try {
    $env:TOOLS3000_DATA_ROOT = $sandboxDir
    $env:TOOLS3000_TEST_MODE = "1"
    & $TestExePath --gtest_brief=1
    if ($LASTEXITCODE -ne 0) {
        throw "原生 C++ 单元测试失败 (exit=$LASTEXITCODE)"
    }
} finally {
    Remove-Item -LiteralPath $sandboxDir -Recurse -Force -ErrorAction SilentlyContinue
}
