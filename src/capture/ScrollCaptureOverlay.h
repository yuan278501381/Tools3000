#pragma once
#include "capture/CaptureBindings.h"
#include "capture/FloatingGlassBar.h"
#include "capture/ScrollCapture.h"
#include "capture/ScrollFilmstripDockPolicy.h"
#include "capture/CaptureActionShortcutsConfig.h"
#include "core/i18n/UiI18n.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/utils/DWriteFontUtils.h"
#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>
#include <opencv2/core.hpp>
#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <functional>
#include <mutex>
#include <string>
#include <vector>

namespace tools3000::capture {

class CaptureOverlay;

namespace ScrollCaptureHotkeyIds {
    inline constexpr int kTogglePause     = 0x7A01;
    inline constexpr int kConfirm         = 0x7A02;
    inline constexpr int kPin             = 0x7A03;
    inline constexpr int kSaveAs          = 0x7A04;
    inline constexpr int kCancel          = 0x7A05;
    inline constexpr int kCopy            = 0x7A06;
    inline constexpr int kUndoLastSegment = 0x7A07;
} // namespace ScrollCaptureHotkeyIds

struct ScrollHotkeySpec {
    int id = 0;
    std::uint32_t modifiers = 0;
    UINT vk = 0;
    const char* name = "";
    ScrollFinishAction finishAction = ScrollFinishAction::Confirm;
    bool isTogglePause = false;
};

/// 紧凑单行纯矢量悬浮控制栏布局快照（420~460px × 40px 级瑞士微晶浮岛）
/// 按钮槽位固定顺序:
///   [0] Direction        ([↕ 纵向 ⌄])
///   [1] ToggleAutoScroll (Mouse+Down / Mouse+Right 矢量开关，全向态柔和置灰防宽度跳动)
///   [2] Annotate         (✎)
///   [3] Ocr              (OCR)
///   [4] Pin              (图钉)
///   [5] SaveAs           (保存)
///   [6] Cancel           (✕)
///   [7] Confirm          (✓ 主色胶囊)
///   [8] Shortcuts        (··· 速度与快捷键)
struct ScrollControlBarLayoutSnapshot {
    static constexpr std::size_t kButtonCount = 9;
    int barWidth = 0;
    int barHeight = 0;
    float dividerX = 0.0f;
    float divider2X = 0.0f;
    D2D1_RECT_F gripRect{};
    D2D1_RECT_F statusRect{};
    std::array<D2D1_RECT_F, kButtonCount> buttonRects{};
    std::array<std::wstring, kButtonCount> keycaps{};   // 表面不显示键帽，快捷键统一沉淀至悬停玻璃 Tooltip
    std::array<std::wstring, kButtonCount> labels{};
    std::array<std::wstring, kButtonCount> tooltips{};
    std::array<float, kButtonCount> labelMeasuredWidths{};
    std::array<float, kButtonCount> keyPillWidths{};
    int compactLevel = 0;
};

class ScrollCaptureOverlay {
public:
    static ScrollCaptureOverlay& instance() {
        static ScrollCaptureOverlay inst;
        return inst;
    }

    bool initialize();
    static constexpr BYTE kDimBandAlpha = 82;
    static std::array<RECT, 4> dimBandRects(const RECT& monitor, const RECT& selection, bool highContrast) noexcept;
    void show(RECT captureRect, const CaptureOverlay* previousOverlay = nullptr, const std::function<void()>& dismissPrevious = {});
    void hide();
    void reloadTheme();

    /// 更新最近滚动预览缩略图并触发取景器边框脉冲反馈
    void updatePreview(const cv::Mat& stitched, int frameCount);

    /// 判断屏幕坐标是否位于悬浮控制台、弹出菜单或侧边胶片舱热区（供自动滚动避让光标与滚轮）
    bool isPointInControlZone(POINT screenPt) const;

    /// 判断屏幕坐标是否直接命中侧边胶片预览舱（供滚轮钩子区分「翻看长图胶片」与「滚动底层页面」）
    bool isPointInDockWindow(POINT screenPt) const noexcept;

