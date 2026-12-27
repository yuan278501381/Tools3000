#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OutOfProcessShellWorker.h — 短命子进程隔离的高危 Shell / COM 操作工作器 (SSOT)
//
// 架构目的:
//   将高危 Windows Shell / COM 操作（ShellExecuteExW 兜底启动、文件属性页弹窗、
//   资源管理器右键菜单 IContextMenu/2/3、CAD/设计稿 Shell 缩略图提取）从常驻
//   Tools3000.exe 物理剥离至按需拉起、用完即退的短命隔离子进程
//   (`Tools3000.exe --worker=shell-action` / `--worker=shell-menu`)：
//   1. 第三方 Shell 扩展或 COM 发生 FastFail (0xC0000409) / 死锁挂起时仅影响短命
//      子进程，常驻主进程 100% 免疫崩溃与卡死；
//   2. 管理员提权态对非 runas 操作自动经桌面 Shell 令牌降权至 Medium IL 执行；
//   3. 退场后由 OS 100% 物理与虚拟内存双归零（0 MB 闲置常驻、0 第三方扩展 DLL 残留）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_OUTOFPROCESSSHELLWORKER_H
#define TOOLS3000_CORE_UTILS_OUTOFPROCESSSHELLWORKER_H

#include "core/utils/Export.h"

#include <windows.h>

#include <cstdint>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_map>
#include <vector>

namespace tools3000::core {

struct ShellIconBatchItem {
    std::wstring key;
    std::wstring extension;
    bool isDirectory = false;
    std::wstring filePath;
};

struct ShellPropertyBatchItem {
    std::wstring filePath;
    bool isDirectory = false;
    bool allowDefaultFallback = true;
    std::vector<std::string> properties;
};

struct ShellPropertyValue {
    std::string display;
    std::optional<double> sortNumber;
};

struct ShellExecuteJobSpec {
    std::wstring file;
    std::wstring args;
    std::wstring workingDir;
    std::wstring verb;
    bool preferUnelevated = true;
    bool suppressUiErrors = true;
    uint32_t timeoutMs = 4500;
};

struct ShellExecuteJobResult {
    bool workerSpawned = false;
    bool completedInTime = false;
    bool success = false;
    DWORD lastError = 0;
};

struct ShellWorkerJobPayload {
    std::wstring action;          // L"execute" | L"properties" | L"thumbnail" | L"context-menu" | L"batch-icons" | L"batch-properties"
    std::wstring file;
    std::wstring args;
    std::wstring workingDir;
    std::wstring verb;
    std::wstring outputPath;
    std::string themeMode;        // optional: "system" | "dark" | "light"
    bool suppressUiErrors = true;
    bool extendedVerbs = false;
    int screenX = -1;
    int screenY = -1;
    uint32_t requestedSizePx = 1600;
    uint32_t timeoutMs = 4500;
    uint64_t ownerHintHwnd = 0;
    std::vector<ShellIconBatchItem> iconItems;
    std::vector<ShellPropertyBatchItem> propertyItems;
};

/// 将 Shell Worker 任务载荷安全序列化为 UTF-8 JSON（强制 error_handler_t::replace 防非法字节崩溃）
TOOLS3000CORE_API std::string serializeShellWorkerJobJson(const ShellWorkerJobPayload& job);

/// 反序列化 Shell Worker 任务载荷并进行基础结构校验
TOOLS3000CORE_API bool deserializeShellWorkerJobJson(std::string_view jsonText, ShellWorkerJobPayload& outJob);

/// 纯策略判定：父进程处于提权态时，指定动作与动词是否应通过桌面 Shell 令牌降权至 Medium IL 执行
TOOLS3000CORE_API bool shouldRunShellWorkerUnelevated(bool parentElevated,
                                                      std::wstring_view action,
                                                      std::wstring_view verb) noexcept;

/// 纯策略映射：将任务动作名路由至对应命令行 --worker=<flag>（"shell-action" / "shell-menu" / ""）
TOOLS3000CORE_API std::wstring resolveShellWorkerModeFlag(std::wstring_view action);

/// 校验任务载荷字段合法性（防空路径、控制字符注入、非法动作名与越界尺寸）
TOOLS3000CORE_API bool validateShellWorkerJobPayload(const ShellWorkerJobPayload& job) noexcept;

/// 校验 Worker 任务/结果 JSON 文件路径安全性（必须为绝对 .json 路径、无 .. 遍历、无重解析点劫持）
TOOLS3000CORE_API bool isValidShellWorkerJobFilePath(const std::filesystem::path& jobFilePath) noexcept;

/// 纯策略计算短命 --worker=shell-action execute 分支的 ShellExecuteExW 掩码（#579）：
/// 严禁设置 SEE_MASK_ASYNCOK（短命子进程随即退出会强杀异步提权/启动线程导致假成功），
/// 显式使用 SEE_MASK_NOASYNC 确保目标拉起完成再退出（UAC 慢等待由宿主有界等待隔离，不卡主进程）。
TOOLS3000CORE_API ULONG resolveShellWorkerExecuteMask(bool suppressUiErrors) noexcept;

class TOOLS3000CORE_API OutOfProcessShellWorker final {
public:
    OutOfProcessShellWorker() = delete;

