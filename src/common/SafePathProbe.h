#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SafePathProbe.h — Tools3000 统一存储路径安全探测底座（纯头文件 SSOT）
//
// 核心职责:
//   1. 零 I/O 路径拓扑分类（UNC / WSL / 映射盘 / 本地盘）与 15s TTL 驱动器类型缓存；
//   2. OneDrive / iCloud / SharePoint 云占位文件零水合硬守卫单一事实源 (SSOT)；
//   3. UAC 提权态网络映射盘 (Z: -> \\host\share) 只读注册表透明回退解析；
//   4. SMB / WebDAV / WSL 网络路径有界超时异步探测（CancelSynchronousIo）与按主机/共享
//      分桶的 30s 冷却熔断器（NetworkPathCircuitBreaker），杜绝离线 NAS 拖死 UI；
//   5. 内建开发机混沌慢路径仿真钩子（TOOLS3000_SIMULATE_SLOW_PATH）。
//
// 零反向依赖：位于 src/common/，仅依赖标准 C++ 与 Win32 基础头，可被 Core / Plugin /
// Service / Tests 直接 #include，彻底杜绝跨 DLL LNK2019。原生兼容 x64 与 ARM64。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_COMMON_SAFEPATHPROBE_H
#define TOOLS3000_COMMON_SAFEPATHPROBE_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cwctype>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <vector>

namespace tools3000::common::safe_path {

// ── 1. 介质分类与云占位符单一事实源常量 ──────────────────────────────────────

enum class PathMediaClass : uint8_t {
    LocalFixed = 0,
    RamDisk,
    Removable,
    CdRom,
    NetworkUnc,
    NetworkMapped,
    Wsl,
    Unknown,
};

enum class CircuitState : uint8_t {
    Closed = 0,
    Open = 1,
    HalfOpen = 2,
};

enum class ProbeStatus : uint8_t {
    Ok = 0,
    NotFound,
    CloudPlaceholderBlocked,
    NetworkTimeout,
    CircuitOpen,
    AccessDenied,
    Error,
};

/// Windows 10/11 云按需占位文件属性掩码单一事实源（OneDrive / iCloud / SharePoint / Cloud Files）
inline constexpr DWORD kCloudPlaceholderAttrMask =
    0x00001000u /* FILE_ATTRIBUTE_OFFLINE */ |
    0x00040000u /* FILE_ATTRIBUTE_RECALL_ON_OPEN */ |
    0x00400000u /* FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS */;

inline constexpr uint64_t kDriveTypeCacheTtlMs = 15000u;
inline constexpr uint64_t kUnknownDriveTypeCacheTtlMs = 2000u;
inline constexpr uint64_t kMappedDriveRegCacheTtlMs = 30000u;
inline constexpr uint32_t kDefaultNetworkProbeTimeoutMs = 300u;
inline constexpr uint64_t kDefaultCircuitCooldownMs = 30000u;
inline constexpr int kMaxInFlightAsyncProbes = 8;

[[nodiscard]] inline constexpr bool isCloudPlaceholderAttributes(DWORD attrs) noexcept {
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & kCloudPlaceholderAttrMask) != 0u;
}

[[nodiscard]] inline constexpr bool isSafeToReadFileContentAttributes(DWORD attrs) noexcept {
    return attrs != INVALID_FILE_ATTRIBUTES &&
           (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0u &&
           (attrs & kCloudPlaceholderAttrMask) == 0u;
}

[[nodiscard]] inline constexpr bool isNetworkOrRemoteMedia(PathMediaClass media) noexcept {
    return media == PathMediaClass::NetworkUnc ||
           media == PathMediaClass::NetworkMapped ||
           media == PathMediaClass::Wsl;
}

[[nodiscard]] inline constexpr bool isNetworkOfflineWin32Error(DWORD err) noexcept {
    return err == ERROR_BAD_NETPATH ||
           err == ERROR_NETNAME_DELETED ||
           err == ERROR_NETWORK_UNREACHABLE ||
           err == ERROR_UNEXP_NET_ERR ||
           err == ERROR_SEM_TIMEOUT ||
           err == WAIT_TIMEOUT ||
           err == ERROR_HOST_UNREACHABLE ||
           err == ERROR_BAD_NET_NAME ||
           err == ERROR_DEV_NOT_EXIST ||
           err == ERROR_REM_NOT_LIST ||
           err == ERROR_NETWORK_BUSY ||
           err == ERROR_NO_NET_OR_BAD_PATH ||
           err == ERROR_CONNECTION_UNAVAIL ||
           err == ERROR_OPERATION_ABORTED;
}

inline uint64_t defaultMonotonicClockMs() noexcept {
    return static_cast<uint64_t>(GetTickCount64());
}

namespace detail {

[[nodiscard]] inline constexpr bool isPathSep(wchar_t ch) noexcept {
    return ch == L'\\' || ch == L'/';
}

[[nodiscard]] inline constexpr bool isAsciiAlpha(wchar_t ch) noexcept {
    return (ch >= L'A' && ch <= L'Z') || (ch >= L'a' && ch <= L'z');
}

[[nodiscard]] inline constexpr wchar_t toLowerAsciiW(wchar_t ch) noexcept {
    return (ch >= L'A' && ch <= L'Z') ? static_cast<wchar_t>(ch - L'A' + L'a') : ch;
}

[[nodiscard]] inline constexpr wchar_t toUpperAsciiW(wchar_t ch) noexcept {
    return (ch >= L'a' && ch <= L'z') ? static_cast<wchar_t>(ch - L'a' + L'A') : ch;
}

[[nodiscard]] inline bool equalsIgnoreAsciiCaseW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (toLowerAsciiW(a[i]) != toLowerAsciiW(b[i])) return false;
    }
    return true;
}

/// 若路径为 \\?\UNC\...（兼容 / 与大小写），返回 host 起始偏移 8；若为普通 \\host... 返回 2；否则返回 npos
[[nodiscard]] inline size_t findUncHostOffset(std::wstring_view path) noexcept {
    if (path.size() < 3 || !isPathSep(path[0]) || !isPathSep(path[1])) {
        return std::wstring_view::npos;
    }
    if (path[2] == L'.') {
        return std::wstring_view::npos; // \\.\ 设备路径
    }
    if (path[2] == L'?') {
        if (path.size() >= 9 && isPathSep(path[3]) &&
            equalsIgnoreAsciiCaseW(path.substr(4, 3), L"UNC") &&
            isPathSep(path[7]) && !isPathSep(path[8])) {
            return 8;
        }
        return std::wstring_view::npos; // \\?\C:\... 本地扩展长路径或非法前缀
    }
    if (isPathSep(path[2])) {
        return std::wstring_view::npos;
    }
    return 2;
}

inline std::wstring toLowerNormalizedWinPath(std::wstring_view raw) {
    // 去掉 \\?\ 本地盘符前缀以便与常规配置前缀一致匹配
    if (raw.size() >= 6 && isPathSep(raw[0]) && isPathSep(raw[1]) &&
        raw[2] == L'?' && isPathSep(raw[3]) &&
        isAsciiAlpha(raw[4]) && raw[5] == L':') {
        raw.remove_prefix(4);
    }
    std::wstring out;
    out.reserve(raw.size());
    for (wchar_t ch : raw) {
        const wchar_t norm = (ch == L'/') ? L'\\' : static_cast<wchar_t>(std::towlower(ch));
        out.push_back(norm);
    }
    while (out.size() > 3 && out.back() == L'\\') {
        out.pop_back();
    }
    return out;
}

inline bool isPathPrefixMatchLower(std::wstring_view normPathLower, std::wstring_view normPrefixLower) noexcept {
    if (normPrefixLower.empty() || normPathLower.size() < normPrefixLower.size()) {
        return false;
    }
    if (normPathLower.compare(0, normPrefixLower.size(), normPrefixLower) != 0) {
        return false;
    }
    if (normPathLower.size() == normPrefixLower.size()) {
        return true;
    }
    return normPrefixLower.back() == L'\\' || normPathLower[normPrefixLower.size()] == L'\\';
}

inline void cancelThreadSyncIoBestEffort(HANDLE threadHandle) noexcept {
    if (!threadHandle) return;
    using CancelSyncIoFn = BOOL(WINAPI*)(HANDLE);
    static const CancelSyncIoFn s_cancelFn = []() noexcept -> CancelSyncIoFn {
        HMODULE hKernel = GetModuleHandleW(L"kernel32.dll");
        if (!hKernel) return nullptr;
        return reinterpret_cast<CancelSyncIoFn>(GetProcAddress(hKernel, "CancelSynchronousIo"));
    }();
    if (s_cancelFn) {
        (void)s_cancelFn(threadHandle);
    }
}

struct DriveTypeCacheSlot {
    UINT driveType = DRIVE_UNKNOWN;
    uint64_t updatedAtMs = 0;
    bool valid = false;
};

struct DriveTypeCacheStore {
    std::mutex mutex;
    std::array<DriveTypeCacheSlot, 26> slots{};
};

inline DriveTypeCacheStore& driveTypeCacheStore() {
    static DriveTypeCacheStore s_store;
    return s_store;
}

struct MappedDriveRegCacheSlot {
    std::wstring remoteUnc;
    uint64_t updatedAtMs = 0;
    bool valid = false;
};

struct MappedDriveRegCacheStore {
    std::mutex mutex;
    std::array<MappedDriveRegCacheSlot, 26> slots{};
};

inline MappedDriveRegCacheStore& mappedDriveRegCacheStore() {
    static MappedDriveRegCacheStore s_store;
    return s_store;
}

struct SimulatedSlowPathRule {
    std::wstring prefixLower;
    uint32_t delayMs = 1000u;
};

inline std::wstring trimWhitespaceW(std::wstring_view sv) {
    size_t start = 0;
    while (start < sv.size() && (sv[start] == L' ' || sv[start] == L'\t' || sv[start] == L'\r' || sv[start] == L'\n')) {
        ++start;
    }
    size_t end = sv.size();
    while (end > start && (sv[end - 1] == L' ' || sv[end - 1] == L'\t' || sv[end - 1] == L'\r' || sv[end - 1] == L'\n')) {
        --end;
    }
    return std::wstring(sv.substr(start, end - start));
}

inline std::vector<SimulatedSlowPathRule> parseSimulatedSlowPathSpec(std::wstring_view spec) {
    std::vector<SimulatedSlowPathRule> rules;
    if (spec.empty()) return rules;

    size_t pos = 0;
    while (pos <= spec.size()) {
        const size_t semi = spec.find(L';', pos);
        const std::wstring_view token = (semi == std::wstring_view::npos)
            ? spec.substr(pos)
            : spec.substr(pos, semi - pos);
        if (!token.empty()) {
            const size_t pipe = token.rfind(L'|');
            std::wstring_view prefixRaw = token;
            uint32_t delayMs = 1000u;
            if (pipe != std::wstring_view::npos) {
                prefixRaw = token.substr(0, pipe);
                const std::wstring delayStr = trimWhitespaceW(token.substr(pipe + 1));
                if (!delayStr.empty()) {
                    uint64_t parsed = 0;
                    bool allDigits = true;
                    for (wchar_t ch : delayStr) {
                        if (ch < L'0' || ch > L'9') {
                            allDigits = false;
                            break;
                        }
                        parsed = parsed * 10u + static_cast<uint64_t>(ch - L'0');
                        if (parsed > 60000u) {
                            parsed = 60000u;
                            break;
                        }
                    }
                    if (allDigits && parsed > 0u) {
                        delayMs = static_cast<uint32_t>(parsed);
                    }
                }
            }
            const std::wstring trimmedPrefix = trimWhitespaceW(prefixRaw);
            const std::wstring normLower = toLowerNormalizedWinPath(trimmedPrefix);
            if (!normLower.empty()) {
                rules.push_back(SimulatedSlowPathRule{normLower, delayMs});
            }
        }
        if (semi == std::wstring_view::npos) break;
        pos = semi + 1;
    }
    return rules;
}

struct EnvSlowPathStore {
    std::atomic<bool> initialized{false};
    std::atomic<bool> hasRules{false};
    std::mutex mutex;
    std::vector<SimulatedSlowPathRule> rules;

    void loadFromEnvLocked() {
        rules.clear();
        const DWORD needed = GetEnvironmentVariableW(L"TOOLS3000_SIMULATE_SLOW_PATH", nullptr, 0);
        if (needed > 1 && needed <= 32768) {
            std::wstring buf(needed, L'\0');
            const DWORD copied = GetEnvironmentVariableW(L"TOOLS3000_SIMULATE_SLOW_PATH", buf.data(), needed);
            if (copied > 0 && copied < needed) {
                buf.resize(copied);
                rules = parseSimulatedSlowPathSpec(buf);
            }
        }
        hasRules.store(!rules.empty(), std::memory_order_release);
        initialized.store(true, std::memory_order_release);
    }

    void ensureInitialized() {
        if (initialized.load(std::memory_order_acquire)) return;
        std::lock_guard<std::mutex> lock(mutex);
        if (!initialized.load(std::memory_order_relaxed)) {
            loadFromEnvLocked();
        }
    }
};

inline EnvSlowPathStore& envSlowPathStore() {
    static EnvSlowPathStore s_store;
    return s_store;
}

inline std::atomic<int>& inFlightAsyncProbesCounter() noexcept {
    static std::atomic<int> s_inFlight{0};
    return s_inFlight;
}

} // namespace detail

// ── 2. 纯函数路径拓扑解析与介质分类 ───────────────────────────────────────────

[[nodiscard]] inline bool isUncPath(std::wstring_view path) noexcept {
    return detail::findUncHostOffset(path) != std::wstring_view::npos;
}

[[nodiscard]] inline bool isWslPath(std::wstring_view path) noexcept {
    const size_t hostOff = detail::findUncHostOffset(path);
    if (hostOff == std::wstring_view::npos) {
        return false;
    }
    size_t hostEnd = hostOff;
    while (hostEnd < path.size() && !detail::isPathSep(path[hostEnd])) {
        ++hostEnd;
    }
    const std::wstring_view host = path.substr(hostOff, hostEnd - hostOff);
    return detail::equalsIgnoreAsciiCaseW(host, L"wsl$") ||
           detail::equalsIgnoreAsciiCaseW(host, L"wsl.localhost");
}

[[nodiscard]] inline bool hasValidUncShareSyntax(std::wstring_view path) noexcept {
    const size_t hostOff = detail::findUncHostOffset(path);
    if (hostOff == std::wstring_view::npos) {
        return false;
    }
    size_t hostEnd = hostOff;
    while (hostEnd < path.size() && !detail::isPathSep(path[hostEnd])) {
        ++hostEnd;
    }
    if (hostEnd == hostOff || hostEnd + 1 >= path.size()) {
        return false;
    }
    return !detail::isPathSep(path[hostEnd + 1]);
}

[[nodiscard]] inline wchar_t extractDriveLetter(std::wstring_view path) noexcept {
    size_t off = 0;
    if (path.size() >= 6 && detail::isPathSep(path[0]) && detail::isPathSep(path[1]) &&
        path[2] == L'?' && detail::isPathSep(path[3])) {
        off = 4;
    }
    if (path.size() < off + 2) {
        return L'\0';
    }
    if (!detail::isAsciiAlpha(path[off]) || path[off + 1] != L':') {
        return L'\0';
    }
    if (path.size() > off + 2 && !detail::isPathSep(path[off + 2])) {
        return L'\0'; // 排除 "C:foo" 驱动器相对路径或 URI scheme (如 "http:")
    }
    return detail::toUpperAsciiW(path[off]);
}

[[nodiscard]] inline std::wstring extractNetworkScopeKey(std::wstring_view path) {
    const size_t hostOff = detail::findUncHostOffset(path);
    if (hostOff != std::wstring_view::npos) {
        size_t hostEnd = hostOff;
        while (hostEnd < path.size() && !detail::isPathSep(path[hostEnd])) {
            ++hostEnd;
        }
        const std::wstring_view host = path.substr(hostOff, hostEnd - hostOff);
        if (host.empty()) return {};

        std::wstring key;
        key.reserve(2 + host.size() + 32);
        key.append(L"\\\\");
        for (wchar_t ch : host) {
            key.push_back(static_cast<wchar_t>(std::towlower(ch)));
        }

        if (hostEnd < path.size()) {
            size_t shareStart = hostEnd;
            while (shareStart < path.size() && detail::isPathSep(path[shareStart])) {
                ++shareStart;
            }
            size_t shareEnd = shareStart;
            while (shareEnd < path.size() && !detail::isPathSep(path[shareEnd])) {
                ++shareEnd;
            }
            if (shareEnd > shareStart) {
                key.push_back(L'\\');
                for (size_t i = shareStart; i < shareEnd; ++i) {
                    key.push_back(static_cast<wchar_t>(std::towlower(path[i])));
                }
            }
        }
        return key;
    }

    const wchar_t drive = extractDriveLetter(path);
    if (drive != L'\0') {
        std::wstring key(2, L':');
        key[0] = detail::toLowerAsciiW(drive);
        return key;
    }
    return {};
}

inline void invalidateDriveTypeCache() noexcept {
    auto& store = detail::driveTypeCacheStore();
    std::lock_guard<std::mutex> lock(store.mutex);
    for (auto& slot : store.slots) {
        slot.valid = false;
        slot.driveType = DRIVE_UNKNOWN;
        slot.updatedAtMs = 0;
    }
}