    /// 供底钩异步派发点击外部关闭弹出层或方向键 1px 精细微调
    bool isPointInControlOrPopoverWindow(POINT screenPt) const noexcept;
    void postDismissPopoverIfOpen() noexcept;
    bool tryDispatchActiveCropNudgeFromHook(UINT vk, bool shiftHeld) noexcept;
    void clearActiveCropEdgeFromHook() noexcept;

    /// 纯策略判据 (#512)：长截图进行中，用户在底层应用区域按下左键（如拖动滚动条滑块）时，
    /// 应立即让出自动滚动并无感切换至 30Hz 手动抓帧拼接态，避免与自动滚轮互相拉扯。
    static constexpr bool shouldPauseAutoScrollOnManualPointerDown(
        bool isInjected,
        bool inControlOrPopover,
        bool inDock) noexcept {
        return !isInjected && !inControlOrPopover && !inDock;
    }

    HWND dockWindowHandleForTest() const noexcept { return m_dockHwnd; }
    HWND cutLoupeWindowHandleForTest() const noexcept { return m_loupeHwnd; }
    HWND controlWindowHandleForTest() const noexcept { return m_controlHwnd; }
    HWND popoverWindowHandleForTest() const noexcept { return m_popoverHwnd; }
    HWND tooltipWindowHandleForTest() const noexcept { return m_tooltipHwnd; }

    /// 获取长截图瞬态热键规格（SSOT：贴图热键动态跟随配置，解绑时不注册；非自动滚动时释放 Space）
    static inline std::vector<ScrollHotkeySpec> transientHotkeySpecs(bool autoScrollingActive) {
        using tools3000::core::ModKey;
        std::vector<ScrollHotkeySpec> specs;
        specs.reserve(6);
        auto add = [&](const char* key, int id, const char* name, ScrollFinishAction action, bool pause = false) {
            const auto& shortcut = bindings::get(key);
            if (shortcut.isBound() && !shortcut.isMouseButton()) {
                specs.push_back({id, shortcut.toWin32ModMask(), static_cast<UINT>(shortcut.vk), name, action, pause});
            }
        };
        if (autoScrollingActive) {
            add("long.pause", ScrollCaptureHotkeyIds::kTogglePause, "ScrollCapture.TogglePause",
                ScrollFinishAction::Confirm, true);
        }
        add("long.done", ScrollCaptureHotkeyIds::kConfirm, "ScrollCapture.Confirm", ScrollFinishAction::Confirm);
        add("long.pin", ScrollCaptureHotkeyIds::kPin, "ScrollCapture.Pin", ScrollFinishAction::Pin);
        add("long.save", ScrollCaptureHotkeyIds::kSaveAs, "ScrollCapture.SaveAs", ScrollFinishAction::SaveAs);
        add("long.copy", ScrollCaptureHotkeyIds::kCopy, "ScrollCapture.Copy", ScrollFinishAction::Copy);
        specs.push_back({ScrollCaptureHotkeyIds::kCancel, static_cast<std::uint32_t>(ModKey::None), VK_ESCAPE,
                         "ScrollCapture.Cancel", ScrollFinishAction::Cancelled, false});
        return specs;
    }

    ScrollControlBarLayoutSnapshot computeControlBarLayoutForTest(
        float dpiScale, bool isChinese, bool isPaused, int workWidth = 0, ScrollMode mode = ScrollMode::Auto);

    D2D1_RECT_F buttonRectForTest(int index) const noexcept {
        if (index < 0 || index >= static_cast<int>(m_buttonRects.size())) {
            return D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);
        }
        return m_buttonRects[static_cast<std::size_t>(index)].rect;
    }

