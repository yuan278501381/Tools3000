#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// XyplorerIntegrationClient.h — XYplorer 文件管理器原生 WM_COPYDATA 集成客户端 (SSOT)
//
// 协议说明 (XYplorer Scripting -> Remote Control):
//   1. 发送方向 (Tools3000 -> XYplorer 主窗口 ThunderRT6FormDC):
//      - 消息: WM_COPYDATA (0x004A)
//      - dwData: 4194305 (0x00400001, Remote Control Mode 1: 立即执行 UTF-16LE 脚本)
//      - lpData: 以 "::" 开头的 UTF-16LE 内联脚本，cbData = script.size() * sizeof(wchar_t)
//      - 超时保护: 严格使用 SendMessageTimeoutW(..., SMTO_ABORTIFHUNG | SMTO_NORMAL, 250ms, ...)
//        （严禁 SMTO_BLOCK，否则会阻塞调用线程接收 XYplorer 同步回发给 replyHwnd 的 WM_COPYDATA 引发双向死锁）
//   2. 回传方向 (XYplorer -> Tools3000 临时 HWND_MESSAGE 接收窗, 零剪贴板污染):
//      - 内联脚本通过 copydata <replyHwnd>, "$r", 2; 将 get("SelectedItemsPathNames", "|")
//        （无选区时回退 <curitem>）或 <curpath> 直接以 UTF-16LE WM_COPYDATA 回发至
//        临时接收窗（搭配 ChangeWindowMessageFilterEx(MSGFLT_ALLOW) 跨 UAC 提权放行）。
//   3. 100% 离线可测: 窗口识别、热路径焦点门控、载荷编码、字节解码与路径过滤均为纯静态函数。
//   4. 单一事实源收敛于 Tools3000Core，供 QuickLookSelectionProvider、WindowContextResolver
//      与 ActiveFolderDetector 统一复用。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_XYPLORERINTEGRATIONCLIENT_H
#define TOOLS3000_CORE_UTILS_XYPLORERINTEGRATIONCLIENT_H

#include "core/utils/Export.h"

#include <windows.h>

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {

/// XYplorer WM_COPYDATA 发送载荷结构（供发送端与离线单测共同验证）
struct XyplorerCopyDataPayload {
    ULONG_PTR dwData = 0;
    std::wstring scriptW;
    DWORD cbData = 0;
};

/// XYplorer 选中项查询结果（区分 IPC 通道通信成功但选区为空 vs IPC 不可达）
struct XyplorerSelectionReply {
    bool ipcSucceeded = false;
    std::wstring rawReply;
    std::vector<std::wstring> selectedPaths;
};

class TOOLS3000CORE_API XyplorerIntegrationClient {
public:
    /// XYplorer Remote Control Mode 1: 执行 UTF-16LE 内联脚本 (0x00400001)
    static constexpr ULONG_PTR kRemoteScriptDwData = 4194305u;
    /// XYplorer Remote Control Mode 2: 解析变量并立即回传 (0x00400002)
    static constexpr ULONG_PTR kResolveAndReturnDwData = 4194306u;
    /// 同步 SendMessageTimeoutW 超时上限（防挂死 XYplorer 阻塞 UI/钩子线程）
    static constexpr UINT kCopyDataTimeoutMs = 250u;
    /// 若目标进程异步回发 WM_COPYDATA 时的有界补充等待上限
    static constexpr UINT kAsyncFallbackWaitMs = 35u;
    /// 回包最大字节上限（1 MB，防异常载荷内存放大）
    static constexpr size_t kMaxReplyBytes = 1024u * 1024u;
    /// 多选路径无歧义分隔符（Windows 文件系统合法路径绝对禁止 '|'）
    static constexpr wchar_t kPathDelimiter = L'|';

    // ── 纯静态识别与 1000Hz 热路径门控（零 HWND / 零 COM / 零 IPC） ────────────

    /// 判断进程名或完整可执行文件路径是否属于 XYplorer (xyplorer.exe)
    static bool isXyplorerProcessName(std::wstring_view processNameOrPath) noexcept;

    /// 判断顶层窗口类名与进程名是否属于 XYplorer 主窗口（强绑定进程名防误伤其它 VB6 应用）
    static bool isXyplorerWindow(
        std::wstring_view rootClass,
        std::wstring_view processNameLower) noexcept;

    /// 判断焦点控件类名是否属于 XYplorer 文件列表区（排除地址栏/过滤框/目录树/按钮/输入法）
    static bool isXyplorerFileListClass(std::wstring_view focusClass) noexcept;

    /// 纯静态判定：XYplorer 1000Hz 热路径是否应放行空格快速预览
    static bool evaluateFastPath(
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) noexcept;

    /// 运行时判定指定窗口（自动归约至顶层窗口）是否为 XYplorer 主窗口
    static bool isXyplorerMainWindow(HWND hwnd) noexcept;

    // ── 纯静态协议编解码与回包解析（100% 离线可测） ───────────────────────────

    /// 构造零剪贴板查询选中项（回退焦点项）的 XYplorer 内联脚本
    static std::wstring buildSelectedItemsQueryScript(HWND replyHwnd);

    /// 构造零剪贴板查询当前活动标签页/窗格目录的 XYplorer 内联脚本
    static std::wstring buildActivePathQueryScript(HWND replyHwnd);

    /// 将 XYplorer 脚本封装为 UTF-16LE WM_COPYDATA 发送载荷（自动保证 "::" 前缀与 dwData=4194305）
    static XyplorerCopyDataPayload encodeScriptCopyDataPayload(std::wstring_view scriptW);

    /// 安全解码回传 WM_COPYDATA 原始字节（优先 UTF-16LE 且免疫未对齐访问，兼容窄字符与尾部 NUL 清理）
    static std::wstring decodeCopyDataReplyBytes(const void* data, DWORD cbData);

    /// 解析管道符/换行分隔的 XYplorer 选中项回包（支持引号剥离、去重、虚拟路径剔除与可选磁盘校验）
    static std::vector<std::wstring> parseSelectedItemsReply(
        std::wstring_view rawReply,
        bool requireExistingOnDisk = false);

    /// 解析 XYplorer 当前活动目录回包（剥离引号/方向控制符、剔除虚拟协议路径与可选目录存在性校验）
    static std::wstring parseActivePathReply(
        std::wstring_view rawReply,
        bool requireExistingOnDisk = false);

    // ── 运行期零剪贴板 WM_COPYDATA 查询接口 ───────────────────────────────────

    /// 向 XYplorer 主窗口发送 WM_COPYDATA 查询当前选中/焦点本地文件路径列表（零剪贴板污染）
    static XyplorerSelectionReply querySelectedItems(
        HWND xyHwnd,
        UINT timeoutMs = kCopyDataTimeoutMs,
        bool requireExistingOnDisk = true);

    /// 向 XYplorer 主窗口发送 WM_COPYDATA 查询当前激活面板真实目录路径
    static std::optional<std::wstring> queryActiveFolder(
        HWND xyHwnd,
        UINT timeoutMs = kCopyDataTimeoutMs);

    /// 专供离线单元测试使用：对指定本地模拟靶窗执行完整 Win32 WM_COPYDATA 回环交换
    static XyplorerSelectionReply exchangeSelectedItemsWithTestWindow(
        HWND targetHwnd,
        UINT timeoutMs = kCopyDataTimeoutMs,
        bool requireExistingOnDisk = false);
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_XYPLORERINTEGRATIONCLIENT_H
