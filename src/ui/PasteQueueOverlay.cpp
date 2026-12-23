// ─────────────────────────────────────────────────────────────────────────────
// PasteQueueOverlay.cpp — 粘贴队列原生 Direct2D 微晶玻璃悬浮进度胶囊实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/PasteQueueOverlay.h"
#include "core/utils/SharedGpuContext.h"
#include "ui/ToastStyle.h"

#include "core/accessibility/OverlayAnnouncement.h"
#include "core/accessibility/OverlayUiaProvider.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DragCursorUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"

#include <dwmapi.h>
#include <windowsx.h>
#include <algorithm>
#include <cmath>
#include <format>

#pragma comment(lib, "d2d1.lib")
#pragma comment(lib, "dwrite.lib")
#pragma comment(lib, "dwmapi.lib")

namespace tools3000::ui {

namespace {

constexpr D2D1_COLOR_F scaleAlpha(const D2D1_COLOR_F& c, float factor) noexcept {
    return D2D1_COLOR_F{c.r, c.g, c.b, std::clamp(c.a * factor, 0.0f, 1.0f)};
}

D2D1_COLOR_F makeRgbColor(const tools3000::core::AccentColorRGB& rgb, float alpha) noexcept {
    return D2D1_COLOR_F{rgb.r, rgb.g, rgb.b, std::clamp(alpha, 0.0f, 1.0f)};
}

D2D1_COLOR_F sysColor(int sysIndex, float alpha = 1.0f) noexcept {
    const DWORD rgb = GetSysColor(sysIndex);
    return D2D1_COLOR_F{
        static_cast<float>(GetRValue(rgb)) / 255.0f,
        static_cast<float>(GetGValue(rgb)) / 255.0f,
        static_cast<float>(GetBValue(rgb)) / 255.0f,
        std::clamp(alpha, 0.0f, 1.0f)
    };
}

bool isHighContrastActive() noexcept {
    HIGHCONTRASTW hc{};
    hc.cbSize = sizeof(hc);
    if (SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof(hc), &hc, 0)) {
        return (hc.dwFlags & HCF_HIGHCONTRASTON) != 0;
    }
    return false;
}

bool isCaptureOverlayActiveNow() noexcept {
    HWND cap = FindWindowW(L"Tools3000_CaptureOverlay", nullptr);
    HWND scr = FindWindowW(L"Tools3000_ScrollCaptureOverlay", nullptr);
    return (cap && IsWindowVisible(cap)) || (scr && IsWindowVisible(scr));
}

Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> makeVerticalGradient(
    ID2D1RenderTarget* rt,
    float topY,
    float bottomY,
    const D2D1_COLOR_F& topColor,
    const D2D1_COLOR_F& bottomColor) {
    Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> brush;
    if (!rt) return brush;
    const D2D1_GRADIENT_STOP stops[2] = {
        {0.0f, topColor},
        {1.0f, bottomColor}
    };
    Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> collection;
    if (FAILED(rt->CreateGradientStopCollection(
            stops, 2, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP, &collection)) ||
        !collection) {
        return brush;
    }
    rt->CreateLinearGradientBrush(
        D2D1::LinearGradientBrushProperties(D2D1::Point2F(0.0f, topY), D2D1::Point2F(0.0f, bottomY)),
        collection.Get(),
        &brush);
    return brush;
}

void drawButtonGlyph(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    ID2D1SolidColorBrush* brush,
    PasteQueueOverlay::ButtonId id,
    const D2D1_RECT_F& rect,
    float scale,
    bool autoFilling) {
    if (!rt || !factory || !brush) return;
    const float cx = (rect.left + rect.right) * 0.5f;
    const float cy = (rect.top + rect.bottom) * 0.5f;
    const float stroke = std::max(1.35f, 1.55f * scale);

    switch (id) {
        case PasteQueueOverlay::ButtonId::PasteNext: {
            // 实心右指播放箭头（含义清晰：立即粘贴下一条）
            Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
            if (SUCCEEDED(factory->CreatePathGeometry(&geo)) && geo) {
                Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(geo->Open(&sink)) && sink) {
                    const float rx = 4.6f * scale;
                    const float ry = 5.2f * scale;
                    sink->BeginFigure(D2D1::Point2F(cx - rx * 0.72f, cy - ry), D2D1_FIGURE_BEGIN_FILLED);
                    sink->AddLine(D2D1::Point2F(cx + rx, cy));
                    sink->AddLine(D2D1::Point2F(cx - rx * 0.72f, cy + ry));
                    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                    if (SUCCEEDED(sink->Close())) {
                        rt->FillGeometry(geo.Get(), brush);
                    }
                }
            }
            break;
        }
        case PasteQueueOverlay::ButtonId::AutoFillTab: {
            if (autoFilling) {
                // 自动连填运行态显示实心圆角停止方块
                const float half = 4.2f * scale;
                rt->FillRoundedRectangle(
                    D2D1::RoundedRect(D2D1::RectF(cx - half, cy - half, cx + half, cy + half), 1.8f * scale, 1.8f * scale),
                    brush);
            } else {
                // Tab 连填符号：右箭头 + 右侧竖线 (->|)
                const float leftX = cx - 5.2f * scale;
                const float midX = cx + 2.0f * scale;
                const float barX = cx + 5.0f * scale;
                const float arrowH = 3.2f * scale;
                rt->DrawLine(D2D1::Point2F(leftX, cy), D2D1::Point2F(midX, cy), brush, stroke);
                rt->DrawLine(D2D1::Point2F(midX - arrowH, cy - arrowH), D2D1::Point2F(midX, cy), brush, stroke);
                rt->DrawLine(D2D1::Point2F(midX - arrowH, cy + arrowH), D2D1::Point2F(midX, cy), brush, stroke);
                rt->DrawLine(D2D1::Point2F(barX, cy - 4.5f * scale), D2D1::Point2F(barX, cy + 4.5f * scale), brush, stroke);
            }
            break;
        }
        case PasteQueueOverlay::ButtonId::Skip: {
            // 跳过符号：右向实心小三角 + 右侧竖线 (>|)
            Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
            if (SUCCEEDED(factory->CreatePathGeometry(&geo)) && geo) {
                Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(geo->Open(&sink)) && sink) {
                    const float triLeft = cx - 4.8f * scale;
                    const float triRight = cx + 1.4f * scale;
                    const float ry = 4.4f * scale;
                    sink->BeginFigure(D2D1::Point2F(triLeft, cy - ry), D2D1_FIGURE_BEGIN_FILLED);
                    sink->AddLine(D2D1::Point2F(triRight, cy));
                    sink->AddLine(D2D1::Point2F(triLeft, cy + ry));
                    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                    if (SUCCEEDED(sink->Close())) {
                        rt->FillGeometry(geo.Get(), brush);
                    }
                }
            }
            const float barX = cx + 4.2f * scale;
            rt->DrawLine(D2D1::Point2F(barX, cy - 4.4f * scale), D2D1::Point2F(barX, cy + 4.4f * scale), brush, stroke);
            break;
        }
        case PasteQueueOverlay::ButtonId::Close: {
            const float d = 4.1f * scale;
            rt->DrawLine(D2D1::Point2F(cx - d, cy - d), D2D1::Point2F(cx + d, cy + d), brush, stroke);
            rt->DrawLine(D2D1::Point2F(cx + d, cy - d), D2D1::Point2F(cx - d, cy + d), brush, stroke);
            break;
        }
        default:
            break;
    }
}

}  // namespace

PasteQueueOverlay& PasteQueueOverlay::instance() {
    static PasteQueueOverlay inst;
    return inst;
}

PasteQueueOverlay::~PasteQueueOverlay() {
    shutdown();
}

PasteQueueOverlay::LayoutMetrics PasteQueueOverlay::computeLayoutMetrics(float dpiScale, int workAreaWidth) noexcept {
    const float s = std::clamp(dpiScale, 0.75f, tools3000::core::dpi::MaxEffectiveUiScale);
    const float margin = kOuterMarginDip * s;
    float capW = kCapsuleWidthDip * s;
    if (workAreaWidth > 0) {
        const float maxW = (std::max)(280.0f * s, static_cast<float>(workAreaWidth) - margin * 2.0f - 16.0f * s);
        capW = (std::min)(capW, maxW);
    }
    const float capH = kCapsuleHeightDip * s;

    LayoutMetrics m{};
    m.windowWidth = static_cast<int>(std::ceil(capW + margin * 2.0f));
    m.windowHeight = static_cast<int>(std::ceil(capH + margin * 2.0f));
    m.capsuleRect = D2D1::RectF(margin, margin, margin + capW, margin + capH);
    m.cornerRadius = kCornerRadiusDip * s;

    const float padX = 12.0f * s;
    const float badgeW = 72.0f * s;
    const float badgeH = 26.0f * s;
    const float badgeY = m.capsuleRect.top + (capH - badgeH) * 0.5f;
    m.badgeRect = D2D1::RectF(
        m.capsuleRect.left + padX,
        badgeY,
        m.capsuleRect.left + padX + badgeW,
        badgeY + badgeH);

    const float btnSize = kButtonSizeDip * s;
    const float btnGap = kButtonGapDip * s;
    const float btnY = m.capsuleRect.top + (capH - btnSize) * 0.5f;
    float rightCursor = m.capsuleRect.right - padX;
    for (int i = 3; i >= 0; --i) {
        const float leftX = rightCursor - btnSize;
        m.buttonRects[static_cast<size_t>(i)] = D2D1::RectF(leftX, btnY, rightCursor, btnY + btnSize);
        rightCursor = leftX - btnGap;
    }

    const float textLeft = m.badgeRect.right + 10.0f * s;
    const float textRight = (std::max)(textLeft + 48.0f * s, m.buttonRects[0].left - 10.0f * s);
    m.textAreaRect = D2D1::RectF(
        textLeft,
        m.capsuleRect.top + 8.0f * s,
        textRight,
        m.capsuleRect.bottom - 8.0f * s);
    return m;
}

PasteQueueOverlay::ButtonId PasteQueueOverlay::hitTestButton(
    const LayoutMetrics& layout,
    float x,
    float y,
    float padPx) noexcept {
    const float pad = (std::max)(0.0f, padPx);
    for (size_t i = 0; i < layout.buttonRects.size(); ++i) {
        const auto& r = layout.buttonRects[i];
        if (x >= r.left - pad && x <= r.right + pad && y >= r.top - pad && y <= r.bottom + pad) {
            return static_cast<ButtonId>(static_cast<int>(i));
        }
    }
    const auto& br = layout.badgeRect;
    if (x >= br.left - pad && x <= br.right + pad && y >= br.top - pad && y <= br.bottom + pad) {
        return ButtonId::Badge;
    }
    return ButtonId::None;
}

bool PasteQueueOverlay::isButtonInteractive(
    const tools3000::clipboard::PasteQueueSnapshot& snapshot,
    ButtonId btn) noexcept {
    switch (btn) {
        case ButtonId::Close:
            return true;
        case ButtonId::Badge:
            return snapshot.recording;
        case ButtonId::AutoFillTab:
            return snapshot.autoFilling || snapshot.hasPending();
        case ButtonId::PasteNext:
        case ButtonId::Skip:
            return snapshot.hasPending();
        default:
            return false;
    }
}

LONG_PTR PasteQueueOverlay::buildInteractiveOverlayExStyle(LONG_PTR currentExStyle) noexcept {
    // 严禁置位 WS_EX_TRANSPARENT（不可调用 applyTaskbarSafeOverlayStyle），
    // 否则内核会将整个分层窗口判定为 100% 鼠标穿透，导致按钮点击与拖拽全部失效。
    constexpr LONG_PTR kInteractiveRequired =
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    return (currentExStyle | kInteractiveRequired) &
           ~static_cast<LONG_PTR>(WS_EX_TRANSPARENT | WS_EX_APPWINDOW);
}

POINT PasteQueueOverlay::computeDefaultPosition(
    const RECT& workArea,
    int width,
    int height,
    float dpiScale) noexcept {
    const float s = std::clamp(dpiScale, 0.75f, tools3000::core::dpi::MaxEffectiveUiScale);
    const int marginRight = static_cast<int>(std::lround(20.0f * s));
    const int marginBottom = static_cast<int>(std::lround(24.0f * s));
    const int maxX = (std::max)(static_cast<int>(workArea.left), static_cast<int>(workArea.right) - width);
    const int maxY = (std::max)(static_cast<int>(workArea.top), static_cast<int>(workArea.bottom) - height);
    const int x = std::clamp(static_cast<int>(workArea.right) - width - marginRight,
                             static_cast<int>(workArea.left), maxX);
    const int y = std::clamp(static_cast<int>(workArea.bottom) - height - marginBottom,
                             static_cast<int>(workArea.top), maxY);
    return POINT{x, y};
}