    /// 紧凑纯图标悬浮控制栏单一事实源布局解算（~448px × 40px @ 1.0x，支持窄屏优雅降级）
    static ScrollControlBarLayoutSnapshot buildControlBarLayout(
        float dpiScale,
        bool isChinese,
        bool isPausedOrHold,
        int workWidth = 0,
        IDWriteFactory* externalFactory = nullptr,
        IDWriteTextFormat* externalStatusFmt = nullptr,
        IDWriteTextFormat* externalMetricsFmt = nullptr,
        IDWriteTextFormat* externalBtnLabelFmt = nullptr,
        IDWriteTextFormat* externalKeycapFmt = nullptr,
        const std::wstring& liveStatusText = L"",
        const std::wstring& liveMetricsText = L"",
        ScrollMode mode = ScrollMode::Auto);

    /// 纯策略判定：长截图全屏主边框分层窗口在 30Hz 定时器周期内是否需要重绘与 UpdateLayeredWindow 上传
    static constexpr bool shouldRepaintMainBorderOverlay(
        bool explicitDirty,
        bool hasRenderTarget,
        int curBorderColorId,
        int lastBorderColorId,
        int curClientW,
        int curClientH,
        int lastClientW,
        int lastClientH,
        const RECT& curCaptureRect,
        const RECT& lastCaptureRect,
        bool hasFlashNow,
        bool lastHadFlash) noexcept {
        if (explicitDirty || !hasRenderTarget) return true;
        if (curBorderColorId != lastBorderColorId) return true;
        if (curClientW != lastClientW || curClientH != lastClientH) return true;
        if (curCaptureRect.left != lastCaptureRect.left ||
            curCaptureRect.top != lastCaptureRect.top ||
            curCaptureRect.right != lastCaptureRect.right ||
            curCaptureRect.bottom != lastCaptureRect.bottom) {
            return true;
        }
        return hasFlashNow || lastHadFlash;
    }

    /// 在长截图顶部短时展示一条状态横幅（UI 线程调用）
    void showBriefFeedbackBanner(const std::wstring& text, int tone, uint64_t durationMs = 1700);

private:
    enum class ControlButtonId : int {
        None = -1,
        Direction = 0,
        ToggleAutoScroll = 1,
        Annotate = 2,
        Ocr = 3,
        Pin = 4,
        SaveAs = 5,
        Cancel = 6,
        Confirm = 7,
        Shortcuts = 8,
        Count = 9
    };

    enum class PopoverKind : std::uint8_t {
        None = 0,
        Direction = 1,
        Speed = 2,
        More = 3,
    };

    struct PopoverItem {
        int id = 0;
        std::wstring label;
        std::wstring hint;
        bool checked = false;
        bool enabled = true;
        bool isSeparator = false;
        int iconKind = 0; // 1=Vert, 2=Horiz, 3=Omni, 4=Undo, 5=Shortcuts
    };

    struct ControlButtonRect {
        ControlButtonId id = ControlButtonId::None;
        D2D1_RECT_F rect{};
    };

    struct LayeredDibCache {
        HDC memDc = nullptr;
        HBITMAP dib = nullptr;
        HGDIOBJ oldBmp = nullptr;
        void* bits = nullptr;
        int width = 0;
        int height = 0;
    };

    ScrollCaptureOverlay() = default;
    ~ScrollCaptureOverlay() { hide(); }

    void showDimBands(const CaptureOverlay* previousOverlay);
    void destroyDimBands() noexcept;
    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static LRESULT CALLBACK controlWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static LRESULT CALLBACK dockWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static LRESULT CALLBACK loupeWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static LRESULT CALLBACK popoverWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static LRESULT CALLBACK tooltipWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static LRESULT CALLBACK bannerWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    // ── 核心资源与设备丢失恢复 (ScrollCaptureOverlay.cpp) ────────────────────
    bool createResources();
    static bool ensureLayeredDib(HDC screenDc, int width, int height, LayeredDibCache& cache) noexcept;
    static void releaseLayeredDib(LayeredDibCache& cache) noexcept;
    void handleMainTargetDeviceLost() noexcept;
    void handleControlTargetDeviceLost() noexcept;
    void handleDockTargetDeviceLost() noexcept;
    void handleLoupeTargetDeviceLost() noexcept;
    void handlePopoverTargetDeviceLost() noexcept;
    void handleTooltipTargetDeviceLost() noexcept;
    void handleBannerTargetDeviceLost() noexcept;
    float measureTextWidth(const std::wstring& text, IDWriteTextFormat* fmt) const;
    void render();
    void registerTransientHotkeys();
    void unregisterTransientHotkeys();
    void syncPauseHotkeyWithRuntimeState();
    void applyTransientOverlayShield(bool active);
    void installTransientWheelHook();
    void uninstallTransientWheelHook() noexcept;

