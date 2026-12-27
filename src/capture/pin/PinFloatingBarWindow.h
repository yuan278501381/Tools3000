#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinFloatingBarWindow.h — 贴图全尺寸统一外置无焦点微晶浮条宿主窗口
//
// 职责:
//   将贴图的「悬停快捷工具栏（含分组入口）」「选中文字工坊」与「原位改字精调条」统一渲染于
//   贴图外沿的独立无焦点微晶分层浮窗中，彻底杜绝控件压住贴图首行文字或被日常纯图截屏污染：
//   - 四向智能外侧避让停靠：Above（首选上方）-> Below（下方）-> RightOutside / LeftOutside
//     （超长竖图上下顶满工作区时自动靠两侧外沿）-> InsideTop（仅真·全屏巨图兜底）
//   - 明确不挂载 WDA_EXCLUDEFROMCAPTURE：框选贴图本体天然 0 控件污染，而制作功能演示或问题反馈
//     截图时拉大框选即可完整截出工具栏（由项目负责人 2026-12-08 明确拍板）
//   - WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED，绝不抢夺焦点
//   - 懒加载按需创建，隐藏即释放 DIB/DC，全系统仅 1 份单例，零常驻内存开销
//   - 内置四向安全悬停走廊桥接（Hover Bridge）与不偏移主面板的微晶 Tooltip 渲染
//   - 遵循依赖倒置（DIP）：仅通过强类型回调与 PinWindow 通信，零双向头文件耦合
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINFLOATINGBARWINDOW_H
#define TOOLS3000_CAPTURE_PINFLOATINGBARWINDOW_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/core/CaptureVectorIcons.h"
#include "capture/core/FloatingGlassBar.h"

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
    InlineAnnotationToolbar = 4,
};

enum class PinFloatingBarDockSide : int {
    Above = 0,
    Below = 1,
    RightOutside = 2,
    LeftOutside = 3,
    InsideTop = 4,
};

struct PinFloatingBarItem {
    int commandId = -1;
    CaptureIconId icon = CaptureIconId::None;
    std::wstring label;
    std::wstring tooltip;
    bool hasIcon = true;
    bool isDivider = false;
    bool isActive = false;
    bool isDanger = false;
    bool isPrimary = false;
    bool isColorDot = false;
    bool isStaticLabel = false;
    bool hasLeadingDot = false;
    D2D1_COLOR_F dotColor{1.0f, 1.0f, 1.0f, 1.0f};
    D2D1_COLOR_F leadingDotColor{1.0f, 1.0f, 1.0f, 1.0f};
    D2D1_COLOR_F customAccent{0.0f, 0.0f, 0.0f, 0.0f};
    bool hasCustomAccent = false;
    bool isDragTrigger = false; // true = 按下并拖动 >4px 即触发原生 OLE 文件拖拽 (onDragStart)
    float fixedWidthDip = 0.0f;
};

struct PinFloatingBarPlacement {
    POINT windowPos{0, 0};
    SIZE windowSize{0, 0};
    D2D1_RECT_F panelRect{};
    bool placedBelow = false;
    PinFloatingBarDockSide dockSide = PinFloatingBarDockSide::Above;
};

struct PinFloatingBarShowRequest {
    HWND ownerHwnd = nullptr;
    RECT pinScreenRect{};
    float dpiScale = 1.0f;
    PinFloatingBarKind kind = PinFloatingBarKind::Hidden;
    bool sticky = false; // true = 选字工坊/原位改字态，不因鼠标离开贴图自动收起
    bool preferAbove = true;
    std::vector<PinFloatingBarItem> items;
    std::function<void(int commandId, bool shiftHeld, POINT anchorScreenPt)> onCommand;
    std::function<void(int commandId)> onDragStart;
    std::function<void()> onHoverEnter;
    std::function<void()> onHoverLeave;
    std::function<void()> onOwnershipLost;
    std::function<bool()> shouldPauseAutoHide;
};

class PinFloatingBarWindow {
public:
    static PinFloatingBarWindow& instance();

    /// 纯几何四向停靠布局计算（无 Win32 窗口副作用，供主流程与单元测试共用 SSOT）
    static PinFloatingBarPlacement computeDockedPlacement(
        const RECT& pinScreenRect,
        float panelWidthPx,
        float panelHeightPx,
        float dpiScale,
        const RECT& workArea,
        bool preferAbove = true) noexcept;

    /// 纯几何安全悬停走廊判定（面板外扩盒 + Tooltip 气泡桥接 + 四向贴图全宽/全高安全梯形凸包，无 Win32 副作用）
    static bool isPointInSafeHoverCorridor(
        const RECT& pinScreenRect,
        const RECT& panelScreenRect,
        const RECT& tooltipScreenRect,
        PinFloatingBarDockSide dockSide,
        float dpiScale,
        POINT screenPt) noexcept;

    /// 判断屏幕坐标是否位于浮窗内部或贴图与浮窗之间的安全过渡走廊内
    bool isPointInsideOrBridging(HWND ownerHwnd, POINT screenPt) const noexcept;
    bool isCursorInsideOrBridging(HWND ownerHwnd) const noexcept;

    /// 多贴图紧邻防跨缝抢夺：当用户正从原宿主贴图沿安全走廊移往外置工具栏时，邻近贴图应礼貌让行不抢焦/不抢栏
    bool shouldDeferHoverTakeover(HWND candidatePinHwnd, POINT screenPt) const noexcept;

    /// 纯 Z-Order 锚定策略：菜单打开时严格让位至菜单根窗紧下方，否则紧贴 ownerHwnd 之上绝不越过更高置顶窗
    static HWND resolveInsertAfter(HWND barHwnd, HWND ownerHwnd, HWND activeMenuRootHwnd) noexcept;

    void showOrUpdate(const PinFloatingBarShowRequest& req);
    void syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect);
    void hideIfOwnedBy(HWND ownerHwnd) noexcept;
    void hide() noexcept;
    void shutdown() noexcept;

    /// 注册光标驻留接力唤醒回调（遵循 DIP，隐藏或跨贴图交接超时后通知光标下方的另一张贴图立显工具栏）
    void setCursorRestRescueCallback(std::function<void(HWND)> cb);

    /// 纯静态/辅助 Z-Order 顶层命中裁决：判断屏幕坐标是否真实命中 targetHwnd（而非被更高贴图遮挡的底层矩形）
    static bool isCursorActuallyOverWindow(HWND targetHwnd, POINT screenPt) noexcept;

    bool isVisible() const noexcept { return m_visible && m_hwnd && IsWindow(m_hwnd); }
    bool isVisibleFor(HWND ownerHwnd) const noexcept { return isVisible() && ownerHwnd && m_ownerHwnd == ownerHwnd; }
    bool isSticky() const noexcept { return m_sticky; }
    HWND ownerHwnd() const noexcept { return m_ownerHwnd; }
    PinFloatingBarKind activeKind() const noexcept { return m_kind; }
    PinFloatingBarDockSide activeDockSide() const noexcept { return m_dockSide; }
    HWND hwnd() const noexcept { return m_hwnd; }
    bool lastRenderedIsDark() const noexcept { return m_lastRenderedIsDark; }
    uint64_t renderCountForTest() const noexcept { return m_renderCount; }
    RECT panelScreenRect() const noexcept;
    bool itemScreenRectByCommand(int commandId, RECT& outRect) const noexcept;

private:
    PinFloatingBarWindow() = default;
    ~PinFloatingBarWindow();
    PinFloatingBarWindow(const PinFloatingBarWindow&) = delete;
    PinFloatingBarWindow& operator=(const PinFloatingBarWindow&) = delete;

    static constexpr UINT_PTR kTimerIdHoverBridge = 71;
    static constexpr UINT kHoverPollIntervalMs = 30;
    static constexpr uint64_t kHoverLeaveGraceMs = 220;
    static constexpr uint64_t kBridgeLockGraceMs = 180;
    static constexpr float kShadowMarginDip = 8.0f;
    static constexpr float kDockGapDip = 6.0f;
    static constexpr float kBarHeightDip = 32.0f;
    static constexpr float kBridgeSafeMarginDip = 10.0f;

    struct LaidOutItem {
        PinFloatingBarItem item;
        D2D1_RECT_F rect{};
    };

    bool ensureWindow();
    bool ensureGraphicsResources(float dpiScale);
    void releaseSurface() noexcept;
    bool isRequestVisuallyEquivalent(const PinFloatingBarShowRequest& req) const noexcept;
    float measureTextWidth(const std::wstring& text) const;
    float measureTooltipWidth(const std::wstring& text) const;
    void rebuildLayoutAndRender();
    int hitTestItem(float localX, float localY) const noexcept;

    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static bool s_classRegistered;

    HWND m_hwnd = nullptr;
    HWND m_ownerHwnd = nullptr;
    RECT m_pinScreenRect{};
    RECT m_windowScreenRect{};
    RECT m_panelScreenRect{};
    RECT m_tooltipScreenRect{};
    float m_dpiScale = 1.0f;
    PinFloatingBarKind m_kind = PinFloatingBarKind::Hidden;
    PinFloatingBarDockSide m_dockSide = PinFloatingBarDockSide::Above;
    bool m_sticky = false;
    bool m_preferAbove = true;
    bool m_visible = false;
    bool m_trackingMouse = false;
    bool m_pointerInsideBar = false;
    bool m_placedBelow = false;
    bool m_lastRenderedIsDark = true;
    float m_lastAccentR = -1.0f;
    float m_lastAccentG = -1.0f;
    float m_lastAccentB = -1.0f;
    std::string m_lastSurfaceMaterial;
    int m_hoveredIndex = -1;
    int m_pressedIndex = -1;
    POINT m_pressLocalPt{0, 0};
    bool m_dragStarted = false;
    uint64_t m_outsideSinceTick = 0;
    uint64_t m_lastInsideSafeZoneTick = 0;
    uint64_t m_lastOnOwnerOrBarTick = 0;
    uint64_t m_renderCount = 0;

    std::vector<PinFloatingBarItem> m_items;
    std::vector<LaidOutItem> m_laidOut;
    D2D1_RECT_F m_panelRect{};
    SIZE m_windowSize{0, 0};

    std::function<void(int commandId, bool shiftHeld, POINT anchorScreenPt)> m_onCommand;
    std::function<void(int commandId)> m_onDragStart;
    std::function<void()> m_onHoverEnter;
    std::function<void()> m_onHoverLeave;
    std::function<void()> m_onOwnershipLost;
    std::function<bool()> m_shouldPauseAutoHide;
    std::function<void(HWND)> m_onCursorRestRescue;

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_dcTarget;
    FloatingGlassBar::BackdropCache m_backdropCache;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_labelFmt;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_centerFmt;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_tooltipFmt;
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
