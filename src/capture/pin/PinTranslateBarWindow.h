#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinTranslateBarWindow.h — 已翻译贴图独立外置无焦点微晶翻译对照与切语浮条窗口
//
// 职责:
//   将已翻译贴图的快速切语与原图对照条（源语 ▾ -> 目标语 ▾ | 原图 | 复制 | 重译）
//   物理剥离至贴图外侧的独立无焦点微晶分层浮窗中，彻底根治贴图底部压图遮挡问题：
//   - 四向智能外侧避让停靠：Below（首选正下方，自动避让底部备注胶囊与下方浮条）
//     -> Above（贴近底边时翻转上方并避让顶部工具栏）-> RightOutside / LeftOutside
//     （超长竖图上下顶满工作区时自动外靠两侧底沿）-> InsideBottom（仅全屏巨图兜底）
//   - 与顶部 PinFloatingBarWindow 并存互不互斥，且通过双向安全悬停走廊桥接无缝保活
//   - WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED，绝不抢夺焦点
//   - 懒加载按需创建，隐藏即释放 DIB/DC，全系统仅 1 份单例，0 常驻内存、0 句柄泄漏
//   - 遵循依赖倒置（DIP）：仅通过强类型回调与 PinWindow 通信，零双向头文件耦合
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINTRANSLATEBARWINDOW_H
#define TOOLS3000_CAPTURE_PINTRANSLATEBARWINDOW_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/core/FloatingGlassBar.h"
#include "capture/pin/PinContextMenuModel.h"

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <cstdint>
#include <functional>
#include <string>

namespace tools3000::capture {

enum class PinTranslateBarDockSide : int {
    Below = 0,
    Above = 1,
    RightOutside = 2,
    LeftOutside = 3,
    InsideBottom = 4,
};

struct PinTranslateBarPlacement {
    POINT windowPos{0, 0};
    SIZE windowSize{0, 0};
    D2D1_RECT_F panelRect{};
    RECT panelScreenRect{};
    PinTranslateBarDockSide dockSide = PinTranslateBarDockSide::Below;
};

struct PinTranslateBarShowRequest {
    HWND ownerHwnd = nullptr;
    RECT pinScreenRect{};
    float dpiScale = 1.0f;
    bool isRtl = false;
    bool isShowingTranslation = true;
    std::wstring sourceLangLabel;
    std::wstring targetLangLabel;
    std::wstring toggleLabel;
    std::wstring copyLabel;
    std::wstring retranslateLabel;
    bool hasNoteCaptionAvoid = false;
    RECT noteCaptionScreenRect{};
    bool hasFloatingBarAvoid = false;
    RECT floatingBarScreenRect{};
    std::function<void(PinTranslateBarButton btn, POINT anchorScreenPt)> onButtonClick;
    std::function<void()> onHoverEnter;
    std::function<void()> onHoverLeave;
    std::function<void()> onOwnershipLost;
    std::function<bool()> shouldPauseAutoHide;
};

class PinTranslateBarWindow {
public:
    static PinTranslateBarWindow& instance();

    /// 纯静态几何外置落位算法（无 Win32 窗口副作用，供运行期与单元测试共用 SSOT）
    static PinTranslateBarPlacement computeExternalPlacement(
        const RECT& pinScreenRect,
        float panelWidthPx,
        float panelHeightPx,
        float dpiScale,
        const RECT& workArea,
        const RECT* noteCaptionAvoidRect = nullptr,
        const RECT* floatingBarAvoidRect = nullptr) noexcept;

    /// 纯静态四向安全悬停走廊判定（面板外扩盒 + 四向安全梯形凸包，跨缝/跨备注移入绝不闪烁消失）
    static bool isPointInSafeHoverCorridor(
        const RECT& pinScreenRect,
        const RECT& panelScreenRect,
        PinTranslateBarDockSide dockSide,
        float dpiScale,
        POINT screenPt) noexcept;

    /// 判断屏幕坐标是否位于外置翻译条内部或贴图与翻译条之间的安全过渡走廊内
    bool isPointInsideOrBridging(HWND ownerHwnd, POINT screenPt) const noexcept;
    bool isCursorInsideOrBridging(HWND ownerHwnd) const noexcept;

    /// 多贴图紧邻防跨缝抢夺：光标正沿原宿主贴图安全走廊移往外置翻译条时，邻近贴图礼貌让行
    bool shouldDeferHoverTakeover(HWND candidatePinHwnd, POINT screenPt) const noexcept;

    void showOrUpdate(const PinTranslateBarShowRequest& req);
    void syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect);
    void hideIfOwnedBy(HWND ownerHwnd) noexcept;
    void hide() noexcept;
    void shutdown() noexcept;

