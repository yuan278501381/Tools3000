#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinFloatingBarWindow.h — 小尺寸贴图外置无焦点微晶浮条宿主窗口
//
// 职责:
//   当贴图客户区过小或过扁（如单行文字条 120x28px），无法在不裁切/不遮挡正文的前提下
//   于贴图内部容纳「悬停工具栏」「选中文字工坊」或「原位改字精调条」时，自动弹出贴靠于
//   贴图外沿（正上方/正下方，并智能钳制在当前显示器工作区内）的独立无焦点微晶分层浮窗：
//   - WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED，绝不抢夺焦点
//   - 懒加载按需创建，隐藏即释放 DIB/DC，零常驻内存开销
//   - 贴图与浮条间内置安全悬停走廊桥接（Hover Bridge），鼠标跨缝移上浮条零闪烁
//   - 遵循依赖倒置（DIP）：仅通过强类型回调与 PinWindow 通信，零双向头文件耦合
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINFLOATINGBARWINDOW_H
#define TOOLS3000_CAPTURE_PINFLOATINGBARWINDOW_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/CaptureVectorIcons.h"

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <cstdint>
#include <functional>
#include <string>
#include <vector>

namespace tools3000::capture {

enum class PinFloatingBarKind : int {
    Hidden = 0,
    HoverToolbar = 1,
    SelectedTextWorkshop = 2,
    TextReplaceControls = 3,
};

struct PinFloatingBarItem {
    int commandId = -1;
    CaptureIconId icon = CaptureIconId::None;
    std::wstring label;
    bool hasIcon = true;
    bool isDivider = false;
    bool isActive = false;
    bool isDanger = false;
    bool isPrimary = false;
    bool isColorDot = false;
    bool isStaticLabel = false;
    D2D1_COLOR_F dotColor{1.0f, 1.0f, 1.0f, 1.0f};
    D2D1_COLOR_F customAccent{0.0f, 0.0f, 0.0f, 0.0f};
    bool hasCustomAccent = false;
    float fixedWidthDip = 0.0f;
};

struct PinFloatingBarPlacement {
    POINT windowPos{0, 0};
    SIZE windowSize{0, 0};
    D2D1_RECT_F panelRect{};
    bool placedBelow = false;
};

struct PinFloatingBarShowRequest {
    HWND ownerHwnd = nullptr;
    RECT pinScreenRect{};
    float dpiScale = 1.0f;
    PinFloatingBarKind kind = PinFloatingBarKind::Hidden;
    bool sticky = false; // true = 选字工坊/原位改字态，不因鼠标离开贴图自动收起
    bool preferAbove = true;
    std::vector<PinFloatingBarItem> items;
    std::function<void(int commandId, bool shiftHeld)> onCommand;
    std::function<void()> onHoverLeave;
};

class PinFloatingBarWindow {
public:
    static PinFloatingBarWindow& instance();

    /// 纯几何停靠布局计算（无 Win32 窗口副作用，供主流程与单元测试共用 SSOT）
    static PinFloatingBarPlacement computeDockedPlacement(
        const RECT& pinScreenRect,
        float panelWidthPx,
        float panelHeightPx,
        float dpiScale,
        const RECT& workArea,
        bool preferAbove = true) noexcept;

    /// 判断屏幕坐标是否位于浮窗内部或贴图与浮窗之间的安全过渡走廊内
    bool isPointInsideOrBridging(HWND ownerHwnd, POINT screenPt) const noexcept;
    bool isCursorInsideOrBridging(HWND ownerHwnd) const noexcept;

    void showOrUpdate(const PinFloatingBarShowRequest& req);
    void syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect);
    void hideIfOwnedBy(HWND ownerHwnd) noexcept;
    void hide() noexcept;
    void shutdown() noexcept;

    bool isVisible() const noexcept { return m_visible && m_hwnd && IsWindow(m_hwnd); }
    HWND ownerHwnd() const noexcept { return m_ownerHwnd; }
    PinFloatingBarKind activeKind() const noexcept { return m_kind; }
    HWND hwnd() const noexcept { return m_hwnd; }

private:
    PinFloatingBarWindow() = default;
    ~PinFloatingBarWindow();
    PinFloatingBarWindow(const PinFloatingBarWindow&) = delete;
    PinFloatingBarWindow& operator=(const PinFloatingBarWindow&) = delete;

    static constexpr UINT_PTR kTimerIdHoverBridge = 71;
    static constexpr float kShadowMarginDip = 8.0f;
    static constexpr float kDockGapDip = 6.0f;
    static constexpr float kBarHeightDip = 32.0f;

    struct LaidOutItem {
        PinFloatingBarItem item;
        D2D1_RECT_F rect{};
    };

    bool ensureWindow();
    bool ensureGraphicsResources(float dpiScale);
    void releaseSurface() noexcept;
    float measureTextWidth(const std::wstring& text) const;
    void rebuildLayoutAndRender();
    int hitTestItem(float localX, float localY) const noexcept;

    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static bool s_classRegistered;

    HWND m_hwnd = nullptr;
    HWND m_ownerHwnd = nullptr;
    RECT m_pinScreenRect{};
    RECT m_windowScreenRect{};
    float m_dpiScale = 1.0f;
    PinFloatingBarKind m_kind = PinFloatingBarKind::Hidden;
    bool m_sticky = false;
    bool m_preferAbove = true;
    bool m_visible = false;
    bool m_trackingMouse = false;
    bool m_placedBelow = false;
    int m_hoveredIndex = -1;
    int m_pressedIndex = -1;

    std::vector<PinFloatingBarItem> m_items;
    std::vector<LaidOutItem> m_laidOut;
    D2D1_RECT_F m_panelRect{};
    SIZE m_windowSize{0, 0};

    std::function<void(int commandId, bool shiftHeld)> m_onCommand;
    std::function<void()> m_onHoverLeave;

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_dcTarget;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_labelFmt;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_centerFmt;
    float m_cachedFontScale = 0.0f;
    int m_cachedLangId = -1;

    HDC m_memDc = nullptr;
    HBITMAP m_dib = nullptr;
    HGDIOBJ m_oldBmp = nullptr;
    int m_dibW = 0;
    int m_dibH = 0;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINFLOATINGBARWINDOW_H
