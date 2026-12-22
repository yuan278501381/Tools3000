#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// UserFolderIndexWorker.h — 用户会话 SMB/NAS 网络盘、UNC 与自定义目录索引引擎 (Issue #363)
//
// 架构职责（Everything 1.5 双轨模型）：
//   1. 运行在交互用户会话，100% 继承映射网络驱动器 (Z:, Y:) 与 Windows 凭据管理器中的 SMB 凭据，
//      彻底跨越 LocalSystem (Session 0) 服务隔离鸿沟；
//   2. 严格遵守 DEMAND_START 生命周期：未调用 activate() 前零线程、零网络探测、零服务唤醒；
//   3. 离线保留缓存：每个目录独立持久化紧凑快照 (.t3kfidx)，唤醒时毫秒级推送缓存至服务，
//      运行期断网绝不清空索引，经 WM_DEVICECHANGE + 指数退避 (5s->15s->60s) 后台自动恢复；
//   4. 实时监听 + 定时校准双保险：异步 Overlapped ReadDirectoryChangesW (64KB + 300ms 防抖批合并)
//      + 可配置定时校准周期，分块 (< 384KB/帧) 推送至 Tools3000_Service 40B 统一内存索引。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SEARCH_USERFOLDERINDEXWORKER_H
#define TOOLS3000_SEARCH_USERFOLDERINDEXWORKER_H

#include <nlohmann/json.hpp>

#include <atomic>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

namespace tools3000::search {

/// 单条受控索引目录配置（对应 ConfigManager /search/indexedFolders 持久化契约）
struct IndexedFolderConfig {
    std::string id;
    std::wstring path;                 // 规范化带尾斜杠根路径（Z:\ / \\server\share\ / D:\Work\）
    std::wstring displayLabel;         // 展示标签
    std::wstring remoteUnc;            // 映射网络盘远程 UNC（非映射盘可为空）
    bool isNetworkDrive = false;       // 映射网络盘或 UNC 网络共享
    bool enabled = true;               // 是否启用索引
    bool monitorChanges = true;        // 是否开启 ReadDirectoryChangesW 实时监听
    uint32_t rescanIntervalMinutes = 360;  // 定时兜底校准周期（分钟；0=仅手动，60/360/1440）
};

/// 单条受控索引目录实时运行遥测（只读快照，供设置页零阻塞渲染）
struct IndexedFolderStatus {
    std::string id;
    std::string volumeKey;
    std::wstring path;
    std::wstring displayLabel;
    std::wstring remoteUnc;
    bool isNetworkDrive = false;
    bool enabled = true;
    bool monitorChanges = true;
    uint32_t rescanIntervalMinutes = 360;
    bool online = false;
    bool hasCachedIndex = false;
    std::string phase = "idle";        // idle | loading_cache | scanning | watching | offline_cached | paused | error
    uint64_t scannedCount = 0;
    uint64_t fileCount = 0;
    uint64_t lastSyncEpochSec = 0;
    std::string lastError;
};

/// 清洗并规范化配置 JSON 数组（自动去重、校验路径合法性、规整定时周期）
[[nodiscard]] std::vector<IndexedFolderConfig> parseAndSanitizeIndexedFoldersJson(
    const nlohmann::json& raw);

/// 将受控索引目录配置序列化为 JSON 数组（供 ConfigManager 与设置页 RPC 复用）
[[nodiscard]] nlohmann::json indexedFoldersToJson(
    const std::vector<IndexedFolderConfig>& configs);

/// 单条目录状态序列化为 JSON 对象
[[nodiscard]] nlohmann::json indexedFolderStatusToJson(const IndexedFolderStatus& status);

class UserFolderIndexWorker {
public:
    /// 管道请求发送回调：成功返回 true 并填充 response
    using PipeRequestFn = std::function<bool(const nlohmann::json& request, nlohmann::json& response)>;
    /// 可选自定义连通性探测回调（默认使用非递归目录属性探测，供单元测试模拟断网与重连）
    using ReachabilityProbeFn = std::function<bool(const std::wstring& normalizedRoot, std::string& outError)>;

    /// 单帧分块载荷软上限（384 KiB，远低于 PipeProtocol::MaxRequestBytes = 1 MiB 安全红线）
    static constexpr size_t kMaxChunkPayloadBytes = 384u * 1024u;
    /// 默认实时变更防抖合并窗口（毫秒）
    static constexpr uint32_t kDefaultDebounceMs = 300u;

    UserFolderIndexWorker();
    ~UserFolderIndexWorker();