[[nodiscard]] inline PathMediaClass classifyPathMedia(std::wstring_view path) {
    if (path.empty()) return PathMediaClass::Unknown;
    if (isWslPath(path)) return PathMediaClass::Wsl;
    if (isUncPath(path)) return PathMediaClass::NetworkUnc;

    const wchar_t drive = extractDriveLetter(path);
    if (drive == L'\0') {
        return PathMediaClass::Unknown;
    }

    const size_t idx = static_cast<size_t>(drive - L'A');
    const uint64_t nowMs = defaultMonotonicClockMs();
    UINT driveType = DRIVE_UNKNOWN;
    bool hitCache = false;

    {
        auto& store = detail::driveTypeCacheStore();
        std::lock_guard<std::mutex> lock(store.mutex);
        const auto& slot = store.slots[idx];
        if (slot.valid) {
            const uint64_t ttl = (slot.driveType == DRIVE_UNKNOWN || slot.driveType == DRIVE_NO_ROOT_DIR)
                ? kUnknownDriveTypeCacheTtlMs
                : kDriveTypeCacheTtlMs;
            if (nowMs >= slot.updatedAtMs && (nowMs - slot.updatedAtMs) < ttl) {
                driveType = slot.driveType;
                hitCache = true;
            }
        }
    }

    if (!hitCache) {
        const wchar_t root[4] = {drive, L':', L'\\', L'\0'};
        driveType = GetDriveTypeW(root);
        auto& store = detail::driveTypeCacheStore();
        std::lock_guard<std::mutex> lock(store.mutex);
        auto& slot = store.slots[idx];
        slot.driveType = driveType;
        slot.updatedAtMs = nowMs;
        slot.valid = true;
    }

    switch (driveType) {
        case DRIVE_FIXED:     return PathMediaClass::LocalFixed;
        case DRIVE_RAMDISK:   return PathMediaClass::RamDisk;
        case DRIVE_REMOVABLE: return PathMediaClass::Removable;
        case DRIVE_CDROM:     return PathMediaClass::CdRom;
        case DRIVE_REMOTE:    return PathMediaClass::NetworkMapped;
        default:              return PathMediaClass::Unknown;
    }
}

// ── 3. UAC 提权态网络映射盘 Z: 断层透明 UNC 回退 ──────────────────────────────

[[nodiscard]] inline std::wstring rewriteMappedDriveToUnc(
    std::wstring_view path,
    std::wstring_view remoteRoot) {
    if (path.empty() || remoteRoot.empty()) return {};

    // 提取驱动器前缀及相对子路径起点
    size_t off = 0;
    if (path.size() >= 6 && detail::isPathSep(path[0]) && detail::isPathSep(path[1]) &&
        path[2] == L'?' && detail::isPathSep(path[3])) {
        off = 4;
    }
    if (path.size() < off + 2 || !detail::isAsciiAlpha(path[off]) || path[off + 1] != L':') {
        return {};
    }
    if (path.size() > off + 2 && !detail::isPathSep(path[off + 2])) {
        return {};
    }

    // 校验并规范化远程 UNC 根路径（支持 \\nas\team、//nas/team/、\\?\UNC\nas\team\）
    const size_t uncHostOff = detail::findUncHostOffset(remoteRoot);
    if (uncHostOff == std::wstring_view::npos) {
        return {};
    }
    std::wstring cleanRoot;
    cleanRoot.reserve(remoteRoot.size() + 2);
    cleanRoot.append(L"\\\\");
    bool prevSep = false;
    for (size_t i = uncHostOff; i < remoteRoot.size(); ++i) {
        const wchar_t ch = detail::isPathSep(remoteRoot[i]) ? L'\\' : remoteRoot[i];
        if (ch == L'\\') {
            if (prevSep) continue;
            prevSep = true;
        } else {
            prevSep = false;
        }
        cleanRoot.push_back(ch);
    }
    while (cleanRoot.size() > 2 && cleanRoot.back() == L'\\') {
        cleanRoot.pop_back();
    }
    if (cleanRoot.size() <= 2) {
        return {};
    }

    // 拼接驱动器之后的子路径，消除前导/重复分隔符，防止双斜杠
    std::wstring_view tail = path.substr(off + 2);
    while (!tail.empty() && detail::isPathSep(tail.front())) {
        tail.remove_prefix(1);
    }
    if (tail.empty()) {
        return cleanRoot;
    }

    std::wstring result;
    result.reserve(cleanRoot.size() + 1 + tail.size());
    result.append(cleanRoot);
    result.push_back(L'\\');
    bool tailPrevSep = true;
    for (wchar_t ch : tail) {
        const wchar_t norm = detail::isPathSep(ch) ? L'\\' : ch;
        if (norm == L'\\') {
            if (tailPrevSep) continue;
            tailPrevSep = true;
        } else {
            tailPrevSep = false;
        }
        result.push_back(norm);
    }
    if (result.size() > cleanRoot.size() + 1 && result.back() == L'\\') {
        result.pop_back();
    }
    if (result.size() == cleanRoot.size() + 1 && result.back() == L'\\') {
        result.pop_back();
    }
    return result;
}

inline void invalidateMappedDriveCache() noexcept {
    auto& store = detail::mappedDriveRegCacheStore();
    std::lock_guard<std::mutex> lock(store.mutex);
    for (auto& slot : store.slots) {
        slot.valid = false;
        slot.remoteUnc.clear();
        slot.updatedAtMs = 0;
    }
}

