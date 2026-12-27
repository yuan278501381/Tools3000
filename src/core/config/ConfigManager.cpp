// ─────────────────────────────────────────────────────────────────────────────
// ConfigManager.cpp — 配置管理器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <fstream>
#include <filesystem>

namespace tools3000::core {

namespace {

constexpr uintmax_t MaxImportedConfigBytes = 4u * 1024u * 1024u;

bool hasParentTraversal(const std::filesystem::path& path) {
    return std::any_of(path.begin(), path.end(), [](const auto& component) {
        return component == L"..";
    });
}

std::optional<std::filesystem::path> validateTransferPath(
    const std::filesystem::path& input, bool importing) {
    if (input.empty() || !input.is_absolute() || hasParentTraversal(input) ||
        input.filename().empty() || WinUtils::toLower(input.extension().wstring()) != L".json") {
        return std::nullopt;
    }

    std::error_code ec;
    if (importing) {
        const auto resolved = std::filesystem::canonical(input, ec);
        if (ec || !std::filesystem::is_regular_file(resolved, ec) || ec) return std::nullopt;
        const auto size = std::filesystem::file_size(resolved, ec);
        if (ec || size > MaxImportedConfigBytes) return std::nullopt;
        return resolved;
    }

    const auto parent = std::filesystem::canonical(input.parent_path(), ec);
    if (ec || !std::filesystem::is_directory(parent, ec) || ec) return std::nullopt;
    const auto resolved = (parent / input.filename()).lexically_normal();
    if (resolved.parent_path() != parent) return std::nullopt;
    const bool targetExists = std::filesystem::exists(resolved, ec);
    if (ec) return std::nullopt;
    if (targetExists) {
        const bool targetIsDirectory = std::filesystem::is_directory(resolved, ec);
        if (ec || targetIsDirectory) return std::nullopt;
    }
    return resolved;
}

std::filesystem::path configBackupPathFor(const std::filesystem::path& configPath) {
    auto bak = configPath;
    bak += L".bak";
    return bak;
}

bool tryLoadValidConfigBackup(const std::filesystem::path& configPath, nlohmann::json& outLoaded) {
    const auto bakPath = configBackupPathFor(configPath);
    std::error_code ec;
    if (!std::filesystem::exists(bakPath, ec) || ec) return false;
    const auto bakSize = std::filesystem::file_size(bakPath, ec);
    if (ec || bakSize == 0 || bakSize > MaxImportedConfigBytes) return false;
    try {
        std::ifstream bakFile(bakPath);
        if (!bakFile.is_open()) return false;
        nlohmann::json parsed = nlohmann::json::parse(bakFile, nullptr, /*allow_exceptions=*/true, /*ignore_comments=*/true);
        if (!parsed.is_object() || parsed.empty()) return false;
        outLoaded = std::move(parsed);
        return true;
    } catch (...) {
        return false;
    }
}

}  // namespace

ConfigManager& ConfigManager::instance() {
    static ConfigManager inst;
    return inst;
}

std::filesystem::path ConfigManager::configFilePath() const {
    std::shared_lock lock(m_mutex);
    return m_configFilePath;
}

bool ConfigManager::initialize(const std::filesystem::path& configDir, const std::string& filename) {
    TraceId::Scope scope;

    if (m_watchRunning.load() || m_flushRunning.load()) {
        shutdown();
    }

    const std::filesystem::path resolvedConfigDir = WinUtils::resolveTrustedDirectoryPath(configDir);
    std::error_code ec;
    std::filesystem::create_directories(resolvedConfigDir, ec);
    if (ec) {
        LOG_ERROR("无法创建配置目录: path={}, error={}", WinUtils::pathToUtf8(resolvedConfigDir), ec.message());
        return false;
    }
    {
        std::unique_lock lock(m_mutex);
        m_configFilePath = WinUtils::resolveTrustedDirectoryPath(resolvedConfigDir) / WinUtils::utf8ToPath(filename);
        m_config = json();
    }
    {
        std::lock_guard ioLock(m_ioMutex);
        m_hasFileStamp = false;
        m_lastLoadedFileSize = 0;
    }
    {
        std::lock_guard flushLock(m_flushMutex);
        m_dirtySeq = 0;
        m_flushedSeq = 0;
        m_dirty = false;
    }

    LOG_INFO("配置管理器初始化, 配置文件路径={}", WinUtils::pathToUtf8(m_configFilePath));

    if (!load()) return false;

    // 启动 200ms 脏合并异步刷盘线程
    m_flushRunning.store(true, std::memory_order_release);
    try {
        m_flushThread = std::thread([this]() { flushWorkerLoop(); });
    } catch (const std::exception& e) {
        m_flushRunning.store(false, std::memory_order_release);
        LOG_ERROR("无法启动配置监控线程: {}", e.what());
        return false;
    }

    // 启动文件监控线程
    m_watchStopEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!m_watchStopEvent) {
        {
            std::lock_guard flushLock(m_flushMutex);
            m_flushRunning.store(false, std::memory_order_release);
        }
        m_flushCv.notify_all();
        if (m_flushThread.joinable()) m_flushThread.join();
        LOG_ERROR("无法创建配置监控停止事件: error={}", GetLastError());
        return false;
    }
    m_watchRunning = true;
    try {
        m_watchThread = std::thread([this]() { watchFileChanges(); });
    } catch (const std::exception& e) {
        m_watchRunning = false;
        CloseHandle(m_watchStopEvent);
        m_watchStopEvent = nullptr;
        {
            std::lock_guard flushLock(m_flushMutex);
            m_flushRunning.store(false, std::memory_order_release);
        }
        m_flushCv.notify_all();
        if (m_flushThread.joinable()) m_flushThread.join();
        LOG_ERROR("无法启动配置监控线程: {}", e.what());
        return false;
    }
    return true;
}

void ConfigManager::shutdown() {
    if (!m_watchRunning.load() && !m_watchThread.joinable() &&
        !m_flushRunning.load() && !m_flushThread.joinable()) {
        if (hasPendingDirty()) {
            (void)flushPendingDirty();
        }
        return;
    }

    LOG_INFO("配置管理器正在关闭...");

    // 停止后台合并刷盘线程（必须在 m_flushMutex 锁内翻转谓词，彻底杜绝条件变量 lost-wakeup 永久死锁）
    {
        std::lock_guard flushLock(m_flushMutex);
        m_flushRunning.store(false, std::memory_order_release);
    }
    m_flushCv.notify_all();
    if (m_flushThread.joinable()) {
        m_flushThread.join();
    }

    // 停止文件监控
    m_watchRunning = false;
    if (m_watchStopEvent) {
        SetEvent(m_watchStopEvent);
    }
    if (m_watchThread.joinable()) {
        m_watchThread.join();
    }
    if (m_watchStopEvent) {
        CloseHandle(m_watchStopEvent);
        m_watchStopEvent = nullptr;
    }

    if (!flush()) LOG_ERROR("配置管理器关闭时保存失败");
}

bool ConfigManager::load(bool* changed) {
    std::lock_guard ioLock(m_ioMutex);
    json loaded = json::object();
    bool shouldCreate = false;
    bool recoveredFromBackup = false;
    try {
        std::error_code existsEc;
        if (!std::filesystem::exists(m_configFilePath, existsEc) || existsEc) {
            if (tryLoadValidConfigBackup(m_configFilePath, loaded)) {
                recoveredFromBackup = true;
                shouldCreate = true;
                LOG_WARN("ConfigManager: primary config missing; automatically restored from hot backup: {}",
                         WinUtils::pathToUtf8(configBackupPathFor(m_configFilePath)));
            } else {
                LOG_INFO("配置文件不存在, 将使用默认配置并创建文件: {}", WinUtils::pathToUtf8(m_configFilePath));
                shouldCreate = true;
            }
        } else {
            std::error_code sizeEc;
            const auto fileSize = std::filesystem::file_size(m_configFilePath, sizeEc);
            if (!sizeEc && fileSize == 0) {
                if (tryLoadValidConfigBackup(m_configFilePath, loaded)) {
                    recoveredFromBackup = true;
                    shouldCreate = true;
                    LOG_WARN("ConfigManager: primary config was 0 bytes; automatically restored from hot backup: {}",
                             WinUtils::pathToUtf8(configBackupPathFor(m_configFilePath)));
                } else {
                    // 0 字节空文件（典型如 Scoop 首次持久化或中断遗留占位文件）：直接静默按默认配置重建，避免误报损坏并留下 0 字节 .corrupt 垃圾文件
                    LOG_INFO("配置文件不存在, 将使用默认配置并创建文件: {}", WinUtils::pathToUtf8(m_configFilePath));
                    shouldCreate = true;
                }
            }
        }

        if (!shouldCreate) {
            std::ifstream file(m_configFilePath);
            if (file.is_open()) {
                loaded = json::parse(file, nullptr, /*allow_exceptions=*/true, /*ignore_comments=*/true);
                if (!loaded.is_object()) {
                    throw std::runtime_error("配置根节点必须是 JSON 对象");
                }
                LOG_INFO("配置文件加载成功, 键数量={}", loaded.size());
            }
        }
    } catch (const std::exception& e) {
        bool hasValidConfig = false;
        {
            std::shared_lock lock(m_mutex);
            hasValidConfig = m_config.is_object();
        }
        if (hasValidConfig) {
            LOG_ERROR("配置文件解析失败: {}, 保留最后一次有效配置", e.what());
            return false;
        }
        LOG_ERROR("配置文件解析失败: {}, 首次启动使用默认配置", e.what());
        if (std::filesystem::exists(m_configFilePath)) {
            FILETIME now{};
            GetSystemTimeAsFileTime(&now);
            ULARGE_INTEGER stamp{};
            stamp.LowPart = now.dwLowDateTime;
            stamp.HighPart = now.dwHighDateTime;
            auto backupPath = m_configFilePath;
            backupPath += L".corrupt." + std::to_wstring(stamp.QuadPart);
            std::error_code backupError;
            std::filesystem::copy_file(m_configFilePath, backupPath,
                                       std::filesystem::copy_options::none, backupError);
            if (backupError) {
                LOG_ERROR("损坏配置备份失败: {}", backupError.message());
            } else {
                LOG_WARN("损坏配置已保留到: {}", WinUtils::pathToUtf8(backupPath));
            }
        }
        if (tryLoadValidConfigBackup(m_configFilePath, loaded)) {
            recoveredFromBackup = true;
            LOG_WARN("ConfigManager: primary config corrupted; automatically restored user settings from hot backup: {}",
                     WinUtils::pathToUtf8(configBackupPathFor(m_configFilePath)));
        }
        shouldCreate = true;
    }

    if (shouldCreate && !writeSnapshotLocked(loaded)) return false;
    if (!shouldCreate && !recoveredFromBackup) {
        std::error_code stampEc;
        const auto wt = std::filesystem::last_write_time(m_configFilePath, stampEc);
        if (!stampEc) {
            const auto sz = std::filesystem::file_size(m_configFilePath, stampEc);
            if (!stampEc) {
                m_lastLoadedWriteTime = wt;
                m_lastLoadedFileSize = sz;
                m_hasFileStamp = true;
            }
        }
        // 启动首次加载到有效非空配置且尚无 .bak 时，立即补建一份热备快照保护后续升级/异常场景
        if (loaded.is_object() && !loaded.empty()) {
            const auto bakPath = configBackupPathFor(m_configFilePath);
            std::error_code bakEc;
            if (!std::filesystem::exists(bakPath, bakEc) || bakEc ||
                std::filesystem::file_size(bakPath, bakEc) == 0 || bakEc) {
                (void)WinUtils::atomicWriteFileWithFlush(bakPath.wstring(), loaded.dump(2));
            }
        }
    }
    {
        std::unique_lock lock(m_mutex);
        if (changed) *changed = m_config != loaded;
        m_config = std::move(loaded);
        m_version.fetch_add(1, std::memory_order_release);
    }
    return true;
}

