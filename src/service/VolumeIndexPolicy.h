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

#include "../common/VolumeMountPolicy.h"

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
#include <set>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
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

/// 线程安全的每卷 DBT_DEVTYP_HANDLE 通知注册表（同时兼容 SCM 服务与便携隐藏窗口模式，支持盘符卷与无盘符目录挂载卷）
class VolumeNotifyRegistry {
public:
    struct Entry {
        std::string volumeKey;
        char drive = 0;
        HDEVNOTIFY hNotify = nullptr;
        HANDLE hVolume = INVALID_HANDLE_VALUE;
    };

    /// 按统一 volumeKey（盘符如 "D" 或目录挂载卷键）注册 DBT_DEVTYP_HANDLE 移除通知
    HDEVNOTIFY registerVolumeHandleKey(
        HANDLE recipient,
        DWORD flags,
        std::string_view volumeKey,
        HANDLE hVolume,
        char driveLetter = 0) noexcept {
        if (!recipient || hVolume == INVALID_HANDLE_VALUE || hVolume == nullptr) {
            return nullptr;
        }
        const std::string key = normalizeKey(volumeKey, driveLetter);
        if (key.empty()) {
            return nullptr;
        }
        const char upper = (key.size() == 1) ? toUpperDrive(key[0]) : toUpperDrive(driveLetter);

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
            auto it = m_activeByKey.find(key);
            if (it != m_activeByKey.end()) {
                oldNotify = it->second.hNotify;
                it->second = Entry{key, upper, newNotify, hVolume};
            } else {
                m_activeByKey.emplace(key, Entry{key, upper, newNotify, hVolume});
            }
            m_recentlyReleased.erase(key);
        }

