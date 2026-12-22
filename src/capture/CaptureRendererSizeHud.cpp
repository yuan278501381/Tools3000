// ─────────────────────────────────────────────────────────────────────────────
// CaptureRendererSizeHud.cpp — 截图选区尺寸胶囊 HUD 与尺寸单位/分辨率预设菜单渲染
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureRendererInternal.h"
#include "capture/CaptureHudPalette.h"
#include "capture/CaptureHudRimStyle.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/FloatingGlassBar.h"
#include "capture/HudAvoidanceEngine.h"
#include "capture/MarkupTransform2D.h"
#include "capture/ShortcutHintOverlay.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include <d2d1_1.h>
#include <algorithm>
#include <cmath>
#include <format>
#include <utility>

using namespace Microsoft::WRL;

namespace tools3000::capture {

using namespace renderer_detail;

void CaptureRenderer::drawSizeInfo(const D2D1_RECT_F& rect, CaptureState& state) {
    const float scale = resolveCaptureToolbarUiScale(state, resolveCaptureViewportBounds(state, rect, m_renderTarget->GetSize()));
    const bool zh = isCaptureUiChinese();
    const auto overlayState = state.state.load();
    const bool hasLockedSelection =
        ((int)overlayState == (int)OverlayState::Selected ||
         (int)overlayState == (int)OverlayState::Marking);

    int rawW = static_cast<int>(std::round(rect.right - rect.left));
    int rawH = static_cast<int>(std::round(rect.bottom - rect.top));
    int posX = hasLockedSelection
        ? static_cast<int>(std::round(rect.left))
        : static_cast<int>(state.currentCursor.x >= 0 ? state.currentCursor.x : rect.left);
    int posY = hasLockedSelection
        ? static_cast<int>(std::round(rect.top))
        : static_cast<int>(state.currentCursor.y >= 0 ? state.currentCursor.y : rect.top);

    // 根据 px / dp 单位换算，将主数字与单位后缀拆分为独立排印层级
    const bool isDpMode = (state.sizeUnit == CaptureState::SizeUnit::DeviceIndependentPixel);
    int displayW = isDpMode
        ? static_cast<int>(std::round(rawW / (state.dpiScale > 0.0f ? state.dpiScale : 1.0f))) : rawW;
    int displayH = isDpMode
        ? static_cast<int>(std::round(rawH / (state.dpiScale > 0.0f ? state.dpiScale : 1.0f))) : rawH;
    const std::wstring unitTagStr = state.showUnitInHud ? (isDpMode ? L"dp" : L"px") : L"";

    const std::wstring posStr = state.showPositionInHud
        ? std::format(L"{}, {}", posX, posY) : L"";
    const std::wstring mainSizeStr = std::format(L"{} \u00D7 {}", displayW, displayH);

    // 原地行内精确尺寸编辑态：计算固定清爽双输入框尺寸，保证与普通尺寸胶囊平稳过渡不跳动
    const bool isInlineEditing = hasLockedSelection && state.sizeInlineEdit.active;
    const float editBoxW = 54.0f * scale;
    const float editBoxH = 24.0f * scale;
    const float editCrossW = 16.0f * scale;
    const float editHintW = 24.0f * scale;

    std::vector<std::wstring> badges;
    if (state.aspectRatio != AspectRatioPreset::Free) {
        switch (state.aspectRatio) {
            case AspectRatioPreset::Ratio_16_9:   badges.push_back(L"16:9"); break;
            case AspectRatioPreset::Ratio_4_3:    badges.push_back(L"4:3"); break;
            case AspectRatioPreset::Ratio_1_1:    badges.push_back(L"1:1"); break;
            case AspectRatioPreset::Ratio_Golden: badges.push_back(L"1.618:1"); break;
            default: break;
        }
    }
    const float effectiveRadius = state.effectiveCornerRadius();
    if (effectiveRadius > 0.5f) {
        badges.push_back(std::format(L"R{}px", static_cast<int>(effectiveRadius)));
    }
    if (state.beautyShell.enabled) {
        badges.push_back(tools3000::core::trWCstrFor(zh, L"外壳", L"Shell"));
    }

    auto measureSpanWidth = [&](const std::wstring& txt, IDWriteTextFormat* fmt, float fallbackPerChar) -> float {
        if (txt.empty()) return 0.0f;
        float w = static_cast<float>(txt.size()) * fallbackPerChar * scale;
        if (m_dwriteFactory && fmt) {
            ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                    txt.c_str(), static_cast<UINT32>(txt.size()),
                    fmt, 2000.0f * scale, 60.0f * scale, layout.GetAddressOf())) && layout) {
                DWRITE_TEXT_METRICS tm{};
                if (SUCCEEDED(layout->GetMetrics(&tm)) && tm.width > 0.0f) {
                    w = tm.widthIncludingTrailingWhitespace > tm.width
                        ? tm.widthIncludingTrailingWhitespace : tm.width;
                }
            }
        }
        return std::ceil(w);
    };

    IDWriteTextFormat* primaryFmt = m_hudPrimaryFormat ? m_hudPrimaryFormat.Get() : m_infoTextFormat.Get();
    IDWriteTextFormat* badgeFmt = m_hudBadgeFormat ? m_hudBadgeFormat.Get() : m_infoTextFormat.Get();

    const float padX = 13.0f * scale;
    const float iconSz = 14.0f * scale;
    const float iconGap = 8.0f * scale;
    const float dividerZone = 13.0f * scale;
    const float badgePadX = 7.0f * scale;
    const float badgeGap = 6.0f * scale;
    const float chevronZone = 18.0f * scale;

    const float posW = posStr.empty() ? 0.0f : measureSpanWidth(posStr, badgeFmt, 7.6f);
    const float mainW = measureSpanWidth(mainSizeStr, primaryFmt, 9.6f);
    const float unitGap = unitTagStr.empty() ? 0.0f : (5.0f * scale);
    const float rawUnitW = unitTagStr.empty() ? 0.0f : measureSpanWidth(unitTagStr, badgeFmt, 7.4f);
    const float unitW = unitTagStr.empty()
        ? 0.0f
        : (isDpMode ? (rawUnitW + 10.0f * scale) : (rawUnitW + 2.0f * scale));

    std::vector<float> badgeWidths;
    badgeWidths.reserve(badges.size());
    float totalBadgesW = 0.0f;
    for (const auto& b : badges) {
        float bw = measureSpanWidth(b, badgeFmt, 8.0f) + badgePadX * 2.0f;
        badgeWidths.push_back(bw);
        totalBadgesW += badgeGap + bw;
    }

    const float labelW = isInlineEditing
        ? (padX + iconSz + iconGap + editBoxW + editCrossW + editBoxW + 6.0f * scale + editHintW + padX)
        : (padX + iconSz + iconGap +
           (posW > 0.0f ? (posW + dividerZone) : 0.0f) +
           mainW + unitGap + unitW + totalBadgesW + chevronZone + padX);
    const float labelH = 36.0f * scale;

    const auto surfaceSize = m_renderTarget->GetSize();

    // 仅在选区已锁定（Selected/Marking）时构建工具栏几何布局并提供工具栏障碍物矩形；
    // 在初始未选区（Selecting）悬停探测窗口预览阶段不构建工具栏，也不驱赶左下角快捷键 HUD。
    if (hasLockedSelection) {
        rebuildCaptureToolbar(state, rect, surfaceSize);
    }

    std::vector<HudObstacle> obstacles;
    if (hasLockedSelection) {
        if (state.primaryToolbarRect.right > state.primaryToolbarRect.left &&
            state.primaryToolbarRect.bottom > state.primaryToolbarRect.top) {
            obstacles.push_back({state.primaryToolbarRect, HudObstacleType::PrimaryToolbar, 2.5f});
        }
        if (!state.secondaryToolbarButtons.empty() &&
            state.secondaryToolbarRect.right > state.secondaryToolbarRect.left &&
            state.secondaryToolbarRect.bottom > state.secondaryToolbarRect.top) {
            obstacles.push_back({state.secondaryToolbarRect, HudObstacleType::SecondaryToolbar, 2.0f});
        }
        if (!state.selectionSideButtons.empty() &&
            state.selectionSideRect.right > state.selectionSideRect.left &&
            state.selectionSideRect.bottom > state.selectionSideRect.top) {
            obstacles.push_back({state.selectionSideRect, HudObstacleType::SecondaryToolbar, 2.0f});
        }
        if (state.openSubmenu != SubmenuType::None &&
            state.openSubmenuRect.right > state.openSubmenuRect.left &&
            state.openSubmenuRect.bottom > state.openSubmenuRect.top) {
            obstacles.push_back({state.openSubmenuRect, HudObstacleType::SecondaryToolbar, 2.2f});
        }
        if (state.sliderPopup.type != SliderPopupType::None &&
            state.sliderPopup.popupRect.right > state.sliderPopup.popupRect.left &&
            state.sliderPopup.popupRect.bottom > state.sliderPopup.popupRect.top) {
            obstacles.push_back({state.sliderPopup.popupRect, HudObstacleType::SecondaryToolbar, 2.2f});
        }
        if (state.dropdownMenu.type != DropdownType::None && !state.dropdownMenu.items.empty()) {
            D2D1_RECT_F dmRect = state.dropdownMenu.items.front().rect;
            for (const auto& item : state.dropdownMenu.items) {
                dmRect.left = (std::min)(dmRect.left, item.rect.left);
                dmRect.top = (std::min)(dmRect.top, item.rect.top);
                dmRect.right = (std::max)(dmRect.right, item.rect.right);
                dmRect.bottom = (std::max)(dmRect.bottom, item.rect.bottom);
            }
            obstacles.push_back({dmRect, HudObstacleType::SecondaryToolbar, 2.2f});
            if (state.dropdownMenu.childMenuRect.right > state.dropdownMenu.childMenuRect.left &&
                state.dropdownMenu.childMenuRect.bottom > state.dropdownMenu.childMenuRect.top) {
                obstacles.push_back({state.dropdownMenu.childMenuRect, HudObstacleType::SecondaryToolbar, 2.2f});
            }
        }
        if (!state.detectedQrText.empty() &&
            state.qrChipRect.right > state.qrChipRect.left &&
            state.qrChipRect.bottom > state.qrChipRect.top) {
            obstacles.push_back({state.qrChipRect, HudObstacleType::SecondaryToolbar, 2.0f});
        }
    }
    if (ShortcutHintOverlay::instance().isVisible()) {
        RECT hintRect = ShortcutHintOverlay::instance().getBounds();
        if (hintRect.right > hintRect.left && hintRect.bottom > hintRect.top) {
            int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            RECT winRc{};
            if (m_hwnd && IsWindow(m_hwnd) && GetWindowRect(m_hwnd, &winRc)) {
                vx = winRc.left;
                vy = winRc.top;
            }
            obstacles.push_back({
                D2D1::RectF(static_cast<float>(hintRect.left - vx), static_cast<float>(hintRect.top - vy),
                            static_cast<float>(hintRect.right - vx), static_cast<float>(hintRect.bottom - vy)),
                HudObstacleType::ActiveAnnotation,
                2.0f
            });
        }
    }

    // 1. 注册 8 个调节手柄热区为障碍物，杜绝尺寸胶囊遮挡把手与圆角指示点
    const float handleBoxR = 12.0f * scale;
    const float cx = (rect.left + rect.right) * 0.5f;
    const float cy = (rect.top + rect.bottom) * 0.5f;
    const D2D1_POINT_2F handlePoints[8] = {
        {rect.left, rect.top}, {cx, rect.top}, {rect.right, rect.top},
        {rect.left, cy},                       {rect.right, cy},
        {rect.left, rect.bottom}, {cx, rect.bottom}, {rect.right, rect.bottom}
    };
    for (const auto& hp : handlePoints) {
        obstacles.push_back({
            D2D1::RectF(hp.x - handleBoxR, hp.y - handleBoxR, hp.x + handleBoxR, hp.y + handleBoxR),
            HudObstacleType::SelectionHandle,
            1.5f
        });
    }

    // 2. 注册所有截图标注框（文本框、矩形、箭头、序列号等）为障碍物，彻底杜绝挡住标注
    for (const auto& elem : state.markup.elements()) {
        if (!elem) continue;
        cv::Rect bbox = elem->getBoundingBox();
        if (bbox.width <= 0 || bbox.height <= 0) continue;
        if (elem->supportsRotation() && transform2d::isRotated(elem->rotationDeg)) {
            bbox = transform2d::computeWorldAabb(bbox, elem->rotationDeg);
        }
        float bLeft = rect.left + static_cast<float>(bbox.x);
        float bTop = rect.top + static_cast<float>(bbox.y);
        float bRight = bLeft + static_cast<float>(bbox.width);
        float bBottom = bTop + static_cast<float>(bbox.height);
        obstacles.push_back({D2D1::RectF(bLeft, bTop, bRight, bBottom), HudObstacleType::ActiveAnnotation, 2.0f});
    }

    // 3. 正在绘制图元（isMarking）时的动态拉框预览避让
    if (state.isMarking) {
        float mx1 = (std::min)(static_cast<float>(state.markupStart.x), static_cast<float>(state.markupEnd.x));
        float my1 = (std::min)(static_cast<float>(state.markupStart.y), static_cast<float>(state.markupEnd.y));
        float mx2 = (std::max)(static_cast<float>(state.markupStart.x), static_cast<float>(state.markupEnd.x));
        float my2 = (std::max)(static_cast<float>(state.markupStart.y), static_cast<float>(state.markupEnd.y));
        const float pad = 8.0f * scale;
        obstacles.push_back({D2D1::RectF(mx1 - pad, my1 - pad, mx2 + pad, my2 + pad), HudObstacleType::ActiveAnnotation, 2.2f});
    }

    D2D1_RECT_F curMonRect{}, curWorkRect{};
    resolveMonitorBoundsInCanvas(
        static_cast<float>(state.currentCursor.x),
        static_cast<float>(state.currentCursor.y),
        surfaceSize, curMonRect, curWorkRect);
    const D2D1_SIZE_F localWorkSize = D2D1::SizeF(
        (std::max)(64.0f, curWorkRect.right - curWorkRect.left),
        (std::max)(64.0f, curWorkRect.bottom - curWorkRect.top));

    // 3.5. 预选/拖拽阶段像素取色放大镜（Loupe）与动态放大镜（Magnifier）几何避让
    if (!hasLockedSelection || state.dragging) {
        const D2D1_RECT_F localLoupe = computeSelectionLoupeRect(
            static_cast<float>(state.currentCursor.x) - curWorkRect.left,
            static_cast<float>(state.currentCursor.y) - curWorkRect.top,
            localWorkSize, scale);
        state.loupeHudRect = D2D1::RectF(
            localLoupe.left + curWorkRect.left,
            localLoupe.top + curWorkRect.top,
            localLoupe.right + curWorkRect.left,
            localLoupe.bottom + curWorkRect.top);
        obstacles.push_back({state.loupeHudRect, HudObstacleType::Cursor, 4.0f});
    } else if (state.currentTool == MarkupTool::Magnifier && !state.isMarking && !state.isManipulating) {
        const float magR = (static_cast<float>(state.dynamicMagnifierRadius) + 12.0f) * scale;
        const float curFx = static_cast<float>(state.currentCursor.x);
        const float curFy = static_cast<float>(state.currentCursor.y);
        obstacles.push_back({
            D2D1::RectF(curFx - magR, curFy - magR, curFx + magR, curFy + magR),
            HudObstacleType::Cursor,
            3.5f
        });
    }

    // 4. 光标避让策略：
    // 展开尺寸菜单时用户正在点击菜单选项，不主动躲避光标；
    // 处于预选探测(!hasLockedSelection)、拖拽、调整选区、手柄操作、图元绘制或光标进入选区内部/靠近把手时，强力避让光标
    const bool isInteracting = state.dragging || state.isMarking || state.isManipulating ||
                               state.isAdjustingSelection || state.isAdjustingCornerRadius;
    const float handleSafeR = 26.0f * scale;
    bool nearAnyHandle = false;
    for (const auto& hp : handlePoints) {
        if (std::hypot(static_cast<float>(state.currentCursor.x) - hp.x,
                       static_cast<float>(state.currentCursor.y) - hp.y) <= handleSafeR) {
            nearAnyHandle = true;
            break;
        }
    }
    const bool cursorInsideSelection = (state.currentCursor.x >= rect.left && state.currentCursor.x <= rect.right &&
                                        state.currentCursor.y >= rect.top && state.currentCursor.y <= rect.bottom);

    if (!state.isSizeMenuOpen) {
        float curSafeR = 28.0f * scale;
        D2D1_RECT_F cursorObstacle = D2D1::RectF(
            static_cast<float>(state.currentCursor.x) - curSafeR,
            static_cast<float>(state.currentCursor.y) - curSafeR,
            static_cast<float>(state.currentCursor.x) + curSafeR,
            static_cast<float>(state.currentCursor.y) + curSafeR);
        if (!hasLockedSelection || isInteracting || nearAnyHandle || cursorInsideSelection) {
            obstacles.push_back({cursorObstacle, HudObstacleType::Cursor, 3.0f});
        }
    }

    HudPlacementConfig hudCfg;
    hudCfg.edgeGap = 16.0f;
    hudCfg.screenMargin = 8.0f;
    hudCfg.cursorSafeRadius = 28.0f;
    hudCfg.stabilityBonus = 45.0f;
    hudCfg.allowInsideCandidates = true;
    hudCfg.avoidCursor = true;

    const D2D1_RECT_F localAnchorRect = D2D1::RectF(
        rect.left - curWorkRect.left,
        rect.top - curWorkRect.top,
        rect.right - curWorkRect.left,
        rect.bottom - curWorkRect.top);
    std::vector<HudObstacle> localObstacles;
    localObstacles.reserve(obstacles.size());
    for (const auto& obs : obstacles) {
        localObstacles.push_back({
            D2D1::RectF(obs.rect.left - curWorkRect.left,
                        obs.rect.top - curWorkRect.top,
                        obs.rect.right - curWorkRect.left,
                        obs.rect.bottom - curWorkRect.top),
            obs.type,
            obs.weight
        });
    }

    auto placement = HudAvoidanceEngine::solvePlacement(
        localAnchorRect, labelW, labelH, localWorkSize, localObstacles, hudCfg, scale, state.lastSizeHudEdge);

    state.lastSizeHudEdge = static_cast<int>(placement.edge);
    auto pillRect = D2D1::RectF(
        placement.rect.left + curWorkRect.left,
        placement.rect.top + curWorkRect.top,
        placement.rect.right + curWorkRect.left,
        placement.rect.bottom + curWorkRect.top);
    state.sizeHudRect = pillRect;

    float labelX = pillRect.left;
    float labelY = pillRect.top;

    // 判定鼠标悬停状态
    bool isHovered = (state.currentCursor.x >= pillRect.left && state.currentCursor.x <= pillRect.right &&
                      state.currentCursor.y >= pillRect.top && state.currentCursor.y <= pillRect.bottom);
    state.isSizeHudHovered = isHovered;

    const float pillRadius = 11.0f * scale;
    auto pillRounded = D2D1::RoundedRect(pillRect, pillRadius, pillRadius);

    // 1. 统一复用动态明暗主题微晶浮岛底板（雪瓷白 / 黑曜石微晶玻璃 + 动态强调色）
    CapturePaletteScope paletteScope(m_displayPalette.forRect(m_hwnd, pillRect));
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool activeState = isHovered || state.isSizeMenuOpen || isInlineEditing;
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), pillRect, pillRadius, pal.isDark);

    ComPtr<ID2D1SolidColorBrush> pillBorder, pillText, posTextBrush, accentBrush, dividerBrush, subPillBg, subPillBorder;
    m_renderTarget->CreateSolidColorBrush(
        activeState ? pal.accentBorder : pal.panelBorder,
        pillBorder.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, pillText.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.secondaryText, posTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, accentBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.divider, dividerBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        activeState ? pal.hoverBg : pal.accentSoftBg,
        subPillBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.accentBorder,
        subPillBorder.GetAddressOf());

    if (activeState && pillBorder) {
        m_renderTarget->DrawRoundedRectangle(pillRounded, pillBorder.Get(), 1.0f * scale);
    }

    // 3. 多段式结构化仪表渲染
    float cursorX = labelX + padX;
    const float midY = labelY + labelH * 0.5f;

    // 3.1 左侧四角取景框矢量图标
    if (accentBrush) {
        const float ix1 = cursorX + 1.0f * scale;
        const float iy1 = midY - iconSz * 0.5f + 1.0f * scale;
        const float ix2 = cursorX + iconSz - 1.0f * scale;
        const float iy2 = midY + iconSz * 0.5f - 1.0f * scale;
        const float arm = 4.2f * scale;
        const float sw = 1.6f * scale;
        m_renderTarget->DrawLine(D2D1::Point2F(ix1, iy1 + arm), D2D1::Point2F(ix1, iy1), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix1, iy1), D2D1::Point2F(ix1 + arm, iy1), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix2 - arm, iy1), D2D1::Point2F(ix2, iy1), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix2, iy1), D2D1::Point2F(ix2, iy1 + arm), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix1, iy2 - arm), D2D1::Point2F(ix1, iy2), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix1, iy2), D2D1::Point2F(ix1 + arm, iy2), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix2 - arm, iy2), D2D1::Point2F(ix2, iy2), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix2, iy2), D2D1::Point2F(ix2, iy2 - arm), accentBrush.Get(), sw);
    }
    cursorX += iconSz + iconGap;

    // 3.1b 原地精确尺寸输入模式：[ W ] × [ H ] px
    if (isInlineEditing) {
        const float boxTop = midY - editBoxH * 0.5f;
        const D2D1_RECT_F wBox = D2D1::RectF(cursorX, boxTop, cursorX + editBoxW, boxTop + editBoxH);
        cursorX += editBoxW;
        const D2D1_RECT_F xBox = D2D1::RectF(cursorX, labelY, cursorX + editCrossW, labelY + labelH);
        cursorX += editCrossW;
        const D2D1_RECT_F hBox = D2D1::RectF(cursorX, boxTop, cursorX + editBoxW, boxTop + editBoxH);
        cursorX += editBoxW + 6.0f * scale;
        const D2D1_RECT_F unitBox = D2D1::RectF(cursorX, labelY, pillRect.right - padX * 0.6f, labelY + labelH);

        state.sizeInlineEdit.widthBoxRect = wBox;
        state.sizeInlineEdit.heightBoxRect = hBox;
        state.sizeHudAspectBadgeRect = D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);

        ComPtr<ID2D1SolidColorBrush> inputBg, inputInactiveBorder, inputActiveBorder, caretBrush;
        m_renderTarget->CreateSolidColorBrush(
            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f) : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f),
            inputBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.panelBorder, inputInactiveBorder.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accent, inputActiveBorder.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accent, caretBrush.GetAddressOf());

        const bool showCaret = ((GetTickCount() - state.sizeInlineEdit.lastInputTick) < 500u) ||
                               ((GetTickCount() / 500u) % 2u == 0u);
        auto drawEditField = [&](const D2D1_RECT_F& box, const std::wstring& txt, bool focused) {
            const auto rr = D2D1::RoundedRect(box, 5.5f * scale, 5.5f * scale);
            if (inputBg) m_renderTarget->FillRoundedRectangle(rr, inputBg.Get());
            ID2D1Brush* bBr = focused ? inputActiveBorder.Get() : inputInactiveBorder.Get();
            if (bBr) m_renderTarget->DrawRoundedRectangle(rr, bBr, (focused ? 1.5f : 0.9f) * scale);
            if (primaryFmt && pillText) {
                TextFormatScope sc(primaryFmt, DWRITE_TEXT_ALIGNMENT_CENTER,
                                   DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawTextW(txt.c_str(), static_cast<UINT32>(txt.size()),
                                          primaryFmt, box, pillText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            if (focused && showCaret && caretBrush) {
                const float tw = txt.empty() ? 0.0f : measureSpanWidth(txt, primaryFmt, 8.2f);
                const float cxCaret = (std::min)(box.right - 4.0f * scale, (box.left + box.right) * 0.5f + tw * 0.5f + 1.5f * scale);
                m_renderTarget->DrawLine(
                    D2D1::Point2F(cxCaret, box.top + 4.5f * scale),
                    D2D1::Point2F(cxCaret, box.bottom - 4.5f * scale),
                    caretBrush.Get(), 1.5f * scale);
            }
        };

        drawEditField(wBox, state.sizeInlineEdit.widthBuf, !state.sizeInlineEdit.editingHeight);
        if (badgeFmt && posTextBrush) {
            TextFormatScope sc(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER,
                               DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(L"\u00D7", 1, badgeFmt, xBox, posTextBrush.Get());
        }
        drawEditField(hBox, state.sizeInlineEdit.heightBuf, state.sizeInlineEdit.editingHeight);
        if (badgeFmt && accentBrush) {
            TextFormatScope sc(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING,
                               DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(L"px", 2, badgeFmt, unitBox, accentBrush.Get());
        }
        return;
    }

    // 3.2 可选光标/选区坐标段 + 竖向微晶刻痕
    if (!posStr.empty() && badgeFmt && posTextBrush) {
        TextFormatScope scope(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        m_renderTarget->DrawTextW(
            posStr.c_str(), static_cast<UINT32>(posStr.size()), badgeFmt,
            D2D1::RectF(cursorX, labelY, cursorX + posW + 4.0f * scale, labelY + labelH),
            posTextBrush.Get());
        cursorX += posW;
        if (dividerBrush) {
            const float divX = cursorX + dividerZone * 0.5f;
            m_renderTarget->DrawLine(
                D2D1::Point2F(divX, labelY + 9.5f * scale),
                D2D1::Point2F(divX, labelY + labelH - 9.5f * scale),
                dividerBrush.Get(), 1.0f * scale);
        }
        cursorX += dividerZone;
    }

    // 3.3 主尺寸数字段 (W × H) + 独立排印的单位后缀 (px / dp)
    if (primaryFmt && pillText) {
        TextFormatScope scope(primaryFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawTextW(
            mainSizeStr.c_str(), static_cast<UINT32>(mainSizeStr.size()), primaryFmt,
            D2D1::RectF(cursorX, labelY, cursorX + mainW + 6.0f * scale, labelY + labelH),
            pillText.Get());
        cursorX += mainW;
    }

    if (!unitTagStr.empty() && badgeFmt) {
        cursorX += unitGap;
        if (isDpMode) {
            // dp 逻辑像素换算态：以精致温润晨雾紫晶微晶胶囊凸显，一眼区分物理与逻辑尺寸
            const float unitChipH = 20.0f * scale;
            const float unitTop = midY - unitChipH * 0.5f;
            D2D1_RECT_F uRect = D2D1::RectF(cursorX, unitTop, cursorX + unitW, unitTop + unitChipH);
            auto uRound = D2D1::RoundedRect(uRect, 5.0f * scale, 5.0f * scale);
            if (subPillBg) m_renderTarget->FillRoundedRectangle(uRound, subPillBg.Get());
            if (subPillBorder) m_renderTarget->DrawRoundedRectangle(uRound, subPillBorder.Get(), 0.9f * scale);
            if (accentBrush) {
                TextFormatScope uScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawTextW(unitTagStr.c_str(), static_cast<UINT32>(unitTagStr.size()), badgeFmt, uRect, accentBrush.Get());
            }
        } else if (posTextBrush) {
            // px 物理像素默认态：采用暖月银次级字号并自然微沉 0.8px 对齐大数字视觉基线，清爽不抢戏
            TextFormatScope uScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(
                unitTagStr.c_str(), static_cast<UINT32>(unitTagStr.size()), badgeFmt,
                D2D1::RectF(cursorX, labelY + 0.8f * scale, cursorX + unitW + 4.0f * scale, labelY + labelH),
                posTextBrush.Get());
        }
        cursorX += unitW;
    }

    // 3.4 内嵌圆角微晶状态徽章 (比例锁定 / 圆角半径 / 美化外壳)
    state.sizeHudAspectBadgeRect = D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);
    if (badgeFmt && accentBrush) {
        const float subH = 22.0f * scale;
        const float subTop = midY - subH * 0.5f;
        const float subRadius = 5.5f * scale;
        TextFormatScope scope(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        for (size_t i = 0; i < badges.size(); ++i) {
            cursorX += badgeGap;
            const float bw = badgeWidths[i];
            D2D1_RECT_F bRect = D2D1::RectF(cursorX, subTop, cursorX + bw, subTop + subH);
            if (i == 0 && state.aspectRatio != AspectRatioPreset::Free) {
                state.sizeHudAspectBadgeRect = bRect;
            }
            auto bRounded = D2D1::RoundedRect(bRect, subRadius, subRadius);
            if (subPillBg) m_renderTarget->FillRoundedRectangle(bRounded, subPillBg.Get());
            if (subPillBorder) m_renderTarget->DrawRoundedRectangle(bRounded, subPillBorder.Get(), 1.0f * scale);
            m_renderTarget->DrawTextW(
                badges[i].c_str(), static_cast<UINT32>(badges[i].size()), badgeFmt,
                bRect, accentBrush.Get());
            cursorX += bw;
        }
    }

    // 3.5 右侧下拉菜单指示微箭头（悬停或展开时点亮晨雾紫晶微光）
    ID2D1Brush* chevBrush = activeState && accentBrush ? accentBrush.Get() : posTextBrush.Get();
    if (chevBrush) {
        const float chevCx = pillRect.right - padX - 3.5f * scale;
        const float chevHalfW = 3.4f * scale;
        const float chevHalfH = 2.0f * scale;
        const float dir = state.isSizeMenuOpen ? -1.0f : 1.0f;
        m_renderTarget->DrawLine(
            D2D1::Point2F(chevCx - chevHalfW, midY - chevHalfH * dir),
            D2D1::Point2F(chevCx, midY + chevHalfH * dir),
            chevBrush, 1.5f * scale);
        m_renderTarget->DrawLine(
            D2D1::Point2F(chevCx, midY + chevHalfH * dir),
            D2D1::Point2F(chevCx + chevHalfW, midY - chevHalfH * dir),
            chevBrush, 1.5f * scale);
    }
}

void CaptureRenderer::drawSizeMenu(const D2D1_RECT_F& hudRect, CaptureState& state) {
    if (!state.isSizeMenuOpen || !m_renderTarget) return;

    const float scale = resolveCaptureToolbarUiScale(state, resolveCaptureViewportBounds(state, hudRect, m_renderTarget->GetSize()));
    const auto sz = m_renderTarget->GetSize();
    const D2D1_RECT_F vp = resolveCaptureViewportBounds(state, hudRect, sz);
    const auto lay = computeSizeMenuLayout(hudRect, sz, scale, &vp);
    const auto& menuRect = lay.menuRect;
    state.sizeMenuRect = menuRect;

    const float menuRadius = 11.0f * scale;
    const auto pal = FloatingGlassBar::resolveThemePalette();
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), menuRect, menuRadius, pal.isDark);

    ComPtr<ID2D1SolidColorBrush> dividerBrush;
    m_renderTarget->CreateSolidColorBrush(pal.divider, dividerBrush.GetAddressOf());

    ComPtr<ID2D1SolidColorBrush> segTrackBg, segTrackBorder, segActiveShadow, segActiveBg, segActiveBorder;
    ComPtr<ID2D1SolidColorBrush> primaryTextBrush, secondaryTextBrush, formulaTextBrush;
    ComPtr<ID2D1SolidColorBrush> rowHoverBg, switchOnBg, switchOffBg, knobShadowBrush, knobBrush;
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.06f)
                   : D2D1::ColorF(241.0f / 255.0f, 245.0f / 255.0f, 249.0f / 255.0f, 0.98f),
        segTrackBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.panelBorder, segTrackBorder.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.28f)
                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.07f),
        segActiveShadow.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(0.18f, 0.22f, 0.30f, 0.96f)
                   : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f),
        segActiveBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentBorder, segActiveBorder.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, primaryTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.secondaryText, secondaryTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.mutedText, formulaTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.hoverBg, rowHoverBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accent, switchOnBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)
                   : D2D1::ColorF(203.0f / 255.0f, 213.0f / 255.0f, 225.0f / 255.0f, 0.95f),
        switchOffBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(0.0f, 0.0f, 0.0f, pal.isDark ? 0.32f : 0.14f),
        knobShadowBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), knobBrush.GetAddressOf());

    const float curX = static_cast<float>(state.currentCursor.x);
    const float curY = static_cast<float>(state.currentCursor.y);
    const auto isCursorIn = [&](const D2D1_RECT_F& r) {
        return curX >= r.left && curX <= r.right && curY >= r.top && curY <= r.bottom;
    };

    // 2. 第 1 区：Apple Studio 级纯白立体浮起双联分段滑块 (px | dp Segmented Control)
    const auto trackRound = D2D1::RoundedRect(lay.segmentTrackRect, 7.5f * scale, 7.5f * scale);
    if (segTrackBg) m_renderTarget->FillRoundedRectangle(trackRound, segTrackBg.Get());
    if (segTrackBorder) m_renderTarget->DrawRoundedRectangle(trackRound, segTrackBorder.Get(), 0.9f * scale);

    const bool isPx = (state.sizeUnit == CaptureState::SizeUnit::Pixel);
    const D2D1_RECT_F& activeSeg = isPx ? lay.pxSegmentRect : lay.dpSegmentRect;
    const D2D1_RECT_F& inactiveSeg = isPx ? lay.dpSegmentRect : lay.pxSegmentRect;
    if (isCursorIn(inactiveSeg) && rowHoverBg) {
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(inactiveSeg, 5.5f * scale, 5.5f * scale), rowHoverBg.Get());
    }
    if (segActiveShadow) {
        const D2D1_RECT_F sRect = D2D1::RectF(activeSeg.left, activeSeg.top + 1.0f * scale, activeSeg.right, activeSeg.bottom + 1.5f * scale);
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(sRect, 5.5f * scale, 5.5f * scale), segActiveShadow.Get());
    }
    const auto activeSegRound = D2D1::RoundedRect(activeSeg, 5.5f * scale, 5.5f * scale);
    if (segActiveBg) m_renderTarget->FillRoundedRectangle(activeSegRound, segActiveBg.Get());
    if (segActiveBorder) m_renderTarget->DrawRoundedRectangle(activeSegRound, segActiveBorder.Get(), 0.9f * scale);

    IDWriteTextFormat* ctrlFmt = m_infoTextFormat ? m_infoTextFormat.Get() : m_hudBadgeFormat.Get();
    IDWriteTextFormat* badgeFmt = m_hudBadgeFormat ? m_hudBadgeFormat.Get() : ctrlFmt;
    if (ctrlFmt && primaryTextBrush && secondaryTextBrush) {
        TextFormatScope segScope(ctrlFmt, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const std::wstring pxLabel = state.toolbarLayoutChinese ? L"px 物理" : L"px";
        const std::wstring dpLabel = state.toolbarLayoutChinese ? L"dp 逻辑" : L"dp";
        m_renderTarget->DrawTextW(pxLabel.c_str(), static_cast<UINT32>(pxLabel.size()), ctrlFmt,
            lay.pxSegmentRect, isPx ? primaryTextBrush.Get() : secondaryTextBrush.Get());
        m_renderTarget->DrawTextW(dpLabel.c_str(), static_cast<UINT32>(dpLabel.size()), ctrlFmt,
            lay.dpSegmentRect, !isPx ? primaryTextBrush.Get() : secondaryTextBrush.Get());
    }

    // 3. 第 2 区：单行换算说明条（动态呈现当前显示器真实缩放比，零折行零重叠）
    const int scalePct = static_cast<int>(std::round(scale * 100.0f));
    const std::wstring formulaText = state.toolbarLayoutChinese
        ? std::format(L"dp = px \u00F7 {:.2g} ({}% \u7F29\u653E)", scale, scalePct)
        : std::format(L"dp = px \u00F7 {:.2g} ({}% scale)", scale, scalePct);
    if (badgeFmt && formulaTextBrush) {
        TextFormatScope fScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawTextW(formulaText.c_str(), static_cast<UINT32>(formulaText.size()), badgeFmt,
            lay.formulaRect, formulaTextBrush.Get());
    }

    if (dividerBrush) {
        m_renderTarget->DrawLine(
            D2D1::Point2F(menuRect.left + 14.0f * scale, lay.dividerY),
            D2D1::Point2F(menuRect.right - 14.0f * scale, lay.dividerY),
            dividerBrush.Get(), 1.0f * scale);
    }

    // 4. 第 3 & 第 4 区：整行同轴对齐的开关项（深石墨开启态 + 浅银灰关闭态）
    auto drawToggleRow = [&](const D2D1_RECT_F& rowRect, const D2D1_RECT_F& swRect, const std::wstring& label, bool checked) {
        if (isCursorIn(rowRect) && rowHoverBg) {
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(rowRect, 6.0f * scale, 6.0f * scale), rowHoverBg.Get());
        }
        if (ctrlFmt && primaryTextBrush) {
            TextFormatScope rScope(ctrlFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            const D2D1_RECT_F labelRect = D2D1::RectF(
                menuRect.left + 14.0f * scale, rowRect.top,
                swRect.left - 8.0f * scale, rowRect.bottom);
            m_renderTarget->DrawTextW(label.c_str(), static_cast<UINT32>(label.size()), ctrlFmt,
                labelRect, primaryTextBrush.Get());
        }
        const float swH = swRect.bottom - swRect.top;
        const auto swRound = D2D1::RoundedRect(swRect, swH * 0.5f, swH * 0.5f);
        ID2D1Brush* trackBrush = checked ? switchOnBg.Get() : switchOffBg.Get();
        if (trackBrush) m_renderTarget->FillRoundedRectangle(swRound, trackBrush);
        if (knobBrush) {
            const float knobR = (swH - 4.0f * scale) * 0.5f;
            const float knobCx = checked ? (swRect.right - swH * 0.5f) : (swRect.left + swH * 0.5f);
            const float knobCy = (swRect.top + swRect.bottom) * 0.5f;
            if (knobShadowBrush) {
                m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobCx, knobCy + 0.8f * scale), knobR, knobR), knobShadowBrush.Get());
            }
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobCx, knobCy), knobR, knobR), knobBrush.Get());
        }
    };

    drawToggleRow(lay.positionRowRect, lay.positionSwitchRect,
                  state.toolbarLayoutChinese ? L"显示坐标" : L"Position",
                  state.showPositionInHud);
    drawToggleRow(lay.unitRowRect, lay.unitSwitchRect,
                  state.toolbarLayoutChinese ? L"显示单位" : L"Unit Suffix",
                  state.showUnitInHud);

    // 5. 第 5 区：常用固定像素预设芯片 + 自定义精确尺寸 (W × H)
    if (dividerBrush) {
        m_renderTarget->DrawLine(
            D2D1::Point2F(menuRect.left + 14.0f * scale, lay.presetsDividerY),
            D2D1::Point2F(menuRect.right - 14.0f * scale, lay.presetsDividerY),
            dividerBrush.Get(), 1.0f * scale);
    }

    if (badgeFmt && formulaTextBrush) {
        TextFormatScope hdrScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING,
                                 DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const std::wstring hdrText = tools3000::core::trWCstrFor(
            state.toolbarLayoutChinese, L"常用像素尺寸", L"Common Sizes");
        m_renderTarget->DrawTextW(hdrText.c_str(), static_cast<UINT32>(hdrText.size()),
                                  badgeFmt, lay.presetsHeaderRect, formulaTextBrush.Get());
    }

    const int curSelW = std::abs(state.dragEnd.x - state.dragStart.x);
    const int curSelH = std::abs(state.dragEnd.y - state.dragStart.y);

    ComPtr<ID2D1SolidColorBrush> chipBg, chipBorder, chipActiveBg, chipActiveText;
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.06f)
                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.045f),
        chipBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.panelBorder, chipBorder.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, chipActiveBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, chipActiveText.GetAddressOf());

    if (badgeFmt) {
        TextFormatScope chipScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER,
                                  DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        for (size_t i = 0; i < CaptureSelectionGeometry::kCommonSizePresets.size(); ++i) {
            const auto& preset = CaptureSelectionGeometry::kCommonSizePresets[i];
            const auto& chipRc = lay.presetChipRects[i];
            const bool matched = (curSelW == preset.width && curSelH == preset.height);
            const bool hovered = isCursorIn(chipRc);
            const auto rr = D2D1::RoundedRect(chipRc, 6.0f * scale, 6.0f * scale);
            if (matched && chipActiveBg) {
                m_renderTarget->FillRoundedRectangle(rr, chipActiveBg.Get());
                if (segActiveBorder) m_renderTarget->DrawRoundedRectangle(rr, segActiveBorder.Get(), 1.0f * scale);
            } else {
                if (hovered && rowHoverBg) {
                    m_renderTarget->FillRoundedRectangle(rr, rowHoverBg.Get());
                } else if (chipBg) {
                    m_renderTarget->FillRoundedRectangle(rr, chipBg.Get());
                }
                if (chipBorder) m_renderTarget->DrawRoundedRectangle(rr, chipBorder.Get(), 0.85f * scale);
            }
            ID2D1Brush* txtBr = matched
                ? static_cast<ID2D1Brush*>(chipActiveText.Get())
                : static_cast<ID2D1Brush*>(primaryTextBrush.Get());
            if (txtBr && preset.label) {
                m_renderTarget->DrawTextW(preset.label, static_cast<UINT32>(wcslen(preset.label)),
                                          badgeFmt, chipRc, txtBr, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    // 底部全宽自定义精确尺寸行（点击原地激活 W×H 输入）
    const auto customRR = D2D1::RoundedRect(lay.customSizeRowRect, 6.5f * scale, 6.5f * scale);
    if (isCursorIn(lay.customSizeRowRect) && rowHoverBg) {
        m_renderTarget->FillRoundedRectangle(customRR, rowHoverBg.Get());
    } else if (chipBg) {
        m_renderTarget->FillRoundedRectangle(customRR, chipBg.Get());
    }
    if (chipBorder) {
        m_renderTarget->DrawRoundedRectangle(customRR, chipBorder.Get(), 0.85f * scale);
    }
    if (ctrlFmt && primaryTextBrush) {
        TextFormatScope cScope(ctrlFmt, DWRITE_TEXT_ALIGNMENT_LEADING,
                               DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const std::wstring customLabel = tools3000::core::trWCstrFor(
            state.toolbarLayoutChinese, L"自定义尺寸 (W \u00D7 H)", L"Custom Size (W x H)");
        const D2D1_RECT_F lblRc = D2D1::RectF(
            lay.customSizeRowRect.left + 8.0f * scale, lay.customSizeRowRect.top,
            lay.customSizeRowRect.right - 34.0f * scale, lay.customSizeRowRect.bottom);
        m_renderTarget->DrawTextW(customLabel.c_str(), static_cast<UINT32>(customLabel.size()),
                                  ctrlFmt, lblRc, primaryTextBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
    if (badgeFmt && chipActiveText) {
        TextFormatScope kScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_TRAILING,
                               DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const D2D1_RECT_F hintRc = D2D1::RectF(
            lay.customSizeRowRect.right - 36.0f * scale, lay.customSizeRowRect.top,
            lay.customSizeRowRect.right - 8.0f * scale, lay.customSizeRowRect.bottom);
        m_renderTarget->DrawTextW(L"2x", 2, badgeFmt, hintRc, chipActiveText.Get());
    }
}

} // namespace tools3000::capture
