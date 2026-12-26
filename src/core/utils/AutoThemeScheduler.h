#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// AutoThemeScheduler.h — 自动深浅色主题调度引擎（GitHub Issue #535 克制 MVP）
//
// 设计原则：
//   1. 默认完全关闭，零额外后台线程、零常驻内存增量（由主消息循环既有定时滴答 60s 轻检驱动）；
//   2. 100% 纯离线：固定时段切换 + NOAA 天文公式日出日落（0 联网、0 IP 定位、0 系统定位权限）；
//   3. 严格幂等 + 非阻塞广播：仅当注册表值与目标确实不同时写入 HKCU\...\Personalize，
//      且经 SendMessageTimeoutW(WM_SETTINGCHANGE) + SendNotifyMessageW + WM_THEMECHANGED
//      非阻塞广播通知 Win11 壳层/资源管理器，严禁裸 SendMessage；
//   4. 开启前快照与关闭无损自动回滚：持久化 preEnableSnapshot，关闭总开关时按项精准还原未被手动干预的主题；
//   5. 全屏独占/录屏避让 + 休眠唤醒校准：延后切换，退出全屏后下一次心跳自动补切；
//   6. 测试防连坐：dryRun=true 或环境变量 TOOLS3000_AUTO_THEME_DRY_RUN=1 绝不触碰真实 HKCU 注册表；
//   7. DLL 导出红线：所有 TOOLS3000CORE_API 非模板函数与成员实现 100% 下沉至 .cpp。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_AUTOTHEMESCHEDULER_H
#define TOOLS3000_CORE_UTILS_AUTOTHEMESCHEDULER_H

#include "core/utils/Export.h"
#include "core/utils/WinUtils.h"

#include <cstdint>
#include <functional>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::core {

/// 自动深浅色切换模式
enum class AutoThemeMode : uint8_t {
    Schedule = 0,  ///< 固定时段切换（默认：07:00 浅色 / 19:00 深色）
    Sun = 1        ///< 纯离线 NOAA 天文日出日落切换
};

/// 主题切换生效范围
enum class AutoThemeScope : uint8_t {
    SystemAndApps = 0,  ///< 同时切换 Windows 系统任务栏与应用
    AppsOnly = 1,       ///< 仅切换 Windows 应用主题（AppsUseLightTheme）
    Tools3000Only = 2   ///< 仅切换 Tools3000 自身（默认：零注册表写入、零侵入）
};

/// 高纬度极昼/极夜状态枚举
enum class PolarState : uint8_t {
    Normal = 0,     ///< 正常日出日落交替
    PolarDay = 1,   ///< 极昼（太阳全天在地平线以上）
    PolarNight = 2  ///< 极夜（太阳全天在地平线以下）
};

/// 内置城市经纬度预设条目（SSOT：16 个常见国内外代表城市）
struct AutoThemeCityPreset {
    const char* id = "";
    const char* nameZh = "";
    const char* nameEn = "";
    double latitude = 0.0;
    double longitude = 0.0;
};

/// 本地公历时间与相对 UTC 时区偏移快照（零隐式全局时区依赖）
struct AutoThemeLocalDateTime {
    int year = 2026;
    int month = 1;
    int day = 1;
    int hour = 12;
    int minute = 0;
    int tzOffsetMinutes = 480;  ///< 本地时间相对 UTC 偏移分钟数（如北京时间 +480，纽约夏令时 -240）
};

/// 纯离线 NOAA 天文日出日落计算结果
struct SunTimesResult {
    bool valid = false;               ///< 输入坐标与日期是否合法
    bool polarDayOrNight = false;     ///< 是否处于极昼或极夜（此时安全回退至固定时段）
    PolarState polarState = PolarState::Normal;
    int sunriseMinute = 420;          ///< 本地日出分钟数 [0, 1439]（仅 Normal 时有天文意义）
    int sunsetMinute = 1140;          ///< 本地日落分钟数 [0, 1439]（仅 Normal 时有天文意义）
    double solarNoonMinute = 720.0;   ///< 太阳正午本地分钟数（诊断辅助）
};

