#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinNotePopup.h — 贴图自定义备注单行轻量输入浮窗
//
// 职责:
//   - 在贴图正上方或正下方弹出无边框圆角单行备注输入条，支持中文 IME、Enter 保存、Esc 取消、
//     失焦自动提交并收起；
//   - 自适应高分屏 DPI 与 Tools3000 深浅主题 + 强调色；
//   - 全局单例按需创建，不驻留任何常驻显存资源。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINNOTEPOPUP_H
#define TOOLS3000_CAPTURE_PINNOTEPOPUP_H

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <functional>
#include <string>

namespace tools3000::capture {

class PinNotePopup {
public:
    static PinNotePopup& instance();

    /// 纯函数：计算贴图备注弹窗的四向智能避让落位（优先贴图正上方 -> 正下方 -> 右外侧 -> 左外侧 -> 满屏内顶；
    /// 自动避让屏幕工作区四边、任务栏与可选障碍矩形 avoidRect）
    static RECT computeSmartPlacement(const RECT& anchorRect,
                                      const RECT& workArea,
                                      const RECT* avoidRect,
                                      int popW,
                                      int popH,
                                      int gap) noexcept;

    /// 在 anchorRect 上方/下方显示单行备注编辑器，提交时回调 onCommit(utf8Note)
    void show(HWND ownerPinHwnd,
              const RECT& anchorRect,
              const std::string& initialNoteUtf8,
              std::function<void(const std::string&)> onCommit);

    void close(bool commitChanges);
    bool isOpen() const noexcept;
    bool isOwnedBy(HWND ownerPinHwnd) const noexcept;
    HWND popupHwnd() const noexcept { return m_hwnd; }
    HWND editHwnd() const noexcept { return m_editHwnd; }
    void shutdown() noexcept;

private:
    PinNotePopup() = default;
    ~PinNotePopup();
    PinNotePopup(const PinNotePopup&) = delete;
    PinNotePopup& operator=(const PinNotePopup&) = delete;

    void applyThemeResources(float dpiScale);
    void destroyWindowOnly() noexcept;
    void forceActivateAndFocusEdit() noexcept;

    static LRESULT CALLBACK hostWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static LRESULT CALLBACK editSubclassProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    static bool s_classRegistered;
    HWND m_hwnd = nullptr;
    HWND m_editHwnd = nullptr;
    WNDPROC m_origEditProc = nullptr;
    HWND m_ownerPinHwnd = nullptr;
    HFONT m_font = nullptr;
    HFONT m_titleFont = nullptr;
    HBRUSH m_bgBrush = nullptr;
    HBRUSH m_editBgBrush = nullptr;
    bool m_isDark = true;
    bool m_closing = false;
    bool m_isChinese = true;
    float m_dpiScale = 1.0f;
    ULONGLONG m_openedTickMs = 0;
    std::function<void(const std::string&)> m_onCommit;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINNOTEPOPUP_H