/// 纯本地只读查询 HKCU\Network\<Drive>\RemotePath（0 网络 I/O、0 写注册表，默认 30s TTL 缓存）
[[nodiscard]] inline std::wstring readRememberedMappedDriveRemoteUnc(
    wchar_t driveLetter,
    bool bypassCache = false) {
    const wchar_t upper = detail::toUpperAsciiW(driveLetter);
    if (upper < L'A' || upper > L'Z') {
        return {};
    }

    const size_t idx = static_cast<size_t>(upper - L'A');
    const uint64_t nowMs = defaultMonotonicClockMs();
    if (!bypassCache) {
        auto& store = detail::mappedDriveRegCacheStore();
        std::lock_guard<std::mutex> lock(store.mutex);
        const auto& slot = store.slots[idx];
        if (slot.valid && nowMs >= slot.updatedAtMs && (nowMs - slot.updatedAtMs) < kMappedDriveRegCacheTtlMs) {
            return slot.remoteUnc;
        }
    }

    const wchar_t subKey[16] = {L'N', L'e', L't', L'w', L'o', L'r', L'k', L'\\', upper, L'\0'};
    std::wstring result;
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, subKey, 0, KEY_READ, &hKey) == ERROR_SUCCESS && hKey) {
        DWORD type = 0;
        DWORD bytes = 0;
        if (RegQueryValueExW(hKey, L"RemotePath", nullptr, &type, nullptr, &bytes) == ERROR_SUCCESS &&
            (type == REG_SZ || type == REG_EXPAND_SZ) &&
            bytes >= sizeof(wchar_t) && bytes <= 65536u) {
            std::wstring buf(bytes / sizeof(wchar_t) + 1u, L'\0');
            DWORD actualBytes = static_cast<DWORD>(buf.size() * sizeof(wchar_t));
            if (RegQueryValueExW(
                    hKey, L"RemotePath", nullptr, &type,
                    reinterpret_cast<LPBYTE>(buf.data()), &actualBytes) == ERROR_SUCCESS) {
                buf.resize(actualBytes / sizeof(wchar_t));
                while (!buf.empty() && buf.back() == L'\0') {
                    buf.pop_back();
                }
                result = detail::trimWhitespaceW(buf);
            }
        }
        RegCloseKey(hKey);
    }

    {
        auto& store = detail::mappedDriveRegCacheStore();
        std::lock_guard<std::mutex> lock(store.mutex);
        auto& slot = store.slots[idx];
        slot.remoteUnc = result;
        slot.updatedAtMs = nowMs;
        slot.valid = true;
    }
    return result;
}

[[nodiscard]] inline std::wstring tryResolveElevatedMappedDriveUnc(
    std::wstring_view path,
    bool bypassCache = false) {
    const wchar_t drive = extractDriveLetter(path);
    if (drive == L'\0') return {};
    const std::wstring remoteRoot = readRememberedMappedDriveRemoteUnc(drive, bypassCache);
    if (remoteRoot.empty()) return {};
    return rewriteMappedDriveToUnc(path, remoteRoot);
}

// ── 4. 网络路径熔断器 (NetworkPathCircuitBreaker) ──────────────────────────────

struct CircuitBreakerConfig {
    uint32_t timeoutFailureThreshold = 1u;
    uint32_t networkErrorFailureThreshold = 2u;
    uint64_t cooldownMs = kDefaultCircuitCooldownMs;
};

class NetworkPathCircuitBreaker {
public:
    using ClockFn = std::function<uint64_t()>;

    explicit NetworkPathCircuitBreaker(
        CircuitBreakerConfig config = {},
        ClockFn clockFn = nullptr)
        : m_config(config)
        , m_clock(clockFn ? std::move(clockFn) : ClockFn(&defaultMonotonicClockMs)) {}

    static NetworkPathCircuitBreaker& globalBreaker() {
        static NetworkPathCircuitBreaker s_global;
        return s_global;
    }

    /// 尝试获取一次探测许可：Open 冷却期内 0ms 返回 false；冷却到期自动升为 HalfOpen 放行单探针
    bool tryAcquireProbe(std::wstring_view scopeKey, CircuitState* outObservedState = nullptr) {
        if (scopeKey.empty()) {
            if (outObservedState) *outObservedState = CircuitState::Closed;
            return true;
        }

        const uint64_t nowMs = m_clock();
        std::lock_guard<std::mutex> lock(m_mutex);
        auto it = m_entries.find(std::wstring(scopeKey));
        if (it == m_entries.end()) {
            if (outObservedState) *outObservedState = CircuitState::Closed;
            return true;
        }

        Entry& entry = it->second;
        entry.lastTouchMs = nowMs;
        if (entry.state == CircuitState::Closed) {
            if (outObservedState) *outObservedState = CircuitState::Closed;
            return true;
        }

        if (entry.state == CircuitState::Open) {
            if (nowMs >= entry.openedAtMs && (nowMs - entry.openedAtMs) >= m_config.cooldownMs) {
                entry.state = CircuitState::HalfOpen;
                entry.halfOpenProbeInFlight = true;
                if (outObservedState) *outObservedState = CircuitState::HalfOpen;
                return true;
            }
            if (outObservedState) *outObservedState = CircuitState::Open;
            return false;
        }

        // HalfOpen 态：同时只允许 1 枚试探针在途，防惊群风暴
        if (entry.halfOpenProbeInFlight) {
            if (outObservedState) *outObservedState = CircuitState::Open;
            return false;
        }
        entry.halfOpenProbeInFlight = true;
        if (outObservedState) *outObservedState = CircuitState::HalfOpen;
        return true;
    }

    void recordSuccess(std::wstring_view scopeKey) {
        if (scopeKey.empty()) return;
        std::lock_guard<std::mutex> lock(m_mutex);
        auto it = m_entries.find(std::wstring(scopeKey));
        if (it == m_entries.end()) return;
        it->second.state = CircuitState::Closed;
        it->second.consecutiveNetErrors = 0;
        it->second.openedAtMs = 0;
        it->second.halfOpenProbeInFlight = false;
        it->second.lastTouchMs = m_clock();
    }

    void recordTimeout(std::wstring_view scopeKey) {
        if (scopeKey.empty()) return;
        const uint64_t nowMs = m_clock();
        std::lock_guard<std::mutex> lock(m_mutex);
        Entry& entry = getOrCreateLocked(scopeKey, nowMs);
        entry.halfOpenProbeInFlight = false;
        entry.lastTouchMs = nowMs;

        if (entry.state == CircuitState::HalfOpen) {
            entry.state = CircuitState::Open;
            entry.openedAtMs = nowMs;
            return;
        }

        const uint32_t threshold = (std::max)(1u, m_config.timeoutFailureThreshold);
        ++entry.consecutiveTimeouts;
        if (entry.consecutiveTimeouts >= threshold) {
            entry.state = CircuitState::Open;
            entry.openedAtMs = nowMs;
            entry.consecutiveTimeouts = 0;
            entry.consecutiveNetErrors = 0;
        }
    }

    void recordNetworkError(std::wstring_view scopeKey, DWORD win32Error) {
        if (scopeKey.empty()) return;
        if (!isNetworkOfflineWin32Error(win32Error)) {
            // 服务器明确返回文件不存在/无权限等非网络故障，证明链路在线，恢复 Closed
            recordSuccess(scopeKey);
            return;
        }

        const uint64_t nowMs = m_clock();
        std::lock_guard<std::mutex> lock(m_mutex);
        Entry& entry = getOrCreateLocked(scopeKey, nowMs);
        entry.halfOpenProbeInFlight = false;
        entry.lastTouchMs = nowMs;

        if (entry.state == CircuitState::HalfOpen) {
            entry.state = CircuitState::Open;
            entry.openedAtMs = nowMs;
            return;
        }

        const uint32_t threshold = (std::max)(1u, m_config.networkErrorFailureThreshold);
        ++entry.consecutiveNetErrors;
        if (entry.consecutiveNetErrors >= threshold) {
            entry.state = CircuitState::Open;
            entry.openedAtMs = nowMs;
            entry.consecutiveNetErrors = 0;
            entry.consecutiveTimeouts = 0;
        }
    }

    [[nodiscard]] CircuitState inspectState(std::wstring_view scopeKey) const {
        if (scopeKey.empty()) return CircuitState::Closed;
        const uint64_t nowMs = m_clock();
        std::lock_guard<std::mutex> lock(m_mutex);
        auto it = m_entries.find(std::wstring(scopeKey));
        if (it == m_entries.end()) return CircuitState::Closed;
        const Entry& entry = it->second;
        if (entry.state == CircuitState::Open &&
            nowMs >= entry.openedAtMs &&
            (nowMs - entry.openedAtMs) >= m_config.cooldownMs) {
            return CircuitState::HalfOpen;
        }
        return entry.state;
    }

    void reset() {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_entries.clear();
    }

    void resetScope(std::wstring_view scopeKey) {
        if (scopeKey.empty()) return;
        std::lock_guard<std::mutex> lock(m_mutex);
        m_entries.erase(std::wstring(scopeKey));
    }

private:
    static constexpr size_t kMaxTrackedScopes = 256u;

    struct Entry {
        CircuitState state = CircuitState::Closed;
        uint32_t consecutiveTimeouts = 0;
        uint32_t consecutiveNetErrors = 0;
        uint64_t openedAtMs = 0;
        uint64_t lastTouchMs = 0;
        bool halfOpenProbeInFlight = false;
    };

    Entry& getOrCreateLocked(std::wstring_view scopeKey, uint64_t nowMs) {
        std::wstring key(scopeKey);
        auto it = m_entries.find(key);
        if (it != m_entries.end()) {
            return it->second;
        }
        if (m_entries.size() >= kMaxTrackedScopes) {
            auto oldestIt = m_entries.begin();
            for (auto scan = m_entries.begin(); scan != m_entries.end(); ++scan) {
                if (scan->second.lastTouchMs < oldestIt->second.lastTouchMs) {
                    oldestIt = scan;
                }
            }
            if (oldestIt != m_entries.end()) {
                m_entries.erase(oldestIt);
            }
        }
        auto [inserted, _] = m_entries.emplace(std::move(key), Entry{});
        inserted->second.lastTouchMs = nowMs;
        return inserted->second;
    }

    CircuitBreakerConfig m_config;
    ClockFn m_clock;
    mutable std::mutex m_mutex;
    std::unordered_map<std::wstring, Entry> m_entries;
};

// ── 5. 混沌慢路径仿真与核心安全探测入口 probePathSafe ──────────────────────────

inline void reloadSimulatedSlowPathFromEnv() {
    auto& store = detail::envSlowPathStore();
    std::lock_guard<std::mutex> lock(store.mutex);
    store.loadFromEnvLocked();
}

struct SafeProbeOptions {
    uint32_t timeoutMs = kDefaultNetworkProbeTimeoutMs;
    bool allowElevatedMappedDriveFallback = true;
    bool blockCloudPlaceholder = true;
    bool useCircuitBreaker = true;
    NetworkPathCircuitBreaker* breaker = nullptr; // nullptr 表示使用全局熔断器
    std::wstring simulatedSlowPathOverride;       // 非空时替代环境变量 TOOLS3000_SIMULATE_SLOW_PATH
};

struct SafePathProbeResult {
    ProbeStatus status = ProbeStatus::Error;
    DWORD attributes = INVALID_FILE_ATTRIBUTES;
    PathMediaClass mediaClass = PathMediaClass::Unknown;
    std::wstring resolvedPath;
    bool isDirectory = false;
    bool isCloudPlaceholder = false;
    bool fromCircuitBreaker = false;
    bool usedElevatedUncFallback = false;
    DWORD win32Error = ERROR_SUCCESS;
    uint64_t fileSize = 0;
    FILETIME lastWriteTime{};

    [[nodiscard]] bool isOk() const noexcept {
        return status == ProbeStatus::Ok;
    }

    [[nodiscard]] bool isAccessibleFile() const noexcept {
        return status == ProbeStatus::Ok && !isDirectory && !isCloudPlaceholder;
    }

    [[nodiscard]] bool isAccessibleDirectory() const noexcept {
        return status == ProbeStatus::Ok && isDirectory;
    }

    [[nodiscard]] bool isNetworkFailure() const noexcept {
        return status == ProbeStatus::NetworkTimeout || status == ProbeStatus::CircuitOpen;
    }
};

