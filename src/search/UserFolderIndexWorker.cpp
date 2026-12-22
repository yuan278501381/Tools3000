#include "UserFolderIndexWorker.h"

#include "common/VolumeMountPolicy.h"
#include "common/search_protocol/FolderIndexStore.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <dbt.h>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <chrono>
#include <cwctype>
#include <deque>
#include <unordered_set>

namespace tools3000::search {

namespace vm = tools3000::common::volume_mount;
namespace fi = tools3000::service::folder_index;

namespace {

uint64_t currentEpochSeconds() noexcept {
    const auto now = std::chrono::system_clock::now();
    return static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::seconds>(now.time_since_epoch()).count());
}

uint64_t fileTimeToU64(const FILETIME& ft) noexcept {
    ULARGE_INTEGER uli{};
    uli.LowPart = ft.dwLowDateTime;
    uli.HighPart = ft.dwHighDateTime;
    return uli.QuadPart;
}

std::wstring toLowerWide(std::wstring_view src) {
    std::wstring out;
    out.reserve(src.size());
    for (wchar_t ch : src) {
        if (ch == L'/') ch = L'\\';
        out.push_back(static_cast<wchar_t>(std::towlower(ch)));
    }
    return out;
}

std::wstring normalizeRelativePath(std::wstring_view rawRel) {
    std::wstring out;
    out.reserve(rawRel.size());
    bool prevSlash = false;
    for (wchar_t ch : rawRel) {
        if (ch == L'/') ch = L'\\';
        if (ch == L'\\') {
            if (!out.empty() && !prevSlash) {
                out.push_back(L'\\');
                prevSlash = true;
            }
        } else {
            out.push_back(ch);
            prevSlash = false;
        }
    }
    while (!out.empty() && out.back() == L'\\') {
        out.pop_back();
    }
    return out;
}

std::wstring deriveDefaultDisplayLabel(const std::wstring& normRoot, const std::wstring& remoteUnc) {
    if (vm::isDriveLetterRoot(normRoot)) {
        std::wstring label = vm::formatFolderDisplayPath(normRoot);
        if (!remoteUnc.empty()) {
            std::wstring cleanUnc = remoteUnc;
            while (!cleanUnc.empty() && (cleanUnc.back() == L'\\' || cleanUnc.back() == L'/')) {
                cleanUnc.pop_back();
            }
            const size_t pos = cleanUnc.find_last_of(L"\\/");
            const std::wstring shareName = (pos != std::wstring::npos && pos + 1 < cleanUnc.size())
                ? cleanUnc.substr(pos + 1)
                : cleanUnc;
            if (!shareName.empty()) {
                return shareName + L" (" + label.substr(0, 2) + L")";
            }
        }
        return label;
    }
    std::wstring disp = vm::formatFolderDisplayPath(normRoot);
    const size_t pos = disp.find_last_of(L'\\');
    if (pos != std::wstring::npos && pos + 1 < disp.size()) {
        return disp.substr(pos + 1);
    }
    return disp;
}

/// 构造用于 Win32 文件 API 的长路径前缀形式（本地路径 \\?\X:\...，UNC 路径 \\?\UNC\server\share\...）
std::wstring toWin32LongPath(const std::wstring& normalizedPath) {
    if (normalizedPath.size() < 240) {
        return normalizedPath;
    }
    if (normalizedPath.starts_with(L"\\\\?\\")) {
        return normalizedPath;
    }
    if (vm::isUncNormalizedRoot(normalizedPath)) {
        return L"\\\\?\\UNC\\" + normalizedPath.substr(2);
    }
    if (normalizedPath.size() >= 2 && normalizedPath[1] == L':') {
        return L"\\\\?\\" + normalizedPath;
    }
    return normalizedPath;
}

/// 判定 Win32 错误码是否属于网络断连 / 共享离线范畴（遇到时保留离线缓存并进入重连）
bool isNetworkDisconnectError(DWORD err) noexcept {
    switch (err) {
        case ERROR_NETNAME_DELETED:
        case ERROR_UNEXP_NET_ERR:
        case ERROR_BAD_NETPATH:
        case ERROR_BAD_NET_NAME:
        case ERROR_DEV_NOT_EXIST:
        case ERROR_INVALID_NETNAME:
        case ERROR_NETWORK_UNREACHABLE:
        case ERROR_HOST_UNREACHABLE:
        case ERROR_CONNECTION_ABORTED:
        case ERROR_CONNECTION_REFUSED:
        case ERROR_NET_WRITE_FAULT:
        case ERROR_REM_NOT_LIST:
        case ERROR_REQ_NOT_ACCEP:
        case ERROR_SEM_TIMEOUT:
        case ERROR_PATH_NOT_FOUND:
        case ERROR_NOT_READY:
        case ERROR_NO_NETWORK:
            return true;
        default:
            return false;
    }
}

/// 判定错误码是否为不支持目录实时通知（如部分老旧 Samba / WebDAV / NFS，平滑降级为定时校准）
bool isWatchUnsupportedError(DWORD err) noexcept {
    switch (err) {
        case ERROR_INVALID_FUNCTION:
        case ERROR_NOT_SUPPORTED:
        case ERROR_INVALID_PARAMETER:
            return true;
        default:
            return false;
    }
}

/// 内存目录树：维护 相对路径 <-> 稳定 64-bit ID <-> 父子关系，支撑 O(1) 增量增删改与子树递归删除
class FolderTreeState {
public:
    void clear() {
        m_nextId = 1;
        m_nodes.clear();
        m_pathToId.clear();
        m_children.clear();
    }

    size_t size() const noexcept { return m_nodes.size(); }

    void loadFromSnapshot(const std::vector<fi::ExternalFolderRecord>& records) {
        clear();
        if (records.empty()) return;

        // 1. 先按 ID 建表
        std::unordered_map<uint64_t, fi::ExternalFolderRecord> byId;
        byId.reserve(records.size());
        uint64_t maxId = 0;
        for (const auto& r : records) {
            if (r.id == 0 || r.fileName.empty()) continue;
            byId[r.id] = r;
            if (r.id > maxId) maxId = r.id;
        }
        m_nextId = maxId + 1;

        // 2. 重建每个节点的相对路径（小写键）
        std::unordered_map<uint64_t, std::wstring> relPathCache;
        relPathCache.reserve(byId.size());
        auto buildRelPath = [&](uint64_t id) -> std::wstring {
            auto itCache = relPathCache.find(id);
            if (itCache != relPathCache.end()) return itCache->second;

            std::vector<uint64_t> chain;
            chain.reserve(16);
            uint64_t cur = id;
            std::wstring prefix;
            for (int depth = 0; depth < 256 && cur != 0; ++depth) {
                auto cIt = relPathCache.find(cur);
                if (cIt != relPathCache.end()) {
                    prefix = cIt->second;
                    break;
                }
                if (std::find(chain.begin(), chain.end(), cur) != chain.end()) break;
                auto nIt = byId.find(cur);
                if (nIt == byId.end()) break;
                chain.push_back(cur);
                cur = nIt->second.parentId;
            }
            for (auto rIt = chain.rbegin(); rIt != chain.rend(); ++rIt) {
                const auto& rec = byId[*rIt];
                if (!prefix.empty()) prefix.push_back(L'\\');
                prefix.append(rec.fileName);
                relPathCache[*rIt] = prefix;
            }
            auto finalIt = relPathCache.find(id);
            return (finalIt != relPathCache.end()) ? finalIt->second : std::wstring{};
        };

        m_nodes.reserve(byId.size());
        m_pathToId.reserve(byId.size());
        for (auto& [id, rec] : byId) {
            const std::wstring rel = buildRelPath(id);
            if (rel.empty()) continue;
            const std::wstring key = toLowerWide(rel);
            Node node{};
            node.record = std::move(rec);
            node.relPathLower = key;
            m_children[node.record.parentId].insert(id);
            m_pathToId[key] = id;
            m_nodes.emplace(id, std::move(node));
        }
    }

    std::vector<fi::ExternalFolderRecord> exportRecords() const {
        std::vector<fi::ExternalFolderRecord> out;
        out.reserve(m_nodes.size());
        for (const auto& [id, node] : m_nodes) {
            out.push_back(node.record);
        }
        return out;
    }

    uint64_t findIdByRelPath(std::wstring_view relPath) const {
        const std::wstring norm = normalizeRelativePath(relPath);
        if (norm.empty()) return 0;
        auto it = m_pathToId.find(toLowerWide(norm));
        return (it != m_pathToId.end()) ? it->second : 0ULL;
    }

