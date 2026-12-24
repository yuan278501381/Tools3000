// ─────────────────────────────────────────────────────────────────────────────
// ScreenAnnotatorZoomBridge.cpp — 电影级放大态 Alt+左键瞬态激光画圈引擎 (Issue #164)
//
// 架构特性：
//   1. 1ns 热路径零阻塞预检：非放大态下直接返回 false，零锁、零内存分配；
//   2. 放大活跃期正常左键 100% 穿透底层应用，按住 Alt+左键拖动即时在放大画面上画红圈强调：
//      - 落笔自动通知 CinemaZoomEngine 暂停跟焦锁镜，画面稳如泰山；
//      - 线宽随实时放大倍率反向柔和补偿，避免 2x~4x 放大后显得笨重；
//      - 松手即恢复跟焦，笔迹清晰驻留 2.5s 后在 350ms 内丝滑淡出消散，
//        淡出完成且未打开持久画板时自动隐匿释放画布与物理工作集，0 常驻开销。
//   3. 100% 复用 ScreenAnnotatorOverlay 现有 DirectComposition 矢量管线，0 新建窗口。
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/ScreenAnnotatorOverlay.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/SpotlightOverlay.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>

namespace tools3000::ui {

float ScreenAnnotatorOverlay::computeZoomLaserStrokeOpacity(
    uint64_t ageMs, uint64_t holdMs, uint64_t fadeMs) noexcept {
    if (ageMs <= holdMs) {
        return 1.0f;
    }
    if (fadeMs == 0) {
        return 0.0f;
    }
    const uint64_t elapsedFade = ageMs - holdMs;
    if (elapsedFade >= fadeMs) {
        return 0.0f;
    }
    const float t = static_cast<float>(elapsedFade) / static_cast<float>(fadeMs);
    // Cubic ease-out 淡出曲线，消散自然柔和不生硬
    const float inv = 1.0f - std::clamp(t, 0.0f, 1.0f);
    return inv * inv;
}

float ScreenAnnotatorOverlay::computeZoomCompensatedStrokeWidth(
    float baseWidth, float zoomLevel) noexcept {
    const float safeBase = std::clamp(baseWidth, 1.5f, 24.0f);
    const float safeZoom = (std::max)(1.0f, zoomLevel);
    // 温和反向倍率补偿：2x 下约收窄至 0.62x，既精致又不至于细到失真
    const float factor = 1.0f / std::pow(safeZoom, 0.70f);
    return std::clamp(safeBase * factor, 1.6f, safeBase);
}

bool ScreenAnnotatorOverlay::hasActiveZoomLaserStrokes() const noexcept {
    return m_hasZoomLaserContent.load(std::memory_order_acquire);
}

bool ScreenAnnotatorOverlay::handleZoomQuickDrawMouseEvent(WPARAM wParam, POINT screenPt) noexcept {
    if (!m_initialized) return false;

    const bool currentlyDrawing = m_zoomQuickDrawActive.load(std::memory_order_acquire);

    // 非放大态下若残留活动态，安全收口并放行
    if (!CinemaZoomEngine::instance().isActive()) {
        if (currentlyDrawing) {
            m_zoomQuickDrawActive.store(false, std::memory_order_release);
            CinemaZoomEngine::instance().setFollowCursorPaused(false);
            dispatchToUiThread([this]() { endZoomQuickDrawOnUiThread(false); });
        }
        return false;
    }

    // 若完整屏幕画图已在绘画态或截图浮层正激活，交由它们原生处理
    if (mode() == AnnotatorMode::Drawing ||
        tools3000::core::KeyboardHook::instance().isAnyCaptureOverlayVisible()) {
        return false;
    }

    if (wParam == WM_LBUTTONDOWN) {
        const bool altDown = ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0);
        if (!altDown) {
            return false;
        }
        m_zoomQuickDrawActive.store(true, std::memory_order_release);
        CinemaZoomEngine::instance().setFollowCursorPaused(true);
        dispatchToUiThread([this, screenPt]() { beginZoomQuickDrawOnUiThread(screenPt); });
        return true;  // 吞掉 Alt+左键按下，防止误触底层窗口菜单或拖拽
    }

    if (wParam == WM_MOUSEMOVE) {
        if (!currentlyDrawing) return false;
        dispatchToUiThread([this, screenPt]() { appendZoomQuickDrawPointOnUiThread(screenPt); });
        return false;  // 光标平滑移动不吞事件，确保系统光标实时跟手
    }

