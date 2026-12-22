// ─────────────────────────────────────────────────────────────────────────────
// ScrollCaptureOverlayLoupe.cpp — 零闪烁主题自适应 1:1 高清裁切放大镜（横/纵双态）
//
// 根除全部 3 类闪烁根因 + 世界级视觉规范：
//   1. 拖拽起点锁定跨轴取样偏移 (m_loupeLockedCrossOffset)，全程严禁随 WM_MOUSEMOVE 左右/上下跳动；
//   2. 缓存窗口屏幕矩形与尺寸（未变不调 SetWindowPos / applyUniversalRoundedCorners），
//      预创建复用全套 D2D 画刷，WM_PAINT 直接 ValidateRect(hwnd, nullptr)，高频拖拽 60Hz (16ms) 合批刷新；
//   3. 源带偶发读取失败时保底沿用上一帧高清位图，严禁回闪到模糊缩略图或黑屏；
//   4. 100% 跟随深浅主题的磨砂玻璃容器 + 图像内零遮挡徽章 + 1px 刀锋标尺线 + 外部独立 24px 底部元信息栏。
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/ScrollCaptureOverlay.h"
#include "capture/FloatingGlassBar.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"

#include <dwmapi.h>
#include <algorithm>
#include <array>
#include <cmath>

namespace tools3000::capture {

namespace {

constexpr const wchar_t* kCutLoupeClassName = L"Tools3000_ScrollCutLoupe";
constexpr UINT_PTR kTimerIdLoupeFlush       = 3;
constexpr UINT_PTR kTimerIdLoupeNudgeHide   = 4;
constexpr uint64_t kLoupeMinFrameIntervalMs = 16;

int pickHighInformationHorizOffsetOnce(const cv::Mat& sliceBgra, int windowW) noexcept {
    if (sliceBgra.empty() || windowW <= 0 || sliceBgra.cols <= windowW) {
        return 0;
    }
    const int cols = sliceBgra.cols;
    const int rows = sliceBgra.rows;
    constexpr int kBins = 32;
    std::array<double, kBins> binEnergy{};
    const int rowStep = (std::max)(1, rows / 24);
    const int colStep = (std::max)(1, cols / 256);

    for (int y = 0; y < rows; y += rowStep) {
        const auto* ptr = sliceBgra.ptr<cv::Vec4b>(y);
        for (int x = colStep; x < cols; x += colStep) {
            const auto& c = ptr[x];
            const auto& p = ptr[x - colStep];
            const int diff = std::abs(static_cast<int>(c[0]) - static_cast<int>(p[0])) +
                             std::abs(static_cast<int>(c[1]) - static_cast<int>(p[1])) +
                             std::abs(static_cast<int>(c[2]) - static_cast<int>(p[2]));
            const int b = std::clamp((x * kBins) / cols, 0, kBins - 1);
            binEnergy[static_cast<std::size_t>(b)] += static_cast<double>(diff);
        }
    }

    const int winBins = std::clamp(static_cast<int>(std::lround(static_cast<double>(windowW) * kBins / cols)), 1, kBins);
    double bestScore = -1.0;
    int bestStartBin = (kBins - winBins) / 2;
    const double centerBin = static_cast<double>(kBins - winBins) * 0.5;
    for (int start = 0; start <= kBins - winBins; ++start) {
        double sum = 0.0;
        for (int k = 0; k < winBins; ++k) sum += binEnergy[static_cast<std::size_t>(start + k)];
        const double centerBias = 1.0 - 0.08 * (std::fabs(static_cast<double>(start) - centerBin) / (std::max)(1.0, centerBin + 1.0));
        const double score = sum * centerBias;
        if (score > bestScore) {
            bestScore = score;
            bestStartBin = start;
        }
    }
    if (bestScore <= 10.0) {
        return (cols - windowW) / 2;
    }
    return std::clamp((bestStartBin * cols) / kBins, 0, cols - windowW);
}

}  // namespace

bool ScrollCaptureOverlay::ensureCutLoupeWindow() {
    if (m_loupeHwnd) return true;
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.style = CS_HREDRAW | CS_VREDRAW;
    wcex.lpfnWndProc = loupeWndProc;
    wcex.hInstance = hInst;
    wcex.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wcex.lpszClassName = kCutLoupeClassName;
    RegisterClassExW(&wcex);

    m_loupeHwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kCutLoupeClassName,
        L"Scroll Cut Loupe",
        WS_POPUP,
        0, 0, 1, 1,
        nullptr, nullptr, hInst, nullptr);
    if (!m_loupeHwnd) return false;