    /// 插入或更新指定相对路径节点（若已存在则沿用原 ID，否则分配新 ID）
    const fi::ExternalFolderRecord& upsertPath(
        const std::wstring& relPath,
        uint64_t parentId,
        const std::wstring& fileName,
        bool isDir,
        uint32_t attrs,
        uint64_t fileSize,
        uint64_t ctime,
        uint64_t mtime) {
        const std::wstring key = toLowerWide(relPath);
        auto it = m_pathToId.find(key);
        if (it != m_pathToId.end()) {
            const uint64_t id = it->second;
            auto& node = m_nodes[id];
            if (node.record.parentId != parentId) {
                auto pIt = m_children.find(node.record.parentId);
                if (pIt != m_children.end()) pIt->second.erase(id);
                node.record.parentId = parentId;
                m_children[parentId].insert(id);
            }
            node.record.fileName = fileName;
            node.record.isDirectory = isDir;
            node.record.attributes = attrs;
            node.record.fileSize = isDir ? 0ULL : fileSize;
            node.record.creationTime = ctime;
            node.record.lastWriteTime = mtime;
            return node.record;
        }

        const uint64_t id = m_nextId++;
        Node node{};
        node.record.id = id;
        node.record.parentId = parentId;
        node.record.fileName = fileName;
        node.record.isDirectory = isDir;
        node.record.attributes = attrs;
        node.record.fileSize = isDir ? 0ULL : fileSize;
        node.record.creationTime = ctime;
        node.record.lastWriteTime = mtime;
        node.relPathLower = key;

        m_pathToId.emplace(key, id);
        m_children[parentId].insert(id);
        return m_nodes.emplace(id, std::move(node)).first->second.record;
    }

    /// 确保相对路径的全部祖先目录节点都存在，返回其直接父节点 ID（根目录子项返回 0）
    uint64_t ensureAncestorsExist(
        const std::wstring& normRelPath,
        std::vector<fi::ExternalFolderRecord>& outCreatedUpserts) {
        size_t pos = 0;
        uint64_t parentId = 0;
        std::wstring prefix;
        while (true) {
            const size_t slash = normRelPath.find(L'\\', pos);
            if (slash == std::wstring::npos) {
                break;
            }
            const std::wstring seg = normRelPath.substr(pos, slash - pos);
            if (!seg.empty()) {
                if (!prefix.empty()) prefix.push_back(L'\\');
                prefix.append(seg);
                const uint64_t existingId = findIdByRelPath(prefix);
                if (existingId != 0) {
                    parentId = existingId;
                } else {
                    const auto& created = upsertPath(
                        prefix, parentId, seg, /*isDir=*/true,
                        FILE_ATTRIBUTE_DIRECTORY, 0ULL, 0ULL, 0ULL);
                    parentId = created.id;
                    outCreatedUpserts.push_back(created);
                }
            }
            pos = slash + 1;
        }
        return parentId;
    }

    /// 递归删除指定相对路径及其全部后代节点，收集全部被删 ID
    void eraseSubtreeByRelPath(std::wstring_view relPath, std::vector<uint64_t>& outDeletedIds) {
        const uint64_t rootId = findIdByRelPath(relPath);
        if (rootId == 0) return;

        std::vector<uint64_t> stack;
        stack.push_back(rootId);
        while (!stack.empty()) {
            const uint64_t id = stack.back();
            stack.pop_back();
            auto cIt = m_children.find(id);
            if (cIt != m_children.end()) {
                for (uint64_t childId : cIt->second) {
                    stack.push_back(childId);
                }
                m_children.erase(cIt);
            }
            auto nIt = m_nodes.find(id);
            if (nIt != m_nodes.end()) {
                auto pIt = m_children.find(nIt->second.record.parentId);
                if (pIt != m_children.end()) {
                    pIt->second.erase(id);
                }
                m_pathToId.erase(nIt->second.relPathLower);
                m_nodes.erase(nIt);
                outDeletedIds.push_back(id);
            }
        }
    }

private:
    struct Node {
        fi::ExternalFolderRecord record;
        std::wstring relPathLower;
    };

    uint64_t m_nextId = 1;
    std::unordered_map<uint64_t, Node> m_nodes;
    std::unordered_map<std::wstring, uint64_t> m_pathToId;
    std::unordered_map<uint64_t, std::unordered_set<uint64_t>> m_children;
};

nlohmann::json encodeCompactRecordJson(const fi::ExternalFolderRecord& rec) {
    return nlohmann::json::array({
        rec.id,
        rec.parentId,
        vm::wideToUtf8(rec.fileName),
        rec.isDirectory ? 1 : 0,
        rec.attributes,
        rec.isDirectory ? uint64_t{0} : rec.fileSize,
        rec.creationTime,
        rec.lastWriteTime
    });
}

}  // namespace

std::vector<IndexedFolderConfig> parseAndSanitizeIndexedFoldersJson(const nlohmann::json& raw) {
    std::vector<IndexedFolderConfig> out;
    if (!raw.is_array()) return out;

    std::unordered_set<std::string> seenVolKeys;
    for (const auto& item : raw) {
        if (!item.is_object()) continue;
        const std::string rawPathUtf8 = item.value("path", std::string{});
        const std::wstring normRoot = vm::normalizeFolderRoot(vm::utf8ToWide(rawPathUtf8));
        if (normRoot.empty()) continue;

        const std::string volKey = vm::makeExternalFolderVolumeKey(normRoot);
        if (volKey.empty() || !seenVolKeys.insert(volKey).second) continue;

        IndexedFolderConfig cfg{};
        cfg.id = item.value("id", std::string{});
        if (cfg.id.empty()) cfg.id = volKey;
        cfg.path = normRoot;
        cfg.remoteUnc = vm::utf8ToWide(item.value("remoteUnc", std::string{}));
        cfg.isNetworkDrive = item.value("isNetworkDrive", false) || vm::isUncNormalizedRoot(normRoot);
        cfg.displayLabel = vm::utf8ToWide(item.value("displayLabel", std::string{}));
        if (cfg.displayLabel.empty()) {
            cfg.displayLabel = deriveDefaultDisplayLabel(normRoot, cfg.remoteUnc);
        }
        cfg.enabled = item.value("enabled", true);
        cfg.monitorChanges = item.value("monitorChanges", true);
        const int64_t rawInterval = item.value("rescanIntervalMinutes", int64_t{360});
        if (rawInterval <= 0) {
            cfg.rescanIntervalMinutes = 0;
        } else {
            cfg.rescanIntervalMinutes = static_cast<uint32_t>(std::clamp<int64_t>(rawInterval, 5, 10080));
        }
        out.push_back(std::move(cfg));
    }
    return out;
}

nlohmann::json indexedFoldersToJson(const std::vector<IndexedFolderConfig>& configs) {
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& cfg : configs) {
        arr.push_back({
            {"id", cfg.id},
            {"path", vm::wideToUtf8(vm::formatFolderDisplayPath(cfg.path))},
            {"displayLabel", vm::wideToUtf8(cfg.displayLabel)},
            {"remoteUnc", vm::wideToUtf8(cfg.remoteUnc)},
            {"isNetworkDrive", cfg.isNetworkDrive},
            {"enabled", cfg.enabled},
            {"monitorChanges", cfg.monitorChanges},
            {"rescanIntervalMinutes", cfg.rescanIntervalMinutes}
        });
    }
    return arr;
}

nlohmann::json indexedFolderStatusToJson(const IndexedFolderStatus& s) {
    return {
        {"id", s.id},
        {"volumeKey", s.volumeKey},
        {"path", vm::wideToUtf8(vm::formatFolderDisplayPath(s.path))},
        {"displayLabel", vm::wideToUtf8(s.displayLabel)},
        {"remoteUnc", vm::wideToUtf8(s.remoteUnc)},
        {"isNetworkDrive", s.isNetworkDrive},
        {"enabled", s.enabled},
        {"monitorChanges", s.monitorChanges},
        {"rescanIntervalMinutes", s.rescanIntervalMinutes},
        {"online", s.online},
        {"hasCachedIndex", s.hasCachedIndex},
        {"phase", s.phase},
        {"scannedCount", s.scannedCount},
        {"fileCount", s.fileCount},
        {"lastSyncEpochSec", s.lastSyncEpochSec},
        {"lastError", s.lastError}
    };
}

struct UserFolderIndexWorker::FolderRuntime {
    std::string volumeKey;
    mutable std::mutex cfgMutex;
    IndexedFolderConfig config;

    mutable std::mutex statusMutex;
    IndexedFolderStatus status;

