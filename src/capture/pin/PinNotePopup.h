#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinNotePopup.h — 贴图自定义备注 Direct2D 微晶玻璃现代输入浮窗
//
// 职责:
//   - 采用与截屏/录屏/贴图家族 100% 同源的 Direct2D + FloatingGlassBar 微晶玻璃视觉，
//     内嵌零边框原生 EDIT 控件以完整保留 Windows 中文 IME 候选框与键盘流体验；
//   - 支持圆角焦点光晕输入槽、内嵌清空微按钮、品牌主色确认保存按钮、实体 Enter/Esc 键帽、
//     5 级四向智能避让与 AttachThreadInput 即弹即打字；
//   - 全局单例按需创建，关闭即释放 Direct2D 渲染目标，零常驻显存。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINNOTEPOPUP_H
#define TOOLS3000_CAPTURE_PINNOTEPOPUP_H

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <functional>
#include <string>

namespace tools3000::capture {

class PinNotePopup {
public:
    static PinNotePopup& instance();

    /// 纯函数：计算贴图备注弹窗的四向智能避让落位（优先贴图正下方 -> 正上方 -> 右外侧 -> 左外侧 -> 满屏内顶；
    /// 自动避让屏幕工作区四边、任务栏与可选障碍矩形 avoidRect）
    static RECT computeSmartPlacement(const RECT& anchorRect,
                                      const RECT& workArea,
                                      const RECT* avoidRect,
                                      int popW,
                                      int popH,
                                      int gap) noexcept;

    /// 在 anchorRect 附近显示现代化微晶备注编辑器，提交时回调 onCommit(utf8Note)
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
    enum class HitTarget : int {
        None = 0,
        ConfirmBtn,
        ClearBtn,
        InputBox,
    };

    PinNotePopup() = default;
    ~PinNotePopup();
    PinNotePopup(const PinNotePopup&) = delete;
    PinNotePopup& operator=(const PinNotePopup&) = delete;

    void applyThemeResources(float dpiScale);
    bool ensureD2DResources();
    void releaseD2DResources() noexcept;
    void computeLayout(int popW, int popH);
    void updateEditGeometry() noexcept;
    bool hasEditText() const noexcept;
    HitTarget hitTest(POINT pt) const noexcept;
    void render();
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
    HBRUSH m_editBgBrush = nullptr;
    COLORREF m_editBgColor = RGB(255, 255, 255);
    COLORREF m_editTextColor = RGB(24, 24, 27);
    bool m_isDark = true;
    bool m_closing = false;
    bool m_isChinese = true;
    bool m_trackingMouse = false;
    float m_dpiScale = 1.0f;
    ULONGLONG m_openedTickMs = 0;

    D2D1_RECT_F m_headerIconRect{};
    D2D1_RECT_F m_titleRect{};
    D2D1_RECT_F m_inputBoxRect{};
    D2D1_RECT_F m_clearBtnRect{};
    D2D1_RECT_F m_confirmBtnRect{};
    D2D1_RECT_F m_footerRect{};
    HitTarget m_hoveredTarget = HitTarget::None;
    HitTarget m_pressedTarget = HitTarget::None;

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_titleFmt;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_hintFmt;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_keycapFmt;

    std::function<void(const std::string&)> m_onCommit;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINNOTEPOPUP_H