    /// 检测同目录 Tools3000.exe 是否可用作隔离 Worker（自动拦截测试模式与子进程递归自派生）
    static bool isWorkerBinaryAvailable() noexcept;

    /// 判断当前是否运行在短命隔离 Shell Worker 子进程内部（仅子进程内允许直接调用 Shell COM/Icon/PropertyStore API）
    static bool isRunningInsideShellWorker() noexcept;

    /// 测试辅助：显式覆写测试环境下是否放行 Worker 探测（仅用于单测校验门控策略）
    static void setAllowWorkerInTestModeForTesting(bool allow) noexcept;

    /// 通过短命 --worker=shell-action 子进程执行 ShellExecuteExW（超时仅释放句柄，绝不在主进程 detach COM 线程）
    static ShellExecuteJobResult executeShellTargetOutOfProcess(const ShellExecuteJobSpec& spec);

    /// 统一隔离执行入口：优先走 --worker=shell-action 子进程；仅当 Worker 不可用或拉起失败时安全回退受控有界工作队列
    static bool executeShellTarget(const ShellExecuteJobSpec& spec);

    /// 通过 Medium-IL 短命 --worker=shell-action 子进程弹出原生文件属性页（关闭属性窗后子进程自动退出归零）
    static bool showFilePropertiesOutOfProcess(const std::wstring& filePath);

    /// 通过 Medium-IL 短命 --worker=shell-menu 子进程弹出系统右键菜单（自动取消前一个残留菜单 Worker）
    static bool showContextMenuOutOfProcess(const std::wstring& path,
                                            int screenX,
                                            int screenY,
                                            bool extendedVerbs,
                                            HWND ownerHint = nullptr);

    /// 取消当前仍在展示菜单的 --worker=shell-menu 活跃子进程（供重复右键与宿主退出调用）
    static void cancelActiveContextMenuWorker() noexcept;

    /// 在 JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE 隔离沙箱内通过 --worker=shell-action 提取 Shell 缩略图 PNG
    static bool extractShellThumbnailOutOfProcess(const std::wstring& filePath,
                                                  uint32_t requestedSizePx,
                                                  uint32_t timeoutMs,
                                                  uint32_t& outWidth,
                                                  uint32_t& outHeight,
                                                  std::string& outPngDataUri);

    /// 在短命隔离 --worker=shell-action 子进程中一次性批量提取文件/shell:AppsFolder 图标 PNG Data URI
    static bool extractIconsBatchOutOfProcess(
        const std::vector<ShellIconBatchItem>& items,
        std::unordered_map<std::wstring, std::string>& outIcons,
        uint32_t timeoutMs = 4500);

    /// 在短命隔离 --worker=shell-action 子进程中一次性批量提取 IPropertyStore 系统属性（主进程 0 Shell 扩展污染）
    static bool extractPropertiesBatchOutOfProcess(
        const std::vector<ShellPropertyBatchItem>& items,
        std::unordered_map<std::wstring, std::unordered_map<std::string, ShellPropertyValue>>& outValues,
        uint32_t timeoutMs = 4500);

    /// --worker=shell-action --job=<path> 子进程入口（支持 execute / properties / thumbnail / batch-icons / batch-properties）
    static int runShellActionWorkerFromJobFile(const std::filesystem::path& jobFilePath);

    /// --worker=shell-menu --job=<path> 子进程入口（执行原生右键菜单后即退）
    static int runShellMenuWorkerFromJobFile(const std::filesystem::path& jobFilePath);
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_OUTOFPROCESSSHELLWORKER_H