bool PasteQueueOverlay::initialize(HINSTANCE hInstance) {
    if (m_hwnd.load(std::memory_order_acquire) != nullptr) {
        return true;
    }
    if (!hInstance) {
        hInstance = GetModuleHandleW(nullptr);
    }

    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = &PasteQueueOverlay::windowProc;
    wc.hInstance = hInstance;
    wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
    wc.lpszClassName = kWindowClass;
    RegisterClassExW(&wc);

    m_helperOwnerHwnd = tools3000::core::WinUtils::createOverlayHelperOwner(
        hInstance, L"Tools3000_PasteQueueHelperOwner");

    HWND hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kWindowClass,
        L"",
        WS_POPUP,
        0, 0, 1, 1,
        m_helperOwnerHwnd,
        nullptr,
        hInstance,
        this);

    if (!hwnd) {
        if (m_helperOwnerHwnd) {
            DestroyWindow(m_helperOwnerHwnd);
            m_helperOwnerHwnd = nullptr;
        }
        return false;
    }

    SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    {
        const LONG_PTR exStyle = buildInteractiveOverlayExStyle(GetWindowLongPtrW(hwnd, GWL_EXSTYLE));
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, exStyle);
        SetPropW(hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        const DWM_WINDOW_CORNER_PREFERENCE noCorners = DWMWCP_DONOTROUND;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &noCorners, sizeof(noCorners));
        const BOOL disableTransitions = TRUE;
        DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &disableTransitions, sizeof(disableTransitions));
        tools3000::core::WinUtils::allowWindowCapture(hwnd);
    }
    m_hwnd.store(hwnd, std::memory_order_release);

    if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf())) ||
        FAILED(DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED,
            __uuidof(IDWriteFactory),
            reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf())))) {
        shutdown();
        return false;
    }

    SetWindowPos(hwnd, nullptr, 0, 0, 0, 0,
                 SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
    LOG_INFO("PasteQueueOverlay: initialized (zero-focus native D2D capsule)");
    return true;
}

void PasteQueueOverlay::shutdown() {
    HWND hwnd = m_hwnd.exchange(nullptr, std::memory_order_acq_rel);
    m_visible.store(false, std::memory_order_release);
    discardResources();
    if (hwnd && IsWindow(hwnd)) {
        KillTimer(hwnd, kPulseTimerId);
        DestroyWindow(hwnd);
    }
    if (m_helperOwnerHwnd && IsWindow(m_helperOwnerHwnd)) {
        DestroyWindow(m_helperOwnerHwnd);
        m_helperOwnerHwnd = nullptr;
    }
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
}

void PasteQueueOverlay::setActionCallbacks(ActionCallbacks callbacks) {
    std::lock_guard<std::mutex> lock(m_stateMutex);
    m_callbacks = std::move(callbacks);
}

void PasteQueueOverlay::updateDisplayConfig(const DisplayConfig& config) {
    {
        std::lock_guard<std::mutex> lock(m_stateMutex);
        m_config = config;
    }
    auto& disp = tools3000::core::MainThreadDispatcher::instance();
    if (disp.isInitialized() && !disp.isOwnerThread()) {
        disp.post([this]() { applySnapshotOnUiThread(); });
    } else {
        applySnapshotOnUiThread();
    }
}

void PasteQueueOverlay::updateSnapshot(const tools3000::clipboard::PasteQueueSnapshot& snapshot) {
    {
        std::lock_guard<std::mutex> lock(m_stateMutex);
        m_snapshot = snapshot;
    }
    auto& disp = tools3000::core::MainThreadDispatcher::instance();
    if (disp.isInitialized() && !disp.isOwnerThread()) {
        disp.post([this]() { applySnapshotOnUiThread(); });
    } else {
        applySnapshotOnUiThread();
    }
}

void PasteQueueOverlay::refreshThemeNow() {
    auto& disp = tools3000::core::MainThreadDispatcher::instance();
    if (disp.isInitialized() && !disp.isOwnerThread()) {
        disp.post([this]() {
            if (isVisible()) {
                render();
            }
        });
        return;
    }
    if (isVisible()) {
        render();
    }
}

bool PasteQueueOverlay::isVisible() const noexcept {
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    return m_visible.load(std::memory_order_acquire) && hwnd && IsWindowVisible(hwnd);
}

void PasteQueueOverlay::hideNow() {
    auto& disp = tools3000::core::MainThreadDispatcher::instance();
    if (disp.isInitialized() && !disp.isOwnerThread()) {
        disp.post([this]() { hideNow(); });
        return;
    }
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    m_visible.store(false, std::memory_order_release);
    m_hoveredButton = ButtonId::None;
    m_pressedButton = ButtonId::None;
    m_dragging = false;
    if (hwnd && IsWindow(hwnd)) {
        KillTimer(hwnd, kPulseTimerId);
        ShowWindow(hwnd, SW_HIDE);
        tools3000::core::accessibility::hideOverlay(hwnd);
    }
    // 冷路径零内存策略：队列隐藏后立即释放 D2D 与 DIB 图形表面
    discardResources();
}

void PasteQueueOverlay::applySnapshotOnUiThread() {
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (!hwnd || !IsWindow(hwnd)) return;

    tools3000::clipboard::PasteQueueSnapshot snap{};
    DisplayConfig cfg{};
    {
        std::lock_guard<std::mutex> lock(m_stateMutex);
        snap = m_snapshot;
        cfg = m_config;
    }

    if (!cfg.showOverlay || !snap.active || isCaptureOverlayActiveNow()) {
        hideNow();
        return;
    }

    updatePlacement();
    render();
    if (!m_visible.load(std::memory_order_acquire) || !IsWindowVisible(hwnd)) {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        m_visible.store(true, std::memory_order_release);
    }

    if (snap.recording || snap.autoFilling) {
        SetTimer(hwnd, kPulseTimerId, 90, nullptr);
    } else {
        KillTimer(hwnd, kPulseTimerId);
    }
}

void PasteQueueOverlay::updateDpiForCurrentMonitor() {
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    HMONITOR mon = (hwnd && m_hasCustomPos)
        ? MonitorFromPoint(m_customPos, MONITOR_DEFAULTTONEAREST)
        : tools3000::core::dpi::activeMonitor();
    const float nextScale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
    if (std::abs(nextScale - m_dpiScale) >= 0.01f) {
        m_dpiScale = nextScale;
        discardResources();
    }
}

void PasteQueueOverlay::updatePlacement() {
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (!hwnd || m_updatingPlacement) return;
    tools3000::core::ScopedFlagGuard placementGuard(m_updatingPlacement);

    updateDpiForCurrentMonitor();
    HMONITOR mon = m_hasCustomPos
        ? MonitorFromPoint(m_customPos, MONITOR_DEFAULTTONEAREST)
        : tools3000::core::dpi::activeMonitor();
    const RECT work = tools3000::core::dpi::workArea(mon);
    const int workWidth = static_cast<int>(work.right - work.left);
    const int workHeight = static_cast<int>(work.bottom - work.top);
    if (workWidth <= 0 || workHeight <= 0) {
        return;
    }
    m_lastLayout = computeLayoutMetrics(m_dpiScale, workWidth);

    POINT pos = m_hasCustomPos
        ? m_customPos
        : computeDefaultPosition(work, m_lastLayout.windowWidth, m_lastLayout.windowHeight, m_dpiScale);
    const int maxX = (std::max)(static_cast<int>(work.left), static_cast<int>(work.right) - m_lastLayout.windowWidth);
    const int maxY = (std::max)(static_cast<int>(work.top), static_cast<int>(work.bottom) - m_lastLayout.windowHeight);
    pos.x = std::clamp(static_cast<int>(pos.x), static_cast<int>(work.left), maxX);
    pos.y = std::clamp(static_cast<int>(pos.y), static_cast<int>(work.top), maxY);
    if (m_hasCustomPos) {
        m_customPos = pos;
    }

    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        pos.x,
        pos.y,
        m_lastLayout.windowWidth,
        m_lastLayout.windowHeight,
        SWP_NOACTIVATE | SWP_NOOWNERZORDER);
}

bool PasteQueueOverlay::createResources() {
    if (!m_d2dFactory || !m_dwriteFactory) return false;

    if (!m_renderTarget) {
        const D2D1_RENDER_TARGET_PROPERTIES props = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
        if (FAILED(m_d2dFactory->CreateDCRenderTarget(&props, &m_renderTarget)) || !m_renderTarget) {
            return false;
        }
        m_renderTarget->SetDpi(96.0f, 96.0f);
        m_renderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &m_fillBrush);
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &m_strokeBrush);
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &m_textBrush);
    }

    if (!m_badgeFormat || !m_titleFormat || !m_subFormat) {
        const wchar_t* fontFamily = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
        const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();
        const float s = std::clamp(m_dpiScale, 0.75f, tools3000::core::dpi::MaxEffectiveUiScale);

        m_dwriteFactory->CreateTextFormat(
            fontFamily, nullptr, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, (std::max)(12.0f, 12.2f * s), localeName, &m_badgeFormat);
        m_dwriteFactory->CreateTextFormat(
            fontFamily, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, (std::max)(12.0f, 13.0f * s), localeName, &m_titleFormat);
        m_dwriteFactory->CreateTextFormat(
            fontFamily, nullptr, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, (std::max)(12.0f, 12.0f * s), localeName, &m_subFormat);

        if (m_badgeFormat) {
            m_badgeFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            m_badgeFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            m_badgeFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            tools3000::core::applyUiReadingDirection(m_badgeFormat.Get());
        }
        auto configureSingleLineTrim = [&](IDWriteTextFormat* fmt) {
            if (!fmt) return;
            fmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            tools3000::core::applyUiReadingDirection(fmt);
            Microsoft::WRL::ComPtr<IDWriteInlineObject> ellipsis;
            if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(fmt, &ellipsis)) && ellipsis) {
                DWRITE_TRIMMING trimming{};
                trimming.granularity = DWRITE_TRIMMING_GRANULARITY_CHARACTER;
                fmt->SetTrimming(&trimming, ellipsis.Get());
            }
        };
        configureSingleLineTrim(m_titleFormat.Get());
        configureSingleLineTrim(m_subFormat.Get());
    }

    return m_renderTarget && m_fillBrush && m_strokeBrush && m_textBrush &&
           m_badgeFormat && m_titleFormat && m_subFormat;
}

void PasteQueueOverlay::discardResources() {
    m_subFormat.Reset();
    m_titleFormat.Reset();
    m_badgeFormat.Reset();
    m_textBrush.Reset();
    m_strokeBrush.Reset();
    m_fillBrush.Reset();
    m_renderTarget.Reset();
    releaseSurface();
}

void PasteQueueOverlay::releaseSurface() {
    if (m_memoryDC && m_oldBitmap) {
        SelectObject(m_memoryDC, m_oldBitmap);
    }
    m_oldBitmap = nullptr;
    if (m_memoryBitmap) {
        DeleteObject(m_memoryBitmap);
        m_memoryBitmap = nullptr;
    }
    if (m_memoryDC) {
        DeleteDC(m_memoryDC);
        m_memoryDC = nullptr;
    }
    m_surfaceWidth = 0;
    m_surfaceHeight = 0;
}

bool PasteQueueOverlay::ensureSurface(int width, int height) {
    if (m_memoryDC && m_memoryBitmap && m_surfaceWidth == width && m_surfaceHeight == height) {
        return true;
    }
    releaseSurface();
    if (width <= 0 || height <= 0) return false;

    HDC screen = GetDC(nullptr);
    if (!screen) return false;
    HDC memDc = CreateCompatibleDC(screen);
    BITMAPINFO bi{};
    bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bi.bmiHeader.biWidth = width;
    bi.bmiHeader.biHeight = -height;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    void* bits = nullptr;
    HBITMAP bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
    ReleaseDC(nullptr, screen);
    if (!memDc || !bmp || !bits) {
        if (bmp) DeleteObject(bmp);
        if (memDc) DeleteDC(memDc);
        return false;
    }

    m_memoryDC = memDc;
    m_memoryBitmap = bmp;
    m_oldBitmap = static_cast<HBITMAP>(SelectObject(memDc, bmp));
    m_surfaceWidth = width;
    m_surfaceHeight = height;
    return true;
}