/// 自动深浅色调度完整持久化配置（映射到 /general/autoTheme/*）
struct AutoThemeConfig {
    bool enabled = false;
    AutoThemeMode mode = AutoThemeMode::Schedule;
    std::string lightTime = "07:00";
    std::string darkTime = "19:00";
    std::string cityId = "beijing";
    double latitude = 39.9042;
    double longitude = 116.4074;
    int sunriseOffsetMin = 0;
    int sunsetOffsetMin = 0;
    AutoThemeScope scope = AutoThemeScope::Tools3000Only;
    bool deferInFullscreen = true;
    bool systemRegistryConfirmed = false;  ///< 是否已获用户显式弹窗授权修改 Windows Personalize 注册表
};

/// 时段与日出日落纯函数评估快照
struct AutoThemeScheduleEvaluation {
    bool effectiveDesiredDark = false;
    bool polarDayOrNight = false;
    PolarState polarState = PolarState::Normal;
    int effectiveLightMinute = 420;
    int effectiveDarkMinute = 1140;
    std::string todaySunrise;       ///< 天文日出 "HH:MM"（极昼/极夜或坐标非法时为空）
    std::string todaySunset;        ///< 天文日落 "HH:MM"（极昼/极夜或坐标非法时为空）
    std::string effectiveLightTime; ///< 实际生效的浅色切换点 "HH:MM"
    std::string effectiveDarkTime;  ///< 实际生效的深色切换点 "HH:MM"
};

/// 开启自动深浅色前的系统与软件原始四元主题快照（持久化于 /general/autoTheme/preEnableSnapshot）
struct AutoThemePreEnableSnapshot {
    bool valid = false;
    bool hasSystemLight = false;
    bool systemLight = true;
    bool hasAppsLight = false;
    bool appsLight = true;
    bool hasColorPrevalence = false;
    bool colorPrevalence = false;
    std::string tools3000Theme = "system";
    std::optional<bool> lastWrittenSystemLight;
    std::optional<bool> lastWrittenAppsLight;
    std::optional<bool> lastWrittenColorPrevalence;
    std::optional<std::string> lastWrittenTools3000Theme;
};

/// 单次评估/应用执行结果快照（同步供 RPC 返回与单元测试断言）
struct AutoThemeApplyResult {
    AutoThemeConfig config;
    AutoThemeScheduleEvaluation evaluation;
    bool deferredByFullscreen = false;
    bool applied = false;   ///< 本次是否执行了实际应用（非关闭/非延后/非 dryRun）
    bool changed = false;   ///< 是否有注册表键或 Tools3000 主题配置发生实质变更
    bool dryRun = false;    ///< 本次是否处于防连坐 dryRun 模式
    std::optional<bool> lastAppliedDark;
    std::optional<bool> currentSystemAppsLight;
    std::optional<bool> currentSystemShellLight;
    std::optional<bool> currentSystemColorPrevalence;
    bool hasPreEnableSnapshot = false;
};

/// 测试替身：自定义系统主题读写回调（仅用于单元测试隔离，绝不触碰真实 HKCU）
struct AutoThemeSystemHooks {
    std::function<std::optional<bool>()> readSystemLight;      ///< true=浅色(1), false=深色(0)
    std::function<std::optional<bool>()> readAppsLight;        ///< true=浅色(1), false=深色(0)
    std::function<bool(std::optional<bool> setSystemLight,
                       std::optional<bool> setAppsLight,
                       bool broadcast)> writeSystemTheme;
    std::function<std::optional<bool>()> readColorPrevalence;  ///< true=任务栏显示重点色(1), false=关闭(0)
    std::function<bool(std::optional<bool> setSystemLight,
                       std::optional<bool> setAppsLight,
                       std::optional<bool> setColorPrevalence,
                       bool broadcast)> writeSystemThemeEx;    ///< 完整四元写回钩子（含 ColorPrevalence）
};

// ─────────────────────────────────────────────────────────────────────────────
// 纯函数 API（零副作用、100% 确定性、全量可单测，实现全部下沉 .cpp）
// ─────────────────────────────────────────────────────────────────────────────

/// 解析 "HH:MM" 时间串为当日分钟数 [0, 1439]（严格校验 00..23 与 00..59）
TOOLS3000CORE_API std::optional<int> parseAutoThemeHhMm(std::string_view text) noexcept;

/// 将当日分钟数规范化到 [0, 1439] 并格式化为 "HH:MM"
TOOLS3000CORE_API std::string formatAutoThemeHhMm(int minuteOfDay);