bool ConfigManager::save() const {
    std::lock_guard ioLock(m_ioMutex);
    json snapshot;
    {
        std::shared_lock lock(m_mutex);
        snapshot = m_config;
    }
    return writeSnapshotLocked(snapshot);
}

bool ConfigManager::writeSnapshotLocked(const json& snapshot) const {
    try {
        const std::string payload = snapshot.dump(2);
        if (WinUtils::atomicWriteFileWithFlush(m_configFilePath.wstring(), payload)) {
            if (snapshot.is_object() && !snapshot.empty()) {
                (void)WinUtils::atomicWriteFileWithFlush(
                    configBackupPathFor(m_configFilePath).wstring(), payload);
            }
            m_diskWriteCount.fetch_add(1, std::memory_order_relaxed);
            std::error_code stampEc;
            const auto wt = std::filesystem::last_write_time(m_configFilePath, stampEc);
            if (!stampEc) {
                const auto sz = std::filesystem::file_size(m_configFilePath, stampEc);
                if (!stampEc) {
                    m_lastLoadedWriteTime = wt;
                    m_lastLoadedFileSize = sz;
                    m_hasFileStamp = true;
                }
            }
            LOG_TRACE("配置已通过硬件原子刷盘保存到文件: {}", WinUtils::pathToUtf8(m_configFilePath));
            return true;
        } else {
            LOG_ERROR("配置原子硬件刷盘失败: {}", WinUtils::pathToUtf8(m_configFilePath));
        }
    } catch (const std::exception& e) {
        LOG_ERROR("配置保存失败: {}", e.what());
    }
    return false;
}

