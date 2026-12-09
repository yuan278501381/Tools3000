/**
 * Tools3000 - High Performance Windows Productivity Suite
 *
 * Copyright (c) 2026 Yy1 (GitHub yuan278501381) <https://github.com/yuan278501381> & Tools3000 contributors
 *
 * Licensed under the GPL-3.0 License.
 */
#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SystemRecentFolders — 读取 Windows 自身记录的「最近位置」，补全文件对话框助手「最近」菜单
//
// 数据来源（均为当前用户 HKCU / 用户配置目录，本地只读）:
//   1. ComDlg32\LastVisitedPidlMRU   每个应用最近一次在「打开 / 另存为」对话框中使用的文件夹
//                                     （即各应用的「上次保存 / 打开位置」，Windows 自身用它恢复默认目录）
//   2. ComDlg32\OpenSavePidlMRU\*    最近通过对话框打开 / 保存的文件 -> 取其所在文件夹
//   3. %APPDATA%\Microsoft\Windows\Recent\*.lnk   最近打开的文件与文件夹（与资源管理器「最近使用」同源）
//
// 设计约束:
//   - 仅解析注册表二进制 PIDL 与 .lnk 头部，不调用 IShellLink::Resolve、不访问网络路径，菜单弹出零卡顿；
//   - 用户在 Windows 中关闭了「显示最近打开的项目」或组策略禁用最近文档历史时，整体不读取；
//   - 解析逻辑为纯函数并对任意畸形输入做越界防护，可离线单元测试；
//   - 不依赖 Tools3000Core，便于独立编译验证。
// ─────────────────────────────────────────────────────────────────────────────

#include <windows.h>

#include <cstddef>
#include <cstdint>
#include <mutex>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::dialog {

/// 「最近」菜单条目来源
enum class RecentFolderSource : uint8_t {
    ToolsAppMemory = 0,     ///< Tools3000 为当前应用记住的目录（含固定工作区）
    ToolsHistory = 1,       ///< Tools3000 记录的对话框确认目录
    AppLastVisited = 2,     ///< Windows LastVisitedPidlMRU（各应用上次打开 / 保存位置）
    SavedOrOpenedFile = 3,  ///< Windows OpenSavePidlMRU（最近打开 / 保存的文件所在文件夹）
    RecentItems = 4,        ///< Windows 最近使用的项目（Recent\*.lnk）
};

struct RecentFolderEntry {
    std::string path;         ///< UTF-8 文件夹路径
    std::string processName;  ///< 仅 AppLastVisited：写入该记录的可执行文件名（如 WINWORD.EXE）
    RecentFolderSource source{RecentFolderSource::RecentItems};
};

/// Windows 三类最近位置（各自保持系统 MRU 顺序，最新在前）
struct SystemRecentSnapshot {
    std::vector<RecentFolderEntry> appLastVisited;
    std::vector<RecentFolderEntry> savedOrOpened;
    std::vector<RecentFolderEntry> recentItems;

    bool empty() const noexcept {
        return appLastVisited.empty() && savedOrOpened.empty() && recentItems.empty();
    }
};

/// 「最近」菜单模型：当前应用的上次位置在前，其余来源轮转合并去重
struct RecentFolderMenuModel {
    std::vector<RecentFolderEntry> thisApp;
    std::vector<RecentFolderEntry> recent;

    size_t totalCount() const noexcept { return thisApp.size() + recent.size(); }
};

class SystemRecentFolders {
public:
    static constexpr size_t kMaxEntriesPerSource = 20;
    static constexpr size_t kMaxRegistryValueBytes = 64 * 1024;
    static constexpr size_t kMaxShortcutBytes = 64 * 1024;

    // ── 纯解析（零系统调用，越界安全） ─────────────────────────────────────────

    /// 解析 MRUListEx（DWORD 数组，0xFFFFFFFF 结束），返回按最近使用排序的值序号
    static std::vector<uint32_t> parseMruListEx(const uint8_t* data, size_t size);

    /// 校验 ITEMIDLIST 结构完整（各 SHITEMID 长度不越界且以 2 字节 0 结尾），返回含结束符的字节数；非法返回 0
    static size_t validIdListSize(const uint8_t* data, size_t size) noexcept;

    /// 拆分 LastVisitedPidlMRU 值：UTF-16 可执行文件名（以 NUL 结束）+ 紧随其后的 PIDL
    static bool splitLastVisitedValue(const uint8_t* data, size_t size,
                                      std::wstring& outExeName, size_t& outIdListOffset);

    /// 在 .lnk（MS-SHLLINK）中定位 LinkTargetIDList，并返回头部记录的目标文件属性
    static bool findShellLinkIdList(const uint8_t* data, size_t size,
                                    size_t& outOffset, size_t& outLength,
                                    uint32_t& outTargetAttributes) noexcept;

    /// 可执行文件名比较：忽略目录与大小写（C:\x\WINWORD.EXE == winword.exe）
    static bool sameProcessName(std::string_view a, std::string_view b) noexcept;

    /// 去重键：统一分隔符、去除末尾分隔符（保留盘符根）、按 Unicode 小写
    static std::string folderKey(std::string_view utf8Path);

    /// 由路径取父目录（"C:\a\b.txt" -> "C:\a"，"C:\b.txt" -> "C:\"），无父目录返回空
    static std::string parentFolder(std::string_view utf8Path);

    /// 合并 Tools3000 记忆与 Windows 最近位置，生成「最近」菜单模型
    static RecentFolderMenuModel buildMenuModel(std::string_view currentProcess,
                                                std::string_view toolsAppMemoryPath,
                                                const std::vector<std::string>& toolsHistory,
                                                const SystemRecentSnapshot& system,
                                                size_t maxRecent);

    // ── 系统读取 ───────────────────────────────────────────────────────────────

    /// PIDL -> 文件系统路径（UTF-8）；非文件系统对象（库、控制面板、压缩包内部等）返回空
    static std::string idListToPath(const uint8_t* data, size_t size);

    static std::vector<RecentFolderEntry> readLastVisitedFolders(HKEY root, const wchar_t* subKey, size_t maxCount);
    static std::vector<RecentFolderEntry> readSavedOrOpenedFolders(HKEY root, const wchar_t* subKey, size_t maxCount);
    static std::vector<RecentFolderEntry> readRecentItemsFolders(const std::wstring& recentDir, size_t maxCount);

    /// 用户未在 Windows 中关闭「最近打开的项目」且未被组策略禁用
    static bool isWindowsRecentTrackingAllowed();

    /// 目录当前可用：本地固定盘 / 可移动盘做存在性检查；UNC、网络盘、光驱不触碰（避免挂起）
    static bool looksAvailable(const std::string& utf8Folder);

    /// 一次性读取三类来源并过滤临时目录与已失效路径
    static SystemRecentSnapshot collect(size_t maxPerSource = kMaxEntriesPerSource);

    // ── 带缓存的进程级入口（UI 线程调用） ─────────────────────────────────────

    static SystemRecentFolders& instance();

    /// 返回不超过 maxAgeMs 的快照，过期则同步重建（典型耗时数毫秒）
    SystemRecentSnapshot snapshot(uint32_t maxAgeMs);
    void invalidate();

private:
    SystemRecentFolders() = default;

    std::mutex m_mutex;
    SystemRecentSnapshot m_cache;
    uint64_t m_cacheTick{0};
    bool m_hasCache{false};
};

} // namespace tools3000::dialog