    SetPropW(m_loupeHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    const BOOL disableTransitions = TRUE;
    DwmSetWindowAttribute(m_loupeHwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                          &disableTransitions, sizeof(disableTransitions));
    SetLayeredWindowAttributes(m_loupeHwnd, 0, 250, LWA_ALPHA);
    m_loupeCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_loupeHwnd, true);
    return true;
}

bool ScrollCaptureOverlay::ensureLoupeBrushes() {
    if (!m_loupeRenderTarget) return false;
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool sameTheme = m_loupeBgBr &&
        (m_loupeBrushesDark == pal.isDark) &&
        std::fabs(m_loupeBrushesAccent.r - pal.accent.r) < 0.005f &&
        std::fabs(m_loupeBrushesAccent.g - pal.accent.g) < 0.005f &&
        std::fabs(m_loupeBrushesAccent.b - pal.accent.b) < 0.005f;
    if (sameTheme) return true;

    m_loupeBgBr.Reset();
    m_loupeFooterBgBr.Reset();
    m_loupeDividerBr.Reset();
    m_loupeBorderBr.Reset();
    m_loupeDimBr.Reset();
    m_loupeCutLineBr.Reset();
    m_loupeCutHaloBr.Reset();
    m_loupeTextPrimaryBr.Reset();
    m_loupeTextMutedBr.Reset();
    m_loupeAccentTextBr.Reset();

    const D2D1_COLOR_F bgCol = pal.isDark
        ? D2D1::ColorF(0.08f, 0.095f, 0.125f, 1.0f)
        : D2D1::ColorF(0.975f, 0.98f, 0.992f, 1.0f);
    const D2D1_COLOR_F footerCol = pal.isDark
        ? D2D1::ColorF(0.105f, 0.122f, 0.16f, 1.0f)
        : D2D1::ColorF(0.955f, 0.965f, 0.98f, 1.0f);
    const D2D1_COLOR_F divCol = pal.isDark
        ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f)
        : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.10f);
    const D2D1_COLOR_F brdCol = pal.isDark
        ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)
        : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.14f);
    // 温和半透明被裁侧暗幕（仅 36% 柔和冷幕，零遮挡文字清晰可读）
    const D2D1_COLOR_F dimCol = pal.isDark
        ? D2D1::ColorF(0.02f, 0.04f, 0.08f, 0.42f)
        : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.34f);
    // 1px 精工珊瑚红标尺裁切线 + 极细对比描边
    const D2D1_COLOR_F cutLineCol = D2D1::ColorF(244.0f / 255.0f, 63.0f / 255.0f, 94.0f / 255.0f, 1.0f);
    const D2D1_COLOR_F cutHaloCol = pal.isDark
        ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.50f)
        : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.65f);

    m_loupeRenderTarget->CreateSolidColorBrush(bgCol, &m_loupeBgBr);
    m_loupeRenderTarget->CreateSolidColorBrush(footerCol, &m_loupeFooterBgBr);
    m_loupeRenderTarget->CreateSolidColorBrush(divCol, &m_loupeDividerBr);
    m_loupeRenderTarget->CreateSolidColorBrush(brdCol, &m_loupeBorderBr);
    m_loupeRenderTarget->CreateSolidColorBrush(dimCol, &m_loupeDimBr);
    m_loupeRenderTarget->CreateSolidColorBrush(cutLineCol, &m_loupeCutLineBr);
    m_loupeRenderTarget->CreateSolidColorBrush(cutHaloCol, &m_loupeCutHaloBr);
    m_loupeRenderTarget->CreateSolidColorBrush(pal.textPrimary, &m_loupeTextPrimaryBr);
    m_loupeRenderTarget->CreateSolidColorBrush(pal.textSecondary, &m_loupeTextMutedBr);
    m_loupeRenderTarget->CreateSolidColorBrush(pal.accentText, &m_loupeAccentTextBr);

    m_loupeBrushesDark = pal.isDark;
    m_loupeBrushesAccent = pal.accent;
    return m_loupeBgBr != nullptr;
}

