// ─────────────────────────────────────────────────────────────────────────────
// WinUtilsProcessElevation.cpp — 进程查询、提权/完整性、工作集修剪与签名校验
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/WinUtils.h"

#include <windows.h>
#include <bcrypt.h>
#include <wincrypt.h>
#include <softpub.h>
#include <wintrust.h>
#include <mscat.h>
#include <tlhelp32.h>
#include <malloc.h>
#include <algorithm>
#include <atomic>
#include <cctype>
#include <cstddef>
#include <cstring>
#include <cwctype>
#include <mutex>
#include <string_view>
#include <system_error>
#include <unordered_set>
#include <vector>

#pragma comment(lib, "wintrust.lib")
#pragma comment(lib, "crypt32.lib")

namespace tools3000::core {

namespace {
std::atomic<ULONGLONG> g_lastTrimTick{0};
constexpr ULONGLONG kTrimThrottleIntervalMs = 2000;
std::mutex g_quietTrimMutex;
std::function<void(uint32_t)> g_quietTrimTrigger;

inline bool equalsIgnoreCase(std::wstring_view a, std::wstring_view b) noexcept {
    return a.size() == b.size() && _wcsnicmp(a.data(), b.data(), a.size()) == 0;
}
} // namespace

void WinUtils::compactProcessHeaps() noexcept {
    // 1. 通知 UCRT 将空闲大块归还底层操作系统堆
    _heapmin();

    // 2. 仅安全紧缩默认进程堆（保证已序列化且进程全周期有效）。
    // 严禁遍历 GetProcessHeaps() 强行 HeapCompact 第三方/系统 DLL（combase、taskschd、输入法等）
    // 的私有堆：部分私有堆带有 HEAP_NO_SERIALIZE 标志或正在并发 HeapDestroy，跨线程紧缩会在
    // ntdll!RtlCompactHeap 内触发 0xC0000005 访问违例（已在 Windows Server 2019 实机崩溃转储验证）。
    const HANDLE defaultHeap = GetProcessHeap();
    if (defaultHeap) {
        HeapCompact(defaultHeap, 0);
    }
}

void WinUtils::setQuietIdleTrimTrigger(std::function<void(uint32_t)> trigger) {
    std::lock_guard<std::mutex> lock(g_quietTrimMutex);
    g_quietTrimTrigger = std::move(trigger);
}

void WinUtils::scheduleQuietIdleTrim(uint32_t delayMs) {
    std::function<void(uint32_t)> cb;
    {
        std::lock_guard<std::mutex> lock(g_quietTrimMutex);
        cb = g_quietTrimTrigger;
    }
    if (cb) {
        const uint32_t clampedMs = std::clamp<uint32_t>(delayMs, 250u, 60000u);
        cb(clampedMs);
    }
}

bool WinUtils::shouldTrimProcess(std::wstring_view exeName) {
    if (exeName.empty()) return false;
    size_t lastSlash = exeName.find_last_of(L"\\/");
    if (lastSlash != std::wstring_view::npos) {
        exeName = exeName.substr(lastSlash + 1);
    }

    // 严格排除全盘搜索常驻服务，保障 286MB 核心索引与 SQLite 内存页安全 (零堆内存分配比对)
    if (equalsIgnoreCase(exeName, L"Tools3000_Service.exe")) {
        return false;
    }

    // 白名单仅修剪原生 GPUI 渲染宿主子进程
    if (equalsIgnoreCase(exeName, L"Tools3000_GpuiHost.exe")) {
        return true;
    }

    return false;
}

void WinUtils::resetTrimThrottleForTesting() {
    g_lastTrimTick.store(0, std::memory_order_relaxed);
}

bool WinUtils::shouldEvictWorkingSetToPagefile(
    bool isRotationalSystemDrive,
    bool allowHddEviction) noexcept {
    return allowHddEviction || !isRotationalSystemDrive;
}

bool WinUtils::trimWorkingSet(bool force, bool allowHddEviction) {
    const ULONGLONG now = GetTickCount64();
    if (!force) {
        ULONGLONG last = g_lastTrimTick.load(std::memory_order_relaxed);
        do {
            if (last != 0 && (now >= last && (now - last) < kTrimThrottleIntervalMs)) {
                return false;
            }
        } while (!g_lastTrimTick.compare_exchange_weak(
            last, now, std::memory_order_acq_rel, std::memory_order_relaxed));
    } else {
        g_lastTrimTick.store(now, std::memory_order_release);
    }

    // 1. 先紧缩 UCRT 与默认 Win32 进程堆；
    //    机械硬盘 (HDD) 专项保护：后台自动修剪（即使 force=true 绕过节流）默认 allowHddEviction=false，
    //    仅做进程堆紧缩，绝不把 Tools3000.exe 与 GPUI 宿主进程驱逐至机械盘 pagefile.sys，
    //    彻底避免下一次呼出瞬间触发机械盘硬缺页卡顿；仅用户显式手动「立即清理内存」传入 allowHddEviction=true。
    compactProcessHeaps();
    static const bool s_systemDriveRotational = []() noexcept {
        wchar_t winDir[MAX_PATH]{};
        if (GetWindowsDirectoryW(winDir, MAX_PATH) > 0) {
            return WinUtils::isPathOnRotationalDisk(std::filesystem::path(winDir));
        }
        return false;
    }();
    if (!shouldEvictWorkingSetToPagefile(s_systemDriveRotational, allowHddEviction)) {
        return true;
    }
    SetProcessWorkingSetSize(GetCurrentProcess(), static_cast<SIZE_T>(-1), static_cast<SIZE_T>(-1));

    // 2. 级联深度修剪符合白名单的后代 UI 宿主子进程（严格排除搜索服务等重索引进程）
    const DWORD currentPid = GetCurrentProcessId();
    HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snapshot != INVALID_HANDLE_VALUE) {
        std::vector<PROCESSENTRY32W> entries;
        PROCESSENTRY32W pe{};
        pe.dwSize = sizeof(pe);
        if (Process32FirstW(snapshot, &pe)) {
            do {
                entries.push_back(pe);
            } while (Process32NextW(snapshot, &pe));
        }
        CloseHandle(snapshot);

        // BFS 遍历收集以 currentPid 为根的所有符合白名单后代进程 PID
        std::unordered_set<DWORD> descendantPids;
        std::vector<DWORD> queue;
        queue.push_back(currentPid);

        size_t head = 0;
        while (head < queue.size()) {
            DWORD parentPid = queue[head++];
            for (const auto& entry : entries) {
                if (entry.th32ParentProcessID == parentPid &&
                    entry.th32ProcessID != 0 &&
                    entry.th32ProcessID != currentPid) {
                    if (!shouldTrimProcess(entry.szExeFile)) {
                        continue;
                    }
                    if (descendantPids.insert(entry.th32ProcessID).second) {
                        queue.push_back(entry.th32ProcessID);
                    }
                }
            }
        }

        // 对符合白名单的后代进程调用 SetProcessWorkingSetSize(-1, -1)
        for (DWORD pid : descendantPids) {
            HANDLE hProc = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
            if (hProc) {
                SetProcessWorkingSetSize(hProc, static_cast<SIZE_T>(-1), static_cast<SIZE_T>(-1));
                CloseHandle(hProc);
            }
        }
    }
    return true;
}

