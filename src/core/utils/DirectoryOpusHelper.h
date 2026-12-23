#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DirectoryOpusHelper — Directory Opus 12 / 13 官方多标签与双栏源路径探测 (SSOT)
//
// 分层探测策略（零注册表依赖、零空闲开销、严格超时护栏）：
//   1. 官方金标准：从运行中的 dopus.exe 同目录定位 dopusrt.exe，静默有界调用
//      `dopusrt.exe /info <temp.xml>,paths`（支持前台切入异步预热、同窗标题指纹
//      校验的 2500ms 温缓存与 Singleflight 并发合并，带 RAII 临时文件清理），
//      精准识别双栏源窗格 (source) 与全部已打开标签页路径；
//   2. 低延迟回退：统一维护 DOpus 13 (`dopus.pathfield`) 与 DOpus 12
//      (`dopus.lister.pathfield` / `dopus.breadcrumb`) 子控件类名判定单一事实源。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_DIRECTORYOPUSHELPER_H
#define TOOLS3000_CORE_UTILS_DIRECTORYOPUSHELPER_H

#include "core/utils/Export.h"

#include <windows.h>

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {

struct DirectoryOpusSnapshot {
    bool valid = false;
    /// 与目标 Lister 窗口匹配的活动源标签页路径（若未指定目标则取全局活跃 Lister 源栏）
    std::wstring activeFolderW;
    /// 全部已打开 DOpus Lister / 双栏 / 多标签页的去重有效真实目录列表（按活跃优先级排序）
    std::vector<std::wstring> allOpenFoldersW;
    /// 目标 Lister 在 XML 中明确存在且其全部标签页均为虚拟路径（如 coll:// / ftp://），调用方可据此短路回退探测
    bool targetListerMatchedVirtualOnly = false;
};

/// 判定 Win32 子控件类名是否为 Directory Opus 12/13 地址栏或面包屑控件（大小写无关）
TOOLS3000CORE_API bool isDirectoryOpusPathControlClass(std::wstring_view className) noexcept;

/// 极速判定给定窗口（自动归约至顶层窗口）是否为 Directory Opus 主文件管理窗口
TOOLS3000CORE_API bool isDirectoryOpusWindow(HWND hwnd) noexcept;

/// 纯函数：构造 `dopusrt.exe /info <xml>,paths` 命令行（无空格路径零多余引号，含空格/逗号路径按官方规则加引号）
TOOLS3000CORE_API std::wstring buildDopusRtInfoPathsCommandLine(
    std::wstring_view dopusRtExePath,
    std::wstring_view outputXmlPath);

/// 纯函数：构造 `dopusrt.exe /info <xml>,listsel` 参数串（无空格路径零多余引号，含空格/逗号/分号路径按官方规则加引号）
TOOLS3000CORE_API std::wstring buildDirectoryOpusListSelArgs(const std::wstring& tempXmlPath);

/// 纯逻辑解析 `dopusrt.exe /info <file>,paths` 输出 XML（支持 UTF-8/UTF-16LE/UTF-16BE BOM、本地代码页回退、嵌套 <lister> 与 DOpus 13 tab_state/active_tab=2/全格式 HWND 匹配）
TOOLS3000CORE_API DirectoryOpusSnapshot parseDirectoryOpusPathsXml(
    std::string_view rawBytes,
    HWND targetListerHwnd = nullptr);

/// 纯逻辑解析 `dopusrt.exe /info <file>,listsel` 输出 XML（支持 UTF-8/UTF-16LE/UTF-16BE BOM、本地代码页回退、
/// <lister>/<items>/<tab>/<item>/<selected> 路径解析，按 targetListerHwnd 精准匹配激活 Lister 与激活 tab，回退首个有效文件路径）
TOOLS3000CORE_API std::vector<std::wstring> parseDirectoryOpusListSelXml(
    std::string_view rawBytes,
    HWND targetListerHwnd = nullptr);

/// 0ms 非阻塞读取 DOpus 预热缓存（仅在 TTL 内且目标窗口标题指纹未变时命中，否则返回空快照）
TOOLS3000CORE_API DirectoryOpusSnapshot tryGetCachedDirectoryOpusPaths(
    HWND dopusListerHwnd,
    uint64_t maxAgeMs = 2500) noexcept;

/// 有界查询指定 DOpus Lister 窗口的活动目录与全部打开标签页（优先命中缓存或合并在途预热请求，非 DOpus 窗口 0 开销返回空）
TOOLS3000CORE_API DirectoryOpusSnapshot queryDirectoryOpusPaths(
    HWND dopusListerHwnd,
    uint32_t timeoutMs = 220) noexcept;

/// 有界查询指定 DOpus Lister 窗口当前选中的完整文件/目录路径列表（零剪贴板污染、复刻 3 级定位与 Medium-IL 降权静默管线）
TOOLS3000CORE_API std::vector<std::wstring> queryDirectoryOpusSelectedFiles(
    HWND dopusListerHwnd,
    uint32_t timeoutMs = 220) noexcept;

/// 非阻塞后台预热指定 DOpus 窗口的路径快照（供前台切换事件调用，绝不阻塞调用线程）
TOOLS3000CORE_API void prewarmDirectoryOpusPathsAsync(
    HWND dopusListerHwnd,
    uint32_t timeoutMs = 260) noexcept;

/// 进程退出时优雅关闭后台预热线程并瞬时中断在途导出
TOOLS3000CORE_API void shutdownDirectoryOpusHelper() noexcept;

/// 测试辅助：向缓存注入指定窗口与标题快照的 XML 载荷（仅用于防回退单元测试）
TOOLS3000CORE_API void seedDirectoryOpusCacheForTest(
    std::string_view rawXmlBytes,
    HWND targetListerHwnd,
    std::wstring_view titleSnapshot,
    uint64_t ageOffsetMs = 0) noexcept;

/// 测试辅助：清空 DOpus 内存缓存
TOOLS3000CORE_API void clearDirectoryOpusCacheForTest() noexcept;

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_DIRECTORYOPUSHELPER_H