    std::atomic<bool> stopRequested{false};
    std::atomic<bool> manualSyncRequested{false};
    std::atomic<bool> deviceChangedRequested{false};
    std::atomic<HANDLE> activeWatchDir{INVALID_HANDLE_VALUE};
    HANDLE wakeEvent = nullptr;
    std::thread workerThread;

    FolderRuntime() {
        wakeEvent = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    }

    ~FolderRuntime() {
        if (wakeEvent) {
            CloseHandle(wakeEvent);
            wakeEvent = nullptr;
        }
    }

    void signalWake() noexcept {
        if (wakeEvent) SetEvent(wakeEvent);
    }

    void requestStop() noexcept {
        stopRequested.store(true, std::memory_order_release);
        HANDLE hDir = activeWatchDir.load(std::memory_order_acquire);
        if (hDir != INVALID_HANDLE_VALUE && hDir != nullptr) {
            CancelIoEx(hDir, nullptr);
        }
        signalWake();
    }

    IndexedFolderConfig getConfigCopy() const {
        std::lock_guard<std::mutex> lk(cfgMutex);
        return config;
    }

    IndexedFolderStatus getStatusCopy() const {
        std::lock_guard<std::mutex> lk(statusMutex);
        return status;
    }
};

UserFolderIndexWorker::UserFolderIndexWorker() = default;

UserFolderIndexWorker::~UserFolderIndexWorker() {
    shutdown();
}

UserFolderIndexWorker& UserFolderIndexWorker::instance() {
    static UserFolderIndexWorker worker;
    return worker;
}

void UserFolderIndexWorker::setSnapshotDirectory(const std::filesystem::path& dir) {
    std::lock_guard<std::mutex> lk(m_mutex);
    m_customSnapshotDir = dir;
}

void UserFolderIndexWorker::setReachabilityProbe(ReachabilityProbeFn probe) {
    std::lock_guard<std::mutex> lk(m_mutex);
    m_reachabilityProbe = std::move(probe);
}

void UserFolderIndexWorker::setTimingsForTesting(
    uint32_t debounceMs,
    std::vector<uint32_t> reconnectBackoffMs,
    uint32_t snapshotFlushDebounceMs) {
    std::lock_guard<std::mutex> lk(m_mutex);
    m_debounceMs = debounceMs;
    if (!reconnectBackoffMs.empty()) {
        m_reconnectBackoffMs = std::move(reconnectBackoffMs);
    }
    m_snapshotFlushDebounceMs = snapshotFlushDebounceMs;
}

std::filesystem::path UserFolderIndexWorker::resolveSnapshotDir() const {
    {
        std::lock_guard<std::mutex> lk(m_mutex);
        if (!m_customSnapshotDir.empty()) {
            return m_customSnapshotDir;
        }
    }
    return tools3000::core::WinUtils::getAppDataDirectory() / L"folder_indexes";
}

bool UserFolderIndexWorker::sendPipeRequest(const nlohmann::json& req, nlohmann::json& resp) const {
    PipeRequestFn sender;
    {
        std::lock_guard<std::mutex> lk(m_mutex);
        sender = m_pipeSender;
    }
    if (!sender) return false;
    try {
        return sender(req, resp);
    } catch (...) {
        return false;
    }
}

