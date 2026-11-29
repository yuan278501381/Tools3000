#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PasteQueueOverlay.h — 粘贴队列原生 Direct2D 微晶玻璃悬浮进度胶囊
//
// 核心工程特性:
//   1. 0 WebView2 / 0 额外进程：纯 Win32 分层窗口 + Direct2D/DirectWrite 自绘，
//      空闲隐藏时立即销毁 RenderTarget 与 DIB Section，闲置占用 0 KB；
//   2. 严格 WS_EX_NOACTIVATE + WM_MOUSEACTIVATE(MA_NOACTIVATE)：鼠标点击胶囊按钮
//      （粘贴 / Tab 连填 / 跳过 / 关闭）或拖拽移动位置，100% 不抢占目标软件输入焦点；
//   3. 完整支持 100%~250% 混合多屏 DPI、深浅主题 + 全局 Accent 主题色同步、高对比度兜底；
//   4. 100% 零 Emoji：全部采用自绘高精度 Direct2D 矢量几何图标。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_PASTEQUEUEOVERLAY_H
#define TOOLS3000_UI_PASTEQUEUEOVERLAY_H

#include "clipboard/PasteQueueEngine.h"

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <array>
#include <atomic>
#include <cstdint>
#include <functional>
#include <mutex>
#include <string>

namespace tools3000::ui {

class PasteQueueOverlay final {
public:
    enum class ButtonId : int {
        None = -1,
        PasteNext = 0,
        AutoFillTab = 1,
        Skip = 2,
        Close = 3,
        Badge = 4
    };

    struct ActionCallbacks {
        std::function<void()> onPasteNext;
        std::function<void()> onAutoFillTab;
        std::function<void()> onStopAutoFill;
        std::function<void()> onSkipNext;
        std::function<void()> onClear;
        std::function<void()> onStopRecording;
    };

    struct DisplayConfig {
        bool showOverlay = true;
        bool hijackCtrlV = false;
        std::string pasteHotkey = "Alt+Q";
        std::string recordHotkey = "Alt+Shift+Q";
    };

    /// 纯数学布局结构（供渲染、鼠标命中测试与离线单元测试共用单一事实源）
    struct LayoutMetrics {
        int windowWidth = 0;
        int windowHeight = 0;
        D2D1_RECT_F capsuleRect{};
        D2D1_RECT_F badgeRect{};
        D2D1_RECT_F textAreaRect{};
        std::array<D2D1_RECT_F, 4> buttonRects{};
        float cornerRadius = 16.0f;
    };

    static PasteQueueOverlay& instance();

    bool initialize(HINSTANCE hInstance);
    void shutdown();

    void setActionCallbacks(ActionCallbacks callbacks);
    void updateDisplayConfig(const DisplayConfig& config);
    void updateSnapshot(const tools3000::clipboard::PasteQueueSnapshot& snapshot);
    void refreshThemeNow();
    void hideNow();
    bool isVisible() const noexcept;

    /// 纯数学无窗口布局与坐标计算（支持 100% 离线跨 DPI 单元测试）
    static LayoutMetrics computeLayoutMetrics(float dpiScale, int workAreaWidth = 0) noexcept;
    static ButtonId hitTestButton(const LayoutMetrics& layout, float x, float y, float padPx = 0.0f) noexcept;
    static bool isButtonInteractive(const tools3000::clipboard::PasteQueueSnapshot& snapshot, ButtonId btn) noexcept;
    static LONG_PTR buildInteractiveOverlayExStyle(LONG_PTR currentExStyle) noexcept;
    static POINT computeDefaultPosition(const RECT& workArea, int width, int height, float dpiScale) noexcept;

    /// 供单元测试校验按钮点击/拖拽状态机与回调派发
    HWND hwndForTesting() const noexcept { return m_hwnd.load(std::memory_order_acquire); }
    LayoutMetrics lastLayoutForTesting() const noexcept { return m_lastLayout; }

private:
    PasteQueueOverlay() = default;
    ~PasteQueueOverlay();
    PasteQueueOverlay(const PasteQueueOverlay&) = delete;
    PasteQueueOverlay& operator=(const PasteQueueOverlay&) = delete;

    static LRESULT CALLBACK windowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    void applySnapshotOnUiThread();
    bool createResources();
    void discardResources();
    bool ensureSurface(int width, int height);
    void releaseSurface();
    void updatePlacement();
    void render();
    void dispatchButtonAction(ButtonId btn);
    void updateDpiForCurrentMonitor();

    static constexpr const wchar_t* kWindowClass = L"Tools3000_PasteQueueOverlay";
    static constexpr UINT_PTR kPulseTimerId = 1;
    static constexpr float kOuterMarginDip = 10.0f;
    static constexpr float kCapsuleWidthDip = 472.0f;
    static constexpr float kCapsuleHeightDip = 56.0f;
    static constexpr float kButtonSizeDip = 28.0f;
    static constexpr float kButtonGapDip = 6.0f;
    static constexpr float kCornerRadiusDip = 16.0f;

    std::atomic<HWND> m_hwnd{nullptr};
    HWND m_helperOwnerHwnd = nullptr;
    std::atomic<bool> m_visible{false};
    float m_dpiScale = 1.0f;
    bool m_updatingPlacement = false;

    mutable std::mutex m_stateMutex;
    tools3000::clipboard::PasteQueueSnapshot m_snapshot;
    DisplayConfig m_config;
    ActionCallbacks m_callbacks;

    // 自定义拖拽位置记忆（同会话内切条不回跳）
    bool m_hasCustomPos = false;
    POINT m_customPos{0, 0};
    bool m_dragging = false;
    POINT m_dragStartCursor{0, 0};
    POINT m_dragStartWin{0, 0};

    // 悬停与按下状态
    ButtonId m_hoveredButton = ButtonId::None;
    ButtonId m_pressedButton = ButtonId::None;
    bool m_trackingMouse = false;
    float m_pulsePhase = 0.0f;
    LayoutMetrics m_lastLayout{};

    // Direct2D / DirectWrite 资源（隐藏时全量释放）
    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_fillBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_strokeBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> m_textBrush;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_badgeFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_titleFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_subFormat;

    HDC m_memoryDC = nullptr;
    HBITMAP m_memoryBitmap = nullptr;
    HBITMAP m_oldBitmap = nullptr;
    int m_surfaceWidth = 0;
    int m_surfaceHeight = 0;
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_PASTEQUEUEOVERLAY_H
