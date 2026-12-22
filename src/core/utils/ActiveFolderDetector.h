#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ActiveFolderDetector — 非阻塞跨文件管理器活动目录探测器 (Tools3000Core.dll)
//
// 架构特性:
//   1. 零插件耦合：独立驻留 Tools3000Core.dll，即使关闭文件对话框增强插件也能正常工作。
//   2. 零阻塞超时护栏：独立按需懒启动 STA 线程处理 IShellWindows COM 枚举（含 Win11
//      多标签资源管理器当前激活 ShellTabWindowClass 精准匹配），默认 80ms 强制超时，
//      超时或异常一律静默返回空串并降级为全盘搜索，绝不卡死主线程或连坐崩溃。
//   3. 零空闲开销：仅在受支持的文件管理器窗口前台呼出时唤醒，其余应用 <10us 直接返回。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_ACTIVEFOLDERDETECTOR_H
#define TOOLS3000_CORE_UTILS_ACTIVEFOLDERDETECTOR_H

#include "core/utils/Export.h"
#include "core/utils/FileManagerAdapterRegistry.h"

#include <windows.h>

#include <cstdint>
#include <functional>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {

/// L3 进程目录句柄探测的噪声目录过滤上下文（支持单元测试离线注入，零全局环境耦合）
struct ProcessDirHandleFilterContext {
    std::wstring processExeDirW;
    std::wstring windowsDirW;
    std::wstring programFilesDirW;
    std::wstring programFilesX86DirW;
    std::wstring programDataDirW;
    std::wstring userProfileDirW;
    std::wstring appDataDirW;
    std::wstring localAppDataDirW;
    std::wstring tempDirW;
};

namespace rustyfiles_detail {

struct RemoteProcessHints {
    std::wstring configDirW;
    std::wstring cwdW;
};

/// 远程进程只读 PEB 查询（x64 / ARM64 同位宽安全，获取 RUSTYFILES_CONFIG_DIR 与 CWD）
TOOLS3000CORE_API RemoteProcessHints queryRemoteProcessHintsSafe(DWORD pid);

}  // namespace rustyfiles_detail

/// 通道 3：扩展有界 UIA 探测（面向 GPUI AccessKit / ModernThirdParty，调用线程须已初始化 STA COM）
TOOLS3000CORE_API std::wstring queryModernManagerFolderViaUiaBounded(
    HWND topHwnd,
    bool includeBreadcrumbControls = true,
    int maxElements = 48,
    uint32_t uiaTimeoutMs = 70u,
    std::wstring_view titleFolderHint = L"");

/// 纯函数：判断进程目录句柄路径是否属于系统/运行期/应用自身噪声目录（返回 true 表示必须丢弃）
TOOLS3000CORE_API bool isNoiseDirectoryForHandleProbeW(
    std::wstring_view rawPath,
    const ProcessDirHandleFilterContext& ctx);

/// 纯函数：从目标进程持有的磁盘目录句柄候选列表中过滤噪声并择优
TOOLS3000CORE_API std::wstring selectBestDirectoryFromHandleCandidatesW(
    const std::vector<std::wstring>& rawCandidates,
    const ProcessDirHandleFilterContext& ctx,
    std::wstring_view windowTitle = L"");

/// 采集当前系统的标准噪声目录过滤上下文（含目标窗口进程自身安装目录）
TOOLS3000CORE_API ProcessDirHandleFilterContext buildDefaultProcessDirHandleFilterContextW(HWND topHwnd = nullptr);

/// L3 受控、防卡死进程目录句柄探测（仅检查 FILE_TYPE_DISK 且严格受句柄数与耗时预算熔断）
TOOLS3000CORE_API std::wstring queryProcessDirectoryHandleFallbackW(
    HWND topHwnd,
    std::wstring_view windowTitle = L"");

/// 将 file:/// URI 或 Windows 本地/UNC 路径规范化为标准目录路径 (UTF-8)；非法路径返回空串
TOOLS3000CORE_API std::string normalizeFolderScopePath(std::wstring_view rawPath);

/// 从第三方文件管理器地址栏/标题文本中提取目录路径（供核心探测器与单元测试复用）
TOOLS3000CORE_API std::wstring extractDirectoryPathFromText(std::wstring_view rawText);

/// 从文件管理器窗口标题提取去除应用品牌名后的末级目录名提示（支持 Directory Opus / RustyFiles 等）
TOOLS3000CORE_API std::wstring extractFolderHintFromManagerTitleW(
    std::wstring_view rawTitle,
    FileManagerKind kind);

/// 纯函数：清洗并组装面包屑文本片段为最深真实存在目录（支持单行箭头串联、重复镜像节点容错、折叠前缀续接与标题消歧）
TOOLS3000CORE_API std::wstring assembleBreadcrumbDirectoryPathW(
    const std::vector<std::wstring>& rawTokens,
    const std::function<bool(std::wstring_view)>& existsFn,
    std::wstring_view titleFolderHint = L"");

/// 极速判断给定顶层窗口是否属于受支持的文件管理器（原生资源管理器或主流第三方管理器）
TOOLS3000CORE_API bool isSupportedFileManagerWindow(HWND hwnd) noexcept;

/// 前台切入文件管理器（如 Directory Opus）时的非阻塞后台预热入口（非目标窗口 <5us 返回）
TOOLS3000CORE_API void prewarmActiveFolderForWindow(HWND fgHwnd) noexcept;

/// 在有界超时内探测给定前台文件管理器窗口的当前活动文件夹路径 (UTF-8)；非文件管理器/超时/异常返回空串
TOOLS3000CORE_API std::string detectActiveFolderForWindow(HWND fgHwnd, uint32_t timeoutMs = 80) noexcept;

/// 面向搜索窗呼出的自适应目录探测：优先 0ms 命中预热缓存，未命中时按管理器类型分配合理有界超时与 UIA 兜底
TOOLS3000CORE_API std::string detectActiveFolderForSearch(
    HWND fgHwnd,
    bool forceCurrentFolderScope = false) noexcept;

/// 同步探测超时为空时的异步宽裕补推（仅针对 DOpus / 现代第三方管理器，受管线程优雅退出）
TOOLS3000CORE_API void resolveActiveFolderAsyncFallback(
    HWND fgHwnd,
    std::function<void(std::string)> onResolved) noexcept;

/// 进程退出时优雅关闭后台按需 STA 探测线程与 DOpus 预热线程
TOOLS3000CORE_API void shutdownActiveFolderDetector() noexcept;

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_ACTIVEFOLDERDETECTOR_H