void ScrollCaptureOverlay::lockLoupeCrossAxisAnchor(int dragHandle, float clickClientX, float clickClientY) {
    m_loupeCrossOffsetLocked = false;
    m_loupeLockedCrossOffset = -1;
    if (dragHandle == 0 || m_dockFullImgW <= 0 || m_dockFullImgH <= 0) return;

    const auto& imgRc = m_lastDockLayout.imageContentRect;
    const float imgW = imgRc.right - imgRc.left;
    const float imgH = imgRc.bottom - imgRc.top;

    if (dragHandle == 1 || dragHandle == 2) {
        // 如果点击在抓手外侧（全宽裁切线上），直接锁定用户手指点击的水平坐标中心；
        // 若点击居中抓手本身，则在首次取样时按高信息梯度选一次并永久锁定！
        const auto& handleRc = (dragHandle == 1) ? m_lastDockLayout.topHandleRect : m_lastDockLayout.bottomHandleRect;
        const bool clickedCenterTab =
            (clickClientX >= handleRc.left - 4.0f && clickClientX <= handleRc.right + 4.0f);
        if (!clickedCenterTab && imgW > 4.0f) {
            const float normX = std::clamp((clickClientX - imgRc.left) / imgW, 0.0f, 1.0f);
            m_loupeLockedCrossOffset = static_cast<int>(std::lround(normX * static_cast<float>(m_dockFullImgW)));
            m_loupeCrossOffsetLocked = true;
        }
    } else if (dragHandle == 3 || dragHandle == 4) {
        const auto& handleRc = (dragHandle == 3) ? m_lastDockLayout.leftHandleRect : m_lastDockLayout.rightHandleRect;
        const bool clickedCenterTab =
            (clickClientY >= handleRc.top - 4.0f && clickClientY <= handleRc.bottom + 4.0f);
        if (!clickedCenterTab && imgH > 4.0f) {
            const float normY = std::clamp((clickClientY - imgRc.top) / imgH, 0.0f, 1.0f);
            m_loupeLockedCrossOffset = static_cast<int>(std::lround(normY * static_cast<float>(m_dockFullImgH)));
            m_loupeCrossOffsetLocked = true;
        } else {
            // 默认锁定当前视口垂直中心映射的原图行
            const float vpMidY = (m_lastDockLayout.viewportRect.top + m_lastDockLayout.viewportRect.bottom) * 0.5f;
            const float normY = (imgH > 4.0f) ? std::clamp((vpMidY - imgRc.top) / imgH, 0.0f, 1.0f) : 0.5f;
            m_loupeLockedCrossOffset = static_cast<int>(std::lround(normY * static_cast<float>(m_dockFullImgH)));
            m_loupeCrossOffsetLocked = true;
        }
    }
}

void ScrollCaptureOverlay::scheduleCutLoupeUpdate(bool immediate) {
    const uint64_t now = GetTickCount64();
    if (immediate || (now - m_lastLoupeRenderTickMs) >= kLoupeMinFrameIntervalMs) {
        m_loupeRenderPending = false;
        if (m_dockHwnd) KillTimer(m_dockHwnd, kTimerIdLoupeFlush);
        updateAndRenderCutLoupe();
        m_lastLoupeRenderTickMs = GetTickCount64();
    } else {
        m_loupeRenderPending = true;
        if (m_dockHwnd) {
            SetTimer(m_dockHwnd, kTimerIdLoupeFlush, static_cast<UINT>(kLoupeMinFrameIntervalMs), nullptr);
        }
    }
}

void ScrollCaptureOverlay::hideCutLoupe() noexcept {
    if (m_dockHwnd) {
        KillTimer(m_dockHwnd, kTimerIdLoupeFlush);
        KillTimer(m_dockHwnd, kTimerIdLoupeNudgeHide);
    }
    if (m_loupeHwnd && m_loupeVisible) {
        ShowWindow(m_loupeHwnd, SW_HIDE);
    }
    m_loupeVisible = false;
    m_loupeRenderPending = false;
    m_loupeNudgeEdge = 0;
    m_loupeCrossOffsetLocked = false;
    m_loupeLockedCrossOffset = -1;
    m_loupeHasValidSourceSlice = false;
    m_lastLoupePlacedRect = {};
    m_lastLoupeSize = {};
    m_loupeSliceBitmap.Reset();
}

void ScrollCaptureOverlay::destroyCutLoupe() noexcept {
    hideCutLoupe();
    handleLoupeTargetDeviceLost();
    if (m_loupeHwnd) {
        DestroyWindow(m_loupeHwnd);
        m_loupeHwnd = nullptr;
    }
    m_loupeCaptureExcluded = false;
}