        if (oldNotify) {
            UnregisterDeviceNotification(oldNotify);
        }
        return newNotify;
    }

    /// 为打开的卷句柄注册 DBT_DEVTYP_HANDLE 移除通知（锁外调用 Win32 注销，杜绝死锁）
    HDEVNOTIFY registerVolumeHandle(HANDLE recipient, DWORD flags, char driveLetter, HANDLE hVolume) noexcept {
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) return nullptr;
        return registerVolumeHandleKey(recipient, flags, std::string_view(&upper, 1), hVolume, upper);
    }

    /// 收到 DBT_DEVICEQUERYREMOVE 时立刻注销该卷通知，同时短期保留反查映射供
    /// DBT_DEVICEQUERYREMOVEFAILED / DBT_DEVICEREMOVECOMPLETE 解析目标卷键
    bool unregisterVolumeKeyForQueryRemove(std::string_view volumeKey) noexcept {
        const std::string key = normalizeKey(volumeKey, 0);
        if (key.empty()) return false;

        HDEVNOTIFY toUnregister = nullptr;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            auto it = m_activeByKey.find(key);
            if (it != m_activeByKey.end()) {
                toUnregister = it->second.hNotify;
                m_recentlyReleased[key] = it->second;
                m_activeByKey.erase(it);
            }
        }
        if (toUnregister) {
            UnregisterDeviceNotification(toUnregister);
            return true;
        }
        return false;
    }

    bool unregisterDriveForQueryRemove(char driveLetter) noexcept {
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) return false;
        return unregisterVolumeKeyForQueryRemove(std::string_view(&upper, 1));
    }

    /// 彻底注销指定卷键的通知并清理所有反查状态（卸载卷 / 排除索引时调用）
    bool unregisterVolumeKey(std::string_view volumeKey) noexcept {
        const std::string key = normalizeKey(volumeKey, 0);
        if (key.empty()) return false;

        HDEVNOTIFY toUnregister = nullptr;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            auto it = m_activeByKey.find(key);
            if (it != m_activeByKey.end()) {
                toUnregister = it->second.hNotify;
                m_activeByKey.erase(it);
            }
            m_recentlyReleased.erase(key);
        }
        if (toUnregister) {
            UnregisterDeviceNotification(toUnregister);
            return true;
        }
        return false;
    }

    bool unregisterDrive(char driveLetter) noexcept {
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) return false;
        return unregisterVolumeKey(std::string_view(&upper, 1));
    }

    /// 停服时批量注销所有已注册的卷设备通知
    void unregisterAll() noexcept {
        std::vector<HDEVNOTIFY> handles;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            handles.reserve(m_activeByKey.size());
            for (const auto& [key, entry] : m_activeByKey) {
                (void)key;
                if (entry.hNotify) {
                    handles.push_back(entry.hNotify);
                }
            }
            m_activeByKey.clear();
            m_recentlyReleased.clear();
        }
        for (HDEVNOTIFY h : handles) {
            UnregisterDeviceNotification(h);
        }
    }

    /// 从 DEV_BROADCAST_HDR 解析目标卷键列表（兼容盘符卷 "D" 与无盘符目录挂载卷键）
    [[nodiscard]] std::vector<std::string> resolveVolumeKeysFromBroadcast(const DEV_BROADCAST_HDR* hdr) const {
        if (!hdr || hdr->dbch_size < sizeof(DEV_BROADCAST_HDR)) {
            return {};
        }
        if (hdr->dbch_devicetype == DBT_DEVTYP_HANDLE &&
            hdr->dbch_size >= sizeof(DEV_BROADCAST_HANDLE)) {
            const auto* handleEv = reinterpret_cast<const DEV_BROADCAST_HANDLE*>(hdr);
            std::lock_guard<std::mutex> lock(m_mutex);
            if (handleEv->dbch_hdevnotify != nullptr) {
                for (const auto& [key, entry] : m_activeByKey) {
                    if (entry.hNotify == handleEv->dbch_hdevnotify) {
                        return {key};
                    }
                }
                for (const auto& [key, entry] : m_recentlyReleased) {
                    if (entry.hNotify == handleEv->dbch_hdevnotify) {
                        return {key};
                    }
                }
            }
            if (handleEv->dbch_handle != nullptr && handleEv->dbch_handle != INVALID_HANDLE_VALUE) {
                for (const auto& [key, entry] : m_activeByKey) {
                    if (entry.hVolume == handleEv->dbch_handle) {
                        return {key};
                    }
                }
                for (const auto& [key, entry] : m_recentlyReleased) {
                    if (entry.hVolume == handleEv->dbch_handle) {
                        return {key};
                    }
                }
            }
            return {};
        }
        if (hdr->dbch_devicetype == DBT_DEVTYP_VOLUME &&
            hdr->dbch_size >= sizeof(DEV_BROADCAST_VOLUME)) {
            const auto* volEv = reinterpret_cast<const DEV_BROADCAST_VOLUME*>(hdr);
            std::vector<std::string> out;
            for (char d : extractDrivesFromUnitMask(volEv->dbcv_unitmask)) {
                out.emplace_back(1, d);
            }
            return out;
        }
        return {};
    }

    /// 从 DEV_BROADCAST_HDR（支持 DBT_DEVTYP_HANDLE 与 DBT_DEVTYP_VOLUME）解析目标盘符列表
    [[nodiscard]] std::vector<char> resolveDrivesFromBroadcast(const DEV_BROADCAST_HDR* hdr) const {
        std::vector<char> drives;
        for (const auto& k : resolveVolumeKeysFromBroadcast(hdr)) {
            if (k.size() == 1) {
                const char up = toUpperDrive(k[0]);
                if (up != 0) drives.push_back(up);
            }
        }
        return drives;
    }

    [[nodiscard]] size_t activeCount() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_activeByKey.size();
    }

    // 仅供纯内存单元测试注入映射（不触发真实 Win32 PnP API）
    void trackMappingForTest(char driveLetter, HDEVNOTIFY fakeNotify, HANDLE fakeVolume) {
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) return;
        trackKeyMappingForTest(std::string(1, upper), fakeNotify, fakeVolume, upper);
    }

    void trackKeyMappingForTest(
        std::string_view volumeKey,
        HDEVNOTIFY fakeNotify,
        HANDLE fakeVolume,
        char driveLetter = 0) {
        const std::string key = normalizeKey(volumeKey, driveLetter);
        if (key.empty()) return;
        const char upper = (key.size() == 1) ? toUpperDrive(key[0]) : toUpperDrive(driveLetter);
        std::lock_guard<std::mutex> lock(m_mutex);
        m_activeByKey[key] = Entry{key, upper, fakeNotify, fakeVolume};
        m_recentlyReleased.erase(key);
    }

    void markReleasedForQueryRemoveForTest(char driveLetter) {
        const char upper = toUpperDrive(driveLetter);
        if (upper == 0) return;
        markKeyReleasedForQueryRemoveForTest(std::string_view(&upper, 1));
    }

    void markKeyReleasedForQueryRemoveForTest(std::string_view volumeKey) {
        const std::string key = normalizeKey(volumeKey, 0);
        if (key.empty()) return;
        std::lock_guard<std::mutex> lock(m_mutex);
        auto it = m_activeByKey.find(key);
        if (it != m_activeByKey.end()) {
            m_recentlyReleased[key] = it->second;
            m_activeByKey.erase(it);
        }
    }

    void clearForTest() noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_activeByKey.clear();
        m_recentlyReleased.clear();
    }