namespace detail {

struct SlowPathMatch {
    uint32_t delayMs = 0;
    std::wstring matchedPrefixLower;
};

inline SlowPathMatch matchSimulatedSlowPath(
    std::wstring_view path,
    const SafeProbeOptions& opts) {
    SlowPathMatch out{};
    if (!opts.simulatedSlowPathOverride.empty()) {
        const auto rules = parseSimulatedSlowPathSpec(opts.simulatedSlowPathOverride);
        if (rules.empty()) return out;
        const std::wstring normPath = toLowerNormalizedWinPath(path);
        for (const auto& rule : rules) {
            if (isPathPrefixMatchLower(normPath, rule.prefixLower)) {
                out.delayMs = rule.delayMs;
                out.matchedPrefixLower = rule.prefixLower;
                return out;
            }
        }
        return out;
    }

    auto& store = envSlowPathStore();
    store.ensureInitialized();
    if (!store.hasRules.load(std::memory_order_acquire)) {
        return out; // 默认未启用时零锁快速短路
    }

    const std::wstring normPath = toLowerNormalizedWinPath(path);
    std::lock_guard<std::mutex> lock(store.mutex);
    for (const auto& rule : store.rules) {
        if (isPathPrefixMatchLower(normPath, rule.prefixLower)) {
            out.delayMs = rule.delayMs;
            out.matchedPrefixLower = rule.prefixLower;
            return out;
        }
    }
    return out;
}

inline ProbeStatus mapWin32ErrorToProbeStatus(DWORD err) noexcept {
    if (err == ERROR_FILE_NOT_FOUND ||
        err == ERROR_PATH_NOT_FOUND ||
        err == ERROR_INVALID_DRIVE ||
        err == ERROR_INVALID_NAME ||
        err == ERROR_BAD_PATHNAME) {
        return ProbeStatus::NotFound;
    }
    if (err == ERROR_ACCESS_DENIED ||
        err == ERROR_SHARING_VIOLATION ||
        err == ERROR_LOGON_FAILURE) {
        return ProbeStatus::AccessDenied;
    }
    if (err == WAIT_TIMEOUT || err == ERROR_SEM_TIMEOUT) {
        return ProbeStatus::NetworkTimeout;
    }
    return ProbeStatus::Error;
}

inline void finalizeProbeAttributes(
    const WIN32_FILE_ATTRIBUTE_DATA& fad,
    const SafeProbeOptions& opts,
    SafePathProbeResult& res) noexcept {
    res.attributes = fad.dwFileAttributes;
    res.isDirectory = (fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0u;
    res.fileSize = (static_cast<uint64_t>(fad.nFileSizeHigh) << 32) | fad.nFileSizeLow;
    res.lastWriteTime = fad.ftLastWriteTime;
    res.isCloudPlaceholder = !res.isDirectory && isCloudPlaceholderAttributes(fad.dwFileAttributes);
    res.win32Error = ERROR_SUCCESS;
    if (res.isCloudPlaceholder && opts.blockCloudPlaceholder) {
        res.status = ProbeStatus::CloudPlaceholderBlocked;
    } else {
        res.status = ProbeStatus::Ok;
    }
}

inline SafePathProbeResult probeSingleTarget(
    const std::wstring& candidate,
    PathMediaClass media,
    const SafeProbeOptions& opts) {
    SafePathProbeResult res;
    res.mediaClass = media;
    res.resolvedPath = candidate;

    const SlowPathMatch sim = matchSimulatedSlowPath(candidate, opts);
    const bool needsAsyncBoundedProbe = isNetworkOrRemoteMedia(media) || sim.delayMs > 0u;

    if (!needsAsyncBoundedProbe) {
        WIN32_FILE_ATTRIBUTE_DATA fad{};
        if (GetFileAttributesExW(candidate.c_str(), GetFileExInfoStandard, &fad)) {
            finalizeProbeAttributes(fad, opts, res);
        } else {
            res.win32Error = GetLastError();
            res.status = mapWin32ErrorToProbeStatus(res.win32Error);
        }
        return res;
    }

    // 网络路径使用主机/共享分桶键；本地混沌模拟路径使用模拟前缀独立分桶，避免误伤其他本地盘
    const std::wstring scopeKey = isNetworkOrRemoteMedia(media)
        ? extractNetworkScopeKey(candidate)
        : (L"sim:" + sim.matchedPrefixLower);
    NetworkPathCircuitBreaker& breaker =
        opts.breaker ? *opts.breaker : NetworkPathCircuitBreaker::globalBreaker();

    if (opts.useCircuitBreaker && !scopeKey.empty()) {
        if (!breaker.tryAcquireProbe(scopeKey)) {
            res.status = ProbeStatus::CircuitOpen;
            res.fromCircuitBreaker = true;
            res.win32Error = ERROR_NETWORK_UNREACHABLE;
            return res;
        }
    }

    // 有界在途异步探测限流守卫：防止大量离线共享并发耗尽线程池
    auto& inFlightCounter = inFlightAsyncProbesCounter();
    int prevInFlight = inFlightCounter.load(std::memory_order_acquire);
    while (true) {
        if (prevInFlight >= kMaxInFlightAsyncProbes) {
            if (opts.useCircuitBreaker && !scopeKey.empty()) {
                breaker.recordTimeout(scopeKey);
            }
            res.status = ProbeStatus::NetworkTimeout;
            res.win32Error = WAIT_TIMEOUT;
            return res;
        }
        if (inFlightCounter.compare_exchange_weak(
                prevInFlight, prevInFlight + 1, std::memory_order_acq_rel, std::memory_order_acquire)) {
            break;
        }
    }

    struct AsyncProbeState {
        std::mutex mutex;
        std::condition_variable cv;
        bool done = false;
        bool cancelRequested = false;
        bool ok = false;
        DWORD err = ERROR_SUCCESS;
        WIN32_FILE_ATTRIBUTE_DATA fad{};
    };
    auto state = std::make_shared<AsyncProbeState>();
    const uint32_t simDelayMs = sim.delayMs;

    std::thread worker;
    try {
        worker = std::thread([state, candidate, simDelayMs]() noexcept {
            struct InFlightDecrementGuard {
                ~InFlightDecrementGuard() {
                    inFlightAsyncProbesCounter().fetch_sub(1, std::memory_order_acq_rel);
                }
            } guard;

            if (simDelayMs > 0u) {
                std::unique_lock<std::mutex> lk(state->mutex);
                const bool cancelled = state->cv.wait_for(
                    lk, std::chrono::milliseconds(simDelayMs),
                    [&]() { return state->cancelRequested; });
                if (cancelled) {
                    state->ok = false;
                    state->err = WAIT_TIMEOUT;
                    state->done = true;
                    lk.unlock();
                    state->cv.notify_all();
                    return;
                }
            }

            WIN32_FILE_ATTRIBUTE_DATA localFad{};
            const BOOL attrOk = GetFileAttributesExW(candidate.c_str(), GetFileExInfoStandard, &localFad);
            const DWORD lastErr = attrOk ? ERROR_SUCCESS : GetLastError();

            {
                std::lock_guard<std::mutex> lk(state->mutex);
                state->ok = (attrOk != FALSE);
                state->err = lastErr;
                state->fad = localFad;
                state->done = true;
            }
            state->cv.notify_all();
        });
    } catch (...) {
        inFlightCounter.fetch_sub(1, std::memory_order_acq_rel);
        res.status = ProbeStatus::Error;
        res.win32Error = ERROR_NOT_ENOUGH_MEMORY;
        return res;
    }

    const uint32_t waitMs = (std::max)(1u, opts.timeoutMs);
    bool completed = false;
    {
        std::unique_lock<std::mutex> lk(state->mutex);
        completed = state->cv.wait_for(
            lk, std::chrono::milliseconds(waitMs),
            [&]() { return state->done; });
        if (!completed) {
            state->cancelRequested = true;
        }
    }

    if (completed) {
        if (worker.joinable()) {
            worker.join();
        }
        if (state->ok) {
            if (opts.useCircuitBreaker && !scopeKey.empty()) {
                breaker.recordSuccess(scopeKey);
            }
            finalizeProbeAttributes(state->fad, opts, res);
        } else {
            if (opts.useCircuitBreaker && !scopeKey.empty()) {
                breaker.recordNetworkError(scopeKey, state->err);
            }
            res.win32Error = state->err;
            res.status = mapWin32ErrorToProbeStatus(state->err);
        }
        return res;
    }

    // 超时立即触发取消（混沌仿真唤醒 + 内核 CancelSynchronousIo）并给予 15ms 回收宽限
    state->cv.notify_all();
    cancelThreadSyncIoBestEffort(static_cast<HANDLE>(worker.native_handle()));
    bool cancelledCleanly = false;
    {
        std::unique_lock<std::mutex> lk(state->mutex);
        cancelledCleanly = state->cv.wait_for(
            lk, std::chrono::milliseconds(15),
            [&]() { return state->done; });
    }
    if (worker.joinable()) {
        if (cancelledCleanly) {
            worker.join();
        } else {
            // 仅在内核 SMB 驱动无视 CancelSynchronousIo 挂起时脱钩，保障主调方严格有界返回；
            // inFlightCounter 仍由线程真实退出时扣减，严防线程风暴。
            worker.detach();
        }
    }

    if (opts.useCircuitBreaker && !scopeKey.empty()) {
        breaker.recordTimeout(scopeKey);
    }
    res.status = ProbeStatus::NetworkTimeout;
    res.win32Error = WAIT_TIMEOUT;
    return res;
}

} // namespace detail

[[nodiscard]] inline SafePathProbeResult probePathSafe(
    std::wstring_view path,
    const SafeProbeOptions& opts = {}) {
    SafePathProbeResult res;
    if (path.empty()) {
        res.status = ProbeStatus::NotFound;
        res.win32Error = ERROR_INVALID_NAME;
        return res;
    }

    std::wstring targetPath(path);
    const PathMediaClass media = classifyPathMedia(targetPath);
    res = detail::probeSingleTarget(targetPath, media, opts);

    // UAC 提权态网络映射盘断层透明回退：
    // 若盘符在当前高完整性会话中不可见（ERROR_PATH_NOT_FOUND / ERROR_INVALID_DRIVE 等），
    // 自动只读查询 HKCU\Network\<Drive>\RemotePath 并经熔断器回退探测等价 UNC 路径。
    if (!res.isOk() &&
        res.status != ProbeStatus::CloudPlaceholderBlocked &&
        opts.allowElevatedMappedDriveFallback &&
        !isUncPath(targetPath) &&
        !isWslPath(targetPath)) {
        const wchar_t drive = extractDriveLetter(targetPath);
        const bool eligibleForFallback =
            drive != L'\0' &&
            (res.win32Error == ERROR_PATH_NOT_FOUND ||
             res.win32Error == ERROR_INVALID_DRIVE ||
             res.win32Error == ERROR_FILE_NOT_FOUND ||
             res.win32Error == ERROR_BAD_NETPATH ||
             res.win32Error == ERROR_NETNAME_DELETED ||
             res.win32Error == ERROR_CONNECTION_UNAVAIL);
        if (eligibleForFallback) {
            const std::wstring uncCandidate = tryResolveElevatedMappedDriveUnc(targetPath);
            if (!uncCandidate.empty()) {
                SafePathProbeResult uncRes =
                    detail::probeSingleTarget(uncCandidate, PathMediaClass::NetworkUnc, opts);
                if (uncRes.isOk() ||
                    uncRes.status == ProbeStatus::CloudPlaceholderBlocked ||
                    uncRes.isNetworkFailure()) {
                    uncRes.usedElevatedUncFallback = true;
                    return uncRes;
                }
            }
        }
    }

    return res;
}

} // namespace tools3000::common::safe_path

#endif // TOOLS3000_COMMON_SAFEPATHPROBE_H