    // ── 顶部状态指引横幅 (ScrollCaptureOverlay.cpp) ──────────────────────────
    bool ensureBannerWindow();
    void updateStatusBanner(bool overlapLost, bool resyncFlash, const std::wstring& overrideText, int overrideTone);
    void hideStatusBanner() noexcept;
    void destroyStatusBanner() noexcept;

    // ── 悬浮控制栏、玻璃 Tooltip 与 Popover (ScrollCaptureOverlayControlBar.cpp) ──
    static constexpr float kControlShadowPadXDip = 18.0f;
    static constexpr float kControlShadowPadTopDip = 10.0f;
    static constexpr float kControlShadowPadBottomDip = 24.0f;
    int controlShadowPadX() const noexcept { return static_cast<int>(std::ceil(kControlShadowPadXDip * m_dpiScale)); }
    int controlShadowPadTop() const noexcept { return static_cast<int>(std::ceil(kControlShadowPadTopDip * m_dpiScale)); }
    int controlShadowPadBottom() const noexcept { return static_cast<int>(std::ceil(kControlShadowPadBottomDip * m_dpiScale)); }

    ScrollControlBarLayoutSnapshot rebuildLayout(
        int workWidth, const std::wstring& metricsStr, bool isPausedOrHold, ScrollMode mode);
    void updateControlPlacement(const RECT* thumbScreenRect);
    void renderControlBar(bool forceRedraw = false);
    ControlButtonId hitTestControlButton(POINT clientPt, float padPx = 0.0f) const;
    bool isPointInGripOrDragBg(POINT clientPt) const noexcept;
    bool isPointInStatusIndicator(POINT clientPt) const noexcept;
    void executeControlAction(ControlButtonId id);
    void openPopover(PopoverKind kind, const D2D1_RECT_F& anchorClientRect);
    void closePopover() noexcept;
    void destroyPopover() noexcept;
    bool ensurePopoverWindow();
    void renderPopover();
    int hitTestPopoverItem(POINT clientPt) const noexcept;
    void executePopoverItem(int itemId);
    bool ensureTooltipWindow();
    void updateControlTooltip();
    void hideTooltip() noexcept;
    void destroyTooltip() noexcept;
    void renderTooltip();
    void ensureTopmostZOrder() noexcept;
    void syncDimBandZOrder() noexcept;

    // ── 4 边全景预览胶片舱 (ScrollCaptureOverlayDock.cpp) ────────────────────
    void syncFilmstripFromEngine();
    void updateDockPlacement();
    void renderDock(bool forceRedraw = false);
    void executeDockAction(ScrollDockHitTarget target);
    void startDockAutoScrollTimer() noexcept;
    void stopDockAutoScrollTimer() noexcept;
    void applyDockCropDragAt(float virtualClientX, float virtualClientY);
    void handleDockAutoScrollTick();
    void handleDockCropNudge(UINT vk, bool shiftHeld);
    void resetDockStateForDirectionSwitch();
    SIZE effectiveCroppedOutputDimensions() const noexcept;

    // ── 零闪烁 1:1 主题自适应玻璃裁切放大镜 (ScrollCaptureOverlayLoupe.cpp) ──
    bool ensureCutLoupeWindow();
    bool ensureLoupeBrushes();
    void lockLoupeCrossAxisAnchor(int dragHandle, float clickClientX, float clickClientY);
    void scheduleCutLoupeUpdate(bool immediate);
    void updateAndRenderCutLoupe(int overrideEdge = 0);
    void hideCutLoupe() noexcept;
    void destroyCutLoupe() noexcept;

    HWND m_hwnd = nullptr;
    std::vector<HWND> m_dimBands;
    HWND m_controlHwnd = nullptr;
    HWND m_dockHwnd = nullptr;
    HWND m_loupeHwnd = nullptr;
    HWND m_popoverHwnd = nullptr;
    HWND m_tooltipHwnd = nullptr;
    HWND m_bannerHwnd = nullptr;
    HHOOK m_wheelHook = nullptr;
    HHOOK m_navKeyHook = nullptr;

    struct LockFreeRect {
        std::atomic<uint32_t> seq{0};
        std::atomic<LONG> left{0};
        std::atomic<LONG> top{0};
        std::atomic<LONG> right{0};
        std::atomic<LONG> bottom{0};

        void store(const RECT& r) noexcept {
            seq.fetch_add(1, std::memory_order_acq_rel);
            left.store(r.left, std::memory_order_relaxed);
            top.store(r.top, std::memory_order_relaxed);
            right.store(r.right, std::memory_order_relaxed);
            bottom.store(r.bottom, std::memory_order_relaxed);
            seq.fetch_add(1, std::memory_order_release);
        }

        RECT load() const noexcept {
            for (int tries = 0; tries < 8; ++tries) {
                const uint32_t s1 = seq.load(std::memory_order_acquire);
                if ((s1 & 1u) != 0u) continue;
                const RECT r{
                    left.load(std::memory_order_relaxed),
                    top.load(std::memory_order_relaxed),
                    right.load(std::memory_order_relaxed),
                    bottom.load(std::memory_order_relaxed)
                };
                std::atomic_thread_fence(std::memory_order_acquire);
                if (seq.load(std::memory_order_relaxed) == s1) return r;
            }
            return RECT{
                left.load(std::memory_order_relaxed),
                top.load(std::memory_order_relaxed),
                right.load(std::memory_order_relaxed),
                bottom.load(std::memory_order_relaxed)
            };
        }
    };

    RECT m_captureRect = {};
    int m_overlayOriginX = 0;
    int m_overlayOriginY = 0;
    LockFreeRect m_controlScreenRect{};
    LockFreeRect m_dockScreenRect{};
    LockFreeRect m_popoverScreenRect{};
    RECT m_lastThumbScreenRect = {};
    bool m_hasThumbRect = false;
    uint64_t m_lastTopmostCheckTickMs = 0;
    HWND m_lastTopmostBlockerHwnd = nullptr;
    std::vector<HWND> m_unbeatableTopmostHwnds;

    bool m_userDraggedControlBar = false;
    bool m_draggingControlBar = false;
    POINT m_controlBarDragStartScreen{};
    POINT m_controlBarDragOriginPos{};
    POINT m_customControlBarPos{};

    bool m_dockVisible = false;
    bool m_dockCaptureExcluded = false;
    bool m_loupeVisible = false;
    bool m_loupeCaptureExcluded = false;
    bool m_popoverVisible = false;
    bool m_tooltipVisible = false;
    bool m_bannerVisible = false;
    int m_desiredBarWidth = 0;
    int m_desiredBarHeight = 0;

    std::mutex m_mutex;
    cv::Mat m_preview;
    bool m_previewDirty = false;
    cv::Mat m_dockFilmstripBgra;
    int m_dockFullImgW = 0;
    int m_dockFullImgH = 0;
    std::uint64_t m_dockFilmstripRevision = 0;
    bool m_dockBitmapDirty = false;
    int m_dockOrientation = 0; // 0=Vertical, 1=Horizontal, 2=Omni
    int m_dockCropTopRow = 0;
    int m_dockCropBottomRow = 0;
    int m_dockCropLeftCol = 0;
    int m_dockCropRightCol = 0;
    bool m_dockCropModified = false;
    float m_dockScrollOffsetPx = 0.0f;
    float m_dockScrollOffsetXPx = 0.0f;
    bool m_dockAutoFollowBottom = true;
    int m_dockDraggingHandle = 0; // 0=none, 1=top, 2=bottom, 3=left, 4=right
    std::atomic<int> m_activeCropEdge{0}; // 供方向键 1px 精调使用
    bool m_dockAutoScrollTimerActive = false;
    float m_dockLastDragClientX = 0.0f;
    float m_dockLastDragClientY = 0.0f;
    float m_dockDragVirtualX = 0.0f;
    float m_dockDragVirtualY = 0.0f;
    float m_dockDragLastRawX = 0.0f;
    float m_dockDragLastRawY = 0.0f;
    bool m_dockDraggingScroll = false;
    float m_dockScrollDragStartX = 0.0f;
    float m_dockScrollDragStartY = 0.0f;
    float m_dockScrollDragStartOffsetX = 0.0f;
    float m_dockScrollDragStartOffset = 0.0f;
    ScrollDockHitTarget m_dockHovered = ScrollDockHitTarget::None;
    ScrollDockHitTarget m_dockPressed = ScrollDockHitTarget::None;
    bool m_dockTrackingMouseLeave = false;
    bool m_dockDirty = true;
    ScrollDockLayout m_lastDockLayout{};
    ScrollViewportRadar m_lastRenderedRadar{};