void ConfigManager::markDirtyAndScheduleFlush() {
    if (!m_flushRunning.load(std::memory_order_acquire)) {
        // 未启动后台合并线程时（如 shutdown 后独立调用），直接同步落盘保证零数据丢失
        (void)save();
        return;
    }
    {
        std::lock_guard flushLock(m_flushMutex);
        ++m_dirtySeq;
        if (!m_dirty) {
            m_dirty = true;
            const int debounceMs = WinUtils::isPathOnRotationalDisk(m_configFilePath) ? 800 : 200;
            m_dirtyDeadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(debounceMs);
        }
    }
    m_flushCv.notify_one();
}

bool ConfigManager::hasPendingDirty() const noexcept {
    std::lock_guard flushLock(m_flushMutex);
    return m_dirty || (m_flushedSeq < m_dirtySeq);
}

bool ConfigManager::flushPendingDirty() {
    uint64_t targetSeq = 0;
    {
        std::lock_guard flushLock(m_flushMutex);
        if (!m_dirty && m_flushedSeq >= m_dirtySeq) {
            return true;
        }
        targetSeq = m_dirtySeq;
    }

    std::lock_guard ioLock(m_ioMutex);
    uint64_t snapSeq = 0;
    json snapshot;
    {
        std::lock_guard flushLock(m_flushMutex);
        if (m_flushedSeq >= targetSeq && !m_dirty) {
            return true;
        }
        snapSeq = m_dirtySeq;
    }
    {
        std::shared_lock cfgLock(m_mutex);
        snapshot = m_config;
    }

    const bool ok = writeSnapshotLocked(snapshot);
    if (ok) {
        std::lock_guard flushLock(m_flushMutex);
        if (snapSeq > m_flushedSeq) {
            m_flushedSeq = snapSeq;
        }
        if (m_flushedSeq >= m_dirtySeq) {
            m_dirty = false;
        }
    }
    return ok;
}

bool ConfigManager::flush() {
    if (hasPendingDirty()) {
        return flushPendingDirty();
    }
    std::lock_guard ioLock(m_ioMutex);
    if (m_configFilePath.empty()) return false;
    std::error_code ec;
    if (std::filesystem::exists(m_configFilePath, ec) && !ec) {
        return true;
    }
    json snapshot;
    {
        std::shared_lock cfgLock(m_mutex);
        snapshot = m_config;
    }
    return writeSnapshotLocked(snapshot);
}

uint64_t ConfigManager::diskWriteCount() const noexcept {
    return m_diskWriteCount.load(std::memory_order_relaxed);
}

uint64_t ConfigManager::version() const noexcept {
    return m_version.load(std::memory_order_acquire);
}

void ConfigManager::flushWorkerLoop() {
    for (;;) {
        {
            std::unique_lock flushLock(m_flushMutex);
            m_flushCv.wait(flushLock, [this]() {
                return !m_flushRunning.load(std::memory_order_acquire) || m_dirty;
            });
            if (!m_flushRunning.load(std::memory_order_acquire) && !m_dirty) {
                break;
            }
            if (m_dirty && m_flushRunning.load(std::memory_order_acquire)) {
                const auto deadline = m_dirtyDeadline;
                m_flushCv.wait_until(flushLock, deadline, [this]() {
                    return !m_flushRunning.load(std::memory_order_acquire);
                });
            }
        }
        (void)flushPendingDirty();
        if (!m_flushRunning.load(std::memory_order_acquire)) {
            break;
        }
    }
}

