// ─────────────────────────────────────────────────────────────────────────────
// ScrollCaptureOverlayDock.cpp — 单一行动中心 4 边全景预览胶片舱
//
// 设计准则：
//   1. 彻底移除底部冗余 2x2 交付按钮区与顶栏调速按钮，空间 100% 归还全景预览画布；
//   2. 顶栏精简为：标题 (预览 · N 帧) + 撤回上段图标钮 (纵/横/全向全支持) + 裁切后浮现的重置微钮；
//   3. 4 边精工低矮外凸裁切柄（纵向顶/底、横向左/右、全向四边），0px 时绝不显示黑胶囊，
//      >0px 时显示主题自适应磨砂微角标；
//   4. 拖拽按住 Shift 启动 1/5 倍速精细微调，单击/拖拽激活某边后方向键 1px 精调（Shift+方向键 10px）。
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/ScrollCaptureOverlay.h"
#include "capture/FloatingGlassBar.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"

#include <windowsx.h>
#include <algorithm>
#include <cmath>

namespace tools3000::capture {

namespace {

constexpr UINT_PTR kTimerIdDockAutoScroll = 2;
constexpr UINT_PTR kTimerIdLoupeFlush     = 3;
constexpr UINT_PTR kTimerIdLoupeNudgeHide = 4;
constexpr UINT kDockAutoScrollIntervalMs  = 16;
constexpr UINT kLoupeNudgeAutoHideMs      = 950;
constexpr UINT kMsgCropNudge              = WM_APP + 0x52;

void drawDockUndoIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                      const D2D1_RECT_F& box, ID2D1Brush* brush, float s) {
    const float cx = (box.left + box.right) * 0.5f;
    const float cy = (box.top + box.bottom) * 0.5f;
    const float r = (std::min)(box.right - box.left, box.bottom - box.top) * 0.28f;
    const float sw = (std::max)(1.3f, 1.4f * s);
    const D2D1_POINT_2F tip{cx - r * 1.0f, cy - r * 0.24f};
    rt->DrawLine(tip, {tip.x + r * 0.56f, tip.y - r * 0.54f}, brush, sw, roundStroke);
    rt->DrawLine(tip, {tip.x + r * 0.56f, tip.y + r * 0.48f}, brush, sw, roundStroke);
    rt->DrawLine(tip, {cx + r * 0.44f, tip.y}, brush, sw, roundStroke);
    rt->DrawLine({cx + r * 0.44f, tip.y}, {cx + r * 0.88f, cy + r * 0.26f}, brush, sw, roundStroke);
    rt->DrawLine({cx + r * 0.88f, cy + r * 0.26f}, {cx + r * 0.36f, cy + r * 0.80f}, brush, sw, roundStroke);
    rt->DrawLine({cx + r * 0.36f, cy + r * 0.80f}, {cx - r * 0.34f, cy + r * 0.80f}, brush, sw, roundStroke);
}

void drawDockResetCropIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                           const D2D1_RECT_F& box, ID2D1Brush* brush, float s) {
    const float cx = (box.left + box.right) * 0.5f;
    const float cy = (box.top + box.bottom) * 0.5f;
    const float r = (std::min)(box.right - box.left, box.bottom - box.top) * 0.28f;
    const float sw = (std::max)(1.3f, 1.4f * s);
    // 简约环形回位箭头
    rt->DrawEllipse(D2D1::Ellipse({cx, cy}, r * 0.92f, r * 0.92f), brush, sw);
    rt->DrawLine({cx + r * 0.55f, cy - r * 0.95f}, {cx + r * 0.92f, cy - r * 0.32f}, brush, sw, roundStroke);
    rt->DrawLine({cx + r * 0.30f, cy - r * 0.32f}, {cx + r * 0.92f, cy - r * 0.32f}, brush, sw, roundStroke);
}

void drawMiniArrowIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                       float cx, float cy, float size, int dir /*0=up,1=down,2=left,3=right*/,
                       ID2D1Brush* brush, float s) {
    const float sw = (std::max)(1.3f, 1.4f * s);
    const float half = size * 0.36f;
    const float wing = size * 0.26f;
    if (dir == 0 || dir == 1) {
        const bool up = (dir == 0);
        const float tipY = up ? (cy - half) : (cy + half);
        const float tailY = up ? (cy + half) : (cy - half);
        const float wingY = up ? (tipY + wing) : (tipY - wing);
        rt->DrawLine({cx, tailY}, {cx, tipY}, brush, sw, roundStroke);
        rt->DrawLine({cx - wing, wingY}, {cx, tipY}, brush, sw, roundStroke);
        rt->DrawLine({cx + wing, wingY}, {cx, tipY}, brush, sw, roundStroke);
    } else {
        const bool left = (dir == 2);
        const float tipX = left ? (cx - half) : (cx + half);
        const float tailX = left ? (cx + half) : (cx - half);
        const float wingX = left ? (tipX + wing) : (tipX - wing);
        rt->DrawLine({tailX, cy}, {tipX, cy}, brush, sw, roundStroke);
        rt->DrawLine({wingX, cy - wing}, {tipX, cy}, brush, sw, roundStroke);
        rt->DrawLine({wingX, cy + wing}, {tipX, cy}, brush, sw, roundStroke);
    }
}

}  // namespace

SIZE ScrollCaptureOverlay::effectiveCroppedOutputDimensions() const noexcept {
    int fullW = m_dockFullImgW;
    int fullH = m_dockFullImgH;
    if (fullW <= 0 || fullH <= 0) {
        const SIZE dims = ScrollCapture::instance().stitchedDimensions();
        fullW = dims.cx;
        fullH = dims.cy;
    }
    if (fullW <= 0 || fullH <= 0) return SIZE{0, 0};
    if (!m_dockCropModified) return SIZE{fullW, fullH};
    const int effB = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= fullH) ? m_dockCropBottomRow : fullH;
    const int effT = std::clamp(m_dockCropTopRow, 0, effB);
    const int effR = (m_dockCropRightCol > 0 && m_dockCropRightCol <= fullW) ? m_dockCropRightCol : fullW;
    const int effL = std::clamp(m_dockCropLeftCol, 0, effR);
    return SIZE{(std::max)(1, effR - effL), (std::max)(1, effB - effT)};
}

void ScrollCaptureOverlay::resetDockStateForDirectionSwitch() {
    stopDockAutoScrollTimer();
    hideCutLoupe();
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_dockFilmstripBgra.release();
        m_dockBitmap.Reset();
        m_dockFullImgW = 0;
        m_dockFullImgH = 0;
        m_dockFilmstripRevision = 0;
        m_dockBitmapDirty = false;
        m_preview.release();
        m_frameCount = 0;
    }
    m_dockOrientation = scrollModeToDockOrientation(ScrollCapture::instance().mode());
    m_dockCropTopRow = 0;
    m_dockCropBottomRow = 0;
    m_dockCropLeftCol = 0;
    m_dockCropRightCol = 0;
    m_dockCropModified = false;
    m_dockScrollOffsetPx = 0.0f;
    m_dockScrollOffsetXPx = 0.0f;
    m_dockAutoFollowBottom = true;
    m_dockDraggingHandle = 0;
    m_activeCropEdge.store(0, std::memory_order_release);
    m_dockDraggingScroll = false;
    m_dockDirty = true;
    m_lastRenderedRadar = {};
}