    if (wParam == WM_LBUTTONUP) {
        if (!currentlyDrawing) return false;
        m_zoomQuickDrawActive.store(false, std::memory_order_release);
        CinemaZoomEngine::instance().setFollowCursorPaused(false);
        dispatchToUiThread([this]() { endZoomQuickDrawOnUiThread(true); });
        return true;  // 与按下对称吞掉松开，防止底层软件收到悬空 MouseUp
    }

    return false;
}

void ScreenAnnotatorOverlay::onCinemaZoomSessionEnded() noexcept {
    if (m_zoomQuickDrawActive.exchange(false, std::memory_order_acq_rel)) {
        CinemaZoomEngine::instance().setFollowCursorPaused(false);
    }
    if (!m_hasZoomLaserContent.load(std::memory_order_acquire)) {
        return;
    }
    dispatchToUiThread([this]() { clearZoomLaserStrokesOnUiThread(/*releaseSurfaceIfInactive=*/true); });
}

void ScreenAnnotatorOverlay::beginZoomQuickDrawOnUiThread(POINT screenPt) {
    if (!m_initialized || !ensureWindowsCreated()) return;

    if (!isActive()) {
        syncCanvasViewportToVirtualDesktop();
        applyCanvasPassthroughStyle(/*passthrough=*/true);
        if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
            ShowWindow(m_canvasHwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(m_canvasHwnd, HWND_TOPMOST, m_canvasRect.x, m_canvasRect.y,
                         m_canvasRect.width, m_canvasRect.height,
                         SWP_NOACTIVATE | SWP_SHOWWINDOW);
            if (CinemaZoomEngine::instance().isVirtualCursorSyncActive()) {
                SpotlightOverlay::instance().raiseZOrderForDraw();
            }
        }
    }

    RECT zoomRect{};
    float curZoom = 1.0f;
    (void)CinemaZoomEngine::instance().getCurrentVisibleViewport(zoomRect, curZoom);

    const float cx = static_cast<float>(screenPt.x - m_canvasRect.x);
    const float cy = static_cast<float>(screenPt.y - m_canvasRect.y);

    ZoomLaserStroke z{};
    z.drawing = true;
    z.finishedTickMs = 0;
    z.stroke.tool = AnnotatorTool::Pen;
    z.stroke.color = resolveAnnotatorColor(
        m_activeColorHex.empty() ? "#EF4444" : m_activeColorHex, 1.0f);
    z.stroke.strokeWidth = computeZoomCompensatedStrokeWidth((std::max)(4.5f, m_activeStrokeWidth), curZoom);
    z.stroke.variableWidth = false;
    z.stroke.points.push_back(AnnotatorPoint{cx, cy, 0.5f});

    {
        std::lock_guard lock(m_zoomLaserMutex);
        // 清理任何未收尾的旧草稿态防重入叠加
        for (auto& s : m_zoomLaserStrokes) {
            if (s.drawing) {
                s.drawing = false;
                s.finishedTickMs = GetTickCount64();
            }
        }
        m_zoomLaserStrokes.push_back(std::move(z));
        if (m_zoomLaserStrokes.size() > 32) {
            m_zoomLaserStrokes.erase(m_zoomLaserStrokes.begin());
        }
    }
    m_hasZoomLaserContent.store(true, std::memory_order_release);

    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
        SetTimer(m_canvasHwnd, kZoomLaserFadeTimerId, kZoomLaserFadeTickMs, nullptr);
    }
    requestCanvasRender(/*immediate=*/true);
}

void ScreenAnnotatorOverlay::appendZoomQuickDrawPointOnUiThread(POINT screenPt) {
    if (!m_hasZoomLaserContent.load(std::memory_order_acquire)) return;
    const float cx = static_cast<float>(screenPt.x - m_canvasRect.x);
    const float cy = static_cast<float>(screenPt.y - m_canvasRect.y);
    const AnnotatorPoint nextPt{cx, cy, 0.5f};

    bool appended = false;
    {
        std::lock_guard lock(m_zoomLaserMutex);
        if (!m_zoomLaserStrokes.empty() && m_zoomLaserStrokes.back().drawing) {
            auto& pts = m_zoomLaserStrokes.back().stroke.points;
            if (shouldAppendFreehandPoint(pts, nextPt)) {
                pts.push_back(nextPt);
                appended = true;
            }
        }
    }
    if (appended) {
        requestCanvasRender(/*immediate=*/false);
    }
}

