#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ArkeIntegrationClient.h — Arke 文件管理器官方 v1 集成协议客户端 (SSOT)
//
// 参考规范:
//   - Arke Integration API v1 (https://github.com/Koimsurai/Arke/blob/main/docs/integration.md)
//   - Listary.FileAppPlugin.Arke (MIT License, 双通道传输参考)
//
// 架构特性:
//   1. 双通道零子进程传输：
//      - 通道 1（只读 state 优先）：命名管道 \\.\pipe\arke.<SessionId>.<USERNAME>
//        （带 GetNamedPipeServerProcessId 同进程验真 + 异步 OVERLAPPED 超时防挂死，天然免疫 UIPI）；
//      - 通道 2（官方标准兜底 & open 指令）：WM_COPYDATA (dwData = 0x454B5241 "ARKE")
//        配合临时 HWND_MESSAGE 接收窗与 ChangeWindowMessageFilterEx(MSGFLT_ALLOW) 跨提权放行。
//   2. 100% 离线可单测：所有 JSON 编解码与窗口/标签/分栏路由均为纯函数，零 HWND 依赖。
//   3. 正向依赖收敛于 Tools3000Core，供 DialogEnhancer (Ctrl+T / 自定义快捷键跳转)、
//      WindowContextResolver (手势终端工作目录) 与 QuickLookSelectionProvider 统一复用。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_ARKEINTEGRATIONCLIENT_H
#define TOOLS3000_CORE_UTILS_ARKEINTEGRATIONCLIENT_H

#include "core/utils/Export.h"

#include <windows.h>

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {

struct ArkeStateSnapshot {
    bool valid = false;
    bool matchedTargetWindow = false;
    std::string activeFolderUtf8;
    std::vector<std::string> allOpenFoldersUtf8;
    std::vector<std::string> activeSelectionPathsUtf8;
};

class TOOLS3000CORE_API ArkeIntegrationClient {
public:
    static constexpr ULONG_PTR kCopyDataTag = 0x454B5241u; // "ARKE" (little-endian)
    static constexpr DWORD kPipeConnectTimeoutMs = 90u;
    static constexpr DWORD kPipeIoTimeoutMs = 380u;
    static constexpr UINT kCopyDataTimeoutMs = 600u;
    static constexpr size_t kMaxReplyBytes = 4u * 1024u * 1024u;

    /// 判断窗口是否为 Arke 主窗口（类名严格匹配 "ArkeWindow"，自动排除 "ArkeWindow.Popup"）
    static bool isArkeMainWindow(HWND hwnd) noexcept;

    /// 枚举查找最佳 Arke 主窗口（优先可见且非最小化 -> 可见 -> 任意已存在）
    static HWND findMainWindow() noexcept;

    /// 纯策略：命中 Arke 且需在父目录高亮定位目标项时，走官方 v1 WM_COPYDATA 选中
    static bool shouldUseIntegrationSelect(
        std::string_view resolvedManagerId,
        bool revealInParent,
        std::wstring_view fileName) noexcept;

    /// 构造 Arke 单实例命名管道完整路径（\\.\pipe\arke.<sessionId>.<username>）
    static std::wstring buildPipePath(DWORD sessionId, std::wstring_view username);

    /// 构造 Arke v1 state 请求 UTF-8 JSON
    static std::string buildStateRequestJson(bool includeSelection = false);

    /// 构造 Arke v1 open 请求 UTF-8 JSON（在活动分栏打开指定目录并可选高亮选中项）
    static std::string buildOpenFolderRequestJson(
        std::string_view folderPathUtf8,
        const std::vector<std::string>& selectNamesUtf8 = {},
        bool newTab = false);

    /// 解析 Arke v1 state 响应 JSON（纯静态函数，100% 离线可单测）
    /// targetHwnd != nullptr 时优先精确匹配该窗口，未命中或为 nullptr 时回退 active 窗口
    static ArkeStateSnapshot parseStateReplyJson(
        std::string_view replyJsonUtf8,
        HWND targetHwnd = nullptr);

    /// 校验 Arke v1 open / run 响应 JSON 是否返回 {"v":1,"ok":true}
    static bool parseOkReplyJson(std::string_view replyJsonUtf8) noexcept;

    /// 查询指定 Arke 主窗口的活动分栏目录、全部标签页去重目录与可选当前选中项
    static ArkeStateSnapshot queryWindowState(HWND arkeHwnd, bool includeSelection = false);

    /// 通知指定 Arke 主窗口在活动分栏导航至目标目录（并可选高亮选中文件名列表）
    static bool openFolder(
        HWND arkeHwnd,
        std::string_view folderPathUtf8,
        const std::vector<std::string>& selectNamesUtf8 = {},
        bool newTab = false);
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_ARKEINTEGRATIONCLIENT_H