    /// 注册光标驻留接力唤醒回调（遵循 DIP）
    void setCursorRestRescueCallback(std::function<void(HWND)> cb);

    bool isVisible() const noexcept { return m_visible && m_hwnd && IsWindow(m_hwnd); }
    bool isVisibleFor(HWND ownerHwnd) const noexcept { return isVisible() && ownerHwnd && m_ownerHwnd == ownerHwnd; }
    HWND ownerHwnd() const noexcept { return m_ownerHwnd; }
    HWND hwnd() const noexcept { return m_hwnd; }
    PinTranslateBarDockSide activeDockSide() const noexcept { return m_dockSide; }
    RECT panelScreenRect() const noexcept { return m_visible ? m_panelScreenRect : RECT{0, 0, 0, 0}; }
    PinTranslateBarLayout layoutForTest() const noexcept { return m_visible ? m_layout : PinTranslateBarLayout{}; }
    PinTranslateBarButton hoveredButtonForTest() const noexcept {
        return m_visible ? m_hoveredBtn : PinTranslateBarButton::None;
    }

private:
    PinTranslateBarWindow() = default;
    ~PinTranslateBarWindow();
    PinTranslateBarWindow(const PinTranslateBarWindow&) = delete;
    PinTranslateBarWindow& operator=(const PinTranslateBarWindow&) = delete;

    static constexpr UINT_PTR kTimerIdHoverBridge = 73;
    static constexpr UINT kHoverPollIntervalMs = 30;
    static constexpr uint64_t kHoverLeaveGraceMs = 220;
    static constexpr uint64_t kBridgeLockGraceMs = 180;
    static constexpr float kShadowMarginDip = 8.0f;
    static constexpr float kDockGapDip = 6.0f;
    static constexpr float kBridgeSafeMarginDip = 10.0f;

    bool ensureWindow();
    bool ensureGraphicsResources(float dpiScale);
    void releaseSurface() noexcept;
    bool isRequestVisuallyEquivalent(const PinTranslateBarShowRequest& req) const noexcept;
    float measureTextWidth(const std::wstring& text) const;
    void rebuildLayoutAndRender();
    bool isButtonHitWithSlop(PinTranslateBarButton btn, float localX, float localY, float slopPx) const noexcept;
    POINT computeButtonMenuAnchorScreen(PinTranslateBarButton btn) const noexcept;

    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static bool s_classRegistered;

    HWND m_hwnd = nullptr;
    HWND m_ownerHwnd = nullptr;
    RECT m_pinScreenRect{};
    RECT m_windowScreenRect{};
    RECT m_panelScreenRect{};
    RECT m_noteCaptionAvoidRect{};
    RECT m_floatingBarAvoidRect{};
    bool m_hasNoteCaptionAvoid = false;
    bool m_hasFloatingBarAvoid = false;
    float m_dpiScale = 1.0f;
    bool m_isRtl = false;
    bool m_isShowingTranslation = true;
    PinTranslateBarDockSide m_dockSide = PinTranslateBarDockSide::Below;

    std::wstring m_sourceLangLabel;
    std::wstring m_targetLangLabel;
    std::wstring m_toggleLabel;
    std::wstring m_copyLabel;
    std::wstring m_retranslateLabel;

    PinTranslateBarLayout m_layout{};
    PinTranslateBarButton m_hoveredBtn = PinTranslateBarButton::None;
    PinTranslateBarButton m_pressedBtn = PinTranslateBarButton::None;
    SIZE m_windowSize{0, 0};

    bool m_visible = false;
    bool m_trackingMouse = false;
    bool m_pointerInsideBar = false;
    bool m_lastRenderedIsDark = true;
    float m_lastAccentR = -1.0f;
    float m_lastAccentG = -1.0f;
    float m_lastAccentB = -1.0f;
    std::string m_lastSurfaceMaterial;
    uint64_t m_outsideSinceTick = 0;
    uint64_t m_lastInsideSafeZoneTick = 0;
    uint64_t m_lastOnOwnerOrBarTick = 0;

    std::function<void(PinTranslateBarButton btn, POINT anchorScreenPt)> m_onButtonClick;
    std::function<void()> m_onHoverEnter;
    std::function<void()> m_onHoverLeave;
    std::function<void()> m_onOwnershipLost;
    std::function<bool()> m_shouldPauseAutoHide;
    std::function<void(HWND)> m_onCursorRestRescue;

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_dcTarget;
    FloatingGlassBar::BackdropCache m_backdropCache;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_textFmt;
    float m_cachedFontScale = 0.0f;
    int m_cachedLangId = -1;

    HDC m_memDc = nullptr;
    HBITMAP m_dib = nullptr;
    HGDIOBJ m_oldBmp = nullptr;
    int m_dibW = 0;
    int m_dibH = 0;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINTRANSLATEBARWINDOW_H
