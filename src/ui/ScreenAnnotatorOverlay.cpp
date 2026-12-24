// ─────────────────────────────────────────────────────────────────────────────
// ScreenAnnotatorOverlay.cpp — 世界级多显示器屏幕实时画图 / 标注子系统实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/ScreenAnnotatorOverlay.h"
#include "core/utils/SharedGpuContext.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/SpotlightOverlay.h"
#include "ui/KeyboardPipeline.h"

#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/mouse/MouseViewportManager.h"
#include "core/stats/StatsManager.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"

#include <dwmapi.h>
#include <imm.h>
#include <windowsx.h>

#include <algorithm>
#include <cmath>

#pragma comment(lib, "d3d11.lib")
#pragma comment(lib, "d2d1.lib")
#pragma comment(lib, "dcomp.lib")
#pragma comment(lib, "dwrite.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "dwmapi.lib")
#pragma comment(lib, "imm32.lib")

namespace tools3000::ui {

namespace {

constexpr ULONG_PTR kPenTouchExtraInfoMask = 0xFFFFFF00ULL;
constexpr ULONG_PTR kPenTouchExtraInfoSignature = 0xFF515700ULL;

inline bool isSynthesizedPointerMouseEvent() noexcept {
    return (static_cast<ULONG_PTR>(GetMessageExtraInfo()) & kPenTouchExtraInfoMask) == kPenTouchExtraInfoSignature;
}

inline D2D1_RECT_F toD2dRect(const AnnotatorRectF& r) noexcept { return D2D1::RectF(r.left, r.top, r.right, r.bottom); }
inline D2D1_COLOR_F toD2dColor(const AnnotatorColorF& c) noexcept { return D2D1::ColorF(c.r, c.g, c.b, c.a); }
inline D2D1_COLOR_F makeD2dColor(uint8_t r, uint8_t g, uint8_t b, float a = 1.0f) noexcept {
    return D2D1::ColorF(static_cast<float>(r) / 255.0f, static_cast<float>(g) / 255.0f,
                        static_cast<float>(b) / 255.0f, std::clamp(a, 0.0f, 1.0f));
}
inline bool isShiftDownNow() noexcept { return (GetKeyState(VK_SHIFT) & 0x8000) != 0; }
inline bool isCtrlDownNow() noexcept { return (GetKeyState(VK_CONTROL) & 0x8000) != 0; }

Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> createVerticalGradientBrush(
    ID2D1RenderTarget* rt, float topY, float bottomY, const D2D1_COLOR_F& topC, const D2D1_COLOR_F& botC) {
    Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> brush;
    if (!rt) return brush;
    const D2D1_GRADIENT_STOP stops[2] = {{0.0f, topC}, {1.0f, botC}};
    Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> coll;
    if (SUCCEEDED(rt->CreateGradientStopCollection(stops, 2, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP, coll.GetAddressOf())) && coll) {
        (void)rt->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(D2D1::Point2F(0.0f, topY), D2D1::Point2F(0.0f, bottomY)),
            coll.Get(), brush.GetAddressOf());
    }
    return brush;
}

void configureOverlayWindowChrome(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return;
    SetPropW(hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    const DWM_WINDOW_CORNER_PREFERENCE noCorners = DWMWCP_DONOTROUND;
    (void)DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &noCorners, sizeof(noCorners));
    const BOOL disableTransitions = TRUE;
    (void)DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &disableTransitions, sizeof(disableTransitions));
    // 严禁 WDA_EXCLUDEFROMCAPTURE：保障 Tools3000 截图、Studio 录屏与会议共享 100% 捕获画板标注
    (void)tools3000::core::WinUtils::allowWindowCapture(hwnd);
}

bool createPremultipliedDibSection(int width, int height, HDC& outDc, HBITMAP& outBmp, HBITMAP& outOldBmp) noexcept {
    if (width <= 0 || height <= 0) return false;
    HDC screenDc = GetDC(nullptr);
    if (!screenDc) return false;
    HDC memDc = CreateCompatibleDC(screenDc);
    ReleaseDC(nullptr, screenDc);
    if (!memDc) return false;

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HBITMAP bmp = CreateDIBSection(memDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!bmp) {
        DeleteDC(memDc);
        return false;
    }
    outOldBmp = static_cast<HBITMAP>(SelectObject(memDc, bmp));
    outDc = memDc;
    outBmp = bmp;
    return true;
}

void destroyDibSection(HDC& dc, HBITMAP& bmp, HBITMAP& oldBmp) noexcept {
    if (dc) {
        if (oldBmp) { SelectObject(dc, oldBmp); oldBmp = nullptr; }
        if (bmp) { DeleteObject(bmp); bmp = nullptr; }
        DeleteDC(dc);
        dc = nullptr;
    } else if (bmp) {
        DeleteObject(bmp);
        bmp = nullptr;
    }
}

void presentLayeredDc(HWND hwnd, HDC srcDc, int dstX, int dstY, int w, int h) noexcept {
    POINT ptSrc{0, 0};
    POINT ptDst{dstX, dstY};
    SIZE sz{w, h};
    BLENDFUNCTION blend{AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
    UpdateLayeredWindow(hwnd, nullptr, &ptDst, &sz, srcDc, &ptSrc, 0, &blend, ULW_ALPHA);
}

void drawFilledPolygon(ID2D1RenderTarget* rt, ID2D1Factory* factory, ID2D1Brush* brush,
                       const D2D1_POINT_2F* pts, size_t count) {
    if (!rt || !factory || !brush || !pts || count < 3) return;
    Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
    if (FAILED(factory->CreatePathGeometry(geo.GetAddressOf())) || !geo) return;
    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
    if (FAILED(geo->Open(sink.GetAddressOf())) || !sink) return;
    sink->BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
    for (size_t i = 1; i < count; ++i) sink->AddLine(pts[i]);
    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
    if (SUCCEEDED(sink->Close())) rt->FillGeometry(geo.Get(), brush);
}

void drawPolylineSegments(ID2D1RenderTarget* rt, ID2D1Brush* brush, ID2D1StrokeStyle* style,
                          float sw, const D2D1_POINT_2F* pts, size_t count, bool closed = false) {
    if (!rt || !brush || !pts || count < 2) return;
    for (size_t i = 1; i < count; ++i) rt->DrawLine(pts[i - 1], pts[i], brush, sw, style);
    if (closed && count > 2) rt->DrawLine(pts[count - 1], pts[0], brush, sw, style);
}

POINT clampOriginToVirtualDesktop(int x, int y, int winW, int winH) noexcept {
    const RECT virt = tools3000::core::MouseViewportManager::getVirtualDesktopBounds();
    const int maxX = (std::max)(static_cast<int>(virt.left), static_cast<int>(virt.right) - winW);
    const int maxY = (std::max)(static_cast<int>(virt.top), static_cast<int>(virt.bottom) - winH);
    return POINT{std::clamp(x, static_cast<int>(virt.left), maxX),
                 std::clamp(y, static_cast<int>(virt.top), maxY)};
}

}  // namespace

// ─────────────────────────────────────────────────────────────────────────────
// 单例与生命周期
// ─────────────────────────────────────────────────────────────────────────────

ScreenAnnotatorOverlay& ScreenAnnotatorOverlay::instance() {
    static ScreenAnnotatorOverlay inst;
    return inst;
}

ScreenAnnotatorOverlay::~ScreenAnnotatorOverlay() { shutdown(); }

void ScreenAnnotatorOverlay::ensurePointerApiLoaded() noexcept {
    if (m_pointerApiLoaded) return;
    m_pointerApiLoaded = true;
    if (HMODULE user32 = GetModuleHandleW(L"user32.dll")) {
        m_getPointerType = reinterpret_cast<GetPointerTypeFn>(GetProcAddress(user32, "GetPointerType"));
        m_getPointerPenInfo = reinterpret_cast<GetPointerPenInfoFn>(GetProcAddress(user32, "GetPointerPenInfo"));
    }
}

bool ScreenAnnotatorOverlay::initialize(HINSTANCE hInstance) {
    if (m_initialized) return true;
    m_hInstance = hInstance ? hInstance : GetModuleHandleW(nullptr);
    m_uiThreadId = GetCurrentThreadId();
    loadSettingsFromConfig();

    if (!m_classesRegistered) {
        WNDCLASSEXW wc{sizeof(WNDCLASSEXW)};
        wc.style = CS_DBLCLKS;
        wc.hInstance = m_hInstance;
        wc.lpfnWndProc = &ScreenAnnotatorOverlay::canvasWndProc;
        wc.hCursor = LoadCursorW(nullptr, IDC_CROSS);
        wc.lpszClassName = kCanvasWindowClass;
        RegisterClassExW(&wc);

        wc.style = 0;
        wc.lpfnWndProc = &ScreenAnnotatorOverlay::toolbarWndProc;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kToolbarWindowClass;
        RegisterClassExW(&wc);
        m_classesRegistered = true;
    }

    m_initialized = true;
    LOG_INFO_L("屏幕实时画图子系统初始化完成（零空闲占用惰性表面模式）",
               "ScreenAnnotatorOverlay initialized (zero-idle lazy surface mode)");
    return true;
}

void ScreenAnnotatorOverlay::shutdown() {
    if (!m_initialized && !m_canvasHwnd && !m_toolbarHwnd && !m_helperOwnerHwnd) return;
    deactivateAndReleaseResources(/*resetDocument=*/true);

    if (m_toolbarHwnd && IsWindow(m_toolbarHwnd)) DestroyWindow(m_toolbarHwnd);
    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) DestroyWindow(m_canvasHwnd);
    if (m_helperOwnerHwnd && IsWindow(m_helperOwnerHwnd)) DestroyWindow(m_helperOwnerHwnd);
    m_toolbarHwnd = nullptr;
    m_canvasHwnd = nullptr;
    m_helperOwnerHwnd = nullptr;
    m_initialized = false;

    tools3000::core::WinUtils::trimWorkingSet();
    LOG_INFO_L("屏幕实时画图子系统已注销并释放全部渲染表面",
               "ScreenAnnotatorOverlay shut down and released all rendering surfaces");
}

void ScreenAnnotatorOverlay::dispatchToUiThread(std::function<void()> task) {
    if (!task) return;
    if (m_uiThreadId == 0 || GetCurrentThreadId() == m_uiThreadId) { task(); return; }
    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (dispatcher.isInitialized()) { dispatcher.post(std::move(task)); return; }
    task();
}

// ─────────────────────────────────────────────────────────────────────────────
// 配置持久化与状态契约
// ─────────────────────────────────────────────────────────────────────────────

void ScreenAnnotatorOverlay::loadSettingsFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    ScreenAnnotatorSettings raw{};
    raw.enabled = cfg.get<bool>("/screenAnnotator/enabled", true);
    raw.defaultTool = cfg.get<std::string>("/screenAnnotator/defaultTool", "pen");
    raw.defaultColor = cfg.get<std::string>("/screenAnnotator/defaultColor", "#EF4444");
    raw.defaultStrokeWidth = static_cast<float>(cfg.get<double>("/screenAnnotator/defaultStrokeWidth", kAnnotatorDefaultStrokeWidth));
    raw.defaultFontSize = static_cast<float>(cfg.get<double>("/screenAnnotator/defaultFontSize", kAnnotatorDefaultFontSize));
    raw.highlighterOpacity = static_cast<float>(cfg.get<double>("/screenAnnotator/highlighterOpacity", kAnnotatorDefaultHighlighterOpacity));
    raw.exitBehavior = cfg.get<std::string>("/screenAnnotator/exitBehavior", "clear");
    raw.enablePenPressure = cfg.get<bool>("/screenAnnotator/enablePenPressure", true);
    raw.showToolbar = cfg.get<bool>("/screenAnnotator/showToolbar", true);

    const ScreenAnnotatorSettings norm = normalizeScreenAnnotatorSettings(raw);
    std::lock_guard lock(m_stateMutex);
    m_settings = norm;
    m_activeTool = annotatorToolFromString(norm.defaultTool);
    m_activeColorHex = norm.defaultColor;
    m_activeStrokeWidth = norm.defaultStrokeWidth;
    m_activeFontSize = norm.defaultFontSize;
}

void ScreenAnnotatorOverlay::persistSettingsLocked(const ScreenAnnotatorSettings& s) {
    tools3000::core::ConfigManager::instance().mergePatch(
        {{"screenAnnotator", screenAnnotatorSettingsToJson(s)}}, kScreenAnnotatorConfigPrefix);
}