void ScreenAnnotatorOverlay::endZoomQuickDrawOnUiThread(bool commit) {
    const uint64_t now = GetTickCount64();
    bool hasAny = false;
    {
        std::lock_guard lock(m_zoomLaserMutex);
        if (!m_zoomLaserStrokes.empty() && m_zoomLaserStrokes.back().drawing) {
            if (!commit) {
                m_zoomLaserStrokes.pop_back();
            } else {
                m_zoomLaserStrokes.back().drawing = false;
                m_zoomLaserStrokes.back().finishedTickMs = now;
            }
        }
        hasAny = !m_zoomLaserStrokes.empty();
    }
    m_hasZoomLaserContent.store(hasAny, std::memory_order_release);

    if (!hasAny) {
        clearZoomLaserStrokesOnUiThread(/*releaseSurfaceIfInactive=*/true);
        return;
    }
    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
        SetTimer(m_canvasHwnd, kZoomLaserFadeTimerId, kZoomLaserFadeTickMs, nullptr);
    }
    requestCanvasRender(/*immediate=*/true);
}

void ScreenAnnotatorOverlay::clearZoomLaserStrokesOnUiThread(bool releaseSurfaceIfInactive) {
    {
        std::lock_guard lock(m_zoomLaserMutex);
        m_zoomLaserStrokes.clear();
    }
    m_hasZoomLaserContent.store(false, std::memory_order_release);

    if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
        KillTimer(m_canvasHwnd, kZoomLaserFadeTimerId);
    }

    if (isActive()) {
        requestCanvasRender(/*immediate=*/true);
        return;
    }

    if (releaseSurfaceIfInactive) {
        if (m_canvasHwnd && IsWindow(m_canvasHwnd)) {
            KillTimer(m_canvasHwnd, kCanvasRenderTimerId);
            ShowWindow(m_canvasHwnd, SW_HIDE);
        }
        m_canvasRenderPending = false;
        releaseCanvasGraphicsResources();
        tools3000::core::WinUtils::trimWorkingSet();
    }
}

void ScreenAnnotatorOverlay::tickZoomLaserFade() {
    const uint64_t now = GetTickCount64();
    bool anyActiveOrHolding = false;
    bool anyChanged = false;

    {
        std::lock_guard lock(m_zoomLaserMutex);
        for (auto it = m_zoomLaserStrokes.begin(); it != m_zoomLaserStrokes.end();) {
            if (it->drawing) {
                anyActiveOrHolding = true;
                ++it;
                continue;
            }
            const uint64_t age = (now >= it->finishedTickMs) ? (now - it->finishedTickMs) : 0;
            if (age >= kZoomLaserHoldMs + kZoomLaserFadeMs) {
                it = m_zoomLaserStrokes.erase(it);
                anyChanged = true;
                continue;
            }
            if (age >= kZoomLaserHoldMs) {
                anyChanged = true;
            }
            anyActiveOrHolding = true;
            ++it;
        }
    }

    if (!anyActiveOrHolding) {
        clearZoomLaserStrokesOnUiThread(/*releaseSurfaceIfInactive=*/true);
        return;
    }
    if (anyChanged) {
        requestCanvasRender(/*immediate=*/true);
    }
}

void ScreenAnnotatorOverlay::renderZoomLaserStrokes(
    ID2D1RenderTarget* rt, ID2D1Factory* factory, ID2D1SolidColorBrush* brush) {
    if (!rt || !factory || !brush || !m_hasZoomLaserContent.load(std::memory_order_acquire)) {
        return;
    }

    std::vector<ZoomLaserStroke> snapshot;
    {
        std::lock_guard lock(m_zoomLaserMutex);
        snapshot = m_zoomLaserStrokes;
    }
    if (snapshot.empty()) return;

    const uint64_t now = GetTickCount64();
    for (const auto& item : snapshot) {
        if (item.stroke.points.empty()) continue;
        float opacity = 1.0f;
        if (!item.drawing) {
            const uint64_t age = (now >= item.finishedTickMs) ? (now - item.finishedTickMs) : 0;
            opacity = computeZoomLaserStrokeOpacity(age, kZoomLaserHoldMs, kZoomLaserFadeMs);
            if (opacity <= 0.005f) continue;
        }

        // 外圈柔和发光晕（演示级激光笔立体感，浅色/深色背景均清晰可见）
        AnnotatorStroke glow = item.stroke;
        glow.strokeWidth = item.stroke.strokeWidth + 4.5f;
        glow.color.a = 0.28f * opacity;
        renderSingleStroke(rt, factory, brush, glow, false);

        // 主高对比矢量笔芯
        AnnotatorStroke core = item.stroke;
        core.color.a = 0.96f * opacity;
        renderSingleStroke(rt, factory, brush, core, false);
    }
}

}  // namespace tools3000::ui
