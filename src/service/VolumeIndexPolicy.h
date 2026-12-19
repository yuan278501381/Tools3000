#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// VolumeIndexPolicy.h — 卷安全弹出通知、部分卷就绪裁决、驱动器索引排除与扫描遥测策略 (SSOT)
//
// 职责：
//   1. Issue #260：统一管理每卷 DBT_DEVTYP_HANDLE 设备移除通知注册、事件分类与盘符解析，
//      确保无论 USB 移动硬盘上报 DRIVE_FIXED 还是 DRIVE_REMOVABLE，收到 DBT_DEVICEQUERYREMOVE
//      后均可在 <50ms 内释放卷句柄、零死锁放行 Windows 安全弹出；
//   2. Issue #217：卷级独立就绪判定（Partial-Ready，坏道机械盘绝不连坐已就绪好盘）、
//      index_policy.json 原子持久化排除列表、以及每卷扫描速率 (recordsPerSec) 与 ETA 计算。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SERVICE_VOLUMEINDEXPOLICY_H
#define TOOLS3000_SERVICE_VOLUMEINDEXPOLICY_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <dbt.h>

#include <nlohmann/json.hpp>

#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_map>
#include <vector>

namespace tools3000::service::volume_policy {

// ─────────────────────────────────────────────────────────────────────────────
// 1. 设备热插拔与安全弹出纯策略 (Issue #260)
// ─────────────────────────────────────────────────────────────────────────────

enum class DeviceRemovalAction : uint8_t {
    Ignore = 0,
    ReleaseHandleForQueryRemove = 1,
    RestoreAfterQueryRemoveFailed = 2,
    UnloadRemovedVolume = 3,
    HotplugRefresh = 4,
};

/// 将 Windows PnP 设备通知事件码映射为明确动作
[[nodiscard]] constexpr DeviceRemovalAction classifyDeviceEvent(DWORD eventType) noexcept {
    switch (eventType) {
        case DBT_DEVICEQUERYREMOVE:
            return DeviceRemovalAction::ReleaseHandleForQueryRemove;
        case DBT_DEVICEQUERYREMOVEFAILED:
            return DeviceRemovalAction::RestoreAfterQueryRemoveFailed;
        case DBT_DEVICEREMOVECOMPLETE:
        case DBT_DEVICEREMOVEPENDING:
            return DeviceRemovalAction::UnloadRemovedVolume;
        case DBT_DEVICEARRIVAL:
        case DBT_DEVNODES_CHANGED:
            return DeviceRemovalAction::HotplugRefresh;
        default:
            return DeviceRemovalAction::Ignore;
    }
}

/// 从 DEV_BROADCAST_VOLUME::dbcv_unitmask 提取有序大写盘符（bit 0 = 'A' ... bit 25 = 'Z'）
[[nodiscard]] inline std::vector<char> extractDrivesFromUnitMask(DWORD unitMask) {
    std::vector<char> drives;
    for (uint32_t bit = 0; bit < 26u; ++bit) {
        if ((unitMask & (1u << bit)) != 0u) {
            drives.push_back(static_cast<char>('A' + bit));
        }
    }
    return drives;
}

/// 线程安全的每卷 DBT_DEVTYP_HANDLE 通知注册表（同时兼容 SCM 服务与便携隐藏窗口模式）
class VolumeNotifyRegistry {
public:
    struct Entry {
        char drive = 0;
        HDEVNOTIFY hNotify = nullptr;
        HANDLE hVolume = INVALID_HANDLE_VALUE;
    };

    /// 为打开的卷句柄注册 DBT_DEVTYP_HANDLE 移除通知（锁外调用 Win32 注销，杜绝死锁）
    HDEVNOTIFY registerVolumeHandle(HANDLE recipient, DWORD flags, char driveLetter, HANDLE hVolume) noexcept {
        if (!recipient || hVolume == INVALID_HANDLE_VALUE || hVolume == nullptr) {
            return nullptr;
        }
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) {
            return nullptr;
        }

        DEV_BROADCAST_HANDLE dbi{};
        dbi.dbch_size = sizeof(dbi);
        dbi.dbch_devicetype = DBT_DEVTYP_HANDLE;
        dbi.dbch_handle = hVolume;

        HDEVNOTIFY newNotify = RegisterDeviceNotificationW(recipient, &dbi, flags);
        if (!newNotify) {
            return nullptr;
        }

        HDEVNOTIFY oldNotify = nullptr;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            auto it = m_activeByDrive.find(upper);
            if (it != m_activeByDrive.end()) {
                oldNotify = it->second.hNotify;
                it->second = Entry{upper, newNotify, hVolume};
            } else {
                m_activeByDrive.emplace(upper, Entry{upper, newNotify, hVolume});
            }
            m_recentlyReleased.erase(upper);
        }

        if (oldNotify) {
            UnregisterDeviceNotification(oldNotify);
        }
        return newNotify;
    }

    /// 收到 DBT_DEVICEQUERYREMOVE 时立刻注销该卷通知，同时短期保留反查映射供
    /// DBT_DEVICEQUERYREMOVEFAILED / DBT_DEVICEREMOVECOMPLETE 解析盘符
    bool unregisterDriveForQueryRemove(char driveLetter) noexcept {
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) return false;

        HDEVNOTIFY toUnregister = nullptr;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            auto it = m_activeByDrive.find(upper);
            if (it != m_activeByDrive.end()) {
                toUnregister = it->second.hNotify;
                m_recentlyReleased[upper] = it->second;
                m_activeByDrive.erase(it);
            }
        }
        if (toUnregister) {
            UnregisterDeviceNotification(toUnregister);
            return true;
        }
        return false;
    }

    /// 彻底注销指定盘符的通知并清理所有反查状态（卸载卷 / 排除索引时调用）
    bool unregisterDrive(char driveLetter) noexcept {
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) return false;

        HDEVNOTIFY toUnregister = nullptr;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            auto it = m_activeByDrive.find(upper);
            if (it != m_activeByDrive.end()) {
                toUnregister = it->second.hNotify;
                m_activeByDrive.erase(it);
            }
            m_recentlyReleased.erase(upper);
        }
        if (toUnregister) {
            UnregisterDeviceNotification(toUnregister);
            return true;
        }
        return false;
    }

    /// 停服时批量注销所有已注册的卷设备通知
    void unregisterAll() noexcept {
        std::vector<HDEVNOTIFY> handles;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            handles.reserve(m_activeByDrive.size());
            for (const auto& [drive, entry] : m_activeByDrive) {
                (void)drive;
                if (entry.hNotify) {
                    handles.push_back(entry.hNotify);
                }
            }
            m_activeByDrive.clear();
            m_recentlyReleased.clear();
        }
        for (HDEVNOTIFY h : handles) {
            UnregisterDeviceNotification(h);
        }
    }

    /// 从 DEV_BROADCAST_HDR（支持 DBT_DEVTYP_HANDLE 与 DBT_DEVTYP_VOLUME）解析目标盘符列表
    [[nodiscard]] std::vector<char> resolveDrivesFromBroadcast(const DEV_BROADCAST_HDR* hdr) const {
        if (!hdr || hdr->dbch_size < sizeof(DEV_BROADCAST_HDR)) {
            return {};
        }
        if (hdr->dbch_devicetype == DBT_DEVTYP_HANDLE &&
            hdr->dbch_size >= sizeof(DEV_BROADCAST_HANDLE)) {
            const auto* handleEv = reinterpret_cast<const DEV_BROADCAST_HANDLE*>(hdr);
            std::lock_guard<std::mutex> lock(m_mutex);
            if (handleEv->dbch_hdevnotify != nullptr) {
                for (const auto& [drive, entry] : m_activeByDrive) {
                    if (entry.hNotify == handleEv->dbch_hdevnotify) {
                        return {drive};
                    }
                }
                for (const auto& [drive, entry] : m_recentlyReleased) {
                    if (entry.hNotify == handleEv->dbch_hdevnotify) {
                        return {drive};
                    }
                }
            }
            if (handleEv->dbch_handle != nullptr && handleEv->dbch_handle != INVALID_HANDLE_VALUE) {
                for (const auto& [drive, entry] : m_activeByDrive) {
                    if (entry.hVolume == handleEv->dbch_handle) {
                        return {drive};
                    }
                }
                for (const auto& [drive, entry] : m_recentlyReleased) {
                    if (entry.hVolume == handleEv->dbch_handle) {
                        return {drive};
                    }
                }
            }
            return {};
        }
        if (hdr->dbch_devicetype == DBT_DEVTYP_VOLUME &&
            hdr->dbch_size >= sizeof(DEV_BROADCAST_VOLUME)) {
            const auto* volEv = reinterpret_cast<const DEV_BROADCAST_VOLUME*>(hdr);
            return extractDrivesFromUnitMask(volEv->dbcv_unitmask);
        }
        return {};
    }

    [[nodiscard]] size_t activeCount() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_activeByDrive.size();
    }

    // 仅供纯内存单元测试注入映射（不触发真实 Win32 PnP API）
    void trackMappingForTest(char driveLetter, HDEVNOTIFY fakeNotify, HANDLE fakeVolume) {
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) return;
        std::lock_guard<std::mutex> lock(m_mutex);
        m_activeByDrive[upper] = Entry{upper, fakeNotify, fakeVolume};
        m_recentlyReleased.erase(upper);
    }

    void markReleasedForQueryRemoveForTest(char driveLetter) {
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) return;
        std::lock_guard<std::mutex> lock(m_mutex);
        auto it = m_activeByDrive.find(upper);
        if (it != m_activeByDrive.end()) {
            m_recentlyReleased[upper] = it->second;
            m_activeByDrive.erase(it);
        }
    }

    void clearForTest() noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_activeByDrive.clear();
        m_recentlyReleased.clear();
    }