void ScrollCaptureOverlay::syncFilmstripFromEngine() {
    m_dockOrientation = scrollModeToDockOrientation(ScrollCapture::instance().mode());

    // 检测视口雷达位置或反向扩展脉冲变化：即便在画布内回看未产生新帧，也即时刷新迷你地图视口追踪框
    const ScrollViewportRadar curRadar = ScrollCapture::instance().viewportRadar();
    const bool radarChanged =
        curRadar.valid != m_lastRenderedRadar.valid ||
        curRadar.canvasWidth != m_lastRenderedRadar.canvasWidth ||
        curRadar.canvasHeight != m_lastRenderedRadar.canvasHeight ||
        curRadar.viewX != m_lastRenderedRadar.viewX ||
        curRadar.viewY != m_lastRenderedRadar.viewY ||
        curRadar.viewWidth != m_lastRenderedRadar.viewWidth ||
        curRadar.viewHeight != m_lastRenderedRadar.viewHeight ||
        curRadar.extendedEdgeFlash != m_lastRenderedRadar.extendedEdgeFlash;
    if (radarChanged) {
        m_dockDirty = true;
    }

    ScrollFilmstripSnapshot snap{};
    if (!ScrollCapture::instance().copyFilmstripSnapshot(snap, m_dockFilmstripRevision)) {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_dockFilmstripBgra.empty() && !m_preview.empty()) {
            m_dockFilmstripBgra = m_preview.clone();
            const SIZE dims = ScrollCapture::instance().stitchedDimensions();
            m_dockFullImgW = dims.cx > 0 ? dims.cx : m_preview.cols;
            m_dockFullImgH = dims.cy > 0 ? dims.cy : m_preview.rows;
            m_dockCropBottomRow = m_dockFullImgH;
            m_dockCropRightCol = m_dockFullImgW;
            m_dockBitmapDirty = true;
            m_dockDirty = true;
        }
        return;
    }

    const int prevFullW = m_dockFullImgW;
    const int prevFullH = m_dockFullImgH;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_dockFilmstripBgra = std::move(snap.bgra);
        m_dockFullImgW = snap.fullWidth;
        m_dockFullImgH = snap.fullHeight;
        m_dockFilmstripRevision = snap.revision;
        m_dockBitmapDirty = true;
    }

    if (!m_dockCropModified) {
        m_dockCropTopRow = 0;
        m_dockCropBottomRow = m_dockFullImgH;
        m_dockCropLeftCol = 0;
        m_dockCropRightCol = m_dockFullImgW;
    } else {
        // 同步引擎顶部前插平移后的原位裁切点，确保用户裁切线稳固锚定在原内容行
        if (m_dockDraggingHandle == 0) {
            const ScrollCropRect engineCrop = ScrollCapture::instance().pendingCropRect();
            if (engineCrop.topRow > 0 || engineCrop.bottomRow > 0 ||
                engineCrop.leftCol > 0 || engineCrop.rightCol > 0) {
                m_dockCropTopRow = engineCrop.topRow;
                if (engineCrop.bottomRow > 0) m_dockCropBottomRow = engineCrop.bottomRow;
                m_dockCropLeftCol = engineCrop.leftCol;
                if (engineCrop.rightCol > 0) m_dockCropRightCol = engineCrop.rightCol;
            }
        }
        if (m_dockCropBottomRow >= prevFullH && prevFullH > 0) {
            m_dockCropBottomRow = m_dockFullImgH;
        }
        if (m_dockCropRightCol >= prevFullW && prevFullW > 0) {
            m_dockCropRightCol = m_dockFullImgW;
        }
        const auto clamped = ScrollCaptureEditorOverlay::clampScrollCropRange(
            {m_dockCropTopRow, m_dockCropBottomRow, m_dockCropLeftCol, m_dockCropRightCol},
            (std::max)(1, m_dockFullImgW), (std::max)(1, m_dockFullImgH));
        m_dockCropTopRow = clamped.topRow;
        m_dockCropBottomRow = clamped.bottomRow;
        m_dockCropLeftCol = clamped.leftCol;
        m_dockCropRightCol = clamped.rightCol;
        m_dockCropModified = clamped.isModified(m_dockFullImgW, m_dockFullImgH);
        ScrollCapture::instance().setPendingCropRect(
            m_dockCropTopRow, m_dockCropBottomRow, m_dockCropLeftCol, m_dockCropRightCol);
    }
    m_dockDirty = true;
    m_controlBarDirty = true;
}