bool UserFolderIndexWorker::probePathReachable(const std::wstring& normalizedRoot, std::string& outError) const {
    ReachabilityProbeFn customProbe;
    {
        std::lock_guard<std::mutex> lk(m_mutex);
        customProbe = m_reachabilityProbe;
    }
    if (customProbe) {
        return customProbe(normalizedRoot, outError);
    }
    const std::wstring queryPath = toWin32LongPath(normalizedRoot);
    const DWORD attrs = GetFileAttributesW(queryPath.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES) {
        const DWORD err = GetLastError();
        outError = "win32_err_" + std::to_string(err);
        return false;
    }
    if ((attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
        outError = "not_a_directory";
        return false;
    }
    outError.clear();
    return true;
}

void UserFolderIndexWorker::removeFromServiceAsyncSafe(const std::string& volumeKey, const std::string& folderId) {
    nlohmann::json resp;
    (void)sendPipeRequest({
        {"action", "folderIndexRemove"},
        {"volumeKey", volumeKey},
        {"folderId", folderId}
    }, resp);
}

void UserFolderIndexWorker::stopAndJoinRuntimes(std::vector<std::shared_ptr<FolderRuntime>>& runtimes) {
    for (auto& rt : runtimes) {
        if (rt) rt->requestStop();
    }
    for (auto& rt : runtimes) {
        if (rt && rt->workerThread.joinable()) {
            rt->workerThread.join();
        }
    }
    runtimes.clear();
}

void UserFolderIndexWorker::startRuntimeLocked(const IndexedFolderConfig& cfg) {
    const std::string volKey = vm::makeExternalFolderVolumeKey(cfg.path);
    if (volKey.empty()) return;

    auto rt = std::make_shared<FolderRuntime>();
    rt->volumeKey = volKey;
    rt->config = cfg;
    rt->status.id = cfg.id;
    rt->status.volumeKey = volKey;
    rt->status.path = cfg.path;
    rt->status.displayLabel = cfg.displayLabel;
    rt->status.remoteUnc = cfg.remoteUnc;
    rt->status.isNetworkDrive = cfg.isNetworkDrive;
    rt->status.enabled = cfg.enabled;
    rt->status.monitorChanges = cfg.monitorChanges;
    rt->status.rescanIntervalMinutes = cfg.rescanIntervalMinutes;
    rt->status.phase = "loading_cache";

    m_runtimes[volKey] = rt;
    rt->workerThread = std::thread([this, rt]() {
        runFolderWorkerLoop(rt);
    });
}

void UserFolderIndexWorker::setConfigs(
    const std::vector<IndexedFolderConfig>& configs,
    bool deleteSnapshotsForRemoved) {
    std::vector<std::shared_ptr<FolderRuntime>> toStop;
    std::vector<std::pair<std::string, std::string>> toRemoveFromService;
    std::vector<std::string> snapshotsToDelete;

    {
        std::lock_guard<std::mutex> lk(m_mutex);

        std::unordered_map<std::string, IndexedFolderConfig> nextByKey;
        std::vector<IndexedFolderConfig> sanitized;
        sanitized.reserve(configs.size());
        for (const auto& raw : configs) {
            const std::wstring norm = vm::normalizeFolderRoot(raw.path);
            if (norm.empty()) continue;
            const std::string vk = vm::makeExternalFolderVolumeKey(norm);
            if (vk.empty() || nextByKey.count(vk) > 0) continue;
            IndexedFolderConfig clean = raw;
            clean.path = norm;
            if (clean.id.empty()) clean.id = vk;
            if (clean.displayLabel.empty()) {
                clean.displayLabel = deriveDefaultDisplayLabel(norm, clean.remoteUnc);
            }
            if (vm::isUncNormalizedRoot(norm)) clean.isNetworkDrive = true;
            nextByKey.emplace(vk, clean);
            sanitized.push_back(std::move(clean));
        }

        // 记录从配置列表中彻底移除的条目
        if (deleteSnapshotsForRemoved) {
            for (const auto& prev : m_configs) {
                const std::string prevKey = vm::makeExternalFolderVolumeKey(prev.path);
                if (!prevKey.empty() && nextByKey.find(prevKey) == nextByKey.end()) {
                    snapshotsToDelete.push_back(prevKey);
                    m_cachedStatuses.erase(prevKey);
                }
            }
        }

        m_configs = sanitized;

        // 更新所有禁用或休眠条目的基础状态快照
        for (const auto& cfg : m_configs) {
            const std::string vk = vm::makeExternalFolderVolumeKey(cfg.path);
            auto& st = m_cachedStatuses[vk];
            st.id = cfg.id;
            st.volumeKey = vk;
            st.path = cfg.path;
            st.displayLabel = cfg.displayLabel;
            st.remoteUnc = cfg.remoteUnc;
            st.isNetworkDrive = cfg.isNetworkDrive;
            st.enabled = cfg.enabled;
            st.monitorChanges = cfg.monitorChanges;
            st.rescanIntervalMinutes = cfg.rescanIntervalMinutes;
            if (!cfg.enabled) {
                st.phase = "paused";
                st.online = false;
            } else if (!m_active.load(std::memory_order_acquire) && st.phase.empty()) {
                st.phase = "idle";
            }
        }

        // 仅在活跃态变更工作线程与服务卷，休眠态严守 DEMAND_START 零唤醒！
        if (m_active.load(std::memory_order_acquire) && !m_shuttingDown.load(std::memory_order_acquire)) {
            for (auto it = m_runtimes.begin(); it != m_runtimes.end(); ) {
                auto nextIt = nextByKey.find(it->first);
                if (nextIt == nextByKey.end() || !nextIt->second.enabled) {
                    const std::string vk = it->first;
                    const std::string fid = it->second ? it->second->getConfigCopy().id : vk;
                    if (it->second) {
                        m_cachedStatuses[vk] = it->second->getStatusCopy();
                        m_cachedStatuses[vk].enabled = false;
                        m_cachedStatuses[vk].phase = "paused";
                        toStop.push_back(it->second);
                    }
                    toRemoveFromService.emplace_back(vk, fid);
                    it = m_runtimes.erase(it);
                } else {
                    // 原地热更新已有运行项配置
                    auto& rt = it->second;
                    {
                        std::lock_guard<std::mutex> cfgLk(rt->cfgMutex);
                        rt->config = nextIt->second;
                    }
                    {
                        std::lock_guard<std::mutex> stLk(rt->statusMutex);
                        rt->status.displayLabel = nextIt->second.displayLabel;
                        rt->status.remoteUnc = nextIt->second.remoteUnc;
                        rt->status.monitorChanges = nextIt->second.monitorChanges;
                        rt->status.rescanIntervalMinutes = nextIt->second.rescanIntervalMinutes;
                    }
                    rt->signalWake();
                    ++it;
                }
            }

            for (const auto& cfg : m_configs) {
                if (!cfg.enabled) continue;
                const std::string vk = vm::makeExternalFolderVolumeKey(cfg.path);
                if (m_runtimes.find(vk) == m_runtimes.end()) {
                    startRuntimeLocked(cfg);
                }
            }
        }
    }

    stopAndJoinRuntimes(toStop);
    for (const auto& [vk, fid] : toRemoveFromService) {
        removeFromServiceAsyncSafe(vk, fid);
    }
    if (!snapshotsToDelete.empty()) {
        const auto snapDir = resolveSnapshotDir();
        for (const auto& vk : snapshotsToDelete) {
            (void)fi::deleteFolderSnapshot(fi::snapshotPathForFolder(snapDir, vk));
        }
    }
}

std::vector<IndexedFolderConfig> UserFolderIndexWorker::getConfigs() const {
    std::lock_guard<std::mutex> lk(m_mutex);
    return m_configs;
}

void UserFolderIndexWorker::startDeviceWatcherLocked() {
    if (m_deviceWatcherThread.joinable()) return;
    m_deviceWatcherStop.store(false, std::memory_order_release);
    m_deviceWatcherThread = std::thread([this]() {
        const HINSTANCE hInst = GetModuleHandleW(nullptr);
        constexpr const wchar_t* kClassName = L"Tools3000_UserFolderDeviceWatcher";

        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.hInstance = hInst;
        wc.lpszClassName = kClassName;
        wc.lpfnWndProc = [](HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) -> LRESULT {
            if (msg == WM_NCCREATE) {
                auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
                return TRUE;
            }
            auto* self = reinterpret_cast<UserFolderIndexWorker*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
            if (msg == WM_DEVICECHANGE && self) {
                if (wParam == DBT_DEVICEARRIVAL || wParam == DBT_DEVNODES_CHANGED) {
                    self->notifyDeviceChange();
                }
                return TRUE;
            }
            if (msg == WM_CLOSE) {
                DestroyWindow(hwnd);
                return 0;
            }
            if (msg == WM_DESTROY) {
                PostQuitMessage(0);
                return 0;
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        };
        RegisterClassExW(&wc);

        HWND hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            kClassName,
            L"",
            WS_POPUP,
            0, 0, 0, 0,
            nullptr, nullptr, hInst, this);
        if (!hwnd) return;

        m_deviceWatcherHwnd.store(hwnd, std::memory_order_release);
        if (m_deviceWatcherStop.load(std::memory_order_acquire)) {
            m_deviceWatcherHwnd.store(nullptr, std::memory_order_release);
            DestroyWindow(hwnd);
            return;
        }

        MSG msg{};
        while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        m_deviceWatcherHwnd.store(nullptr, std::memory_order_release);
    });
}

void UserFolderIndexWorker::stopDeviceWatcher() {
    m_deviceWatcherStop.store(true, std::memory_order_release);
    HWND hwnd = static_cast<HWND>(m_deviceWatcherHwnd.exchange(nullptr, std::memory_order_acq_rel));
    if (hwnd) {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
    if (m_deviceWatcherThread.joinable()) {
        m_deviceWatcherThread.join();
    }
}

void UserFolderIndexWorker::activate(PipeRequestFn pipeSender) {
    if (!pipeSender) return;
    std::lock_guard<std::mutex> lk(m_mutex);
    m_pipeSender = std::move(pipeSender);
    m_shuttingDown.store(false, std::memory_order_release);
    const bool alreadyActive = m_active.exchange(true, std::memory_order_acq_rel);

    startDeviceWatcherLocked();

    for (const auto& cfg : m_configs) {
        if (!cfg.enabled) continue;
        const std::string vk = vm::makeExternalFolderVolumeKey(cfg.path);
        if (m_runtimes.find(vk) == m_runtimes.end()) {
            startRuntimeLocked(cfg);
        } else if (alreadyActive) {
            // 若已激活但此前服务曾重启，触发唤醒同步状态
            m_runtimes[vk]->signalWake();
        }
    }
}

bool UserFolderIndexWorker::triggerSyncNow(const std::string& folderIdOrVolumeKey) {
    std::lock_guard<std::mutex> lk(m_mutex);
    if (!m_active.load(std::memory_order_acquire)) return false;

    bool triggered = false;
    for (auto& [vk, rt] : m_runtimes) {
        if (!rt) continue;
        const auto cfg = rt->getConfigCopy();
        if (folderIdOrVolumeKey.empty() ||
            vk == folderIdOrVolumeKey ||
            cfg.id == folderIdOrVolumeKey) {
            rt->manualSyncRequested.store(true, std::memory_order_release);
            rt->signalWake();
            triggered = true;
        }
    }
    return triggered;
}

void UserFolderIndexWorker::notifyDeviceChange() {
    std::lock_guard<std::mutex> lk(m_mutex);
    for (auto& [vk, rt] : m_runtimes) {
        if (!rt) continue;
        rt->deviceChangedRequested.store(true, std::memory_order_release);
        rt->signalWake();
    }
}

std::vector<IndexedFolderStatus> UserFolderIndexWorker::getStatuses() const {
    std::lock_guard<std::mutex> lk(m_mutex);
    std::vector<IndexedFolderStatus> out;
    out.reserve(m_configs.size());
    for (const auto& cfg : m_configs) {
        const std::string vk = vm::makeExternalFolderVolumeKey(cfg.path);
        auto rtIt = m_runtimes.find(vk);
        if (rtIt != m_runtimes.end() && rtIt->second) {
            out.push_back(rtIt->second->getStatusCopy());
            continue;
        }
        auto cacheIt = m_cachedStatuses.find(vk);
        if (cacheIt != m_cachedStatuses.end()) {
            IndexedFolderStatus st = cacheIt->second;
            st.enabled = cfg.enabled;
            if (!cfg.enabled) st.phase = "paused";
            out.push_back(std::move(st));
        } else {
            IndexedFolderStatus st{};
            st.id = cfg.id;
            st.volumeKey = vk;
            st.path = cfg.path;
            st.displayLabel = cfg.displayLabel;
            st.remoteUnc = cfg.remoteUnc;
            st.isNetworkDrive = cfg.isNetworkDrive;
            st.enabled = cfg.enabled;
            st.monitorChanges = cfg.monitorChanges;
            st.rescanIntervalMinutes = cfg.rescanIntervalMinutes;
            st.phase = cfg.enabled ? "idle" : "paused";
            out.push_back(std::move(st));
        }
    }
    return out;
}

nlohmann::json UserFolderIndexWorker::getStatusSnapshotJson() const {
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& st : getStatuses()) {
        arr.push_back(indexedFolderStatusToJson(st));
    }
    return arr;
}

void UserFolderIndexWorker::shutdown() {
    m_shuttingDown.store(true, std::memory_order_release);
    m_active.store(false, std::memory_order_release);

    std::vector<std::shared_ptr<FolderRuntime>> toStop;
    {
        std::lock_guard<std::mutex> lk(m_mutex);
        toStop.reserve(m_runtimes.size());
        for (auto& [vk, rt] : m_runtimes) {
            if (rt) toStop.push_back(std::move(rt));
        }
        m_runtimes.clear();
        m_pipeSender = nullptr;
    }

    stopAndJoinRuntimes(toStop);
    stopDeviceWatcher();
}

void UserFolderIndexWorker::runFolderWorkerLoop(const std::shared_ptr<FolderRuntime>& rt) {
    if (!rt) return;

    const auto snapDir = resolveSnapshotDir();
    const auto snapPath = fi::snapshotPathForFolder(snapDir, rt->volumeKey);

    FolderTreeState tree;
    bool hasCachedIndex = false;
    uint64_t lastSyncEpochSec = 0;

    auto updateStatus = [&](bool online,
                            bool cached,
                            const std::string& phase,
                            uint64_t scannedCount,
                            uint64_t fileCount,
                            uint64_t syncEpoch,
                            const std::string& lastErr) {
        std::lock_guard<std::mutex> lk(rt->statusMutex);
        rt->status.online = online;
        rt->status.hasCachedIndex = cached;
        rt->status.phase = phase;
        rt->status.scannedCount = scannedCount;
        rt->status.fileCount = fileCount;
        if (syncEpoch > 0) rt->status.lastSyncEpochSec = syncEpoch;
        rt->status.lastError = lastErr;
    };

    auto pushStateToService = [&](const IndexedFolderConfig& cfg,
                                  bool online,
                                  const std::string& phase,
                                  uint64_t scannedCount,
                                  uint64_t syncEpoch,
                                  const std::string& lastErr) {
        nlohmann::json resp;
        (void)sendPipeRequest({
            {"action", "folderIndexSetState"},
            {"folderId", cfg.id},
            {"volumeKey", rt->volumeKey},
            {"rootPath", vm::wideToUtf8(cfg.path)},
            {"displayLabel", vm::wideToUtf8(cfg.displayLabel)},
            {"remoteUnc", vm::wideToUtf8(cfg.remoteUnc)},
            {"isNetworkDrive", cfg.isNetworkDrive},
            {"online", online},
            {"phase", phase},
            {"scannedCount", scannedCount},
            {"lastSyncEpochSec", syncEpoch},
            {"lastError", lastErr}
        }, resp);
    };

    // 分块将整棵目录树推送至 Tools3000_Service（每帧严格控制 <= kMaxChunkPayloadBytes，远低于 1MB 上限）
    auto pushFullTreeToService = [&](const IndexedFolderConfig& cfg,
                                     const std::vector<fi::ExternalFolderRecord>& records,
                                     bool online,
                                     uint64_t syncEpoch) -> bool {
        const uint64_t syncToken = GetTickCount64() ^ (static_cast<uint64_t>(records.size()) << 24);
        nlohmann::json resp;
        const bool beginOk = sendPipeRequest({
            {"action", "folderIndexBegin"},
            {"folderId", cfg.id},
            {"volumeKey", rt->volumeKey},
            {"rootPath", vm::wideToUtf8(cfg.path)},
            {"displayLabel", vm::wideToUtf8(cfg.displayLabel)},
            {"remoteUnc", vm::wideToUtf8(cfg.remoteUnc)},
            {"isNetworkDrive", cfg.isNetworkDrive},
            {"online", online},
            {"lastSyncEpochSec", syncEpoch},
            {"totalExpectedRecords", records.size()},
            {"syncToken", syncToken}
        }, resp);
        if (!beginOk || !resp.value("success", false)) {
            return false;
        }

        nlohmann::json batch = nlohmann::json::array();
        size_t estimatedBytes = 128;
        auto flushChunk = [&]() -> bool {
            if (batch.empty()) return true;
            nlohmann::json chunkResp;
            const bool ok = sendPipeRequest({
                {"action", "folderIndexChunk"},
                {"folderId", cfg.id},
                {"volumeKey", rt->volumeKey},
                {"syncToken", syncToken},
                {"records", std::move(batch)}
            }, chunkResp);
            batch = nlohmann::json::array();
            estimatedBytes = 128;
            return ok && chunkResp.value("success", false);
        };

        for (const auto& rec : records) {
            if (rt->stopRequested.load(std::memory_order_acquire)) return false;
            nlohmann::json encoded = encodeCompactRecordJson(rec);
            const size_t approxSize = 72u + rec.fileName.size() * 3u;
            if (!batch.empty() && (estimatedBytes + approxSize >= kMaxChunkPayloadBytes || batch.size() >= 2500u)) {
                if (!flushChunk()) return false;
            }
            batch.push_back(std::move(encoded));
            estimatedBytes += approxSize;
        }
        if (!flushChunk()) return false;

        nlohmann::json commitResp;
        const bool commitOk = sendPipeRequest({
            {"action", "folderIndexCommit"},
            {"folderId", cfg.id},
            {"volumeKey", rt->volumeKey},
            {"syncToken", syncToken},
            {"online", online},
            {"lastSyncEpochSec", syncEpoch}
        }, commitResp);
        return commitOk && commitResp.value("success", false);
    };

    // 分块发送增量 delta（遵守单帧 < 384KB）
    auto pushDeltaToService = [&](const IndexedFolderConfig& cfg,
                                  const std::vector<uint64_t>& deletes,
                                  const std::vector<fi::ExternalFolderRecord>& upserts,
                                  uint64_t syncEpoch) -> bool {
        if (deletes.empty() && upserts.empty()) return true;

        size_t delIdx = 0;
        size_t upsIdx = 0;
        while (delIdx < deletes.size() || upsIdx < upserts.size()) {
            if (rt->stopRequested.load(std::memory_order_acquire)) return false;
            nlohmann::json delArr = nlohmann::json::array();
            nlohmann::json upsArr = nlohmann::json::array();
            size_t estBytes = 256;

            while (delIdx < deletes.size() && estBytes + 24 < kMaxChunkPayloadBytes && delArr.size() < 4000u) {
                delArr.push_back(deletes[delIdx++]);
                estBytes += 20;
            }
            while (upsIdx < upserts.size() && upsArr.size() < 2000u) {
                const auto& rec = upserts[upsIdx];
                const size_t approx = 72u + rec.fileName.size() * 3u;
                if ((!upsArr.empty() || !delArr.empty()) && estBytes + approx >= kMaxChunkPayloadBytes) {
                    break;
                }
                upsArr.push_back(encodeCompactRecordJson(rec));
                estBytes += approx;
                ++upsIdx;
            }

            nlohmann::json resp;
            const bool ok = sendPipeRequest({
                {"action", "folderIndexDelta"},
                {"folderId", cfg.id},
                {"volumeKey", rt->volumeKey},
                {"rootPath", vm::wideToUtf8(cfg.path)},
                {"displayLabel", vm::wideToUtf8(cfg.displayLabel)},
                {"remoteUnc", vm::wideToUtf8(cfg.remoteUnc)},
                {"isNetworkDrive", cfg.isNetworkDrive},
                {"online", true},
                {"lastSyncEpochSec", syncEpoch},
                {"deletes", std::move(delArr)},
                {"upserts", std::move(upsArr)}
            }, resp);
            if (!ok || !resp.value("success", false)) {
                return false;
            }
        }
        return true;
    };

    auto persistTreeSnapshot = [&](const IndexedFolderConfig& cfg, uint64_t syncEpoch) {
        fi::ExternalFolderSnapshot snap{};
        snap.folderId = cfg.id;
        snap.rootPath = cfg.path;
        snap.displayLabel = cfg.displayLabel;
        snap.remoteUnc = cfg.remoteUnc;
        snap.isNetworkDrive = cfg.isNetworkDrive;
        snap.lastSyncEpochSec = syncEpoch;
        snap.records = tree.exportRecords();
        (void)fi::saveFolderSnapshot(snapPath, snap);
    };

    // ── Step A: 优先加载本地独立二进制快照 (.t3kfidx)，实现断网秒搜离线缓存 ──────
    {
        const auto cfg = rt->getConfigCopy();
        fi::ExternalFolderSnapshot cachedSnap{};
        if (fi::loadFolderSnapshot(snapPath, cachedSnap)) {
            tree.loadFromSnapshot(cachedSnap.records);
            hasCachedIndex = true;
            lastSyncEpochSec = cachedSnap.lastSyncEpochSec;
            const auto exported = tree.exportRecords();
            (void)pushFullTreeToService(cfg, exported, /*online=*/false, lastSyncEpochSec);
            updateStatus(/*online=*/false, /*cached=*/true, "offline_cached",
                         exported.size(), exported.size(), lastSyncEpochSec, {});
            spdlog::info("Restored cached folder index {} from disk ({} records)",
                         rt->volumeKey, exported.size());
        }
    }

    // 低打扰单趟全量目录扫描（FindFirstFileExW + FindExInfoBasic + LARGE_FETCH，跳过重解析点）
    enum class ScanOutcome : uint8_t {
        Succeeded,
        Aborted,
        NetworkLost
    };
    auto scanFullFolder = [&](const IndexedFolderConfig& cfg,
                              FolderTreeState& outTree,
                              std::string& outErr) -> ScanOutcome {
        outTree.clear();
        struct PendingDir {
            std::wstring relPath;  // 根目录为空串
            uint64_t id = 0;
        };
        std::deque<PendingDir> queue;
        queue.push_back(PendingDir{L"", 0});

        uint64_t scanned = 0;
        uint32_t dirsVisited = 0;
        bool useLargeFetch = true;

        while (!queue.empty()) {
            if (rt->stopRequested.load(std::memory_order_acquire)) {
                return ScanOutcome::Aborted;
            }
            PendingDir cur = std::move(queue.front());
            queue.pop_front();

            std::wstring dirFull = cfg.path;
            if (!cur.relPath.empty()) {
                dirFull.append(cur.relPath);
                dirFull.push_back(L'\\');
            }
            const std::wstring pattern = toWin32LongPath(dirFull + L"*");

            WIN32_FIND_DATAW ffd{};
            HANDLE hFind = FindFirstFileExW(
                pattern.c_str(),
                FindExInfoBasic,
                &ffd,
                FindExSearchNameMatch,
                nullptr,
                useLargeFetch ? FIND_FIRST_EX_LARGE_FETCH : 0);
            if (hFind == INVALID_HANDLE_VALUE) {
                const DWORD err = GetLastError();
                if (useLargeFetch && (err == ERROR_INVALID_PARAMETER || err == ERROR_NOT_SUPPORTED)) {
                    useLargeFetch = false;
                    hFind = FindFirstFileExW(
                        pattern.c_str(), FindExInfoBasic, &ffd, FindExSearchNameMatch, nullptr, 0);
                }
                if (hFind == INVALID_HANDLE_VALUE) {
                    const DWORD finalErr = GetLastError();
                    if (cur.id == 0 && isNetworkDisconnectError(finalErr)) {
                        outErr = "scan_root_err_" + std::to_string(finalErr);
                        return ScanOutcome::NetworkLost;
                    }
                    if (isNetworkDisconnectError(finalErr) && cfg.isNetworkDrive) {
                        outErr = "scan_net_err_" + std::to_string(finalErr);
                        return ScanOutcome::NetworkLost;
                    }
                    // 单个无权限子目录跳过，不中断全局扫描
                    continue;
                }
            }

            do {
                if (rt->stopRequested.load(std::memory_order_acquire)) {
                    FindClose(hFind);
                    return ScanOutcome::Aborted;
                }
                if (ffd.cFileName[0] == L'.' &&
                    (ffd.cFileName[1] == L'\0' || (ffd.cFileName[1] == L'.' && ffd.cFileName[2] == L'\0'))) {
                    continue;
                }

                const bool isDir = (ffd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                const bool isReparse = (ffd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                const std::wstring name(ffd.cFileName);
                const std::wstring childRel = cur.relPath.empty() ? name : (cur.relPath + L"\\" + name);
                const uint64_t fSize = isDir
                    ? 0ULL
                    : ((static_cast<uint64_t>(ffd.nFileSizeHigh) << 32) | static_cast<uint64_t>(ffd.nFileSizeLow));

                const auto& rec = outTree.upsertPath(
                    childRel,
                    cur.id,
                    name,
                    isDir,
                    ffd.dwFileAttributes,
                    fSize,
                    fileTimeToU64(ffd.ftCreationTime),
                    fileTimeToU64(ffd.ftLastWriteTime));
                ++scanned;

                // 自动跳过目录重解析点 / 符号链接，防止 Linux NAS 符号链接环路导致死循环
                if (isDir && !isReparse) {
                    queue.push_back(PendingDir{childRel, rec.id});
                }

                if ((scanned & 0x7FFu) == 0) {
                    std::lock_guard<std::mutex> stLk(rt->statusMutex);
                    rt->status.scannedCount = scanned;
                }
            } while (FindNextFileW(hFind, &ffd));

            const DWORD loopErr = GetLastError();
            FindClose(hFind);
            if (loopErr != ERROR_NO_MORE_FILES && isNetworkDisconnectError(loopErr) && cfg.isNetworkDrive) {
                outErr = "scan_next_err_" + std::to_string(loopErr);
                return ScanOutcome::NetworkLost;
            }

            // 低打扰温和节流：避免打满千兆局域网/Wi-Fi 与 NAS 机械硬盘阵列队列
            ++dirsVisited;
            if (cfg.isNetworkDrive) {
                if ((dirsVisited & 0x0Fu) == 0) {
                    Sleep(1);
                }
            } else if ((dirsVisited & 0x3Fu) == 0) {
                SwitchToThread();
            }
        }
        return ScanOutcome::Succeeded;
    };

    // 对防抖后的增量变更路径进行精准子树同步（支持新增/修改/删除/目录重命名）
    auto reconcilePendingPaths = [&](const IndexedFolderConfig& cfg,
                                     const std::vector<std::wstring>& relPaths,
                                     std::vector<uint64_t>& outDeletes,
                                     std::vector<fi::ExternalFolderRecord>& outUpserts,
                                     bool& outNetworkLost) {
        outNetworkLost = false;
        std::unordered_set<std::wstring> dedupKeys;
        std::vector<std::wstring> uniquePaths;
        uniquePaths.reserve(relPaths.size());
        for (const auto& p : relPaths) {
            const std::wstring norm = normalizeRelativePath(p);
            if (norm.empty()) continue;
            const std::wstring key = toLowerWide(norm);
            if (dedupKeys.insert(key).second) {
                uniquePaths.push_back(norm);
            }
        }

        // 先按路径长度排序，避免先处理子节点再处理已删除父目录
        std::sort(uniquePaths.begin(), uniquePaths.end(), [](const std::wstring& a, const std::wstring& b) {
            return a.size() < b.size();
        });

        for (const auto& rel : uniquePaths) {
            if (rt->stopRequested.load(std::memory_order_acquire)) return;

            const std::wstring full = toWin32LongPath(cfg.path + rel);
            WIN32_FILE_ATTRIBUTE_DATA attr{};
            if (!GetFileAttributesExW(full.c_str(), GetFileExInfoStandard, &attr)) {
                const DWORD err = GetLastError();
                if (err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND) {
                    // 注意：如果根路径本身已不可达，则是网络断开而非文件删除！绝不误删缓存！
                    std::string rootErr;
                    if (cfg.isNetworkDrive && !probePathReachable(cfg.path, rootErr)) {
                        outNetworkLost = true;
                        return;
                    }
                    tree.eraseSubtreeByRelPath(rel, outDeletes);
                } else if (isNetworkDisconnectError(err)) {
                    outNetworkLost = true;
                    return;
                }
                continue;
            }

            const bool isDir = (attr.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
            const bool isReparse = (attr.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
            const size_t slashPos = rel.rfind(L'\\');
            const std::wstring leafName = (slashPos == std::wstring::npos) ? rel : rel.substr(slashPos + 1);
            const uint64_t parentId = tree.ensureAncestorsExist(rel, outUpserts);
            const uint64_t fSize = isDir
                ? 0ULL
                : ((static_cast<uint64_t>(attr.nFileSizeHigh) << 32) | static_cast<uint64_t>(attr.nFileSizeLow));

            const bool existedBefore = (tree.findIdByRelPath(rel) != 0);
            const auto& nodeRec = tree.upsertPath(
                rel,
                parentId,
                leafName,
                isDir,
                attr.dwFileAttributes,
                fSize,
                fileTimeToU64(attr.ftCreationTime),
                fileTimeToU64(attr.ftLastWriteTime));
            outUpserts.push_back(nodeRec);

            // 若是新建或重命名迁入的目录（且非符号链接），顺带递归扫描该子树补齐子文件
            if (isDir && !isReparse && !existedBefore) {
                std::deque<std::pair<std::wstring, uint64_t>> subQ;
                subQ.emplace_back(rel, nodeRec.id);
                while (!subQ.empty() && !rt->stopRequested.load(std::memory_order_acquire)) {
                    auto [subRel, subId] = std::move(subQ.front());
                    subQ.pop_front();
                    const std::wstring subPat = toWin32LongPath(cfg.path + subRel + L"\\*");
                    WIN32_FIND_DATAW ffd{};
                    HANDLE hFind = FindFirstFileExW(
                        subPat.c_str(), FindExInfoBasic, &ffd, FindExSearchNameMatch, nullptr, 0);
                    if (hFind == INVALID_HANDLE_VALUE) continue;
                    do {
                        if (ffd.cFileName[0] == L'.' &&
                            (ffd.cFileName[1] == L'\0' || (ffd.cFileName[1] == L'.' && ffd.cFileName[2] == L'\0'))) {
                            continue;
                        }
                        const bool cIsDir = (ffd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                        const bool cReparse = (ffd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                        const std::wstring cName(ffd.cFileName);
                        const std::wstring cRel = subRel + L"\\" + cName;
                        const uint64_t cSize = cIsDir
                            ? 0ULL
                            : ((static_cast<uint64_t>(ffd.nFileSizeHigh) << 32) | static_cast<uint64_t>(ffd.nFileSizeLow));
                        const auto& cRec = tree.upsertPath(
                            cRel, subId, cName, cIsDir, ffd.dwFileAttributes, cSize,
                            fileTimeToU64(ffd.ftCreationTime), fileTimeToU64(ffd.ftLastWriteTime));
                        outUpserts.push_back(cRec);
                        if (cIsDir && !cReparse) {
                            subQ.emplace_back(cRel, cRec.id);
                        }
                    } while (FindNextFileW(hFind, &ffd));
                    FindClose(hFind);
                }
            }
        }
    };

    size_t backoffIndex = 0;

    // ── 主状态机循环：探测连通 -> 校准扫描 -> 实时监听 + 定时兜底 -> 断线离线保留重连 ──
    while (!rt->stopRequested.load(std::memory_order_acquire)) {
        const auto cfg = rt->getConfigCopy();
        std::string probeErr;

        // Step B: 连通性探测 + 离线指数退避等待
        if (!probePathReachable(cfg.path, probeErr)) {
            const std::string phase = "offline_cached";
            updateStatus(/*online=*/false, hasCachedIndex, phase,
                         tree.size(), tree.size(), lastSyncEpochSec, probeErr);
            pushStateToService(cfg, /*online=*/false, phase, tree.size(), lastSyncEpochSec, probeErr);

            uint32_t waitMs = 5000u;
            {
                std::lock_guard<std::mutex> lk(m_mutex);
                if (!m_reconnectBackoffMs.empty()) {
                    const size_t idx = (std::min)(backoffIndex, m_reconnectBackoffMs.size() - 1);
                    waitMs = m_reconnectBackoffMs[idx];
                }
            }
            ++backoffIndex;

            const DWORD wr = WaitForSingleObject(rt->wakeEvent, waitMs);
            if (rt->stopRequested.load(std::memory_order_acquire)) break;
            if (wr == WAIT_OBJECT_0 &&
                (rt->deviceChangedRequested.exchange(false, std::memory_order_acq_rel) ||
                 rt->manualSyncRequested.exchange(false, std::memory_order_acq_rel))) {
                backoffIndex = 0;  // 设备到达或手动同步立即清零退避
            }
            continue;
        }

        backoffIndex = 0;
        rt->manualSyncRequested.store(false, std::memory_order_release);
        rt->deviceChangedRequested.store(false, std::memory_order_release);

        // Step C: 全量 / 校准扫描
        updateStatus(/*online=*/true, hasCachedIndex, "scanning", 0, tree.size(), lastSyncEpochSec, {});
        pushStateToService(cfg, /*online=*/true, "scanning", 0, lastSyncEpochSec, {});

        FolderTreeState freshTree;
        std::string scanErr;
        const ScanOutcome outcome = scanFullFolder(cfg, freshTree, scanErr);
        if (outcome == ScanOutcome::Aborted) {
            break;
        }
        if (outcome == ScanOutcome::NetworkLost) {
            // 扫描中途断网：绝不覆盖/清空原有缓存索引！
            updateStatus(/*online=*/false, hasCachedIndex, "offline_cached",
                         tree.size(), tree.size(), lastSyncEpochSec, scanErr);
            pushStateToService(cfg, /*online=*/false, "offline_cached", tree.size(), lastSyncEpochSec, scanErr);
            continue;
        }

        tree = std::move(freshTree);
        hasCachedIndex = true;
        lastSyncEpochSec = currentEpochSeconds();
        const auto exported = tree.exportRecords();

        persistTreeSnapshot(cfg, lastSyncEpochSec);
        const bool syncedToService = pushFullTreeToService(cfg, exported, /*online=*/true, lastSyncEpochSec);
        if (!syncedToService) {
            spdlog::warn("Failed to sync folder index {} to search service (will retry)", rt->volumeKey);
        }

        updateStatus(/*online=*/true, /*cached=*/true, "watching",
                     exported.size(), exported.size(), lastSyncEpochSec, {});
        spdlog::info("Indexed folder {}: {} records synced (network={})",
                     rt->volumeKey, exported.size(), cfg.isNetworkDrive ? "true" : "false");

        // Step D: Overlapped ReadDirectoryChangesW 实时监听 + 300ms 防抖批合并 + 定时校准
        const uint64_t syncCompletedTick = GetTickCount64();
        HANDLE hDir = INVALID_HANDLE_VALUE;
        HANDLE hIoEvent = nullptr;
        bool watchActive = false;
        OVERLAPPED ov{};
        std::vector<BYTE> notifyBuf(64u * 1024u);
        bool ioPending = false;

        auto openWatchIfNeeded = [&](const IndexedFolderConfig& liveCfg) {
            if (!liveCfg.monitorChanges || watchActive) return;
            const std::wstring dirPath = toWin32LongPath(liveCfg.path);
            hDir = CreateFileW(
                dirPath.c_str(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                nullptr,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                nullptr);
            if (hDir == INVALID_HANDLE_VALUE) {
                const DWORD err = GetLastError();
                if (!isWatchUnsupportedError(err) && isNetworkDisconnectError(err)) {
                    spdlog::warn("Folder watch open failed with network error {} on {}", err, rt->volumeKey);
                }
                return;
            }
            hIoEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
            if (!hIoEvent) {
                CloseHandle(hDir);
                hDir = INVALID_HANDLE_VALUE;
                return;
            }
            rt->activeWatchDir.store(hDir, std::memory_order_release);
            watchActive = true;
        };

        auto closeWatchHandles = [&]() {
            if (hDir != INVALID_HANDLE_VALUE) {
                CancelIoEx(hDir, nullptr);
                if (ioPending && hIoEvent) {
                    DWORD dummy = 0;
                    GetOverlappedResult(hDir, &ov, &dummy, TRUE);
                }
                rt->activeWatchDir.store(INVALID_HANDLE_VALUE, std::memory_order_release);
                CloseHandle(hDir);
                hDir = INVALID_HANDLE_VALUE;
            }
            if (hIoEvent) {
                CloseHandle(hIoEvent);
                hIoEvent = nullptr;
            }
            watchActive = false;
            ioPending = false;
        };

        auto issueReadChanges = [&]() -> DWORD {
            if (!watchActive || hDir == INVALID_HANDLE_VALUE || !hIoEvent) return ERROR_INVALID_HANDLE;
            ResetEvent(hIoEvent);
            ov = OVERLAPPED{};
            ov.hEvent = hIoEvent;
            constexpr DWORD kNotifyFilter =
                FILE_NOTIFY_CHANGE_FILE_NAME |
                FILE_NOTIFY_CHANGE_DIR_NAME |
                FILE_NOTIFY_CHANGE_SIZE |
                FILE_NOTIFY_CHANGE_LAST_WRITE;
            const BOOL ok = ReadDirectoryChangesW(
                hDir,
                notifyBuf.data(),
                static_cast<DWORD>(notifyBuf.size()),
                TRUE,
                kNotifyFilter,
                nullptr,
                &ov,
                nullptr);
            if (!ok) {
                const DWORD err = GetLastError();
                if (err != ERROR_IO_PENDING) {
                    return err;
                }
            }
            ioPending = true;
            return ERROR_SUCCESS;
        };

        openWatchIfNeeded(cfg);
        bool needRescan = false;
        bool lostNetwork = false;
        if (watchActive) {
            const DWORD issueErr = issueReadChanges();
            if (issueErr != ERROR_SUCCESS) {
                if (isWatchUnsupportedError(issueErr)) {
                    closeWatchHandles();
                } else {
                    lostNetwork = isNetworkDisconnectError(issueErr);
                    closeWatchHandles();
                }
            }
        }

        std::vector<std::wstring> pendingRelPaths;
        uint64_t debounceDeadlineTick = 0;
        bool snapshotDirty = false;
        uint64_t snapshotFlushDeadlineTick = 0;

        while (!rt->stopRequested.load(std::memory_order_acquire) && !needRescan && !lostNetwork) {
            const auto liveCfg = rt->getConfigCopy();
            const uint64_t nowTick = GetTickCount64();

            uint32_t curDebounceMs = kDefaultDebounceMs;
            uint32_t curSnapFlushMs = 8000u;
            {
                std::lock_guard<std::mutex> lk(m_mutex);
                curDebounceMs = m_debounceMs;
                curSnapFlushMs = m_snapshotFlushDebounceMs;
            }

            // 计算下次等待超时（防抖到期 / 脏快照落盘 / 定时兜底校准 / 离线心跳检查）
            DWORD waitMs = 2000u;
            if (!pendingRelPaths.empty() && debounceDeadlineTick > 0) {
                waitMs = (nowTick >= debounceDeadlineTick)
                    ? 0u
                    : static_cast<DWORD>((std::min<uint64_t>)(waitMs, debounceDeadlineTick - nowTick));
            }
            if (snapshotDirty && snapshotFlushDeadlineTick > 0) {
                const DWORD snapRemain = (nowTick >= snapshotFlushDeadlineTick)
                    ? 0u
                    : static_cast<DWORD>((std::min<uint64_t>)(waitMs, snapshotFlushDeadlineTick - nowTick));
                waitMs = (std::min)(waitMs, snapRemain);
            }
            if (liveCfg.rescanIntervalMinutes > 0) {
                const uint64_t intervalMs = static_cast<uint64_t>(liveCfg.rescanIntervalMinutes) * 60ULL * 1000ULL;
                if (nowTick >= syncCompletedTick + intervalMs) {
                    needRescan = true;
                    break;
                }
                const uint64_t remain = (syncCompletedTick + intervalMs) - nowTick;
                waitMs = static_cast<DWORD>((std::min<uint64_t>)(waitMs, remain));
            }

            HANDLE waitHandles[2] = {rt->wakeEvent, hIoEvent};
            const DWORD handleCount = (watchActive && ioPending && hIoEvent) ? 2u : 1u;
            const DWORD wr = WaitForMultipleObjects(handleCount, waitHandles, FALSE, waitMs);

            if (rt->stopRequested.load(std::memory_order_acquire)) break;

            if (wr == WAIT_OBJECT_0) {
                if (rt->manualSyncRequested.exchange(false, std::memory_order_acq_rel)) {
                    needRescan = true;
                    break;
                }
                if (rt->deviceChangedRequested.exchange(false, std::memory_order_acq_rel)) {
                    std::string checkErr;
                    if (!probePathReachable(liveCfg.path, checkErr)) {
                        lostNetwork = true;
                        break;
                    }
                }
                // 动态切换 monitorChanges 开关
                if (!liveCfg.monitorChanges && watchActive) {
                    closeWatchHandles();
                } else if (liveCfg.monitorChanges && !watchActive) {
                    openWatchIfNeeded(liveCfg);
                    if (watchActive) {
                        const DWORD ie = issueReadChanges();
                        if (ie != ERROR_SUCCESS) {
                            closeWatchHandles();
                            if (isNetworkDisconnectError(ie)) {
                                lostNetwork = true;
                                break;
                            }
                        }
                    }
                }
            } else if (handleCount == 2u && wr == WAIT_OBJECT_0 + 1) {
                DWORD bytesTransferred = 0;
                const BOOL ovOk = GetOverlappedResult(hDir, &ov, &bytesTransferred, FALSE);
                ioPending = false;
                if (!ovOk) {
                    const DWORD err = GetLastError();
                    if (rt->stopRequested.load(std::memory_order_acquire)) break;
                    if (err == ERROR_NOTIFY_ENUM_DIR) {
                        spdlog::info("ReadDirectoryChangesW buffer overflow on {}, falling back to incremental calibration scan",
                                     rt->volumeKey);
                        needRescan = true;
                        break;
                    }
                    if (isWatchUnsupportedError(err)) {
                        closeWatchHandles();
                    } else {
                        spdlog::warn("ReadDirectoryChangesW failed on {} (err={}), preserving offline cache",
                                     rt->volumeKey, err);
                        lostNetwork = true;
                        break;
                    }
                } else {
                    if (bytesTransferred == 0) {
                        // 0 字节完成常表示缓冲区溢出（内核丢失事件），触发一次平滑校准扫描
                        needRescan = true;
                        break;
                    }
                    size_t offset = 0;
                    while (offset + offsetof(FILE_NOTIFY_INFORMATION, FileName) < bytesTransferred) {
                        const auto* fni = reinterpret_cast<const FILE_NOTIFY_INFORMATION*>(notifyBuf.data() + offset);
                        const size_t nameChars = fni->FileNameLength / sizeof(wchar_t);
                        if (offset + offsetof(FILE_NOTIFY_INFORMATION, FileName) + fni->FileNameLength <= bytesTransferred &&
                            nameChars > 0) {
                            pendingRelPaths.emplace_back(fni->FileName, nameChars);
                        }
                        if (fni->NextEntryOffset == 0) break;
                        offset += fni->NextEntryOffset;
                    }
                    if (!pendingRelPaths.empty()) {
                        debounceDeadlineTick = GetTickCount64() + curDebounceMs;
                    }
                    const DWORD reErr = issueReadChanges();
                    if (reErr != ERROR_SUCCESS) {
                        if (reErr == ERROR_NOTIFY_ENUM_DIR) {
                            needRescan = true;
                            break;
                        }
                        lostNetwork = isNetworkDisconnectError(reErr);
                        closeWatchHandles();
                        if (lostNetwork) break;
                    }
                }
            } else if (wr == WAIT_TIMEOUT) {
                // 对网络盘或未启用监听项定期低频检测连通性（若被拔掉/断网及时呈现 offline_cached）
                if (liveCfg.isNetworkDrive && !watchActive) {
                    std::string checkErr;
                    if (!probePathReachable(liveCfg.path, checkErr)) {
                        lostNetwork = true;
                        break;
                    }
                }
            }

            // 防抖窗口到期：批量结算增量变更并推送至 Tools3000_Service
            const uint64_t afterTick = GetTickCount64();
            if (!pendingRelPaths.empty() && afterTick >= debounceDeadlineTick) {
                std::vector<uint64_t> deletes;
                std::vector<fi::ExternalFolderRecord> upserts;
                bool reconcileNetLost = false;
                reconcilePendingPaths(liveCfg, pendingRelPaths, deletes, upserts, reconcileNetLost);
                pendingRelPaths.clear();
                debounceDeadlineTick = 0;

                if (reconcileNetLost) {
                    lostNetwork = true;
                    break;
                }
                if (!deletes.empty() || !upserts.empty()) {
                    lastSyncEpochSec = currentEpochSeconds();
                    (void)pushDeltaToService(liveCfg, deletes, upserts, lastSyncEpochSec);
                    updateStatus(/*online=*/true, /*cached=*/true, "watching",
                                 tree.size(), tree.size(), lastSyncEpochSec, {});
                    snapshotDirty = true;
                    if (snapshotFlushDeadlineTick == 0) {
                        snapshotFlushDeadlineTick = afterTick + curSnapFlushMs;
                    }
                }
            }

            // 脏快照防抖落盘（避免频繁小变动反复重写整份 .t3kfidx）
            if (snapshotDirty && snapshotFlushDeadlineTick > 0 && afterTick >= snapshotFlushDeadlineTick) {
                persistTreeSnapshot(liveCfg, lastSyncEpochSec);
                snapshotDirty = false;
                snapshotFlushDeadlineTick = 0;
            }
        }

        if (snapshotDirty && !lostNetwork) {
            persistTreeSnapshot(rt->getConfigCopy(), lastSyncEpochSec);
        }
        closeWatchHandles();

        if (lostNetwork && !rt->stopRequested.load(std::memory_order_acquire)) {
            const auto liveCfg = rt->getConfigCopy();
            updateStatus(/*online=*/false, hasCachedIndex, "offline_cached",
                         tree.size(), tree.size(), lastSyncEpochSec, "network_disconnected");
            pushStateToService(liveCfg, /*online=*/false, "offline_cached",
                               tree.size(), lastSyncEpochSec, "network_disconnected");
        }
    }
}

}  // namespace tools3000::search