    // ── 零闪烁 1:1 裁切放大镜持久化状态与缓存 ──────────────────────────────
    RECT m_lastLoupePlacedRect{};
    SIZE m_lastLoupeSize{};
    int m_loupeLockedCrossOffset = -1;
    bool m_loupeCrossOffsetLocked = false;
    int m_loupeNudgeEdge = 0;
    uint64_t m_lastLoupeRenderTickMs = 0;
    bool m_loupeRenderPending = false;
    bool m_loupeHasValidSourceSlice = false;
    int m_loupeLastSliceStart = 0;
    int m_loupeLastSliceRefCut = 0;
    float m_loupeLastScaleX = 1.0f;
    float m_loupeLastScaleY = 1.0f;
    bool m_loupeLastIsVerticalEdge = false;
    bool m_loupeBrushesDark = false;
    D2D1_COLOR_F m_loupeBrushesAccent{};

    // ── Popover / Tooltip / Banner 状态 ──────────────────────────────────────
    PopoverKind m_popoverKind = PopoverKind::None;
    std::vector<PopoverItem> m_popoverItems;
    std::vector<D2D1_RECT_F> m_popoverItemRects;
    int m_popoverHoveredIdx = -1;
    int m_popoverPressedIdx = -1;
    bool m_popoverTrackingLeave = false;

    std::wstring m_tooltipText;
    RECT m_tooltipAnchorScreen{};
    std::wstring m_lastTooltipText;
    RECT m_lastTooltipPlaced{};

    std::wstring m_bannerText;
    int m_bannerTone = 0; // 0=hidden, 1=amber, 2=green, 3=info
    RECT m_lastBannerPlaced{};
    std::wstring m_briefBannerText;
    int m_briefBannerTone = 0;
    uint64_t m_briefBannerUntilMs = 0;
    bool m_wasOverlapLost = false;
    uint64_t m_resyncFlashUntilMs = 0;

    int m_frameCount = 0;
    float m_dpiScale = 1.0f;
    bool m_isChinese = true;
    bool m_hotkeysRegistered = false;
    bool m_spaceHotkeyRegistered = false;
    bool m_overlayVisibleFlag = false;

    ControlButtonId m_hoveredBtn = ControlButtonId::None;
    ControlButtonId m_pressedBtn = ControlButtonId::None;
    bool m_hoveredGrip = false;
    bool m_hoveredStatus = false;
    bool m_trackingMouseLeave = false;
    bool m_finishRequested = false;
    std::array<ControlButtonRect, ScrollControlBarLayoutSnapshot::kButtonCount> m_buttonRects{};

    ScrollControlBarLayoutSnapshot m_cachedLayoutSnap{};
    bool m_layoutCacheValid = false;
    int m_cachedLayoutWorkWidth = -1;
    float m_cachedLayoutScale = 0.0f;
    bool m_cachedLayoutChinese = false;
    bool m_cachedLayoutPausedOrHold = false;
    ScrollMode m_cachedLayoutMode = ScrollMode::Auto;
    std::wstring m_cachedLayoutMetrics;

