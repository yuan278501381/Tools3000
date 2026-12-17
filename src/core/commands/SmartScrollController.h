#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SmartScrollController — 世界级跨应用智能滚顶 / 滚底策略引擎 (Tools3000Core.dll)
//
// 多策略分层执行（零连坐超时护栏）：
//   Layer 1: Windows UI Automation (IUIAutomationScrollPattern，40ms/60ms 超时护栏)
//            精准作用于光标下（手势）或焦点处（键盘）的真实可垂直滚动容器，
//            通吃网易云歌单、多栏网页侧边栏/正文、资源管理器、Electron/UWP/WPF 列表，零焦点破坏。
//   Layer 2: 经典 Win32 WS_VSCROLL 子窗口直发 WM_VSCROLL(SB_TOP/SB_BOTTOM) 并校验位移。
//   Layer 3: 分应用智能键盘路由兜底：
//            - Word / WPS 文字 / Excel / PDF / 代码编辑器 -> Ctrl+Home / Ctrl+End
//            - PowerPoint / WPS 演示 / 浏览器普通页 / 音乐列表 / 通用桌面应用 -> Home / End
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_COMMANDS_SMARTSCROLLCONTROLLER_H
#define TOOLS3000_CORE_COMMANDS_SMARTSCROLLCONTROLLER_H

#include "core/utils/Export.h"

#include <windows.h>

#include <string_view>

namespace tools3000::core {

enum class ScrollTargetStrategy {
    DocumentCtrlHome = 0, // Word / WPS / Excel / PDF / 代码编辑器 -> Ctrl+Home / Ctrl+End
    PresentationHome = 1, // PowerPoint / WPS 演示 -> Home / End (首张/末张幻灯片)
    BrowserSmart = 2,     // 浏览器：PDF 视图或富文本编辑态用 Ctrl+Home/End，普通网页用 Home/End
    GeneralHome = 3       // 网易云音乐、资源管理器、通用列表应用 -> Home / End
};

/// 纯策略分类器：依据小写进程名、窗口类名与窗口标题决定键盘兜底策略（便于单元测试）
TOOLS3000CORE_API ScrollTargetStrategy classifyScrollTargetStrategy(
    std::string_view exeLower,
    std::string_view classLower,
    std::string_view titleLower) noexcept;

/// 纯策略判定：浏览器场景中焦点停留在地址栏/标签栏等非网页正文壳层、而鼠标手势落在网页渲染区时，
/// 应改走零焦点破坏的高跨度 WM_MOUSEWHEEL 定向脉冲（避免 Home/Ctrl+Home 被地址栏吞掉导致网页不动，#189）
TOOLS3000CORE_API bool shouldUseBrowserWheelPulseFallback(
    ScrollTargetStrategy strategy,
    bool preferForegroundWindow,
    bool focusInBrowserChrome,
    bool cursorOverWebContent) noexcept;

/// 执行世界级智能滚顶 (toTop=true) 或滚底 (toTop=false)
TOOLS3000CORE_API void executeSmartScrollToEdge(
    HWND targetWindow,
    bool toTop,
    bool preferForegroundWindow) noexcept;

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_COMMANDS_SMARTSCROLLCONTROLLER_H