void ScrollCaptureOverlay::updateAndRenderCutLoupe(int overrideEdge) {
    const int activeEdge = (overrideEdge != 0) ? overrideEdge
        : ((m_dockDraggingHandle != 0) ? m_dockDraggingHandle : m_loupeNudgeEdge);
    if (activeEdge == 0 || !m_dockVisible || !m_dockHwnd || m_dockFullImgW <= 0 || m_dockFullImgH <= 0) {
        hideCutLoupe();
        return;
    }
    if (!ensureCutLoupeWindow()) return;
    if (!m_d2dFactory && !createResources()) return;

    const float s = m_dpiScale;
    const bool isVerticalEdge = (activeEdge == 3 || activeEdge == 4); // 3=left, 4=right
    const float footerH = std::round(24.0f * s);
    const int loupeW = isVerticalEdge
        ? (std::max)(132, static_cast<int>(std::lround(148.0f * s)))
        : (std::max)(280, static_cast<int>(std::lround(388.0f * s)));
    const int loupeH = isVerticalEdge
        ? (std::max)(230, static_cast<int>(std::lround(310.0f * s)))
        : (std::max)(118, static_cast<int>(std::lround(142.0f * s)));

    RECT dockScreen{};
    {
        std::lock_guard<std::mutex> lock(m_controlRectMutex);
        dockScreen = m_dockScreenRect;
    }
    if (dockScreen.right <= dockScreen.left || dockScreen.bottom <= dockScreen.top) {
        GetWindowRect(m_dockHwnd, &dockScreen);
    }
    const POINT dockCenter{(dockScreen.left + dockScreen.right) / 2,
                           (dockScreen.top + dockScreen.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(dockCenter, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);

    const int effBottom = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= m_dockFullImgH)
        ? m_dockCropBottomRow : m_dockFullImgH;
    const int effRight = (m_dockCropRightCol > 0 && m_dockCropRightCol <= m_dockFullImgW)
        ? m_dockCropRightCol : m_dockFullImgW;

    RECT placed{};
    if (isVerticalEdge) {
        const float rawCutX = (activeEdge == 3) ? m_lastDockLayout.leftCropLineX : m_lastDockLayout.rightCropLineX;
        const float clampedCutX = std::clamp(rawCutX, m_lastDockLayout.viewportRect.left, m_lastDockLayout.viewportRect.right);
        placed = computeCutLoupePlacementVerticalEdge(dockScreen, clampedCutX, work, loupeW, loupeH, s);
    } else {
        const float rawCutY = (activeEdge == 1) ? m_lastDockLayout.topCropLineY : m_lastDockLayout.bottomCropLineY;
        const float clampedCutY = std::clamp(rawCutY, m_lastDockLayout.viewportRect.top, m_lastDockLayout.viewportRect.bottom);
        placed = computeCutLoupePlacement(dockScreen, clampedCutY, work, loupeW, loupeH, s);
    }

    const int placedW = (std::max)(1, static_cast<int>(placed.right - placed.left));
    const int placedH = (std::max)(1, static_cast<int>(placed.bottom - placed.top));

    // 根除闪烁 2a：仅在位置或尺寸真正变化时才调用 SetWindowPos 与 applyUniversalRoundedCorners！
    const bool posChanged = (placed.left != m_lastLoupePlacedRect.left || placed.top != m_lastLoupePlacedRect.top);
    const bool sizeChanged = (placedW != m_lastLoupeSize.cx || placedH != m_lastLoupeSize.cy);
    if (!m_loupeVisible || posChanged || sizeChanged) {
        UINT flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        if (m_loupeVisible && !posChanged) flags |= SWP_NOMOVE;
        if (m_loupeVisible && !sizeChanged) flags |= SWP_NOSIZE;
        SetWindowPos(m_loupeHwnd, HWND_TOPMOST, placed.left, placed.top, placedW, placedH, flags);
        if (!m_loupeVisible || sizeChanged) {
            tools3000::core::WinUtils::applyUniversalRoundedCorners(
                m_loupeHwnd, placedW, placedH, static_cast<int>(std::lround(11.0f * s)));
            m_lastLoupeSize = {placedW, placedH};
        }
        m_lastLoupePlacedRect = placed;
    }
    if (!m_loupeVisible) {
        ShowWindow(m_loupeHwnd, SW_SHOWNA);
        m_loupeVisible = true;
    }

    if (!m_loupeRenderTarget) {
        D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            96.0f, 96.0f);
        D2D1_HWND_RENDER_TARGET_PROPERTIES hwndProps = D2D1::HwndRenderTargetProperties(
            m_loupeHwnd, D2D1::SizeU(static_cast<UINT32>(placedW), static_cast<UINT32>(placedH)));
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, &m_loupeRenderTarget)) || !m_loupeRenderTarget) {
            return;
        }
        m_loupeRenderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    } else if (sizeChanged) {
        const auto curSz = m_loupeRenderTarget->GetPixelSize();
        if (curSz.width != static_cast<UINT32>(placedW) || curSz.height != static_cast<UINT32>(placedH)) {
            m_loupeRenderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(placedW), static_cast<UINT32>(placedH)));
        }
    }

    if (!ensureLoupeBrushes()) return;

    const float pad = 4.0f * s;
    const D2D1_RECT_F imgViewportRect = D2D1::RectF(
        pad, pad,
        static_cast<float>(placedW) - pad,
        (std::max)(pad + 24.0f, static_cast<float>(placedH) - footerH));
    const D2D1_RECT_F footerRect = D2D1::RectF(
        0.0f, imgViewportRect.bottom,
        static_cast<float>(placedW), static_cast<float>(placedH));
    const float vpW = (std::max)(16.0f, imgViewportRect.right - imgViewportRect.left);
    const float vpH = (std::max)(16.0f, imgViewportRect.bottom - imgViewportRect.top);
    const float midX = (imgViewportRect.left + imgViewportRect.right) * 0.5f;
    const float midY = (imgViewportRect.top + imgViewportRect.bottom) * 0.5f;

    // ── 取样 1:1 高清原图像素条带（横/纵双态 + 跨轴锁定 + 失败保底保留旧锐利位图） ──
    bool gotNewSlice = false;
    cv::Mat uploadMat;
    int sliceStart = 0;
    int sliceRefCut = 0;
    float scaleX = 1.0f;
    float scaleY = 1.0f;

    if (!isVerticalEdge) {
        const int cutRow = (activeEdge == 1) ? m_dockCropTopRow : effBottom;
        const int refFullW = (std::max)(1, m_dockFullImgW);
        const float fitScale = vpW / static_cast<float>(refFullW);
        const float effScale = (refFullW <= static_cast<int>(std::lround(vpW)))
            ? 1.0f : ((fitScale >= 0.55f) ? fitScale : 0.68f);
        const int halfBandRows = std::clamp(
            static_cast<int>(std::ceil((vpH * 0.5f) / (std::max)(0.25f, effScale))) + 2, 24, 160);

        cv::Mat sliceBgra;
        int srcFullW = 0, srcFullH = 0;
        if (ScrollCapture::instance().copySourceBandAroundRow(
                cutRow, halfBandRows, sliceBgra, sliceStart, &srcFullW, &srcFullH) && !sliceBgra.empty()) {
            sliceRefCut = cutRow;
            scaleX = effScale;
            scaleY = effScale;
            int cropSrcX = 0;
            int cropSrcW = sliceBgra.cols;
            if (sliceBgra.cols > static_cast<int>(std::ceil(vpW / (std::max)(0.25f, scaleX))) + 2) {
                cropSrcW = std::clamp(static_cast<int>(std::lround(vpW / (std::max)(0.25f, scaleX))), 1, sliceBgra.cols);
                if (!m_loupeCrossOffsetLocked) {
                    // 仅在拖拽首帧计算一次高信息区域并锁死全程，彻底根除水平跳动闪烁
                    const int firstOff = pickHighInformationHorizOffsetOnce(sliceBgra, cropSrcW);
                    m_loupeLockedCrossOffset = firstOff + cropSrcW / 2;
                    m_loupeCrossOffsetLocked = true;
                }
                cropSrcX = std::clamp(m_loupeLockedCrossOffset - cropSrcW / 2, 0, (std::max)(0, sliceBgra.cols - cropSrcW));
            }
            uploadMat = (cropSrcX == 0 && cropSrcW == sliceBgra.cols && sliceBgra.isContinuous())
                ? sliceBgra
                : sliceBgra(cv::Rect(cropSrcX, 0, cropSrcW, sliceBgra.rows)).clone();
            gotNewSlice = !uploadMat.empty();
            if (gotNewSlice) m_loupeHasValidSourceSlice = true;
        } else if (!m_loupeHasValidSourceSlice) {
            // 仅当从未拿到过真实原图源带（如离线单测）时才降级使用胶片缩略图
            std::lock_guard<std::mutex> lock(m_mutex);
            if (!m_dockFilmstripBgra.empty() && m_dockFullImgH > 0) {
                const float thumbRatioY = static_cast<float>(m_dockFilmstripBgra.rows) / static_cast<float>(m_dockFullImgH);
                const int thumbCut = std::clamp(static_cast<int>(std::lround(cutRow * thumbRatioY)), 0, m_dockFilmstripBgra.rows);
                const int thumbHalf = (std::max)(12, static_cast<int>(std::lround(halfBandRows * thumbRatioY)));
                const auto range = computeCutLoupeSliceRange(thumbCut, m_dockFilmstripBgra.rows, thumbHalf);
                if (range.srcBottomRow > range.srcTopRow) {
                    uploadMat = m_dockFilmstripBgra.rowRange(range.srcTopRow, range.srcBottomRow).clone();
                    sliceStart = range.srcTopRow;
                    sliceRefCut = thumbCut;
                    scaleX = vpW / static_cast<float>((std::max)(1, uploadMat.cols));
                    scaleY = (vpH * 0.5f) / static_cast<float>((std::max)(1, thumbHalf));
                    gotNewSlice = true;
                }
            }
        }
    } else {
        // 纵向 1:1 放大镜（左/右裁切线）
        const int cutCol = (activeEdge == 3) ? m_dockCropLeftCol : effRight;
        const int refFullH = (std::max)(1, m_dockFullImgH);
        const float fitScale = vpH / static_cast<float>(refFullH);
        const float effScale = (refFullH <= static_cast<int>(std::lround(vpH)))
            ? 1.0f : ((fitScale >= 0.55f) ? fitScale : 0.68f);
        const int halfBandCols = std::clamp(
            static_cast<int>(std::ceil((vpW * 0.5f) / (std::max)(0.25f, effScale))) + 2, 24, 160);
        const int halfBandRows = std::clamp(
            static_cast<int>(std::ceil((vpH * 0.5f) / (std::max)(0.25f, effScale))) + 2, 40, 320);
        const int lockedCenterRow = m_loupeCrossOffsetLocked
            ? std::clamp(m_loupeLockedCrossOffset, 0, refFullH)
            : (refFullH / 2);

        cv::Mat sliceBgra;
        int srcFullW = 0, srcFullH = 0, startRow = 0;
        if (ScrollCapture::instance().copySourceBandAroundCol(
                cutCol, halfBandCols, sliceBgra, sliceStart, &srcFullW, &srcFullH,
                lockedCenterRow, halfBandRows, &startRow) && !sliceBgra.empty()) {
            sliceRefCut = cutCol;
            scaleX = effScale;
            scaleY = effScale;
            uploadMat = sliceBgra.isContinuous() ? sliceBgra : sliceBgra.clone();
            gotNewSlice = !uploadMat.empty();
            if (gotNewSlice) m_loupeHasValidSourceSlice = true;
        } else if (!m_loupeHasValidSourceSlice) {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (!m_dockFilmstripBgra.empty() && m_dockFullImgW > 0) {
                const float thumbRatioX = static_cast<float>(m_dockFilmstripBgra.cols) / static_cast<float>(m_dockFullImgW);
                const int thumbCut = std::clamp(static_cast<int>(std::lround(cutCol * thumbRatioX)), 0, m_dockFilmstripBgra.cols);
                const int thumbHalf = (std::max)(12, static_cast<int>(std::lround(halfBandCols * thumbRatioX)));
                const auto range = computeCutLoupeSliceRange(thumbCut, m_dockFilmstripBgra.cols, thumbHalf);
                if (range.srcBottomRow > range.srcTopRow) {
                    uploadMat = m_dockFilmstripBgra.colRange(range.srcTopRow, range.srcBottomRow).clone();
                    sliceStart = range.srcTopRow;
                    sliceRefCut = thumbCut;
                    scaleX = (vpW * 0.5f) / static_cast<float>((std::max)(1, thumbHalf));
                    scaleY = vpH / static_cast<float>((std::max)(1, uploadMat.rows));
                    gotNewSlice = true;
                }
            }
        }
    }

    if (gotNewSlice && !uploadMat.empty()) {
        const D2D1_SIZE_U needSz = D2D1::SizeU(static_cast<UINT32>(uploadMat.cols), static_cast<UINT32>(uploadMat.rows));
        if (!m_loupeSliceBitmap ||
            m_loupeSliceBitmap->GetPixelSize().width != needSz.width ||
            m_loupeSliceBitmap->GetPixelSize().height != needSz.height) {
            m_loupeSliceBitmap.Reset();
            D2D1_BITMAP_PROPERTIES bmpProps = D2D1::BitmapProperties(
                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
            m_loupeRenderTarget->CreateBitmap(
                needSz, uploadMat.data, static_cast<UINT32>(uploadMat.step), &bmpProps, &m_loupeSliceBitmap);
        } else {
            const D2D1_RECT_U dstU = D2D1::RectU(0, 0, needSz.width, needSz.height);
            m_loupeSliceBitmap->CopyFromMemory(&dstU, uploadMat.data, static_cast<UINT32>(uploadMat.step));
        }
        m_loupeLastSliceStart = sliceStart;
        m_loupeLastSliceRefCut = sliceRefCut;
        m_loupeLastScaleX = scaleX;
        m_loupeLastScaleY = scaleY;
        m_loupeLastIsVerticalEdge = isVerticalEdge;
    }

    // ── 开始绘制主题自适应玻璃 1:1 裁切放大镜（图像内 0 遮挡徽章！） ──────────
    m_loupeRenderTarget->BeginDraw();
    const D2D1_RECT_F fullRc = D2D1::RectF(0.0f, 0.0f, static_cast<float>(placedW), static_cast<float>(placedH));
    m_loupeRenderTarget->FillRectangle(fullRc, m_loupeBgBr.Get());

    m_loupeRenderTarget->PushAxisAlignedClip(imgViewportRect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    if (m_loupeSliceBitmap && m_loupeLastIsVerticalEdge == isVerticalEdge) {
        const auto bmpSz = m_loupeSliceBitmap->GetPixelSize();
        if (!isVerticalEdge) {
            const float drawW = (std::min)(vpW, static_cast<float>(bmpSz.width) * m_loupeLastScaleX);
            const float drawX = imgViewportRect.left + (vpW - drawW) * 0.5f;
            const float drawTopY = midY + static_cast<float>(m_loupeLastSliceStart - m_loupeLastSliceRefCut) * m_loupeLastScaleY;
            const float drawH = static_cast<float>(bmpSz.height) * m_loupeLastScaleY;
            m_loupeRenderTarget->DrawBitmap(
                m_loupeSliceBitmap.Get(),
                D2D1::RectF(drawX, drawTopY, drawX + drawW, drawTopY + drawH),
                1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
        } else {
            const float drawH = (std::min)(vpH, static_cast<float>(bmpSz.height) * m_loupeLastScaleY);
            const float drawY = imgViewportRect.top + (vpH - drawH) * 0.5f;
            const float drawLeftX = midX + static_cast<float>(m_loupeLastSliceStart - m_loupeLastSliceRefCut) * m_loupeLastScaleX;
            const float drawW = static_cast<float>(bmpSz.width) * m_loupeLastScaleX;
            m_loupeRenderTarget->DrawBitmap(
                m_loupeSliceBitmap.Get(),
                D2D1::RectF(drawLeftX, drawY, drawLeftX + drawW, drawY + drawH),
                1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
        }
    }

    // 仅在被裁侧覆盖温和半透明冷幕；保留侧 100% 纯净无遮挡 1:1 像素！
    D2D1_RECT_F trimHalfRect{};
    if (activeEdge == 1) {
        trimHalfRect = D2D1::RectF(imgViewportRect.left, imgViewportRect.top, imgViewportRect.right, midY);
    } else if (activeEdge == 2) {
        trimHalfRect = D2D1::RectF(imgViewportRect.left, midY, imgViewportRect.right, imgViewportRect.bottom);
    } else if (activeEdge == 3) {
        trimHalfRect = D2D1::RectF(imgViewportRect.left, imgViewportRect.top, midX, imgViewportRect.bottom);
    } else {
        trimHalfRect = D2D1::RectF(midX, imgViewportRect.top, imgViewportRect.right, imgViewportRect.bottom);
    }
    m_loupeRenderTarget->FillRectangle(trimHalfRect, m_loupeDimBr.Get());

    // 1px 标尺级精准裁切细线 + 两端微刻痕
    const float tickLen = 5.0f * s;
    if (!isVerticalEdge) {
        const float yLine = std::floor(midY) + 0.5f;
        m_loupeRenderTarget->DrawLine({imgViewportRect.left, yLine}, {imgViewportRect.right, yLine},
                                      m_loupeCutHaloBr.Get(), 2.2f * s);
        m_loupeRenderTarget->DrawLine({imgViewportRect.left, yLine}, {imgViewportRect.right, yLine},
                                      m_loupeCutLineBr.Get(), 1.15f * s);
        m_loupeRenderTarget->DrawLine({imgViewportRect.left + 1.0f, yLine - tickLen * 0.5f},
                                      {imgViewportRect.left + 1.0f, yLine + tickLen * 0.5f},
                                      m_loupeCutLineBr.Get(), 1.5f * s);
        m_loupeRenderTarget->DrawLine({imgViewportRect.right - 1.0f, yLine - tickLen * 0.5f},
                                      {imgViewportRect.right - 1.0f, yLine + tickLen * 0.5f},
                                      m_loupeCutLineBr.Get(), 1.5f * s);
    } else {
        const float xLine = std::floor(midX) + 0.5f;
        m_loupeRenderTarget->DrawLine({xLine, imgViewportRect.top}, {xLine, imgViewportRect.bottom},
                                      m_loupeCutHaloBr.Get(), 2.2f * s);
        m_loupeRenderTarget->DrawLine({xLine, imgViewportRect.top}, {xLine, imgViewportRect.bottom},
                                      m_loupeCutLineBr.Get(), 1.15f * s);
        m_loupeRenderTarget->DrawLine({xLine - tickLen * 0.5f, imgViewportRect.top + 1.0f},
                                      {xLine + tickLen * 0.5f, imgViewportRect.top + 1.0f},
                                      m_loupeCutLineBr.Get(), 1.5f * s);
        m_loupeRenderTarget->DrawLine({xLine - tickLen * 0.5f, imgViewportRect.bottom - 1.0f},
                                      {xLine + tickLen * 0.5f, imgViewportRect.bottom - 1.0f},
                                      m_loupeCutLineBr.Get(), 1.5f * s);
    }
    m_loupeRenderTarget->PopAxisAlignedClip();

    // 外部独立 24px 底部元信息栏（0px 遮挡 1:1 画面，支持等宽防抖数字与 Shift 微调指示）
    m_loupeRenderTarget->FillRectangle(footerRect, m_loupeFooterBgBr.Get());
    m_loupeRenderTarget->DrawLine(
        {0.0f, footerRect.top}, {static_cast<float>(placedW), footerRect.top},
        m_loupeDividerBr.Get(), 1.0f);

    const int trimmedPx = (activeEdge == 1) ? (std::max)(0, m_dockCropTopRow)
        : (activeEdge == 2) ? (std::max)(0, m_dockFullImgH - effBottom)
        : (activeEdge == 3) ? (std::max)(0, m_dockCropLeftCol)
        : (std::max)(0, m_dockFullImgW - effRight);
    const SIZE outDims = effectiveCroppedOutputDimensions();
    const bool shiftFine = (GetKeyState(VK_SHIFT) & 0x8000) != 0;

    std::wstring metaLeft;
    if (isVerticalEdge) {
        metaLeft = L"-" + std::to_wstring(trimmedPx) + L" px \u00B7 " +
                   std::to_wstring(outDims.cx) + L"\u00D7" + std::to_wstring(outDims.cy);
    } else {
        metaLeft = tools3000::core::trFmtW(
            L"裁切 -{0} px \u00B7 成品 {1} \u00D7 {2}",
            L"Trim -{0} px \u00B7 {1} \u00D7 {2}",
            {std::to_wstring(trimmedPx), std::to_wstring(outDims.cx), std::to_wstring(outDims.cy)});
    }

    const std::wstring hintRight = shiftFine
        ? tools3000::core::trWCstrFor(m_isChinese, L"精细 1/5\u00D7", L"Fine 1/5\u00D7")
        : tools3000::core::trWCstrFor(m_isChinese, L"Shift 微调", L"Shift fine");

    const float footerPadX = 8.0f * s;
    const float hintW = isVerticalEdge ? 0.0f : (measureTextWidth(hintRight, m_metricsFormat.Get()) + 6.0f * s);
    if (m_dwriteFactory && m_metricsFormat) {
        const float leftW = (std::max)(24.0f, static_cast<float>(placedW) - footerPadX * 2.0f - hintW);
        Microsoft::WRL::ComPtr<IDWriteTextLayout> metaLayout;
        if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                metaLeft.c_str(), static_cast<UINT32>(metaLeft.size()),
                m_metricsFormat.Get(), leftW, footerH, &metaLayout)) && metaLayout) {
            if (m_tabularTypography) {
                metaLayout->SetTypography(m_tabularTypography.Get(), DWRITE_TEXT_RANGE{0, static_cast<UINT32>(metaLeft.size())});
            }
            m_loupeRenderTarget->DrawTextLayout(
                D2D1::Point2F(footerPadX, footerRect.top), metaLayout.Get(),
                m_loupeTextPrimaryBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        if (!isVerticalEdge && hintW > 4.0f) {
            const D2D1_RECT_F hintRc = D2D1::RectF(
                static_cast<float>(placedW) - footerPadX - hintW, footerRect.top,
                static_cast<float>(placedW) - footerPadX, footerRect.bottom);
            m_loupeRenderTarget->DrawTextW(
                hintRight.c_str(), static_cast<UINT32>(hintRight.size()),
                m_badgeFormat.Get(), hintRc,
                shiftFine ? m_loupeAccentTextBr.Get() : m_loupeTextMutedBr.Get(),
                D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    // 1px 细腻玻璃外边框
    const D2D1_ROUNDED_RECT outerRR = D2D1::RoundedRect(
        D2D1::RectF(0.5f, 0.5f, static_cast<float>(placedW) - 0.5f, static_cast<float>(placedH) - 0.5f),
        10.5f * s, 10.5f * s);
    m_loupeRenderTarget->DrawRoundedRectangle(outerRR, m_loupeBorderBr.Get(), 1.0f);

    const HRESULT hr = m_loupeRenderTarget->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        handleLoupeTargetDeviceLost();
    }
}

LRESULT CALLBACK ScrollCaptureOverlay::loupeWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_ERASEBKGND) return 1;
    if (msg == WM_PAINT) {
        ValidateRect(hwnd, nullptr);
        return 0;
    }
    if (msg == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

}  // namespace tools3000::capture
