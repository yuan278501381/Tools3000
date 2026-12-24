#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// InstalledAppIndex.h — 进程内超轻量应用索引 + 统一 Frecency + 3 档融合排序器
//
// 核心设计原则:
//   1. 超轻量内存 (< 500 KB)，零后台轮询线程，按需懒加载 + 60s 节流刷新；
//   2. 100% 进程内离线运行，支持 `app:` 显式前缀，严守 DEMAND_START 不唤醒搜索服务；
//   3. 全链路 Unicode *W Win32 API + WinUtils::pathToUtf8，严禁 .string() 或 ANSI API；
//   4. 提供主进程统一 Frecency 计数持久化与 3 档可配置结果优先级融合排序器。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SEARCH_INSTALLEDAPPINDEX_H
#define TOOLS3000_SEARCH_INSTALLEDAPPINDEX_H

#include "core/utils/ReapableThreadSlot.h"
#include <nlohmann/json.hpp>

#include <atomic>
#include <condition_variable>
#include <cstddef>
#include <cstdint>
#include <filesystem>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace tools3000::search {

inline constexpr int kMaxCustomShortcutScanDepth = 6;
inline constexpr size_t kMaxLocalShortcuts = 2048;
inline constexpr size_t kMaxCustomShortcutDirs = 32;

/// 判定应用索引来源是否为本地快捷方式（桌面快捷方式或自定义快捷方式目录）
inline constexpr bool isLocalShortcutAppSource(std::string_view src) noexcept {
    return src == "desktop_shortcut" || src == "custom_shortcut";
}

/// 规范化自定义快捷方式目录列表（支持 JSON 数组或分号/换行分隔字符串；去空白、去引号、统一分隔符、去尾斜杠、忽略大小写去重、限 32 项）
std::vector<std::string> normalizeCustomShortcutDirs(const nlohmann::json& raw);

/// 从 `/search/customShortcutDirs` 读取并展开环境变量后的规范化自定义快捷方式目录列表
std::vector<std::string> readCustomShortcutDirsFromConfig();

struct AppQueryParseResult {
    bool isExplicitAppQuery = false;
    std::string cleanQuery;
};

struct ShortcutQueryParseResult {
    bool isExplicitShortcutQuery = false;
    std::string cleanQuery;
};

struct InstalledAppEntry {
    std::string name;
    std::string path;
    std::string source;                      // "start_menu" | "apps_folder" | "app_paths" | "portable"
    std::string nameLower;
    std::string stemLower;
    std::string acronymLower;                // 英文词首字母 + 汉字拼音首字母
    std::string pinyinFullLower;             // 含汉字应用完整无空格全拼（如 "时钟"->"shizhong"、"画图 3D"->"huatu3d"）
    std::vector<std::string> pinyinSyllablesLower; // 含汉字应用有序词元/音节表（支持全拼+首字母混合匹配如 "shiz"/"szhong"）
    std::vector<std::string> pinyinAltFullLower;   // 多音字备选完整全拼（如 "音乐"->"yinle"、"银行"->"yinhang"）
    std::vector<std::string> pinyinAltAcronymsLower; // 多音字备选简拼（首字母不同时保留，如 "银行"->"yh"）
    std::string pathLower;
    std::string targetPathLower;             // 解析后的目标可执行文件规范路径（用于跨源去重归并）
    std::vector<std::string> nameWordsLower; // 主名称词边界词元列表（用于有序词边界前缀匹配）
    std::vector<std::string> aliasesLower;   // 多源附加搜索别名（目标 exe/目录/AUMID/Keywords/ProductName/跨语种简称）
};

enum class RankingProfile {
    BalancedFrecency = 0,  // 均衡智能（默认）：高分/精确启动项置顶 (Cap=3) + Frecency 自动提权
    FilesFirst = 1,        // 文件优先：本地文件最前，仅精确别名全匹配 (如 env) 置顶
    LauncherFirst = 2      // 启动器优先：所有命中的应用与系统命令处于最高梯队，文件紧随其后
};

RankingProfile parseRankingProfile(std::string_view raw) noexcept;
const char* rankingProfileToString(RankingProfile profile) noexcept;

class InstalledAppIndex final {
public:
    static InstalledAppIndex& instance();

    /// 解析显式 `app:` 前缀查询（大小写不敏感）
    static AppQueryParseResult parseAppQuery(std::string_view rawQuery);

    /// 解析显式快捷方式前缀查询（`lnk:` / `shortcut:` / `shortcuts:` / `快捷方式:`，大小写不敏感且兼容全角冒号）
    static ShortcutQueryParseResult parseShortcutQuery(std::string_view rawQuery);

    /// 为 UTF-8 名称生成零外部依赖的轻量化拼音/英文词首字母索引（支持 GB2312 汉字、二级字与英文词首）
    static std::string buildInitialsAcronym(std::string_view utf8Name);

    /// 为 UTF-8 名称生成零外部依赖的完整无空格小写全拼（保留英文/数字折叠，如 "时钟"->"shizhong"）
    static std::string buildFullPinyin(std::string_view utf8Name);

    /// 构造标准应用索引项并自动派生词边界分词与高置信习惯别名（纯函数，便于离线单测）
    static InstalledAppEntry buildEntryForMatching(
        std::string displayName,
        std::string utf8Path,
        std::string source,
        std::string targetPath = {},
        std::vector<std::string> extraAliases = {});

    /// 在给定应用条目集合中执行词边界前缀 + 多源别名评分检索（纯函数，便于离线单测）
    static nlohmann::json searchEntriesToJson(
        const std::vector<InstalledAppEntry>& entries,
        std::string_view query,
        size_t limit = 30,
        bool allowEmptyQuery = false);

    /// 更新用户自定义的便携应用目录列表（不会触发后台线程，仅在下次检索时按需刷新）
    void setPortableAppDirs(std::vector<std::string> dirs);

    /// 获取当前配置的便携应用目录
    std::vector<std::string> getPortableAppDirs() const;

    /// 更新用户自定义的快捷方式目录列表（配置变更时递增版本号、置脏并触发后台异步刷新，绝不唤醒 MFT 服务）
    void setCustomShortcutDirs(const std::vector<std::string>& dirs);

    /// 获取当前配置的自定义快捷方式目录列表
    std::vector<std::string> getCustomShortcutDirs() const;

    /// 获取当前已索引的自定义快捷方式条目数量（仅统计 appSource == "custom_shortcut"）
    size_t customShortcutCount() const;

    /// 离线递归扫描用户自定义快捷方式目录（支持多级子目录、跳过重解析点与系统垃圾目录、仅扫本地盘，便于单测直调）
    static void scanCustomShortcutDirectories(
        const std::vector<std::string>& dirs,
        std::vector<InstalledAppEntry>& out,
        std::unordered_map<std::string, size_t>& seenPaths,
        size_t maxTotalShortcuts = kMaxLocalShortcuts,
        int maxDepth = kMaxCustomShortcutScanDepth);

    /// 离线检索本地已安装/便携应用，返回标准 SearchResult JSON 数组
    nlohmann::json searchLocalApps(
        std::string_view query,
        size_t limit = 30,
        bool allowEmptyQuery = false);

    /// 离线检索本地快捷方式（用户/公共桌面 + 自定义多级快捷方式目录，支持 .lnk/.url/.appref-ms/.desklink）
    nlohmann::json searchLocalShortcuts(
        std::string_view query,
        size_t limit = 30,
        bool allowEmptyQuery = false);

    /// 异步预热或后台静默刷新应用索引（永不阻塞搜索主线程）
    void warmupAsync();

    /// 清空缓存释放内存（冷路径调用）
    void clearCache();

    /// 退出前安全汇合后台刷新线程并释放内存
    void shutdown();

private:
    InstalledAppIndex() = default;
    ~InstalledAppIndex();

    void ensureFreshLocked(std::unique_lock<std::mutex>& lock);
    void launchAsyncRefreshLocked(
        uint64_t expectedVersion,
        std::vector<std::string> portableDirs,
        std::vector<std::string> customShortcutDirs);
    void buildFreshEntries(
        const std::vector<std::string>& portableDirs,
        const std::vector<std::string>& customShortcutDirs,
        std::vector<InstalledAppEntry>& outApps,
        std::vector<InstalledAppEntry>& outLocalShortcuts);
    void scanKnownStartMenuFolders(
        std::vector<InstalledAppEntry>& out,
        std::unordered_map<std::string, size_t>& seenPaths,
        std::unordered_map<std::string, size_t>& seenStems,
        std::unordered_map<std::string, size_t>& seenTargets);
    void scanKnownDesktopFolders(
        std::vector<InstalledAppEntry>& out,
        std::unordered_map<std::string, size_t>& seenPaths);
    void scanAppsFolderShell(
        std::vector<InstalledAppEntry>& out,
        std::unordered_map<std::string, size_t>& seenPaths,
        std::unordered_map<std::string, size_t>& seenStems,
        std::unordered_map<std::string, size_t>& seenTargets);
    void scanAppPathsRegistry(
        std::vector<InstalledAppEntry>& out,
        std::unordered_map<std::string, size_t>& seenPaths,
        std::unordered_map<std::string, size_t>& seenStems,
        std::unordered_map<std::string, size_t>& seenTargets);
    void scanPortableDirectories(
        const std::vector<std::string>& dirs,
        std::vector<InstalledAppEntry>& out,
        std::unordered_map<std::string, size_t>& seenPaths,
        std::unordered_map<std::string, size_t>& seenStems,
        std::unordered_map<std::string, size_t>& seenTargets);

    mutable std::mutex m_mutex;
    std::condition_variable m_refreshCv;
    std::vector<InstalledAppEntry> m_entries;
    std::vector<InstalledAppEntry> m_desktopShortcuts;
    std::vector<std::string> m_portableDirs;
    std::vector<std::string> m_customShortcutDirs;
    size_t m_customShortcutCount = 0;
    uint64_t m_lastRefreshTickMs = 0;
    uint64_t m_configVersion = 0;
    bool m_dirty = true;
    bool m_refreshInFlight = false;
    std::atomic<bool> m_shuttingDown{false};
    tools3000::core::ReapableThreadSlot m_refreshWorker;
};

struct FrecencyRecord {
    uint32_t runCount = 0;
    int64_t lastRunEpochMs = 0;
};

class LauncherFrecencyStore final {
public:
    static LauncherFrecencyStore& instance();

    /// 归一化运行键（统一转小写与反斜杠，保留 cmd:// / http(s):// 等协议前缀）
    static std::string normalizeKey(std::string_view rawKey);

    /// 计算基于频次与近期衰减的 Frecency 分数
    static double computeScore(const FrecencyRecord& rec, int64_t nowEpochMs) noexcept;

    /// 记录一次运行并异步/轻量落盘（仅在数据变化时写盘）
    void recordRun(std::string_view rawKey, int64_t nowEpochMsOverride = 0);

    /// 查询单个键的历史记录
    FrecencyRecord lookup(std::string_view rawKey);

    /// 查询单个键当前的 Frecency 分数
    double scoreFor(std::string_view rawKey, int64_t nowEpochMsOverride = 0);

    /// 将当前 Frecency 与 runCount 注入 JSON 结果数组（保留两端较高 runCount）
    void applyToResults(nlohmann::json& resultsArray, int64_t nowEpochMsOverride = 0);

    /// 立即刷盘保存脏数据
    void flush();

    /// 清空内存缓存（不删除磁盘文件）
    void clearCache();

    /// 测试辅助：重定向持久化路径并重置内存状态
    void setStoragePathForTesting(const std::filesystem::path& path);
    void resetForTesting();

private:
    LauncherFrecencyStore() = default;

    void ensureLoadedLocked();
    bool persistLocked() const;
    std::filesystem::path resolveStoragePathLocked() const;
    void pruneLocked();

    mutable std::mutex m_mutex;
    std::unordered_map<std::string, FrecencyRecord> m_records;
    std::filesystem::path m_customStoragePath;
    bool m_loaded = false;
    bool m_dirty = false;
};

struct FusionOptions {
    RankingProfile profile = RankingProfile::BalancedFrecency;
    size_t maxTotalResults = 100;
    size_t balancedTopLauncherCap = 3;
    size_t balancedTopBookmarkCap = 3;
    size_t maxLeadFilesBeforeBookmarks = 3;
    int balancedScoreThreshold = 700;
    int balancedBookmarkScoreThreshold = 72;
    double balancedFrecencyThreshold = 200.0;
    double balancedBookmarkFrecencyThreshold = 100.0;
    /// 可选自定义结果来源优先级序列（规范集合：app / command / shortcut / folder / file / bookmark / web）。
    /// 为空时沿用既有 3 档静态 profile 行为，确保完全向后兼容。
    std::vector<std::string> resultTypeOrder;
    /// 可选不参与「全部」综合混排的结果来源类型集合（单分类 Tab 显式查看不受影响）。
    std::unordered_set<std::string> disabledTypes;
};

/// 返回默认 7 类结果来源优先级顺序：应用 -> 系统设置与命令 -> 快捷方式 -> 文件夹 -> 文件 -> 浏览器书签 -> 网页搜索
std::vector<std::string> defaultResultTypeOrder();

/// 返回指定排序档案对应的标准 7 类结果来源顺序（单一事实源，与前端预设 1:1 对齐）：
/// - BalancedFrecency -> ["app", "command", "shortcut", "folder", "file", "bookmark", "web"]
/// - FilesFirst       -> ["folder", "file", "shortcut", "app", "command", "bookmark", "web"]
/// - LauncherFirst    -> ["app", "command", "shortcut", "bookmark", "file", "folder", "web"]
std::vector<std::string> defaultResultTypeOrderForProfile(RankingProfile profile);

/// 规范化结果来源优先级配置（白名单校验、去重并自动补齐缺失项）
std::vector<std::string> normalizeResultTypeOrder(const nlohmann::json& raw);

/// 规范化不参与综合混排的结果类型集合（白名单校验并去重）
std::vector<std::string> normalizeDisabledResultTypes(const nlohmann::json& raw);

/// 3 档 / 自定义优先级结果融合与去重引擎（纯函数，可直接用于防回退单元测试）
nlohmann::json fuseSearchResults(
    const nlohmann::json& filesJson,
    const nlohmann::json& appsJson,
    const nlohmann::json& commandsJson,
    const nlohmann::json& bookmarksJson,
    const FusionOptions& options = {},
    const nlohmann::json& shortcutsJson = nlohmann::json::array());

}  // namespace tools3000::search

#endif  // TOOLS3000_SEARCH_INSTALLEDAPPINDEX_H