private:
    static constexpr char toUpperDrive(char ch) noexcept {
        if (ch >= 'a' && ch <= 'z') return static_cast<char>(ch - 'a' + 'A');
        if (ch >= 'A' && ch <= 'Z') return ch;
        return 0;
    }

    mutable std::mutex m_mutex;
    std::unordered_map<char, Entry> m_activeByDrive;
    std::unordered_map<char, Entry> m_recentlyReleased;
};

// ─────────────────────────────────────────────────────────────────────────────
// 2. 驱动器盘符规范化与排除索引配置持久化 (Issue #217)
// ─────────────────────────────────────────────────────────────────────────────

[[nodiscard]] inline std::optional<char> parseDriveToken(std::string_view raw) noexcept {
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.front()))) {
        raw.remove_prefix(1);
    }
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.back()))) {
        raw.remove_suffix(1);
    }
    if (raw.empty()) return std::nullopt;
    const unsigned char first = static_cast<unsigned char>(raw.front());
    if (!std::isalpha(first)) return std::nullopt;
    // 接受 "D" / "d:" / "D:\\" / "D:/"；拒绝非盘符普通词如 "Desktop"
    if (raw.size() >= 2 && raw[1] != ':' && raw[1] != '\\' && raw[1] != '/') {
        return std::nullopt;
    }
    return static_cast<char>(std::toupper(first));
}

[[nodiscard]] inline std::vector<char> normalizeDriveLetters(const std::vector<std::string>& rawList) {
    std::array<bool, 26> seen{};
    for (const auto& item : rawList) {
        if (const auto d = parseDriveToken(item)) {
            seen[static_cast<size_t>(*d - 'A')] = true;
        }
    }
    std::vector<char> out;
    for (size_t i = 0; i < 26u; ++i) {
        if (seen[i]) out.push_back(static_cast<char>('A' + i));
    }
    return out;
}

[[nodiscard]] inline std::vector<char> normalizeDriveString(std::string_view raw) {
    std::array<bool, 26> seen{};
    size_t pos = 0;
    while (pos < raw.size()) {
        const size_t sep = raw.find_first_of(",; \t\r\n", pos);
        const std::string_view token = (sep == std::string_view::npos)
            ? raw.substr(pos)
            : raw.substr(pos, sep - pos);
        if (const auto d = parseDriveToken(token)) {
            seen[static_cast<size_t>(*d - 'A')] = true;
        }
        if (sep == std::string_view::npos) break;
        pos = sep + 1;
    }
    std::vector<char> out;
    for (size_t i = 0; i < 26u; ++i) {
        if (seen[i]) out.push_back(static_cast<char>('A' + i));
    }
    return out;
}

[[nodiscard]] inline std::vector<char> normalizeDriveJson(const nlohmann::json& raw) {
    if (raw.is_string()) {
        return normalizeDriveString(raw.get_ref<const std::string&>());
    }
    if (raw.is_array()) {
        std::vector<std::string> items;
        items.reserve(raw.size());
        for (const auto& el : raw) {
            if (el.is_string()) {
                items.push_back(el.get<std::string>());
            }
        }
        return normalizeDriveLetters(items);
    }
    return {};
}

[[nodiscard]] inline nlohmann::json drivesToJsonArray(const std::vector<char>& drives) {
    nlohmann::json arr = nlohmann::json::array();
    for (char d : drives) {
        if ((d >= 'A' && d <= 'Z') || (d >= 'a' && d <= 'z')) {
            const char up = (d >= 'a' && d <= 'z') ? static_cast<char>(d - 'a' + 'A') : d;
            arr.push_back(std::string(1, up));
        }
    }
    return arr;
}

/// 线程安全且原子落盘的驱动器排除索引配置仓（数据库同目录 index_policy.json）
class IndexExcludeStore {
public:
    struct UpdateDiff {
        std::vector<char> current;
        std::vector<char> added;
        std::vector<char> removed;
        bool persisted = false;
    };

    static std::filesystem::path resolvePolicyPath(const std::wstring& dbPath) {
        if (dbPath.empty()) return {};
        const std::filesystem::path p(dbPath);
        const std::filesystem::path dir = p.has_filename() ? p.parent_path() : p;
        if (dir.empty()) return {};
        return dir / L"index_policy.json";
    }

    bool initAndLoad(const std::wstring& dbPath) {
        const std::filesystem::path policyPath = resolvePolicyPath(dbPath);
        std::vector<char> loaded;
        if (!policyPath.empty()) {
            loaded = loadFromFile(policyPath);
        }
        std::lock_guard<std::mutex> lock(m_mutex);
        m_policyPath = policyPath;
        m_excludedMask = 0u;
        for (char d : loaded) {
            if (d >= 'A' && d <= 'Z') {
                m_excludedMask |= (1u << (d - 'A'));
            }
        }
        return !m_policyPath.empty();
    }

    [[nodiscard]] bool isExcluded(char driveLetter) const noexcept {
        char up = driveLetter;
        if (up >= 'a' && up <= 'z') up = static_cast<char>(up - 'a' + 'A');
        if (up < 'A' || up > 'Z') return false;
        std::lock_guard<std::mutex> lock(m_mutex);
        return (m_excludedMask & (1u << (up - 'A'))) != 0u;
    }

    [[nodiscard]] std::vector<char> getExcludedDrives() const {
        std::lock_guard<std::mutex> lock(m_mutex);
        return extractDrivesFromUnitMask(m_excludedMask);
    }

    UpdateDiff update(const std::vector<char>& requestedDrives) {
        uint32_t nextMask = 0u;
        for (char ch : requestedDrives) {
            char up = ch;
            if (up >= 'a' && up <= 'z') up = static_cast<char>(up - 'a' + 'A');
            if (up >= 'A' && up <= 'Z') {
                nextMask |= (1u << (up - 'A'));
            }
        }

        UpdateDiff diff;
        std::filesystem::path pathCopy;
        uint32_t prevMask = 0u;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            prevMask = m_excludedMask;
            m_excludedMask = nextMask;
            pathCopy = m_policyPath;
            diff.current = extractDrivesFromUnitMask(nextMask);
            diff.added = extractDrivesFromUnitMask(nextMask & ~prevMask);
            diff.removed = extractDrivesFromUnitMask(prevMask & ~nextMask);
        }
        if (!pathCopy.empty()) {
            std::error_code ec;
            if (nextMask != prevMask || !std::filesystem::is_regular_file(pathCopy, ec)) {
                diff.persisted = saveToFileAtomic(pathCopy, diff.current);
            } else {
                diff.persisted = true;
            }
        }
        return diff;
    }

    [[nodiscard]] static std::vector<char> loadFromFile(const std::filesystem::path& filePath) {
        std::error_code ec;
        if (filePath.empty() || !std::filesystem::is_regular_file(filePath, ec)) {
            return {};
        }
        std::ifstream ifs(filePath, std::ios::binary);
        if (!ifs.is_open()) return {};
        try {
            const auto doc = nlohmann::json::parse(ifs);
            if (doc.is_object() && doc.contains("excludeDrives")) {
                return normalizeDriveJson(doc["excludeDrives"]);
            }
        } catch (...) {
        }
        return {};
    }

    static bool saveToFileAtomic(const std::filesystem::path& filePath, const std::vector<char>& drives) {
        if (filePath.empty()) return false;
        std::error_code ec;
        if (filePath.has_parent_path()) {
            std::filesystem::create_directories(filePath.parent_path(), ec);
        }

        const nlohmann::json doc = {
            {"version", 1},
            {"excludeDrives", drivesToJsonArray(drives)},
        };
        const std::string payload = doc.dump(2) + "\n";

        const std::wstring tmpName = filePath.filename().wstring() +
            L".tmp." + std::to_wstring(GetCurrentProcessId()) +
            L"." + std::to_wstring(GetCurrentThreadId());
        const std::filesystem::path tmpPath = filePath.parent_path() / tmpName;

        HANDLE hTmp = CreateFileW(
            tmpPath.c_str(),
            GENERIC_WRITE,
            0,
            nullptr,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            nullptr);
        if (hTmp == INVALID_HANDLE_VALUE) {
            return false;
        }
        DWORD written = 0;
        const BOOL writeOk = WriteFile(
            hTmp,
            payload.data(),
            static_cast<DWORD>(payload.size()),
            &written,
            nullptr);
        const BOOL flushOk = writeOk && (written == payload.size()) && FlushFileBuffers(hTmp);
        CloseHandle(hTmp);

        if (!flushOk) {
            DeleteFileW(tmpPath.c_str());
            return false;
        }
        if (!MoveFileExW(tmpPath.c_str(), filePath.c_str(),
                         MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
            DeleteFileW(tmpPath.c_str());
            return false;
        }
        return true;
    }

private:
    mutable std::mutex m_mutex;
    std::filesystem::path m_policyPath;
    uint32_t m_excludedMask = 0u;
};