void ScreenAnnotatorOverlay::updateSettings(const ScreenAnnotatorSettings& settings) {
    const ScreenAnnotatorSettings norm = normalizeScreenAnnotatorSettings(settings);
    {
        std::lock_guard lock(m_stateMutex);
        m_settings = norm;
        if (mode() == AnnotatorMode::Inactive) {
            m_activeTool = annotatorToolFromString(norm.defaultTool);
            m_activeColorHex = norm.defaultColor;
            m_activeStrokeWidth = norm.defaultStrokeWidth;
            m_activeFontSize = norm.defaultFontSize;
        }
        persistSettingsLocked(norm);
    }

    dispatchToUiThread([this, norm]() {
        if (!norm.enabled && isActive()) {
            deactivateAndReleaseResources(/*resetDocument=*/true);
            broadcastStateChanged();
            return;
        }
        if (isActive()) {
            if (m_toolbarHwnd && IsWindow(m_toolbarHwnd)) {
                if (norm.showToolbar) {
                    updateToolbarPlacement(/*resetToDefaultIfUnset=*/true);
                    renderToolbar();
                    ShowWindow(m_toolbarHwnd, SW_SHOWNOACTIVATE);
                    SetWindowPos(m_toolbarHwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                } else {
                    ShowWindow(m_toolbarHwnd, SW_HIDE);
                }
            }
            renderCanvas();
        }
        broadcastStateChanged();
    });
}

void ScreenAnnotatorOverlay::updateSettingsFromJson(const nlohmann::json& patch) {
    ScreenAnnotatorSettings merged;
    { std::lock_guard lock(m_stateMutex); merged = applyScreenAnnotatorSettingsPatch(m_settings, patch); }
    updateSettings(merged);
}

ScreenAnnotatorSettings ScreenAnnotatorOverlay::getSettings() const {
    std::lock_guard lock(m_stateMutex);
    return m_settings;
}

void ScreenAnnotatorOverlay::resetDefaults() { updateSettings(ScreenAnnotatorSettings{}); }

void ScreenAnnotatorOverlay::reloadFromConfig() {
    loadSettingsFromConfig();
    const bool enabled = getSettings().enabled;
    dispatchToUiThread([this, enabled]() {
        if (!enabled && isActive()) {
            deactivateAndReleaseResources(/*resetDocument=*/true);
        }
        broadcastStateChanged();
    });
}

size_t ScreenAnnotatorOverlay::strokeCount() const noexcept {
    std::lock_guard lock(m_stateMutex);
    return m_document.strokeCount();
}

nlohmann::json ScreenAnnotatorOverlay::getStateJson() const {
    std::lock_guard lock(m_stateMutex);
    nlohmann::json j = screenAnnotatorSettingsToJson(m_settings);
    const AnnotatorMode cur = mode();
    j["mode"] = (cur == AnnotatorMode::Drawing) ? "drawing" : (cur == AnnotatorMode::Passthrough ? "passthrough" : "inactive");
    j["active"] = (cur != AnnotatorMode::Inactive);
    j["passthrough"] = (cur == AnnotatorMode::Passthrough);
    j["strokeCount"] = m_document.strokeCount();
    j["canUndo"] = m_document.canUndo();
    j["canRedo"] = m_document.canRedo();
    j["currentTool"] = annotatorToolToString(m_activeTool);
    j["currentColor"] = m_activeColorHex;
    j["currentStrokeWidth"] = m_activeStrokeWidth;
    j["currentFontSize"] = m_activeFontSize;
    j["editingText"] = m_isEditingText;
    return j;
}

void ScreenAnnotatorOverlay::broadcastStateChanged() noexcept {
    try { tools3000::core::MessageBridge::instance().pushEvent("screenAnnotator:stateChanged", getStateJson()); }
    catch (...) {}
}

// ─────────────────────────────────────────────────────────────────────────────
// 公开交互动作与状态流转
// ─────────────────────────────────────────────────────────────────────────────

void ScreenAnnotatorOverlay::toggle() { dispatchToUiThread([this]() { toggleOnUiThread(); }); }
void ScreenAnnotatorOverlay::enterDrawing() { dispatchToUiThread([this]() { enterDrawingOnUiThread(); }); }
void ScreenAnnotatorOverlay::togglePassthrough() { dispatchToUiThread([this]() { togglePassthroughOnUiThread(); }); }
void ScreenAnnotatorOverlay::clearAll() { dispatchToUiThread([this]() { clearAllOnUiThread(); }); }
void ScreenAnnotatorOverlay::exitAndClear() {
    dispatchToUiThread([this]() { deactivateAndReleaseResources(true); broadcastStateChanged(); });
}

void ScreenAnnotatorOverlay::toggleOnUiThread() {
    ScreenAnnotatorSettings cfg;
    bool hasStrokes = false;
    { std::lock_guard lock(m_stateMutex); cfg = m_settings; hasStrokes = !m_document.empty(); }
    const AnnotatorMode cur = mode();
    if (cur == AnnotatorMode::Inactive && !cfg.enabled) {
        LOG_DEBUG_L("屏幕实时画图功能当前处于停用状态，忽略切换请求",
                    "ScreenAnnotatorOverlay is disabled, ignoring toggle request");
        return;
    }
    const auto decision = resolveAnnotatorToggleTransition(cur, cfg.exitBehavior, hasStrokes);
    if (decision.nextMode == AnnotatorMode::Drawing) {
        enterDrawingOnUiThread();
    } else if (decision.nextMode == AnnotatorMode::Passthrough && cur == AnnotatorMode::Drawing) {
        togglePassthroughOnUiThread();
    } else {
        deactivateAndReleaseResources(decision.shouldClearDocument);
        broadcastStateChanged();
    }
}

void ScreenAnnotatorOverlay::enterDrawingOnUiThread() {
    if (!m_initialized) initialize(m_hInstance);
    ScreenAnnotatorSettings cfg;
    const bool wasInactive = (mode() == AnnotatorMode::Inactive);
    {
        std::lock_guard lock(m_stateMutex);
        cfg = m_settings;
        if (!cfg.enabled) return;
        if (wasInactive) {
            m_zoomWasActiveBeforeAnnotator = CinemaZoomEngine::instance().isActive();
            m_activeTool = annotatorToolFromString(cfg.defaultTool);
            m_activeColorHex = cfg.defaultColor;
            m_activeStrokeWidth = cfg.defaultStrokeWidth;
            m_activeFontSize = cfg.defaultFontSize;
        }
    }
    if (!ensureWindowsCreated()) {
        LOG_ERROR_L("屏幕实时画图双窗体创建失败", "ScreenAnnotatorOverlay failed to create canvas or toolbar window");
        return;
    }
    syncCanvasViewportToVirtualDesktop();
    if (!ensureCanvasSurface()) {
        LOG_ERROR_L("屏幕实时画图渲染表面初始化失败", "ScreenAnnotatorOverlay failed to initialize canvas rendering surface");
        return;
    }

    if (const HWND fg = GetForegroundWindow();
        fg && IsWindow(fg) && fg != m_canvasHwnd && fg != m_toolbarHwnd && fg != m_helperOwnerHwnd) {
        m_prevForegroundHwnd = fg;
    }

    m_isDrawingStroke = false;
    m_isErasingDrag = false;
    m_isEditingText = false;
    m_isSelectingTextDrag = false;
    m_isDraggingTextItem = false;
    m_editingExistingTextId.reset();
    m_textBuffer.clear();
    m_imeCompStr.clear();
    m_activePointerId = 0;
    m_hoveredEraseStrokeId.reset();
    m_hoveredTextStrokeId.reset();
    m_lastCanvasRenderTickMs = 0;
    m_canvasRenderPending = false;
    m_mode.store(static_cast<uint8_t>(AnnotatorMode::Drawing), std::memory_order_release);
    tools3000::core::KeyboardHook::instance().setScreenAnnotatorDrawing(true);

    applyCanvasPassthroughStyle(/*passthrough=*/false);
    ShowWindow(m_canvasHwnd, SW_SHOW);
    SetWindowPos(m_canvasHwnd, HWND_TOPMOST, m_canvasRect.x, m_canvasRect.y,
                 m_canvasRect.width, m_canvasRect.height, SWP_SHOWWINDOW);
    if (CinemaZoomEngine::instance().isVirtualCursorSyncActive()) {
        SpotlightOverlay::instance().raiseZOrderForDraw();
    }
    SetForegroundWindow(m_canvasHwnd);
    SetFocus(m_canvasHwnd);
    syncTextImeState(/*force=*/true);

    POINT curPt{};
    if (GetCursorPos(&curPt)) {
        m_hasCursorPos = true;
        m_cursorCanvasPt = AnnotatorPoint{
            static_cast<float>(curPt.x - m_canvasRect.x),
            static_cast<float>(curPt.y - m_canvasRect.y), 0.5f};
    }

    requestCanvasRender(/*immediate=*/true);
    if (cfg.showToolbar && m_toolbarHwnd && IsWindow(m_toolbarHwnd)) {
        updateToolbarPlacement(/*resetToDefaultIfUnset=*/wasInactive);
        renderToolbar();
        ShowWindow(m_toolbarHwnd, SW_SHOWNOACTIVATE);
        ensureToolbarOnTopOfCanvas();
    }

    if (wasInactive) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_draw");
    }
    broadcastStateChanged();
    LOG_INFO_L("进入屏幕实时画图绘画态 ({}x{}, 硬件加速={})",
               "Entered ScreenAnnotatorOverlay drawing mode ({}x{}, hardware={})",
               m_canvasRect.width, m_canvasRect.height, m_usingHardwareCanvas);
}

void ScreenAnnotatorOverlay::togglePassthroughOnUiThread() {
    const AnnotatorMode cur = mode();
    if (cur == AnnotatorMode::Inactive) return;
    if (cur == AnnotatorMode::Passthrough) { enterDrawingOnUiThread(); return; }

    if (m_isEditingText) commitActiveTextEdit(/*commit=*/true);
    if (m_isDrawingStroke || m_isErasingDrag) endInputStroke(/*commit=*/false);
    m_isDraggingTextItem = false;
    m_hasCursorPos = false;
    m_hoveredEraseStrokeId.reset();
    m_hoveredTextStrokeId.reset();
    m_mode.store(static_cast<uint8_t>(AnnotatorMode::Passthrough), std::memory_order_release);
    tools3000::core::KeyboardHook::instance().setScreenAnnotatorDrawing(false);

    applyCanvasPassthroughStyle(/*passthrough=*/true);
    requestCanvasRender(/*immediate=*/true);

    if (m_prevForegroundHwnd && IsWindow(m_prevForegroundHwnd) && IsWindowVisible(m_prevForegroundHwnd)) {
        SetForegroundWindow(m_prevForegroundHwnd);
    }
    if (getSettings().showToolbar && m_toolbarHwnd && IsWindow(m_toolbarHwnd)) {
        renderToolbar();
        ShowWindow(m_toolbarHwnd, SW_SHOWNOACTIVATE);
        ensureToolbarOnTopOfCanvas();
    }

    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
        tools3000::core::UiI18n::trW(
            L"鼠标穿透中 · 点顶部工具栏继续画图，点 × 或双击 Esc 退出",
            L"Click-through active · Click toolbar to draw, × or double-Esc to exit")});

    broadcastStateChanged();
    LOG_INFO_L("屏幕实时画图已切换至鼠标穿透态（标注置顶可见、底层窗口可正常点击）",
               "ScreenAnnotatorOverlay switched to mouse passthrough mode");
}

void ScreenAnnotatorOverlay::clearAllOnUiThread() {
    if (m_isEditingText) commitActiveTextEdit(/*commit=*/true);
    bool changed = false;
    { std::lock_guard lock(m_stateMutex); changed = m_document.clearAll(); }
    m_isDrawingStroke = false;
    m_isErasingDrag = false;
    m_isDraggingTextItem = false;
    m_hoveredEraseStrokeId.reset();
    m_hoveredTextStrokeId.reset();
    if (isActive()) {
        renderCanvas();
        redrawToolbarIfVisible();
    }
    if (changed) {
        broadcastStateChanged();
        LOG_INFO_L("已一键清空屏幕实时画板全部标注笔迹（支持 Ctrl+Z 撤销恢复）",
                   "Cleared all ScreenAnnotatorOverlay strokes (undoable via Ctrl+Z)");
    }
}

void ScreenAnnotatorOverlay::applyCanvasPassthroughStyle(bool passthrough) {
    if (!m_canvasHwnd || !IsWindow(m_canvasHwnd)) return;
    const uint64_t curEx = static_cast<uint64_t>(GetWindowLongPtrW(m_canvasHwnd, GWL_EXSTYLE));
    const uint64_t nextEx = computeCanvasExStyleForPassthrough(curEx, passthrough, m_usingHardwareCanvas);
    SetWindowLongPtrW(m_canvasHwnd, GWL_EXSTYLE, static_cast<LONG_PTR>(nextEx));
    SetWindowPos(m_canvasHwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    ensureToolbarOnTopOfCanvas();
}

void ScreenAnnotatorOverlay::ensureToolbarOnTopOfCanvas() noexcept {
    if (m_toolbarHwnd && IsWindow(m_toolbarHwnd) && IsWindowVisible(m_toolbarHwnd)) {
        SetWindowPos(m_toolbarHwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    if (CinemaZoomEngine::instance().isVirtualCursorSyncActive()) {
        SpotlightOverlay::instance().raiseZOrderForDraw();
    }
}

void ScreenAnnotatorOverlay::deactivateAndReleaseResources(bool resetDocument) {
    // 先清零所有绘制与拖拽状态位再释放鼠标捕获：防止 ReleaseCapture() 同步重入 WM_CAPTURECHANGED 误提交残余笔迹
    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
        KillTimer(m_canvasHwnd, kCanvasRenderTimerId);
        KillTimer(m_canvasHwnd, kTextCaretTimerId);
        KillTimer(m_canvasHwnd, kZoomLaserFadeTimerId);
    }
    CinemaZoomEngine::instance().setFollowCursorPaused(false);
    m_zoomQuickDrawActive.store(false, std::memory_order_release);
    {
        std::lock_guard zLock(m_zoomLaserMutex);
        m_zoomLaserStrokes.clear();
    }
    m_hasZoomLaserContent.store(false, std::memory_order_release);
    const bool shouldDismissZoomOnExit =
        !m_zoomWasActiveBeforeAnnotator && CinemaZoomEngine::instance().isActive();
    m_zoomWasActiveBeforeAnnotator = false;
    m_canvasRenderPending = false;
    m_lastCanvasRenderTickMs = 0;
    m_isDrawingStroke = false;
    m_isErasingDrag = false;
    m_tempPenTailEraser = false;
    m_isEditingText = false;
    m_isSelectingTextDrag = false;
    m_isDraggingTextItem = false;
    m_editingExistingTextId.reset();
    m_editingOriginalText = AnnotatorStroke{};
    m_textBuffer.clear();
    m_imeCompStr.clear();
    m_activePointerId = 0;
    m_draggingToolbar = false;
    m_hasCursorPos = false;
    m_hoveredEraseStrokeId.reset();
    m_hoveredTextStrokeId.reset();
    m_hoveredToolbarItem = ToolbarItemKind::None;
    m_pressedToolbarItem = ToolbarItemKind::None;
    syncTextImeState(/*force=*/true);
    if (GetCapture() == m_canvasHwnd || GetCapture() == m_toolbarHwnd) ReleaseCapture();

    tools3000::core::KeyboardHook::instance().setScreenAnnotatorDrawing(false);
    const bool wasActive = (m_mode.exchange(static_cast<uint8_t>(AnnotatorMode::Inactive),
                                            std::memory_order_acq_rel) != static_cast<uint8_t>(AnnotatorMode::Inactive));
    if (resetDocument) { std::lock_guard lock(m_stateMutex); m_document.resetAll(); }

    if (m_toolbarHwnd && IsWindow(m_toolbarHwnd)) ShowWindow(m_toolbarHwnd, SW_HIDE);
    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) ShowWindow(m_canvasHwnd, SW_HIDE);
    if (wasActive && m_prevForegroundHwnd && IsWindow(m_prevForegroundHwnd) && IsWindowVisible(m_prevForegroundHwnd)) {
        SetForegroundWindow(m_prevForegroundHwnd);
    }
    m_prevForegroundHwnd = nullptr;

    releaseCanvasGraphicsResources();
    releaseToolbarResources();
    m_dwriteFactory.Reset();

    if (wasActive) {
        if (shouldDismissZoomOnExit) {
            CinemaZoomEngine::instance().dismiss(false);
        }
        tools3000::core::WinUtils::trimWorkingSet();
        LOG_INFO_L("屏幕实时画图已退出并释放全部显存表面与物理工作集",
                   "ScreenAnnotatorOverlay exited and released all GPU surfaces and working set");
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 双窗创建与 Direct3D11 / Direct2D1 / DirectComposition 渲染管线
// ─────────────────────────────────────────────────────────────────────────────

HWND ScreenAnnotatorOverlay::createPopupWindow(DWORD exStyle, const wchar_t* className,
                                               int x, int y, int w, int h, HWND ownerHwnd) {
    HWND owner = ownerHwnd ? ownerHwnd : m_helperOwnerHwnd;
    HWND hwnd = CreateWindowExW(exStyle, className, L"", WS_POPUP, x, y, w, h,
                                owner, nullptr, m_hInstance, this);
    if (hwnd) {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
        configureOverlayWindowChrome(hwnd);
    }
    return hwnd;
}

bool ScreenAnnotatorOverlay::ensureWindowsCreated() {
    if (!m_helperOwnerHwnd || !IsWindow(m_helperOwnerHwnd)) {
        m_helperOwnerHwnd = tools3000::core::WinUtils::createOverlayHelperOwner(m_hInstance, kHelperOwnerClass);
    }
    if (!m_canvasHwnd || !IsWindow(m_canvasHwnd)) {
        m_canvasHwnd = createPopupWindow(WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                                         kCanvasWindowClass, 0, 0, 1, 1, m_helperOwnerHwnd);
        if (!m_canvasHwnd) {
            m_canvasHwnd = createPopupWindow(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                                             kCanvasWindowClass, 0, 0, 1, 1, m_helperOwnerHwnd);
        }
        if (!m_canvasHwnd) return false;
        // 交由 WindowImeGuard 动态门控：非文本编辑态关闭 IME 保单键热键 0 吞键，进入文本备注编辑态即时恢复中文输入法
        m_imeGuard.reset();
        m_imeGuard.sync(m_canvasHwnd, false, true);
    }
    if (!m_toolbarHwnd || !IsWindow(m_toolbarHwnd)) {
        // 工具栏以画布窗口为 Win32 Owner：内核级硬性保证 Owned 窗永远位于画布 Z-Order 之上，
        // 无论用户在画布上画多少笔、激活画布多少次，画布都 0% 可能反杀盖住工具栏！
        m_toolbarHwnd = createPopupWindow(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                                          kToolbarWindowClass, 0, 0, 1, 1, m_canvasHwnd);
        if (!m_toolbarHwnd) return false;
        ImmAssociateContext(m_toolbarHwnd, nullptr);
    } else if (GetWindow(m_toolbarHwnd, GW_OWNER) != m_canvasHwnd) {
        SetWindowLongPtrW(m_toolbarHwnd, GWLP_HWNDPARENT, reinterpret_cast<LONG_PTR>(m_canvasHwnd));
    }
    return true;
}

void ScreenAnnotatorOverlay::syncCanvasViewportToVirtualDesktop() {
    const RECT virt = tools3000::core::MouseViewportManager::getVirtualDesktopBounds();
    m_canvasRect = computeFocusAssistSafeCanvasRect(
        static_cast<int>(virt.left), static_cast<int>(virt.top),
        static_cast<int>(virt.right - virt.left), static_cast<int>(virt.bottom - virt.top), m_maxTextureDim);
    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
        SetWindowPos(m_canvasHwnd, HWND_TOPMOST, m_canvasRect.x, m_canvasRect.y,
                     m_canvasRect.width, m_canvasRect.height, SWP_NOACTIVATE);
    }
}

bool ScreenAnnotatorOverlay::ensureStrokeStyles(ID2D1Factory* factory) {
    if (!factory) return false;
    if (!m_roundStrokeStyle) {
        const auto props = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_LINE_JOIN_ROUND, 10.0f);
        (void)factory->CreateStrokeStyle(&props, nullptr, 0, m_roundStrokeStyle.GetAddressOf());
    }
    if (!m_dashedStrokeStyle) {
        const auto props = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_LINE_JOIN_ROUND,
            10.0f, D2D1_DASH_STYLE_CUSTOM, 0.0f);
        const float dashes[2] = {3.0f, 3.0f};
        (void)factory->CreateStrokeStyle(&props, dashes, 2, m_dashedStrokeStyle.GetAddressOf());
    }
    return m_roundStrokeStyle != nullptr;
}

bool ScreenAnnotatorOverlay::bindSwapChainBackBuffer(int width, int height) {
    if (!m_swapChain || !m_d2dContext) return false;
    Microsoft::WRL::ComPtr<IDXGISurface> backBuffer;
    if (FAILED(m_swapChain->GetBuffer(0, IID_PPV_ARGS(backBuffer.GetAddressOf()))) || !backBuffer) return false;
    const auto bmpProps = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED), 96.0f, 96.0f);
    if (FAILED(m_d2dContext->CreateBitmapFromDxgiSurface(backBuffer.Get(), &bmpProps, m_d2dTargetBitmap.GetAddressOf())) ||
        !m_d2dTargetBitmap) {
        return false;
    }
    m_d2dContext->SetTarget(m_d2dTargetBitmap.Get());
    m_canvasSurfaceW = width;
    m_canvasSurfaceH = height;
    return true;
}

bool ScreenAnnotatorOverlay::initHardwareCanvasPipeline(int width, int height) {
    if (!m_canvasHwnd || width <= 0 || height <= 0) return false;
    if ((GetWindowLongPtrW(m_canvasHwnd, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP) == 0) return false;

    const D3D_FEATURE_LEVEL levels[] = {
        D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0};
    D3D_FEATURE_LEVEL createdLevel = D3D_FEATURE_LEVEL_11_0;
    HRESULT hr = D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                                   levels, static_cast<UINT>(std::size(levels)), D3D11_SDK_VERSION,
                                   m_d3dDevice.GetAddressOf(), &createdLevel, nullptr);
    if (FAILED(hr)) {
        hr = D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                               levels, static_cast<UINT>(std::size(levels)), D3D11_SDK_VERSION,
                               m_d3dDevice.GetAddressOf(), &createdLevel, nullptr);
    }
    if (FAILED(hr) || !m_d3dDevice) return false;

    m_maxTextureDim = (createdLevel >= D3D_FEATURE_LEVEL_11_0) ? 16384 : 8192;
    width = (std::min)(width, m_maxTextureDim);
    height = (std::min)(height, m_maxTextureDim);
    m_canvasRect.width = width;
    m_canvasRect.height = height;

    Microsoft::WRL::ComPtr<IDXGIDevice> dxgiDevice;
    Microsoft::WRL::ComPtr<IDXGIAdapter> adapter;
    if (FAILED(m_d3dDevice.As(&dxgiDevice)) || !dxgiDevice ||
        FAILED(dxgiDevice->GetAdapter(adapter.GetAddressOf())) || !adapter ||
        FAILED(adapter->GetParent(IID_PPV_ARGS(m_dxgiFactory2.GetAddressOf()))) || !m_dxgiFactory2) {
        return false;
    }

    const D2D1_FACTORY_OPTIONS opts{};
    if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory1.GetAddressOf())) || !m_d2dFactory1 ||
        FAILED(m_d2dFactory1->CreateDevice(dxgiDevice.Get(), m_d2dDevice.GetAddressOf())) || !m_d2dDevice ||
        FAILED(m_d2dDevice->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, m_d2dContext.GetAddressOf())) || !m_d2dContext) {
        return false;
    }
    m_d2dContext->SetDpi(96.0f, 96.0f);
    m_d2dContext->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

    DXGI_SWAP_CHAIN_DESC1 scDesc{};
    scDesc.Width = static_cast<UINT>(width);
    scDesc.Height = static_cast<UINT>(height);
    scDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    scDesc.SampleDesc.Count = 1;
    scDesc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    scDesc.BufferCount = 2;
    scDesc.Scaling = DXGI_SCALING_STRETCH;
    scDesc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
    scDesc.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;
    hr = m_dxgiFactory2->CreateSwapChainForComposition(m_d3dDevice.Get(), &scDesc, nullptr, m_swapChain.GetAddressOf());
    if (FAILED(hr)) {
        scDesc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
        hr = m_dxgiFactory2->CreateSwapChainForComposition(m_d3dDevice.Get(), &scDesc, nullptr, m_swapChain.GetAddressOf());
    }
    if (FAILED(hr) || !m_swapChain) return false;

    if (FAILED(DCompositionCreateDevice(dxgiDevice.Get(), IID_PPV_ARGS(m_dcompDevice.GetAddressOf()))) || !m_dcompDevice ||
        FAILED(m_dcompDevice->CreateTargetForHwnd(m_canvasHwnd, TRUE, m_dcompTarget.GetAddressOf())) || !m_dcompTarget ||
        FAILED(m_dcompDevice->CreateVisual(m_dcompVisual.GetAddressOf())) || !m_dcompVisual ||
        FAILED(m_dcompVisual->SetContent(m_swapChain.Get())) ||
        FAILED(m_dcompTarget->SetRoot(m_dcompVisual.Get())) ||
        FAILED(m_dcompDevice->Commit())) {
        return false;
    }

    if (!bindSwapChainBackBuffer(width, height)) return false;
    (void)m_d2dContext->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), m_canvasBrush.GetAddressOf());
    (void)ensureStrokeStyles(m_d2dFactory1.Get());
    m_usingHardwareCanvas = true;
    return true;
}

bool ScreenAnnotatorOverlay::resizeHardwareSwapChain(int width, int height) {
    if (!m_swapChain || !m_d2dContext || width <= 0 || height <= 0) return false;
    m_d2dContext->SetTarget(nullptr);
    m_d2dTargetBitmap.Reset();
    if (FAILED(m_swapChain->ResizeBuffers(0, static_cast<UINT>(width), static_cast<UINT>(height), DXGI_FORMAT_UNKNOWN, 0))) {
        return false;
    }
    return bindSwapChainBackBuffer(width, height);
}

bool ScreenAnnotatorOverlay::initFallbackLayeredCanvas(int width, int height) {
    if (!m_canvasHwnd || width <= 0 || height <= 0) return false;
    if ((GetWindowLongPtrW(m_canvasHwnd, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP) != 0) {
        DestroyWindow(m_canvasHwnd);
        m_canvasHwnd = createPopupWindow(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                                         kCanvasWindowClass, m_canvasRect.x, m_canvasRect.y, width, height, m_helperOwnerHwnd);
        if (!m_canvasHwnd) return false;
        m_imeGuard.reset();
        m_imeGuard.sync(m_canvasHwnd, m_isEditingText, true);
        if (m_toolbarHwnd && IsWindow(m_toolbarHwnd)) {
            SetWindowLongPtrW(m_toolbarHwnd, GWLP_HWNDPARENT, reinterpret_cast<LONG_PTR>(m_canvasHwnd));
        }
    }
    if (!m_d2dFactory1) {
        const D2D1_FACTORY_OPTIONS opts{};
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory1.GetAddressOf())) || !m_d2dFactory1) {
            return false;
        }
    }
    if (!m_fallbackCanvasRt) {
        const auto props = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED), 96.0f, 96.0f);
        if (FAILED(m_d2dFactory1->CreateDCRenderTarget(&props, m_fallbackCanvasRt.GetAddressOf())) || !m_fallbackCanvasRt) {
            return false;
        }
        m_fallbackCanvasRt->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    destroyDibSection(m_fallbackCanvasDc, m_fallbackCanvasBmp, m_fallbackCanvasOldBmp);
    if (!createPremultipliedDibSection(width, height, m_fallbackCanvasDc, m_fallbackCanvasBmp, m_fallbackCanvasOldBmp)) {
        return false;
    }
    m_canvasBrush.Reset();
    (void)m_fallbackCanvasRt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), m_canvasBrush.GetAddressOf());
    (void)ensureStrokeStyles(m_d2dFactory1.Get());
    m_canvasSurfaceW = width;
    m_canvasSurfaceH = height;
    m_usingHardwareCanvas = false;
    return true;
}

bool ScreenAnnotatorOverlay::ensureCanvasSurface() {
    const int w = m_canvasRect.width;
    const int h = m_canvasRect.height;
    if (w <= 0 || h <= 0) return false;

    if (m_usingHardwareCanvas && m_d2dContext && m_swapChain && m_d2dTargetBitmap) {
        if (m_canvasSurfaceW == w && m_canvasSurfaceH == h) return true;
        if (resizeHardwareSwapChain(w, h)) return true;
        releaseCanvasGraphicsResources();
    } else if (!m_usingHardwareCanvas && m_fallbackCanvasRt && m_fallbackCanvasDc) {
        if (m_canvasSurfaceW == w && m_canvasSurfaceH == h) return true;
        return initFallbackLayeredCanvas(w, h);
    }
    if (initHardwareCanvasPipeline(w, h)) return true;

    releaseCanvasGraphicsResources();
    LOG_WARN_L("屏幕画板硬件合成表面不可用，自动回退至 Layered DIB Direct2D 兼容管线",
               "ScreenAnnotatorOverlay hardware composition unavailable, falling back to Layered DIB Direct2D");
    return initFallbackLayeredCanvas(w, h);
}

void ScreenAnnotatorOverlay::releaseCanvasGraphicsResources() {
    if (m_d2dContext) m_d2dContext->SetTarget(nullptr);
    m_roundStrokeStyle.Reset();
    m_dashedStrokeStyle.Reset();
    m_canvasBrush.Reset();
    m_d2dTargetBitmap.Reset();
    m_d2dContext.Reset();
    m_d2dDevice.Reset();
    m_dcompVisual.Reset();
    m_dcompTarget.Reset();
    m_dcompDevice.Reset();
    m_swapChain.Reset();
    m_dxgiFactory2.Reset();
    m_d3dDevice.Reset();
    m_fallbackCanvasRt.Reset();
    m_d2dFactory1.Reset();
    destroyDibSection(m_fallbackCanvasDc, m_fallbackCanvasBmp, m_fallbackCanvasOldBmp);
    m_canvasSurfaceW = 0;
    m_canvasSurfaceH = 0;
    m_usingHardwareCanvas = false;
}

// ─────────────────────────────────────────────────────────────────────────────
// 画布矢量图元绘制引擎
// ─────────────────────────────────────────────────────────────────────────────

void ScreenAnnotatorOverlay::renderSingleStroke(ID2D1RenderTarget* rt, ID2D1Factory* factory,
                                                ID2D1SolidColorBrush* brush, const AnnotatorStroke& stroke,
                                                bool highlightForErase) {
    if (!rt || !factory || !brush || stroke.points.empty()) return;
    const bool isHighlighter = (stroke.tool == AnnotatorTool::Highlighter);
    const float effectiveWidth = isHighlighter ? (stroke.strokeWidth * kAnnotatorHighlighterWidthFactor) : stroke.strokeWidth;

    auto drawFreehand = [&](ID2D1SolidColorBrush* activeBrush, float widthDelta) {
        if (stroke.points.size() == 1) {
            const float r = (std::max)(1.0f, (effectiveWidth + widthDelta) * 0.5f);
            rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(stroke.points[0].x, stroke.points[0].y), r, r), activeBrush);
            return;
        }
        const auto segs = buildCatmullRomCubicSegments(stroke.points);
        if (stroke.variableWidth && stroke.tool == AnnotatorTool::Pen) {
            // 数位板压感模式：沿 Catmull-Rom 曲线细分，实现提按笔锋粗细平滑过渡
            for (const auto& seg : segs) {
                constexpr int kSubSteps = 4;
                D2D1_POINT_2F prevPt = D2D1::Point2F(seg.p0.x, seg.p0.y);
                for (int s = 1; s <= kSubSteps; ++s) {
                    const float t = static_cast<float>(s) / static_cast<float>(kSubSteps);
                    const float u = 1.0f - t;
                    const D2D1_POINT_2F curPt = D2D1::Point2F(
                        u * u * u * seg.p0.x + 3.0f * u * u * t * seg.c1.x + 3.0f * u * t * t * seg.c2.x + t * t * t * seg.p1.x,
                        u * u * u * seg.p0.y + 3.0f * u * u * t * seg.c1.y + 3.0f * u * t * t * seg.c2.y + t * t * t * seg.p1.y);
                    const float pInterp = seg.p0.pressure + (seg.p1.pressure - seg.p0.pressure) * t;
                    const float segW = computePressureStrokeWidth(stroke.strokeWidth, pInterp, true) + widthDelta;
                    rt->DrawLine(prevPt, curPt, activeBrush, (std::max)(1.0f, segW), m_roundStrokeStyle.Get());
                    prevPt = curPt;
                }
            }
            return;
        }

        Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
        Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
        if (SUCCEEDED(factory->CreatePathGeometry(geo.GetAddressOf())) && geo &&
            SUCCEEDED(geo->Open(sink.GetAddressOf())) && sink) {
            sink->BeginFigure(D2D1::Point2F(stroke.points[0].x, stroke.points[0].y), D2D1_FIGURE_BEGIN_HOLLOW);
            for (const auto& seg : segs) {
                sink->AddBezier(D2D1::BezierSegment(D2D1::Point2F(seg.c1.x, seg.c1.y),
                                                    D2D1::Point2F(seg.c2.x, seg.c2.y),
                                                    D2D1::Point2F(seg.p1.x, seg.p1.y)));
            }
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            if (SUCCEEDED(sink->Close())) {
                rt->DrawGeometry(geo.Get(), activeBrush, (std::max)(1.0f, effectiveWidth + widthDelta), m_roundStrokeStyle.Get());
                return;
            }
        }
        for (size_t i = 1; i < stroke.points.size(); ++i) {
            rt->DrawLine(D2D1::Point2F(stroke.points[i - 1].x, stroke.points[i - 1].y),
                         D2D1::Point2F(stroke.points[i].x, stroke.points[i].y),
                         activeBrush, (std::max)(1.0f, effectiveWidth + widthDelta), m_roundStrokeStyle.Get());
        }
    };

    auto drawPrimitive = [&](ID2D1SolidColorBrush* activeBrush, float widthDelta) {
        const float sw = (std::max)(1.0f, effectiveWidth + widthDelta);
        switch (stroke.tool) {
            case AnnotatorTool::Pen:
            case AnnotatorTool::Highlighter:
                drawFreehand(activeBrush, widthDelta);
                break;
            case AnnotatorTool::Line:
                if (stroke.points.size() >= 2) {
                    rt->DrawLine(D2D1::Point2F(stroke.points.front().x, stroke.points.front().y),
                                 D2D1::Point2F(stroke.points.back().x, stroke.points.back().y),
                                 activeBrush, sw, m_roundStrokeStyle.Get());
                }
                break;
            case AnnotatorTool::Arrow: {
                if (stroke.points.size() < 2) break;
                const auto geo = computeArrowGeometry(stroke.points.front(), stroke.points.back(), stroke.strokeWidth);
                if (!geo.valid) {
                    rt->DrawLine(D2D1::Point2F(stroke.points.front().x, stroke.points.front().y),
                                 D2D1::Point2F(stroke.points.back().x, stroke.points.back().y),
                                 activeBrush, sw, m_roundStrokeStyle.Get());
                    break;
                }
                rt->DrawLine(D2D1::Point2F(geo.shaftStart.x, geo.shaftStart.y),
                             D2D1::Point2F(geo.shaftEnd.x, geo.shaftEnd.y), activeBrush, sw, m_roundStrokeStyle.Get());
                const D2D1_POINT_2F head[4] = {
                    D2D1::Point2F(geo.tip.x, geo.tip.y), D2D1::Point2F(geo.leftWing.x, geo.leftWing.y),
                    D2D1::Point2F(geo.notch.x, geo.notch.y), D2D1::Point2F(geo.rightWing.x, geo.rightWing.y)};
                drawFilledPolygon(rt, factory, activeBrush, head, 4);
                break;
            }
            case AnnotatorTool::Rect: {
                if (stroke.points.size() < 2) break;
                const float x0 = (std::min)(stroke.points.front().x, stroke.points.back().x);
                const float y0 = (std::min)(stroke.points.front().y, stroke.points.back().y);
                const float x1 = (std::max)(stroke.points.front().x, stroke.points.back().x);
                const float y1 = (std::max)(stroke.points.front().y, stroke.points.back().y);
                const float r = (std::min)(3.0f, stroke.strokeWidth * 0.45f);
                rt->DrawRoundedRectangle(D2D1::RoundedRect(D2D1::RectF(x0, y0, x1, y1), r, r),
                                         activeBrush, sw, m_roundStrokeStyle.Get());
                break;
            }
            case AnnotatorTool::Ellipse: {
                if (stroke.points.size() < 2) break;
                const float cx = (stroke.points.front().x + stroke.points.back().x) * 0.5f;
                const float cy = (stroke.points.front().y + stroke.points.back().y) * 0.5f;
                const float rx = std::fabs(stroke.points.back().x - stroke.points.front().x) * 0.5f;
                const float ry = std::fabs(stroke.points.back().y - stroke.points.front().y) * 0.5f;
                rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), rx, ry), activeBrush, sw, m_roundStrokeStyle.Get());
                break;
            }
            default:
                break;
        }
    };

    if (highlightForErase) {
        brush->SetColor(D2D1::ColorF(1.0f, 0.25f, 0.25f, 0.42f));
        drawPrimitive(brush, 8.0f);
    }
    if (isHighlighter) {
        // 荧光笔走单层透明合成 (PushLayer opacity=color.a)，彻底消除笔迹自交叠脏斑
        Microsoft::WRL::ComPtr<ID2D1Layer> layer;
        if (SUCCEEDED(rt->CreateLayer(layer.GetAddressOf())) && layer) {
            D2D1_LAYER_PARAMETERS params = D2D1::LayerParameters();
            params.opacity = std::clamp(stroke.color.a, 0.05f, 1.0f);
            rt->PushLayer(&params, layer.Get());
            brush->SetColor(D2D1::ColorF(stroke.color.r, stroke.color.g, stroke.color.b, 1.0f));
            drawPrimitive(brush, 0.0f);
            rt->PopLayer();
            return;
        }
    }
    brush->SetColor(toD2dColor(stroke.color));
    drawPrimitive(brush, 0.0f);
}

void ScreenAnnotatorOverlay::renderDrawingCursor(ID2D1RenderTarget* rt, ID2D1SolidColorBrush* brush) {
    if (!rt || !brush || !m_hasCursorPos || mode() != AnnotatorMode::Drawing) return;
    if (m_activeTool == AnnotatorTool::Text && !m_tempPenTailEraser) return;
    const float cx = m_cursorCanvasPt.x;
    const float cy = m_cursorCanvasPt.y;
    if (m_activeTool == AnnotatorTool::Eraser || m_tempPenTailEraser) {
        constexpr float kEraserR = 11.0f;
        brush->SetColor(D2D1::ColorF(1.0f, 0.28f, 0.28f, 0.16f));
        rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), kEraserR, kEraserR), brush);
        brush->SetColor(D2D1::ColorF(1.0f, 0.35f, 0.35f, 0.92f));
        rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), kEraserR, kEraserR), brush, 1.6f, m_dashedStrokeStyle.Get());
        return;
    }
    const float r = (m_activeTool == AnnotatorTool::Highlighter)
        ? (m_activeStrokeWidth * kAnnotatorHighlighterWidthFactor * 0.5f)
        : (std::max)(3.5f, m_activeStrokeWidth * 0.5f);
    brush->SetColor(D2D1::ColorF(0.05f, 0.06f, 0.08f, 0.72f));
    rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r + 1.0f, r + 1.0f), brush, 2.2f);
    brush->SetColor(toD2dColor(resolveAnnotatorColor(m_activeColorHex, 0.95f)));
    rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), brush, 1.5f);
}

void ScreenAnnotatorOverlay::renderCanvasContent(ID2D1RenderTarget* rt, ID2D1Factory* factory, float, float) {
    if (!rt || !factory || !m_canvasBrush) return;
    const bool needHitFloor = (!m_usingHardwareCanvas && mode() == AnnotatorMode::Drawing);
    rt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, needHitFloor ? (1.0f / 255.0f) : 0.0f));

    std::vector<AnnotatorStroke> strokesCopy;
    { std::lock_guard lock(m_stateMutex); strokesCopy = m_document.strokes(); }
    for (const auto& stroke : strokesCopy) {
        if (m_isEditingText && m_editingExistingTextId.has_value() && *m_editingExistingTextId == stroke.id) {
            continue;
        }
        const bool hl = m_hoveredEraseStrokeId.has_value() && (*m_hoveredEraseStrokeId == stroke.id);
        if (stroke.tool == AnnotatorTool::Text) {
            const bool hoverText = !m_isEditingText && m_hoveredTextStrokeId.has_value() &&
                                   (*m_hoveredTextStrokeId == stroke.id);
            renderTextStroke(rt, factory, m_canvasBrush.Get(), stroke, hl, hoverText);
        } else {
            renderSingleStroke(rt, factory, m_canvasBrush.Get(), stroke, hl);
        }
    }
    if (m_isDrawingStroke && !m_activeStroke.points.empty()) {
        renderSingleStroke(rt, factory, m_canvasBrush.Get(), m_activeStroke, false);
    }
    if (m_isEditingText) {
        renderActiveTextEditor(rt, factory, m_canvasBrush.Get());
    }
    renderZoomLaserStrokes(rt, factory, m_canvasBrush.Get());
    renderDrawingCursor(rt, m_canvasBrush.Get());
}

void ScreenAnnotatorOverlay::requestCanvasRender(bool immediate) {
    if ((!isActive() && !hasActiveZoomLaserStrokes()) || !m_canvasHwnd || !IsWindow(m_canvasHwnd)) return;
    const uint64_t now = GetTickCount64();
    if (immediate || m_lastCanvasRenderTickMs == 0 || (now - m_lastCanvasRenderTickMs) >= kMinCanvasFrameIntervalMs) {
        if (m_canvasRenderPending) {
            KillTimer(m_canvasHwnd, kCanvasRenderTimerId);
            m_canvasRenderPending = false;
        }
        m_lastCanvasRenderTickMs = now;
        renderCanvas();
        return;
    }
    if (!m_canvasRenderPending) {
        m_canvasRenderPending = true;
        SetTimer(m_canvasHwnd, kCanvasRenderTimerId, static_cast<UINT>(kMinCanvasFrameIntervalMs), nullptr);
    }
}

void ScreenAnnotatorOverlay::renderCanvas() {
    if ((!isActive() && !hasActiveZoomLaserStrokes()) || !m_canvasHwnd || !IsWindow(m_canvasHwnd) || !ensureCanvasSurface()) return;
    const float w = static_cast<float>(m_canvasSurfaceW);
    const float h = static_cast<float>(m_canvasSurfaceH);

    if (m_usingHardwareCanvas && m_d2dContext && m_swapChain && m_d2dFactory1) {
        m_d2dContext->BeginDraw();
        renderCanvasContent(m_d2dContext.Get(), m_d2dFactory1.Get(), w, h);
        const HRESULT endHr = m_d2dContext->EndDraw();
        const HRESULT hr = SUCCEEDED(endHr) ? m_swapChain->Present(0, 0) : endHr;
        if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
            LOG_WARN_L("屏幕画板检测到 GPU 设备重置 (hr=0x{:08X})，正在自动重建矢量渲染表面",
                       "ScreenAnnotatorOverlay detected GPU device loss (hr=0x{:08X}), recreating surface",
                       static_cast<uint32_t>(hr));
            releaseCanvasGraphicsResources();
            if (ensureCanvasSurface() && m_usingHardwareCanvas && m_d2dContext && m_swapChain) {
                m_d2dContext->BeginDraw();
                renderCanvasContent(m_d2dContext.Get(), m_d2dFactory1.Get(),
                                    static_cast<float>(m_canvasSurfaceW), static_cast<float>(m_canvasSurfaceH));
                if (SUCCEEDED(m_d2dContext->EndDraw())) (void)m_swapChain->Present(0, 0);
            }
        }
        return;
    }

    if (m_fallbackCanvasRt && m_fallbackCanvasDc && m_d2dFactory1) {
        RECT bindRc{0, 0, m_canvasSurfaceW, m_canvasSurfaceH};
        if (SUCCEEDED(m_fallbackCanvasRt->BindDC(m_fallbackCanvasDc, &bindRc))) {
            m_fallbackCanvasRt->BeginDraw();
            renderCanvasContent(m_fallbackCanvasRt.Get(), m_d2dFactory1.Get(), w, h);
            if (SUCCEEDED(m_fallbackCanvasRt->EndDraw())) {
                presentLayeredDc(m_canvasHwnd, m_fallbackCanvasDc,
                                 m_canvasRect.x, m_canvasRect.y, m_canvasSurfaceW, m_canvasSurfaceH);
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 磨砂黑浮动工具栏：纯 Direct2D 矢量渲染（0 Unicode Emoji）
// ─────────────────────────────────────────────────────────────────────────────

bool ScreenAnnotatorOverlay::ensureToolbarResources() {
    if (!m_toolbarD2dFactory &&
        (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_toolbarD2dFactory.GetAddressOf())) || !m_toolbarD2dFactory)) {
        return false;
    }
    if (!ensureDWriteFactory()) {
        return false;
    }
    if (!m_toolbarRt) {
        const auto props = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED), 96.0f, 96.0f);
        if (FAILED(m_toolbarD2dFactory->CreateDCRenderTarget(&props, m_toolbarRt.GetAddressOf())) || !m_toolbarRt) return false;
        m_toolbarRt->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        m_toolbarRt->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    }
    if (!m_toolbarBrush) {
        (void)m_toolbarRt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), m_toolbarBrush.GetAddressOf());
    }
    return m_toolbarRt && m_toolbarBrush;
}

bool ScreenAnnotatorOverlay::ensureToolbarSurface(int width, int height) {
    if (width <= 0 || height <= 0) return false;
    if (m_toolbarDc && m_toolbarBmp && m_toolbarSurfaceW == width && m_toolbarSurfaceH == height) return true;

    destroyDibSection(m_toolbarDc, m_toolbarBmp, m_toolbarOldBmp);
    if (!createPremultipliedDibSection(width, height, m_toolbarDc, m_toolbarBmp, m_toolbarOldBmp)) {
        m_toolbarSurfaceW = m_toolbarSurfaceH = 0;
        return false;
    }
    m_toolbarSurfaceW = width;
    m_toolbarSurfaceH = height;

    m_badgeTextFormat.Reset();
    m_keycapTextFormat.Reset();
    if (m_dwriteFactory) {
        const float s = std::clamp(m_toolbarDpiScale, 0.75f, 4.0f);
        const wchar_t* monoFont = tools3000::core::resolveInstalledMonoFontFamily(m_dwriteFactory.Get());
        const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
        (void)m_dwriteFactory->CreateTextFormat(monoFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                                DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                                                11.5f * s, L"en-US", m_badgeTextFormat.GetAddressOf());
        if (m_badgeTextFormat) {
            m_badgeTextFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            m_badgeTextFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
        (void)m_dwriteFactory->CreateTextFormat(uiFont, nullptr, DWRITE_FONT_WEIGHT_BOLD,
                                                DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                                                8.2f * s, L"en-US", m_keycapTextFormat.GetAddressOf());
        if (m_keycapTextFormat) {
            m_keycapTextFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
            m_keycapTextFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_FAR);
        }
    }
    return true;
}

void ScreenAnnotatorOverlay::releaseToolbarResources() {
    m_badgeTextFormat.Reset();
    m_keycapTextFormat.Reset();
    m_toolbarBrush.Reset();
    m_toolbarRt.Reset();
    m_toolbarD2dFactory.Reset();
    destroyDibSection(m_toolbarDc, m_toolbarBmp, m_toolbarOldBmp);
    m_toolbarSurfaceW = m_toolbarSurfaceH = 0;
}

void ScreenAnnotatorOverlay::redrawToolbarIfVisible() {
    if (m_toolbarHwnd && IsWindowVisible(m_toolbarHwnd)) renderToolbar();
}

