#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScopeRule — 手势作用域规则引擎
//
// 决定在哪些窗口/进程中启用/禁用特定手势配置。
// 优先级: 窗口句柄 > 窗口类名 > 显式禁用规则 > 特殊系统目标(桌面/任务栏) > 进程名 > 全局默认
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_SCOPERULE_H
#define TOOLS3000_GESTURE_SCOPERULE_H

#include <windows.h>
#include <string>
#include <string_view>
#include <vector>
#include <optional>
#include <regex>
#include <list>
#include <unordered_map>
#include <mutex>
#include <nlohmann/json.hpp>

namespace tools3000::gesture {

/// 规则匹配模式
enum class MatchMode {
    Exact,      // 精确匹配
    Wildcard,   // 通配符 (*.exe)
    Regex       // 正则表达式
};

/// 规则作用效果
enum class RuleEffect {
    Enable,     // 在匹配的窗口中启用手势
    Disable,    // 在匹配的窗口中禁用手势
    UseProfile  // 使用指定的手势配置集
};

/// 单条作用域规则
struct ScopeRule {
    std::string id;              // 唯一标识
    std::string name;            // 人类可读名称 (如 "Chrome 浏览器", "VS Code")
    bool enabled = true;         // 规则是否启用

    // 匹配条件 (至少设置一个)
    std::string processName;     // 进程名 (如 "chrome.exe")
    std::string windowClass;     // 窗口类名 (如 "Chrome_WidgetWin_1")
    std::string windowTitle;     // 窗口标题 (可选；非空时按 matchMode 校验，且与已填进程名/类名取 AND)
    HWND windowHandle = nullptr; // 窗口句柄 (运行时动态捕获)
    MatchMode matchMode = MatchMode::Exact;

    // 效果
    RuleEffect effect = RuleEffect::Enable;
    std::string profileName;     // effect == UseProfile 时使用的配置集名称

    // 预编译正则与通配符缓存 (消除热路径动态编译开销)
    mutable std::optional<std::wregex> compiledClassRegex;
    mutable std::optional<std::wregex> compiledProcRegex;
    mutable std::optional<std::wregex> compiledTitleRegex;
    mutable bool classRegexAttempted = false;
    mutable bool procRegexAttempted = false;
    mutable bool titleRegexAttempted = false;
    void compileRegexes() const;

    /// 检查此规则是否匹配给定的窗口（windowTitle 缺省且 hwnd 非空时自动通过 GetWindowTextW 读取）
    bool matches(HWND hwnd,
                 const std::wstring& processName,
                 const std::wstring& className,
                 const std::wstring& windowTitle = L"") const;

    /// 序列化
    nlohmann::json toJson() const;
    static ScopeRule fromJson(const nlohmann::json& j);
};

/// 作用域规则引擎
/// 优先级：窗口句柄 > 窗口标题 > 窗口类名 > 桌面/任务栏 > 显式进程规则 > 内置浏览器通用("browser") > 全局默认("")

/// 纯函数：判定进程名（支持完整路径、大小写不敏感、兼容带/不带 .exe 后缀）是否属于主流桌面浏览器。
/// 与前端 GPUI `BROWSER_PROCESS_NAMES` 保持 100% 同构单一事实源 (Issue #481)。
bool isKnownBrowserProcessName(std::wstring_view processName) noexcept;

class ScopeRuleEngine {
public:
    /// 评估给定窗口应使用哪个手势配置
    /// @return profileName (空字符串表示使用全局默认配置, nullopt 表示手势被禁用)
    std::optional<std::string> evaluate(HWND hwnd) const;

    /// 纯上下文评估入口（支持无窗口句柄单元测试直接验证桌面/任务栏、窗口标题、浏览器兜底与自定义禁用优先级）
    std::optional<std::string> evaluateWindow(
        HWND hwnd,
        const std::wstring& processName,
        const std::wstring& className,
        bool isDesktop = false,
        bool isTaskbar = false,
        const std::wstring& windowTitle = L"") const;

    /// 启用/关闭内置「浏览器通用 ("browser")」兜底路由（当 GestureEngine 存在 "browser" Profile 时启用；
    /// 状态变化时自动失效评估缓存，严禁抢占用户显式配置的禁用/专属进程/类名/标题规则）。
    void setBrowserFallbackEnabled(bool enabled);
    bool isBrowserFallbackEnabled() const;

    /// 判断窗口是否显式命中用户配置的 ScopeRule(UseProfile)，排除内置 "browser" / 桌面 / 任务栏兜底，
    /// 避免浏览器全屏视频或普通桌面被误判为「用户显式覆盖了全屏/远控免打扰」。
    bool hasExplicitProfileRule(HWND hwnd) const;

    /// 当前是否配置了至少一条启用的窗口标题匹配规则（用于避免无标题规则时的轮询开销）
    bool hasTitleRules() const;

    /// 添加规则
    void addRule(const ScopeRule& rule);

    /// 删除规则
    void removeRule(const std::string& ruleId);

    /// 批量添加规则
    void addRules(const std::vector<ScopeRule>& rules);

    /// 批量删除规则
    void removeRules(const std::vector<std::string>& ruleIds);

    /// 获取所有规则
    std::vector<ScopeRule> getRules() const;

    /// 清除所有规则
    void clearRules();

    /// 主动清空评估与进程名缓存（线程安全：Profile 更新/规则重载时立即失效陈旧结果，杜绝毒缓存）
    void invalidateCaches() const;

    /// 从 JSON 加载
    void loadFromJson(const nlohmann::json& j);

    /// 导出为 JSON
    nlohmann::json toJson() const;

    /// 获取窗口信息（缓存友好；自动解析 UWP ApplicationFrameHost 真身进程名）
    struct WindowInfo {
        HWND hwnd;
        std::wstring processName;
        std::wstring className;
        std::wstring windowTitle;
    };

    WindowInfo getWindowInfo(HWND hwnd) const;

private:
    std::vector<ScopeRule> m_rules;
    bool m_browserFallbackEnabled = false;

    std::optional<std::string> evaluateUnlocked(
        HWND hwnd,
        const std::wstring& className,
        bool isDesktop,
        bool isTaskbar,
        const std::wstring* knownProcessName,
        const std::wstring* knownWindowTitle = nullptr,
        bool* outUnresolvedProcessLookup = nullptr,
        bool allowBrowserFallback = true) const;

    /// 清除所有缓存（规则变更时调用）
    void invalidateCache() const;

    // ── LRU 评估缓存 ─────────────────────────────────────────────────
    // 在鼠标钩子热路径上，前台窗口很少变化，缓存命中率 >95%
    struct CacheEntry {
        std::optional<std::string> result;
        std::list<uint64_t>::iterator lruIt;
    };
    static constexpr size_t MAX_CACHE_SIZE = 32;

    mutable std::unordered_map<uint64_t, CacheEntry> m_evaluateCache;
    mutable std::list<uint64_t> m_cacheLru;

    // PID → 进程名缓存
    mutable std::unordered_map<DWORD, std::wstring> m_processNameCache;
    mutable std::mutex m_mutex;
};

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_SCOPERULE_H