private:
    static constexpr char toUpperDrive(char ch) noexcept {
        if (ch >= 'a' && ch <= 'z') return static_cast<char>(ch - 'a' + 'A');
        if (ch >= 'A' && ch <= 'Z') return ch;
        return 0;
    }

    static std::string normalizeKey(std::string_view raw, char fallbackDrive) {
        if (!raw.empty()) {
            if (auto norm = tools3000::common::volume_mount::normalizeExcludeVolumeToken(raw)) {
                return *norm;
            }
            return std::string(raw);
        }
        const char up = toUpperDrive(fallbackDrive);
        return (up != 0) ? std::string(1, up) : std::string();
    }

    mutable std::mutex m_mutex;
    std::unordered_map<std::string, Entry> m_activeByKey;
    std::unordered_map<std::string, Entry> m_recentlyReleased;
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

/// 规范化排除卷令牌数组（同时兼容单字母盘符 "D" 与目录挂载路径 "C:\Users\alice\work"）
[[nodiscard]] inline std::vector<std::string> normalizeVolumeTokensJson(const nlohmann::json& raw) {
    std::set<std::string> driveSet;
    std::set<std::string> mountSet;
    auto pushTok = [&](std::string_view sv) {
        if (auto norm = tools3000::common::volume_mount::normalizeExcludeVolumeToken(sv)) {
            if (tools3000::common::volume_mount::isDriveLetterVolumeKey(*norm)) {
                driveSet.insert(std::move(*norm));
            } else {
                mountSet.insert(std::move(*norm));
            }
        }
    };
    if (raw.is_string()) {
        const std::string_view sv = raw.get_ref<const std::string&>();
        size_t pos = 0;
        while (pos < sv.size()) {
            const size_t sep = sv.find_first_of(",;\r\n", pos);
            const std::string_view tok = (sep == std::string_view::npos) ? sv.substr(pos) : sv.substr(pos, sep - pos);
            pushTok(tok);
            if (sep == std::string_view::npos) break;
            pos = sep + 1;
        }
    } else if (raw.is_array()) {
        for (const auto& el : raw) {
            if (el.is_string()) pushTok(el.get_ref<const std::string&>());
        }
    }
    std::vector<std::string> out;
    out.reserve(driveSet.size() + mountSet.size());
    for (const auto& d : driveSet) out.push_back(d);
    for (const auto& m : mountSet) out.push_back(m);
    return out;
}

[[nodiscard]] inline nlohmann::json volumeKeysToJsonArray(const std::vector<std::string>& keys) {
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& k : keys) {
        if (!k.empty()) arr.push_back(k);
    }
    return arr;
}