void ScreenAnnotatorOverlay::updateToolbarPlacement(bool resetToDefaultIfUnset) {
    if (!m_toolbarHwnd || !IsWindow(m_toolbarHwnd)) return;
    HMONITOR targetMon = (m_hasCustomToolbarPos && !resetToDefaultIfUnset)
        ? MonitorFromPoint(m_customToolbarPos, MONITOR_DEFAULTTONEAREST)
        : MonitorFromPoint(POINT{0, 0}, MONITOR_DEFAULTTOPRIMARY);
    m_toolbarDpiScale = std::clamp(
        tools3000::core::WinUtils::getUiScaleForMonitor(targetMon),
        tools3000::core::dpi::MinUserUiScale,
        tools3000::core::dpi::MaxEffectiveUiScale);
    m_toolbarLayout = computeAnnotatorToolbarLayout(m_toolbarDpiScale);

    MONITORINFO mi{sizeof(mi)};
    RECT workArea{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    if (targetMon && GetMonitorInfoW(targetMon, &mi)) workArea = mi.rcWork;

    // 电影放大活跃期：自动将工具栏锚定在当前放大的可见逻辑视口内，防止工具栏飞出放大视野外不可见
    RECT zoomVisibleRect{};
    float curZoom = 1.0f;
    const bool hasZoomViewport = CinemaZoomEngine::instance().getCurrentVisibleViewport(zoomVisibleRect, curZoom);
    if (hasZoomViewport) {
        workArea = zoomVisibleRect;
        const float zoomAdjustedScale = std::clamp(
            m_toolbarDpiScale / std::sqrt((std::max)(1.0f, curZoom)),
            0.72f,
            m_toolbarDpiScale);
        m_toolbarDpiScale = zoomAdjustedScale;
        m_toolbarLayout = computeAnnotatorToolbarLayout(m_toolbarDpiScale);
    }

    POINT targetPt{};
    if (m_hasCustomToolbarPos && !hasZoomViewport) {
        targetPt = clampOriginToVirtualDesktop(m_customToolbarPos.x, m_customToolbarPos.y,
                                               m_toolbarLayout.windowWidth, m_toolbarLayout.windowHeight);
    } else {
        const auto pos = computeDefaultToolbarPosition(workArea.left, workArea.top, workArea.right, workArea.bottom,
                                                       m_toolbarLayout.windowWidth, m_toolbarLayout.windowHeight,
                                                       m_toolbarDpiScale);
        targetPt = POINT{pos.x, pos.y};
    }
    SetWindowPos(m_toolbarHwnd, HWND_TOPMOST, targetPt.x, targetPt.y,
                 m_toolbarLayout.windowWidth, m_toolbarLayout.windowHeight, SWP_NOACTIVATE);
}

void ScreenAnnotatorOverlay::renderToolbarGlyph(ID2D1RenderTarget* rt, ID2D1Factory* factory,
                                                ID2D1SolidColorBrush* brush, ToolbarItemKind kind,
                                                const AnnotatorRectF& rect, float scale, bool passthroughActive) {
    if (!rt || !factory || !brush) return;
    const float cx = rect.centerX();
    const float cy = rect.centerY();
    const float s = scale;
    const float sw = (std::max)(1.35f, 1.55f * s);
    auto pt = [&](float dx, float dy) -> D2D1_POINT_2F { return D2D1::Point2F(cx + dx * s, cy + dy * s); };

    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> roundStyle;
    const auto props = D2D1::StrokeStyleProperties(
        D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_LINE_JOIN_ROUND, 10.0f);
    (void)factory->CreateStrokeStyle(&props, nullptr, 0, roundStyle.GetAddressOf());

    switch (kind) {
        case ToolbarItemKind::ToolPen: {
            rt->DrawLine(pt(-5.2f, 5.2f), pt(3.8f, -3.8f), brush, sw * 1.15f, roundStyle.Get());
            rt->DrawLine(pt(1.8f, -5.8f), pt(5.8f, -1.8f), brush, sw * 1.15f, roundStyle.Get());
            const D2D1_POINT_2F nib[3] = {pt(-6.4f, 6.4f), pt(-5.6f, 2.8f), pt(-2.8f, 5.6f)};
            drawFilledPolygon(rt, factory, brush, nib, 3);
            break;
        }
        case ToolbarItemKind::ToolHighlighter: {
            const D2D1_POINT_2F body[4] = {pt(-2.0f, 3.6f), pt(3.6f, -5.6f), pt(6.6f, -3.2f), pt(1.0f, 5.4f)};
            drawFilledPolygon(rt, factory, brush, body, 4);
            rt->DrawLine(pt(-6.2f, 6.2f), pt(5.4f, 6.2f), brush, sw * 1.35f, roundStyle.Get());
            break;
        }
        case ToolbarItemKind::ToolLine:
            rt->DrawLine(pt(-5.6f, 5.6f), pt(5.6f, -5.6f), brush, sw * 1.1f, roundStyle.Get());
            rt->FillEllipse(D2D1::Ellipse(pt(-5.6f, 5.6f), 1.7f * s, 1.7f * s), brush);
            rt->FillEllipse(D2D1::Ellipse(pt(5.6f, -5.6f), 1.7f * s, 1.7f * s), brush);
            break;
        case ToolbarItemKind::ToolArrow: {
            rt->DrawLine(pt(-5.8f, 5.8f), pt(4.6f, -4.6f), brush, sw * 1.15f, roundStyle.Get());
            const D2D1_POINT_2F head[3] = {pt(-0.6f, -5.8f), pt(5.8f, -5.8f), pt(5.8f, 0.6f)};
            drawPolylineSegments(rt, brush, roundStyle.Get(), sw * 1.15f, head, 3);
            break;
        }
        case ToolbarItemKind::ToolRect:
            rt->DrawRoundedRectangle(D2D1::RoundedRect(D2D1::RectF(cx - 5.8f * s, cy - 4.8f * s, cx + 5.8f * s, cy + 4.8f * s),
                                                       1.8f * s, 1.8f * s), brush, sw, roundStyle.Get());
            break;
        case ToolbarItemKind::ToolEllipse:
            rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), 6.0f * s, 4.8f * s), brush, sw, roundStyle.Get());
            break;
        case ToolbarItemKind::ToolText: {
            // 精工矢量 T 图标（对齐 Lucide type 语义：微衬线顶横 + 居中竖干 + 稳重基脚）
            rt->DrawLine(pt(-5.4f, -5.2f), pt(5.4f, -5.2f), brush, sw * 1.12f, roundStyle.Get());
            rt->DrawLine(pt(-5.4f, -5.2f), pt(-5.4f, -3.2f), brush, sw, roundStyle.Get());
            rt->DrawLine(pt(5.4f, -5.2f), pt(5.4f, -3.2f), brush, sw, roundStyle.Get());
            rt->DrawLine(pt(0.0f, -5.2f), pt(0.0f, 5.6f), brush, sw * 1.12f, roundStyle.Get());
            rt->DrawLine(pt(-2.8f, 5.6f), pt(2.8f, 5.6f), brush, sw, roundStyle.Get());
            break;
        }
        case ToolbarItemKind::ToolEraser: {
            const D2D1_POINT_2F box[4] = {pt(-5.2f, 1.6f), pt(0.6f, -5.2f), pt(6.0f, -0.6f), pt(0.2f, 5.4f)};
            drawPolylineSegments(rt, brush, roundStyle.Get(), sw, box, 4, true);
            rt->DrawLine(pt(-5.8f, 6.0f), pt(6.0f, 6.0f), brush, sw, roundStyle.Get());
            break;
        }
        case ToolbarItemKind::TogglePassthrough: {
            const D2D1_POINT_2F cursorPts[4] = {pt(-4.6f, -6.0f), pt(-4.6f, 5.2f), pt(-0.8f, 2.2f), pt(4.6f, 2.4f)};
            drawFilledPolygon(rt, factory, brush, cursorPts, 4);
            rt->DrawLine(pt(-0.6f, 1.8f), pt(2.6f, 6.4f), brush, sw * 1.1f, roundStyle.Get());
            if (passthroughActive) {
                rt->DrawEllipse(D2D1::Ellipse(pt(4.8f, -4.4f), 2.1f * s, 2.1f * s), brush, sw * 0.9f);
            }
            break;
        }
        case ToolbarItemKind::Undo:
        case ToolbarItemKind::Redo: {
            const float dir = (kind == ToolbarItemKind::Undo) ? 1.0f : -1.0f;
            rt->DrawLine(pt(-5.6f * dir, -1.6f), pt(-2.2f * dir, -5.0f), brush, sw, roundStyle.Get());
            rt->DrawLine(pt(-5.6f * dir, -1.6f), pt(-2.2f * dir, 1.8f), brush, sw, roundStyle.Get());
            const D2D1_POINT_2F arc[6] = {
                pt(-5.2f * dir, -1.6f), pt(2.8f * dir, -1.6f), pt(5.4f * dir, 1.0f),
                pt(5.4f * dir, 3.6f), pt(2.6f * dir, 5.4f), pt(-1.6f * dir, 5.4f)};
            drawPolylineSegments(rt, brush, roundStyle.Get(), sw, arc, 6);
            break;
        }
        case ToolbarItemKind::Clear: {
            rt->DrawLine(pt(-5.8f, -3.8f), pt(5.8f, -3.8f), brush, sw, roundStyle.Get());
            const D2D1_POINT_2F lid[4] = {pt(-2.2f, -3.8f), pt(-1.6f, -5.8f), pt(1.6f, -5.8f), pt(2.2f, -3.8f)};
            drawPolylineSegments(rt, brush, roundStyle.Get(), sw, lid, 4);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(D2D1::RectF(cx - 4.4f * s, cy - 3.6f * s, cx + 4.4f * s, cy + 5.6f * s),
                                                       1.2f * s, 1.2f * s), brush, sw, roundStyle.Get());
            rt->DrawLine(pt(-1.5f, -1.0f), pt(-1.5f, 3.0f), brush, sw * 0.85f, roundStyle.Get());
            rt->DrawLine(pt(1.5f, -1.0f), pt(1.5f, 3.0f), brush, sw * 0.85f, roundStyle.Get());
            break;
        }
        case ToolbarItemKind::Close: {
            const float d = 4.6f * s;
            rt->DrawLine(D2D1::Point2F(cx - d, cy - d), D2D1::Point2F(cx + d, cy + d), brush, sw * 1.08f, roundStyle.Get());
            rt->DrawLine(D2D1::Point2F(cx + d, cy - d), D2D1::Point2F(cx - d, cy + d), brush, sw * 1.08f, roundStyle.Get());
            break;
        }
        default:
            break;
    }
}

