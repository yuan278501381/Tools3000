#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ConfigManager — 配置管理器
//
// 特性:
//   1. JSON 格式持久化（基于 nlohmann::json）
//   2. 文件变更监控 + 热加载（ReadDirectoryChangesW）
//   3. 类型安全的 get/set 接口
//   4. 默认值回退机制
//   5. 配置变更通知（观察者模式）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_CONFIG_CONFIGMANAGER_H
#define TOOLS3000_CORE_CONFIG_CONFIGMANAGER_H

#include "core/utils/Export.h"

#include <string>
#include <string_view>
#include <filesystem>
#include <mutex>
#include <shared_mutex>
#include <condition_variable>
#include <chrono>
#include <cstdint>
#include <functional>
#include <memory>
#include <vector>
#include <optional>
#include <atomic>
#include <thread>
#include <windows.h>

#include <nlohmann/json.hpp>

namespace tools3000::core {

using json = nlohmann::json;
using ConfigChangeCallback = std::function<void(const std::string& key)>;

class TOOLS3000CORE_API ConfigManager {
public:
    /// 获取单例实例
    static ConfigManager& instance();

    /// 初始化配置管理器
    /// @param configDir 配置文件所在目录
    /// @param filename 配置文件名（默认 "config.json"）
    bool initialize(const std::filesystem::path& configDir, const std::string& filename = "config.json");

    /// 关闭（停止文件监控线程）
    void shutdown();

    // ── 类型安全的读写接口 ───────────────────────────────────────────────

    /// 获取配置值（支持 JSON Pointer 路径，如 "/gesture/trigger/button"）
    /// @tparam T 目标类型
    /// @param key JSON Pointer 路径
    /// @param defaultValue 当 key 不存在时的回退值
    template <typename T>
    T get(const std::string& key, const T& defaultValue = T{}) const {
        std::shared_lock lock(m_mutex);
        try {
            auto ptr = json::json_pointer(key);
            if (m_config.contains(ptr)) {
                return m_config.at(ptr).get<T>();
            }
        } catch (...) {
            // JSON Pointer 解析失败或类型不匹配，返回默认值
        }
        return defaultValue;
    }

    /// 设置配置值并自动保存到文件
    template <typename T>
    bool set(const std::string& key, const T& value) {
        return setJsonValue(key, json(value));
    }

    /// 以 RFC 7396 merge-patch 方式一次提交多个配置项，只触发一次落盘。
    bool mergePatch(const json& patch, const std::string& notificationKey = "*");

    /// 检查 key 是否存在
    bool has(const std::string& key) const;

    /// 删除指定 key
    bool remove(const std::string& key);

    /// 获取完整配置的 JSON 字符串（用于 IPC 传输给前端）
    std::string toJsonString(int indent = 2) const;

    /// 从 JSON 字符串批量更新（用于前端 IPC 回写）
    bool fromJsonString(const std::string& jsonStr);

    /// 清空当前配置并立即持久化。调用方随后会回退到各模块的默认值。
    bool reset();

    /// 立即将当前待刷脏配置同步原子落盘（供测试断言、关键阶段点与退出收尾调用）
    bool flush();

    /// 获取累计物理原子落盘次数（供性能监测与合并刷盘单测校验）
    uint64_t diskWriteCount() const noexcept;

    /// 获取内存配置单调递增版本号（每次配置写入/热加载原子递增，供渲染热路径零锁校验缓存一致性）
    uint64_t version() const noexcept;

    /// 获取当前已初始化的配置文件完整路径（只读副本，未初始化时返回空路径）
    std::filesystem::path configFilePath() const;

    // ── 配置变更通知 ─────────────────────────────────────────────────────

    /// 注册变更回调（返回回调 ID，用于取消注册）
    size_t onChange(ConfigChangeCallback callback);

    /// 取消注册变更回调
    void removeOnChange(size_t callbackId);

    /// 清空所有变更回调（供插件卸载前统一释放跨 DLL std::function 闭包）
    void clearCallbacks();

    // ── 导入/导出 ────────────────────────────────────────────────────────

    /// 导出配置到文件
    bool exportTo(const std::filesystem::path& filePath) const;

    /// 从文件导入配置（合并模式，不会清除未包含的 key）
    bool importFrom(const std::filesystem::path& filePath);

    ~ConfigManager();

private:
    ConfigManager() = default;
    ConfigManager(const ConfigManager&) = delete;
    ConfigManager& operator=(const ConfigManager&) = delete;

    /// 从文件加载配置
    bool load(bool* changed = nullptr);

    /// 保存配置到文件
    bool save() const;

    /// m_ioMutex 已持有时，将快照原子写入配置文件。
    bool writeSnapshotLocked(const json& snapshot) const;

    bool setJsonValue(const std::string& key, json value);

    /// 通知所有观察者
    void notifyChange(const std::string& key);

    /// 文件变更监控线程函数
    void watchFileChanges();

    /// 后台 200ms 脏合并异步刷盘工作线程
    void flushWorkerLoop();
    void markDirtyAndScheduleFlush();
    bool flushPendingDirty();
    bool hasPendingDirty() const noexcept;

    struct CallbackEntry {
        size_t id = 0;
        ConfigChangeCallback callback;
        std::mutex stateMutex;
        std::condition_variable idle;
        std::vector<DWORD> activeThreadIds;
        size_t activeCalls = 0;
        bool accepting = true;
        bool clearCallbackOnIdle = false;
    };

    void retireCallback(const std::shared_ptr<CallbackEntry>& entry);

    json m_config;
    std::filesystem::path m_configFilePath;
    mutable std::shared_mutex m_mutex;
    mutable std::mutex m_ioMutex;
    mutable std::mutex m_callbackMutex;

    // 变更通知（按独立条目跟踪在途回调，退订时排空屏障对齐 EventBus::unsubscribeAndWait，
    // 彻底杜绝后台 watchFileChanges 线程与插件 DLL shutdown/FreeLibrary 竞态触发 UAF）
    std::vector<std::shared_ptr<CallbackEntry>> m_callbacks;
    std::atomic<size_t> m_nextCallbackId{1};

    // 200ms 有界窗口异步脏合并刷盘
    mutable std::mutex m_flushMutex;
    std::condition_variable m_flushCv;
    std::thread m_flushThread;
    std::atomic<bool> m_flushRunning{false};
    uint64_t m_dirtySeq = 0;
    uint64_t m_flushedSeq = 0;
    bool m_dirty = false;
    std::chrono::steady_clock::time_point m_dirtyDeadline{};
    mutable std::atomic<uint64_t> m_diskWriteCount{0};
    std::atomic<uint64_t> m_version{1};

    // 文件监控
    std::thread m_watchThread;
    std::atomic<bool> m_watchRunning{false};
    HANDLE m_watchStopEvent = nullptr;
    mutable std::filesystem::file_time_type m_lastLoadedWriteTime{};
    mutable uintmax_t m_lastLoadedFileSize = 0;
    mutable bool m_hasFileStamp = false;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_CONFIG_CONFIGMANAGER_H