    bool m_controlBarDirty = true;
    ScrollRuntimeState m_lastRenderedState = ScrollRuntimeState::Idle;
    ScrollMode m_lastRenderedMode = ScrollMode::Auto;
    int m_lastRenderedWorkWidth = -1;
    int m_lastRenderedPulseStep = -1;
    std::wstring m_lastRenderedMetrics;
    ControlButtonId m_lastRenderedHoveredBtn = ControlButtonId::None;
    ControlButtonId m_lastRenderedPressedBtn = ControlButtonId::None;
    bool m_lastRenderedHoveredGrip = false;
    bool m_lastRenderedOverlapLost = false;
    PopoverKind m_lastRenderedPopoverKind = PopoverKind::None;

    void resetOverlayBorderDirtyState() noexcept {
        m_overlayBorderDirty = true;
        m_lastOverlayBorderColorId = -1;
        m_lastOverlayCaptureRect = {};
        m_lastOverlayClientW = 0;
        m_lastOverlayClientH = 0;
        m_lastOverlayHadFlash = false;
        m_lastOverlayFlashStep = -1;
    }

    uint64_t m_lastFlashTime = 0;
    bool m_overlayBorderDirty = true;
    int m_lastOverlayBorderColorId = -1;
    RECT m_lastOverlayCaptureRect = {};
    int m_lastOverlayClientW = 0;
    int m_lastOverlayClientH = 0;
    bool m_lastOverlayHadFlash = false;
    int m_lastOverlayFlashStep = -1;

    // ── Direct2D / DirectWrite 持久化对象 ────────────────────────────────────
    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<IDWriteTypography> m_tabularTypography;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_controlRenderTarget;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_dockRenderTarget;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_loupeRenderTarget;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_popoverRenderTarget;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_tooltipRenderTarget;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_bannerRenderTarget;
    bool m_controlCaptureExcluded = false;
    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> m_roundStrokeStyle;
    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> m_loupeDashStrokeStyle;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_statusFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_metricsFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_btnLabelFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_keycapFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_badgeFormat;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushFlash;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushBorder;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_brushBg;

    // 控制栏复用画刷
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlPanelBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlPanelBorder;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlPanelInnerHighlight;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlDividerBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlTextPrimary;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlTextSecondary;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlTextOnPrimary;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlDotBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlBtnHoverBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlBtnPressBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlKeycapBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlKeycapPrimaryBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlAccentBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlAccentHoverBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlDangerHoverBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlDangerIconBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlIconDefault;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlIconHover;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_ctrlDisabledBrush;

    // 胶片舱复用画刷
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockPanelBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockPanelBorder;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockViewportBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockCropMaskBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockTextPrimary;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockTextSecondary;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockTextOnPrimary;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockAccentBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockAccentHoverBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockBtnBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockBtnHoverBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockBtnPressBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockHandleFill;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockHandleGrip;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockHatchBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockJumpPillBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockJumpPillHoverBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockBadgeBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockBadgeBorder;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockBadgeFg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockScrollTrackBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockRadarFillBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockRadarStrokeBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockRadarFlashFillBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_dockRadarFlashStrokeBrush;

    // 1:1 裁切放大镜预创建复用画刷（严禁每拖拽像素重新 CreateSolidColorBrush）
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeBgBr;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeFooterBgBr;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeDividerBr;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeBorderBr;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeDimBr;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeCutLineBr;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeCutHaloBr;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeTextPrimaryBr;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeTextMutedBr;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_loupeAccentTextBr;

    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_dockBitmap;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_loupeSliceBitmap;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_d2dBitmap;
    FloatingGlassBar::BackdropCache m_controlBackdropCache;
    FloatingGlassBar::BackdropCache m_popoverBackdropCache;
    FloatingGlassBar::BackdropCache m_tooltipBackdropCache;
    LayeredDibCache m_overlayDibCache{};
    LayeredDibCache m_controlDibCache{};
};

} // namespace tools3000::capture