namespace {

/// 判断 JSON Merge Patch (RFC 7396) 应用于 target 后是否会产生任何实际变更。
/// 用于避免窗口隐藏保存相同坐标等场景触发无意义的 config.json + .bak 全量刷盘。
bool jsonMergePatchWouldChange(const nlohmann::json& target, const nlohmann::json& patch) {
    if (!patch.is_object()) {
        return target != patch;
    }
    if (!target.is_object()) {
        return true;
    }
    for (auto it = patch.begin(); it != patch.end(); ++it) {
        const auto& key = it.key();
        const auto& patchVal = it.value();
        if (patchVal.is_null()) {
            if (target.contains(key)) {
                return true;
            }
            continue;
        }
        auto existing = target.find(key);
        if (existing == target.end()) {
            return true;
        }
        if (patchVal.is_object()) {
            if (jsonMergePatchWouldChange(existing.value(), patchVal)) {
                return true;
            }
        } else if (existing.value() != patchVal) {
            return true;
        }
    }
    return false;
}

}  // namespace

bool ConfigManager::setJsonValue(const std::string& key, json value) {
    if (m_configFilePath.empty()) {
        return false;
    }
    {
        std::unique_lock lock(m_mutex);
        try {
            if (!m_config.is_object()) {
                m_config = json::object();
            }
            const auto ptr = json::json_pointer(key);
            if (m_config.contains(ptr) && m_config[ptr] == value) {
                return true;
            }
            m_config[ptr] = std::move(value);
            m_version.fetch_add(1, std::memory_order_release);
        } catch (const std::exception& e) {
            LOG_WARN("设置配置项失败: key={}, error={}", key, e.what());
            return false;
        }
    }
    markDirtyAndScheduleFlush();
    notifyChange(key);
    return true;
}

bool ConfigManager::mergePatch(const json& patch, const std::string& notificationKey) {
    if (!patch.is_object()) {
        LOG_WARN("配置合并失败: patch 根节点不是对象");
        return false;
    }
    if (m_configFilePath.empty()) {
        return false;
    }
    {
        std::unique_lock lock(m_mutex);
        try {
            if (!m_config.is_object()) {
                m_config = json::object();
            }
            if (!jsonMergePatchWouldChange(m_config, patch)) {
                return true;
            }
            std::string existingPipeToken;
            auto tokenPtr = json::json_pointer("/search/pipeToken");
            if (m_config.contains(tokenPtr) && m_config[tokenPtr].is_string()) {
                existingPipeToken = m_config[tokenPtr].get<std::string>();
            }

            m_config.merge_patch(patch);

            if (!existingPipeToken.empty()) {
                m_config["search"]["pipeToken"] = existingPipeToken;
            }
            m_version.fetch_add(1, std::memory_order_release);
        } catch (const std::exception& e) {
            LOG_WARN("配置合并失败: {}", e.what());
            return false;
        }
    }
    markDirtyAndScheduleFlush();
    notifyChange(notificationKey);
    return true;
}

bool ConfigManager::has(const std::string& key) const {
    std::shared_lock lock(m_mutex);
    try {
        auto ptr = json::json_pointer(key);
        return m_config.contains(ptr);
    } catch (...) {
        return false;
    }
}

bool ConfigManager::remove(const std::string& key) {
    if (m_configFilePath.empty()) {
        return false;
    }
    bool changed = false;
    {
        std::unique_lock lock(m_mutex);
        try {
            const std::string normalizedKey =
                (!key.empty() && key.front() != '/') ? ("/" + key) : key;
            auto ptr = json::json_pointer(normalizedKey);
            if (ptr.empty()) {
                return false;
            }
            if (m_config.contains(ptr)) {
                auto parentPtr = ptr.parent_pointer();
                const std::string& childToken = ptr.back();
                auto& parentNode = m_config.at(parentPtr);
                if (parentNode.is_object()) {
                    changed = parentNode.erase(childToken) > 0;
                } else if (parentNode.is_array()) {
                    const bool validIdx =
                        !childToken.empty() &&
                        (childToken == "0" || childToken.front() != '0') &&
                        std::all_of(childToken.begin(), childToken.end(),
                                    [](unsigned char c) { return c >= '0' && c <= '9'; });
                    if (validIdx) {
                        const size_t idx = std::stoull(childToken);
                        if (idx < parentNode.size()) {
                            parentNode.erase(parentNode.begin() + static_cast<std::ptrdiff_t>(idx));
                            changed = true;
                        }
                    }
                }
            }
        } catch (const std::exception& e) {
            LOG_WARN("删除配置项失败: key={}, error={}", key, e.what());
            return false;
        }
    }
    if (!changed) return true;
    m_version.fetch_add(1, std::memory_order_release);
    markDirtyAndScheduleFlush();
    notifyChange(key);
    return true;
}