void PasteQueueOverlay::render() {
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (!hwnd || !IsWindow(hwnd)) return;
    if (!createResources()) return;

    RECT rc{};
    GetWindowRect(hwnd, &rc);
    const int width = static_cast<int>(rc.right - rc.left);
    const int height = static_cast<int>(rc.bottom - rc.top);
    if (width <= 0 || height <= 0) return;
    if (!ensureSurface(width, height)) return;

    tools3000::clipboard::PasteQueueSnapshot snap{};
    DisplayConfig cfg{};
    {
        std::lock_guard<std::mutex> lock(m_stateMutex);
        snap = m_snapshot;
        cfg = m_config;
    }

    RECT bindRc{0, 0, width, height};
    if (FAILED(m_renderTarget->BindDC(m_memoryDC, &bindRc))) return;
    m_renderTarget->SetDpi(96.0f, 96.0f);

    m_renderTarget->BeginDraw();
    m_renderTarget->Clear(D2D1::ColorF(0, 0, 0, 0));

    const float s = std::clamp(m_dpiScale, 0.75f, tools3000::core::dpi::MaxEffectiveUiScale);
    const auto& layout = m_lastLayout;
    const D2D1_RECT_F& bgRect = layout.capsuleRect;
    const D2D1_ROUNDED_RECT rounded = D2D1::RoundedRect(bgRect, layout.cornerRadius, layout.cornerRadius);

    const bool highContrast = isHighContrastActive();
    const bool isDark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
    const auto accentRgb = tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();
    const D2D1_COLOR_F accentColor = makeRgbColor(accentRgb, 0.96f);
    const D2D1_COLOR_F recColor = D2D1_COLOR_F{0.94f, 0.27f, 0.34f, 0.96f};
    const ToastGlassPalette glass = ToastGlassPalette::forTheme(isDark);

    D2D1_COLOR_F titleColor{};
    D2D1_COLOR_F subColor{};
    D2D1_COLOR_F iconColor{};
    D2D1_COLOR_F iconMutedColor{};
    D2D1_COLOR_F btnBgHover{};
    D2D1_COLOR_F btnBgIdle{};

    if (highContrast) {
        m_fillBrush->SetColor(sysColor(COLOR_WINDOW, 0.98f));
        m_renderTarget->FillRoundedRectangle(rounded, m_fillBrush.Get());
        m_strokeBrush->SetColor(sysColor(COLOR_HIGHLIGHT, 1.0f));
        m_renderTarget->DrawRoundedRectangle(rounded, m_strokeBrush.Get(), 1.8f * s);
        titleColor = sysColor(COLOR_WINDOWTEXT, 1.0f);
        subColor = sysColor(COLOR_WINDOWTEXT, 0.85f);
        iconColor = sysColor(COLOR_WINDOWTEXT, 1.0f);
        iconMutedColor = sysColor(COLOR_GRAYTEXT, 0.7f);
        btnBgHover = sysColor(COLOR_HIGHLIGHT, 0.35f);
        btnBgIdle = sysColor(COLOR_WINDOW, 0.0f);
    } else {
        // 1. 柔和双层滴影
        const D2D1_RECT_F shadowFar = D2D1::RectF(
            bgRect.left - 2.0f * s, bgRect.top + 1.0f * s,
            bgRect.right + 2.0f * s, bgRect.bottom + 4.5f * s);
        m_fillBrush->SetColor(scaleAlpha(glass.shadowFar, 1.3f));
        m_renderTarget->FillRoundedRectangle(
            D2D1::RoundedRect(shadowFar, layout.cornerRadius + 2.0f * s, layout.cornerRadius + 2.0f * s),
            m_fillBrush.Get());

        const D2D1_RECT_F shadowNear = D2D1::RectF(
            bgRect.left - 0.8f * s, bgRect.top + 0.5f * s,
            bgRect.right + 0.8f * s, bgRect.bottom + 2.2f * s);
        m_fillBrush->SetColor(scaleAlpha(glass.shadowNear, 1.35f));
        m_renderTarget->FillRoundedRectangle(
            D2D1::RoundedRect(shadowNear, layout.cornerRadius + 0.8f * s, layout.cornerRadius + 0.8f * s),
            m_fillBrush.Get());

        // 2. 高通透微晶毛玻璃主体（稍提高不透明度至 ~0.88 以确保在复杂白/黑编辑器背景上清晰可读）
        const D2D1_COLOR_F topCol = isDark
            ? D2D1_COLOR_F{34.0f / 255.0f, 39.0f / 255.0f, 52.0f / 255.0f, 0.90f}
            : D2D1_COLOR_F{252.0f / 255.0f, 253.0f / 255.0f, 255.0f / 255.0f, 0.92f};
        const D2D1_COLOR_F botCol = isDark
            ? D2D1_COLOR_F{22.0f / 255.0f, 25.0f / 255.0f, 35.0f / 255.0f, 0.88f}
            : D2D1_COLOR_F{241.0f / 255.0f, 246.0f / 255.0f, 253.0f / 255.0f, 0.88f};
        if (auto fillGrad = makeVerticalGradient(m_renderTarget.Get(), bgRect.top, bgRect.bottom, topCol, botCol)) {
            m_renderTarget->FillRoundedRectangle(rounded, fillGrad.Get());
        } else {
            m_fillBrush->SetColor(topCol);
            m_renderTarget->FillRoundedRectangle(rounded, m_fillBrush.Get());
        }

        // 3. 外轮廓与内镜面高光环
        m_strokeBrush->SetColor(glass.outerContour);
        m_renderTarget->DrawRoundedRectangle(rounded, m_strokeBrush.Get(), 0.9f * s);

        const float inset = 0.8f * s;
        const D2D1_RECT_F innerRc = D2D1::RectF(
            bgRect.left + inset, bgRect.top + inset, bgRect.right - inset, bgRect.bottom - inset);
        const float innerR = (std::max)(1.0f, layout.cornerRadius - inset);
        if (auto rim = makeVerticalGradient(
                m_renderTarget.Get(), innerRc.top, innerRc.bottom, glass.innerRimTop, glass.innerRimBottom)) {
            m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(innerRc, innerR, innerR), rim.Get(), 1.0f * s);
        }

        titleColor = isDark
            ? D2D1_COLOR_F{248.0f / 255.0f, 250.0f / 255.0f, 252.0f / 255.0f, 0.96f}
            : D2D1_COLOR_F{15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.94f};
        subColor = isDark
            ? D2D1_COLOR_F{168.0f / 255.0f, 180.0f / 255.0f, 198.0f / 255.0f, 0.92f}
            : D2D1_COLOR_F{71.0f / 255.0f, 85.0f / 255.0f, 105.0f / 255.0f, 0.90f};
        iconColor = titleColor;
        iconMutedColor = scaleAlpha(subColor, 0.45f);
        btnBgIdle = isDark
            ? D2D1_COLOR_F{1.0f, 1.0f, 1.0f, 0.06f}
            : D2D1_COLOR_F{15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.05f};
        btnBgHover = isDark
            ? D2D1_COLOR_F{1.0f, 1.0f, 1.0f, 0.16f}
            : D2D1_COLOR_F{15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.12f};
    }

    // 4. 左侧状态徽章（REC·N 或 i/N；录制态支持点击一键停录）
    const bool badgeHovered = (snap.recording && m_hoveredButton == ButtonId::Badge);
    const bool badgePressed = (snap.recording && m_pressedButton == ButtonId::Badge);
    D2D1_COLOR_F badgeBg = snap.recording
        ? (badgePressed
               ? D2D1_COLOR_F{0.82f, 0.19f, 0.26f, 0.98f}
               : (badgeHovered ? D2D1_COLOR_F{0.98f, 0.34f, 0.40f, 0.98f} : recColor))
        : (snap.autoFilling ? makeRgbColor(accentRgb, 0.88f) : accentColor);
    const float badgeR = (layout.badgeRect.bottom - layout.badgeRect.top) * 0.5f;
    m_fillBrush->SetColor(badgeBg);
    m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(layout.badgeRect, badgeR, badgeR), m_fillBrush.Get());
    if (badgeHovered) {
        m_strokeBrush->SetColor(D2D1_COLOR_F{1.0f, 1.0f, 1.0f, 0.45f});
        m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(layout.badgeRect, badgeR, badgeR), m_strokeBrush.Get(), 1.0f * s);
    }

    std::wstring badgeLabel;
    if (snap.recording) {
        // 录制脉冲圆点
        const float pulse = 0.65f + 0.35f * std::sin(m_pulsePhase);
        const float dotX = layout.badgeRect.left + 11.0f * s;
        const float dotY = (layout.badgeRect.top + layout.badgeRect.bottom) * 0.5f;
        m_fillBrush->SetColor(D2D1_COLOR_F{1.0f, 1.0f, 1.0f, pulse});
        m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dotX, dotY), 3.3f * s, 3.3f * s), m_fillBrush.Get());

        badgeLabel = std::format(L"  REC {}", snap.items.size());
    } else {
        const size_t total = snap.items.size();
        const size_t curOneBased = (total > 0) ? (std::min)(snap.currentIndex + 1, total) : 0;
        badgeLabel = snap.loopMode
            ? std::format(L"{}/{} L", curOneBased, total)
            : std::format(L"{}/{}", curOneBased, total);
    }
    m_textBrush->SetColor(D2D1_COLOR_F{1.0f, 1.0f, 1.0f, 0.98f});
    m_renderTarget->DrawTextW(
        badgeLabel.c_str(),
        static_cast<UINT32>(badgeLabel.size()),
        m_badgeFormat.Get(),
        layout.badgeRect,
        m_textBrush.Get());

    // 5. 中间主标题（下一条预览）与副行操作提示
    std::wstring titleW;
    if (const auto* next = snap.currentItem()) {
        if (next->kind == "image") {
            titleW = tools3000::core::trFmtW(
                L"[图片] {0}x{1}",
                L"[Image] {0}x{1}",
                {std::to_wstring(next->imageWidth), std::to_wstring(next->imageHeight)});
        } else if (next->kind == "files") {
            titleW = tools3000::core::trFmtW(
                L"[文件] {0}",
                L"[Files] {0}",
                {tools3000::core::WinUtils::utf8ToWstring(next->preview)});
        } else {
            titleW = tools3000::core::WinUtils::utf8ToWstring(next->preview);
        }
        if (titleW.empty()) {
            titleW = tools3000::core::trW(L"待粘贴条目", L"Queued item");
        }
    } else if (snap.recording) {
        titleW = tools3000::core::trW(L"正在录制粘贴队列", L"Recording Paste Queue");
    } else {
        titleW = tools3000::core::trW(L"粘贴队列", L"Paste Queue");
    }

    const std::wstring pasteKeyW = tools3000::core::WinUtils::utf8ToWstring(
        cfg.pasteHotkey.empty() ? "Alt+Q" : cfg.pasteHotkey);
    const bool hasPending = snap.hasPending();

    std::wstring subW;
    if (m_hoveredButton == ButtonId::Badge && snap.recording) {
        subW = tools3000::core::trW(L"点击停止录制并保留当前队列", L"Click to stop recording");
    } else if (m_hoveredButton == ButtonId::PasteNext) {
        subW = hasPending
            ? tools3000::core::trFmtW(L"粘贴下一条 ({0})", L"Paste next ({0})", {pasteKeyW})
            : tools3000::core::trW(L"队列为空，先按 Ctrl+C 复制内容入队", L"Queue empty — press Ctrl+C to enqueue");
    } else if (m_hoveredButton == ButtonId::AutoFillTab) {
        if (snap.autoFilling) {
            subW = tools3000::core::trW(L"停止 Tab 自动连填", L"Stop Tab auto-fill");
        } else if (hasPending) {
            subW = tools3000::core::trW(L"Tab 连续自动填表 (Esc 停止)", L"Auto-fill fields with Tab (Esc stops)");
        } else {
            subW = tools3000::core::trW(L"队列为空，先按 Ctrl+C 复制内容入队", L"Queue empty — press Ctrl+C to enqueue");
        }
    } else if (m_hoveredButton == ButtonId::Skip) {
        subW = hasPending
            ? tools3000::core::trW(L"跳过当前条目", L"Skip current item")
            : tools3000::core::trW(L"队列为空，先按 Ctrl+C 复制内容入队", L"Queue empty — press Ctrl+C to enqueue");
    } else if (m_hoveredButton == ButtonId::Close) {
        subW = tools3000::core::trW(L"关闭并清空粘贴队列", L"Close and clear queue");
    } else if (snap.autoFilling) {
        subW = tools3000::core::trW(L"正在 Tab 自动连填... 按 Esc 急停", L"Auto-filling with Tab... Esc to stop");
    } else if (snap.recording) {
        subW = tools3000::core::trFmtW(
            L"连续 Ctrl+C 入队 · {0} 粘贴 · 点 REC 停录",
            L"Ctrl+C to enqueue · {0} paste · Click REC to stop",
            {pasteKeyW});
    } else if (cfg.hijackCtrlV) {
        subW = tools3000::core::trFmtW(
            L"Ctrl+V / {0} 顺序粘贴 · Esc 恢复普通粘贴",
            L"Ctrl+V / {0} next · Esc restores normal paste",
            {pasteKeyW});
    } else {
        subW = tools3000::core::trFmtW(
            L"{0} 粘贴下一条 · Ctrl+V 仍可普通粘贴",
            L"{0} paste next · Ctrl+V stays normal",
            {pasteKeyW});
    }

    const float textMidY = (layout.textAreaRect.top + layout.textAreaRect.bottom) * 0.5f + 1.0f * s;
    const D2D1_RECT_F titleRect = D2D1::RectF(
        layout.textAreaRect.left, layout.textAreaRect.top,
        layout.textAreaRect.right, textMidY);
    const D2D1_RECT_F subRect = D2D1::RectF(
        layout.textAreaRect.left, textMidY,
        layout.textAreaRect.right, layout.textAreaRect.bottom);

    m_textBrush->SetColor(titleColor);
    m_renderTarget->DrawTextW(
        titleW.c_str(), static_cast<UINT32>(titleW.size()), m_titleFormat.Get(), titleRect, m_textBrush.Get());
    m_textBrush->SetColor(subColor);
    m_renderTarget->DrawTextW(
        subW.c_str(), static_cast<UINT32>(subW.size()), m_subFormat.Get(), subRect, m_textBrush.Get());

    // 6. 右侧 4 个纯矢量微晶按钮
    for (int i = 0; i < 4; ++i) {
        const auto btnId = static_cast<ButtonId>(i);
        const auto& br = layout.buttonRects[static_cast<size_t>(i)];
        const bool disabled = !isButtonInteractive(snap, btnId);
        const bool hovered = (!disabled && m_hoveredButton == btnId);
        const bool pressed = (!disabled && m_pressedButton == btnId);

        D2D1_COLOR_F bg = btnBgIdle;
        if (btnId == ButtonId::AutoFillTab && snap.autoFilling) {
            bg = hovered ? recColor : scaleAlpha(recColor, 0.85f);
        } else if (btnId == ButtonId::PasteNext && hovered) {
            bg = makeRgbColor(accentRgb, pressed ? 0.95f : 0.86f);
        } else if (btnId == ButtonId::Close && hovered) {
            bg = scaleAlpha(recColor, pressed ? 0.90f : 0.78f);
        } else if (hovered) {
            bg = pressed ? scaleAlpha(btnBgHover, 1.3f) : btnBgHover;
        }

        const float btnR = 8.0f * s;
        m_fillBrush->SetColor(bg);
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(br, btnR, btnR), m_fillBrush.Get());

        D2D1_COLOR_F glyphCol = disabled ? iconMutedColor : iconColor;
        if ((btnId == ButtonId::AutoFillTab && snap.autoFilling) ||
            (btnId == ButtonId::PasteNext && hovered) ||
            (btnId == ButtonId::Close && hovered)) {
            glyphCol = D2D1_COLOR_F{1.0f, 1.0f, 1.0f, 0.98f};
        }
        m_strokeBrush->SetColor(glyphCol);
        drawButtonGlyph(
            m_renderTarget.Get(),
            m_d2dFactory.Get(),
            m_strokeBrush.Get(),
            btnId,
            br,
            s,
            snap.autoFilling);
    }

    const HRESULT hr = m_renderTarget->EndDraw();
    if (FAILED(hr)) {
        discardResources();
        return;
    }

    POINT ptSrc{0, 0};
    SIZE sz{width, height};
    BLENDFUNCTION blend{AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
    HDC screen = GetDC(nullptr);
    if (screen) {
        UpdateLayeredWindow(hwnd, screen, nullptr, &sz, m_memoryDC, &ptSrc, 0, &blend, ULW_ALPHA);
        ReleaseDC(nullptr, screen);
    }
}