// ─────────────────────────────────────────────────────────────────────────────
// 3. 卷级独立就绪裁决（Partial-Ready，好盘立即可搜，坏盘绝不连坐）
// ─────────────────────────────────────────────────────────────────────────────

struct VolumeReadinessInfo {
    char driveLetter = 0;
    bool ready = false;
    bool scanning = false;
};

struct PartialQueryReadiness {
    bool allowQuery = false;
    bool partialIndex = false;
    std::vector<char> indexingDrives;
    size_t readyVolumeCount = 0;
    size_t targetVolumeCount = 0;
};

/// 判定查询是否可立即放行：
/// - 卷集合尚未装配完成 -> 拦截（initializing）
/// - 卷集合已装配：
///   * 若目标卷数 > 0 且至少 1 个目标卷已就绪 -> 放行！若仍有目标卷未就绪则置 partialIndex=true 并列出 indexingDrives
///   * 若目标卷数 > 0 且 0 个目标卷就绪 -> 拦截（initializing），并告知未就绪盘符
///   * 若目标卷数 == 0 且无活跃初始扫描 -> 放行（返回空集，不永久卡死）
[[nodiscard]] inline PartialQueryReadiness evaluateQueryReadiness(
    bool parsersAssembled,
    const std::vector<VolumeReadinessInfo>& volumes,
    const std::vector<char>& requestedDrives,
    bool hasActiveInitialWorkers) {
    PartialQueryReadiness result{};

    auto normalizeUpper = [](char ch) noexcept -> char {
        if (ch >= 'a' && ch <= 'z') return static_cast<char>(ch - 'a' + 'A');
        return (ch >= 'A' && ch <= 'Z') ? ch : 0;
    };

    uint32_t reqMask = 0u;
    for (char d : requestedDrives) {
        const char up = normalizeUpper(d);
        if (up != 0) reqMask |= (1u << (up - 'A'));
    }

    uint32_t allIndexingMask = 0u;
    uint32_t targetIndexingMask = 0u;
    for (const auto& v : volumes) {
        const char up = normalizeUpper(v.driveLetter);
        if (up == 0) continue;
        const uint32_t bit = 1u << (up - 'A');
        if (!v.ready) {
            allIndexingMask |= bit;
        }
        if (reqMask != 0u && (reqMask & bit) == 0u) {
            continue;
        }
        ++result.targetVolumeCount;
        if (v.ready) {
            ++result.readyVolumeCount;
        } else {
            targetIndexingMask |= bit;
        }
    }

    if (!parsersAssembled) {
        result.allowQuery = false;
        result.partialIndex = true;
        result.indexingDrives = extractDrivesFromUnitMask(allIndexingMask);
        return result;
    }

    if (result.targetVolumeCount == 0u) {
        result.allowQuery = !hasActiveInitialWorkers;
        result.indexingDrives = extractDrivesFromUnitMask(allIndexingMask);
        result.partialIndex = !result.indexingDrives.empty();
        return result;
    }

    result.allowQuery = (result.readyVolumeCount >= 1u);
    result.indexingDrives = extractDrivesFromUnitMask(targetIndexingMask);
    result.partialIndex = !result.indexingDrives.empty();
    return result;
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. 每卷实时扫描速率 (recordsPerSec) 与预计剩余时间 (etaSeconds)
// ─────────────────────────────────────────────────────────────────────────────

struct ScanRateEta {
    uint64_t recordsPerSec = 0;
    uint64_t etaSeconds = 0;
};

inline constexpr uint64_t kMaxReportedEtaSeconds = 7ULL * 24ULL * 3600ULL;

[[nodiscard]] inline ScanRateEta computeScanRateAndEta(
    uint64_t scannedRecords,
    uint64_t estimatedRecords,
    uint64_t elapsedMs,
    bool done,
    bool buildingHierarchy) noexcept {
    if (done) {
        return ScanRateEta{0u, 0u};
    }

    uint64_t rate = 0u;
    if (elapsedMs >= 200ULL && scannedRecords > 0ULL) {
        const double rawRate =
            (static_cast<double>(scannedRecords) * 1000.0) / static_cast<double>(elapsedMs);
        if (rawRate >= 1.0) {
            rate = static_cast<uint64_t>(std::llround(rawRate));
        } else {
            rate = 1u;
        }
    }

    if (buildingHierarchy) {
        return ScanRateEta{rate, 1u};
    }

    if (rate == 0u || estimatedRecords <= scannedRecords) {
        return ScanRateEta{rate, 0u};
    }

    const uint64_t remaining = estimatedRecords - scannedRecords;
    const double rawEta = std::ceil(static_cast<double>(remaining) / static_cast<double>(rate));
    uint64_t eta = (rawEta < 1.0)
        ? 1u
        : ((rawEta > static_cast<double>(kMaxReportedEtaSeconds))
               ? kMaxReportedEtaSeconds
               : static_cast<uint64_t>(rawEta));
    return ScanRateEta{rate, eta};
}

/// 将 MftParser::ScanPhase 底层枚举值映射为稳定协议字符串
[[nodiscard]] constexpr const char* scanPhaseToString(uint8_t rawPhase) noexcept {
    switch (rawPhase) {
        case 1: return "scanning";
        case 2: return "building";
        case 3: return "syncing";
        case 4: return "loading";
        default: return "idle";
    }
}

/// 将盘符列表转为 26 位掩码（bit 0 = 'A' ... bit 25 = 'Z'）
[[nodiscard]] inline uint32_t drivesToBitmask(const std::vector<char>& drives) noexcept {
    uint32_t mask = 0u;
    for (char ch : drives) {
        const char up = (ch >= 'a' && ch <= 'z') ? static_cast<char>(ch - 'a' + 'A') : ch;
        if (up >= 'A' && up <= 'Z') {
            mask |= (1u << (up - 'A'));
        }
    }
    return mask;
}

/// 生成单卷标准遥测 JSON（供 getDbStats 与 getMemoryStats 共用，SSOT）
[[nodiscard]] inline nlohmann::json makeVolumeTelemetryJson(
    char driveLetter,
    const std::string& labelUtf8,
    const char* phase,
    uint64_t records,
    uint64_t scanned,
    uint64_t estimated,
    bool done,
    bool excluded,
    const char* backend,
    const ScanRateEta& rateEta) {
    return {
        {"drive", std::string(1, driveLetter)},
        {"label", labelUtf8},
        {"phase", phase ? phase : "idle"},
        {"records", records},
        {"scanned", scanned},
        {"estimated", estimated},
        {"recordsPerSec", rateEta.recordsPerSec},
        {"etaSeconds", rateEta.etaSeconds},
        {"done", done},
        {"excluded", excluded},
        {"backend", backend ? backend : "mft_usn"}
    };
}

struct VolumeTelemetrySample {
    char driveLetter = 0;
    std::string labelUtf8;
    uint8_t rawPhase = 0;
    uint64_t records = 0;
    uint64_t scanned = 0;
    uint64_t estimated = 0;
    uint64_t scanStartTickMs = 0;
    bool done = false;
    bool isFallback = false;
};

struct AggregatedVolumeTelemetry {
    uint64_t totalMemRecords = 0;
    uint32_t indexedVolumes = 0;
    uint32_t totalVolumes = 0;
    uint32_t mftDriveCount = 0;
    uint32_t fallbackDriveCount = 0;
    std::string activePhase = "idle";
    std::string activeDrive;
    std::string activeVolumeLabel;
    uint64_t activeScanned = 0;
    uint64_t activeEstimated = 0;
    double weightedProgressSum = 0.0;
    std::vector<char> indexingDrives;
    nlohmann::json volumesJson = nlohmann::json::array();

    [[nodiscard]] const char* indexBackend() const noexcept {
        if (mftDriveCount > 0 && fallbackDriveCount == 0) return "mft_usn";
        if (mftDriveCount == 0 && fallbackDriveCount > 0) return "directory_walk";
        if (mftDriveCount > 0 && fallbackDriveCount > 0) return "mixed";
        return "initializing";
    }

    [[nodiscard]] int computeProgressPercent(bool isIndexing) const noexcept {
        if (!isIndexing) return 100;
        if (totalVolumes > 0) {
            const double aggPct = (weightedProgressSum / static_cast<double>(totalVolumes)) * 100.0;
            return std::clamp(static_cast<int>(std::lround(aggPct)), 1, 99);
        }
        if (activePhase == "building") return 92;
        if (activeEstimated > 0 && activeScanned > 0) {
            const double rawPct = (static_cast<double>(activeScanned) / static_cast<double>(activeEstimated)) * 90.0;
            return std::clamp(static_cast<int>(rawPct), 1, 90);
        }
        return 0;
    }
};

/// 统一聚合全盘卷遥测、速率/ETA、部分就绪盘符与已排除卷清单（供 getDbStats 与 getMemoryStats 共享 SSOT）
[[nodiscard]] inline AggregatedVolumeTelemetry aggregateVolumeTelemetry(
    const std::vector<VolumeTelemetrySample>& samples,
    const std::vector<char>& excludedDrives,
    uint64_t nowTickMs,
    bool searchIndexReady) {
    AggregatedVolumeTelemetry out;
    out.activePhase = searchIndexReady ? "idle" : "starting";
    out.totalVolumes = static_cast<uint32_t>(samples.size());
    for (const auto& s : samples) {
        if (s.isFallback) ++out.fallbackDriveCount;
        else ++out.mftDriveCount;
        const uint64_t elapsedMs =
            (s.scanStartTickMs > 0 && nowTickMs >= s.scanStartTickMs) ? (nowTickMs - s.scanStartTickMs) : 0ULL;
        const auto rateEta = computeScanRateAndEta(s.scanned, s.estimated, elapsedMs, s.done, s.rawPhase == 2u);
        const char* phaseStr = scanPhaseToString(s.rawPhase);

        out.totalMemRecords += s.records;
        if (s.done) {
            ++out.indexedVolumes;
            out.weightedProgressSum += 1.0;
        } else {
            out.indexingDrives.push_back(s.driveLetter);
            if (s.rawPhase == 2u) {
                out.weightedProgressSum += 0.92;
            } else if (s.estimated > 0 && s.scanned > 0) {
                out.weightedProgressSum += std::clamp(
                    (static_cast<double>(s.scanned) / static_cast<double>(s.estimated)) * 0.90, 0.01, 0.90);
            }
        }
        if (s.rawPhase != 0u && out.activeDrive.empty()) {
            out.activePhase = phaseStr;
            out.activeDrive.assign(1, s.driveLetter);
            out.activeVolumeLabel = s.labelUtf8;
            out.activeScanned = s.scanned;
            out.activeEstimated = s.estimated;
        }
        out.volumesJson.push_back(makeVolumeTelemetryJson(
            s.driveLetter, s.labelUtf8, phaseStr, s.records, s.scanned, s.estimated,
            s.done, false, s.isFallback ? "directory_walk" : "mft_usn", rateEta));
    }
    for (char exDrive : excludedDrives) {
        out.volumesJson.push_back(makeVolumeTelemetryJson(
            exDrive, "", "excluded", 0, 0, 0, false, true, "excluded", {}));
    }
    return out;
}

}  // namespace tools3000::service::volume_policy

#endif  // TOOLS3000_SERVICE_VOLUMEINDEXPOLICY_H