std::string ConfigManager::toJsonString(int indent) const {
    std::shared_lock lock(m_mutex);
    return m_config.dump(indent);
}

bool ConfigManager::fromJsonString(const std::string& jsonStr) {
    TraceId::Scope scope;
    try {
        auto incoming = json::parse(jsonStr);
        if (!incoming.is_object()) {
            throw std::invalid_argument("配置根节点必须是 JSON 对象");
        }
        const bool ok = mergePatch(incoming);
        if (ok) LOG_INFO("配置已从 JSON 字符串批量更新");
        return ok;
    } catch (const std::exception& e) {
        LOG_ERROR("JSON 字符串解析失败: {}", e.what());
        return false;
    }
}

bool ConfigManager::reset() {
    {
        std::lock_guard ioLock(m_ioMutex);
        json empty = json::object();
        std::string preservedPipeToken;
        {
            std::shared_lock lock(m_mutex);
            try {
                auto tokenPtr = json::json_pointer("/search/pipeToken");
                if (m_config.contains(tokenPtr) && m_config[tokenPtr].is_string()) {
                    preservedPipeToken = m_config[tokenPtr].get<std::string>();
                }
            } catch (...) {}
        }
        if (!preservedPipeToken.empty()) {
            empty["search"]["pipeToken"] = preservedPipeToken;
        }
        if (!writeSnapshotLocked(empty)) return false;
        {
            std::error_code bakDelEc;
            std::filesystem::remove(configBackupPathFor(m_configFilePath), bakDelEc);
        }
        {
            std::unique_lock lock(m_mutex);
            m_config = std::move(empty);
            m_version.fetch_add(1, std::memory_order_release);
        }
        {
            std::lock_guard flushLock(m_flushMutex);
            ++m_dirtySeq;
            m_flushedSeq = m_dirtySeq;
            m_dirty = false;
        }
    }
    notifyChange("*");
    LOG_INFO("配置已重置");
    return true;
}

size_t ConfigManager::onChange(ConfigChangeCallback callback) {
    if (!callback) return 0;
    size_t id = m_nextCallbackId.fetch_add(1);
    if (id == 0) {
        id = m_nextCallbackId.fetch_add(1);
    }
    auto entry = std::make_shared<CallbackEntry>();
    entry->id = id;
    entry->callback = std::move(callback);
    std::lock_guard lock(m_callbackMutex);
    m_callbacks.push_back(std::move(entry));
    return id;
}

void ConfigManager::retireCallback(const std::shared_ptr<CallbackEntry>& entry) {
    if (!entry) return;

    ConfigChangeCallback releasedCallback;
    const DWORD currentTid = GetCurrentThreadId();

    std::unique_lock lock(entry->stateMutex);
    entry->accepting = false;

    const size_t selfCalls = static_cast<size_t>(std::count(
        entry->activeThreadIds.begin(),
        entry->activeThreadIds.end(),
        currentTid));

    using namespace std::chrono_literals;
    const bool finished = entry->idle.wait_for(lock, 2000ms, [&entry, selfCalls]() {
        return entry->activeCalls <= selfCalls;
    });
    if (!finished) {
        // 超时仍有外部在途调用：严禁置空 entry->callback，保留闭包存活以防止 UB/UAF
        LOG_WARN("ConfigManager: removeOnChange timed out waiting for in-flight callback, id={}", entry->id);
        return;
    }

    if (entry->activeCalls == 0) {
        releasedCallback = std::move(entry->callback);
        entry->clearCallbackOnIdle = false;
        lock.unlock();
        return;
    }

    // 同线程回调内部自退订：不自等死锁，交由最外层 notifyChange 退出时安全释放闭包
    entry->clearCallbackOnIdle = true;
}

void ConfigManager::removeOnChange(size_t callbackId) {
    if (callbackId == 0) return;
    std::vector<std::shared_ptr<CallbackEntry>> removed;
    {
        std::lock_guard lock(m_callbackMutex);
        auto it = m_callbacks.begin();
        while (it != m_callbacks.end()) {
            if (*it && (*it)->id == callbackId) {
                removed.push_back(std::move(*it));
                it = m_callbacks.erase(it);
            } else {
                ++it;
            }
        }
    }
    for (const auto& entry : removed) {
        retireCallback(entry);
    }
}

