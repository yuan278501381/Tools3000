// ─────────────────────────────────────────────────────────────────────────────
// CaptureOverlayMultiMonitor.cpp — 多屏独立覆盖层窗口拓扑管理与按物理屏去死区抓屏
//
// 职责:
//   1. 枚举真实物理显示器并基于 CaptureMultiMonitorPolicy 创建主宿主 + 副屏独立不透明覆盖层；
//   2. 严格移除标准全屏截图的 WS_EX_LAYERED，解锁 DXGI Flip-Model DirectFlip 零拷贝直通；
//   3. 统一托管所有主副覆盖层窗口的显示、隐藏、置顶、NonRudeHWND 与销毁，杜绝孤儿窗口；
//   4. 提供按物理屏切片的 BitBlt 抓屏，直接跳过异构拼接多屏中的 40%+ 空气死区。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureOverlay.h"
#include "capture/PinBorderChromeWindow.h"
#include "capture/CaptureBackend.h"
#include "capture/CursorOverlay.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"
#include <algorithm>
#include <utility>

namespace tools3000::capture {

namespace {

struct PhysicalMonitorEnumCtx {
    std::vector<RECT> rects;
    std::vector<float> scales;
};

void enumeratePhysicalMonitors(PhysicalMonitorEnumCtx& out) {
    out.rects.clear();
    out.scales.clear();
    EnumDisplayMonitors(
        nullptr, nullptr,
        [](HMONITOR hMon, HDC, LPRECT, LPARAM lParam) -> BOOL {
            auto* ctx = reinterpret_cast<PhysicalMonitorEnumCtx*>(lParam);
            if (!ctx) return TRUE;
            MONITORINFO mi{};
            mi.cbSize = sizeof(mi);
            if (GetMonitorInfoW(hMon, &mi)) {
                if (mi.rcMonitor.right > mi.rcMonitor.left && mi.rcMonitor.bottom > mi.rcMonitor.top) {
                    ctx->rects.push_back(mi.rcMonitor);
                    ctx->scales.push_back(core::WinUtils::getUiScaleForMonitor(hMon));
                }
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&out));
}

} // namespace

const CaptureMonitorViewportSpec* CaptureOverlay::findViewportSpecByHwnd(HWND hwnd) const noexcept {
    if (!hwnd) return nullptr;
    for (const auto& [h, spec] : m_viewportBindings) {
        if (h == hwnd) return &spec;
    }
    return nullptr;
}

HWND CaptureOverlay::visibleViewportForMonitor(HMONITOR monitor) const noexcept {
    if (!m_monitorPlan.usePerMonitorWindows) return isOverlayVisible() ? m_hwnd : nullptr;
    for (const auto& [hwnd, spec] : m_viewportBindings) {
        if (IsWindowVisible(hwnd) && MonitorFromRect(&spec.screenRect, MONITOR_DEFAULTTONULL) == monitor) {
            return hwnd;
        }
    }
    return nullptr;
}

bool CaptureOverlay::isOwnedOverlayHwnd(HWND hwnd) const noexcept {
    if (!hwnd) return false;
    if (hwnd == m_hwnd) return true;
    for (HWND sec : m_secondaryHwnds) {
        if (sec == hwnd) return true;
    }
    return false;
}

void CaptureOverlay::showOrHideSecondaryWindows(bool show) noexcept {
    for (const auto& [h, spec] : m_viewportBindings) {
        if (!h || h == m_hwnd || !IsWindow(h)) continue;
        if (show) {
            SetWindowPos(
                h, HWND_TOPMOST,
                spec.screenRect.left, spec.screenRect.top,
                spec.width, spec.height,
                SWP_SHOWWINDOW | SWP_NOACTIVATE);
        } else {
            ShowWindow(h, SW_HIDE);
        }
    }
}

void CaptureOverlay::syncSecondaryWindowsTopmost() noexcept {
    for (HWND sec : m_secondaryHwnds) {
        if (sec && IsWindow(sec) && IsWindowVisible(sec)) {
            SetWindowPos(sec, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

void CaptureOverlay::destroyAllOverlayWindows() noexcept {
    m_renderer.releaseWindowResources();
    auto secondaryCopy = std::move(m_secondaryHwnds);
    m_secondaryHwnds.clear();
    m_viewportBindings.clear();
    m_monitorPlan = {};
    m_state.hasLogicalCanvasBounds = false;
    m_state.logicalCanvasOrigin = {0, 0};
    m_state.logicalCanvasSize = {0, 0};

    for (HWND sec : secondaryCopy) {
        if (sec && IsWindow(sec)) {
            DestroyWindow(sec);
        }
    }
    if (m_hwnd) {
        HWND primaryToDestroy = m_hwnd;
        m_hwnd = nullptr;
        if (IsWindow(primaryToDestroy)) {
            DestroyWindow(primaryToDestroy);
        }
    }
}

bool CaptureOverlay::createOverlayWindow(
    HINSTANCE hInstance,
    const RECT* customBounds,
    bool layeredPerPixelAlpha) {
    destroyAllOverlayWindows();

    WNDCLASSEXW wc = {sizeof(wc)};
    wc.style = CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS;
    wc.lpfnWndProc = staticWndProc;
    wc.hInstance = hInstance;
    wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
    wc.lpszClassName = L"Tools3000_CaptureOverlay";
    RegisterClassExW(&wc);

    RECT virtualBounds{};
    if (customBounds) {
        virtualBounds = RECT{
            customBounds->left,
            customBounds->top,
            customBounds->left + (std::max)(320L, customBounds->right - customBounds->left),
            customBounds->top + (std::max)(240L, customBounds->bottom - customBounds->top)
        };
    } else {
        const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        const int vw = (std::max)(1, GetSystemMetrics(SM_CXVIRTUALSCREEN));
        const int vh = (std::max)(1, GetSystemMetrics(SM_CYVIRTUALSCREEN));
        virtualBounds = RECT{vx, vy, vx + vw, vy + vh};
    }

    POINT cursorScreen{};
    GetCursorPos(&cursorScreen);

    const std::string configuredRenderer =
        core::ConfigManager::instance().get<std::string>("/capture/overlayRenderer", "auto");
    const CaptureOverlayRendererPreference rendererPref =
        multi_monitor_policy::parseOverlayRendererPreference(configuredRenderer);
    m_renderer.setRendererPreference(rendererPref);

    const bool wantOpaqueDirectComp =
        (!layeredPerPixelAlpha && rendererPref != CaptureOverlayRendererPreference::Software);
    const bool wantTransparentDirectComp =
        (layeredPerPixelAlpha && rendererPref != CaptureOverlayRendererPreference::Software);

    PhysicalMonitorEnumCtx monCtx{};
    const bool allowPerMonitor = (!customBounds && !layeredPerPixelAlpha && wantOpaqueDirectComp);
    if (allowPerMonitor) {
        enumeratePhysicalMonitors(monCtx);
    }

    m_monitorPlan = multi_monitor_policy::buildCaptureMonitorViewports(
        virtualBounds,
        monCtx.rects,
        cursorScreen,
        monCtx.scales,
        allowPerMonitor);

    const DWORD exStyle = layeredPerPixelAlpha
        ? multi_monitor_policy::resolveTransparentOverlayExStyle(wantTransparentDirectComp)
        : multi_monitor_policy::resolveCaptureOverlayExStyle(false, wantOpaqueDirectComp);
    m_viewportBindings.reserve(m_monitorPlan.viewports.size());

    for (const auto& spec : m_monitorPlan.viewports) {
        HWND h = CreateWindowExW(
            exStyle,
            wc.lpszClassName, nullptr,
            WS_POPUP,
            spec.screenRect.left, spec.screenRect.top,
            spec.width, spec.height,
            nullptr, nullptr, hInstance, this);
        if (!h) {
            LOG_ERROR("CaptureOverlay: failed to create viewport window {}x{} at ({}, {})",
                      spec.width, spec.height, spec.screenRect.left, spec.screenRect.top);
            destroyAllOverlayWindows();
            return false;
        }
        SetPropW(h, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        m_viewportBindings.emplace_back(h, spec);
        if (spec.isPrimaryHost) {
            m_hwnd = h;
        } else {
            m_secondaryHwnds.push_back(h);
        }
    }

    if (!m_hwnd && !m_viewportBindings.empty()) {
        m_hwnd = m_viewportBindings.front().first;
    }
    if (!m_hwnd) {
        destroyAllOverlayWindows();
        return false;
    }

    m_state.logicalCanvasOrigin = m_monitorPlan.virtualOrigin;
    m_state.logicalCanvasSize = m_monitorPlan.logicalCanvasSize;
    m_state.hasLogicalCanvasBounds = true;

    bool rendererReady = m_renderer.initializeViewports(
        m_hwnd,
        m_viewportBindings,
        m_monitorPlan,
        m_state,
        /*useLayeredPerPixelAlpha=*/(layeredPerPixelAlpha && !wantTransparentDirectComp),
        /*useTransparentComposition=*/wantTransparentDirectComp);

    // DirectComposition 不可用时安全降级：
    // - 透明非模态编辑态 -> 销毁 WS_EX_NOREDIRECTIONBITMAP 窗口并重建 WS_EX_LAYERED 软件分层窗口兜底；
    // - 不透明截屏态 -> 销毁 WS_EX_NOREDIRECTIONBITMAP 窗口并重建标准窗走 Software D2D 兜底！
    if (!rendererReady && (wantOpaqueDirectComp || wantTransparentDirectComp)) {
        LOG_WARN("CaptureOverlay: DirectComposition unavailable (pref={}, transparent={}), rebuilding window for software fallback",
                 multi_monitor_policy::overlayRendererPreferenceToString(rendererPref),
                 wantTransparentDirectComp ? "true" : "false");
        destroyAllOverlayWindows();

        const DWORD swExStyle = wantTransparentDirectComp
            ? multi_monitor_policy::resolveTransparentOverlayExStyle(false)
            : multi_monitor_policy::resolveCaptureOverlayExStyle(false, false);
        const int vw = (std::max)(1, static_cast<int>(virtualBounds.right - virtualBounds.left));
        const int vh = (std::max)(1, static_cast<int>(virtualBounds.bottom - virtualBounds.top));
        HWND swHwnd = CreateWindowExW(
            swExStyle,
            wc.lpszClassName, nullptr,
            WS_POPUP,
            virtualBounds.left, virtualBounds.top,
            vw, vh,
            nullptr, nullptr, hInstance, this);
        if (!swHwnd) {
            LOG_ERROR("CaptureOverlay: failed to create software fallback window {}x{}", vw, vh);
            return false;
        }
        SetPropW(swHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        m_hwnd = swHwnd;

        CaptureMonitorViewportSpec single{};
        single.screenRect = virtualBounds;
        single.logicalOffsetX = 0;
        single.logicalOffsetY = 0;
        single.width = vw;
        single.height = vh;
        single.uiScale = m_state.dpiScale;
        single.isPrimaryHost = true;
        m_monitorPlan = {};
        m_monitorPlan.virtualOrigin = {virtualBounds.left, virtualBounds.top};
        m_monitorPlan.logicalCanvasSize = {vw, vh};
        m_monitorPlan.viewports = {single};
        m_monitorPlan.primaryHostIndex = 0;
        m_monitorPlan.usePerMonitorWindows = false;
        m_viewportBindings.emplace_back(m_hwnd, single);
        m_state.logicalCanvasOrigin = m_monitorPlan.virtualOrigin;
        m_state.logicalCanvasSize = m_monitorPlan.logicalCanvasSize;
        m_state.hasLogicalCanvasBounds = true;

        m_renderer.setRendererPreference(CaptureOverlayRendererPreference::Software);
        rendererReady = m_renderer.initialize(
            m_hwnd, m_state, /*useLayeredPerPixelAlpha=*/wantTransparentDirectComp, /*useTransparentComposition=*/false);
    }

    if (!rendererReady) {
        LOG_ERROR("截图覆盖层 Direct2D 初始化失败");
        destroyAllOverlayWindows();
        return false;
    }

    // 极端精简驱动降级为软件单窗 HwndRenderTarget 时，自动收拢回单虚拟桌面覆盖窗保障 100% 可用
    if (m_monitorPlan.usePerMonitorWindows && !m_renderer.isMultiViewportActive()) {
        LOG_WARN("CaptureOverlay: hardware multi-viewport unavailable, falling back to single virtual-screen overlay");
        for (HWND sec : m_secondaryHwnds) {
            if (sec && IsWindow(sec)) DestroyWindow(sec);
        }
        m_secondaryHwnds.clear();
        m_viewportBindings.clear();
        SetWindowPos(
            m_hwnd, HWND_TOPMOST,
            virtualBounds.left, virtualBounds.top,
            m_monitorPlan.logicalCanvasSize.cx, m_monitorPlan.logicalCanvasSize.cy,
            SWP_NOACTIVATE);
        CaptureMonitorViewportSpec single{};
        single.screenRect = virtualBounds;
        single.logicalOffsetX = 0;
        single.logicalOffsetY = 0;
        single.width = m_monitorPlan.logicalCanvasSize.cx;
        single.height = m_monitorPlan.logicalCanvasSize.cy;
        single.uiScale = m_state.dpiScale;
        single.isPrimaryHost = true;
        m_monitorPlan.viewports = {single};
        m_monitorPlan.primaryHostIndex = 0;
        m_monitorPlan.usePerMonitorWindows = false;
        m_viewportBindings.emplace_back(m_hwnd, single);
        if (!m_renderer.initialize(m_hwnd, m_state, layeredPerPixelAlpha)) {
            destroyAllOverlayWindows();
            return false;
        }
    }

    m_input.initialize(m_hwnd, m_state, m_renderer,
        [this](){ this->realCancel(); },
        [this](CaptureCompletion completion){ this->confirmSelection(std::move(completion)); }
    );
    m_input.setTextEditingStateChangedCallback([this](bool active) { this->syncCaptureTextEditingBridge(active); });
    m_input.syncImeState(m_hwnd, true);

    if (m_overlayAlive) {
        m_overlayAlive->store(true, std::memory_order_release);
    }
    HWND overlayHwnd = m_hwnd;
    auto aliveToken = m_overlayAlive;
    constexpr UINT WM_INPAINT_REFINE_READY_MSG = WM_APP + 75;
    m_state.markup.setAsyncRefineCallback([overlayHwnd, aliveToken]() {
        if (aliveToken && aliveToken->load(std::memory_order_acquire) &&
            overlayHwnd && IsWindow(overlayHwnd)) {
            PostMessageW(overlayHwnd, WM_INPAINT_REFINE_READY_MSG, 0, 0);
        }
    });

    if (m_monitorPlan.usePerMonitorWindows) {
        LOG_DEBUG("CaptureOverlay: Per-Monitor multi-window mode active ({} displays, logical={}x{}, deadVoid={:.0f}%)",
                  m_viewportBindings.size(),
                  m_monitorPlan.logicalCanvasSize.cx,
                  m_monitorPlan.logicalCanvasSize.cy,
                  multi_monitor_policy::computeDeadVoidRatio(virtualBounds, m_monitorPlan.viewports) * 100.0);
    }

    return true;
}

bool CaptureOverlay::freezeScreen() {
    releaseFrozenSurface();
    const int x = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int y = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int h = GetSystemMetrics(SM_CYVIRTUALSCREEN);

    if (w <= 0 || h <= 0) {
        LOG_ERROR("无效的虚拟屏幕尺寸: {}x{}", w, h);
        return false;
    }

    HDC hdcScreen = GetDC(nullptr);
    if (!hdcScreen) {
        LOG_ERROR("GetDC(nullptr) 失败, error={}", GetLastError());
        return false;
    }
    HDC hdcMem = CreateCompatibleDC(hdcScreen);
    if (!hdcMem) {
        LOG_ERROR("CreateCompatibleDC 失败, error={}", GetLastError());
        ReleaseDC(nullptr, hdcScreen);
        return false;
    }

    BITMAPINFO bitmapInfo{};
    bitmapInfo.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bitmapInfo.bmiHeader.biWidth = w;
    bitmapInfo.bmiHeader.biHeight = -h;  // 自顶向下 DIB
    bitmapInfo.bmiHeader.biPlanes = 1;
    bitmapInfo.bmiHeader.biBitCount = 32;
    bitmapInfo.bmiHeader.biCompression = BI_RGB;
    void* pixels = nullptr;
    HBITMAP bitmap = CreateDIBSection(
        hdcScreen, &bitmapInfo, DIB_RGB_COLORS, &pixels, nullptr, 0);
    if (!bitmap || !pixels) {
        LOG_ERROR("CreateDIBSection 失败, error={}", GetLastError());
        if (bitmap) DeleteObject(bitmap);
        DeleteDC(hdcMem);
        ReleaseDC(nullptr, hdcScreen);
        return false;
    }

    PhysicalMonitorEnumCtx monCtx{};
    enumeratePhysicalMonitors(monCtx);
    const RECT virtualBounds{x, y, x + w, y + h};
    const auto slices = multi_monitor_policy::buildFreezeCaptureSlices(virtualBounds, monCtx.rects);

    PinBorderChromeWindow::instance().suspendForCapture();
    HGDIOBJ previous = SelectObject(hdcMem, bitmap);
    BOOL copied = FALSE;

    // 多屏按真实物理显示器切片 BitBlt：跳过异构拼接中的 40%+ 空气死区（如 5280x2560 竖+横三联屏），显著缩短冻屏延迟
    if (slices.size() >= 2) {
        copied = TRUE;
        for (const auto& s : slices) {
            BOOL ok = BitBlt(
                hdcMem, s.dstX, s.dstY, s.width, s.height,
                hdcScreen, s.screenX, s.screenY, SRCCOPY | CAPTUREBLT);
            if (!ok && (GetLastError() == ERROR_ACCESS_DENIED || GetLastError() == ERROR_INVALID_HANDLE)) {
                ok = BitBlt(
                    hdcMem, s.dstX, s.dstY, s.width, s.height,
                    hdcScreen, s.screenX, s.screenY, SRCCOPY);
            }
            if (!ok) {
                copied = FALSE;
                break;
            }
        }
    }

    if (!copied) {
        copied = BitBlt(hdcMem, 0, 0, w, h, hdcScreen, x, y, SRCCOPY | CAPTUREBLT);
        if (!copied && (GetLastError() == ERROR_ACCESS_DENIED || GetLastError() == ERROR_INVALID_HANDLE)) {
            copied = BitBlt(hdcMem, 0, 0, w, h, hdcScreen, x, y, SRCCOPY);
        }
    }

    if (copied && pixels != nullptr) {
        GdiFlush();
        (void)captureHdrDisplaysIntoVirtualBgra(
            static_cast<std::uint8_t*>(pixels), w, h, w * 4, x, y, 220u);
    }
    PinBorderChromeWindow::instance().resumeAfterCapture();

    if (copied) {
        auto lease = std::make_shared<FrozenSurfaceLease>(bitmap, pixels, w, h, w * 4);
        bitmap = nullptr;
        m_frozenSurface = lease;
        m_state.frozenScreen = FrozenSurfaceLease::wrapAsManagedMat(lease);
        LOG_DEBUG("截图覆盖层桌面底图捕获成功: {}x{} (坐标=[{}, {}])", w, h, x, y);
    } else if (w > 0 && h > 0 && pixels != nullptr) {
        LOG_WARN("截图覆盖层 BitBlt 受系统环境限制 (error={})，启用安全底图兜底", GetLastError());
        std::memset(pixels, 0x1E, static_cast<size_t>(w) * 4 * h);
        auto lease = std::make_shared<FrozenSurfaceLease>(bitmap, pixels, w, h, w * 4);
        bitmap = nullptr;
        m_frozenSurface = lease;
        m_state.frozenScreen = FrozenSurfaceLease::wrapAsManagedMat(lease);
        copied = TRUE;
    } else {
        LOG_ERROR("截图覆盖层 BitBlt 失败, error={}", GetLastError());
        m_state.frozenScreen.release();
    }

    SelectObject(hdcMem, previous);
    if (bitmap) DeleteObject(bitmap);
    DeleteDC(hdcMem);
    ReleaseDC(nullptr, hdcScreen);

    if (copied && !m_state.frozenScreen.empty() && m_state.options.includeCursor) {
        CaptureFrameView frameView;
        frameView.data = m_state.frozenScreen.data;
        frameView.width = m_state.frozenScreen.cols;
        frameView.height = m_state.frozenScreen.rows;
        frameView.stride = static_cast<int>(m_state.frozenScreen.step[0]);
        frameView.format = CapturePixelFormat::Bgra32;
        CursorOverlay cursorOverlay;
        cursorOverlay.applyPermanent(frameView, {x, y, w, h}, true);
    }

    return copied && !m_state.frozenScreen.empty();
}

} // namespace tools3000::capture
