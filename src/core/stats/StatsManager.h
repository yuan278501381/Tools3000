#ifndef TOOLS3000_CORE_STATS_STATSMANAGER_H
#define TOOLS3000_CORE_STATS_STATSMANAGER_H

#include "core/utils/Export.h"

#include <array>
#include <mutex>
#include <condition_variable>
#include <string>
#include <string_view>
#include <unordered_map>
#include <vector>
#include <atomic>
#include <thread>
#include <nlohmann/json.hpp>

namespace tools3000::core {

struct TOOLS3000CORE_API DailyStats {
    uint64_t totalKeys = 0;
    uint64_t leftClicks = 0;
    uint64_t rightClicks = 0;
    double mouseDistance = 0.0;
    uint64_t scrolls = 0;
    std::unordered_map<int, uint64_t> keyMap;

    nlohmann::json toJson() const;
    static DailyStats fromJson(const nlohmann::json& j);
};

/// 纯本地留存的陪伴天数与核心效率操作里程碑快照（零上传、不受键鼠统计开关影响）
struct TOOLS3000CORE_API LocalEngagementSnapshot {
    int activeDays = 0;
    uint64_t coreActionCount = 0;
    std::string lastActiveDay;
};

class TOOLS3000CORE_API StatsManager {
public:
    /// 统计配置键与默认值单一事实源
    static constexpr const char* kConfigKeyEnabled = "/stats/enabled";
    static constexpr const char* kConfigKeyCountKeyRepeat = "/stats/countKeyRepeat";
    static constexpr bool kDefaultCollectionEnabled = true;
    static constexpr bool kDefaultCountKeyRepeat = false;

    /// 系统低级钩子无锁计数槽容量：覆盖标准 VK (0x00..0xFF) 与扩展合成键码（如小键盘回车 0x10D）
    static constexpr size_t kTrackedKeySlotCount = 512;

    static StatsManager& instance();

    void initialize();
    void shutdown();

    /// OS 关机快车道专用：零 join 同步合并当前未落盘原子统计并原子写入 stats.json
    void flushForShutdown();

    // 采集开关与连发策略（原子无锁，热同步自 /stats/enabled 与 /stats/countKeyRepeat）
    void setCollectionEnabled(bool enabled) noexcept;
    bool isCollectionEnabled() const noexcept;
    void setCountKeyRepeat(bool enabled) noexcept;
    bool isCountKeyRepeat() const noexcept;

    // 记录事件
    void recordKey(int virtualKey);
    void recordLeftClick();
    void recordRightClick();
    void recordScroll();
    void recordMouseDistance(double pixels);

    // 细粒度子功能真实月活记录（严格仅接受白名单短码，零路径/零内容/零窗口名/零时间戳）
    static bool isWhitelistedFeatureUsageCode(std::string_view featureCode) noexcept;
    static std::vector<std::string> whitelistedFeatureUsageCodes();
    static std::string currentUtcMonthKey();
    void recordFeatureUsage(std::string_view featureCode);
    // 钩子/极端高频热路径专用无锁月活登记（单条原子位掩码，0 锁、0 分配、0 系统调用）
    void recordFeatureUsageLockFree(std::string_view featureCode) noexcept;
    void recordFeatureUsageForMonth(std::string_view featureCode, std::string_view monthKey);
    std::vector<std::string> getMonthlyUsedFeatures(const std::string& monthKey = "");
    std::unordered_map<std::string, uint64_t> getAllFeatureUsageCounts(const std::string& monthKey = "");
    void clearFeatureUsage(const std::string& monthKey = "");

    // 获取数据
    DailyStats getTodayStats();
    nlohmann::json getHistory(int days);
    nlohmann::json getTotalStats();
    LocalEngagementSnapshot getLocalEngagementSnapshot();
    void clearToday();
    void clearAll();

private:
    StatsManager() = default;
    ~StatsManager();

    std::string getCurrentDateStr() const;
    void loadFromFile();
    bool saveToFile();
    void checkDateRollover(); // 检查是否跨天并清空内存或保存上一天
    void flushPending(bool forceSave);
    void flushLoop();
    uint32_t currentUtcMonthCompactCached() noexcept;
    void drainPendingFeatureUsageLocked();
    void syncCurrentMonthFeatureMaskLocked();

    std::mutex m_lifecycleMutex;
    std::mutex m_mutex;
    std::string m_currentDate;
    DailyStats m_todayStats;

    // 保存所有历史数据的 JSON 对象 (或者只加载当天，但由于要返回 history，我们把所有的都存一个大 json)
    nlohmann::json m_historyData;

    // 按 UTC 自然月 (YYYY-MM) 记录的白名单子功能使用次数（仅用于本地诊断与月度匿名白名单去重）
    std::unordered_map<std::string, std::unordered_map<std::string, uint64_t>> m_featureUsageByMonth;

    // 当月子功能月活无锁去重位图快路径（最多覆盖 64 个白名单短码，重复调用约数纳秒且绝不反复置脏刷盘）
    static constexpr size_t kMaxFastTrackedFeatures = 64;
    std::atomic<uint64_t> m_cachedUtcMonthTickMs{0};
    std::atomic<uint32_t> m_cachedUtcMonthCompact{0};  // YYYY * 100 + MM
    std::atomic<uint32_t> m_recordedMonthCompact{0};   // m_recordedFeatureMask 对应的 UTC 年月
    std::atomic<uint64_t> m_recordedFeatureMask{0};    // 当月已落内存的白名单短码位图
    std::atomic<uint64_t> m_pendingFeatureMask{0};     // 无锁热路径待合并白名单短码位图
    int m_localActiveDays = 0;                         // 纯本地累计不重复活跃自然日数
    std::string m_localLastActiveDay;                  // 最近已计入活跃日的本地日期 (YYYY-MM-DD)
    uint64_t m_localCoreActionCount = 0;               // 纯本地累计核心效率操作触发次数
    std::atomic<uint64_t> m_pendingCoreActions{0};     // 无锁热路径待合并核心效率操作次数
    
    std::atomic<bool> m_initialized{false};
    std::atomic<bool> m_collectionEnabled{kDefaultCollectionEnabled};
    std::atomic<bool> m_countKeyRepeat{kDefaultCountKeyRepeat};
    uint64_t m_lastSaveTick = 0;
    bool m_dirty = false;

    // 系统低级钩子只做无锁原子累加；合并、跨日和磁盘 I/O 由后台线程处理。
    std::array<std::atomic<uint64_t>, kTrackedKeySlotCount> m_pendingKeys{};
    std::atomic<uint64_t> m_pendingTotalKeys{0};
    std::atomic<uint64_t> m_pendingLeftClicks{0};
    std::atomic<uint64_t> m_pendingRightClicks{0};
    std::atomic<uint64_t> m_pendingScrolls{0};
    std::atomic<double> m_pendingMouseDistance{0.0};
    std::atomic<bool> m_flushRunning{false};
    std::thread m_flushThread;
    std::mutex m_flushWaitMutex;
    std::condition_variable m_flushCv;
};

} // namespace tools3000::core

#endif // TOOLS3000_CORE_STATS_STATSMANAGER_H