void ConfigManager::clearCallbacks() {
    std::vector<std::shared_ptr<CallbackEntry>> callbacks;
    {
        std::lock_guard lock(m_callbackMutex);
        callbacks.swap(m_callbacks);
    }
    for (const auto& entry : callbacks) {
        retireCallback(entry);
    }
}

void ConfigManager::notifyChange(const std::string& key) {
    std::vector<std::shared_ptr<CallbackEntry>> callbacks;
    {
        std::lock_guard lock(m_callbackMutex);
        callbacks = m_callbacks;
    }
    const DWORD currentTid = GetCurrentThreadId();
    for (const auto& entry : callbacks) {
        if (!entry) continue;
        ConfigChangeCallback fn;
        size_t callbackId = 0;
        {
            std::lock_guard lock(entry->stateMutex);
            if (entry->accepting && entry->callback) {
                ++entry->activeCalls;
                entry->activeThreadIds.push_back(currentTid);
                fn = entry->callback;
                callbackId = entry->id;
            }
        }
        if (!fn) continue;

        struct ActiveCallScope {
            CallbackEntry* target;
            DWORD threadId;
            ~ActiveCallScope() {
                ConfigChangeCallback deferredRelease;
                {
                    std::lock_guard lock(target->stateMutex);
                    auto it = std::find(target->activeThreadIds.begin(),
                                        target->activeThreadIds.end(),
                                        threadId);
                    if (it != target->activeThreadIds.end()) {
                        target->activeThreadIds.erase(it);
                    }
                    if (--target->activeCalls == 0) {
                        if (!target->accepting && target->clearCallbackOnIdle) {
                            deferredRelease = std::move(target->callback);
                            target->clearCallbackOnIdle = false;
                        }
                        target->idle.notify_all();
                    }
                }
            }
        } activeGuard{entry.get(), currentTid};

        try {
            fn(key);
        } catch (const std::exception& e) {
            LOG_WARN("配置变更回调执行异常: callbackId={}, error={}", callbackId, e.what());
        } catch (...) {
            LOG_WARN("ConfigManager: unknown exception in onChange callback, id={}", callbackId);
        }
    }
}

bool ConfigManager::exportTo(const std::filesystem::path& filePath) const {
    TraceId::Scope scope;
    try {
        const auto validatedPath = validateTransferPath(filePath, false);
        if (!validatedPath) {
            LOG_WARN("拒绝不安全的配置导出路径: {}", WinUtils::wstringToUtf8(filePath.wstring()));
            return false;
        }
        const auto& safePath = *validatedPath;
        json snapshot;
        {
            std::shared_lock lock(m_mutex);
            snapshot = m_config;
        }
        const std::string payload = snapshot.dump(2);
        if (!WinUtils::atomicWriteFileWithFlush(safePath.wstring(), payload)) {
            LOG_ERROR("配置导出失败: {}", WinUtils::wstringToUtf8(safePath.wstring()));
            return false;
        }
        LOG_INFO("配置已导出到: {}", WinUtils::wstringToUtf8(safePath.wstring()));
        return true;
    } catch (const std::exception& e) {
        LOG_ERROR("配置导出失败: {}", e.what());
    }
    return false;
}

bool ConfigManager::importFrom(const std::filesystem::path& filePath) {
    TraceId::Scope scope;
    try {
        const auto validatedPath = validateTransferPath(filePath, true);
        if (!validatedPath) {
            LOG_WARN("拒绝不安全的配置导入路径: {}", WinUtils::wstringToUtf8(filePath.wstring()));
            return false;
        }
        std::ifstream file(*validatedPath);
        if (file.is_open()) {
            auto incoming = json::parse(file);
            if (!incoming.is_object()) {
                throw std::runtime_error("导入配置根节点必须是 JSON 对象");
            }
            if (!mergePatch(incoming)) return false;
            LOG_INFO("配置已从文件导入(合并模式): {}",
                     WinUtils::wstringToUtf8(validatedPath->wstring()));
            return true;
        }
    } catch (const std::exception& e) {
        LOG_ERROR("配置导入失败: {}", e.what());
    }
    return false;
}