/// 将任意分钟数折叠到 [0, 1439]
TOOLS3000CORE_API int wrapMinuteOfDay(int minuteOfDay) noexcept;

/// 解析与序列化切换模式（"schedule" | "sun"）
TOOLS3000CORE_API std::optional<AutoThemeMode> parseAutoThemeMode(std::string_view text) noexcept;
TOOLS3000CORE_API const char* autoThemeModeToString(AutoThemeMode mode) noexcept;

/// 解析与序列化切换范围（"system_and_apps" | "apps_only" | "tools3000_only"）
TOOLS3000CORE_API std::optional<AutoThemeScope> parseAutoThemeScope(std::string_view text) noexcept;
TOOLS3000CORE_API const char* autoThemeScopeToString(AutoThemeScope scope) noexcept;

/// 序列化极昼/极夜状态（"normal" | "polar_day" | "polar_night"）
TOOLS3000CORE_API const char* polarStateToString(PolarState state) noexcept;

/// 获取内置 16 个国内外代表城市经纬度预设只读列表（SSOT）
TOOLS3000CORE_API const std::vector<AutoThemeCityPreset>& builtinAutoThemeCityPresets();

/// 按城市 ID 查找内置预设（大小写不敏感，"custom" 或未知 ID 返回 nullptr）
TOOLS3000CORE_API const AutoThemeCityPreset* findAutoThemeCityPreset(std::string_view cityId) noexcept;

/// 100% 纯离线 NOAA 天文日出日落公式（支持南北半球、东西经、夏令时/本地时区偏移与极昼/极夜安全边界）
TOOLS3000CORE_API SunTimesResult computeLocalSunTimes(
    int year,
    int month,
    int day,
    double latDeg,
    double lonDeg,
    int tzOffsetMinutes) noexcept;

/// 按当前分钟数与浅/深色切换分钟点（支持跨午夜时段）判定当前应否处于深色模式
TOOLS3000CORE_API bool evaluateDesiredDarkForMinutes(
    int nowMinuteOfDay,
    int lightMinuteOfDay,
    int darkMinuteOfDay) noexcept;

/// 根据配置与本地日期时间计算完整时段评估快照（极昼/极夜自动安全回退至 lightTime/darkTime）
TOOLS3000CORE_API AutoThemeScheduleEvaluation evaluateAutoThemeSchedule(
    const AutoThemeConfig& config,
    const AutoThemeLocalDateTime& localNow);

/// 全屏独占/录屏避让纯决策函数（forceApply=true 时不延后）
TOOLS3000CORE_API bool shouldDeferAutoThemeSwitch(
    bool deferInFullscreen,
    bool forceApply,
    bool isRecordingActive,
    FullscreenScene foregroundScene,
    FullscreenPolicyMode fullscreenPolicyMode,
    bool isD3dExclusiveFullscreen) noexcept;

/// 检测进程环境是否开启了防连坐 dry-run（环境变量 TOOLS3000_AUTO_THEME_DRY_RUN=1/true/yes）
TOOLS3000CORE_API bool isAutoThemeDryRunEnvEnabled();

// ─────────────────────────────────────────────────────────────────────────────
// AutoThemeScheduler — 自动深浅色主题调度控制器（零额外线程，由主循环 60s 滴答驱动）
// ─────────────────────────────────────────────────────────────────────────────

class TOOLS3000CORE_API AutoThemeScheduler {
public:
    /// 主消息循环心跳节流间隔（60 秒轻检一次）
    static constexpr uint64_t kHeartbeatIntervalMs = 60'000ULL;
    /// 偏移分钟数合法边界（±60 分钟）
    static constexpr int kMinSunOffsetMinutes = -60;
    static constexpr int kMaxSunOffsetMinutes = 60;

    static AutoThemeScheduler& instance();

    /// 初始化调度器：同步配置开关、订阅录屏状态事件，若已启用则立即校准当前时段
    void initialize();

    /// 停机清理：安全退订事件总线（排空在途回调），重置运行态
    void shutdown();

    /// 主消息循环定时滴答入口（默认 60 秒节流；未启用时 O(1) 原子快返，零额外线程）
    void onHeartbeatTick();