void ScreenAnnotatorOverlay::renderToolbar() {
    if (!m_toolbarHwnd || !IsWindow(m_toolbarHwnd) || !ensureToolbarResources()) return;
    if (m_toolbarLayout.windowWidth <= 0 || m_toolbarLayout.windowHeight <= 0) {
        m_toolbarLayout = computeAnnotatorToolbarLayout(m_toolbarDpiScale);
    }
    if (!ensureToolbarSurface(m_toolbarLayout.windowWidth, m_toolbarLayout.windowHeight)) return;

    bool canUndo = false, canRedo = false, hasStrokes = false;
    {
        std::lock_guard lock(m_stateMutex);
        canUndo = m_document.canUndo();
        canRedo = m_document.canRedo();
        hasStrokes = !m_document.empty();
    }
    const bool passthrough = isPassthrough();
    const float s = std::clamp(m_toolbarDpiScale, 0.75f, 4.0f);

    RECT bindRc{0, 0, m_toolbarLayout.windowWidth, m_toolbarLayout.windowHeight};
    if (FAILED(m_toolbarRt->BindDC(m_toolbarDc, &bindRc))) return;

    m_toolbarRt->BeginDraw();
    m_toolbarRt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
    const D2D1_RECT_F capRect = toD2dRect(m_toolbarLayout.capsuleRect);
    const float rad = m_toolbarLayout.cornerRadius;

    // 1. 三层柔和弥散外投影 + 微晶磨砂炭黑背景 + 边框高光
    for (int i = 3; i >= 1; --i) {
        const float ex = static_cast<float>(i) * 1.8f * s;
        const float oy = static_cast<float>(i) * 1.1f * s;
        m_toolbarBrush->SetColor(D2D1::ColorF(0.0f, 0.0f, 0.0f, (i == 1) ? 0.24f : (i == 2 ? 0.14f : 0.07f)));
        m_toolbarRt->FillRoundedRectangle(
            D2D1::RoundedRect(D2D1::RectF(capRect.left - ex, capRect.top - ex * 0.5f + oy,
                                          capRect.right + ex, capRect.bottom + ex + oy),
                              rad + ex * 0.6f, rad + ex * 0.6f), m_toolbarBrush.Get());
    }
    if (auto bg = createVerticalGradientBrush(m_toolbarRt.Get(), capRect.top, capRect.bottom,
                                              makeD2dColor(26, 29, 38, 0.94f), makeD2dColor(14, 16, 22, 0.96f))) {
        m_toolbarRt->FillRoundedRectangle(D2D1::RoundedRect(capRect, rad, rad), bg.Get());
    }
    m_toolbarBrush->SetColor(passthrough ? makeD2dColor(56, 189, 248, 0.55f) : makeD2dColor(255, 255, 255, 0.16f));
    m_toolbarRt->DrawRoundedRectangle(D2D1::RoundedRect(capRect, rad, rad), m_toolbarBrush.Get(), 1.15f * s);

    // 2. 左侧 6 点拖动手柄
    m_toolbarBrush->SetColor(m_hoveredToolbarItem == ToolbarItemKind::Grip
        ? makeD2dColor(226, 232, 240, 0.85f) : makeD2dColor(148, 163, 184, 0.45f));
    for (int row = -1; row <= 1; ++row) {
        for (int col = 0; col <= 1; ++col) {
            m_toolbarRt->FillEllipse(D2D1::Ellipse(
                D2D1::Point2F(m_toolbarLayout.gripRect.centerX() + (col == 0 ? -2.2f : 2.2f) * s,
                              m_toolbarLayout.gripRect.centerY() + static_cast<float>(row) * 4.2f * s),
                1.15f * s, 1.15f * s), m_toolbarBrush.Get());
        }
    }

    // 3. 7 大矢量工具按钮
    for (size_t i = 0; i < m_toolbarLayout.toolRects.size(); ++i) {
        const auto kind = static_cast<ToolbarItemKind>(static_cast<int>(ToolbarItemKind::ToolPen) + static_cast<int>(i));
        const bool selected = (!passthrough && m_activeTool == static_cast<AnnotatorTool>(i));
        const bool hovered = (m_hoveredToolbarItem == kind);
        const bool pressed = (m_pressedToolbarItem == kind);
        const D2D1_RECT_F r = toD2dRect(m_toolbarLayout.toolRects[i]);

        if (selected || hovered || pressed) {
            m_toolbarBrush->SetColor(selected ? makeD2dColor(59, 130, 246, pressed ? 0.36f : 0.26f)
                                              : makeD2dColor(255, 255, 255, pressed ? 0.18f : 0.10f));
            m_toolbarRt->FillRoundedRectangle(D2D1::RoundedRect(r, 8.0f * s, 8.0f * s), m_toolbarBrush.Get());
            if (selected) {
                m_toolbarBrush->SetColor(makeD2dColor(96, 165, 250, 0.72f));
                m_toolbarRt->DrawRoundedRectangle(D2D1::RoundedRect(r, 8.0f * s, 8.0f * s), m_toolbarBrush.Get(), 1.1f * s);
            }
        }
        m_toolbarBrush->SetColor(selected ? makeD2dColor(255, 255, 255, 0.98f)
                                          : makeD2dColor(214, 222, 236, hovered ? 0.96f : 0.80f));
        renderToolbarGlyph(m_toolbarRt.Get(), m_toolbarD2dFactory.Get(), m_toolbarBrush.Get(),
                           kind, m_toolbarLayout.toolRects[i], s, passthrough);
        if (m_keycapTextFormat) {
            const wchar_t digit[2] = {static_cast<wchar_t>(L'1' + static_cast<int>(i)), L'\0'};
            m_toolbarBrush->SetColor(selected ? makeD2dColor(147, 197, 253, 0.92f) : makeD2dColor(148, 163, 184, 0.52f));
            m_toolbarRt->DrawTextW(digit, 1, m_keycapTextFormat.Get(),
                                   D2D1::RectF(r.left, r.top, r.right - 2.2f * s, r.bottom - 1.2f * s), m_toolbarBrush.Get());
        }
    }

    // 4. 分割线与 6 款高对比演示色圆点
    m_toolbarBrush->SetColor(makeD2dColor(255, 255, 255, 0.13f));
    for (float divX : m_toolbarLayout.dividerXs) {
        m_toolbarRt->DrawLine(D2D1::Point2F(divX, capRect.top + 10.0f * s),
                              D2D1::Point2F(divX, capRect.bottom - 10.0f * s), m_toolbarBrush.Get(), 1.0f * s);
    }
    for (size_t i = 0; i < m_toolbarLayout.colorRects.size(); ++i) {
        const auto kind = static_cast<ToolbarItemKind>(static_cast<int>(ToolbarItemKind::Color0) + static_cast<int>(i));
        const auto& preset = kAnnotatorColorPalette[i];
        const bool selected = (m_activeColorHex == preset.hex);
        const float cx = m_toolbarLayout.colorRects[i].centerX();
        const float cy = m_toolbarLayout.colorRects[i].centerY();
        const float dotR = (selected ? 7.2f : (m_hoveredToolbarItem == kind ? 6.8f : 6.0f)) * s;
        if (selected) {
            m_toolbarBrush->SetColor(makeD2dColor(255, 255, 255, 0.95f));
            m_toolbarRt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), dotR + 2.3f * s, dotR + 2.3f * s),
                                     m_toolbarBrush.Get(), 1.6f * s);
        }
        m_toolbarBrush->SetColor(makeD2dColor(preset.r, preset.g, preset.b, 1.0f));
        m_toolbarRt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), dotR, dotR), m_toolbarBrush.Get());
        if (preset.r > 230 && preset.g > 230 && preset.b > 230) {
            m_toolbarBrush->SetColor(makeD2dColor(148, 163, 184, 0.55f));
            m_toolbarRt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), dotR, dotR), m_toolbarBrush.Get(), 0.8f * s);
        }
    }

    // 5. 线宽 / 字号实时微晶指示胶囊（文本备注工具自动切换为独立字号通道，互不串台）
    {
        const bool isTextSizeMode = (m_activeTool == AnnotatorTool::Text || m_isEditingText);
        const D2D1_RECT_F wr = toD2dRect(m_toolbarLayout.widthBadgeRect);
        m_toolbarBrush->SetColor(makeD2dColor(255, 255, 255, m_hoveredToolbarItem == ToolbarItemKind::StrokeWidthBadge ? 0.14f : 0.07f));
        m_toolbarRt->FillRoundedRectangle(D2D1::RoundedRect(wr, 8.0f * s, 8.0f * s), m_toolbarBrush.Get());
        if (isTextSizeMode) {
            const float cy = (wr.top + wr.bottom) * 0.5f;
            const float tx = wr.left + 9.5f * s;
            m_toolbarBrush->SetColor(toD2dColor(resolveAnnotatorColor(m_activeColorHex, 0.95f)));
            m_toolbarRt->DrawLine(D2D1::Point2F(tx - 3.6f * s, cy - 4.2f * s),
                                  D2D1::Point2F(tx + 3.6f * s, cy - 4.2f * s), m_toolbarBrush.Get(), 1.5f * s);
            m_toolbarRt->DrawLine(D2D1::Point2F(tx, cy - 4.2f * s),
                                  D2D1::Point2F(tx, cy + 4.4f * s), m_toolbarBrush.Get(), 1.5f * s);
        } else {
            const float previewR = std::clamp(m_activeStrokeWidth * 0.32f, 2.0f, 6.2f) * s;
            m_toolbarBrush->SetColor(toD2dColor(resolveAnnotatorColor(m_activeColorHex, 0.95f)));
            m_toolbarRt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(wr.left + 10.5f * s, (wr.top + wr.bottom) * 0.5f), previewR, previewR),
                                     m_toolbarBrush.Get());
        }
        if (m_badgeTextFormat) {
            const int val = static_cast<int>(std::lround(isTextSizeMode ? m_activeFontSize : m_activeStrokeWidth));
            const std::wstring wText = std::to_wstring(val);
            m_toolbarBrush->SetColor(makeD2dColor(241, 245, 249, 0.94f));
            m_toolbarRt->DrawTextW(wText.c_str(), static_cast<UINT32>(wText.size()), m_badgeTextFormat.Get(),
                                   D2D1::RectF(wr.left + 16.5f * s, wr.top, wr.right - 2.0f * s, wr.bottom), m_toolbarBrush.Get());
        }
    }

    // 6. 动作按钮区：穿透 / 撤销 / 重做 / 清屏 / 关闭
    auto drawActionBtn = [&](ToolbarItemKind kind, const AnnotatorRectF& rect, bool enabled, bool accentActive, bool dangerHover) {
        const bool hovered = enabled && (m_hoveredToolbarItem == kind);
        const bool pressed = enabled && (m_pressedToolbarItem == kind);
        const D2D1_RECT_F r = toD2dRect(rect);
        if (accentActive) {
            m_toolbarBrush->SetColor(makeD2dColor(14, 165, 233, pressed ? 0.42f : 0.30f));
            m_toolbarRt->FillRoundedRectangle(D2D1::RoundedRect(r, 8.0f * s, 8.0f * s), m_toolbarBrush.Get());
            m_toolbarBrush->SetColor(makeD2dColor(56, 189, 248, 0.85f));
            m_toolbarRt->DrawRoundedRectangle(D2D1::RoundedRect(r, 8.0f * s, 8.0f * s), m_toolbarBrush.Get(), 1.15f * s);
        } else if (hovered || pressed) {
            m_toolbarBrush->SetColor(dangerHover ? makeD2dColor(239, 68, 68, pressed ? 0.38f : 0.25f)
                                                 : makeD2dColor(255, 255, 255, pressed ? 0.18f : 0.11f));
            m_toolbarRt->FillRoundedRectangle(D2D1::RoundedRect(r, 8.0f * s, 8.0f * s), m_toolbarBrush.Get());
        }
        const D2D1_COLOR_F glyphColor = !enabled ? makeD2dColor(148, 163, 184, 0.30f)
            : (accentActive ? makeD2dColor(186, 230, 253, 1.0f)
                            : (dangerHover && hovered ? makeD2dColor(252, 165, 165, 1.0f)
                                                      : makeD2dColor(226, 232, 240, hovered ? 0.98f : 0.84f)));
        m_toolbarBrush->SetColor(glyphColor);
        renderToolbarGlyph(m_toolbarRt.Get(), m_toolbarD2dFactory.Get(), m_toolbarBrush.Get(), kind, rect, s, passthrough);
    };
    drawActionBtn(ToolbarItemKind::TogglePassthrough, m_toolbarLayout.passthroughRect, true, passthrough, false);
    drawActionBtn(ToolbarItemKind::Undo, m_toolbarLayout.undoRect, canUndo, false, false);
    drawActionBtn(ToolbarItemKind::Redo, m_toolbarLayout.redoRect, canRedo, false, false);
    drawActionBtn(ToolbarItemKind::Clear, m_toolbarLayout.clearRect, hasStrokes, false, true);
    drawActionBtn(ToolbarItemKind::Close, m_toolbarLayout.closeRect, true, false, true);

    if (SUCCEEDED(m_toolbarRt->EndDraw())) {
        RECT winRc{};
        GetWindowRect(m_toolbarHwnd, &winRc);
        presentLayeredDc(m_toolbarHwnd, m_toolbarDc, winRc.left, winRc.top,
                         m_toolbarLayout.windowWidth, m_toolbarLayout.windowHeight);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 绘图操作状态机（鼠标、数位板压感、橡皮擦、撤销重做、快捷键）
// ─────────────────────────────────────────────────────────────────────────────

void ScreenAnnotatorOverlay::selectTool(AnnotatorTool tool) {
    if (m_isEditingText && tool != AnnotatorTool::Text) {
        commitActiveTextEdit(/*commit=*/true);
    }
    m_activeTool = tool;
    m_hoveredEraseStrokeId.reset();
    if (tool != AnnotatorTool::Text) {
        m_hoveredTextStrokeId.reset();
    }
    if (isPassthrough()) { enterDrawingOnUiThread(); return; }
    renderCanvas();
    redrawToolbarIfVisible();
}

void ScreenAnnotatorOverlay::selectColorHex(const std::string& hex) {
    m_activeColorHex = normalizeAnnotatorHexColor(hex, "#EF4444");
    if (m_activeTool == AnnotatorTool::Eraser) { m_activeTool = AnnotatorTool::Pen; m_hoveredEraseStrokeId.reset(); }
    if (isPassthrough()) { enterDrawingOnUiThread(); return; }
    renderCanvas();
    redrawToolbarIfVisible();
}

void ScreenAnnotatorOverlay::setStrokeWidth(float width) {
    m_activeStrokeWidth = clampAnnotatorStrokeWidth(width);
    renderCanvas();
    redrawToolbarIfVisible();
}

void ScreenAnnotatorOverlay::performHistoryStep(bool isUndo) {
    if (m_isEditingText) {
        commitActiveTextEdit(/*commit=*/true);
    }
    bool changed = false;
    { std::lock_guard lock(m_stateMutex); changed = isUndo ? m_document.undo() : m_document.redo(); }
    if (changed) {
        m_hoveredEraseStrokeId.reset();
        m_hoveredTextStrokeId.reset();
        renderCanvas();
        redrawToolbarIfVisible();
        broadcastStateChanged();
    }
}

void ScreenAnnotatorOverlay::performUndo() { performHistoryStep(true); }
void ScreenAnnotatorOverlay::performRedo() { performHistoryStep(false); }

void ScreenAnnotatorOverlay::eraseAtSegment(const AnnotatorPoint& fromPt, const AnnotatorPoint& toPt) {
    bool erasedAny = false;
    {
        std::lock_guard lock(m_stateMutex);
        while (auto hitId = m_document.findTopmostHitStroke(fromPt, toPt, 11.0f)) {
            if (!m_document.eraseStrokeById(*hitId)) break;
            erasedAny = true;
        }
    }
    if (erasedAny) {
        m_hoveredEraseStrokeId.reset();
        renderCanvas();
        redrawToolbarIfVisible();
        broadcastStateChanged();
    }
}

void ScreenAnnotatorOverlay::beginInputStroke(float canvasX, float canvasY, float normalizedPressure,
                                              bool hasPressure, bool forceEraser) {
    if (mode() != AnnotatorMode::Drawing) return;
    m_hasCursorPos = true;
    m_cursorCanvasPt = AnnotatorPoint{canvasX, canvasY, normalizedPressure};
    m_tempPenTailEraser = forceEraser;

    if (m_activeTool == AnnotatorTool::Eraser || forceEraser) {
        m_isErasingDrag = true;
        m_lastErasePt = m_cursorCanvasPt;
        eraseAtSegment(m_lastErasePt, m_lastErasePt);
        SetCapture(m_canvasHwnd);
        return;
    }
    if (m_activeTool == AnnotatorTool::Text) {
        beginTextEditAt(canvasX, canvasY);
        return;
    }

    const ScreenAnnotatorSettings cfg = getSettings();
    const bool usePressure = hasPressure && cfg.enablePenPressure && (m_activeTool == AnnotatorTool::Pen);
    const float alpha = (m_activeTool == AnnotatorTool::Highlighter) ? cfg.highlighterOpacity : 1.0f;
    m_lastSmoothedPressure = std::clamp(normalizedPressure, 0.0f, 1.0f);
    m_dragStartPt = AnnotatorPoint{canvasX, canvasY, m_lastSmoothedPressure};

    m_activeStroke = AnnotatorStroke{};
    m_activeStroke.tool = m_activeTool;
    m_activeStroke.color = resolveAnnotatorColor(m_activeColorHex, alpha);
    m_activeStroke.strokeWidth = m_activeStrokeWidth;
    m_activeStroke.variableWidth = usePressure;
    m_activeStroke.points.push_back(m_dragStartPt);
    if (m_activeTool != AnnotatorTool::Pen && m_activeTool != AnnotatorTool::Highlighter) {
        m_activeStroke.points.push_back(m_dragStartPt);
    }

    m_isDrawingStroke = true;
    CinemaZoomEngine::instance().setFollowCursorPaused(true);
    SetCapture(m_canvasHwnd);
    renderCanvas();
}

void ScreenAnnotatorOverlay::updateInputStroke(float canvasX, float canvasY, float normalizedPressure, bool hasPressure) {
    m_hasCursorPos = true;
    if (hasPressure) m_lastSmoothedPressure = smoothPenPressure(m_lastSmoothedPressure, normalizedPressure);
    const AnnotatorPoint curPt{canvasX, canvasY, hasPressure ? m_lastSmoothedPressure : 0.5f};
    m_cursorCanvasPt = curPt;

    if (m_isErasingDrag) {
        eraseAtSegment(m_lastErasePt, curPt);
        m_lastErasePt = curPt;
        requestCanvasRender(/*immediate=*/false);
        return;
    }
    if (!m_isDrawingStroke) { updateHoverCursor(canvasX, canvasY); return; }

    if (m_activeStroke.tool == AnnotatorTool::Pen || m_activeStroke.tool == AnnotatorTool::Highlighter) {
        if (shouldAppendFreehandPoint(m_activeStroke.points, curPt)) {
            m_activeStroke.points.push_back(curPt);
            requestCanvasRender(/*immediate=*/false);
        }
    } else if (m_activeStroke.points.size() >= 2) {
        m_activeStroke.points[1] = constrainShapeEndpoint(m_activeStroke.tool, m_dragStartPt, curPt, isShiftDownNow());
        requestCanvasRender(/*immediate=*/false);
    }
}

void ScreenAnnotatorOverlay::endInputStroke(bool commit) {
    // 必须先快照并清零绘制标志再调 ReleaseCapture()：
    // Windows 会在 ReleaseCapture() 内同步派发 WM_CAPTURECHANGED，若顺序颠倒会导致取消笔迹被重入误提交或双提交。
    const bool wasErasing = m_isErasingDrag;
    const bool wasDrawing = m_isDrawingStroke;
    m_isErasingDrag = m_isDrawingStroke = m_tempPenTailEraser = false;
    CinemaZoomEngine::instance().setFollowCursorPaused(false);
    if (GetCapture() == m_canvasHwnd) ReleaseCapture();

    if (wasDrawing && commit && !m_activeStroke.points.empty()) {
        bool valid = true;
        if (m_activeStroke.tool != AnnotatorTool::Pen && m_activeStroke.tool != AnnotatorTool::Highlighter) {
            valid = (m_activeStroke.points.size() >= 2) &&
                    (std::hypot(m_activeStroke.points[1].x - m_activeStroke.points[0].x,
                                m_activeStroke.points[1].y - m_activeStroke.points[0].y) >= 2.0f);
        }
        if (valid) { std::lock_guard lock(m_stateMutex); (void)m_document.addStroke(std::move(m_activeStroke)); }
        m_activeStroke = AnnotatorStroke{};
        renderCanvas();
        redrawToolbarIfVisible();
        broadcastStateChanged();
        return;
    }
    m_activeStroke = AnnotatorStroke{};
    if (wasDrawing || wasErasing) renderCanvas();
}

void ScreenAnnotatorOverlay::updateHoverCursor(float canvasX, float canvasY) {
    m_hasCursorPos = true;
    m_cursorCanvasPt = AnnotatorPoint{canvasX, canvasY, 0.5f};
    if (m_activeTool == AnnotatorTool::Eraser) {
        std::lock_guard lock(m_stateMutex);
        m_hoveredEraseStrokeId = m_document.findTopmostHitStroke(m_cursorCanvasPt, m_cursorCanvasPt, 11.0f);
        m_hoveredTextStrokeId.reset();
    } else if (m_activeTool == AnnotatorTool::Text && !m_isEditingText) {
        std::lock_guard lock(m_stateMutex);
        m_hoveredEraseStrokeId.reset();
        m_hoveredTextStrokeId = m_document.findTopmostHitTextStroke(canvasX, canvasY, 4.0f);
    } else {
        m_hoveredEraseStrokeId.reset();
        m_hoveredTextStrokeId.reset();
    }
    requestCanvasRender(/*immediate=*/false);
}

void ScreenAnnotatorOverlay::handleCanvasKeyDown(WPARAM vk) {
    const bool ctrl = isCtrlDownNow();
    const bool shift = isShiftDownNow();
    if (vk == VK_ESCAPE) {
        if (m_isDrawingStroke) { endInputStroke(false); return; }
        deactivateAndReleaseResources(true);
        broadcastStateChanged();
        return;
    }
    if (vk == VK_TAB) { togglePassthroughOnUiThread(); return; }
    if (ctrl) {
        if (vk == 'Z') { shift ? performRedo() : performUndo(); }
        else if (vk == 'Y') { performRedo(); }
        return;
    }
    if (vk == 'E') { clearAllOnUiThread(); return; }
    if (vk == VK_OEM_4 || vk == VK_OEM_MINUS || vk == VK_SUBTRACT) {
        if (m_activeTool == AnnotatorTool::Text) setFontSize(stepAnnotatorFontSize(m_activeFontSize, -2.0f));
        else setStrokeWidth(stepAnnotatorStrokeWidth(m_activeStrokeWidth, -1.0f));
        return;
    }
    if (vk == VK_OEM_6 || vk == VK_OEM_PLUS || vk == VK_ADD) {
        if (m_activeTool == AnnotatorTool::Text) setFontSize(stepAnnotatorFontSize(m_activeFontSize, 2.0f));
        else setStrokeWidth(stepAnnotatorStrokeWidth(m_activeStrokeWidth, 1.0f));
        return;
    }
    if (auto tool = annotatorToolForShortcutVk(static_cast<uint32_t>(vk))) { selectTool(*tool); return; }
    if (auto cIdx = annotatorColorIndexForShortcutVk(static_cast<uint32_t>(vk))) {
        selectColorHex(kAnnotatorColorPalette[*cIdx].hex);
        return;
    }
    if (vk == VK_SHIFT && m_isDrawingStroke && m_activeStroke.points.size() >= 2 &&
        m_activeStroke.tool != AnnotatorTool::Pen && m_activeStroke.tool != AnnotatorTool::Highlighter) {
        m_activeStroke.points[1] = constrainShapeEndpoint(m_activeStroke.tool, m_dragStartPt, m_cursorCanvasPt, true);
        renderCanvas();
    }
}

void ScreenAnnotatorOverlay::handleCanvasWheel(int wheelDelta, bool ctrlHeld) {
    if (wheelDelta != 0 && (ctrlHeld || mode() == AnnotatorMode::Drawing)) {
        if (m_activeTool == AnnotatorTool::Text || m_isEditingText) {
            setFontSize(stepAnnotatorFontSizeByWheel(m_activeFontSize, wheelDelta));
        } else {
            setStrokeWidth(stepAnnotatorStrokeWidthByWheel(m_activeStrokeWidth, wheelDelta));
        }
    }
}

void ScreenAnnotatorOverlay::handleToolbarItemClick(ToolbarItemKind item) {
    LOG_DEBUG("[ScreenAnnotator] Toolbar action clicked: item={}", static_cast<int>(item));
    const int iv = static_cast<int>(item);
    if (iv >= static_cast<int>(ToolbarItemKind::ToolPen) && iv <= static_cast<int>(ToolbarItemKind::ToolEraser)) {
        selectTool(static_cast<AnnotatorTool>(iv - static_cast<int>(ToolbarItemKind::ToolPen)));
        return;
    }
    if (iv >= static_cast<int>(ToolbarItemKind::Color0) && iv <= static_cast<int>(ToolbarItemKind::Color5)) {
        selectColorHex(kAnnotatorColorPalette[static_cast<size_t>(iv - static_cast<int>(ToolbarItemKind::Color0))].hex);
        return;
    }
    switch (item) {
        case ToolbarItemKind::StrokeWidthBadge: {
            if (m_activeTool == AnnotatorTool::Text || m_isEditingText) {
                setFontSize(cycleAnnotatorFontSizePreset(m_activeFontSize));
                break;
            }
            static constexpr float kPresets[] = {2.0f, 4.0f, 7.0f, 12.0f, 18.0f};
            float next = kPresets[0];
            for (float v : kPresets) { if (v > m_activeStrokeWidth + 0.5f) { next = v; break; } }
            setStrokeWidth(next);
            break;
        }
        case ToolbarItemKind::TogglePassthrough: togglePassthroughOnUiThread(); break;
        case ToolbarItemKind::Undo:              performUndo(); break;
        case ToolbarItemKind::Redo:              performRedo(); break;
        case ToolbarItemKind::Clear:             clearAllOnUiThread(); break;
        case ToolbarItemKind::Close:
            deactivateAndReleaseResources(true);
            broadcastStateChanged();
            break;
        default: break;
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Win32 窗口过程（100% WinCallbackGuard 防异常穿出 + KeyboardPipeline 拦截）
// ─────────────────────────────────────────────────────────────────────────────

LRESULT CALLBACK ScreenAnnotatorOverlay::canvasWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow("ScreenAnnotatorOverlay::canvasWndProc", hwnd, msg, wParam, lParam, [&]() -> LRESULT {
        auto* self = reinterpret_cast<ScreenAnnotatorOverlay*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        if (msg == WM_NCCREATE) {
            const auto* cs = reinterpret_cast<const CREATESTRUCTW*>(lParam);
            self = static_cast<ScreenAnnotatorOverlay*>(cs ? cs->lpCreateParams : nullptr);
            if (self) SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        }
        return self ? self->handleCanvasMessage(hwnd, msg, wParam, lParam) : DefWindowProcW(hwnd, msg, wParam, lParam);
    });
}

LRESULT CALLBACK ScreenAnnotatorOverlay::toolbarWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow("ScreenAnnotatorOverlay::toolbarWndProc", hwnd, msg, wParam, lParam, [&]() -> LRESULT {
        auto* self = reinterpret_cast<ScreenAnnotatorOverlay*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        if (msg == WM_NCCREATE) {
            const auto* cs = reinterpret_cast<const CREATESTRUCTW*>(lParam);
            self = static_cast<ScreenAnnotatorOverlay*>(cs ? cs->lpCreateParams : nullptr);
            if (self) SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        }
        return self ? self->handleToolbarMessage(hwnd, msg, wParam, lParam) : DefWindowProcW(hwnd, msg, wParam, lParam);
    });
}

LRESULT ScreenAnnotatorOverlay::handleCanvasMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (KeyboardPipeline::filterWindowMessage(hwnd, msg, wParam, lParam)) return 0;

    if (msg == WM_SETFOCUS || msg == WM_ACTIVATE) {
        syncTextImeState(/*force=*/true);
    }
    LRESULT imeResult = 0;
    if (tools3000::core::WindowImeGuard::filterNonTextImeMessage(
            hwnd, msg, wParam, lParam, m_isEditingText, imeResult)) {
        return imeResult;
    }

    switch (msg) {
        case WM_ERASEBKGND:
            return 1;
        case WM_NCHITTEST: {
            if (isPassthrough()) return HTTRANSPARENT;
            if (m_toolbarHwnd && IsWindow(m_toolbarHwnd) && IsWindowVisible(m_toolbarHwnd)) {
                RECT trc{};
                if (GetWindowRect(m_toolbarHwnd, &trc) &&
                    shouldTreatCanvasPointAsToolbarHole(true, trc.left, trc.top, trc.right, trc.bottom,
                                                        GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam))) {
                    return HTTRANSPARENT;
                }
            }
            return HTCLIENT;
        }
        case WM_TIMER:
            if (wParam == kCanvasRenderTimerId) {
                KillTimer(hwnd, kCanvasRenderTimerId);
                m_canvasRenderPending = false;
                m_lastCanvasRenderTickMs = GetTickCount64();
                renderCanvas();
                return 0;
            }
            if (wParam == kTextCaretTimerId && m_isEditingText) {
                renderCanvas();
                return 0;
            }
            if (wParam == kZoomLaserFadeTimerId) {
                tickZoomLaserFade();
                return 0;
            }
            break;
        case WM_SETCURSOR:
            if (mode() == AnnotatorMode::Drawing) {
                if (m_activeTool == AnnotatorTool::Text && !m_tempPenTailEraser) {
                    const wchar_t* curId = (!m_isEditingText && (m_isDraggingTextItem || m_hoveredTextStrokeId.has_value()))
                        ? IDC_SIZEALL : IDC_IBEAM;
                    SetCursor(LoadCursorW(nullptr, curId));
                } else {
                    SetCursor(LoadCursorW(nullptr, IDC_CROSS));
                }
                return TRUE;
            }
            break;
        case WM_POINTERDOWN: {
            ensurePointerApiLoaded();
            const uint32_t pid = GET_POINTERID_WPARAM(wParam);
            POINTER_INPUT_TYPE ptype = PT_MOUSE;
            POINTER_PEN_INFO penInfo{};
            if (m_getPointerType && m_getPointerType(pid, &ptype) && ptype == PT_PEN &&
                m_getPointerPenInfo && m_getPointerPenInfo(pid, &penInfo)) {
                const bool isTailEraser = (penInfo.penFlags & PEN_FLAG_ERASER) != 0;
                const float px = static_cast<float>(penInfo.pointerInfo.ptPixelLocation.x - m_canvasRect.x);
                const float py = static_cast<float>(penInfo.pointerInfo.ptPixelLocation.y - m_canvasRect.y);
                if (m_activeTool == AnnotatorTool::Text && !isTailEraser) {
                    if (m_isEditingText) commitActiveTextEdit(/*commit=*/true);
                    beginTextEditAt(px, py);
                    return 0;
                }
                const bool hasP = (penInfo.penMask & PEN_MASK_PRESSURE) != 0;
                m_activePointerId = pid;
                beginInputStroke(px, py,
                                 hasP ? normalizePenPressureRaw(penInfo.pressure) : 0.5f,
                                 hasP, isTailEraser);
                return 0;
            }
            break;
        }
        case WM_POINTERUPDATE: {
            const uint32_t pid = GET_POINTERID_WPARAM(wParam);
            POINTER_PEN_INFO penInfo{};
            if (m_activePointerId != 0 && pid == m_activePointerId &&
                m_getPointerPenInfo && m_getPointerPenInfo(pid, &penInfo)) {
                const bool hasP = (penInfo.penMask & PEN_MASK_PRESSURE) != 0;
                updateInputStroke(static_cast<float>(penInfo.pointerInfo.ptPixelLocation.x - m_canvasRect.x),
                                  static_cast<float>(penInfo.pointerInfo.ptPixelLocation.y - m_canvasRect.y),
                                  hasP ? normalizePenPressureRaw(penInfo.pressure) : 0.5f, hasP);
                return 0;
            }
            break;
        }
        case WM_POINTERUP:
        case WM_POINTERCAPTURECHANGED: {
            const uint32_t pid = GET_POINTERID_WPARAM(wParam);
            if (m_activePointerId != 0 && pid == m_activePointerId) {
                m_activePointerId = 0;
                endInputStroke(msg == WM_POINTERUP);
                return 0;
            }
            break;
        }
        case WM_LBUTTONDBLCLK: {
            if (mode() != AnnotatorMode::Drawing || m_activeTool != AnnotatorTool::Text) return 0;
            const float mx = static_cast<float>(GET_X_LPARAM(lParam));
            const float my = static_cast<float>(GET_Y_LPARAM(lParam));
            if (m_isEditingText) {
                const AnnotatorRectF box = computeActiveTextEditorBoxRect();
                if (box.contains(mx, my, 4.0f)) {
                    annotator_text::selectAll(m_textBuffer, m_textCaret, m_textSelAnchor);
                    m_textCaretBlinkTickMs = GetTickCount64();
                    renderCanvas();
                    return 0;
                }
                commitActiveTextEdit(/*commit=*/true);
            }
            std::optional<uint64_t> hitTextId;
            {
                std::lock_guard lock(m_stateMutex);
                hitTextId = m_document.findTopmostHitTextStroke(mx, my, 4.0f);
            }
            if (hitTextId.has_value()) {
                beginReEditTextStroke(*hitTextId, mx, my);
            }
            return 0;
        }
        case WM_LBUTTONDOWN: {
            // 防御性双重检查：若鼠标屏幕坐标位于可见浮动工具栏内，绝不截胡落笔
            if (m_toolbarHwnd && IsWindow(m_toolbarHwnd) && IsWindowVisible(m_toolbarHwnd)) {
                POINT scrPt{};
                RECT trc{};
                if (GetCursorPos(&scrPt) && GetWindowRect(m_toolbarHwnd, &trc) &&
                    shouldTreatCanvasPointAsToolbarHole(true, trc.left, trc.top, trc.right, trc.bottom, scrPt.x, scrPt.y)) {
                    return 0;
                }
            }
            if (GetFocus() != hwnd) {
                SetFocus(hwnd);
            }
            const float mx = static_cast<float>(GET_X_LPARAM(lParam));
            const float my = static_cast<float>(GET_Y_LPARAM(lParam));
            if (m_isEditingText) {
                const AnnotatorRectF box = computeActiveTextEditorBoxRect();
                if (box.contains(mx, my, 4.0f)) {
                    const size_t hitIdx = hitTestActiveTextCaret(mx, my);
                    m_textCaret = hitIdx;
                    if (!isShiftDownNow()) m_textSelAnchor = hitIdx;
                    m_isSelectingTextDrag = true;
                    m_textCaretBlinkTickMs = GetTickCount64();
                    SetCapture(hwnd);
                    syncTextImeWindowPosition();
                    renderCanvas();
                    return 0;
                }
                commitActiveTextEdit(/*commit=*/true);
            }
            if (m_activeTool == AnnotatorTool::Text && m_activePointerId == 0 && !isSynthesizedPointerMouseEvent()) {
                std::optional<uint64_t> hitTextId;
                std::optional<AnnotatorStroke> hitStroke;
                {
                    std::lock_guard lock(m_stateMutex);
                    hitTextId = m_document.findTopmostHitTextStroke(mx, my, 4.0f);
                    if (hitTextId.has_value()) hitStroke = m_document.findStrokeById(*hitTextId);
                }
                if (hitTextId.has_value() && hitStroke.has_value()) {
                    m_isDraggingTextItem = true;
                    m_draggingTextId = *hitTextId;
                    m_dragTextStartCursor = AnnotatorPoint{mx, my, 0.5f};
                    m_dragTextBefore = *hitStroke;
                    m_dragTextMoved = false;
                    SetCapture(hwnd);
                    return 0;
                }
                beginTextEditAt(mx, my);
                return 0;
            }
            if (m_activePointerId == 0 && !isSynthesizedPointerMouseEvent()) {
                beginInputStroke(mx, my, 0.5f, false, false);
            }
            return 0;
        }
        case WM_MOUSEMOVE: {
            const float mx = static_cast<float>(GET_X_LPARAM(lParam));
            const float my = static_cast<float>(GET_Y_LPARAM(lParam));
            if (m_isSelectingTextDrag && m_isEditingText) {
                const size_t idx = hitTestActiveTextCaret(mx, my);
                if (idx != m_textCaret) {
                    m_textCaret = idx;
                    m_textCaretBlinkTickMs = GetTickCount64();
                    syncTextImeWindowPosition();
                    requestCanvasRender(/*immediate=*/false);
                }
                return 0;
            }
            if (m_isDraggingTextItem) {
                const float dx = mx - m_dragTextStartCursor.x;
                const float dy = my - m_dragTextStartCursor.y;
                if (std::hypot(dx, dy) >= 2.0f) m_dragTextMoved = true;
                if (m_dragTextMoved) {
                    AnnotatorStroke moved = m_dragTextBefore;
                    for (auto& pt : moved.points) { pt.x += dx; pt.y += dy; }
                    {
                        std::lock_guard lock(m_stateMutex);
                        (void)m_document.mutateStrokeInPlaceWithoutHistory(m_draggingTextId, moved);
                    }
                    m_hoveredTextStrokeId = m_draggingTextId;
                    requestCanvasRender(/*immediate=*/false);
                }
                return 0;
            }
            if (m_activePointerId == 0 && !isSynthesizedPointerMouseEvent()) {
                updateInputStroke(mx, my, 0.5f, false);
            }
            return 0;
        }
        case WM_LBUTTONUP: {
            if (m_isSelectingTextDrag) {
                m_isSelectingTextDrag = false;
                if (GetCapture() == hwnd) ReleaseCapture();
                return 0;
            }
            if (m_isDraggingTextItem) {
                const uint64_t dragId = m_draggingTextId;
                const AnnotatorStroke before = m_dragTextBefore;
                const bool moved = m_dragTextMoved;
                m_isDraggingTextItem = false;
                m_dragTextMoved = false;
                if (GetCapture() == hwnd) ReleaseCapture();
                if (moved) {
                    std::optional<AnnotatorStroke> finalStroke;
                    {
                        std::lock_guard lock(m_stateMutex);
                        finalStroke = m_document.findStrokeById(dragId);
                        if (finalStroke.has_value()) {
                            (void)m_document.mutateStrokeInPlaceWithoutHistory(dragId, before);
                            (void)m_document.updateStrokeById(dragId, *finalStroke);
                        }
                    }
                    renderCanvas();
                    redrawToolbarIfVisible();
                    broadcastStateChanged();
                }
                return 0;
            }
            if (m_activePointerId == 0 && !isSynthesizedPointerMouseEvent()) endInputStroke(true);
            return 0;
        }
        case WM_RBUTTONUP:
            // 绘制中途右键仅撤销当前未落定的这一笔；文本编辑态右键提交并退出编辑
            if (m_isEditingText) { commitActiveTextEdit(/*commit=*/true); return 0; }
            if (m_isDrawingStroke) endInputStroke(false);
            return 0;
        case WM_CAPTURECHANGED:
            if (m_isSelectingTextDrag) { m_isSelectingTextDrag = false; return 0; }
            if (m_isDraggingTextItem) {
                const uint64_t dragId = m_draggingTextId;
                const AnnotatorStroke before = m_dragTextBefore;
                const bool moved = m_dragTextMoved;
                m_isDraggingTextItem = false;
                m_dragTextMoved = false;
                if (moved) {
                    std::optional<AnnotatorStroke> finalStroke;
                    {
                        std::lock_guard lock(m_stateMutex);
                        finalStroke = m_document.findStrokeById(dragId);
                        if (finalStroke.has_value()) {
                            (void)m_document.mutateStrokeInPlaceWithoutHistory(dragId, before);
                            (void)m_document.updateStrokeById(dragId, *finalStroke);
                        }
                    }
                    renderCanvas();
                    redrawToolbarIfVisible();
                    broadcastStateChanged();
                }
                return 0;
            }
            if (m_isDrawingStroke || m_isErasingDrag) endInputStroke(true);
            return 0;
        case WM_MOUSEWHEEL:
            handleCanvasWheel(GET_WHEEL_DELTA_WPARAM(wParam), (GET_KEYSTATE_WPARAM(wParam) & MK_CONTROL) != 0);
            return 0;
        case WM_IME_STARTCOMPOSITION:
            if (m_isEditingText) {
                syncTextImeWindowPosition();
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        case WM_IME_COMPOSITION:
            if (m_isEditingText) {
                HIMC hImc = ImmGetContext(hwnd);
                if (hImc) {
                    if (lParam & GCS_COMPSTR) {
                        const LONG bytes = ImmGetCompositionStringW(hImc, GCS_COMPSTR, nullptr, 0);
                        if (bytes > 0) {
                            m_imeCompStr.assign(static_cast<size_t>(bytes) / sizeof(wchar_t), L'\0');
                            ImmGetCompositionStringW(hImc, GCS_COMPSTR, m_imeCompStr.data(), static_cast<DWORD>(bytes));
                        } else {
                            m_imeCompStr.clear();
                        }
                        m_textCaretBlinkTickMs = GetTickCount64();
                        renderCanvas();
                    }
                    if (lParam & GCS_RESULTSTR) {
                        const LONG bytes = ImmGetCompositionStringW(hImc, GCS_RESULTSTR, nullptr, 0);
                        if (bytes > 0) {
                            std::wstring res(static_cast<size_t>(bytes) / sizeof(wchar_t), L'\0');
                            ImmGetCompositionStringW(hImc, GCS_RESULTSTR, res.data(), static_cast<DWORD>(bytes));
                            m_imeCompStr.clear();
                            (void)annotator_text::insertText(m_textBuffer, m_textCaret, m_textSelAnchor, res);
                            m_textCaretBlinkTickMs = GetTickCount64();
                            renderCanvas();
                        }
                        ImmReleaseContext(hwnd, hImc);
                        syncTextImeWindowPosition();
                        return 0;
                    }
                    ImmReleaseContext(hwnd, hImc);
                    syncTextImeWindowPosition();
                }
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        case WM_IME_ENDCOMPOSITION:
            if (!m_imeCompStr.empty()) {
                m_imeCompStr.clear();
                renderCanvas();
            }
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        case WM_IME_CHAR:
            return m_isEditingText ? 0 : DefWindowProcW(hwnd, msg, wParam, lParam);
        case WM_CHAR:
            if (m_isEditingText && handleTextEditorChar(static_cast<wchar_t>(wParam))) {
                return 0;
            }
            return 0;
        case WM_KEYDOWN: {
            if (m_isEditingText) {
                if (wParam == VK_PROCESSKEY) {
                    return DefWindowProcW(hwnd, msg, wParam, lParam);
                }
                if (handleTextEditorKeyDown(wParam)) {
                    return 0;
                }
                return DefWindowProcW(hwnd, msg, wParam, lParam);
            }
            const WPARAM resolvedVk = tools3000::core::WindowImeGuard::resolveShortcutVirtualKey(
                hwnd, wParam, lParam, false);
            handleCanvasKeyDown(resolvedVk);
            return 0;
        }
        case WM_KEYUP:
            if (wParam == VK_SHIFT && m_isDrawingStroke && m_activeStroke.points.size() >= 2 &&
                m_activeStroke.tool != AnnotatorTool::Pen && m_activeStroke.tool != AnnotatorTool::Highlighter) {
                m_activeStroke.points[1] = m_cursorCanvasPt;
                renderCanvas();
            }
            return 0;
        case WM_DISPLAYCHANGE:
            if (isActive()) {
                syncCanvasViewportToVirtualDesktop();
                renderCanvas();
                if (m_toolbarHwnd && IsWindowVisible(m_toolbarHwnd)) {
                    updateToolbarPlacement(/*resetToDefaultIfUnset=*/false);
                    renderToolbar();
                }
            }
            return 0;
        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

LRESULT ScreenAnnotatorOverlay::handleToolbarMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (KeyboardPipeline::filterWindowMessage(hwnd, msg, wParam, lParam)) return 0;

    switch (msg) {
        case WM_MOUSEACTIVATE: return MA_NOACTIVATE;
        case WM_ERASEBKGND:    return 1;
        case WM_SETCURSOR: {
            const bool clickable = (m_hoveredToolbarItem != ToolbarItemKind::None &&
                                    m_hoveredToolbarItem != ToolbarItemKind::Grip);
            SetCursor(LoadCursorW(nullptr, clickable ? IDC_HAND : IDC_SIZEALL));
            return TRUE;
        }
        case WM_DPICHANGED: {
            const auto* rc = reinterpret_cast<const RECT*>(lParam);
            const HMONITOR targetMon = rc ? MonitorFromRect(rc, MONITOR_DEFAULTTONEAREST) : nullptr;
            const float nextScale = targetMon
                ? tools3000::core::WinUtils::getUiScaleForMonitor(targetMon)
                : tools3000::core::WinUtils::getUiScale(hwnd);
            m_toolbarDpiScale = std::clamp(
                nextScale,
                tools3000::core::dpi::MinUserUiScale,
                tools3000::core::dpi::MaxEffectiveUiScale);
            m_toolbarLayout = computeAnnotatorToolbarLayout(m_toolbarDpiScale);
            if (rc) {
                SetWindowPos(hwnd, HWND_TOPMOST, rc->left, rc->top,
                             m_toolbarLayout.windowWidth, m_toolbarLayout.windowHeight, SWP_NOACTIVATE);
            }
            renderToolbar();
            return 0;
        }
        case WM_LBUTTONDOWN: {
            const auto hit = hitTestAnnotatorToolbar(
                m_toolbarLayout, static_cast<float>(GET_X_LPARAM(lParam)), static_cast<float>(GET_Y_LPARAM(lParam)));
            if (hit == ToolbarItemKind::None || hit == ToolbarItemKind::Grip) {
                m_draggingToolbar = true;
                GetCursorPos(&m_toolbarDragStartCursor);
                RECT wr{};
                GetWindowRect(hwnd, &wr);
                m_toolbarDragStartWin = POINT{wr.left, wr.top};
                SetCapture(hwnd);
                return 0;
            }
            m_pressedToolbarItem = hit;
            SetCapture(hwnd);
            renderToolbar();
            return 0;
        }
        case WM_MOUSEMOVE: {
            if (!m_toolbarTrackingMouse) {
                TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
                if (TrackMouseEvent(&tme)) m_toolbarTrackingMouse = true;
            }
            if (m_draggingToolbar) {
                POINT cur{};
                if (GetCursorPos(&cur)) {
                    const POINT clamped = clampOriginToVirtualDesktop(
                        m_toolbarDragStartWin.x + (cur.x - m_toolbarDragStartCursor.x),
                        m_toolbarDragStartWin.y + (cur.y - m_toolbarDragStartCursor.y),
                        m_toolbarLayout.windowWidth, m_toolbarLayout.windowHeight);
                    m_hasCustomToolbarPos = true;
                    m_customToolbarPos = clamped;
                    SetWindowPos(hwnd, HWND_TOPMOST, clamped.x, clamped.y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                }
                return 0;
            }
            const auto hit = hitTestAnnotatorToolbar(
                m_toolbarLayout, static_cast<float>(GET_X_LPARAM(lParam)), static_cast<float>(GET_Y_LPARAM(lParam)));
            if (hit != m_hoveredToolbarItem) { m_hoveredToolbarItem = hit; renderToolbar(); }
            return 0;
        }
        case WM_LBUTTONUP: {
            // 必须先快照拖拽/按压状态并复位后再调 ReleaseCapture()：
            // ReleaseCapture() 同步触发 WM_CAPTURECHANGED 会立即清空 m_pressedToolbarItem，
            // 若先 ReleaseCapture 再读状态会导致全部工具栏按钮永远点击无响应！
            const bool wasDragging = m_draggingToolbar;
            const ToolbarItemKind pressed = m_pressedToolbarItem;
            m_draggingToolbar = false;
            m_pressedToolbarItem = ToolbarItemKind::None;
            if (GetCapture() == hwnd) ReleaseCapture();
            if (wasDragging) return 0;
            const auto hit = hitTestAnnotatorToolbar(
                m_toolbarLayout, static_cast<float>(GET_X_LPARAM(lParam)), static_cast<float>(GET_Y_LPARAM(lParam)));
            if (pressed != ToolbarItemKind::None && pressed == hit) handleToolbarItemClick(pressed);
            else renderToolbar();
            return 0;
        }
        case WM_RBUTTONDOWN:
        case WM_RBUTTONUP:
            return 0;
        case WM_MOUSELEAVE:
            m_toolbarTrackingMouse = false;
            if (m_hoveredToolbarItem != ToolbarItemKind::None) { m_hoveredToolbarItem = ToolbarItemKind::None; renderToolbar(); }
            return 0;
        case WM_MOUSEWHEEL:
            if (m_activeTool == AnnotatorTool::Text || m_isEditingText) {
                setFontSize(stepAnnotatorFontSizeByWheel(m_activeFontSize, GET_WHEEL_DELTA_WPARAM(wParam)));
            } else {
                setStrokeWidth(stepAnnotatorStrokeWidthByWheel(m_activeStrokeWidth, GET_WHEEL_DELTA_WPARAM(wParam)));
            }
            return 0;
        case WM_CANCELMODE:
        case WM_CAPTURECHANGED: {
            const bool needRedraw = (m_pressedToolbarItem != ToolbarItemKind::None);
            m_draggingToolbar = false;
            m_pressedToolbarItem = ToolbarItemKind::None;
            if (msg == WM_CANCELMODE && GetCapture() == hwnd) ReleaseCapture();
            if (needRedraw) renderToolbar();
            return 0;
        }
        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

}  // namespace tools3000::ui