    UserFolderIndexWorker(const UserFolderIndexWorker&) = delete;
    UserFolderIndexWorker& operator=(const UserFolderIndexWorker&) = delete;

    static UserFolderIndexWorker& instance();

    /// 设置快照目录（默认延迟解析至 WinUtils::getAppDataDirectory() / L"folder_indexes"）
    void setSnapshotDirectory(const std::filesystem::path& dir);

    /// 设置自定义连通性探测回调（为空则恢复默认 Win32 探测）
    void setReachabilityProbe(ReachabilityProbeFn probe);

    /// 供测试定制防抖毫秒数、退避秒序列与快照脏盘刷盘间隔
    void setTimingsForTesting(uint32_t debounceMs,
                              std::vector<uint32_t> reconnectBackoffMs,
                              uint32_t snapshotFlushDebounceMs = 200u);

    /// 更新受控目录配置。
    /// - 未激活 (DEMAND_START 休眠态) 时仅保存配置，绝不启动扫描线程、绝不探测网络、绝不唤醒服务；
    /// - 已激活时自动增量启动新增/启用项、停止并卸载禁用项、清理已删除项快照。
    void setConfigs(const std::vector<IndexedFolderConfig>& configs,
                    bool deleteSnapshotsForRemoved = true);

    /// 读取当前内存配置快照
    [[nodiscard]] std::vector<IndexedFolderConfig> getConfigs() const;

    /// 显式激活工作器（仅允许在用户显式呼出搜索或手动点击同步且搜索服务在线后调用！）
    void activate(PipeRequestFn pipeSender);

    /// 工作器是否已激活运行
    [[nodiscard]] bool isActive() const noexcept {
        return m_active.load(std::memory_order_acquire);
    }

    /// 手动触发指定目录（或 folderId 为空时全部启用目录）立即校准同步
    bool triggerSyncNow(const std::string& folderIdOrVolumeKey = {});

    /// 外部显式广播设备变更事件（测试或宿主窗口可触发，立刻唤醒离线目录重连探测）
    void notifyDeviceChange();

    /// 只读查询全部目录当前运行状态（0 锁重阻塞、0 网络探测、0 服务唤醒）
    [[nodiscard]] std::vector<IndexedFolderStatus> getStatuses() const;
    [[nodiscard]] nlohmann::json getStatusSnapshotJson() const;

    /// 优雅停止全部工作线程、取消所有 Overlapped I/O 并 join 回收（绝不残留 detached 线程）
    void shutdown();

private:
    struct FolderRuntime;

    std::filesystem::path resolveSnapshotDir() const;
    void startDeviceWatcherLocked();
    void stopDeviceWatcher();
    void startRuntimeLocked(const IndexedFolderConfig& cfg);
    void stopAndJoinRuntimes(std::vector<std::shared_ptr<FolderRuntime>>& runtimes);
    void removeFromServiceAsyncSafe(const std::string& volumeKey, const std::string& folderId);
    bool sendPipeRequest(const nlohmann::json& req, nlohmann::json& resp) const;
    bool probePathReachable(const std::wstring& normalizedRoot, std::string& outError) const;
    void runFolderWorkerLoop(const std::shared_ptr<FolderRuntime>& rt);

    mutable std::mutex m_mutex;
    std::atomic<bool> m_active{false};
    std::atomic<bool> m_shuttingDown{false};
    PipeRequestFn m_pipeSender;
    ReachabilityProbeFn m_reachabilityProbe;
    std::filesystem::path m_customSnapshotDir;
    uint32_t m_debounceMs = kDefaultDebounceMs;
    std::vector<uint32_t> m_reconnectBackoffMs = {5000u, 15000u, 60000u};
    uint32_t m_snapshotFlushDebounceMs = 8000u;

    std::vector<IndexedFolderConfig> m_configs;
    std::unordered_map<std::string, std::shared_ptr<FolderRuntime>> m_runtimes;  // key = volumeKey
    std::unordered_map<std::string, IndexedFolderStatus> m_cachedStatuses;       // 供休眠/暂停项展示状态

    // 轻量用户会话隐藏窗口：监听 WM_DEVICECHANGE，网络盘重连瞬间唤醒探测
    std::thread m_deviceWatcherThread;
    std::atomic<void*> m_deviceWatcherHwnd{nullptr};
    std::atomic<bool> m_deviceWatcherStop{false};
};

}  // namespace tools3000::search

#endif  // TOOLS3000_SEARCH_USERFOLDERINDEXWORKER_H