    /// 系统休眠/睡眠唤醒入口（WM_POWERBROADCAST 恢复时无视节流立即校准一次）
    void onPowerResume();

    /// 显式同步录屏活跃状态（亦自动通过 RecordingStateChangedEvent 同步）
    void setRecordingActive(bool active) noexcept;

    /// 从 ConfigManager 读取并规范化当前配置（/general/autoTheme/*）
    AutoThemeConfig loadConfig() const;

    /// 评估当前时段并按需幂等应用（dryRun=true 时绝不修改真实 HKCU 注册表与配置）
    AutoThemeApplyResult evaluateAndApply(bool forceApply = false, bool dryRun = false);

    /// RPC 处理器：`general.getAutoThemeState`
    nlohmann::json getStateJson() const;

    /// RPC 处理器：`general.updateAutoThemeSettings`
    nlohmann::json updateSettingsFromJson(const nlohmann::json& params);

    /// RPC 处理器：`general.applyAutoThemeNow`
    nlohmann::json applyNowFromJson(const nlohmann::json& params);

    // ── 单元测试确定性隔离钩子（生产路径均为 nullptr / nullopt）──────────────

    void setDryRunOverrideForTesting(std::optional<bool> dryRunOverride);
    void setClockOverrideForTesting(std::function<AutoThemeLocalDateTime()> clockFn);
    void setMonotonicMsOverrideForTesting(std::function<uint64_t()> monotonicMsFn);
    void setFullscreenProbeOverrideForTesting(std::function<bool(bool deferInFullscreen, bool forceApply)> probeFn);
    void setSystemThemeHooksForTesting(std::optional<AutoThemeSystemHooks> hooks);
    void resetRuntimeStateForTesting();

private:
    AutoThemeScheduler();
    ~AutoThemeScheduler();
    AutoThemeScheduler(const AutoThemeScheduler&) = delete;
    AutoThemeScheduler& operator=(const AutoThemeScheduler&) = delete;

    AutoThemeLocalDateTime currentLocalDateTime() const;
    uint64_t currentMonotonicMs() const noexcept;
    bool computeEffectiveDryRun(bool dryRunArg) const;
    std::optional<AutoThemeSystemHooks> copySystemThemeHooks() const;
    AutoThemePreEnableSnapshot loadPreEnableSnapshot() const;
    void persistPreEnableSnapshot(const AutoThemePreEnableSnapshot& snapshot, bool flushNow);
    void clearPreEnableSnapshot(bool flushNow);
    AutoThemePreEnableSnapshot captureCurrentThemeSnapshot(
        const std::optional<AutoThemeSystemHooks>& hooksCopy) const;
    struct RegistryRestoreOutcome {
        bool restored = false;
        std::optional<bool> restoredSystemLight;
        std::optional<bool> restoredAppsLight;
        std::optional<bool> restoredColorPrevalence;
    };

    RegistryRestoreOutcome restoreWindowsRegistryFromSnapshot(
        const AutoThemePreEnableSnapshot& snap,
        const std::optional<AutoThemeSystemHooks>& hooksCopy) const;
    void populateSystemThemeProbe(AutoThemeApplyResult& res,
                                  const std::optional<AutoThemeSystemHooks>& hooksCopy) const;
    nlohmann::json buildStateJsonFromResult(const AutoThemeApplyResult& res,
                                            bool includeApplyFlags) const;

    mutable std::mutex m_mutex;
    bool m_initialized = false;
    bool m_enabledAtomicCache = false;
    bool m_deferredByFullscreen = false;
    bool m_recordingActive = false;
    uint64_t m_lastHeartbeatMs = 0;
    std::optional<bool> m_lastAppliedDark;
    AutoThemePreEnableSnapshot m_preEnableSnapshot;
    uint64_t m_recordingSubId = 0;

    // 测试隔离钩子（受 m_mutex 保护，执行外部回调前始终先拷贝快照并释放锁）
    std::optional<bool> m_dryRunOverrideForTesting;
    std::function<AutoThemeLocalDateTime()> m_clockOverrideForTesting;
    std::function<uint64_t()> m_monotonicMsOverrideForTesting;
    std::function<bool(bool, bool)> m_fullscreenProbeOverrideForTesting;
    std::optional<AutoThemeSystemHooks> m_systemThemeHooksForTesting;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_AUTOTHEMESCHEDULER_H