void ScrollCaptureOverlay::updateDockPlacement() {
    if (!m_dockHwnd) return;
    if (m_dockDraggingHandle != 0 || m_dockDraggingScroll || m_dockPressed != ScrollDockHitTarget::None) return;

    bool hasFilmstrip = false;
    int fullW = 0;
    int fullH = 0;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        hasFilmstrip = !m_dockFilmstripBgra.empty() && m_dockFullImgW > 0 && m_dockFullImgH > 0;
        fullW = m_dockFullImgW;
        fullH = m_dockFullImgH;
    }
    if (!hasFilmstrip) {
        if (m_dockVisible) {
            ShowWindow(m_dockHwnd, SW_HIDE);
            m_dockVisible = false;
            m_dockScreenRect.store(RECT{});
        }
        return;
    }

    const POINT capCenter{(m_captureRect.left + m_captureRect.right) / 2,
                          (m_captureRect.top + m_captureRect.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(capCenter, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);
    const RECT ctrlRect = m_controlScreenRect.load();

    const SIZE targetSz = computeScrollDockTargetSize(fullW, fullH, work, m_dpiScale, m_dockOrientation);
    const auto placement = computeScrollDockPlacement(
        m_captureRect, work, ctrlRect, targetSz.cx, targetSz.cy, m_dpiScale, m_dockOrientation);
    const RECT chosen = placement.dockRect;

    const RECT current = m_dockScreenRect.load();
    m_dockScreenRect.store(chosen);

    const bool movedOrResized =
        current.left != chosen.left || current.top != chosen.top ||
        current.right != chosen.right || current.bottom != chosen.bottom;

    if (movedOrResized || !m_dockVisible) {
        const int w = (std::max)(1, static_cast<int>(chosen.right - chosen.left));
        const int h = (std::max)(1, static_cast<int>(chosen.bottom - chosen.top));
        const bool sizeChanged = (w != (current.right - current.left)) || (h != (current.bottom - current.top));
        SetWindowPos(m_dockHwnd, HWND_TOPMOST, chosen.left, chosen.top, w, h,
                     SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        if (sizeChanged || !m_dockVisible) {
            tools3000::core::WinUtils::applyUniversalRoundedCorners(
                m_dockHwnd, w, h, static_cast<int>(std::lround(12.0f * m_dpiScale)));
            if (m_dockRenderTarget) {
                m_dockRenderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(w), static_cast<UINT32>(h)));
            }
        }
        if (!m_dockVisible) {
            ShowWindow(m_dockHwnd, SW_SHOWNA);
            SetWindowPos(m_dockHwnd, HWND_TOPMOST, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            m_dockVisible = true;
        }
        m_dockDirty = true;
    }
}

void ScrollCaptureOverlay::renderDock(bool forceRedraw) {
    if (!m_dockHwnd || !m_dockVisible) return;
    if (!forceRedraw && !m_dockDirty) return;
    if (!m_dockRenderTarget && !createResources()) return;
    if (!m_dockRenderTarget) return;

    RECT rc{};
    GetClientRect(m_dockHwnd, &rc);
    const float w = static_cast<float>((std::max<LONG>)(1, rc.right - rc.left));
    const float h = static_cast<float>((std::max<LONG>)(1, rc.bottom - rc.top));
    const float s = m_dpiScale;

    cv::Mat filmstripCopy;
    int fullW = 0;
    int fullH = 0;
    bool needUpload = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        fullW = m_dockFullImgW;
        fullH = m_dockFullImgH;
        if (m_dockBitmapDirty && !m_dockFilmstripBgra.empty()) {
            filmstripCopy = m_dockFilmstripBgra.clone();
            m_dockBitmapDirty = false;
            needUpload = true;
        }
    }
    if (needUpload && !filmstripCopy.empty()) {
        m_dockBitmap.Reset();
        D2D1_BITMAP_PROPERTIES props = D2D1::BitmapProperties(
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
        m_dockRenderTarget->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(filmstripCopy.cols), static_cast<UINT32>(filmstripCopy.rows)),
            filmstripCopy.data,
            static_cast<UINT32>(filmstripCopy.step),
            &props,
            &m_dockBitmap);
    }

    const int effBottom = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= fullH) ? m_dockCropBottomRow : fullH;
    const int effRight = (m_dockCropRightCol > 0 && m_dockCropRightCol <= fullW) ? m_dockCropRightCol : fullW;
    const bool canUndo = ScrollCapture::instance().canUndoLastSegment();

    const ScrollViewportRadar radar = ScrollCapture::instance().viewportRadar();
    m_lastRenderedRadar = radar;

    const auto prelim = computeScrollDockLayout(
        w, h, fullW, fullH, m_dockCropTopRow, effBottom, m_dockScrollOffsetPx, m_dockCropModified, s,
        canUndo, m_dockCropLeftCol, effRight, m_dockScrollOffsetXPx, m_dockOrientation);
    if (m_dockAutoFollowBottom && m_dockDraggingHandle == 0 && !m_dockDraggingScroll) {
        // 自动跟随策略：常规贴底/贴右；若用户正向上或向左回头补帧，自动揭示当前视口雷达所在区
        if (radar.valid && radar.canvasHeight > radar.viewHeight + 2 && prelim.maxScrollPx > 1.0f) {
            const int radarCenterY = radar.viewY + radar.viewHeight / 2;
            if (radar.viewY <= 8) {
                m_dockScrollOffsetPx = 0.0f;
            } else if (radar.viewY + radar.viewHeight >= radar.canvasHeight - 8) {
                m_dockScrollOffsetPx = prelim.maxScrollPx;
            } else {
                m_dockScrollOffsetPx = computeDockScrollToRevealRow(
                    radarCenterY, radar.canvasHeight, prelim, false, false);
            }
        } else {
            m_dockScrollOffsetPx = prelim.maxScrollPx;
        }
        if (radar.valid && radar.canvasWidth > radar.viewWidth + 2 && prelim.maxScrollXPx > 1.0f) {
            const int radarCenterX = radar.viewX + radar.viewWidth / 2;
            if (radar.viewX <= 8) {
                m_dockScrollOffsetXPx = 0.0f;
            } else if (radar.viewX + radar.viewWidth >= radar.canvasWidth - 8) {
                m_dockScrollOffsetXPx = prelim.maxScrollXPx;
            } else {
                m_dockScrollOffsetXPx = computeDockScrollToRevealCol(
                    radarCenterX, radar.canvasWidth, prelim, false, false);
            }
        } else {
            m_dockScrollOffsetXPx = prelim.maxScrollXPx;
        }
    } else {
        m_dockScrollOffsetPx = prelim.clampedScrollPx;
        m_dockScrollOffsetXPx = prelim.clampedScrollXPx;
    }
    const auto layout = computeScrollDockLayout(
        w, h, fullW, fullH, m_dockCropTopRow, effBottom, m_dockScrollOffsetPx, m_dockCropModified, s,
        canUndo, m_dockCropLeftCol, effRight, m_dockScrollOffsetXPx, m_dockOrientation);
    m_lastDockLayout = layout;

    const auto state = ScrollCapture::instance().runtimeState();
    const bool isAutoScrolling = (state == ScrollRuntimeState::AutoScrolling);
    const int activeEdge = m_activeCropEdge.load(std::memory_order_acquire);

    m_dockRenderTarget->BeginDraw();
    const auto dockPal = FloatingGlassBar::resolveThemePalette();
    FloatingGlassBar::drawOpaqueGlassSurface(
        m_dockRenderTarget.Get(), D2D1::RectF(0.0f, 0.0f, w, h), 12.0f * s, dockPal.isDark);

    // 1. 精简顶栏：清晰极简标题 + 重置裁切微钮（仅裁切后）+ 撤回上段图标钮（无冗余速度按钮）
    const int frames = (std::max)(1, ScrollCapture::instance().currentFrameCount());
    const std::wstring headerTitle = m_dockCropModified
        ? (std::to_wstring(effRight - m_dockCropLeftCol) + L" \u00D7 " + std::to_wstring(effBottom - m_dockCropTopRow))
        : tools3000::core::trFmtW(L"预览 \u00B7 {0} 帧", L"Preview \u00B7 {0}", {std::to_wstring(frames)});
    const float leftmostBtnX = layout.showResetBtn ? layout.resetBtnRect.left : layout.undoBtnRect.left;
    const D2D1_RECT_F titleRect = D2D1::RectF(
        layout.headerRect.left + 2.0f * s, layout.headerRect.top,
        (std::max)(layout.headerRect.left + 20.0f * s, leftmostBtnX - 6.0f * s), layout.headerRect.bottom);
    if (m_statusFormat) {
        m_dockRenderTarget->DrawTextW(
            headerTitle.c_str(), static_cast<UINT32>(headerTitle.size()),
            m_statusFormat.Get(), titleRect, m_dockTextPrimary.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    if (layout.showResetBtn) {
        const bool hov = (m_dockHovered == ScrollDockHitTarget::ResetCrop);
        const bool prs = (m_dockPressed == ScrollDockHitTarget::ResetCrop);
        const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(layout.resetBtnRect, 6.0f * s, 6.0f * s);
        if (hov || prs) {
            m_dockRenderTarget->FillRoundedRectangle(rr, prs ? m_dockBtnPressBg.Get() : m_dockBtnHoverBg.Get());
        }
        drawDockResetCropIcon(
            m_dockRenderTarget.Get(), m_roundStrokeStyle.Get(), layout.resetBtnRect,
            hov ? m_dockAccentBrush.Get() : m_dockTextSecondary.Get(), s);
    }

    if (layout.showUndoBtn) {
        const bool hov = layout.undoEnabled && (m_dockHovered == ScrollDockHitTarget::UndoSegment);
        const bool prs = layout.undoEnabled && (m_dockPressed == ScrollDockHitTarget::UndoSegment);
        const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(layout.undoBtnRect, 6.0f * s, 6.0f * s);
        if (hov || prs) {
            m_dockRenderTarget->FillRoundedRectangle(rr, prs ? m_dockBtnPressBg.Get() : m_dockBtnHoverBg.Get());
        }
        if (!layout.undoEnabled && m_dockTextSecondary) {
            m_dockTextSecondary->SetOpacity(0.34f);
            drawDockUndoIcon(m_dockRenderTarget.Get(), m_roundStrokeStyle.Get(), layout.undoBtnRect, m_dockTextSecondary.Get(), s);
            m_dockTextSecondary->SetOpacity(1.0f);
        } else {
            ID2D1Brush* undoFg = hov ? m_dockAccentBrush.Get() : m_dockTextPrimary.Get();
            drawDockUndoIcon(m_dockRenderTarget.Get(), m_roundStrokeStyle.Get(), layout.undoBtnRect, undoFg, s);
        }
    }

    // 2. 全视野缩略全景视口（底栏已移除，完整高度归还画布）
    const D2D1_ROUNDED_RECT vpRR = D2D1::RoundedRect(layout.viewportRect, 8.0f * s, 8.0f * s);
    m_dockRenderTarget->FillRoundedRectangle(vpRR, m_dockViewportBg.Get());

    m_dockRenderTarget->PushAxisAlignedClip(layout.viewportRect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    if (m_dockBitmap) {
        m_dockRenderTarget->DrawBitmap(
            m_dockBitmap.Get(), layout.imageContentRect, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
    }

    // 被裁区域柔和半透明冷幕（4 边无重叠覆盖）
    auto drawCroppedScrim = [&](const D2D1_RECT_F& maskRect) {
        if (maskRect.bottom <= maskRect.top + 0.5f || maskRect.right <= maskRect.left + 0.5f) return;
        const D2D1_RECT_F visRect = D2D1::RectF(
            (std::max)(maskRect.left, layout.viewportRect.left),
            (std::max)(maskRect.top, layout.viewportRect.top),
            (std::min)(maskRect.right, layout.viewportRect.right),
            (std::min)(maskRect.bottom, layout.viewportRect.bottom));
        if (visRect.bottom <= visRect.top + 0.5f || visRect.right <= visRect.left + 0.5f) return;
        m_dockRenderTarget->FillRectangle(visRect, m_dockCropMaskBrush.Get());
    };
    const float keptTopY = layout.enableVerticalCrop ? layout.topCropLineY : layout.imageContentRect.top;
    const float keptBotY = layout.enableVerticalCrop ? layout.bottomCropLineY : layout.imageContentRect.bottom;
    if (layout.enableVerticalCrop && layout.topCropLineY > layout.imageContentRect.top + 0.5f) {
        drawCroppedScrim({layout.imageContentRect.left, layout.imageContentRect.top,
                          layout.imageContentRect.right, layout.topCropLineY});
    }
    if (layout.enableVerticalCrop && layout.bottomCropLineY < layout.imageContentRect.bottom - 0.5f) {
        drawCroppedScrim({layout.imageContentRect.left, layout.bottomCropLineY,
                          layout.imageContentRect.right, layout.imageContentRect.bottom});
    }
    if (layout.enableHorizontalCrop && layout.leftCropLineX > layout.imageContentRect.left + 0.5f) {
        drawCroppedScrim({layout.imageContentRect.left, keptTopY, layout.leftCropLineX, keptBotY});
    }
    if (layout.enableHorizontalCrop && layout.rightCropLineX < layout.imageContentRect.right - 0.5f) {
        drawCroppedScrim({layout.rightCropLineX, keptTopY, layout.imageContentRect.right, keptBotY});
    }

    // 实时视口雷达框（Live Viewport Radar）：在迷你地图上精准标注当前屏幕视口位置与反向扩展脉冲
    const bool canvasLargerThanViewport =
        radar.valid && (radar.canvasWidth > radar.viewWidth + 2 || radar.canvasHeight > radar.viewHeight + 2);
    if (canvasLargerThanViewport || (radar.valid && radar.extendedEdgeFlash)) {
        const ScrollRadarOverlayRect radarOv = computeDockViewportRadarRect(layout, radar);
        if (radarOv.visible) {
            const D2D1_RECT_F& rr = radarOv.rect;
            const float rw = rr.right - rr.left;
            const float rh = rr.bottom - rr.top;
            ID2D1Brush* fillBr = radarOv.extendedEdgeFlash
                ? m_dockRadarFlashFillBrush.Get()
                : m_dockRadarFillBrush.Get();
            ID2D1Brush* strokeBr = radarOv.extendedEdgeFlash
                ? m_dockRadarFlashStrokeBrush.Get()
                : m_dockRadarStrokeBrush.Get();
            if (!strokeBr) strokeBr = m_dockAccentBrush.Get();

            if (fillBr) {
                m_dockRenderTarget->FillRectangle(rr, fillBr);
            }
            if (strokeBr) {
                const float fineStroke = (radarOv.extendedEdgeFlash ? 1.35f : 1.05f) * s;
                m_dockRenderTarget->DrawRectangle(rr, strokeBr, fineStroke);

                // 四角 L 型微晶角标（精密仪器取景视觉锚点，零遮挡）
                const float arm = (std::min)({7.5f * s, rw * 0.28f, rh * 0.28f});
                if (arm >= 2.0f) {
                    const float cornerStroke = 2.0f * s;
                    auto drawRadarCorner = [&](float cx, float cy, float dx, float dy) {
                        m_dockRenderTarget->DrawLine({cx, cy}, {cx + dx * arm, cy},
                                                     strokeBr, cornerStroke, m_roundStrokeStyle.Get());
                        m_dockRenderTarget->DrawLine({cx, cy}, {cx, cy + dy * arm},
                                                     strokeBr, cornerStroke, m_roundStrokeStyle.Get());
                    };
                    drawRadarCorner(rr.left, rr.top, +1.0f, +1.0f);
                    drawRadarCorner(rr.right, rr.top, -1.0f, +1.0f);
                    drawRadarCorner(rr.left, rr.bottom, +1.0f, -1.0f);
                    drawRadarCorner(rr.right, rr.bottom, -1.0f, -1.0f);
                }
            }
        }
    }

    // 精工低矮外凸裁切柄 + 1px 细裁切线 + 主题自适应磨砂角标（0px 时绝不显示角标！）
    auto drawFrostedOffsetBadge = [&](const std::wstring& txt, float anchorX, float anchorY, bool alignRight, bool placeAbove) {
        if (!m_badgeFormat || !m_dockBadgeBg || txt.empty()) return;
        const float txtW = measureTextWidth(txt, m_badgeFormat.Get());
        const float bw = (std::min)(layout.viewportRect.right - layout.viewportRect.left - 12.0f * s, txtW + 12.0f * s);
        const float bh = 18.0f * s;
        float bx0 = alignRight ? (anchorX - bw) : anchorX;
        bx0 = std::clamp(bx0, layout.viewportRect.left + 4.0f * s,
                         (std::max)(layout.viewportRect.left + 4.0f * s, layout.viewportRect.right - bw - 4.0f * s));
        float by0 = placeAbove ? (anchorY - bh - 4.0f * s) : (anchorY + 4.0f * s);
        if (by0 < layout.viewportRect.top + 4.0f * s) by0 = anchorY + 4.0f * s;
        if (by0 + bh > layout.viewportRect.bottom - 4.0f * s) by0 = anchorY - bh - 4.0f * s;
        const D2D1_RECT_F bRc{bx0, by0, bx0 + bw, by0 + bh};
        const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(bRc, 5.0f * s, 5.0f * s);
        m_dockRenderTarget->FillRoundedRectangle(rr, m_dockBadgeBg.Get());
        if (m_dockBadgeBorder) m_dockRenderTarget->DrawRoundedRectangle(rr, m_dockBadgeBorder.Get(), 0.9f);
        m_dockRenderTarget->DrawTextW(txt.c_str(), static_cast<UINT32>(txt.size()),
                                      m_badgeFormat.Get(), bRc, m_dockBadgeFg.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    };

    auto drawHorizCropHandle = [&](float lineY, const D2D1_RECT_F& hRect, bool isTop, bool active, bool armed, int trimmedPx) {
        const float strokeW = (active || armed) ? (1.5f * s) : (1.0f * s);
        ID2D1Brush* lineBr = (active || armed) ? m_dockAccentBrush.Get() : m_dockAccentBrush.Get();
        m_dockRenderTarget->DrawLine({layout.imageContentRect.left, lineY}, {layout.imageContentRect.right, lineY},
                                     lineBr, strokeW);

        const float expand = active ? 3.5f * s : 0.0f;
        const D2D1_RECT_F tab{hRect.left - expand, hRect.top, hRect.right + expand, hRect.bottom};
        const D2D1_ROUNDED_RECT pill = D2D1::RoundedRect(tab, 5.0f * s, 5.0f * s);
        m_dockRenderTarget->FillRoundedRectangle(pill, (active || armed) ? m_dockAccentBrush.Get() : m_dockHandleFill.Get());
        m_dockRenderTarget->DrawRoundedRectangle(
            pill, (active || armed) ? m_dockAccentHoverBrush.Get() : m_dockPanelBorder.Get(), 1.0f);

        // 精工 2 条纤细握纹（替代臃肿蓝条剪刀）
        const float midX = (tab.left + tab.right) * 0.5f;
        const float midY = (tab.top + tab.bottom) * 0.5f;
        const float gripHalf = 8.5f * s;
        ID2D1Brush* gripBr = (active || armed) ? m_dockTextOnPrimary.Get() : m_dockHandleGrip.Get();
        m_dockRenderTarget->DrawLine({midX - gripHalf, midY - 1.5f * s}, {midX + gripHalf, midY - 1.5f * s},
                                     gripBr, 1.2f * s, m_roundStrokeStyle.Get());
        m_dockRenderTarget->DrawLine({midX - gripHalf, midY + 1.5f * s}, {midX + gripHalf, midY + 1.5f * s},
                                     gripBr, 1.2f * s, m_roundStrokeStyle.Get());

        // 严格遵守：trimmedPx == 0 时绝不渲染任何 0px 裁切胶囊！
        if (trimmedPx > 0 && (active || armed)) {
            const std::wstring pxText = isTop
                ? tools3000::core::trFmtW(L"顶 -{0}px", L"Top -{0}px", {std::to_wstring(trimmedPx)})
                : tools3000::core::trFmtW(L"底 -{0}px", L"Bot -{0}px", {std::to_wstring(trimmedPx)});
            drawFrostedOffsetBadge(pxText, layout.imageContentRect.right - 4.0f * s, lineY, true, isTop);
        }
    };

    auto drawVertCropHandle = [&](float lineX, const D2D1_RECT_F& hRect, bool isLeft, bool active, bool armed, int trimmedPx) {
        const float strokeW = (active || armed) ? (1.5f * s) : (1.0f * s);
        m_dockRenderTarget->DrawLine({lineX, layout.imageContentRect.top}, {lineX, layout.imageContentRect.bottom},
                                     m_dockAccentBrush.Get(), strokeW);

        const float expand = active ? 3.5f * s : 0.0f;
        const D2D1_RECT_F tab{hRect.left, hRect.top - expand, hRect.right, hRect.bottom + expand};
        const D2D1_ROUNDED_RECT pill = D2D1::RoundedRect(tab, 5.0f * s, 5.0f * s);
        m_dockRenderTarget->FillRoundedRectangle(pill, (active || armed) ? m_dockAccentBrush.Get() : m_dockHandleFill.Get());
        m_dockRenderTarget->DrawRoundedRectangle(
            pill, (active || armed) ? m_dockAccentHoverBrush.Get() : m_dockPanelBorder.Get(), 1.0f);

        const float midX = (tab.left + tab.right) * 0.5f;
        const float midY = (tab.top + tab.bottom) * 0.5f;
        const float gripHalf = 8.5f * s;
        ID2D1Brush* gripBr = (active || armed) ? m_dockTextOnPrimary.Get() : m_dockHandleGrip.Get();
        m_dockRenderTarget->DrawLine({midX - 1.5f * s, midY - gripHalf}, {midX - 1.5f * s, midY + gripHalf},
                                     gripBr, 1.2f * s, m_roundStrokeStyle.Get());
        m_dockRenderTarget->DrawLine({midX + 1.5f * s, midY - gripHalf}, {midX + 1.5f * s, midY + gripHalf},
                                     gripBr, 1.2f * s, m_roundStrokeStyle.Get());

        if (trimmedPx > 0 && (active || armed)) {
            const std::wstring pxText = isLeft
                ? tools3000::core::trFmtW(L"左 -{0}px", L"Left -{0}px", {std::to_wstring(trimmedPx)})
                : tools3000::core::trFmtW(L"右 -{0}px", L"Right -{0}px", {std::to_wstring(trimmedPx)});
            drawFrostedOffsetBadge(pxText, lineX, layout.imageContentRect.top + 2.0f * s, !isLeft, false);
        }
    };

    const bool topActive = (m_dockDraggingHandle == 1 || m_dockHovered == ScrollDockHitTarget::CropTopHandle);
    const bool botActive = (m_dockDraggingHandle == 2 || m_dockHovered == ScrollDockHitTarget::CropBottomHandle);
    const bool leftActive = (m_dockDraggingHandle == 3 || m_dockHovered == ScrollDockHitTarget::CropLeftHandle);
    const bool rightActive = (m_dockDraggingHandle == 4 || m_dockHovered == ScrollDockHitTarget::CropRightHandle);
    const bool anyHandleActive = topActive || botActive || leftActive || rightActive;

    if (!isAutoScrolling || m_dockCropModified || anyHandleActive) {
        if (layout.enableVerticalCrop) {
            if (!layout.topCropOutOfView) {
                drawHorizCropHandle(layout.topCropLineY, layout.topHandleRect, true,
                                    topActive, activeEdge == 1, (std::max)(0, m_dockCropTopRow));
            }
            if (!layout.bottomCropOutOfView) {
                drawHorizCropHandle(layout.bottomCropLineY, layout.bottomHandleRect, false,
                                    botActive, activeEdge == 2, (std::max)(0, fullH - effBottom));
            }
        }
        if (layout.enableHorizontalCrop) {
            if (!layout.leftCropOutOfView) {
                drawVertCropHandle(layout.leftCropLineX, layout.leftHandleRect, true,
                                   leftActive, activeEdge == 3, (std::max)(0, m_dockCropLeftCol));
            }
            if (!layout.rightCropOutOfView) {
                drawVertCropHandle(layout.rightCropLineX, layout.rightHandleRect, false,
                                   rightActive, activeEdge == 4, (std::max)(0, fullW - effRight));
            }
        }
    } else {
        // 自动滚动进行态：前沿柔和扫描高光线
        if (m_dockOrientation == 1) {
            m_dockRenderTarget->DrawLine(
                {layout.imageContentRect.right - 1.0f, layout.imageContentRect.top},
                {layout.imageContentRect.right - 1.0f, layout.imageContentRect.bottom},
                m_dockAccentBrush.Get(), 2.0f * s);
        } else {
            m_dockRenderTarget->DrawLine(
                {layout.imageContentRect.left, layout.imageContentRect.bottom - 1.0f},
                {layout.imageContentRect.right, layout.imageContentRect.bottom - 1.0f},
                m_dockAccentBrush.Get(), 2.0f * s);
        }
    }

    // 越界回跳微胶囊（主题自适应玻璃微囊）
    auto drawJumpPill = [&](const D2D1_RECT_F& pillRect, int arrowDir, const std::wstring& label, bool hovered) {
        const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(pillRect, 11.0f * s, 11.0f * s);
        m_dockRenderTarget->FillRoundedRectangle(rr, hovered ? m_dockJumpPillHoverBg.Get() : m_dockJumpPillBg.Get());
        m_dockRenderTarget->DrawRoundedRectangle(rr, m_dockBadgeBorder.Get(), 1.0f);
        const float midX = (pillRect.left + pillRect.right) * 0.5f;
        const float midY = (pillRect.top + pillRect.bottom) * 0.5f;
        if (label.empty()) {
            drawMiniArrowIcon(m_dockRenderTarget.Get(), m_roundStrokeStyle.Get(),
                              midX, midY, 12.0f * s, arrowDir, m_dockAccentBrush.Get(), s);
        } else {
            drawMiniArrowIcon(m_dockRenderTarget.Get(), m_roundStrokeStyle.Get(),
                              pillRect.left + 13.0f * s, midY, 10.5f * s, arrowDir, m_dockAccentBrush.Get(), s);
            if (m_badgeFormat) {
                m_dockRenderTarget->DrawTextW(
                    label.c_str(), static_cast<UINT32>(label.size()), m_badgeFormat.Get(),
                    D2D1::RectF(pillRect.left + 20.0f * s, pillRect.top,
                                (std::max)(pillRect.left + 24.0f * s, pillRect.right - 8.0f * s), pillRect.bottom),
                    m_dockBadgeFg.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    };
    if (!isAutoScrolling || m_dockCropModified) {
        if (layout.topCropOutOfView && m_dockDraggingHandle != 1) {
            drawJumpPill(layout.jumpToTopRect, 0,
                         tools3000::core::trWCstrFor(m_isChinese, L"回到顶部裁切", L"Jump to top"),
                         m_dockHovered == ScrollDockHitTarget::JumpToTopCrop);
        }
        if (layout.bottomCropOutOfView && m_dockDraggingHandle != 2) {
            drawJumpPill(layout.jumpToBottomRect, 1,
                         tools3000::core::trWCstrFor(m_isChinese, L"回到底部裁切", L"Jump to bottom"),
                         m_dockHovered == ScrollDockHitTarget::JumpToBottomCrop);
        }
        if (layout.leftCropOutOfView && m_dockDraggingHandle != 3) {
            drawJumpPill(layout.jumpToLeftRect, 2, L"", m_dockHovered == ScrollDockHitTarget::JumpToLeftCrop);
        }
        if (layout.rightCropOutOfView && m_dockDraggingHandle != 4) {
            drawJumpPill(layout.jumpToRightRect, 3, L"", m_dockHovered == ScrollDockHitTarget::JumpToRightCrop);
        }
    }

    // 精致圆角滚动条（纵向右侧 + 横向底侧）
    if (layout.maxScrollPx > 1.0f) {
        const float sbW = 3.2f * s;
        const float sbRight = layout.viewportRect.right - 2.0f * s;
        const float sbLeft = sbRight - sbW;
        const float trackTop = layout.viewportRect.top + 6.0f * s;
        const float trackH = (std::max)(20.0f, (layout.viewportRect.bottom - layout.viewportRect.top) - 12.0f * s);
        if (m_dockScrollTrackBrush) {
            m_dockRenderTarget->FillRoundedRectangle(
                D2D1::RoundedRect({sbLeft, trackTop, sbRight, trackTop + trackH}, sbW * 0.5f, sbW * 0.5f),
                m_dockScrollTrackBrush.Get());
        }
        const float thumbRatio = std::clamp(trackH / (std::max)(1.0f, layout.contentHeightPx), 0.12f, 1.0f);
        const float thumbH = (std::max)(18.0f * s, trackH * thumbRatio);
        const float thumbY = trackTop + (trackH - thumbH) * (layout.clampedScrollPx / layout.maxScrollPx);
        m_dockRenderTarget->FillRoundedRectangle(
            D2D1::RoundedRect({sbLeft, thumbY, sbRight, thumbY + thumbH}, sbW * 0.5f, sbW * 0.5f),
            m_dockAccentBrush.Get());
    }
    if (layout.maxScrollXPx > 1.0f) {
        const float sbH = 3.2f * s;
        const float sbBottom = layout.viewportRect.bottom - 2.0f * s;
        const float sbTop = sbBottom - sbH;
        const float trackLeft = layout.viewportRect.left + 6.0f * s;
        const float trackW = (std::max)(20.0f, (layout.viewportRect.right - layout.viewportRect.left) - 12.0f * s);
        if (m_dockScrollTrackBrush) {
            m_dockRenderTarget->FillRoundedRectangle(
                D2D1::RoundedRect({trackLeft, sbTop, trackLeft + trackW, sbBottom}, sbH * 0.5f, sbH * 0.5f),
                m_dockScrollTrackBrush.Get());
        }
        const float thumbRatio = std::clamp(trackW / (std::max)(1.0f, layout.contentWidthPx), 0.12f, 1.0f);
        const float thumbW = (std::max)(18.0f * s, trackW * thumbRatio);
        const float thumbX = trackLeft + (trackW - thumbW) * (layout.clampedScrollXPx / layout.maxScrollXPx);
        m_dockRenderTarget->FillRoundedRectangle(
            D2D1::RoundedRect({thumbX, sbTop, thumbX + thumbW, sbBottom}, sbH * 0.5f, sbH * 0.5f),
            m_dockAccentBrush.Get());
    }

    m_dockRenderTarget->PopAxisAlignedClip();
    m_dockRenderTarget->DrawRoundedRectangle(vpRR, m_dockPanelBorder.Get(), 1.0f);

    const HRESULT hr = m_dockRenderTarget->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        handleDockTargetDeviceLost();
    } else {
        m_dockDirty = false;
    }
}

void ScrollCaptureOverlay::executeDockAction(ScrollDockHitTarget target) {
    switch (target) {
        case ScrollDockHitTarget::ResetCrop:
            m_dockCropTopRow = 0;
            m_dockCropBottomRow = m_dockFullImgH;
            m_dockCropLeftCol = 0;
            m_dockCropRightCol = m_dockFullImgW;
            m_dockCropModified = false;
            m_activeCropEdge.store(0, std::memory_order_release);
            ScrollCapture::instance().setPendingCropRect(0, 0, 0, 0);
            m_dockDirty = true;
            m_controlBarDirty = true;
            renderDock(true);
            renderControlBar(true);
            break;
        case ScrollDockHitTarget::UndoSegment:
            if (ScrollCapture::instance().undoLastSegment()) {
                syncPauseHotkeyWithRuntimeState();
                syncFilmstripFromEngine();
                renderControlBar(true);
                m_dockDirty = true;
                renderDock(true);
            }
            break;
        case ScrollDockHitTarget::JumpToTopCrop:
            m_dockAutoFollowBottom = false;
            m_dockScrollOffsetPx = computeDockScrollToRevealRow(
                m_dockCropTopRow, m_dockFullImgH, m_lastDockLayout, true, false);
            m_dockDirty = true;
            renderDock(true);
            break;
        case ScrollDockHitTarget::JumpToBottomCrop: {
            const int effBottom = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= m_dockFullImgH)
                ? m_dockCropBottomRow : m_dockFullImgH;
            m_dockScrollOffsetPx = computeDockScrollToRevealRow(
                effBottom, m_dockFullImgH, m_lastDockLayout, false, true);
            m_dockAutoFollowBottom = (effBottom >= m_dockFullImgH &&
                                      m_dockScrollOffsetPx >= m_lastDockLayout.maxScrollPx - 4.0f * m_dpiScale);
            m_dockDirty = true;
            renderDock(true);
            break;
        }
        case ScrollDockHitTarget::JumpToLeftCrop:
            m_dockAutoFollowBottom = false;
            m_dockScrollOffsetXPx = computeDockScrollToRevealCol(
                m_dockCropLeftCol, m_dockFullImgW, m_lastDockLayout, true, false);
            m_dockDirty = true;
            renderDock(true);
            break;
        case ScrollDockHitTarget::JumpToRightCrop: {
            const int effRight = (m_dockCropRightCol > 0 && m_dockCropRightCol <= m_dockFullImgW)
                ? m_dockCropRightCol : m_dockFullImgW;
            m_dockScrollOffsetXPx = computeDockScrollToRevealCol(
                effRight, m_dockFullImgW, m_lastDockLayout, false, true);
            m_dockAutoFollowBottom = (effRight >= m_dockFullImgW &&
                                      m_dockScrollOffsetXPx >= m_lastDockLayout.maxScrollXPx - 4.0f * m_dpiScale);
            m_dockDirty = true;
            renderDock(true);
            break;
        }
        default:
            break;
    }
}

void ScrollCaptureOverlay::startDockAutoScrollTimer() noexcept {
    if (!m_dockHwnd || m_dockAutoScrollTimerActive) return;
    if (SetTimer(m_dockHwnd, kTimerIdDockAutoScroll, kDockAutoScrollIntervalMs, nullptr) != 0) {
        m_dockAutoScrollTimerActive = true;
    }
}

void ScrollCaptureOverlay::stopDockAutoScrollTimer() noexcept {
    if (m_dockHwnd && m_dockAutoScrollTimerActive) {
        KillTimer(m_dockHwnd, kTimerIdDockAutoScroll);
    }
    m_dockAutoScrollTimerActive = false;
}

void ScrollCaptureOverlay::applyDockCropDragAt(float virtualClientX, float virtualClientY) {
    if (m_dockDraggingHandle == 0 || m_dockFullImgW <= 0 || m_dockFullImgH <= 0) return;
    const int effBottom = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= m_dockFullImgH)
        ? m_dockCropBottomRow : m_dockFullImgH;
    const int effRight = (m_dockCropRightCol > 0 && m_dockCropRightCol <= m_dockFullImgW)
        ? m_dockCropRightCol : m_dockFullImgW;
    const auto activeLayout = computeScrollDockLayout(
        m_lastDockLayout.panelW, m_lastDockLayout.panelH,
        m_dockFullImgW, m_dockFullImgH,
        m_dockCropTopRow, effBottom, m_dockScrollOffsetPx, m_dockCropModified, m_dpiScale,
        ScrollCapture::instance().canUndoLastSegment(),
        m_dockCropLeftCol, effRight, m_dockScrollOffsetXPx, m_dockOrientation);
    const auto nextCrop = applyDockCropDrag4Edge(
        m_dockDraggingHandle, virtualClientX, virtualClientY, activeLayout,
        m_dockFullImgW, m_dockFullImgH,
        {m_dockCropTopRow, effBottom, m_dockCropLeftCol, effRight});
    m_dockCropTopRow = nextCrop.topRow;
    m_dockCropBottomRow = nextCrop.bottomRow;
    m_dockCropLeftCol = nextCrop.leftCol;
    m_dockCropRightCol = nextCrop.rightCol;
    m_dockCropModified = nextCrop.isModified(m_dockFullImgW, m_dockFullImgH);
    ScrollCapture::instance().setPendingCropRect(
        m_dockCropTopRow, m_dockCropBottomRow, m_dockCropLeftCol, m_dockCropRightCol);
    m_dockDirty = true;
    m_controlBarDirty = true;
    renderDock(true);
    renderControlBar(false);
    scheduleCutLoupeUpdate(false);
}

void ScrollCaptureOverlay::handleDockAutoScrollTick() {
    if (m_dockDraggingHandle == 0 || !m_dockHwnd || m_dockFullImgH <= 0 || m_dockFullImgW <= 0) {
        stopDockAutoScrollTimer();
        return;
    }
    POINT curPt{};
    float curX = m_dockLastDragClientX;
    float curY = m_dockLastDragClientY;
    if (GetCursorPos(&curPt) && ScreenToClient(m_dockHwnd, &curPt)) {
        curX = static_cast<float>(curPt.x);
        curY = static_cast<float>(curPt.y);
        m_dockLastDragClientX = curX;
        m_dockLastDragClientY = curY;
    }

    const bool isVertEdge = (m_dockDraggingHandle == 3 || m_dockDraggingHandle == 4);
    if (isVertEdge) {
        const float stepX = computeDockAutoScrollStepXPx(curX, m_lastDockLayout.viewportRect, m_dpiScale);
        if (std::fabs(stepX) < 0.01f) { stopDockAutoScrollTimer(); return; }
        const float prevX = m_dockScrollOffsetXPx;
        m_dockScrollOffsetXPx = std::clamp(m_dockScrollOffsetXPx + stepX, 0.0f, m_lastDockLayout.maxScrollXPx);
        m_dockAutoFollowBottom = false;
        if (std::fabs(m_dockScrollOffsetXPx - prevX) < 0.01f) { stopDockAutoScrollTimer(); return; }
        m_dockDragVirtualX = curX;
    } else {
        const float stepY = computeDockAutoScrollStepPx(curY, m_lastDockLayout.viewportRect, m_dpiScale);
        if (std::fabs(stepY) < 0.01f) { stopDockAutoScrollTimer(); return; }
        const float prevY = m_dockScrollOffsetPx;
        m_dockScrollOffsetPx = std::clamp(m_dockScrollOffsetPx + stepY, 0.0f, m_lastDockLayout.maxScrollPx);
        m_dockAutoFollowBottom = false;
        if (std::fabs(m_dockScrollOffsetPx - prevY) < 0.01f) { stopDockAutoScrollTimer(); return; }
        m_dockDragVirtualY = curY;
    }
    applyDockCropDragAt(m_dockDragVirtualX, m_dockDragVirtualY);
}

void ScrollCaptureOverlay::handleDockCropNudge(UINT vk, bool shiftHeld) {
    const int edge = m_activeCropEdge.load(std::memory_order_acquire);
    if (edge == 0 || m_dockFullImgW <= 0 || m_dockFullImgH <= 0) return;
    if (ScrollCapture::instance().isAutoScrolling()) return;

    const int delta = shiftHeld ? 10 : 1;
    const int effBottom = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= m_dockFullImgH)
        ? m_dockCropBottomRow : m_dockFullImgH;
    const int effRight = (m_dockCropRightCol > 0 && m_dockCropRightCol <= m_dockFullImgW)
        ? m_dockCropRightCol : m_dockFullImgW;
    ScrollCropRange cand{m_dockCropTopRow, effBottom, m_dockCropLeftCol, effRight};

    if (edge == 1 && (vk == VK_UP || vk == VK_DOWN)) {
        cand.topRow += (vk == VK_UP) ? -delta : +delta;
    } else if (edge == 2 && (vk == VK_UP || vk == VK_DOWN)) {
        cand.bottomRow += (vk == VK_UP) ? -delta : +delta;
    } else if (edge == 3 && (vk == VK_LEFT || vk == VK_RIGHT)) {
        cand.leftCol += (vk == VK_LEFT) ? -delta : +delta;
    } else if (edge == 4 && (vk == VK_LEFT || vk == VK_RIGHT)) {
        cand.rightCol += (vk == VK_LEFT) ? -delta : +delta;
    } else {
        return;
    }

    const auto nextCrop = ScrollCaptureEditorOverlay::clampScrollCropRange(
        cand, m_dockFullImgW, m_dockFullImgH, ScrollCaptureEditorOverlay::kMinCropDimensionPx, edge);
    m_dockCropTopRow = nextCrop.topRow;
    m_dockCropBottomRow = nextCrop.bottomRow;
    m_dockCropLeftCol = nextCrop.leftCol;
    m_dockCropRightCol = nextCrop.rightCol;
    m_dockCropModified = nextCrop.isModified(m_dockFullImgW, m_dockFullImgH);
    ScrollCapture::instance().setPendingCropRect(
        m_dockCropTopRow, m_dockCropBottomRow, m_dockCropLeftCol, m_dockCropRightCol);

    m_dockDirty = true;
    m_controlBarDirty = true;
    renderDock(true);
    renderControlBar(true);

    // 弹出 1:1 放大镜 950ms 供像素级逐帧视觉确认
    m_loupeNudgeEdge = edge;
    updateAndRenderCutLoupe(edge);
    if (m_dockHwnd) {
        SetTimer(m_dockHwnd, kTimerIdLoupeNudgeHide, kLoupeNudgeAutoHideMs, nullptr);
    }
}

LRESULT CALLBACK ScrollCaptureOverlay::dockWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow("ScrollCaptureOverlay::dockWndProc", hwnd, msg, wParam, lParam, [&]() -> LRESULT {
        auto& self = instance();
        switch (msg) {
            case WM_ERASEBKGND:
                return 1;

            case WM_PAINT: {
                PAINTSTRUCT ps{};
                BeginPaint(hwnd, &ps);
                EndPaint(hwnd, &ps);
                self.renderDock(true);
                return 0;
            }

            case WM_MOUSEACTIVATE:
                return MA_NOACTIVATE;

            case kMsgCropNudge:
                self.handleDockCropNudge(static_cast<UINT>(wParam), lParam != 0);
                return 0;

            case WM_TIMER: {
                if (wParam == kTimerIdDockAutoScroll) {
                    self.handleDockAutoScrollTick();
                    return 0;
                }
                if (wParam == kTimerIdLoupeFlush) {
                    KillTimer(hwnd, kTimerIdLoupeFlush);
                    if (self.m_loupeRenderPending && self.m_dockDraggingHandle != 0) {
                        self.m_loupeRenderPending = false;
                        self.updateAndRenderCutLoupe();
                        self.m_lastLoupeRenderTickMs = GetTickCount64();
                    }
                    return 0;
                }
                if (wParam == kTimerIdLoupeNudgeHide) {
                    KillTimer(hwnd, kTimerIdLoupeNudgeHide);
                    if (self.m_dockDraggingHandle == 0) {
                        self.hideCutLoupe();
                    }
                    return 0;
                }
                break;
            }

            case WM_SETCURSOR: {
                POINT pt{};
                if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                    const auto hit = (self.m_dockDraggingHandle == 1) ? ScrollDockHitTarget::CropTopHandle
                        : (self.m_dockDraggingHandle == 2) ? ScrollDockHitTarget::CropBottomHandle
                        : (self.m_dockDraggingHandle == 3) ? ScrollDockHitTarget::CropLeftHandle
                        : (self.m_dockDraggingHandle == 4) ? ScrollDockHitTarget::CropRightHandle
                        : hitTestScrollDock(self.m_lastDockLayout, static_cast<float>(pt.x),
                                            static_cast<float>(pt.y), true, self.m_dpiScale);
                    LPCWSTR curId = IDC_ARROW;
                    if (hit == ScrollDockHitTarget::CropTopHandle || hit == ScrollDockHitTarget::CropBottomHandle) {
                        curId = IDC_SIZENS;
                    } else if (hit == ScrollDockHitTarget::CropLeftHandle || hit == ScrollDockHitTarget::CropRightHandle) {
                        curId = IDC_SIZEWE;
                    } else if (self.m_dockDraggingScroll ||
                               (hit == ScrollDockHitTarget::Viewport &&
                                (self.m_lastDockLayout.maxScrollPx > 1.0f || self.m_lastDockLayout.maxScrollXPx > 1.0f))) {
                        curId = IDC_SIZEALL;
                    } else if (hit == ScrollDockHitTarget::ResetCrop ||
                               hit == ScrollDockHitTarget::UndoSegment ||
                               hit == ScrollDockHitTarget::JumpToTopCrop ||
                               hit == ScrollDockHitTarget::JumpToBottomCrop ||
                               hit == ScrollDockHitTarget::JumpToLeftCrop ||
                               hit == ScrollDockHitTarget::JumpToRightCrop) {
                        curId = IDC_HAND;
                    }
                    SetCursor(LoadCursorW(nullptr, curId));
                    return TRUE;
                }
                break;
            }

            case WM_MOUSEWHEEL: {
                const short delta = GET_WHEEL_DELTA_WPARAM(wParam);
                const float step = (static_cast<float>(-delta) / 120.0f) * 56.0f * self.m_dpiScale;
                if (self.m_dockOrientation == 1 && self.m_lastDockLayout.maxScrollXPx > 1.0f) {
                    self.m_dockScrollOffsetXPx = std::clamp(
                        self.m_dockScrollOffsetXPx + step, 0.0f, self.m_lastDockLayout.maxScrollXPx);
                    self.m_dockAutoFollowBottom =
                        (self.m_dockScrollOffsetXPx >= self.m_lastDockLayout.maxScrollXPx - 4.0f * self.m_dpiScale);
                    self.m_dockDirty = true;
                    self.renderDock(true);
                } else if (self.m_lastDockLayout.maxScrollPx > 1.0f) {
                    self.m_dockScrollOffsetPx = std::clamp(
                        self.m_dockScrollOffsetPx + step, 0.0f, self.m_lastDockLayout.maxScrollPx);
                    self.m_dockAutoFollowBottom =
                        (self.m_dockScrollOffsetPx >= self.m_lastDockLayout.maxScrollPx - 4.0f * self.m_dpiScale);
                    self.m_dockDirty = true;
                    self.renderDock(true);
                }
                return 0;
            }

            case WM_MOUSEHWHEEL: {
                const short delta = GET_WHEEL_DELTA_WPARAM(wParam);
                if (self.m_lastDockLayout.maxScrollXPx > 1.0f) {
                    const float step = (static_cast<float>(delta) / 120.0f) * 56.0f * self.m_dpiScale;
                    self.m_dockScrollOffsetXPx = std::clamp(
                        self.m_dockScrollOffsetXPx + step, 0.0f, self.m_lastDockLayout.maxScrollXPx);
                    self.m_dockAutoFollowBottom =
                        (self.m_dockScrollOffsetXPx >= self.m_lastDockLayout.maxScrollXPx - 4.0f * self.m_dpiScale);
                    self.m_dockDirty = true;
                    self.renderDock(true);
                }
                return 0;
            }

            case WM_MOUSEMOVE: {
                if (!self.m_dockTrackingMouseLeave) {
                    TRACKMOUSEEVENT tme{sizeof(TRACKMOUSEEVENT), TME_LEAVE, hwnd, 0};
                    if (TrackMouseEvent(&tme)) self.m_dockTrackingMouseLeave = true;
                }
                const float mx = static_cast<float>(GET_X_LPARAM(lParam));
                const float my = static_cast<float>(GET_Y_LPARAM(lParam));
                if (self.m_dockDraggingHandle != 0 && self.m_dockFullImgH > 0 && self.m_dockFullImgW > 0) {
                    self.m_dockLastDragClientX = mx;
                    self.m_dockLastDragClientY = my;
                    const float rawDx = mx - self.m_dockDragLastRawX;
                    const float rawDy = my - self.m_dockDragLastRawY;
                    self.m_dockDragLastRawX = mx;
                    self.m_dockDragLastRawY = my;

                    // 按住 Shift 启用 1/5 倍速精细微调齿轮，松开无缝恢复 1:1 零跳变跟手
                    const bool shiftFine = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
                    const float gain = shiftFine ? 0.20f : 1.0f;
                    self.m_dockDragVirtualX += rawDx * gain;
                    self.m_dockDragVirtualY += rawDy * gain;

                    const bool isVertEdge = (self.m_dockDraggingHandle == 3 || self.m_dockDraggingHandle == 4);
                    bool canAutoScroll = false;
                    if (isVertEdge) {
                        const float stepX = computeDockAutoScrollStepXPx(mx, self.m_lastDockLayout.viewportRect, self.m_dpiScale);
                        canAutoScroll = (stepX < -0.01f && self.m_dockScrollOffsetXPx > 0.0f) ||
                                        (stepX > 0.01f && self.m_dockScrollOffsetXPx < self.m_lastDockLayout.maxScrollXPx);
                    } else {
                        const float stepY = computeDockAutoScrollStepPx(my, self.m_lastDockLayout.viewportRect, self.m_dpiScale);
                        canAutoScroll = (stepY < -0.01f && self.m_dockScrollOffsetPx > 0.0f) ||
                                        (stepY > 0.01f && self.m_dockScrollOffsetPx < self.m_lastDockLayout.maxScrollPx);
                    }
                    if (canAutoScroll) self.startDockAutoScrollTimer();
                    else self.stopDockAutoScrollTimer();

                    self.applyDockCropDragAt(self.m_dockDragVirtualX, self.m_dockDragVirtualY);
                    return 0;
                }
                if (self.m_dockDraggingScroll) {
                    const float deltaX = mx - self.m_dockScrollDragStartX;
                    const float deltaY = my - self.m_dockScrollDragStartY;
                    if (self.m_lastDockLayout.maxScrollXPx > 1.0f) {
                        self.m_dockScrollOffsetXPx = std::clamp(
                            self.m_dockScrollDragStartOffsetX - deltaX, 0.0f, self.m_lastDockLayout.maxScrollXPx);
                    }
                    if (self.m_lastDockLayout.maxScrollPx > 1.0f) {
                        self.m_dockScrollOffsetPx = std::clamp(
                            self.m_dockScrollDragStartOffset - deltaY, 0.0f, self.m_lastDockLayout.maxScrollPx);
                    }
                    self.m_dockAutoFollowBottom = false;
                    self.m_dockDirty = true;
                    self.renderDock(true);
                    return 0;
                }
                const auto hit = hitTestScrollDock(self.m_lastDockLayout, mx, my, true, self.m_dpiScale);
                if (hit != self.m_dockHovered) {
                    self.m_dockHovered = hit;
                    self.m_dockDirty = true;
                    self.renderDock(true);
                }
                return 0;
            }

            case WM_MOUSELEAVE: {
                self.m_dockTrackingMouseLeave = false;
                if (self.m_dockDraggingHandle == 0 && !self.m_dockDraggingScroll &&
                    self.m_dockPressed == ScrollDockHitTarget::None &&
                    self.m_dockHovered != ScrollDockHitTarget::None) {
                    self.m_dockHovered = ScrollDockHitTarget::None;
                    self.m_dockDirty = true;
                    self.renderDock(true);
                }
                return 0;
            }

            case WM_CAPTURECHANGED: {
                self.stopDockAutoScrollTimer();
                self.hideCutLoupe();
                if (self.m_dockDraggingHandle != 0 || self.m_dockDraggingScroll ||
                    self.m_dockPressed != ScrollDockHitTarget::None) {
                    self.m_dockDraggingHandle = 0;
                    self.m_dockDraggingScroll = false;
                    self.m_dockPressed = ScrollDockHitTarget::None;
                    self.m_dockDirty = true;
                    self.renderDock(true);
                }
                return 0;
            }

            case WM_LBUTTONDOWN: {
                if (self.m_finishRequested) return 0;
                const float mx = static_cast<float>(GET_X_LPARAM(lParam));
                const float my = static_cast<float>(GET_Y_LPARAM(lParam));
                const auto hit = hitTestScrollDock(self.m_lastDockLayout, mx, my, true, self.m_dpiScale);
                int handleId = 0;
                if (hit == ScrollDockHitTarget::CropTopHandle) handleId = 1;
                else if (hit == ScrollDockHitTarget::CropBottomHandle) handleId = 2;
                else if (hit == ScrollDockHitTarget::CropLeftHandle) handleId = 3;
                else if (hit == ScrollDockHitTarget::CropRightHandle) handleId = 4;

                if (handleId != 0) {
                    if (ScrollCapture::instance().isAutoScrolling()) {
                        ScrollCapture::instance().pause();
                        self.syncPauseHotkeyWithRuntimeState();
                        self.renderControlBar(true);
                    }
                    KillTimer(hwnd, kTimerIdLoupeNudgeHide);
                    self.m_loupeNudgeEdge = 0;
                    self.m_dockDraggingHandle = handleId;
                    self.m_activeCropEdge.store(handleId, std::memory_order_release);
                    self.m_dockLastDragClientX = mx;
                    self.m_dockLastDragClientY = my;
                    self.m_dockDragLastRawX = mx;
                    self.m_dockDragLastRawY = my;
                    self.m_dockDragVirtualX = (handleId == 3) ? self.m_lastDockLayout.leftCropLineX
                                            : (handleId == 4) ? self.m_lastDockLayout.rightCropLineX : mx;
                    self.m_dockDragVirtualY = (handleId == 1) ? self.m_lastDockLayout.topCropLineY
                                            : (handleId == 2) ? self.m_lastDockLayout.bottomCropLineY : my;
                    self.m_dockAutoFollowBottom = false;
                    self.lockLoupeCrossAxisAnchor(handleId, mx, my);
                    SetCapture(hwnd);
                    self.m_dockDirty = true;
                    self.renderDock(true);
                    self.scheduleCutLoupeUpdate(true);
                    return 0;
                }
                if (hit == ScrollDockHitTarget::Viewport &&
                    (self.m_lastDockLayout.maxScrollPx > 1.0f || self.m_lastDockLayout.maxScrollXPx > 1.0f)) {
                    self.m_dockDraggingScroll = true;
                    self.m_dockScrollDragStartX = mx;
                    self.m_dockScrollDragStartY = my;
                    self.m_dockScrollDragStartOffsetX = self.m_dockScrollOffsetXPx;
                    self.m_dockScrollDragStartOffset = self.m_dockScrollOffsetPx;
                    self.m_dockAutoFollowBottom = false;
                    SetCapture(hwnd);
                    return 0;
                }
                self.m_dockPressed = hit;
                self.m_dockHovered = hit;
                if (hit == ScrollDockHitTarget::ResetCrop ||
                    hit == ScrollDockHitTarget::UndoSegment ||
                    hit == ScrollDockHitTarget::JumpToTopCrop ||
                    hit == ScrollDockHitTarget::JumpToBottomCrop ||
                    hit == ScrollDockHitTarget::JumpToLeftCrop ||
                    hit == ScrollDockHitTarget::JumpToRightCrop) {
                    SetCapture(hwnd);
                }
                self.m_dockDirty = true;
                self.renderDock(true);
                return 0;
            }

            case WM_LBUTTONUP: {
                const float mx = static_cast<float>(GET_X_LPARAM(lParam));
                const float my = static_cast<float>(GET_Y_LPARAM(lParam));
                const int wasDragging = self.m_dockDraggingHandle;
                const bool wasDraggingScroll = self.m_dockDraggingScroll;
                const auto pressed = self.m_dockPressed;
                self.stopDockAutoScrollTimer();
                self.hideCutLoupe();
                self.m_dockDraggingHandle = 0;
                self.m_dockDraggingScroll = false;
                self.m_dockPressed = ScrollDockHitTarget::None;
                if (GetCapture() == hwnd) ReleaseCapture();
                if (wasDragging != 0 || wasDraggingScroll) {
                    self.m_dockDirty = true;
                    self.renderDock(true);
                    return 0;
                }
                const auto releasedOn = hitTestScrollDock(self.m_lastDockLayout, mx, my, true, self.m_dpiScale);
                self.m_dockHovered = releasedOn;
                self.m_dockDirty = true;
                self.renderDock(true);
                if (pressed != ScrollDockHitTarget::None && pressed == releasedOn) {
                    self.executeDockAction(releasedOn);
                }
                return 0;
            }
        }
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    });
}

}  // namespace tools3000::capture
