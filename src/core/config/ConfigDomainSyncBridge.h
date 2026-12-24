#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ConfigDomainSyncBridge — 配置层自动脏域合并同步桥 (SSOT)
//
// 职责:
//   1. 订阅 ConfigManager 配置变更事件，将任意 JSON Pointer 配置键映射至标准设置领域；
//   2. 严格忽略非设置态高频内部路径（/onboarding/*、/stats/*、/windowPlacement/* 等）；
//   3. 零裸线程（Rule-H2）：通过宿主注入的 Win32 定时器调度器实现 80ms 脏域合并防抖；
//   4. 后台零唤醒：消费者（GPUI 宿主）未连接时 0 开销静默跳过，绝不拉起隐藏宿主进程；
//   5. 严格遵守 DLL 导出铁律：所有非模板成员方法与单例实现均下沉至 .cpp。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_CONFIG_CONFIGDOMAINSYNCBRIDGE_H
#define TOOLS3000_CORE_CONFIG_CONFIGDOMAINSYNCBRIDGE_H

#include "core/utils/Export.h"

#include <cstddef>
#include <functional>
#include <mutex>
#include <set>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {

class TOOLS3000CORE_API ConfigDomainSyncBridge {
public:
    using ScheduleFlushFn = std::function<void()>;
    using IsConsumerActiveFn = std::function<bool()>;
    using EmitDomainsFn = std::function<void(const std::vector<std::string>&)>;

    /// 获取全局单例实例
    static ConfigDomainSyncBridge& instance();

    /// 纯静态映射：将配置键（支持 "/capture/..." 或 "capture/..."）映射至标准设置领域名；
    /// 对 "*" 返回 "*"；非设置态内部键或未识别键返回空 string_view。
    [[nodiscard]] static std::string_view mapConfigKeyToSyncDomain(std::string_view key) noexcept;

    /// 启动同步桥并向 ConfigManager 注册变更监听（若已启动会先安全 stop()）
    void start(ScheduleFlushFn scheduleFlush,
               IsConsumerActiveFn isConsumerActive,
               EmitDomainsFn emitDomains);

    /// 停止同步桥：先经 ConfigManager::removeOnChange 排空在途回调，再清空待刷集合与回调
    void stop();

    /// 处理单个配置键变更（线程安全：映射 -> 活跃校验 -> 合并去重 -> 首次触发宿主防抖调度）
    void onConfigKeyChanged(std::string_view key);

    /// 宿主防抖定时器到期回调：原子取出排序去重后的脏域列表并派发（若消费者仍活跃）
    void flushPending();

private:
    ConfigDomainSyncBridge();
    ~ConfigDomainSyncBridge();
    ConfigDomainSyncBridge(const ConfigDomainSyncBridge&) = delete;
    ConfigDomainSyncBridge& operator=(const ConfigDomainSyncBridge&) = delete;

    std::mutex m_lifecycleMutex;
    std::mutex m_stateMutex;
    size_t m_subId = 0;
    bool m_active = false;
    bool m_flushScheduled = false;
    bool m_wildcardPending = false;
    std::set<std::string> m_pendingDomains;
    ScheduleFlushFn m_scheduleFlush;
    IsConsumerActiveFn m_isConsumerActive;
    EmitDomainsFn m_emitDomains;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_CONFIG_CONFIGDOMAINSYNCBRIDGE_H