/// 线程安全且原子落盘的驱动器与目录挂载卷排除索引配置仓（数据库同目录 index_policy.json）
class IndexExcludeStore {
public:
    struct UpdateDiff {
        std::vector<char> current;
        std::vector<char> added;
        std::vector<char> removed;
        std::vector<std::string> currentKeys;
        std::vector<std::string> addedKeys;
        std::vector<std::string> removedKeys;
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
        std::vector<std::string> loadedKeys;
        if (!policyPath.empty()) {
            loadedKeys = loadKeysFromFile(policyPath);
        }
        std::lock_guard<std::mutex> lock(m_mutex);
        m_policyPath = policyPath;
        m_excludedMask = 0u;
        m_excludedMounts.clear();
        for (const auto& k : loadedKeys) {
            if (tools3000::common::volume_mount::isDriveLetterVolumeKey(k)) {
                m_excludedMask |= (1u << (k[0] - 'A'));
            } else if (!k.empty()) {
                m_excludedMounts.insert(k);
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

    [[nodiscard]] bool isExcludedVolume(std::string_view volumeKey, char driveLetter = 0) const {
        if (driveLetter != 0 && isExcluded(driveLetter)) {
            return true;
        }
        if (volumeKey.empty()) return false;
        const auto norm = tools3000::common::volume_mount::normalizeExcludeVolumeToken(volumeKey);
        if (!norm) return false;
        if (tools3000::common::volume_mount::isDriveLetterVolumeKey(*norm)) {
            return isExcluded((*norm)[0]);
        }
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_excludedMounts.find(*norm) != m_excludedMounts.end();
    }

    [[nodiscard]] std::vector<char> getExcludedDrives() const {
        std::lock_guard<std::mutex> lock(m_mutex);
        return extractDrivesFromUnitMask(m_excludedMask);
    }

    [[nodiscard]] std::vector<std::string> getExcludedVolumeKeys() const {
        std::lock_guard<std::mutex> lock(m_mutex);
        return buildOrderedKeysLocked(m_excludedMask, m_excludedMounts);
    }

    UpdateDiff update(const std::vector<char>& requestedDrives) {
        std::vector<std::string> tokens;
        tokens.reserve(requestedDrives.size());
        for (char d : requestedDrives) {
            if ((d >= 'A' && d <= 'Z') || (d >= 'a' && d <= 'z')) {
                const char up = (d >= 'a' && d <= 'z') ? static_cast<char>(d - 'a' + 'A') : d;
                tokens.emplace_back(1, up);
            }
        }
        return updateVolumeKeys(tokens);
    }

    UpdateDiff updateVolumeKeys(const std::vector<std::string>& requestedTokens) {
        uint32_t nextMask = 0u;
        std::set<std::string> nextMounts;
        for (const auto& tok : requestedTokens) {
            if (auto norm = tools3000::common::volume_mount::normalizeExcludeVolumeToken(tok)) {
                if (tools3000::common::volume_mount::isDriveLetterVolumeKey(*norm)) {
                    nextMask |= (1u << ((*norm)[0] - 'A'));
                } else {
                    nextMounts.insert(std::move(*norm));
                }
            }
        }

        UpdateDiff diff;
        std::filesystem::path pathCopy;
        bool changed = false;
        std::vector<std::string> nextMountVec(nextMounts.begin(), nextMounts.end());
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            const uint32_t prevMask = m_excludedMask;
            const std::set<std::string> prevMounts = m_excludedMounts;
            changed = (nextMask != prevMask) || (nextMounts != prevMounts);
            m_excludedMask = nextMask;
            m_excludedMounts = std::move(nextMounts);
            pathCopy = m_policyPath;

            diff.current = extractDrivesFromUnitMask(nextMask);
            diff.added = extractDrivesFromUnitMask(nextMask & ~prevMask);
            diff.removed = extractDrivesFromUnitMask(prevMask & ~nextMask);
            diff.currentKeys = buildOrderedKeysLocked(m_excludedMask, m_excludedMounts);
            for (char d : diff.added) diff.addedKeys.emplace_back(1, d);
            for (const auto& m : m_excludedMounts) {
                if (prevMounts.find(m) == prevMounts.end()) diff.addedKeys.push_back(m);
            }
            for (char d : diff.removed) diff.removedKeys.emplace_back(1, d);
            for (const auto& m : prevMounts) {
                if (m_excludedMounts.find(m) == m_excludedMounts.end()) diff.removedKeys.push_back(m);
            }
        }
        if (!pathCopy.empty()) {
            std::error_code ec;
            if (changed || !std::filesystem::is_regular_file(pathCopy, ec)) {
                diff.persisted = saveToFileAtomic(pathCopy, diff.current, nextMountVec);
            } else {
                diff.persisted = true;
            }
        }
        return diff;
    }

    [[nodiscard]] static std::vector<std::string> loadKeysFromFile(const std::filesystem::path& filePath) {
        std::error_code ec;
        if (filePath.empty() || !std::filesystem::is_regular_file(filePath, ec)) {
            return {};
        }
        std::ifstream ifs(filePath, std::ios::binary);
        if (!ifs.is_open()) return {};
        try {
            const auto doc = nlohmann::json::parse(ifs);
            if (!doc.is_object()) return {};
            nlohmann::json combined = nlohmann::json::array();
            if (doc.contains("excludeDrives")) {
                if (doc["excludeDrives"].is_array()) {
                    for (const auto& el : doc["excludeDrives"]) combined.push_back(el);
                } else if (doc["excludeDrives"].is_string()) {
                    combined.push_back(doc["excludeDrives"]);
                }
            }
            if (doc.contains("excludeVolumes") && doc["excludeVolumes"].is_array()) {
                for (const auto& el : doc["excludeVolumes"]) combined.push_back(el);
            }
            return normalizeVolumeTokensJson(combined);
        } catch (...) {
        }
        return {};
    }

    [[nodiscard]] static std::vector<char> loadFromFile(const std::filesystem::path& filePath) {
        std::vector<char> drives;
        for (const auto& k : loadKeysFromFile(filePath)) {
            if (tools3000::common::volume_mount::isDriveLetterVolumeKey(k)) {
                drives.push_back(k[0]);
            }
        }
        return drives;
    }

    static bool saveToFileAtomic(
        const std::filesystem::path& filePath,
        const std::vector<char>& drives,
        const std::vector<std::string>& excludeVolumes = {}) {
        if (filePath.empty()) return false;
        std::error_code ec;
        if (filePath.has_parent_path()) {
            std::filesystem::create_directories(filePath.parent_path(), ec);
        }

        nlohmann::json doc = {
            {"version", 1},
            {"excludeDrives", drivesToJsonArray(drives)},
        };
        if (!excludeVolumes.empty()) {
            doc["excludeVolumes"] = volumeKeysToJsonArray(excludeVolumes);
        }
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
    static std::vector<std::string> buildOrderedKeysLocked(
        uint32_t driveMask,
        const std::set<std::string>& mounts) {
        std::vector<std::string> out;
        for (char d : extractDrivesFromUnitMask(driveMask)) {
            out.emplace_back(1, d);
        }
        for (const auto& m : mounts) {
            out.push_back(m);
        }
        return out;
    }

    mutable std::mutex m_mutex;
    std::filesystem::path m_policyPath;
    uint32_t m_excludedMask = 0u;
    std::set<std::string> m_excludedMounts;
};

// ─────────────────────────────────────────────────────────────────────────────
// 3. 卷级独立就绪裁决（Partial-Ready，好盘立即可搜，坏盘绝不连坐）
// ─────────────────────────────────────────────────────────────────────────────

struct VolumeReadinessInfo {
    char driveLetter = 0;
    bool ready = false;
    bool scanning = false;
    char hostDriveLetter = 0;
    std::string volumeKey;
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
    bool anyUnreadyAll = false;
    bool anyUnreadyTarget = false;
    for (const auto& v : volumes) {
        const char up = normalizeUpper(v.driveLetter);
        const char hostUp = (up != 0) ? up : normalizeUpper(v.hostDriveLetter);
        const bool isMountVol = (up == 0 && (!v.volumeKey.empty() || hostUp != 0));
        if (up == 0 && !isMountVol) continue;
        const uint32_t matchBit = (hostUp != 0) ? (1u << (hostUp - 'A')) : 0u;
        if (!v.ready) {
            anyUnreadyAll = true;
            if (up != 0) allIndexingMask |= (1u << (up - 'A'));
        }
        if (reqMask != 0u && (matchBit == 0u || (reqMask & matchBit) == 0u)) {
            continue;
        }
        ++result.targetVolumeCount;
        if (v.ready) {
            ++result.readyVolumeCount;
        } else {
            anyUnreadyTarget = true;
            if (up != 0) targetIndexingMask |= (1u << (up - 'A'));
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
        result.partialIndex = anyUnreadyAll || !result.indexingDrives.empty();
        return result;
    }

    result.allowQuery = (result.readyVolumeCount >= 1u);
    result.indexingDrives = extractDrivesFromUnitMask(targetIndexingMask);
    result.partialIndex = anyUnreadyTarget || !result.indexingDrives.empty();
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

/// 生成单卷标准遥测 JSON（供 getDbStats 与 getMemoryStats 共用，SSOT；兼容盘符卷与无盘符目录挂载卷）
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
    const ScanRateEta& rateEta,
    const std::string& mountPathUtf8 = {},
    const std::string& volumeKey = {},
    const std::string& volumeGuidUtf8 = {},
    bool isMountPoint = false) {
    const std::string driveStr = (driveLetter != 0) ? std::string(1, driveLetter) : std::string();
    const std::string resolvedKey = !volumeKey.empty() ? volumeKey : driveStr;
    const std::string resolvedMount = !mountPathUtf8.empty()
        ? mountPathUtf8
        : ((driveLetter != 0) ? (std::string(1, driveLetter) + ":\\") : std::string());
    nlohmann::json obj = {
        {"drive", driveStr},
        {"volumeKey", resolvedKey},
        {"mountPath", resolvedMount},
        {"isMountPoint", isMountPoint},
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
    if (!volumeGuidUtf8.empty()) {
        obj["volumeGuid"] = volumeGuidUtf8;
    }
    return obj;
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
    std::string mountPathUtf8;
    std::string volumeKey;
    std::string volumeGuidUtf8;
    bool isMountPoint = false;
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
    std::vector<std::string> indexingVolumeKeys;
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

/// 统一聚合全盘卷遥测、速率/ETA、部分就绪盘符与已排除卷清单（支持盘符与目录挂载卷）
[[nodiscard]] inline AggregatedVolumeTelemetry aggregateVolumeTelemetry(
    const std::vector<VolumeTelemetrySample>& samples,
    const std::vector<std::string>& excludedVolumeKeys,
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
            if (s.driveLetter != 0) {
                out.indexingDrives.push_back(s.driveLetter);
            }
            if (!s.volumeKey.empty()) {
                out.indexingVolumeKeys.push_back(s.volumeKey);
            } else if (s.driveLetter != 0) {
                out.indexingVolumeKeys.emplace_back(1, s.driveLetter);
            }
            if (s.rawPhase == 2u) {
                out.weightedProgressSum += 0.92;
            } else if (s.estimated > 0 && s.scanned > 0) {
                out.weightedProgressSum += std::clamp(
                    (static_cast<double>(s.scanned) / static_cast<double>(s.estimated)) * 0.90, 0.01, 0.90);
            }
        }
        if (s.rawPhase != 0u && out.activeDrive.empty()) {
            out.activePhase = phaseStr;
            if (s.driveLetter != 0) {
                out.activeDrive.assign(1, s.driveLetter);
            } else if (!s.mountPathUtf8.empty()) {
                out.activeDrive = s.mountPathUtf8;
            } else {
                out.activeDrive = s.volumeKey;
            }
            out.activeVolumeLabel = s.labelUtf8;
            out.activeScanned = s.scanned;
            out.activeEstimated = s.estimated;
        }
        out.volumesJson.push_back(makeVolumeTelemetryJson(
            s.driveLetter, s.labelUtf8, phaseStr, s.records, s.scanned, s.estimated,
            s.done, false, s.isFallback ? "directory_walk" : "mft_usn", rateEta,
            s.mountPathUtf8, s.volumeKey, s.volumeGuidUtf8, s.isMountPoint));
    }
    for (const auto& exKey : excludedVolumeKeys) {
        if (tools3000::common::volume_mount::isDriveLetterVolumeKey(exKey)) {
            out.volumesJson.push_back(makeVolumeTelemetryJson(
                exKey[0], "", "excluded", 0, 0, 0, false, true, "excluded", {},
                std::string(1, exKey[0]) + ":\\", exKey, {}, false));
        } else if (!exKey.empty()) {
            out.volumesJson.push_back(makeVolumeTelemetryJson(
                0, "", "excluded", 0, 0, 0, false, true, "excluded", {},
                exKey, exKey, {}, true));
        }
    }
    return out;
}

/// 向下兼容旧版单字母排除清单签名
[[nodiscard]] inline AggregatedVolumeTelemetry aggregateVolumeTelemetry(
    const std::vector<VolumeTelemetrySample>& samples,
    const std::vector<char>& excludedDrives,
    uint64_t nowTickMs,
    bool searchIndexReady) {
    std::vector<std::string> keys;
    keys.reserve(excludedDrives.size());
    for (char d : excludedDrives) {
        if ((d >= 'A' && d <= 'Z') || (d >= 'a' && d <= 'z')) {
            const char up = (d >= 'a' && d <= 'z') ? static_cast<char>(d - 'a' + 'A') : d;
            keys.emplace_back(1, up);
        }
    }
    return aggregateVolumeTelemetry(samples, keys, nowTickMs, searchIndexReady);
}

}  // namespace tools3000::service::volume_policy

#endif  // TOOLS3000_SERVICE_VOLUMEINDEXPOLICY_H