void ConfigManager::watchFileChanges() {
    auto dir = m_configFilePath.parent_path();
    auto fileName = m_configFilePath.filename().wstring();

    HANDLE hDir = CreateFileW(
        dir.wstring().c_str(),
        FILE_LIST_DIRECTORY,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
        nullptr
    );

    if (hDir == INVALID_HANDLE_VALUE) {
        LOG_WARN("无法监控配置文件目录: {}", WinUtils::pathToUtf8(dir));
        return;
    }

    LOG_DEBUG("配置文件监控已启动: {}", WinUtils::pathToUtf8(dir));

    OVERLAPPED overlapped{};
    overlapped.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!overlapped.hEvent) {
        LOG_WARN("无法创建配置文件监控事件: error={}", GetLastError());
        CloseHandle(hDir);
        return;
    }

    alignas(DWORD) char buffer[4096];
    HANDLE waitHandles[] = {overlapped.hEvent, m_watchStopEvent};

    while (m_watchRunning) {
        DWORD bytesReturned = 0;
        ResetEvent(overlapped.hEvent);

        BOOL result = ReadDirectoryChangesW(
            hDir,
            buffer, sizeof(buffer),
            FALSE,  // 不监控子目录
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE |
                FILE_NOTIFY_CHANGE_LAST_WRITE,
            &bytesReturned,
            &overlapped,
            nullptr
        );

        if (!result && GetLastError() != ERROR_IO_PENDING) {
            LOG_WARN("读取配置目录变更失败: error={}", GetLastError());
            break;
        }

        DWORD waitResult = WaitForMultipleObjects(2, waitHandles, FALSE, INFINITE);

        if (waitResult == WAIT_OBJECT_0) {
            // 文件变更事件
            if (GetOverlappedResult(hDir, &overlapped, &bytesReturned, FALSE)) {
                bool configChanged = false;
                if (bytesReturned == 0) {
                    // ReadDirectoryChangesW 通知缓冲区溢出，保守触发重检
                    configChanged = true;
                } else {
                    constexpr size_t headerSize = offsetof(FILE_NOTIFY_INFORMATION, FileName);
                    size_t offset = 0;
                    while (offset < bytesReturned) {
                        if (bytesReturned - offset < headerSize) {
                            configChanged = true;
                            break;
                        }
                        const auto* info = reinterpret_cast<const FILE_NOTIFY_INFORMATION*>(
                            buffer + offset);
                        const size_t maxNameBytes = bytesReturned - offset - headerSize;
                        if (info->FileNameLength > maxNameBytes) {
                            configChanged = true;
                            break;
                        }
                        std::wstring changedFile(info->FileName,
                                                 info->FileNameLength / sizeof(wchar_t));
                        if (_wcsicmp(changedFile.c_str(), fileName.c_str()) == 0) {
                            configChanged = true;
                        }
                        if (info->NextEntryOffset == 0) break;
                        if (info->NextEntryOffset < headerSize ||
                            info->NextEntryOffset > bytesReturned - offset ||
                            (info->NextEntryOffset % alignof(DWORD)) != 0) {
                            configChanged = true;
                            break;
                        }
                        offset += info->NextEntryOffset;
                    }
                }

                if (configChanged) {
                    // 可中断防抖：避免编辑器的多步替换产生中间状态，同时保证关闭迅速。
                    if (WaitForSingleObject(m_watchStopEvent, 150) == WAIT_OBJECT_0) break;
                    bool selfTriggered = false;
                    {
                        std::lock_guard ioLock(m_ioMutex);
                        if (m_hasFileStamp) {
                            std::error_code stampEc;
                            const auto wt = std::filesystem::last_write_time(m_configFilePath, stampEc);
                            if (!stampEc) {
                                const auto sz = std::filesystem::file_size(m_configFilePath, stampEc);
                                if (!stampEc && wt == m_lastLoadedWriteTime && sz == m_lastLoadedFileSize) {
                                    selfTriggered = true;
                                }
                            }
                        }
                    }
                    if (!selfTriggered && !hasPendingDirty()) {
                        LOG_INFO("检测到配置文件变更, 正在热加载...");
                        bool changed = false;
                        if (load(&changed) && changed) notifyChange("*");
                    }
                }
            }
        } else {
            // 收到停止信号
            CancelIoEx(hDir, &overlapped);
            break;
        }
    }

    CloseHandle(overlapped.hEvent);
    CloseHandle(hDir);
    LOG_DEBUG("配置文件监控已停止");
}

ConfigManager::~ConfigManager() {
    if (m_watchRunning || m_watchThread.joinable() ||
        m_flushRunning || m_flushThread.joinable() || hasPendingDirty()) {
        shutdown();
    }
}

}  // namespace tools3000::core
