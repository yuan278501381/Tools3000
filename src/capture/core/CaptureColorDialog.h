#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTURE_COLOR_DIALOG_H
#define TOOLS3000_CAPTURE_CAPTURE_COLOR_DIALOG_H

#include <windows.h>

namespace tools3000::capture {

struct CaptureColorDialogRequest {
    HWND ownerHwnd = nullptr;
    POINT anchorCenterScreen{};
    int toolbarTopScreen = 0;
    int toolbarBottomScreen = 0;
    COLORREF initialColor = RGB(239, 68, 68);
    COLORREF* customColors = nullptr; // 需指向长度 16 的 COLORREF 数组
    void (*onDialogReadyForTest)(HWND hdlg, void* userData) = nullptr;
    void* testUserData = nullptr;
};

struct CaptureColorDialogResult {
    bool accepted = false;
    COLORREF chosenColor = 0;
    bool dismissedByEscape = false;
};

/// 弹出置顶自适应定位、全子控件 100% 支持 Esc 一键退出的 Windows 原生颜色选框。
/// 退出后自动清洗残留 VK_ESCAPE 队列消息，杜绝按 Esc 误穿透退出整个截图会话。
CaptureColorDialogResult showCaptureColorDialog(const CaptureColorDialogRequest& req);

/// 清洗目标窗口消息队列队头残留的 VK_ESCAPE 按键事件（不误删其他按键）
void drainPendingEscapeMessages(HWND hwnd) noexcept;

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTURE_COLOR_DIALOG_H