void PasteQueueOverlay::dispatchButtonAction(ButtonId btn) {
    ActionCallbacks cbs{};
    tools3000::clipboard::PasteQueueSnapshot snap{};
    {
        std::lock_guard<std::mutex> lock(m_stateMutex);
        cbs = m_callbacks;
        snap = m_snapshot;
    }
    if (!isButtonInteractive(snap, btn)) {
        return;
    }
    switch (btn) {
        case ButtonId::PasteNext:
            if (cbs.onPasteNext) cbs.onPasteNext();
            break;
        case ButtonId::AutoFillTab:
            if (snap.autoFilling) {
                if (cbs.onStopAutoFill) cbs.onStopAutoFill();
            } else {
                if (cbs.onAutoFillTab) cbs.onAutoFillTab();
            }
            break;
        case ButtonId::Skip:
            if (cbs.onSkipNext) cbs.onSkipNext();
            break;
        case ButtonId::Close:
            if (cbs.onClear) cbs.onClear();
            break;
        case ButtonId::Badge:
            if (snap.recording && cbs.onStopRecording) cbs.onStopRecording();
            break;
        default:
            break;
    }
}

LRESULT CALLBACK PasteQueueOverlay::windowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<PasteQueueOverlay*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    try {
        switch (msg) {
            case WM_MOUSEACTIVATE:
                // 绝对无焦点激活红线：点击按钮或拖拽胶囊绝不抢走用户表单输入框光标
                return MA_NOACTIVATE;

            case WM_GETOBJECT:
                return tools3000::core::accessibility::respondToOverlayUiaGetObject(
                    hwnd, wParam, lParam,
                    {L"Tools3000.PasteQueue", L"Tools3000 paste queue status",
                     tools3000::core::accessibility::OverlayUiaRole::Status, true});

            case WM_TIMER:
                if (self && wParam == kPulseTimerId) {
                    self->m_pulsePhase += 0.35f;
                    if (self->m_pulsePhase > 6.2831853f) {
                        self->m_pulsePhase -= 6.2831853f;
                    }
                    if (isCaptureOverlayActiveNow()) {
                        self->hideNow();
                    } else if (self->isVisible()) {
                        self->render();
                    }
                }
                return 0;

            case WM_MOUSEMOVE:
                if (self) {
                    if (!self->m_trackingMouse) {
                        TRACKMOUSEEVENT tme{};
                        tme.cbSize = sizeof(tme);
                        tme.dwFlags = TME_LEAVE;
                        tme.hwndTrack = hwnd;
                        if (TrackMouseEvent(&tme)) {
                            self->m_trackingMouse = true;
                        }
                    }
                    if (self->m_dragging) {
                        if ((GetAsyncKeyState(VK_LBUTTON) & 0x8000) == 0) {
                            self->m_dragging = false;
                            if (GetCapture() == hwnd) {
                                ReleaseCapture();
                            }
                            self->updatePlacement();
                            self->render();
                            return 0;
                        }
                        POINT cur{};
                        GetCursorPos(&cur);
                        const int nx = self->m_dragStartWin.x + (cur.x - self->m_dragStartCursor.x);
                        const int ny = self->m_dragStartWin.y + (cur.y - self->m_dragStartCursor.y);
                        self->m_hasCustomPos = true;
                        self->m_customPos = POINT{nx, ny};
                        SetWindowPos(hwnd, HWND_TOPMOST, nx, ny, 0, 0,
                                     SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                        return 0;
                    }
                    const float x = static_cast<float>(GET_X_LPARAM(lParam));
                    const float y = static_cast<float>(GET_Y_LPARAM(lParam));
                    const float tol = (self->m_pressedButton != ButtonId::None) ? (4.0f * self->m_dpiScale) : 0.0f;
                    const ButtonId hit = hitTestButton(self->m_lastLayout, x, y, tol);
                    if (hit != self->m_hoveredButton) {
                        self->m_hoveredButton = hit;
                        self->render();
                    }
                }
                return 0;

            case WM_MOUSELEAVE:
                if (self) {
                    self->m_trackingMouse = false;
                    if (!self->m_dragging && self->m_pressedButton == ButtonId::None &&
                        self->m_hoveredButton != ButtonId::None) {
                        self->m_hoveredButton = ButtonId::None;
                        self->render();
                    }
                }
                return 0;

            case WM_SETCURSOR:
                if (self) {
                    if (self->m_dragging) {
                        SetCursor(tools3000::core::DragCursorUtils::getGrabCursor(true, self->m_dpiScale));
                        return TRUE;
                    }
                    tools3000::clipboard::PasteQueueSnapshot snap{};
                    {
                        std::lock_guard<std::mutex> lock(self->m_stateMutex);
                        snap = self->m_snapshot;
                    }
                    ButtonId hov = self->m_hoveredButton;
                    POINT pt{};
                    if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                        hov = hitTestButton(
                            self->m_lastLayout,
                            static_cast<float>(pt.x),
                            static_cast<float>(pt.y));
                    }
                    if (isButtonInteractive(snap, hov)) {
                        SetCursor(LoadCursorW(nullptr, IDC_HAND));
                    } else if (hov != ButtonId::None && hov != ButtonId::Badge) {
                        SetCursor(LoadCursorW(nullptr, IDC_ARROW));
                    } else {
                        SetCursor(tools3000::core::DragCursorUtils::getGrabCursor(false, self->m_dpiScale));
                    }
                    return TRUE;
                }
                break;

            case WM_LBUTTONDOWN:
                if (self) {
                    const float x = static_cast<float>(GET_X_LPARAM(lParam));
                    const float y = static_cast<float>(GET_Y_LPARAM(lParam));
                    const ButtonId hit = hitTestButton(self->m_lastLayout, x, y);
                    tools3000::clipboard::PasteQueueSnapshot snap{};
                    {
                        std::lock_guard<std::mutex> lock(self->m_stateMutex);
                        snap = self->m_snapshot;
                    }
                    if (isButtonInteractive(snap, hit)) {
                        self->m_pressedButton = hit;
                        self->m_hoveredButton = hit;
                        SetCapture(hwnd);
                        self->render();
                    } else if (hit == ButtonId::None || hit == ButtonId::Badge) {
                        self->m_dragging = true;
                        SetCursor(tools3000::core::DragCursorUtils::getGrabCursor(true, self->m_dpiScale));
                        GetCursorPos(&self->m_dragStartCursor);
                        RECT wr{};
                        GetWindowRect(hwnd, &wr);
                        self->m_dragStartWin = POINT{wr.left, wr.top};
                        SetCapture(hwnd);
                        // 针对 WS_EX_NOACTIVATE 非前景窗口的原生可靠拖拽泵：
                        // 避免后台窗口 SetCapture 在快速移出 56px 胶囊外时丢失 WM_MOUSEMOVE/WM_LBUTTONUP，
                        // 同时 100% 保持零焦点抢夺（目标编辑器光标稳固不动）。
                        MSG dragMsg{};
                        while (self->m_dragging && IsWindow(hwnd)) {
                            if ((GetAsyncKeyState(VK_LBUTTON) & 0x8000) == 0) {
                                break;
                            }
                            SetCursor(tools3000::core::DragCursorUtils::getGrabCursor(true, self->m_dpiScale));
                            while (PeekMessageW(&dragMsg, nullptr, 0, 0, PM_REMOVE)) {
                                if (dragMsg.message == WM_QUIT) {
                                    PostQuitMessage(static_cast<int>(dragMsg.wParam));
                                    self->m_dragging = false;
                                    break;
                                }
                                if (dragMsg.message == WM_LBUTTONUP ||
                                    (dragMsg.message == WM_KEYDOWN && dragMsg.wParam == VK_ESCAPE)) {
                                    self->m_dragging = false;
                                    break;
                                }
                                TranslateMessage(&dragMsg);
                                DispatchMessageW(&dragMsg);
                            }
                            if (!self->m_dragging || !IsWindow(hwnd)) {
                                break;
                            }
                            POINT cur{};
                            if (GetCursorPos(&cur)) {
                                const int nx = self->m_dragStartWin.x + (cur.x - self->m_dragStartCursor.x);
                                const int ny = self->m_dragStartWin.y + (cur.y - self->m_dragStartCursor.y);
                                if (!self->m_hasCustomPos || nx != self->m_customPos.x || ny != self->m_customPos.y) {
                                    self->m_hasCustomPos = true;
                                    self->m_customPos = POINT{nx, ny};
                                    SetWindowPos(hwnd, HWND_TOPMOST, nx, ny, 0, 0,
                                                 SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                                }
                            }
                            MsgWaitForMultipleObjects(0, nullptr, FALSE, 8, QS_ALLINPUT);
                        }
                        const bool finishedDrag = self->m_dragging;
                        self->m_dragging = false;
                        if (GetCapture() == hwnd) {
                            ReleaseCapture();
                        }
                        if (IsWindow(hwnd)) {
                            if (finishedDrag || self->m_hasCustomPos) {
                                self->updatePlacement();
                            }
                            self->render();
                        }
                    }
                }
                return 0;

            case WM_LBUTTONUP:
                if (self) {
                    // 关键时序红线：必须先快照 pressed/wasDragging 再调用 ReleaseCapture()，
                    // 因为 ReleaseCapture() 返回前会同步派发 WM_CAPTURECHANGED 清空成员状态！
                    const bool wasDragging = self->m_dragging;
                    const ButtonId pressed = self->m_pressedButton;
                    self->m_dragging = false;
                    self->m_pressedButton = ButtonId::None;
                    if (GetCapture() == hwnd) {
                        ReleaseCapture();
                    }
                    if (wasDragging) {
                        self->updatePlacement();
                        self->render();
                        return 0;
                    }
                    const float x = static_cast<float>(GET_X_LPARAM(lParam));
                    const float y = static_cast<float>(GET_Y_LPARAM(lParam));
                    ButtonId releasedOn = hitTestButton(self->m_lastLayout, x, y, 0.0f);
                    if (releasedOn != pressed && pressed != ButtonId::None) {
                        const float releaseTol = 4.0f * self->m_dpiScale;
                        if (hitTestButton(self->m_lastLayout, x, y, releaseTol) == pressed) {
                            releasedOn = pressed;
                        }
                    }
                    self->m_hoveredButton = hitTestButton(self->m_lastLayout, x, y, 0.0f);
                    self->render();
                    if (pressed != ButtonId::None && pressed == releasedOn) {
                        self->dispatchButtonAction(pressed);
                    }
                }
                return 0;

            case WM_CAPTURECHANGED:
                if (self) {
                    self->m_dragging = false;
                    if (self->m_pressedButton != ButtonId::None) {
                        self->m_pressedButton = ButtonId::None;
                        self->render();
                    }
                }
                return 0;

            case WM_DPICHANGED:
            case WM_DISPLAYCHANGE:
                if (self && self->isVisible()) {
                    self->updatePlacement();
                    self->render();
                }
                return 0;

            case WM_DESTROY:
                tools3000::core::accessibility::disconnectOverlayUiaProvider(hwnd);
                KillTimer(hwnd, kPulseTimerId);
                return 0;
        }
    } catch (const std::exception& e) {
        LOG_ERROR("PasteQueueOverlay: wndproc exception: {}", e.what());
    } catch (...) {
        LOG_ERROR("PasteQueueOverlay: unknown wndproc exception");
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

}  // namespace tools3000::ui