namespace {

struct NtUnicodeString {
    USHORT Length;
    USHORT MaximumLength;
    PWSTR Buffer;
};

struct SystemProcessIdInformation {
    PVOID ProcessId;
    NtUnicodeString ImageName;
};

using NtQuerySystemInformationFn = LONG(NTAPI*)(
    ULONG SystemInformationClass,
    PVOID SystemInformation,
    ULONG SystemInformationLength,
    PULONG ReturnLength);

std::wstring queryFullImageNameWithOpenProcess(DWORD pid) {
    if (pid == 0) return {};
    HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!proc) return {};

    wchar_t stackPath[2048] = {};
    DWORD size = static_cast<DWORD>(std::size(stackPath));
    std::wstring result;
    if (QueryFullProcessImageNameW(proc, 0, stackPath, &size)) {
        result.assign(stackPath, size);
    } else if (GetLastError() == ERROR_INSUFFICIENT_BUFFER) {
        size_t cap = 4096;
        while (cap <= 32768) {
            std::vector<wchar_t> dynBuf(cap, L'\0');
            DWORD dynSize = static_cast<DWORD>(dynBuf.size());
            if (QueryFullProcessImageNameW(proc, 0, dynBuf.data(), &dynSize)) {
                result.assign(dynBuf.data(), dynSize);
                break;
            }
            if (GetLastError() != ERROR_INSUFFICIENT_BUFFER) {
                break;
            }
            cap *= 2;
        }
    }
    CloseHandle(proc);
    return result;
}

std::wstring queryProcessImagePathViaNtSystemInfo(DWORD pid) {
    if (pid == 0) return {};

    static const NtQuerySystemInformationFn pNtQuerySystemInfo = []() -> NtQuerySystemInformationFn {
        HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
        if (!ntdll) return nullptr;
        return reinterpret_cast<NtQuerySystemInformationFn>(
            GetProcAddress(ntdll, "NtQuerySystemInformation"));
    }();
    if (!pNtQuerySystemInfo) return {};

    constexpr ULONG kSystemProcessIdInformation = 88;
    constexpr LONG kStatusInfoLengthMismatch = static_cast<LONG>(0xC0000004L);

    auto extractNtBuffer = [](const NtUnicodeString& us, size_t capacityBytes) -> std::wstring {
        if (!us.Buffer || us.Length < sizeof(wchar_t)) return {};
        const size_t safeBytes = (std::min)(static_cast<size_t>(us.Length), capacityBytes);
        std::wstring out(us.Buffer, safeBytes / sizeof(wchar_t));
        while (!out.empty() && out.back() == L'\0') {
            out.pop_back();
        }
        return out;
    };

    // 首选 1024 wchar (2048 字节) 栈缓冲，绝大多数 NT 镜像路径单次系统调用 0 堆分配命中
    wchar_t stackBuf[1024] = {};
    SystemProcessIdInformation info{};
    info.ProcessId = reinterpret_cast<PVOID>(static_cast<ULONG_PTR>(pid));
    info.ImageName.Length = 0;
    info.ImageName.MaximumLength = static_cast<USHORT>(sizeof(stackBuf));
    info.ImageName.Buffer = stackBuf;

    LONG status = pNtQuerySystemInfo(
        kSystemProcessIdInformation, &info, static_cast<ULONG>(sizeof(info)), nullptr);
    if (status >= 0) {
        return extractNtBuffer(info.ImageName, sizeof(stackBuf));
    }

    // 路径超出 1024 wchar 触发 STATUS_INFO_LENGTH_MISMATCH 时，按内核回填长度动态扩容重试
    if (status == kStatusInfoLengthMismatch && info.ImageName.MaximumLength >= sizeof(wchar_t)) {
        for (int attempt = 0; attempt < 2; ++attempt) {
            const size_t reqBytes = (std::min)(
                static_cast<size_t>(info.ImageName.MaximumLength),
                static_cast<size_t>(0xFFFEu));
            const size_t reqChars = (reqBytes + sizeof(wchar_t) - 1) / sizeof(wchar_t);
            if (reqChars == 0) break;

            std::vector<wchar_t> dynBuf(reqChars + 1, L'\0');
            const size_t capBytes = (std::min)(
                dynBuf.size() * sizeof(wchar_t),
                static_cast<size_t>(0xFFFEu));
            info.ImageName.Length = 0;
            info.ImageName.MaximumLength = static_cast<USHORT>(capBytes);
            info.ImageName.Buffer = dynBuf.data();

            status = pNtQuerySystemInfo(
                kSystemProcessIdInformation, &info, static_cast<ULONG>(sizeof(info)), nullptr);
            if (status >= 0) {
                return extractNtBuffer(info.ImageName, capBytes);
            }
            if (status != kStatusInfoLengthMismatch || info.ImageName.MaximumLength < sizeof(wchar_t)) {
                break;
            }
        }
    }

    return {};
}

std::wstring convertNtDevicePathToDosPath(std::wstring_view ntPath) {
    if (ntPath.size() < 8 || _wcsnicmp(ntPath.data(), L"\\Device\\", 8) != 0) {
        return std::wstring(ntPath);
    }

    wchar_t drivesBuf[512] = {};
    const DWORD drivesLen = GetLogicalDriveStringsW(
        static_cast<DWORD>(std::size(drivesBuf) - 1), drivesBuf);
    if (drivesLen == 0 || drivesLen >= std::size(drivesBuf)) {
        return std::wstring(ntPath);
    }

    wchar_t deviceName[1024] = {};
    for (const wchar_t* p = drivesBuf; *p != L'\0'; p += wcslen(p) + 1) {
        if (wcslen(p) < 2 || p[1] != L':') continue;
        const wchar_t driveSpec[3] = { p[0], L':', L'\0' };
        const DWORD qLen = QueryDosDeviceW(
            driveSpec, deviceName, static_cast<DWORD>(std::size(deviceName)));
        if (qLen == 0) continue;

        const std::wstring_view devPrefix(deviceName);
        if (devPrefix.empty() || ntPath.size() < devPrefix.size()) continue;
        if (_wcsnicmp(ntPath.data(), devPrefix.data(), devPrefix.size()) == 0 &&
            (ntPath.size() == devPrefix.size() || ntPath[devPrefix.size()] == L'\\')) {
            std::wstring dosPath;
            dosPath.reserve(2 + (ntPath.size() - devPrefix.size()));
            dosPath.append(driveSpec, 2);
            dosPath.append(ntPath.substr(devPrefix.size()));
            return dosPath;
        }
    }
    return std::wstring(ntPath);
}

std::wstring queryProcessNameViaToolhelp(DWORD pid) {
    if (pid == 0) return {};
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snap == INVALID_HANDLE_VALUE) return {};

    PROCESSENTRY32W pe{};
    pe.dwSize = sizeof(pe);
    std::wstring result;
    if (Process32FirstW(snap, &pe)) {
        do {
            if (pe.th32ProcessID == pid) {
                if (pe.szExeFile[0] != L'\0') {
                    result.assign(pe.szExeFile);
                }
                break;
            }
        } while (Process32NextW(snap, &pe));
    }
    CloseHandle(snap);
    return result;
}

}  // namespace

std::wstring WinUtils::extractProcessFileNameFromPath(std::wstring_view rawPath) {
    while (!rawPath.empty() &&
           (rawPath.back() == L'\0' || std::iswspace(rawPath.back()))) {
        rawPath.remove_suffix(1);
    }
    while (!rawPath.empty() && std::iswspace(rawPath.front())) {
        rawPath.remove_prefix(1);
    }
    if (rawPath.size() >= 2 &&
        ((rawPath.front() == L'"' && rawPath.back() == L'"') ||
         (rawPath.front() == L'\'' && rawPath.back() == L'\''))) {
        rawPath.remove_prefix(1);
        rawPath.remove_suffix(1);
        while (!rawPath.empty() && std::iswspace(rawPath.front())) {
            rawPath.remove_prefix(1);
        }
        while (!rawPath.empty() && std::iswspace(rawPath.back())) {
            rawPath.remove_suffix(1);
        }
    }
    if (rawPath.empty()) return {};

    const size_t slash = rawPath.find_last_of(L"\\/");
    if (slash != std::wstring_view::npos) {
        rawPath.remove_prefix(slash + 1);
    }
    if (rawPath.empty()) return {};
    return std::wstring(rawPath);
}

std::wstring WinUtils::queryProcessImagePathNoHandle(DWORD pid) {
    return queryProcessImagePathViaNtSystemInfo(pid);
}

std::wstring WinUtils::processNameFromPid(DWORD pid) {
    if (pid == 0) return {};

    // 1. 首选极速路径：OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION) + QueryFullProcessImageNameW
    if (std::wstring full = queryFullImageNameWithOpenProcess(pid); !full.empty()) {
        return extractProcessFileNameFromPath(full);
    }

    // 2. 免目标进程句柄回退 1：NtQuerySystemInformation(SystemProcessIdInformation = 88)
    //    绕过腾讯 ACE/TP、Riot Vanguard、EAC、BattlEye 等内核反作弊驱动对 OpenProcess 的拒绝访问拦截
    if (std::wstring ntPath = queryProcessImagePathViaNtSystemInfo(pid); !ntPath.empty()) {
        return extractProcessFileNameFromPath(ntPath);
    }

    // 3. 免目标进程句柄回退 2：Toolhelp32 系统进程快照枚举匹配 PID 的 szExeFile
    if (std::wstring snapName = queryProcessNameViaToolhelp(pid); !snapName.empty()) {
        return extractProcessFileNameFromPath(snapName);
    }

    return {};
}

std::wstring WinUtils::processPathFromPid(DWORD pid) {
    if (pid == 0) return {};

    // 1. 首选极速路径：OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION) + QueryFullProcessImageNameW
    if (std::wstring full = queryFullImageNameWithOpenProcess(pid); !full.empty()) {
        return full;
    }

    // 2. 免目标进程句柄回退：NtQuerySystemInformation(SystemProcessIdInformation = 88)
    //    返回完整 NT 设备路径（如 \Device\HarddiskVolume3\...\League of Legends.exe），并尽量映射为 DOS 盘符路径
    if (std::wstring ntPath = queryProcessImagePathViaNtSystemInfo(pid); !ntPath.empty()) {
        return convertNtDevicePathToDosPath(ntPath);
    }

    return {};
}

std::optional<std::wstring> WinUtils::getForegroundProcessName() {
    HWND hwnd = GetForegroundWindow();
    if (!hwnd) return std::nullopt;

    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    std::wstring name = processNameFromPid(pid);
    if (name.empty()) return std::nullopt;
    return name;
}

namespace {

using NtQueryInformationProcessFn = LONG(NTAPI*)(
    HANDLE ProcessHandle,
    ULONG ProcessInformationClass,
    PVOID ProcessInformation,
    ULONG ProcessInformationLength,
    PULONG ReturnLength);


}  // namespace

std::wstring WinUtils::queryProcessCommandLine(DWORD pid) {
    if (pid == 0) return {};
    static const NtQueryInformationProcessFn pNtQuery = []() -> NtQueryInformationProcessFn {
        HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
        if (!ntdll) return nullptr;
        return reinterpret_cast<NtQueryInformationProcessFn>(
            GetProcAddress(ntdll, "NtQueryInformationProcess"));
    }();
    if (!pNtQuery) return {};

    HANDLE hProcess = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!hProcess) return {};

    constexpr ULONG kProcessCommandLineInformation = 60;
    ULONG required = 0;
    LONG status = pNtQuery(hProcess, kProcessCommandLineInformation, nullptr, 0, &required);
    if (required < sizeof(NtUnicodeString) || required > 1024 * 1024) {
        CloseHandle(hProcess);
        return {};
    }

    std::vector<BYTE> buffer(required + 64, 0);
    status = pNtQuery(hProcess, kProcessCommandLineInformation,
                      buffer.data(), static_cast<ULONG>(buffer.size()), &required);
    CloseHandle(hProcess);
    if (status < 0) return {};

    const auto* us = reinterpret_cast<const NtUnicodeString*>(buffer.data());
    if (!us->Buffer || us->Length == 0) return {};
    const size_t wcharCount = us->Length / sizeof(wchar_t);
    return std::wstring(us->Buffer, wcharCount);
}

std::wstring WinUtils::extractProfileMatchHintFromArgs(const std::wstring& args) {
    if (args.empty()) return {};
    const std::wstring lower = toLower(args);
    static constexpr std::wstring_view kKeys[] = {
        L"--user-data-dir=",
        L"--profile-directory=",
        L"-profile ",
        L"-p "
    };
    for (const auto key : kKeys) {
        const size_t pos = lower.find(key);
        if (pos == std::wstring::npos) continue;
        size_t valStart = pos + key.size();
        while (valStart < args.size() && args[valStart] == L' ') ++valStart;
        if (valStart >= args.size()) continue;
        size_t valEnd = valStart;
        if (args[valStart] == L'"') {
            ++valStart;
            valEnd = args.find(L'"', valStart);
            if (valEnd == std::wstring::npos) valEnd = args.size();
        } else {
            valEnd = args.find_first_of(L" \t\r\n", valStart);
            if (valEnd == std::wstring::npos) valEnd = args.size();
        }
        if (valEnd > valStart) {
            return args.substr(valStart, valEnd - valStart);
        }
    }
    return {};
}

std::string WinUtils::getProcessNameFromWindow(HWND hwnd) {
    if (!hwnd) return {};
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    return wstringToUtf8(processNameFromPid(pid));
}

std::wstring WinUtils::getProcessPathFromWindow(HWND hwnd) {
    if (!hwnd) return {};
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    return processPathFromPid(pid);
}

namespace {

struct WinUnicodeStringView {
    USHORT Length;
    USHORT MaximumLength;
    PWSTR  Buffer;
};

std::wstring queryProcessCommandLineLimited(DWORD pid) {
    HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!hProc) return {};

    static const auto s_ntQueryInfo = []() {
        using NtQueryInfoFn = LONG(NTAPI*)(HANDLE, ULONG, PVOID, ULONG, PULONG);
        HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
        return ntdll ? reinterpret_cast<NtQueryInfoFn>(GetProcAddress(ntdll, "NtQueryInformationProcess")) : nullptr;
    }();

    std::wstring result;
    if (s_ntQueryInfo) {
        constexpr ULONG kProcessCommandLineInformation = 60;
        ULONG retLen = 0;
        s_ntQueryInfo(hProc, kProcessCommandLineInformation, nullptr, 0, &retLen);
        if (retLen >= sizeof(WinUnicodeStringView) && retLen <= 65536) {
            std::vector<std::byte> buf(retLen);
            if (s_ntQueryInfo(hProc, kProcessCommandLineInformation, buf.data(), retLen, &retLen) == 0) {
                const auto* us = reinterpret_cast<const WinUnicodeStringView*>(buf.data());
                if (us->Buffer && us->Length >= sizeof(wchar_t)) {
                    result.assign(us->Buffer, us->Length / sizeof(wchar_t));
                    std::transform(result.begin(), result.end(), result.begin(), [](wchar_t ch) {
                        return (ch >= L'A' && ch <= L'Z') ? static_cast<wchar_t>(ch - L'A' + L'a') : ch;
                    });
                }
            }
        }
    }
    CloseHandle(hProc);
    return result;
}

bool hasActiveScreenCaptureRemoteSession() {
    DWORD curSessionId = 0;
    if (!ProcessIdToSessionId(GetCurrentProcessId(), &curSessionId)) {
        return false;
    }
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snap == INVALID_HANDLE_VALUE) {
        return false;
    }
    PROCESSENTRY32W pe{};
    pe.dwSize = sizeof(pe);
    bool activeIncoming = false;
    if (Process32FirstW(snap, &pe)) {
        do {
            const bool isRustDesk = (_wcsicmp(pe.szExeFile, L"rustdesk.exe") == 0);
            const bool isSunlogin = !isRustDesk && (_wcsicmp(pe.szExeFile, L"sunloginclient.exe") == 0);
            const bool isToDesk   = !isRustDesk && !isSunlogin && (_wcsicmp(pe.szExeFile, L"todesk.exe") == 0);
            if (!isRustDesk && !isSunlogin && !isToDesk) {
                continue;
            }
            DWORD procSessionId = 0;
            if (!ProcessIdToSessionId(pe.th32ProcessID, &procSessionId) || procSessionId != curSessionId) {
                continue;
            }
            const std::wstring cmd = queryProcessCommandLineLimited(pe.th32ProcessID);
            if (cmd.empty()) continue;
            // RustDesk 被控端仅在外部远程桌面活跃连入时派生 `--cm` (Connection Manager)；
            // 本机后台待机 (--service/--server/--tray) 或主控连别人时均无 `--cm`，零误判！
            if (isRustDesk && (cmd.find(L"--cm") != std::wstring::npos)) {
                activeIncoming = true;
                break;
            }
            // 向日葵被控端活跃桌面抓屏子进程特征 (`--mod=desktop`)
            if (isSunlogin && (cmd.find(L"--mod=desktop") != std::wstring::npos)) {
                activeIncoming = true;
                break;
            }
            // ToDesk 被控端活跃桌面传输子进程特征
            if (isToDesk && (cmd.find(L"-m work") != std::wstring::npos || cmd.find(L"--desktop") != std::wstring::npos)) {
                activeIncoming = true;
                break;
            }
        } while (Process32NextW(snap, &pe));
    }
    CloseHandle(snap);
    return activeIncoming;
}

} // namespace

bool WinUtils::isRemoteDesktopSession() {
    if (GetSystemMetrics(SM_REMOTESESSION) != 0 ||
        GetSystemMetrics(SM_REMOTECONTROL) != 0) {
        return true;
    }
    return hasActiveScreenCaptureRemoteSession();
}

bool WinUtils::queryProcessElevated(HANDLE process) {
    if (!process) return false;
    HANDLE token = nullptr;
    if (!OpenProcessToken(process, TOKEN_QUERY, &token)) return false;
    TOKEN_ELEVATION elev{};
    DWORD ret = 0;
    const bool ok = GetTokenInformation(token, TokenElevation, &elev, sizeof(elev), &ret) != FALSE;
    CloseHandle(token);
    return ok && elev.TokenIsElevated != 0;
}

bool WinUtils::isCurrentProcessElevated() {
    return queryProcessElevated(GetCurrentProcess());
}

namespace {

bool isShellExplorerPid(DWORD pid) noexcept {
    if (pid == 0) return false;
    const HWND shellWnd = GetShellWindow();
    if (!shellWnd) return false;
    DWORD shellPid = 0;
    GetWindowThreadProcessId(shellWnd, &shellPid);
    return shellPid != 0 && shellPid == pid;
}

}  // namespace

WinUtils::WindowProcessQuery WinUtils::queryWindowProcessAccess(HWND hwnd) {
    WindowProcessQuery q;
    if (!hwnd || !IsWindow(hwnd)) return q;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (!pid) return q;

    // 1. 本进程自身或桌面外壳 explorer.exe：免跨进程 OpenProcess/OpenProcessToken，彻底避免触发企业 EDR 对 explorer.exe 的内存/句柄防护
    if (pid == GetCurrentProcessId()) {
        q.queryLimitedOk = true;
        q.queryInformationOk = true;
        q.tokenQueryOk = true;
        q.tokenElevated = isCurrentProcessElevated();
        return q;
    }
    if (isShellExplorerPid(pid)) {
        q.queryLimitedOk = true;
        q.queryInformationOk = true;
        q.tokenQueryOk = true;
        q.tokenElevated = false;
        return q;
    }

    // 2. 严格最小权限：Vista+ 起仅用 PROCESS_QUERY_LIMITED_INFORMATION 即可调用 OpenProcessToken(TOKEN_QUERY)，
    //    绝不再向目标进程申请高敏 PROCESS_QUERY_INFORMATION 句柄
    HANDLE limited = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    q.queryLimitedOk = limited != nullptr;
    if (limited) {
        HANDLE token = nullptr;
        if (OpenProcessToken(limited, TOKEN_QUERY, &token)) {
            q.tokenQueryOk = true;
            q.queryInformationOk = true;
            TOKEN_ELEVATION elev{};
            DWORD ret = 0;
            if (GetTokenInformation(token, TokenElevation, &elev, sizeof(elev), &ret)) {
                q.tokenElevated = elev.TokenIsElevated != 0;
            }
            CloseHandle(token);
        }
        CloseHandle(limited);
    }
    return q;
}

bool WinUtils::isWindowProcessElevated(HWND hwnd) {
    return queryWindowProcessAccess(hwnd).tokenElevated;
}

bool WinUtils::isWindowHigherIntegrity(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return false;
    // 当前进程已处于管理员提权态时，不存在普通桌面应用窗口需要触发“更高完整性提示”，零 OpenProcess 秒返
    if (isCurrentProcessElevated()) return false;
    const auto q = queryWindowProcessAccess(hwnd);
    if (!q.queryLimitedOk) return false;
    if (!q.queryInformationOk || !q.tokenQueryOk) {
        return true;
    }
    return q.tokenElevated;
}

HANDLE WinUtils::getProcessJobObject() {
    static HANDLE s_job = []() -> HANDLE {
        HANDLE job = CreateJobObjectW(nullptr, nullptr);
        if (!job) return nullptr;

        JOBOBJECT_EXTENDED_LIMIT_INFORMATION jeli{};
        jeli.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, &jeli, sizeof(jeli))) {
            CloseHandle(job);
            return nullptr;
        }
        // 将当前主进程绑定到 Job Object
        AssignProcessToJobObject(job, GetCurrentProcess());
        return job;
    }();
    return s_job;
}

bool WinUtils::assignProcessToCurrentJob(HANDLE hProcess) {
    if (!hProcess) return false;
    HANDLE job = getProcessJobObject();
    if (!job) return false;
    return AssignProcessToJobObject(job, hProcess) != FALSE;
}

HANDLE WinUtils::createLowMemoryNotification() {
    return CreateMemoryResourceNotification(LowMemoryResourceNotification);
}

bool WinUtils::isProcessElevated() {
    return isCurrentProcessElevated();
}

namespace {

LONG verifyAuthenticodeTrustStatus(const std::filesystem::path& filePath) {
    if (filePath.empty()) return TRUST_E_NOSIGNATURE;
    std::error_code ec;
    if (!std::filesystem::is_regular_file(filePath, ec) || ec) return TRUST_E_NOSIGNATURE;

    const std::wstring widePath = filePath.wstring();
    WINTRUST_FILE_INFO fileInfo{};
    fileInfo.cbStruct = sizeof(fileInfo);
    fileInfo.pcwszFilePath = widePath.c_str();

    GUID policyGuid = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    WINTRUST_DATA trustData{};
    trustData.cbStruct = sizeof(trustData);
    trustData.dwUIChoice = WTD_UI_NONE;
    trustData.fdwRevocationChecks = WTD_REVOKE_NONE;
    trustData.dwUnionChoice = WTD_CHOICE_FILE;
    trustData.pFile = &fileInfo;
    trustData.dwStateAction = WTD_STATEACTION_VERIFY;
    trustData.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;

    const LONG status = WinVerifyTrust(
        static_cast<HWND>(INVALID_HANDLE_VALUE), &policyGuid, &trustData);

    trustData.dwStateAction = WTD_STATEACTION_CLOSE;
    WinVerifyTrust(static_cast<HWND>(INVALID_HANDLE_VALUE), &policyGuid, &trustData);
    return status;
}

std::filesystem::path currentModuleExecutablePath() {
    std::wstring buf(MAX_PATH, L'\0');
    for (;;) {
        const DWORD len = GetModuleFileNameW(nullptr, buf.data(), static_cast<DWORD>(buf.size()));
        if (len == 0) return {};
        if (len < buf.size() - 1) {
            buf.resize(len);
            return std::filesystem::path(buf);
        }
        if (buf.size() >= 32768) return {};
        buf.resize(buf.size() * 2);
    }
}

struct EmbeddedAuthenticodeInspection {
    bool hasEmbeddedPkcs7 = false;
    bool pkcs7SignatureValid = false;
    bool peDigestValid = false;
    std::string signerSha256;
    std::string failReason;
};

bool resolveStrongDigestAlgorithm(
    const char* oid,
    const wchar_t*& outCngAlg,
    DWORD& outDigestBytes) noexcept {
    if (!oid) return false;
    if (std::strcmp(oid, szOID_NIST_sha256) == 0) {
        outCngAlg = BCRYPT_SHA256_ALGORITHM;
        outDigestBytes = 32;
        return true;
    }
    if (std::strcmp(oid, szOID_NIST_sha384) == 0) {
        outCngAlg = BCRYPT_SHA384_ALGORITHM;
        outDigestBytes = 48;
        return true;
    }
    if (std::strcmp(oid, szOID_NIST_sha512) == 0) {
        outCngAlg = BCRYPT_SHA512_ALGORITHM;
        outDigestBytes = 64;
        return true;
    }
    return false;
}

bool constantTimeBytesEqual(const BYTE* a, const BYTE* b, size_t len) noexcept {
    if (!a || !b || len == 0) return false;
    BYTE diff = 0;
    for (size_t i = 0; i < len; ++i) {
        diff |= static_cast<BYTE>(a[i] ^ b[i]);
    }
    return diff == 0;
}

bool constantTimeAsciiEqual(std::string_view a, std::string_view b) noexcept {
    if (a.size() != b.size() || a.empty()) return false;
    unsigned char diff = 0;
    for (size_t i = 0; i < a.size(); ++i) {
        diff |= static_cast<unsigned char>(a[i]) ^ static_cast<unsigned char>(b[i]);
    }
    return diff == 0;
}

std::string thumbPrefix8(std::string_view fullHex) {
    if (fullHex.empty()) return {};
    return std::string(fullHex.substr(0, (std::min)(fullHex.size(), static_cast<size_t>(8))));
}

std::string describeRejectedTrustStatus(std::string_view rolePrefix, LONG status) {
    const char* detail = "trust_status_rejected";
    switch (status) {
        case TRUST_E_BAD_DIGEST:           detail = "bad_digest"; break;
        case TRUST_E_NOSIGNATURE:          detail = "no_signature"; break;
        case TRUST_E_SUBJECT_FORM_UNKNOWN: detail = "subject_form_unknown"; break;
        case TRUST_E_EXPLICIT_DISTRUST:    detail = "explicit_distrust"; break;
        case CERT_E_EXPIRED:               detail = "cert_expired"; break;
        case CERT_E_REVOKED:               detail = "cert_revoked"; break;
        default:                           break;
    }
    std::string out(rolePrefix);
    out.append(detail);
    return out;
}

std::string extractCertSha256Hex(PCCERT_CONTEXT cert) {
    if (!cert) return {};
    BYTE sha256Bytes[32]{};
    DWORD sha256Len = sizeof(sha256Bytes);
    if (!CertGetCertificateContextProperty(
            cert, CERT_SHA256_HASH_PROP_ID, sha256Bytes, &sha256Len) ||
        sha256Len != 32) {
        return {};
    }
    static constexpr char kHex[] = "0123456789abcdef";
    std::string hex;
    hex.reserve(64);
    for (DWORD i = 0; i < sha256Len; ++i) {
        hex.push_back(kHex[(sha256Bytes[i] >> 4) & 0x0F]);
        hex.push_back(kHex[sha256Bytes[i] & 0x0F]);
    }
    return hex;
}

EmbeddedAuthenticodeInspection inspectEmbeddedAuthenticode(
    const std::filesystem::path& filePath,
    bool verifyPeDigest) {
    EmbeddedAuthenticodeInspection out{};
    if (filePath.empty()) {
        out.failReason = "empty_path";
        return out;
    }
    std::error_code ec;
    if (!std::filesystem::is_regular_file(filePath, ec) || ec) {
        out.failReason = "file_missing";
        return out;
    }

    const std::wstring widePath = filePath.wstring();
    DWORD encoding = 0;
    DWORD contentType = 0;
    DWORD formatType = 0;
    HCERTSTORE hStore = nullptr;
    HCRYPTMSG hMsg = nullptr;

    if (!CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            widePath.c_str(),
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            &encoding,
            &contentType,
            &formatType,
            &hStore,
            &hMsg,
            nullptr)) {
        out.failReason = "no_embedded_pkcs7";
        return out;
    }

    out.hasEmbeddedPkcs7 = true;

    struct CryptoHandleGuard {
        HCERTSTORE store = nullptr;
        HCRYPTMSG msg = nullptr;
        PCCERT_CONTEXT cert = nullptr;
        ~CryptoHandleGuard() {
            if (cert) CertFreeCertificateContext(cert);
            if (msg) CryptMsgClose(msg);
            if (store) CertCloseStore(store, 0);
        }
    } guard{hStore, hMsg, nullptr};

    DWORD signerInfoSize = 0;
    if (!CryptMsgGetParam(hMsg, CMSG_SIGNER_INFO_PARAM, 0, nullptr, &signerInfoSize) ||
        signerInfoSize < sizeof(CMSG_SIGNER_INFO) ||
        signerInfoSize > 1024u * 1024u) {
        out.failReason = "signer_info_missing";
        return out;
    }
    std::vector<BYTE> signerInfoBuf(signerInfoSize);
    if (!CryptMsgGetParam(hMsg, CMSG_SIGNER_INFO_PARAM, 0, signerInfoBuf.data(), &signerInfoSize)) {
        out.failReason = "signer_info_read_failed";
        return out;
    }
    auto* signerInfo = reinterpret_cast<PCMSG_SIGNER_INFO>(signerInfoBuf.data());

    CERT_INFO certInfo{};
    certInfo.Issuer = signerInfo->Issuer;
    certInfo.SerialNumber = signerInfo->SerialNumber;
    guard.cert = CertFindCertificateInStore(
        hStore,
        X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
        0,
        CERT_FIND_SUBJECT_CERT,
        &certInfo,
        nullptr);
    if (!guard.cert || !guard.cert->pCertInfo) {
        out.failReason = "signer_cert_not_found";
        return out;
    }

    // 先提取叶证书 SHA-256 指纹供诊断日志使用（非验签通过绝不对外放行）
    out.signerSha256 = extractCertSha256Hex(guard.cert);
    if (out.signerSha256.size() != 64) {
        out.failReason = "signer_thumbprint_failed";
        return out;
    }

    // 验证 PKCS#7 签名确实由该叶证书私钥签发且 signed attributes / content digest 未被篡改
    if (!CryptMsgControl(hMsg, 0, CMSG_CTRL_VERIFY_SIGNATURE, guard.cert->pCertInfo)) {
        out.failReason = "pkcs7_sig_invalid";
        return out;
    }
    out.pkcs7SignatureValid = true;

    if (!verifyPeDigest) {
        return out;
    }

    // 强制校验 SignerInfo 摘要算法为强哈希（SHA-256 / SHA-384 / SHA-512），拒绝 MD2/MD4/MD5/SHA-1 降级
    const wchar_t* unusedSignerAlg = nullptr;
    DWORD unusedSignerBytes = 0;
    if (!resolveStrongDigestAlgorithm(
            signerInfo->HashAlgorithm.pszObjId, unusedSignerAlg, unusedSignerBytes)) {
        out.failReason = "weak_signer_digest_alg";
        return out;
    }
    (void)unusedSignerAlg;
    (void)unusedSignerBytes;

    // 校验 PKCS#7 内部载荷类型必须为 SPC_INDIRECT_DATA_OBJID ("1.3.6.1.4.1.311.2.1.4")
    DWORD innerTypeSize = 0;
    if (!CryptMsgGetParam(hMsg, CMSG_INNER_CONTENT_TYPE_PARAM, 0, nullptr, &innerTypeSize) ||
        innerTypeSize == 0 || innerTypeSize > 256u) {
        out.failReason = "inner_content_type_missing";
        return out;
    }
    std::vector<char> innerTypeBuf(innerTypeSize + 1, '\0');
    if (!CryptMsgGetParam(hMsg, CMSG_INNER_CONTENT_TYPE_PARAM, 0,
                          reinterpret_cast<BYTE*>(innerTypeBuf.data()), &innerTypeSize)) {
        out.failReason = "inner_content_type_read_failed";
        return out;
    }
    innerTypeBuf[innerTypeSize] = '\0';
    if (std::strcmp(innerTypeBuf.data(), SPC_INDIRECT_DATA_OBJID) != 0) {
        out.failReason = "unexpected_inner_oid";
        return out;
    }

    // 读取并解码 SPC_INDIRECT_DATA_CONTENT，提取签名内声明的 PE Authenticode 摘要
    DWORD contentSize = 0;
    if (!CryptMsgGetParam(hMsg, CMSG_CONTENT_PARAM, 0, nullptr, &contentSize) ||
        contentSize == 0 || contentSize > 1024u * 1024u) {
        out.failReason = "spc_content_missing";
        return out;
    }
    std::vector<BYTE> contentBuf(contentSize);
    if (!CryptMsgGetParam(hMsg, CMSG_CONTENT_PARAM, 0, contentBuf.data(), &contentSize)) {
        out.failReason = "spc_content_read_failed";
        return out;
    }

    PSPC_INDIRECT_DATA_CONTENT indirectData = nullptr;
    DWORD decodedSize = 0;
    if (!CryptDecodeObjectEx(
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            SPC_INDIRECT_DATA_CONTENT_STRUCT,
            contentBuf.data(),
            contentSize,
            CRYPT_DECODE_ALLOC_FLAG,
            nullptr,
            &indirectData,
            &decodedSize) ||
        !indirectData) {
        out.failReason = "spc_decode_failed";
        return out;
    }
    struct LocalFreeGuard {
        HLOCAL ptr = nullptr;
        ~LocalFreeGuard() {
            if (ptr) LocalFree(ptr);
        }
    } spcGuard{indirectData};

    if (!indirectData->Data.pszObjId ||
        std::strcmp(indirectData->Data.pszObjId, SPC_PE_IMAGE_DATA_OBJID) != 0) {
        out.failReason = "non_pe_indirect_data";
        return out;
    }

    const wchar_t* cngHashAlg = nullptr;
    DWORD expectedDigestBytes = 0;
    if (!resolveStrongDigestAlgorithm(
            indirectData->DigestAlgorithm.pszObjId, cngHashAlg, expectedDigestBytes)) {
        out.failReason = "unsupported_digest_alg";
        return out;
    }
    if (!indirectData->Digest.pbData || indirectData->Digest.cbData != expectedDigestBytes) {
        out.failReason = "spc_digest_length_invalid";
        return out;
    }

    // 通过 Windows PE SIP (CryptCATAdminCalcHashFromFileHandle2) 独立计算 PE 真实内容摘要，
    // 彻底封堵 WinVerifyTrust 在 TRUST_E_SUBJECT_NOT_TRUSTED 等策略下早退跳过摘要校验的篡改绕过面
    HCATADMIN hCatAdmin = nullptr;
    if (!CryptCATAdminAcquireContext2(&hCatAdmin, nullptr, cngHashAlg, nullptr, 0) || !hCatAdmin) {
        out.failReason = "cat_admin_acquire_failed";
        return out;
    }
    struct CatAdminGuard {
        HCATADMIN handle = nullptr;
        ~CatAdminGuard() {
            if (handle) CryptCATAdminReleaseContext(handle, 0);
        }
    } catGuard{hCatAdmin};

    HANDLE hFile = CreateFileW(
        widePath.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        out.failReason = "file_open_failed";
        return out;
    }
    struct FileHandleGuard {
        HANDLE handle = INVALID_HANDLE_VALUE;
        ~FileHandleGuard() {
            if (handle != INVALID_HANDLE_VALUE) CloseHandle(handle);
        }
    } fileGuard{hFile};

    DWORD calcHashLen = expectedDigestBytes;
    std::vector<BYTE> calcHash(expectedDigestBytes, 0);
    if (!CryptCATAdminCalcHashFromFileHandle2(hCatAdmin, hFile, &calcHashLen, calcHash.data(), 0)) {
        const DWORD err = GetLastError();
        if (err == ERROR_INSUFFICIENT_BUFFER && calcHashLen > 0 && calcHashLen <= 128u) {
            LARGE_INTEGER zeroOffset{};
            SetFilePointerEx(hFile, zeroOffset, nullptr, FILE_BEGIN);
            calcHash.assign(calcHashLen, 0);
            if (!CryptCATAdminCalcHashFromFileHandle2(hCatAdmin, hFile, &calcHashLen, calcHash.data(), 0)) {
                out.failReason = "pe_hash_calc_failed";
                return out;
            }
        } else {
            out.failReason = "pe_hash_calc_failed";
            return out;
        }
    }

    if (calcHashLen != indirectData->Digest.cbData ||
        !constantTimeBytesEqual(calcHash.data(), indirectData->Digest.pbData, calcHashLen)) {
        out.failReason = "pe_digest_mismatch";
        return out;
    }

    out.peDigestValid = true;
    return out;
}

}  // namespace

bool WinUtils::hasValidAuthenticodeSignature(const std::filesystem::path& filePath) {
    return verifyAuthenticodeTrustStatus(filePath) == ERROR_SUCCESS;
}

bool WinUtils::isUntrustedRootOnlyTrustStatus(long trustStatus) {
    return trustStatus == CERT_E_UNTRUSTEDROOT ||
           trustStatus == CERT_E_CHAINING ||
           trustStatus == CERT_E_UNTRUSTEDTESTROOT ||
           trustStatus == TRUST_E_SUBJECT_NOT_TRUSTED;
}

bool WinUtils::verifyAuthenticodeFileDigest(const std::filesystem::path& filePath) {
    const auto inspected = inspectEmbeddedAuthenticode(filePath, /*verifyPeDigest=*/true);
    return inspected.hasEmbeddedPkcs7 && inspected.pkcs7SignatureValid && inspected.peDigestValid;
}

std::string WinUtils::getAuthenticodeSignerSha256(const std::filesystem::path& filePath) {
    const auto inspected = inspectEmbeddedAuthenticode(filePath, /*verifyPeDigest=*/true);
    if (!inspected.pkcs7SignatureValid || !inspected.peDigestValid ||
        inspected.signerSha256.size() != 64) {
        return {};
    }
    return inspected.signerSha256;
}

WinUtils::AuthenticodeVerifyDiagnostics WinUtils::verifyTrustedOrMatchingAuthenticodeSignature(
    const std::filesystem::path& filePath,
    const std::filesystem::path& referenceHostPath) {
    AuthenticodeVerifyDiagnostics diag{};
    const LONG targetStatus = verifyAuthenticodeTrustStatus(filePath);
    diag.targetStatus = targetStatus;

    if (targetStatus == ERROR_SUCCESS) {
        // 系统受信任 CA 已完成完整信任链与 PE 摘要验真（含未来 SignPath 公信签与 Catalog 签名系统二进制）
        const auto targetInfo = inspectEmbeddedAuthenticode(filePath, /*verifyPeDigest=*/false);
        diag.targetThumbPrefix = thumbPrefix8(targetInfo.signerSha256);
        diag.ok = true;
        diag.reason = "trusted_ca";
        return diag;
    }

    // 严格仅当 WinVerifyTrust 属于「根证书/主题未被系统信任」白名单时才允许进入同源签名与 PE 摘要独立复核；
    // 任何篡改 (TRUST_E_BAD_DIGEST)、未签名、过期、吊销或显式拉黑一律直接拒绝。
    if (!isUntrustedRootOnlyTrustStatus(targetStatus)) {
        const auto targetInfo = inspectEmbeddedAuthenticode(filePath, /*verifyPeDigest=*/false);
        diag.targetThumbPrefix = thumbPrefix8(targetInfo.signerSha256);
        diag.reason = describeRejectedTrustStatus("target_", targetStatus);
        return diag;
    }

    // 核心双保险：在同源验签路径下，独立校验目标 PE 的 PKCS#7 签名与 SPC_INDIRECT_DATA_CONTENT 真实内容摘要 100% 字节级一致
    const auto targetInfo = inspectEmbeddedAuthenticode(filePath, /*verifyPeDigest=*/true);
    diag.targetThumbPrefix = thumbPrefix8(targetInfo.signerSha256);
    if (!targetInfo.pkcs7SignatureValid || !targetInfo.peDigestValid ||
        targetInfo.signerSha256.size() != 64) {
        diag.reason = "target_" + (targetInfo.failReason.empty() ? std::string("signature_invalid") : targetInfo.failReason);
        return diag;
    }

    const std::filesystem::path hostPath =
        referenceHostPath.empty() ? currentModuleExecutablePath() : referenceHostPath;
    if (hostPath.empty()) {
        diag.reason = "host_path_empty";
        return diag;
    }

    const LONG hostStatus = verifyAuthenticodeTrustStatus(hostPath);
    diag.hostStatus = hostStatus;

    // 防降级红线：若当前运行宿主已具备系统受信任 CA 签名（如未来 SignPath 公信签），
    // 则绝不允许降级接受任何不受系统根 CA 信任的安装包！
    if (hostStatus == ERROR_SUCCESS) {
        const auto hostInfo = inspectEmbeddedAuthenticode(hostPath, /*verifyPeDigest=*/false);
        diag.hostThumbPrefix = thumbPrefix8(hostInfo.signerSha256);
        diag.reason = "host_trusted_downgrade_blocked";
        return diag;
    }
    if (!isUntrustedRootOnlyTrustStatus(hostStatus)) {
        const auto hostInfo = inspectEmbeddedAuthenticode(hostPath, /*verifyPeDigest=*/false);
        diag.hostThumbPrefix = thumbPrefix8(hostInfo.signerSha256);
        diag.reason = describeRejectedTrustStatus("host_", hostStatus);
        return diag;
    }

    const auto hostInfo = inspectEmbeddedAuthenticode(hostPath, /*verifyPeDigest=*/true);
    diag.hostThumbPrefix = thumbPrefix8(hostInfo.signerSha256);
    if (!hostInfo.pkcs7SignatureValid || !hostInfo.peDigestValid ||
        hostInfo.signerSha256.size() != 64) {
        diag.reason = "host_" + (hostInfo.failReason.empty() ? std::string("signature_invalid") : hostInfo.failReason);
        return diag;
    }

    if (!constantTimeAsciiEqual(targetInfo.signerSha256, hostInfo.signerSha256)) {
        diag.reason = "signer_mismatch";
        return diag;
    }

    diag.ok = true;
    diag.reason = "matched_host_signer";
    return diag;
}

WinUtils::AuthenticodePolicyInspection WinUtils::inspectAuthenticodeForUpdatePolicy(
    const std::filesystem::path& filePath,
    const std::filesystem::path& referenceHostPath) {
    AuthenticodePolicyInspection out{};

    // 1. 探测当前运行宿主（或指定参考宿主）Authenticode 信任等级
    const std::filesystem::path hostPath =
        referenceHostPath.empty() ? currentModuleExecutablePath() : referenceHostPath;
    std::string hostSignerSha256;
    if (!hostPath.empty()) {
        const LONG hostStatus = verifyAuthenticodeTrustStatus(hostPath);
        out.hostStatus = hostStatus;
        if (hostStatus == ERROR_SUCCESS) {
            out.hostTier = 2;  // PublicCaTrusted
            const auto hostInfo = inspectEmbeddedAuthenticode(hostPath, /*verifyPeDigest=*/false);
            out.hostThumbPrefix = thumbPrefix8(hostInfo.signerSha256);
        } else if (isUntrustedRootOnlyTrustStatus(hostStatus)) {
            const auto hostInfo = inspectEmbeddedAuthenticode(hostPath, /*verifyPeDigest=*/true);
            out.hostThumbPrefix = thumbPrefix8(hostInfo.signerSha256);
            if (hostInfo.pkcs7SignatureValid && hostInfo.peDigestValid && hostInfo.signerSha256.size() == 64) {
                out.hostTier = 1;  // SelfSigned
                hostSignerSha256 = hostInfo.signerSha256;
            }
        }
    }

    // 2. 探测目标 .exe 文件 Authenticode 状态
    const LONG targetStatus = verifyAuthenticodeTrustStatus(filePath);
    out.targetStatus = targetStatus;
    if (targetStatus == ERROR_SUCCESS) {
        const auto targetInfo = inspectEmbeddedAuthenticode(filePath, /*verifyPeDigest=*/false);
        out.targetThumbPrefix = thumbPrefix8(targetInfo.signerSha256);
        out.targetState = 4;  // PublicCaTrusted
        out.reason = "trusted_ca";
        return out;
    }

    if (static_cast<DWORD>(targetStatus) == static_cast<DWORD>(TRUST_E_NOSIGNATURE)) {
        out.targetState = 1;  // Unsigned
        out.reason = "target_no_signature";
        return out;
    }

    if (!isUntrustedRootOnlyTrustStatus(targetStatus)) {
        const auto targetInfo = inspectEmbeddedAuthenticode(filePath, /*verifyPeDigest=*/false);
        out.targetThumbPrefix = thumbPrefix8(targetInfo.signerSha256);
        out.targetState = 5;  // TamperedOrInvalid (BAD_DIGEST / REVOKED / EXPIRED / EXPLICIT_DISTRUST)
        out.reason = describeRejectedTrustStatus("target_", targetStatus);
        return out;
    }

    // 根证书未被系统信任：独立复核 PKCS#7 与 PE 内容摘要完整性
    const auto targetInfo = inspectEmbeddedAuthenticode(filePath, /*verifyPeDigest=*/true);
    out.targetThumbPrefix = thumbPrefix8(targetInfo.signerSha256);
    if (!targetInfo.pkcs7SignatureValid || !targetInfo.peDigestValid ||
        targetInfo.signerSha256.size() != 64) {
        out.targetState = 5;  // TamperedOrInvalid
        out.reason = "target_" + (targetInfo.failReason.empty() ? std::string("signature_invalid") : targetInfo.failReason);
        return out;
    }

    if (out.hostTier == 1 && !hostSignerSha256.empty() &&
        constantTimeAsciiEqual(targetInfo.signerSha256, hostSignerSha256)) {
        out.targetState = 2;  // SelfSignedMatchedHost
        out.reason = "matched_host_signer";
        return out;
    }

    out.targetState = 3;  // SelfSignedMismatch
    out.reason = (out.hostTier == 2)
        ? "host_trusted_downgrade_blocked"
        : ((out.hostTier == 0) ? "host_no_signature" : "signer_mismatch");
    return out;
}

bool WinUtils::hasTrustedOrMatchingAuthenticodeSignature(
    const std::filesystem::path& filePath,
    const std::filesystem::path& referenceHostPath) {
    return verifyTrustedOrMatchingAuthenticodeSignature(filePath, referenceHostPath).ok;
}

}  // namespace tools3000::core
