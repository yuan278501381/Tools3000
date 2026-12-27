// ─────────────────────────────────────────────────────────────────────────────
// CaptureRendererToolbar.cpp — 截图主/副工具栏、滑块浮窗、套壳预览与下拉菜单渲染子模块
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureBindings.h"
#include "capture/CaptureRendererInternal.h"
#include "core/i18n/UiI18n.h"
#include "capture/TextAnnotationHelper.h"
#include "capture/MarkupCurveGeometry.h"
#include "capture/CaptureHudRimStyle.h"
#include "capture/CaptureHudPalette.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/FloatingGlassBar.h"
#include "capture/CornerRadiusHelper.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"
#include "core/config/ConfigManager.h"
#include "core/utils/ThemeUtils.h"
#include "capture/CaptureHistory.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureStylePopover.h"
#include "capture/CaptureHoverMenuPolicy.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/CaptureToolbarConfig.h"
#include "capture/CaptureToolbarCustomizer.h"
#include "capture/HudAvoidanceEngine.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/ScrollCaptureEditorOverlay.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/NumberBadgeFormatter.h"
#include "capture/SeasonalToolbarDecorator.h"
#include "capture/WatermarkRenderer.h"
#include "ui/ToastStyle.h"
#include <d2d1_1.h>
#include <format>
#include <algorithm>
#include <cmath>
#include <utility>
#include <opencv2/imgproc.hpp>
#include <dxgi.h>

using namespace Microsoft::WRL;

namespace tools3000::capture {

using namespace renderer_detail;

void CaptureRenderer::drawToolbar(const D2D1_RECT_F& selectionRect, CaptureState& state) {
    state.lastTooltipRect = {};
    // 拖拽缩放或平移选区框期间（非长图模式），优雅暂隐主/副工具栏与侧边栏，
    // 避免选区在临界边沿滑动时工具栏高频翻跳晃眼；松手瞬间即在最终选区稳态呈现。
    if (state.isAdjustingSelection && !state.isLongImageMode()) {
        return;
    }

    rebuildCaptureToolbar(state, selectionRect, logicalCanvasSize());
    if (state.toolbarButtons.empty()) return;
    CapturePaletteScope paletteScope(m_displayPalette.forRect(m_hwnd, state.primaryToolbarRect));

    const float scale = resolveToolbarUiRenderScale(state);
    const bool isActiveDragInteraction =
        state.isMarking || state.isAdjustingSelection || state.isAdjustingCornerRadius || state.isManipulating;
    bool ghostFadeToolbar = false;
    if (isActiveDragInteraction) {
        const float pad = 28.0f * scale;
        const float cx = static_cast<float>(state.currentCursor.x);
        const float cy = static_cast<float>(state.currentCursor.y);
        D2D1_RECT_F activeBox = D2D1::RectF(cx - pad, cy - pad, cx + pad, cy + pad);
        if (state.isMarking) {
            const float mx1 = (std::min)(static_cast<float>(state.markupStart.x), cx) - pad;
            const float my1 = (std::min)(static_cast<float>(state.markupStart.y), cy) - pad;
            const float mx2 = (std::max)(static_cast<float>(state.markupStart.x), cx) + pad;
            const float my2 = (std::max)(static_cast<float>(state.markupStart.y), cy) + pad;
            activeBox = D2D1::RectF(mx1, my1, mx2, my2);
        }
        if (HudAvoidanceEngine::rectsIntersect(activeBox, state.primaryToolbarRect) ||
            (!state.secondaryToolbarButtons.empty() && HudAvoidanceEngine::rectsIntersect(activeBox, state.secondaryToolbarRect)) ||
            (!state.selectionSideButtons.empty() && HudAvoidanceEngine::rectsIntersect(activeBox, state.selectionSideRect))) {
            ghostFadeToolbar = true;
        }
    }

    ComPtr<ID2D1Layer> ghostLayer;
    bool pushedGhostLayer = false;
    if (ghostFadeToolbar && SUCCEEDED(m_renderTarget->CreateLayer(nullptr, ghostLayer.GetAddressOf())) && ghostLayer) {
        m_renderTarget->PushLayer(
            D2D1::LayerParameters(D2D1::InfiniteRect(), nullptr, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                  D2D1::IdentityMatrix(), 0.18f),
            ghostLayer.Get());
        pushedGhostLayer = true;
    }

    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;

    // 现代微晶毛玻璃主工具栏（12.5px 柔润圆角 + 真实背景折射 + 顶部微光内棱，与长截图控制栏统一家族美学）
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), state.primaryToolbarRect, 12.5f * scale, isDark, scale);
    // 节日期间纯静态高精矢量微醺点缀（0 持续 GPU / 0 命中测试干扰 / 选区与屏边自动避让收敛）
    SeasonalToolbarDecorator::drawPrimaryToolbarAccent(
        m_renderTarget.Get(),
        m_d2dFactory.Get(),
        state.primaryToolbarRect,
        selectionRect,
        logicalCanvasSize(),
        isDark,
        scale,
        12.5f * scale);

    // 1b. 绘制主工具栏左侧 2x3 六点拖拽手柄 (PixPin 风格自由拖拽握把)
    if (state.toolbarGripRect.right > state.toolbarGripRect.left &&
        state.toolbarGripRect.bottom > state.toolbarGripRect.top) {
        const bool gripHovered = state.isDraggingToolbar ||
            (state.currentCursor.x >= state.toolbarGripRect.left &&
             state.currentCursor.x <= state.toolbarGripRect.right &&
             state.currentCursor.y >= state.toolbarGripRect.top &&
             state.currentCursor.y <= state.toolbarGripRect.bottom);
        ComPtr<ID2D1SolidColorBrush> gripDotBrush;
        const D2D1_COLOR_F gripColor = isDark
            ? D2D1::ColorF(1.0f, 1.0f, 1.0f, gripHovered ? 0.72f : 0.30f)
            : (gripHovered ? CaptureHudPalette::kGripDotHover : CaptureHudPalette::kGripDotIdle);
        m_renderTarget->CreateSolidColorBrush(gripColor, gripDotBrush.GetAddressOf());
        if (gripDotBrush) {
            const float gcx = (state.toolbarGripRect.left + state.toolbarGripRect.right) * 0.5f;
            const float gcy = (state.toolbarGripRect.top + state.toolbarGripRect.bottom) * 0.5f;
            const float colOffset = 2.2f * scale;
            const float rowStep = 5.0f * scale;
            const float dotR = 1.1f * scale;
            for (int rIdx = -1; rIdx <= 1; ++rIdx) {
                const float dy = gcy + static_cast<float>(rIdx) * rowStep;
                m_renderTarget->FillEllipse(
                    D2D1::Ellipse(D2D1::Point2F(gcx - colOffset, dy), dotR, dotR), gripDotBrush.Get());
                m_renderTarget->FillEllipse(
                    D2D1::Ellipse(D2D1::Point2F(gcx + colOffset, dy), dotR, dotR), gripDotBrush.Get());
            }
        }
    }

    const bool showProperties = !state.toolbarCustomizer.visible && !state.secondaryToolbarButtons.empty();
    if (showProperties) {
        FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), state.secondaryToolbarRect, 12.0f * scale, isDark, scale);
    }

    ComPtr<ID2D1SolidColorBrush> buttonBrush;
    ComPtr<ID2D1SolidColorBrush> activeBrush;
    ComPtr<ID2D1SolidColorBrush> dangerHoverBrush;
    ComPtr<ID2D1SolidColorBrush> hoverBrush;
    ComPtr<ID2D1SolidColorBrush> iconBrush;
    ComPtr<ID2D1SolidColorBrush> iconHoverBrush;
    ComPtr<ID2D1SolidColorBrush> disabledIconBrush;
    ComPtr<ID2D1SolidColorBrush> activeIconBrush;
    ComPtr<ID2D1SolidColorBrush> confirmIconBrush;
    ComPtr<ID2D1SolidColorBrush> dangerIconBrush;
    ComPtr<ID2D1SolidColorBrush> tipTextBrush;
    ComPtr<ID2D1SolidColorBrush> secondaryActiveBrush;
    ComPtr<ID2D1SolidColorBrush> separatorBrush;

    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f), buttonBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.hoverBg, hoverBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, activeBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, secondaryActiveBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, activeIconBrush.GetAddressOf());

    m_renderTarget->CreateSolidColorBrush(pal.onAccent, confirmIconBrush.GetAddressOf());

    m_renderTarget->CreateSolidColorBrush(pal.dangerSoftBg, dangerHoverBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.dangerText, dangerIconBrush.GetAddressOf());

    // 常态图标使用柔和石墨/月光银灰告别 18:1 生硬纯黑，悬停瞬间提纯聚焦
    m_renderTarget->CreateSolidColorBrush(pal.iconDefault, iconBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.iconHover, iconHoverBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f)
               : D2D1::ColorF(30.0f / 255.0f, 41.0f / 255.0f, 59.0f / 255.0f, 0.28f),
        disabledIconBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, tipTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.divider, separatorBrush.GetAddressOf());

    auto drawButtonGroup = [&](const std::vector<ToolbarButton>& btnList) {
        // 先为连续的智能文字批注模式按钮绘制高定内凹微晶分段轨道底槽 (Apple/Figma Segmented Control Track)
        {
            float segL = 1e9f, segT = 1e9f, segR = -1e9f, segB = -1e9f;
            int segCount = 0;
            for (const auto& b : btnList) {
                if (b.command == ToolbarCommand::SelectTextMarkupMode) {
                    segL = (std::min)(segL, b.rect.left);
                    segT = (std::min)(segT, b.rect.top);
                    segR = (std::max)(segR, b.rect.right);
                    segB = (std::max)(segB, b.rect.bottom);
                    ++segCount;
                }
            }
            if (segCount >= 2) {
                const float padX = 2.2f * scale;
                const float padY = 1.6f * scale;
                const D2D1_RECT_F trackRc = D2D1::RectF(segL - padX, segT - padY, segR + padX, segB + padY);
                const float trackR = 7.6f * scale;
                ComPtr<ID2D1SolidColorBrush> trackBg, trackRim;
                m_renderTarget->CreateSolidColorBrush(
                    isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.055f)
                           : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.050f),
                    trackBg.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(
                    isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.085f)
                           : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.075f),
                    trackRim.GetAddressOf());
                if (trackBg) {
                    m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(trackRc, trackR, trackR), trackBg.Get());
                }
                if (trackRim) {
                    m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(trackRc, trackR, trackR), trackRim.Get(), 0.9f * scale);
                }
            }
        }

        for (size_t idx = 0; idx < btnList.size(); ++idx) {
            const auto& button = btnList[idx];
            // 绘制前置微刻痕细腻分隔线 (1px 双层微刻痕，严格居中于相邻两枚按钮间距中点)
            if (button.isSeparatorBefore) {
                float sepX = (idx > 0)
                    ? (btnList[idx - 1].rect.right + button.rect.left) * 0.5f
                    : (button.rect.left - 6.0f * scale);
                float sepTop = button.rect.top + 5.0f * scale;
                float sepBottom = button.rect.bottom - 5.0f * scale;
                FloatingGlassBar::drawSeparator(m_renderTarget.Get(), sepX, sepTop, sepBottom, 1.0f, isDark);
            }

            bool isTool = button.command == ToolbarCommand::SelectTool;
            bool isActiveTool = false;
            if (isTool) {
                if (state.isMarkupToolActive || button.isSecondary) {
                    if (button.hasDropdown &&
                        (button.tool == MarkupTool::Rectangle || button.tool == MarkupTool::Ellipse ||
                         button.tool == MarkupTool::Line || button.tool == MarkupTool::Spotlight)) {
                        isActiveTool = (state.currentTool == MarkupTool::Rectangle ||
                                        state.currentTool == MarkupTool::Ellipse ||
                                        state.currentTool == MarkupTool::Line ||
                                        state.currentTool == MarkupTool::Spotlight);
                    } else if (button.tool == MarkupTool::Pen || button.tool == MarkupTool::Highlight) {
                        isActiveTool = (state.currentTool == MarkupTool::Pen || state.currentTool == MarkupTool::Highlight);
                    } else if (button.tool == MarkupTool::Mosaic || button.tool == MarkupTool::Blur) {
                        isActiveTool = (state.currentTool == MarkupTool::Mosaic || state.currentTool == MarkupTool::Blur);
                    } else {
                        isActiveTool = (button.tool == state.currentTool);
                    }
                    if (button.isSecondary) {
                        isActiveTool = (button.tool == state.currentTool);
                    }
                }
            }
            if (button.command == ToolbarCommand::ToggleToolbarCustomizer) {
                isActiveTool = state.toolbarCustomizer.visible;
            }
            if (button.command == ToolbarCommand::ToggleFill) {
                if (button.tool == MarkupTool::Magnifier) {
                    isActiveTool = (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier)
                        ? state.activeElement->fill
                        : state.magnifierShowBadge;
                } else if (button.tool == MarkupTool::Spotlight) {
                    isActiveTool = (state.activeElement && state.activeElement->tool == MarkupTool::Spotlight)
                        ? state.activeElement->spotlightShowBorder
                        : state.currentSpotlightBorder;
                } else if (button.tool == MarkupTool::Number) {
                    isActiveTool = (state.activeElement && state.activeElement->tool == MarkupTool::Number)
                        ? state.activeElement->fill
                        : ((state.currentTool == MarkupTool::Number)
                               ? state.currentFillMode
                               : state.fillModeForTool(MarkupTool::Number));
                } else {
                    isActiveTool = state.currentFillMode;
                }
            }
            if (button.command == ToolbarCommand::SelectMosaicType) {
                const int effectiveMosaicType = (state.currentTool == MarkupTool::Blur) ? 1 : state.currentMosaicType;
                isActiveTool = (button.intParam == effectiveMosaicType);
            }
            if (button.command == ToolbarCommand::SelectTextMarkupMode) {
                isActiveTool = (button.intParam == static_cast<int>(state.currentTextMarkupMode));
            }
            if (button.command == ToolbarCommand::ToggleBeautyShell) {
                isActiveTool = state.beautyShell.enabled;
            }
            if (button.command == ToolbarCommand::ToggleCaptureWatermark) {
                isActiveTool = WatermarkRenderer::isGlobalCaptureWatermarkEnabled();
            }
            if (button.command == ToolbarCommand::ScrollCapture &&
                state.dropdownMenu.type == DropdownType::ScrollCaptureMode) {
                isActiveTool = true;
            }
            if (button.command == ToolbarCommand::SideCycleAspectRatio ||
                button.command == ToolbarCommand::ToggleAspectRatioPopup) {
                isActiveTool = (state.aspectRatio != AspectRatioPreset::Free || state.aspectRatioPopup.visible);
            }
            if (button.command == ToolbarCommand::RecordToggleStudio ||
                button.command == ToolbarCommand::RecordToggleKeycast ||
                button.command == ToolbarCommand::RecordToggleSystemAudio ||
                button.command == ToolbarCommand::RecordToggleMicrophone) {
                isActiveTool = button.boolParam;
            }
            if (button.command == ToolbarCommand::RecordCycleClickEffect) {
                isActiveTool = state.recordSetup.studioMode &&
                               (state.recordSetup.showClickEffects || state.recordSetup.zoomEffectMode != 0);
            }

            if (button.command == ToolbarCommand::ToggleTextOutline) {
                isActiveTool = (button.tool != MarkupTool::Text)
                    ? (state.isEditingOutlineColor || state.sliderPopup.type == SliderPopupType::OutlineWidth)
                    : (state.currentTextOutline || state.isEditingOutlineColor);
            }
            if (button.command == ToolbarCommand::ToggleCurvedTextMode) {
                const bool isCurved = (state.activeElement && state.activeElement->tool == MarkupTool::Text)
                    ? state.activeElement->isCurvedText
                    : state.currentCurvedTextMode;
                isActiveTool = (button.intParam == 1) ? isCurved : !isCurved;
            }
            if (button.command == ToolbarCommand::ToggleTextFontDropdown) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::TextFontFamily);
            }
            if (button.command == ToolbarCommand::ToggleTextStyleDropdown) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::TextStylePanel);
            }
            if (button.command == ToolbarCommand::ToggleArrowAppearanceDropdown) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::ArrowAppearancePanel || button.boolParam);
            }
            if (button.command == ToolbarCommand::SelectTextColorTarget) {
                isActiveTool = (state.stylePopover.type != StylePopoverType::None &&
                                resolveStylePopoverForButton(button, state) == state.stylePopover.type);
            }
            if (button.command == ToolbarCommand::SelectColorChannel) {
                if (button.tool == MarkupTool::Rectangle || button.tool == MarkupTool::Ellipse) {
                    isActiveTool = (state.stylePopover.type != StylePopoverType::None &&
                                    resolveStylePopoverForButton(button, state) == state.stylePopover.type);
                } else {
                    isActiveTool = (button.intParam == 1) ? state.isEditingOutlineColor : !state.isEditingOutlineColor;
                }
            }
            if (button.command == ToolbarCommand::ClearColorChannel) {
                isActiveTool = button.boolParam;
            }
            if (button.command == ToolbarCommand::ToggleSpotlightShape ||
                button.command == ToolbarCommand::ToggleNumberShape ||
                button.command == ToolbarCommand::ToggleMagnifierCallout) {
                isActiveTool = button.boolParam;
            }
            if (button.command == ToolbarCommand::ToggleArrowShadow) {
                isActiveTool = (state.activeElement && state.activeElement->tool == MarkupTool::Arrow)
                    ? state.activeElement->textShadow
                    : state.currentArrowShadow;
            }
            if (button.command == ToolbarCommand::ToggleCurveMode) {
                if (button.intParam == 1) {
                    isActiveTool = !state.currentSmoothCurve;
                } else if (button.intParam == 2) {
                    isActiveTool = state.currentSmoothCurve;
                } else {
                    isActiveTool = state.currentSmoothCurve;
                }
            }
            if (button.command == ToolbarCommand::ToggleLineArrow) {
                isActiveTool = state.currentLineArrowEnabled;
            }
            if (button.command == ToolbarCommand::CycleElementCornerRadius) {
                isActiveTool = (button.intParam > 0 || state.sliderPopup.type == SliderPopupType::CornerRadius);
            }
            if (button.command == ToolbarCommand::ToggleCornerRadius) {
                isActiveTool = (state.effectiveCornerRadius() > 0.5f ||
                                state.sliderPopup.type == SliderPopupType::SelectionCornerRadius);
            }
            if (button.command == ToolbarCommand::ToggleEffectBrushMode) {
                isActiveTool = (button.intParam == (state.effectFreehandMode ? 1 : 0));
            }
            if (button.command == ToolbarCommand::CycleStrokeWidth) {
                isActiveTool = (state.sliderPopup.type == SliderPopupType::StrokeWidth ||
                                state.sliderPopup.type == SliderPopupType::TextFontSize ||
                                state.sliderPopup.type == SliderPopupType::MosaicBlockSize ||
                                state.stylePopover.type == StylePopoverType::EffectBrushStyle ||
                                state.stylePopover.type == StylePopoverType::EraserStyle);
            }
            if (button.command == ToolbarCommand::CycleSpotlightDim) {
                isActiveTool = (state.sliderPopup.type == SliderPopupType::SpotlightDim);
            }
            if (button.command == ToolbarCommand::ToggleLineStyleDropdown) {
                isActiveTool = (state.openSubmenu == SubmenuType::LineStyle);
            }
            if (button.command == ToolbarCommand::ToggleArrowStyleDropdown) {
                isActiveTool = (state.openSubmenu == SubmenuType::ArrowStyle);
            }
            if (button.command == ToolbarCommand::ToggleStartCapDropdown) {
                isActiveTool = (state.openSubmenu == SubmenuType::StartCapStyle);
            }
            if (button.command == ToolbarCommand::ToggleEndCapDropdown) {
                isActiveTool = (state.openSubmenu == SubmenuType::EndCapStyle);
            }
            if (button.command == ToolbarCommand::ToggleNumberFormatDropdown) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::NumberFormat);
            }
            if (button.command == ToolbarCommand::ToggleMagnifierCalloutStyleDropdown) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::MagnifierCalloutStyle);
            }
            if (button.command == ToolbarCommand::CycleBeautyStyle) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::BeautyShellStyle);
            }
            if (button.command == ToolbarCommand::CycleBeautyMacTheme) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::BeautyShellMacTheme);
            }
            if (button.command == ToolbarCommand::CycleBeautyBg) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::BeautyShellBg);
            }
            if (button.command == ToolbarCommand::CycleBeautyPadding) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::BeautyShellPadding);
            }
            if (button.command == ToolbarCommand::CycleBeautyRadius) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::BeautyShellRadius);
            }
            if (button.command == ToolbarCommand::CycleBeautyTornEdges) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::BeautyShellTornEdges);
            }
            if (button.command == ToolbarCommand::CycleBeautyMinimalStyle) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::BeautyShellMinimalStyle);
            }
            if (button.command == ToolbarCommand::RecordSelectMicSource) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::RecordMicSource &&
                                state.recordSetup.format != RecordFormat::GIF);
            }
            if (button.command == ToolbarCommand::RecordToggleSettingsMenu) {
                isActiveTool = (state.dropdownMenu.type == DropdownType::RecordMoreSettings);
            }

            bool isDisabled = false;
            if (button.command == ToolbarCommand::Undo) isDisabled = !state.markup.canUndo();
            else if (button.command == ToolbarCommand::Redo) isDisabled = !state.markup.canRedo();
            else if (button.command == ToolbarCommand::Clear) isDisabled = (state.markup.elementCount() == 0);
            else if ((button.command == ToolbarCommand::RecordToggleStudio ||
                      button.command == ToolbarCommand::RecordToggleSystemAudio ||
                      button.command == ToolbarCommand::RecordToggleMicrophone ||
                      button.command == ToolbarCommand::RecordSelectMicSource) &&
                     state.recordSetup.format == RecordFormat::GIF) {
                isDisabled = true;
            }

            const bool isSplitMicLeft = (button.command == ToolbarCommand::RecordToggleMicrophone &&
                                         state.mode == OverlayMode::RecordRegion);
            const bool isSplitMicRight = (button.command == ToolbarCommand::RecordSelectMicSource);
            const bool isSplitMicHalf = (isSplitMicLeft || isSplitMicRight);

            bool isColor = button.command == ToolbarCommand::SelectColor;
            bool isOutlineColor = button.command == ToolbarCommand::SelectTextOutlineColor;
            bool isDanger = button.command == ToolbarCommand::Cancel;
            bool isConfirm = button.command == ToolbarCommand::Confirm ||
                             button.command == ToolbarCommand::RecordStartConfirm;
            bool isCheckboxItem = (button.command == ToolbarCommand::ToggleLineArrow ||
                                   (button.command == ToolbarCommand::ToggleFill && !button.label.empty()));
            if (state.toolbarCustomizer.visible)
                isActiveTool = button.command == ToolbarCommand::ToggleToolbarCustomizer;
            bool isHovered = !isDisabled && !state.toolbarCustomizer.visible &&
                             state.currentCursor.x >= button.rect.left && state.currentCursor.x <= button.rect.right &&
                             state.currentCursor.y >= button.rect.top  && state.currentCursor.y <= button.rect.bottom;

            const float btnRadius = (button.isSecondary ? 6.5f : 7.5f) * scale;
            auto rounded = D2D1::RoundedRect(button.rect, btnRadius, btnRadius);

            if (isColor) {
                drawPresetColorSwatch(m_renderTarget.Get(), button.rect, button.color, scale, isHovered, hoverBrush.Get());
            } else if (isOutlineColor) {
                // 文字描边色板：采用统一尺寸空心圆环 (Hollow Ring Swatch) 视觉形态，与右侧实心字色圆点形成直觉级区分
                float cx = (button.rect.left + button.rect.right) * 0.5f;
                float cy = (button.rect.top + button.rect.bottom) * 0.5f;
                float r = std::min({button.rect.right - button.rect.left, button.rect.bottom - button.rect.top, 20.0f * scale}) * 0.36f;
                float ringStroke = std::max(2.2f * scale, r * 0.46f);
                float midR = r - ringStroke * 0.35f;
                auto ringEllipse = D2D1::Ellipse(D2D1::Point2F(cx, cy), midR, midR);
                auto outerBorder = D2D1::Ellipse(D2D1::Point2F(cx, cy), midR + ringStroke * 0.5f, midR + ringStroke * 0.5f);
                auto innerBorder = D2D1::Ellipse(D2D1::Point2F(cx, cy), std::max(1.0f, midR - ringStroke * 0.5f), std::max(1.0f, midR - ringStroke * 0.5f));

                bool isActive = button.color.isAuto()
                    ? state.currentTextOutlineColor.isAuto()
                    : (!state.currentTextOutlineColor.isAuto() && button.color == state.currentTextOutlineColor);

                if (button.color.isAuto()) {
                    auto leftClip = D2D1::RectF(cx - r - 2.0f * scale, cy - r - 2.0f * scale, cx, cy + r + 2.0f * scale);
                    auto rightClip = D2D1::RectF(cx, cy - r - 2.0f * scale, cx + r + 2.0f * scale, cy + r + 2.0f * scale);

                    ComPtr<ID2D1SolidColorBrush> blackBrush, whiteBrush;
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.10f, 0.12f, 0.16f, 1.0f), blackBrush.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.98f, 0.98f, 1.0f, 1.0f), whiteBrush.GetAddressOf());

                    if (blackBrush && whiteBrush) {
                        m_renderTarget->PushAxisAlignedClip(leftClip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        m_renderTarget->DrawEllipse(ringEllipse, blackBrush.Get(), ringStroke);
                        m_renderTarget->PopAxisAlignedClip();

                        m_renderTarget->PushAxisAlignedClip(rightClip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        m_renderTarget->DrawEllipse(ringEllipse, whiteBrush.Get(), ringStroke);
                        m_renderTarget->PopAxisAlignedClip();
                    }
                    if (separatorBrush) {
                        m_renderTarget->DrawEllipse(outerBorder, separatorBrush.Get(), 0.9f * scale);
                        m_renderTarget->DrawEllipse(innerBorder, separatorBrush.Get(), 0.9f * scale);
                    }
                } else {
                    ComPtr<ID2D1SolidColorBrush> swatch;
                    m_renderTarget->CreateSolidColorBrush(
                        D2D1::ColorF(button.color.r / 255.0f, button.color.g / 255.0f,
                                     button.color.b / 255.0f, 1.0f),
                        swatch.GetAddressOf());
                    if (swatch) {
                        m_renderTarget->DrawEllipse(ringEllipse, swatch.Get(), ringStroke);
                    }
                    if (separatorBrush) {
                        m_renderTarget->DrawEllipse(outerBorder, separatorBrush.Get(), 0.9f * scale);
                        m_renderTarget->DrawEllipse(innerBorder, separatorBrush.Get(), 0.9f * scale);
                    }
                }

                if (isActive) {
                    auto activeOuter = D2D1::Ellipse(D2D1::Point2F(cx, cy), r + 2.4f * scale, r + 2.4f * scale);
                    if (activeIconBrush) m_renderTarget->DrawEllipse(activeOuter, activeIconBrush.Get(), 1.6f * scale);
                } else if (isHovered && hoverBrush) {
                    auto hoverOuter = D2D1::Ellipse(D2D1::Point2F(cx, cy), r + 2.0f * scale, r + 2.0f * scale);
                    m_renderTarget->DrawEllipse(hoverOuter, hoverBrush.Get(), 1.4f * scale);
                }
            } else {
                if (isConfirm) {
                    const bool isRecordStart = (button.command == ToolbarCommand::RecordStartConfirm);
                    if (isRecordStart) {
                        ComPtr<ID2D1SolidColorBrush> record;
                        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(isHovered ? 0xBE123Cu : 0xDC264Cu), record.GetAddressOf());
                        if (record) m_renderTarget->FillRoundedRectangle(rounded, record.Get());
                        if (confirmIconBrush) confirmIconBrush->SetColor(D2D1::ColorF(D2D1::ColorF::White));
                    } else {
                        FloatingGlassBar::drawButtonPill(m_renderTarget.Get(), button.rect, btnRadius,
                            isHovered, false, false, true, 1.0f, isDark);
                    }
                } else if (isActiveTool && !isCheckboxItem) {
                    if (button.command == ToolbarCommand::SelectTextMarkupMode) {
                        // 高定立体浮起分段滑块卡片 (Elevated Segmented Control Pill) + 底部当前批注色微光指示条
                        ComPtr<ID2D1SolidColorBrush> segShadow, segFill, segRim, segGlowBar;
                        m_renderTarget->CreateSolidColorBrush(
                            isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.34f)
                                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.10f),
                            segShadow.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(
                            isDark ? D2D1::ColorF(45.0f / 255.0f, 52.0f / 255.0f, 68.0f / 255.0f, 0.96f)
                                   : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f),
                            segFill.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(
                            isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.20f)
                                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.13f),
                            segRim.GetAddressOf());
                        m_renderTarget->CreateSolidColorBrush(
                            D2D1::ColorF(state.currentColor.r / 255.0f, state.currentColor.g / 255.0f,
                                         state.currentColor.b / 255.0f, 0.92f),
                            segGlowBar.GetAddressOf());
                        if (segShadow) {
                            auto shRc = D2D1::RectF(button.rect.left, button.rect.top + 1.0f * scale,
                                                    button.rect.right, button.rect.bottom + 1.2f * scale);
                            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(shRc, btnRadius, btnRadius), segShadow.Get());
                        }
                        if (segFill) {
                            m_renderTarget->FillRoundedRectangle(rounded, segFill.Get());
                        }
                        if (segRim) {
                            m_renderTarget->DrawRoundedRectangle(rounded, segRim.Get(), 0.95f * scale);
                        }
                        if (segGlowBar) {
                            const float bcx = (button.rect.left + button.rect.right) * 0.5f;
                            const float pillHalfW = 5.4f * scale;
                            const float pillH = 2.0f * scale;
                            auto indPill = D2D1::RoundedRect(
                                D2D1::RectF(bcx - pillHalfW, button.rect.bottom - 3.0f * scale,
                                            bcx + pillHalfW, button.rect.bottom - 3.0f * scale + pillH),
                                1.0f * scale, 1.0f * scale);
                            m_renderTarget->FillRoundedRectangle(indPill, segGlowBar.Get());
                        }
                    } else {
                        // 现代微晶选中胶囊（柔和品牌微底 + 细腻微晶描边）
                        if (isSplitMicHalf) {
                            ID2D1Brush* keyFill = button.isSecondary ? static_cast<ID2D1Brush*>(secondaryActiveBrush.Get())
                                                                     : static_cast<ID2D1Brush*>(activeBrush.Get());
                            if (keyFill) {
                                const D2D1_RECT_F unionRc = isSplitMicLeft
                                    ? D2D1::RectF(button.rect.left, button.rect.top, button.rect.right + btnRadius + 2.0f * scale, button.rect.bottom)
                                    : D2D1::RectF(button.rect.left - btnRadius - 2.0f * scale, button.rect.top, button.rect.right, button.rect.bottom);
                                m_renderTarget->PushAxisAlignedClip(button.rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(unionRc, btnRadius, btnRadius), keyFill);
                                m_renderTarget->PopAxisAlignedClip();
                            }
                        } else {
                            FloatingGlassBar::drawButtonPill(
                                m_renderTarget.Get(), button.rect, btnRadius, isHovered, true, false, false, 1.0f, isDark);
                        }
                    }
                } else {
                    if (isDanger && isHovered) {
                        FloatingGlassBar::drawButtonPill(
                            m_renderTarget.Get(), button.rect, btnRadius, true, false, true, false, 1.0f, isDark);
                    } else {
                        auto* fillBrush = isHovered ? hoverBrush.Get() : buttonBrush.Get();
                        if (fillBrush) {
                            if (isSplitMicHalf) {
                                const D2D1_RECT_F unionRc = isSplitMicLeft
                                    ? D2D1::RectF(button.rect.left, button.rect.top, button.rect.right + btnRadius + 2.0f * scale, button.rect.bottom)
                                    : D2D1::RectF(button.rect.left - btnRadius - 2.0f * scale, button.rect.top, button.rect.right, button.rect.bottom);
                                m_renderTarget->PushAxisAlignedClip(button.rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(unionRc, btnRadius, btnRadius), fillBrush);
                                m_renderTarget->PopAxisAlignedClip();
                            } else {
                                m_renderTarget->FillRoundedRectangle(rounded, fillBrush);
                            }
                        }
                    }
                }

                // 一体化分体双舱胶囊中间微晶分割丝线（精准像素对齐，上下优雅留白）
                if (isSplitMicRight && separatorBrush) {
                    const float divX = std::floor(button.rect.left) + 0.5f;
                    m_renderTarget->DrawLine(
                        D2D1::Point2F(divX, button.rect.top + 6.0f * scale),
                        D2D1::Point2F(divX, button.rect.bottom - 6.0f * scale),
                        separatorBrush.Get(),
                        1.0f * scale);
                }

                auto* currentIconBrush = isDisabled ? disabledIconBrush.Get()
                                       : isConfirm ? confirmIconBrush.Get()
                                       : (isActiveTool && !isCheckboxItem) ? activeIconBrush.Get()
                                       : (isDanger && isHovered) ? dangerIconBrush.Get()
                                       : (isHovered && iconHoverBrush) ? iconHoverBrush.Get()
                                       : iconBrush.Get();
                ToolbarButton renderBtn = button;
                if (renderBtn.command == ToolbarCommand::ChooseCustomColor) {
                    renderBtn.color = state.resolveActivePaletteColor(renderBtn.tool);
                }
                bool drewCustomBeauty = false;
                if (renderBtn.command == ToolbarCommand::RecordToggleStudio) {
                    // 演播室单次会话开关矢量图标（Lucide 场记板 clapperboard + 激活态星芒 / 关闭态斜杠，零 Emoji）
                    const float cxBtn = (renderBtn.rect.left + renderBtn.rect.right) * 0.5f;
                    const float cyBtn = (renderBtn.rect.top + renderBtn.rect.bottom) * 0.5f;
                    const float s = (std::min)(renderBtn.rect.right - renderBtn.rect.left,
                                               renderBtn.rect.bottom - renderBtn.rect.top) / 24.0f * 0.68f;
                    const float strokeW = (std::max)(1.35f, 1.55f * scale);
                    auto pt = [&](float x, float y) -> D2D1_POINT_2F {
                        return D2D1::Point2F(cxBtn + (x - 12.0f) * s, cyBtn + (y - 12.0f) * s);
                    };
                    ID2D1Brush* studioBrush = currentIconBrush;
                    ComPtr<ID2D1SolidColorBrush> mutedStudioBrush;
                    if (!isDisabled && !renderBtn.boolParam && !isHovered) {
                        const D2D1_COLOR_F baseCol = pal.iconDefault;
                        if (SUCCEEDED(m_renderTarget->CreateSolidColorBrush(
                                D2D1::ColorF(baseCol.r, baseCol.g, baseCol.b, baseCol.a * 0.56f),
                                mutedStudioBrush.GetAddressOf())) && mutedStudioBrush) {
                            studioBrush = mutedStudioBrush.Get();
                        }
                    }
                    const D2D1_RECT_F bodyRc = D2D1::RectF(pt(3.5f, 4.5f).x, pt(3.5f, 4.5f).y,
                                                           pt(20.5f, 19.5f).x, pt(20.5f, 19.5f).y);
                    m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(bodyRc, 2.2f * s, 2.2f * s), studioBrush, strokeW);
                    // 顶部场记板横条与两条斜纹
                    m_renderTarget->DrawLine(pt(3.8f, 9.2f), pt(20.2f, 9.2f), studioBrush, strokeW * 0.92f);
                    m_renderTarget->DrawLine(pt(8.2f, 4.8f), pt(6.4f, 9.0f), studioBrush, strokeW * 0.90f);
                    m_renderTarget->DrawLine(pt(14.0f, 4.8f), pt(12.2f, 9.0f), studioBrush, strokeW * 0.90f);
                    if (renderBtn.boolParam && !isDisabled) {
                        // 激活态：画面中央纤锐 4 角星芒（代表演播室美化/运镜精修）
                        m_renderTarget->DrawLine(pt(12.0f, 11.4f), pt(12.0f, 17.2f), studioBrush, strokeW * 0.90f);
                        m_renderTarget->DrawLine(pt(9.1f, 14.3f), pt(14.9f, 14.3f), studioBrush, strokeW * 0.90f);
                        m_renderTarget->FillEllipse(D2D1::Ellipse(pt(12.0f, 14.3f), 1.35f * s, 1.35f * s), studioBrush);
                    } else {
                        // 关闭/不可用态：清晰斜杠，色盲与余光一秒可辨
                        m_renderTarget->DrawLine(pt(4.5f, 19.8f), pt(19.5f, 4.2f), studioBrush, strokeW * 1.05f);
                    }
                    drewCustomBeauty = true;
                }
                if (!drewCustomBeauty && (renderBtn.command == ToolbarCommand::CycleBeautyTornEdges ||
                    renderBtn.command == ToolbarCommand::CycleBeautyMinimalStyle ||
                    (renderBtn.command == ToolbarCommand::CycleBeautyStyle &&
                     (renderBtn.intParam == static_cast<int>(BeautyShellStyle::MinimalFrame) ||
                      renderBtn.intParam == static_cast<int>(BeautyShellStyle::TornEdge))))) {
                    const float cyBtn = (renderBtn.rect.top + renderBtn.rect.bottom) * 0.5f;
                    const float rightInset = renderBtn.hasDropdown ? 10.5f * scale : 4.0f * scale;
                    const float iconW = 13.0f * scale;
                    const float iconH = 10.0f * scale;
                    const float iconL = renderBtn.rect.left + 6.5f * scale;
                    const float iconT = cyBtn - iconH * 0.5f;
                    const float strokeW = (std::max)(1.05f, 1.2f * scale);

                    if (renderBtn.command == ToolbarCommand::CycleBeautyMinimalStyle ||
                        (renderBtn.command == ToolbarCommand::CycleBeautyStyle &&
                         renderBtn.intParam == static_cast<int>(BeautyShellStyle::MinimalFrame))) {
                        // 极简边影图标：1px 纤细圆角框 + 底部微偏移柔和阴影底线
                        const D2D1_RECT_F cardRc = D2D1::RectF(iconL, iconT, iconL + iconW, iconT + iconH - 1.2f * scale);
                        m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(cardRc, 2.0f * scale, 2.0f * scale), currentIconBrush, strokeW);
                        m_renderTarget->DrawLine(
                            D2D1::Point2F(iconL + 2.0f * scale, iconT + iconH + 0.6f * scale),
                            D2D1::Point2F(iconL + iconW - 2.0f * scale, iconT + iconH + 0.6f * scale),
                            currentIconBrush, 0.9f * scale);
                    } else if (m_d2dFactory) {
                        // 撕裂边缘图标：按当前掩码（或默认底边）实时展示锯齿波纹边
                        const uint8_t iconMask = (renderBtn.command == ToolbarCommand::CycleBeautyTornEdges)
                            ? normalizeBeautyTornEdgesMask(static_cast<uint8_t>(renderBtn.intParam & 0xFF))
                            : kBeautyTornBottom;
                        ComPtr<ID2D1PathGeometry> tornIconGeo;
                        if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(tornIconGeo.GetAddressOf())) && tornIconGeo) {
                            ComPtr<ID2D1GeometrySink> sink;
                            if (SUCCEEDED(tornIconGeo->Open(sink.GetAddressOf())) && sink) {
                                const float l = iconL;
                                const float r = iconL + iconW;
                                const float t = iconT;
                                const float b = iconT + iconH;
                                const float zig = 1.7f * scale;
                                sink->BeginFigure(D2D1::Point2F(l, t), D2D1_FIGURE_BEGIN_HOLLOW);
                                // Top
                                if (iconMask & kBeautyTornTop) {
                                    for (int k = 1; k <= 4; ++k) {
                                        const float xk = l + iconW * (static_cast<float>(k) / 4.0f);
                                        const float xm = l + iconW * ((static_cast<float>(k) - 0.5f) / 4.0f);
                                        sink->AddLine(D2D1::Point2F(xm, t + zig));
                                        sink->AddLine(D2D1::Point2F(xk, t));
                                    }
                                } else {
                                    sink->AddLine(D2D1::Point2F(r, t));
                                }
                                // Right
                                if (iconMask & kBeautyTornRight) {
                                    for (int k = 1; k <= 3; ++k) {
                                        const float yk = t + iconH * (static_cast<float>(k) / 3.0f);
                                        const float ym = t + iconH * ((static_cast<float>(k) - 0.5f) / 3.0f);
                                        sink->AddLine(D2D1::Point2F(r - zig, ym));
                                        sink->AddLine(D2D1::Point2F(r, yk));
                                    }
                                } else {
                                    sink->AddLine(D2D1::Point2F(r, b));
                                }
                                // Bottom
                                if (iconMask & kBeautyTornBottom) {
                                    for (int k = 1; k <= 4; ++k) {
                                        const float xk = r - iconW * (static_cast<float>(k) / 4.0f);
                                        const float xm = r - iconW * ((static_cast<float>(k) - 0.5f) / 4.0f);
                                        sink->AddLine(D2D1::Point2F(xm, b - zig));
                                        sink->AddLine(D2D1::Point2F(xk, b));
                                    }
                                } else {
                                    sink->AddLine(D2D1::Point2F(l, b));
                                }
                                // Left
                                if (iconMask & kBeautyTornLeft) {
                                    for (int k = 1; k <= 3; ++k) {
                                        const float yk = b - iconH * (static_cast<float>(k) / 3.0f);
                                        const float ym = b - iconH * ((static_cast<float>(k) - 0.5f) / 3.0f);
                                        sink->AddLine(D2D1::Point2F(l + zig, ym));
                                        sink->AddLine(D2D1::Point2F(l, yk));
                                    }
                                } else {
                                    sink->AddLine(D2D1::Point2F(l, t));
                                }
                                sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                                sink->Close();
                                m_renderTarget->DrawGeometry(tornIconGeo.Get(), currentIconBrush, strokeW);
                            }
                        }
                    }

                    if (!renderBtn.label.empty() && m_infoTextFormat) {
                        const float textLeft = iconL + iconW + 3.5f * scale;
                        const D2D1_RECT_F textRect = D2D1::RectF(
                            textLeft, renderBtn.rect.top, (std::max)(textLeft, renderBtn.rect.right - rightInset), renderBtn.rect.bottom);
                        TextFormatScope lblScope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                                                 DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                        m_renderTarget->DrawText(renderBtn.label.c_str(), static_cast<UINT32>(renderBtn.label.size()),
                                                 m_infoTextFormat.Get(), textRect, currentIconBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                    drewCustomBeauty = true;
                }
                if (!drewCustomBeauty) {
                    drawVectorButtonIcon(renderBtn, renderBtn.rect, currentIconBrush, scale);
                }
                if (button.command == ToolbarCommand::ToggleToolbarCustomizer) {
                    renderMoreToolsButtonDiscoveryDot(
                        m_renderTarget.Get(), button.rect, scale, isDark, isActiveTool, isHovered);
                }
            }

            // 如果带有下拉指示器：主工具栏正方形图标按钮采用右下角微斜切角标；二级胶囊采用右侧 V 型折角箭头
            if (button.hasDropdown) {
                auto* chevBrush = isActiveTool ? activeIconBrush.Get() : iconBrush.Get();
                if (chevBrush) {
                    if (!button.isSecondary && button.label.empty()) {
                        const float cx2 = button.rect.right - 3.2f * scale;
                        const float cy2 = button.rect.bottom - 3.2f * scale;
                        ComPtr<ID2D1PathGeometry> cornerTri;
                        if (m_d2dFactory && SUCCEEDED(m_d2dFactory->CreatePathGeometry(cornerTri.GetAddressOf())) && cornerTri) {
                            ComPtr<ID2D1GeometrySink> sink;
                            if (SUCCEEDED(cornerTri->Open(sink.GetAddressOf())) && sink) {
                                sink->BeginFigure(D2D1::Point2F(cx2, cy2 - 3.6f * scale), D2D1_FIGURE_BEGIN_FILLED);
                                sink->AddLine(D2D1::Point2F(cx2, cy2));
                                sink->AddLine(D2D1::Point2F(cx2 - 3.6f * scale, cy2));
                                sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                                sink->Close();
                                m_renderTarget->FillGeometry(cornerTri.Get(), chevBrush);
                            }
                        }
                    } else {
                        float tx = button.rect.right - 5.2f * scale;
                        float ty = (button.rect.top + button.rect.bottom) * 0.5f;
                        m_renderTarget->DrawLine(D2D1::Point2F(tx - 2.0f * scale, ty - 0.8f * scale),
                                                 D2D1::Point2F(tx, ty + 1.2f * scale), chevBrush, 1.25f * scale);
                        m_renderTarget->DrawLine(D2D1::Point2F(tx, ty + 1.2f * scale),
                                                 D2D1::Point2F(tx + 2.0f * scale, ty - 0.8f * scale), chevBrush, 1.25f * scale);
                    }
                }
            }
        }
    };

    // 主栏、属性栏与侧栏共用同一块屏幕的主题和材质。
    drawButtonGroup(state.toolbarButtons);
    if (showProperties) {
        drawButtonGroup(state.secondaryToolbarButtons);
    }
    // 自定义弹窗展开时优雅暂隐选区右侧快捷竖条，彻底消除两者视觉重叠打架
    if (!state.selectionSideButtons.empty() && !state.toolbarCustomizer.visible) {
        auto sidePanel = state.selectionSideRect;
        const float pad = 3.5f * scale;
        sidePanel.left -= pad;
        sidePanel.right += pad;
        sidePanel.top -= pad;
        sidePanel.bottom += pad;
        FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), sidePanel, 11.f * scale, isDark, scale);
        for (const auto& sbtn : state.selectionSideButtons) {
            const float cxBtn = (sbtn.rect.left + sbtn.rect.right) * 0.5f;
            const float cyBtn = (sbtn.rect.top + sbtn.rect.bottom) * 0.5f;
            const float radBtn = (sbtn.rect.right - sbtn.rect.left) * 0.5f;
            const float dxCur = static_cast<float>(state.currentCursor.x) - cxBtn;
            const float dyCur = static_cast<float>(state.currentCursor.y) - cyBtn;
            const bool isHovered = !state.toolbarCustomizer.visible && (dxCur * dxCur + dyCur * dyCur <= (radBtn + 1.0f * scale) * (radBtn + 1.0f * scale));

            bool isActive = false;
            if (sbtn.command == ToolbarCommand::SideToggleCornerRadius) {
                isActive = (state.effectiveCornerRadius() > 0.5f ||
                            state.sliderPopup.type == SliderPopupType::SelectionCornerRadius);
            } else if (sbtn.command == ToolbarCommand::SideCycleAspectRatio) {
                isActive = (state.aspectRatio != AspectRatioPreset::Free || state.aspectRatioPopup.visible);
            } else if (sbtn.command == ToolbarCommand::SideInvertSelection) {
                isActive = state.hasSavedSelectionBeforeInvert;
            }

            if (isActive) {
                FloatingGlassBar::drawButtonPill(
                    m_renderTarget.Get(), sbtn.rect, 7.5f * scale, isHovered, true, false, false, 1.0f, isDark);
            } else if (isHovered && hoverBrush) {
                m_renderTarget->FillRoundedRectangle(
                    D2D1::RoundedRect(sbtn.rect, 7.5f * scale, 7.5f * scale), hoverBrush.Get());
            }
            auto* ink = isActive ? activeIconBrush.Get()
                      : (isHovered && iconHoverBrush) ? iconHoverBrush.Get()
                      : iconBrush.Get();
            if (ink) drawVectorButtonIcon(sbtn, sbtn.rect, ink, scale);
        }
    }

    // The panel owns this layer. Do not paint a second menu or hover tips behind it.
    if (state.toolbarCustomizer.visible) {
        renderToolbarCustomizerPopover(m_renderTarget.Get(), m_d2dFactory.Get(),
            m_infoTextFormat.Get(), state, m_hudPrimaryFormat.Get());
        return;
    }

    // 绘制展开的二级下拉悬浮菜单
    drawSubmenu(state);

    // 绘制无级滑块与预设悬浮弹窗
    drawSliderPopup(state);

    // 绘制多态微晶下拉菜单
    drawDropdownMenu(state);

    // 绘制方案二独立属性色卡专属微面板
    drawStylePopover(state);

    if (state.toolbarCustomizer.inlineDragActive) {
        renderInlineToolbarDragFeedback(m_renderTarget.Get(), m_infoTextFormat.Get(), state, scale);
    }

    // 悬停浮层提示：世界级微晶胶囊 (DirectWrite 精确排版度量 + 严苛快捷键识别 + 跨双栏/侧边栏/子菜单防遮挡)
    auto looksLikeShortcutKeycap = [](const std::wstring& cand) -> bool {
        if (cand.empty() || cand.size() > 22) return false;
        int spaceCount = 0;
        bool hasAlpha = false;
        bool hasModifierOrSpecial = false;
        bool hasMultiLowerWord = false;
        int curLowerRun = 0;
        for (size_t i = 0; i < cand.size(); ++i) {
            const wchar_t ch = cand[i];
            if (ch > 127 || ch == L'（' || ch == L'）') return false;
            if (ch == L' ') {
                ++spaceCount;
                curLowerRun = 0;
                continue;
            }
            if (ch == L'+' || ch == L'/' || ch == L'[' || ch == L']' || ch == L'·') {
                hasModifierOrSpecial = true;
                curLowerRun = 0;
                continue;
            }
            if (ch >= L'a' && ch <= L'z') {
                hasAlpha = true;
                ++curLowerRun;
                if (curLowerRun >= 5 && i > 0) hasMultiLowerWord = true;
            } else if (ch >= L'A' && ch <= L'Z') {
                hasAlpha = true;
                curLowerRun = 0;
            } else {
                curLowerRun = 0;
            }
        }
        if (spaceCount >= 3) return false;
        if (hasMultiLowerWord && !hasModifierOrSpecial && cand != L"Enter" && cand != L"Escape" && cand != L"Space") {
            return false;
        }
        return hasAlpha || hasModifierOrSpecial;
    };

    auto renderTooltipBubble = [&](const D2D1_RECT_F& anchorRect, const std::wstring& tip,
                                   bool isVerticalSideBar,
                                   const D2D1_RECT_F& avoidA,
                                   const D2D1_RECT_F& avoidB, const ToolbarButton* target=nullptr) {
        if (tip.empty()) return;

        std::wstring labelPart = tip;
        std::wstring kbdPart = L"";
        auto openPos = tip.rfind(L'(');
        auto closePos = tip.rfind(L')');
        if (openPos != std::wstring::npos && closePos != std::wstring::npos && closePos > openPos &&
            closePos + 1 == tip.size()) {
            std::wstring cand = tip.substr(openPos + 1, closePos - openPos - 1);
            const auto id = target ? bindings::buttonId(*target) : std::string_view{};
            if (id=="save") {
                kbdPart = bindings::label(id,state.toolbarLayoutChinese);
                labelPart = state.toolbarLayoutChinese ? L"另存为 · 右键快速保存" : L"Save As · Right-click to quick save";
            } else if (!id.empty() ? cand == bindings::label(id,state.toolbarLayoutChinese) : looksLikeShortcutKeycap(cand)) {
                labelPart = tip.substr(0, openPos);
                while (!labelPart.empty() && labelPart.back() == L' ') labelPart.pop_back();
                kbdPart = cand;
            }
        }

        float labelW = 0.0f;
        float textH = 14.0f * scale;
        if (m_dwriteFactory && m_infoTextFormat) {
            ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                labelPart.c_str(), static_cast<UINT32>(labelPart.size()),
                m_infoTextFormat.Get(), 800.0f * scale, 100.0f * scale, layout.GetAddressOf())) && layout) {
                DWRITE_TEXT_METRICS m{};
                if (SUCCEEDED(layout->GetMetrics(&m))) {
                    labelW = m.width;
                    textH = (std::max)(textH, m.height);
                }
            }
        }
        if (labelW <= 0.0f) {
            labelW = static_cast<float>(labelPart.size()) * 11.5f * scale;
        }

        float kbdW = 0.0f;
        if (!kbdPart.empty()) {
            if (m_dwriteFactory && m_infoTextFormat) {
                ComPtr<IDWriteTextLayout> kLayout;
                if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                    kbdPart.c_str(), static_cast<UINT32>(kbdPart.size()),
                    m_infoTextFormat.Get(), 400.0f * scale, 100.0f * scale, kLayout.GetAddressOf())) && kLayout) {
                    DWRITE_TEXT_METRICS km{};
                    if (SUCCEEDED(kLayout->GetMetrics(&km))) {
                        kbdW = km.width + 10.0f * scale;
                    }
                }
            }
            if (kbdW <= 0.0f) {
                kbdW = (static_cast<float>(kbdPart.size()) * 7.5f + 10.0f) * scale;
            }
        }

        const float padX = 10.0f * scale;
        const float kbdGap = kbdPart.empty() ? 0.0f : 8.0f * scale;
        float tw = padX * 2.0f + labelW + kbdGap + kbdW;
        float th = 26.0f * scale;

        auto sz = logicalCanvasSize();
        const D2D1_RECT_F vp = resolveCaptureViewportBounds(state, anchorRect, sz);
        D2D1_RECT_F tipRect{};
        if (state.openSubmenu != SubmenuType::None && isVerticalSideBar) {
            std::vector<D2D1_RECT_F> obstacles;
            obstacles.push_back(state.openSubmenuRect);
            obstacles.push_back(state.primaryToolbarRect);
            obstacles.push_back(state.secondaryToolbarRect);
            tipRect = resolveNonOverlappingTooltipRect(anchorRect, tw, th, scale, sz, obstacles, &vp);
            if (tipRect.right <= tipRect.left || tipRect.bottom <= tipRect.top) {
                return; // 屏幕角落极端情况下宁可隐藏，严格保证 Tooltip 与二级菜单 0 像素重叠
            }
        } else {
            tipRect = calculateTooltipRect(anchorRect, tw, th, scale, sz,
                                           state.toolbarLayoutSelection,
                                           avoidA,
                                           avoidB,
                                           isVerticalSideBar,
                                           &vp);
        }

        // 悬停提示气泡（Tooltip HUD）跟随系统明暗（浅色雪瓷磨砂 / 深色黑曜石），与工具栏浑然一体
        state.lastTooltipRect = tipRect;
        const auto tipPal = FloatingGlassBar::resolveThemePalette();
        const bool tipDark = tipPal.isDark;
        FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), tipRect, 8.5f * scale, tipDark, scale);

        ComPtr<ID2D1SolidColorBrush> textBrush, kbdBgBrush, kbdBorderBrush, kbdTextBrush;
        m_renderTarget->CreateSolidColorBrush(tipPal.primaryText, textBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            tipDark ? D2D1::ColorF(0x373B46) : D2D1::ColorF(0xFFFFFF),
            kbdBgBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            tipDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.18f)
                    : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.12f),
            kbdBorderBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(tipPal.primaryText, kbdTextBrush.GetAddressOf());

        float curLeft = tipRect.left + padX;
        if (m_infoTextFormat && textBrush) {
            TextFormatScope scopeLabel(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawText(labelPart.c_str(), static_cast<UINT32>(labelPart.size()),
                m_infoTextFormat.Get(),
                D2D1::RectF(curLeft, tipRect.top, curLeft + labelW + 2.0f * scale, tipRect.bottom),
                textBrush.Get());
        }

        if (!kbdPart.empty() && kbdBgBrush && kbdBorderBrush && kbdTextBrush && m_infoTextFormat) {
            float kx = curLeft + labelW + kbdGap;
            float kh = 18.0f * scale;
            float ky = tipRect.top + (th - kh) * 0.5f;
            auto kbdRect = D2D1::RectF(kx, ky, kx + kbdW, ky + kh);
            auto kbdRound = D2D1::RoundedRect(kbdRect, 4.5f * scale, 4.5f * scale);
            m_renderTarget->FillRoundedRectangle(kbdRound, kbdBgBrush.Get());
            m_renderTarget->DrawRoundedRectangle(kbdRound, kbdBorderBrush.Get(), 0.9f * scale);
            TextFormatScope scopeKbd(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawText(kbdPart.c_str(), static_cast<UINT32>(kbdPart.size()),
                m_infoTextFormat.Get(),
                kbdRect,
                kbdTextBrush.Get());
        }
    };

    auto showTooltip = [&](const std::vector<ToolbarButton>& btnList, bool isVerticalSideBar = false) -> bool {
        for (const auto& button : btnList) {
            if (state.currentCursor.x < button.rect.left || state.currentCursor.x > button.rect.right ||
                state.currentCursor.y < button.rect.top  || state.currentCursor.y > button.rect.bottom) {
                continue;
            }
            std::wstring tip = tooltipForButton(button, state.toolbarLayoutChinese, &state.options);
            if (tip.empty()) continue;
            renderTooltipBubble(button.rect, tip, isVerticalSideBar,
                                state.secondaryToolbarRect, state.primaryToolbarRect, &button);
            return true;
        }
        return false;
    };

    // 编辑文字期间移至工具栏同样实时弹出提示（仅按住鼠标拖拽、拖选文字或拖移工具栏时抑制，绝不干扰打字心流）
    const bool suppressTooltipForDrag =
        isActiveDragInteraction || state.isSelectingText || state.isDraggingToolbar;
    if (!suppressTooltipForDrag) {
        if (state.openSubmenu == SubmenuType::ArrowStyle || state.openSubmenu == SubmenuType::LineStyle) {
            // 展开箭头/线型子菜单时，悬停选项在菜单侧向轻盈弹出操作指引（如渐隐弧箭、丝带曲线、波浪线用法）
            for (const auto& sbtn : state.submenuButtons) {
                if (state.currentCursor.x >= sbtn.rect.left && state.currentCursor.x <= sbtn.rect.right &&
                    state.currentCursor.y >= sbtn.rect.top  && state.currentCursor.y <= sbtn.rect.bottom) {
                    const std::wstring subTip = tooltipForButton(sbtn, state.toolbarLayoutChinese, &state.options);
                    if (!subTip.empty()) {
                        D2D1_RECT_F sideAnchor = sbtn.rect;
                        sideAnchor.left = state.openSubmenuRect.left;
                        sideAnchor.right = state.openSubmenuRect.right;
                        renderTooltipBubble(sideAnchor, subTip, true, state.openSubmenuRect, state.secondaryToolbarRect);
                    }
                    break;
                }
            }
        } else if (state.stylePopover.type != StylePopoverType::None) {
            // 展开属性微面板时，仅对调色盘自定义色格在面板安全侧向轻盈提示「选择自定义颜色」，严格零重叠
            for (const auto& pit : state.stylePopover.hitItems) {
                if (pit.kind != StylePopoverHitKind::CustomColor) continue;
                if (state.currentCursor.x >= pit.rect.left && state.currentCursor.x <= pit.rect.right &&
                    state.currentCursor.y >= pit.rect.top  && state.currentCursor.y <= pit.rect.bottom) {
                    const std::wstring customTip = tools3000::core::trWCstrFor(
                        state.toolbarLayoutChinese, L"选择自定义颜色", L"Choose Custom Color");
                    D2D1_RECT_F sideAnchor = pit.rect;
                    sideAnchor.left = state.stylePopover.popupRect.left;
                    sideAnchor.right = state.stylePopover.popupRect.right;
                    renderTooltipBubble(sideAnchor, customTip, true, state.stylePopover.popupRect, state.secondaryToolbarRect);
                    break;
                }
            }
        } else if (!hasAnyCapturePopupOpen(state)) {
            if (!showTooltip(state.toolbarButtons, false)) {
                if (!showTooltip(state.secondaryToolbarButtons, false)) {
                    if (!showTooltip(state.selectionSideButtons, !state.selectionSideIsHorizontal)) {
                        const auto& gr = state.toolbarGripRect;
                        if (gr.right > gr.left &&
                            state.currentCursor.x >= gr.left && state.currentCursor.x <= gr.right &&
                            state.currentCursor.y >= gr.top  && state.currentCursor.y <= gr.bottom) {
                            const std::wstring gripTip = tools3000::core::trWCstrFor(
                                state.toolbarLayoutChinese,
                                L"拖拽移动工具栏 · 双击恢复自动跟随",
                                L"Drag to move toolbar · Double-click to reset");
                            renderTooltipBubble(gr, gripTip, false, state.secondaryToolbarRect, state.primaryToolbarRect);
                        }
                    }
                }
            }
        }
    }

    if (pushedGhostLayer) {
        m_renderTarget->PopLayer();
    }
}

static D2D1_RECT_F resolveSecondaryPopupRect(const CaptureState& state,
                                             ToolbarCommand triggerCmd,
                                             float popupW,
                                             float popupH,
                                             D2D1_SIZE_F surfaceSize,
                                             float scale) {
    const float margin = 8.0f * scale;
    const float gapY = 6.0f * scale;

    D2D1_RECT_F anchorRect{};
    bool foundAnchor = false;
    for (const auto& btn : state.secondaryToolbarButtons) {
        if (btn.command == triggerCmd && btn.rect.right > btn.rect.left) {
            anchorRect = btn.rect;
            foundAnchor = true;
            break;
        }
    }
    if (!foundAnchor) {
        for (const auto& btn : state.toolbarButtons) {
            if (btn.command == triggerCmd && btn.rect.right > btn.rect.left) {
                anchorRect = btn.rect;
                foundAnchor = true;
                break;
            }
        }
    }

    const bool hasSecondary = (state.secondaryToolbarRect.right > state.secondaryToolbarRect.left &&
                               state.secondaryToolbarRect.bottom > state.secondaryToolbarRect.top);
    const bool hasPrimary = (state.primaryToolbarRect.right > state.primaryToolbarRect.left &&
                             state.primaryToolbarRect.bottom > state.primaryToolbarRect.top);
    const D2D1_RECT_F baseBarRect = hasSecondary ? state.secondaryToolbarRect : state.primaryToolbarRect;
    const D2D1_RECT_F refRect = foundAnchor ? anchorRect : baseBarRect;
    const D2D1_RECT_F vp = resolveCaptureViewportBounds(state, refRect, surfaceSize);
    const float minPopupX = vp.left + margin;
    const float minPopupY = vp.top + margin;

    const float rawX = foundAnchor ? anchorRect.left : (baseBarRect.left + margin);
    const float maxPopupX = (std::max)(minPopupX, vp.right - popupW - margin);
    const float popupX = std::clamp(rawX, minPopupX, maxPopupX);

    float bottomAnchor = baseBarRect.bottom;
    float topAnchor = baseBarRect.top;
    bool secondaryAbovePrimary = false;
    if (hasPrimary && hasSecondary) {
        const bool stacksAdjacent =
            std::abs(state.primaryToolbarRect.bottom - state.secondaryToolbarRect.top) <= 22.0f * scale ||
            std::abs(state.secondaryToolbarRect.bottom - state.primaryToolbarRect.top) <= 22.0f * scale;
        if (stacksAdjacent) {
            bottomAnchor = (std::max)(state.primaryToolbarRect.bottom, state.secondaryToolbarRect.bottom);
            topAnchor = (std::min)(state.primaryToolbarRect.top, state.secondaryToolbarRect.top);
            secondaryAbovePrimary = (state.secondaryToolbarRect.bottom <= state.primaryToolbarRect.top + 4.0f * scale);
        }
    }

    float popupY = 0.0f;
    if (secondaryAbovePrimary) {
        popupY = topAnchor - popupH - gapY;
        if (popupY < minPopupY) {
            popupY = bottomAnchor + gapY;
        }
    } else {
        popupY = bottomAnchor + gapY;
        if (popupY + popupH > vp.bottom - margin) {
            popupY = topAnchor - popupH - gapY;
        }
    }
    popupY = std::clamp(popupY, minPopupY, (std::max)(minPopupY, vp.bottom - popupH - margin));

    return D2D1::RectF(popupX, popupY, popupX + popupW, popupY + popupH);
}

void CaptureRenderer::drawSubmenu(CaptureState& state) {
    if (state.openSubmenu == SubmenuType::None || !m_renderTarget) return;

    const float scale = resolveToolbarUiRenderScale(state);
    const auto pal = FloatingGlassBar::resolveThemePalette();
    
    // 线条样式下拉菜单 (实线、长虚线、点虚线、点划线)
    if (state.openSubmenu == SubmenuType::LineStyle) {
        float menuW = 152.0f * scale;
        float itemH = 32.0f * scale;
        float itemGap = 4.0f * scale;
        float padX = 8.0f * scale;
        float padY = 8.0f * scale;

        struct StyleItem { LineStyle style; std::wstring label; };
        std::vector<StyleItem> items = {
            { LineStyle::Solid, state.toolbarLayoutChinese ? L"实线" : L"Solid" },
            { LineStyle::Dashed, state.toolbarLayoutChinese ? L"长虚线" : L"Dashed" },
            { LineStyle::Dotted, state.toolbarLayoutChinese ? L"点虚线" : L"Dotted" },
            { LineStyle::DashDot, state.toolbarLayoutChinese ? L"点划线" : L"DashDot" },
            { LineStyle::Wavy, state.toolbarLayoutChinese ? L"波浪线" : L"Wavy" },
        };

        float menuH = items.size() * itemH + (items.size() - 1) * itemGap + 2.0f * padY;

        auto sz = logicalCanvasSize();
        auto menuRect = resolveSecondaryPopupRect(
            state, ToolbarCommand::ToggleLineStyleDropdown, menuW, menuH, sz, scale);
        float menuX = menuRect.left;
        float menuY = menuRect.top;
        state.openSubmenuRect = menuRect;
        state.submenuButtons.clear();

        drawGlassPanel(menuRect, 9.0f * scale, false);

        ComPtr<ID2D1SolidColorBrush> itemHoverBg, itemActiveBg, textBrush, lineBrush, activeLineBrush;
        m_renderTarget->CreateSolidColorBrush(pal.hoverBg, itemHoverBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, itemActiveBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.secondaryText, textBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.secondaryText, lineBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accentText, activeLineBrush.GetAddressOf());

        for (size_t i = 0; i < items.size(); ++i) {
            float iy = menuY + padY + i * (itemH + itemGap);
            auto itemRect = D2D1::RectF(menuX + padX, iy, menuX + menuW - padX, iy + itemH);

            ToolbarButton sbtn;
            sbtn.command = ToolbarCommand::SelectLineStyle;
            sbtn.lineStyleParam = items[i].style;
            sbtn.rect = itemRect;
            state.submenuButtons.push_back(sbtn);

            bool isSelected = (state.currentLineStyle == items[i].style);
            bool isHovered = (state.currentCursor.x >= itemRect.left && state.currentCursor.x <= itemRect.right &&
                              state.currentCursor.y >= itemRect.top  && state.currentCursor.y <= itemRect.bottom);

            if (isSelected) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(itemRect, 5.5f * scale, 5.5f * scale), itemActiveBg.Get());
            } else if (isHovered) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(itemRect, 5.5f * scale, 5.5f * scale), itemHoverBg.Get());
            }

            // 绘制线条样式矢量线段
            auto iconId = (items[i].style == LineStyle::Dashed) ? CaptureIconId::PropDashedLine
                        : (items[i].style == LineStyle::Dotted) ? CaptureIconId::PropDottedLine
                        : (items[i].style == LineStyle::DashDot) ? CaptureIconId::PropDashDotLine
                        : (items[i].style == LineStyle::Wavy) ? CaptureIconId::PropWavyLine
                        : CaptureIconId::PropSolidLine;
            auto lineRect = D2D1::RectF(itemRect.left + 6.0f * scale, itemRect.top, itemRect.left + 48.0f * scale, itemRect.bottom);
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, lineRect,
                                           isSelected ? activeLineBrush.Get() : lineBrush.Get(), scale);

            // 绘制文字说明
            if (m_infoTextFormat && textBrush) {
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(items[i].label.c_str(), static_cast<UINT32>(items[i].label.size()),
                    m_infoTextFormat.Get(),
                    D2D1::RectF(itemRect.left + 54.0f * scale, iy, itemRect.right - 20.0f * scale, iy + itemH),
                    isSelected ? activeLineBrush.Get() : textBrush.Get());
            }

            // 选中项右侧微对勾 ✓
            if (isSelected) {
                float rcx = itemRect.right - 14.0f * scale;
                float rcy = iy + itemH * 0.5f;
                D2D1_POINT_2F p1{rcx - 3.5f * scale, rcy};
                D2D1_POINT_2F p2{rcx - 1.0f * scale, rcy + 2.8f * scale};
                D2D1_POINT_2F p3{rcx + 3.8f * scale, rcy - 3.2f * scale};
                m_renderTarget->DrawLine(p1, p2, activeLineBrush.Get(), 1.5f * scale);
                m_renderTarget->DrawLine(p2, p3, activeLineBrush.Get(), 1.5f * scale);
            }
        }
    }
    // 箭头样式下拉菜单 (标准箭头、细线箭头、燕尾箭头、双向箭头、渐隐弧箭、丝带曲线、空心锥形、实心锥形)
    else if (state.openSubmenu == SubmenuType::ArrowStyle) {
        float menuW = 156.0f * scale;
        float itemH = 31.0f * scale;
        float itemGap = 3.5f * scale;
        float padX = 8.0f * scale;
        float padY = 8.0f * scale;

        struct ArrowItem { ArrowStyle style; std::wstring label; };
        const bool zh = state.toolbarLayoutChinese;
        std::vector<ArrowItem> items = {
            { ArrowStyle::Standard,      tools3000::core::trWCstrFor(zh, L"标准箭头", L"Standard") },
            { ArrowStyle::Thin,          tools3000::core::trWCstrFor(zh, L"细线箭头", L"Thin") },
            { ArrowStyle::Tech,          tools3000::core::trWCstrFor(zh, L"燕尾箭头", L"Stealth") },
            { ArrowStyle::DoubleEnded,   tools3000::core::trWCstrFor(zh, L"双向箭头", L"Double") },
            { ArrowStyle::SweepFade,     tools3000::core::trWCstrFor(zh, L"渐隐弧箭", L"Sweep Fade") },
            { ArrowStyle::CubicRibbon,   tools3000::core::trWCstrFor(zh, L"丝带曲线", L"S-Curve Ribbon") },
            { ArrowStyle::HollowTapered, tools3000::core::trWCstrFor(zh, L"空心锥形", L"Hollow Tapered") },
            { ArrowStyle::SolidTapered,  tools3000::core::trWCstrFor(zh, L"实心锥形", L"Solid Tapered") },
        };

        float menuH = items.size() * itemH + (items.size() - 1) * itemGap + 2.0f * padY;

        auto sz = logicalCanvasSize();
        auto menuRect = resolveSecondaryPopupRect(
            state, ToolbarCommand::ToggleArrowStyleDropdown, menuW, menuH, sz, scale);
        float menuX = menuRect.left;
        float menuY = menuRect.top;
        state.openSubmenuRect = menuRect;
        state.submenuButtons.clear();

        drawGlassPanel(menuRect, 11.5f * scale, false);

        ComPtr<ID2D1SolidColorBrush> itemHoverBg, itemActiveBg, textBrush, lineBrush, activeLineBrush;
        m_renderTarget->CreateSolidColorBrush(pal.hoverBg, itemHoverBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, itemActiveBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.secondaryText, textBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.secondaryText, lineBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accentText, activeLineBrush.GetAddressOf());

        for (size_t i = 0; i < items.size(); ++i) {
            float iy = menuY + padY + i * (itemH + itemGap);
            auto itemRect = D2D1::RectF(menuX + padX, iy, menuX + menuW - padX, iy + itemH);

            ToolbarButton sbtn;
            sbtn.command = ToolbarCommand::SelectArrowStyle;
            sbtn.arrowStyleParam = items[i].style;
            sbtn.rect = itemRect;
            state.submenuButtons.push_back(sbtn);

            bool isSelected = (state.currentArrowStyle == items[i].style);
            bool isHovered = (state.currentCursor.x >= itemRect.left && state.currentCursor.x <= itemRect.right &&
                              state.currentCursor.y >= itemRect.top  && state.currentCursor.y <= itemRect.bottom);

            if (isSelected) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(itemRect, 6.5f * scale, 6.5f * scale), itemActiveBg.Get());
            } else if (isHovered) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(itemRect, 6.5f * scale, 6.5f * scale), itemHoverBg.Get());
            }

            auto arrowIconId = (items[i].style == ArrowStyle::DoubleEnded) ? CaptureIconId::ToolArrowDouble
                             : (items[i].style == ArrowStyle::Thin) ? CaptureIconId::ToolArrowThin
                             : (items[i].style == ArrowStyle::Tech) ? CaptureIconId::ToolArrowWing
                             : (items[i].style == ArrowStyle::SweepFade) ? CaptureIconId::ToolArrowSweepFade
                             : (items[i].style == ArrowStyle::CubicRibbon) ? CaptureIconId::ToolArrowCubicRibbon
                             : (items[i].style == ArrowStyle::HollowTapered) ? CaptureIconId::ToolArrowHollowTapered
                             : (items[i].style == ArrowStyle::SolidTapered) ? CaptureIconId::ToolArrowSolidTapered
                             : CaptureIconId::ToolArrowStandard;
            auto arrowRect = D2D1::RectF(itemRect.left + 6.0f * scale, itemRect.top, itemRect.left + 42.0f * scale, itemRect.bottom);
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), arrowIconId, arrowRect,
                                           isSelected ? activeLineBrush.Get() : lineBrush.Get(), scale);

            if (m_infoTextFormat && textBrush) {
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(items[i].label.c_str(), static_cast<UINT32>(items[i].label.size()),
                    m_infoTextFormat.Get(),
                    D2D1::RectF(itemRect.left + 48.0f * scale, iy, itemRect.right - 20.0f * scale, iy + itemH),
                    isSelected ? activeLineBrush.Get() : textBrush.Get());
            }

            // 选中项右侧微对勾
            if (isSelected) {
                float rcx = itemRect.right - 14.0f * scale;
                float rcy = iy + itemH * 0.5f;
                D2D1_POINT_2F p1{rcx - 3.5f * scale, rcy};
                D2D1_POINT_2F p2{rcx - 1.0f * scale, rcy + 2.8f * scale};
                D2D1_POINT_2F p3{rcx + 3.8f * scale, rcy - 3.2f * scale};
                m_renderTarget->DrawLine(p1, p2, activeLineBrush.Get(), 1.5f * scale);
                m_renderTarget->DrawLine(p2, p3, activeLineBrush.Get(), 1.5f * scale);
            }
        }
    }
    // 起点 / 终点 10 种端点样式下拉菜单 (PixPin 标杆：起点图标朝左，终点图标朝右)
    else if (state.openSubmenu == SubmenuType::StartCapStyle ||
             state.openSubmenu == SubmenuType::EndCapStyle) {
        const bool isStartMenu = (state.openSubmenu == SubmenuType::StartCapStyle);
        float menuW = 158.0f * scale;
        float itemH = 29.0f * scale;
        float itemGap = 3.0f * scale;
        float padX = 8.0f * scale;
        float padY = 7.0f * scale;

        struct CapItem { LineCapStyle style; std::wstring label; };
        const bool zh = state.toolbarLayoutChinese;
        std::vector<CapItem> items = {
            { LineCapStyle::None,           tools3000::core::trWCstrFor(zh, L"无端点", L"None") },
            { LineCapStyle::OpenArrow,      tools3000::core::trWCstrFor(zh, L"细线箭头", L"Open Arrow") },
            { LineCapStyle::SolidTriangle,  tools3000::core::trWCstrFor(zh, L"实心三角", L"Solid Triangle") },
            { LineCapStyle::HollowTriangle, tools3000::core::trWCstrFor(zh, L"空心三角", L"Hollow Triangle") },
            { LineCapStyle::StealthArrow,   tools3000::core::trWCstrFor(zh, L"燕尾箭头", L"Stealth Arrow") },
            { LineCapStyle::SolidCircle,    tools3000::core::trWCstrFor(zh, L"实心圆点", L"Solid Circle") },
            { LineCapStyle::HollowCircle,   tools3000::core::trWCstrFor(zh, L"空心圆环", L"Hollow Circle") },
            { LineCapStyle::SolidDiamond,   tools3000::core::trWCstrFor(zh, L"实心菱形", L"Solid Diamond") },
            { LineCapStyle::HollowDiamond,  tools3000::core::trWCstrFor(zh, L"空心菱形", L"Hollow Diamond") },
            { LineCapStyle::BarStop,        tools3000::core::trWCstrFor(zh, L"截止竖线", L"Bar Stop") },
        };

        float menuH = items.size() * itemH + (items.size() - 1) * itemGap + 2.0f * padY;

        auto sz = logicalCanvasSize();
        auto menuRect = resolveSecondaryPopupRect(
            state,
            isStartMenu ? ToolbarCommand::ToggleStartCapDropdown : ToolbarCommand::ToggleEndCapDropdown,
            menuW, menuH, sz, scale);
        float menuX = menuRect.left;
        float menuY = menuRect.top;
        state.openSubmenuRect = menuRect;
        state.submenuButtons.clear();

        drawGlassPanel(menuRect, 9.0f * scale, false);

        ComPtr<ID2D1SolidColorBrush> itemHoverBg, itemActiveBg, textBrush, lineBrush, activeLineBrush;
        m_renderTarget->CreateSolidColorBrush(pal.hoverBg, itemHoverBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, itemActiveBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.secondaryText, textBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.secondaryText, lineBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accentText, activeLineBrush.GetAddressOf());

        const LineCapStyle currentCap = isStartMenu ? state.currentStartCap : state.currentEndCap;

        for (size_t i = 0; i < items.size(); ++i) {
            float iy = menuY + padY + i * (itemH + itemGap);
            auto itemRect = D2D1::RectF(menuX + padX, iy, menuX + menuW - padX, iy + itemH);

            ToolbarButton sbtn;
            sbtn.command = isStartMenu ? ToolbarCommand::SelectStartCap : ToolbarCommand::SelectEndCap;
            sbtn.intParam = static_cast<int>(items[i].style);
            sbtn.rect = itemRect;
            state.submenuButtons.push_back(sbtn);

            bool isSelected = (currentCap == items[i].style);
            bool isHovered = (state.currentCursor.x >= itemRect.left && state.currentCursor.x <= itemRect.right &&
                              state.currentCursor.y >= itemRect.top  && state.currentCursor.y <= itemRect.bottom);

            if (isSelected) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(itemRect, 5.5f * scale, 5.5f * scale), itemActiveBg.Get());
            } else if (isHovered) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(itemRect, 5.5f * scale, 5.5f * scale), itemHoverBg.Get());
            }

            // 绘制端点预览图标 (起点朝左，终点朝右)
            ToolbarButton previewBtn{};
            previewBtn.command = isStartMenu ? ToolbarCommand::ToggleStartCapDropdown : ToolbarCommand::ToggleEndCapDropdown;
            previewBtn.intParam = static_cast<int>(items[i].style);
            auto capPreviewRect = D2D1::RectF(itemRect.left + 6.0f * scale, itemRect.top, itemRect.left + 44.0f * scale, itemRect.bottom);
            drawVectorButtonIcon(previewBtn, capPreviewRect, isSelected ? activeLineBrush.Get() : lineBrush.Get(), scale);

            if (m_infoTextFormat && textBrush) {
                TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawText(items[i].label.c_str(), static_cast<UINT32>(items[i].label.size()),
                    m_infoTextFormat.Get(),
                    D2D1::RectF(itemRect.left + 50.0f * scale, iy, itemRect.right - 20.0f * scale, iy + itemH),
                    isSelected ? activeLineBrush.Get() : textBrush.Get());
            }

            if (isSelected) {
                float rcx = itemRect.right - 14.0f * scale;
                float rcy = iy + itemH * 0.5f;
                D2D1_POINT_2F p1{rcx - 3.5f * scale, rcy};
                D2D1_POINT_2F p2{rcx - 1.0f * scale, rcy + 2.8f * scale};
                D2D1_POINT_2F p3{rcx + 3.8f * scale, rcy - 3.2f * scale};
                m_renderTarget->DrawLine(p1, p2, activeLineBrush.Get(), 1.5f * scale);
                m_renderTarget->DrawLine(p2, p3, activeLineBrush.Get(), 1.5f * scale);
            }
        }
    }
}

void CaptureRenderer::drawSliderPopup(CaptureState& state) {
    if (state.sliderPopup.type == SliderPopupType::None || !m_renderTarget) return;

    const float scale = resolveToolbarUiRenderScale(state);

    std::wstring title = (state.sliderPopup.type == SliderPopupType::SelectionCornerRadius)
        ? (state.beautyShell.enabled
            ? (state.toolbarLayoutChinese ? L"外壳圆角半径" : L"Shell Radius")
            : (state.toolbarLayoutChinese ? L"选区圆角半径" : L"Selection Radius"))
        : (state.sliderPopup.type == SliderPopupType::CornerRadius)
        ? (state.toolbarLayoutChinese ? L"标注圆角" : L"Corner Radius")
        : (state.sliderPopup.type == SliderPopupType::SpotlightDim)
        ? (state.toolbarLayoutChinese ? L"聚光灯暗化" : L"Spotlight Dim")
        : (state.sliderPopup.type == SliderPopupType::TextFontSize)
        ? (state.toolbarLayoutChinese ? L"文本字号" : L"Font Size")
        : (state.sliderPopup.type == SliderPopupType::OutlineWidth)
        ? (state.toolbarLayoutChinese ? L"边框粗细" : L"Border Width")
        : (state.sliderPopup.type == SliderPopupType::MosaicBlockSize)
        ? ((state.currentTool == MarkupTool::Blur || state.currentMosaicType == 1)
            ? (state.toolbarLayoutChinese ? L"模糊强度" : L"Blur Strength")
            : (state.toolbarLayoutChinese ? L"马赛克粒度" : L"Mosaic Size"))
        : (state.currentTool == MarkupTool::Inpaint)
        ? (state.toolbarLayoutChinese ? L"涂抹笔刷" : L"Brush Size")
        : (state.currentTool == MarkupTool::Number)
        ? (state.toolbarLayoutChinese ? L"序号尺寸" : L"Badge Size")
        : (state.currentTool == MarkupTool::Magnifier)
        ? (state.toolbarLayoutChinese ? L"镜框粗细" : L"Rim Width")
        : (state.toolbarLayoutChinese ? L"线条粗细" : L"Stroke Width");

    int curVal = (state.sliderPopup.type == SliderPopupType::SelectionCornerRadius)
        ? static_cast<int>(std::round(state.effectiveCornerRadius()))
        : (state.sliderPopup.type == SliderPopupType::CornerRadius)
        ? static_cast<int>(std::round(
              (state.activeElement &&
               (state.activeElement->tool == MarkupTool::Rectangle ||
                state.activeElement->tool == MarkupTool::Spotlight))
                  ? state.activeElement->cornerRadius
                  : state.currentElementCornerRadius))
        : (state.sliderPopup.type == SliderPopupType::SpotlightDim)
        ? std::clamp(static_cast<int>(std::round(state.currentSpotlightDimAlpha * 100.0f)), 15, 85)
        : (state.sliderPopup.type == SliderPopupType::TextFontSize)
        ? static_cast<int>(std::round(
              (state.activeElement && state.activeElement->tool == MarkupTool::Text)
                  ? resolveLogicalFontSizeFromPhysical(
                        state.activeElement->fontSize,
                        state.activeElement->dpiScale > 0.0f ? state.activeElement->dpiScale : state.dpiScale)
                  : static_cast<float>(tools3000::core::ConfigManager::instance().get<double>(
                        "/capture/markup/text/fontSize", static_cast<double>(kDefaultTextLogicalFontSize)))))
        : (state.sliderPopup.type == SliderPopupType::OutlineWidth)
        ? ((state.activeElement && state.activeElement->hasCustomOutline)
               ? std::clamp(static_cast<int>(std::round(state.activeElement->outlineThickness)), 0, 12)
               : (state.currentTool == MarkupTool::Arrow
                      ? std::clamp(state.currentArrowOutlineWidth, 0, 12)
                      : ((state.currentTool == MarkupTool::Rectangle || state.currentTool == MarkupTool::Ellipse)
                             ? std::clamp(state.currentShapeBorderWidth, 0, 12)
                             : std::clamp(state.currentOutlineWidth, 0, 12))))
        : state.currentStrokeWidth;

    state.sliderPopup.currentValue = curVal;
    int minV = (state.sliderPopup.type == SliderPopupType::SpotlightDim) ? 15 :
               (state.sliderPopup.type == SliderPopupType::TextFontSize) ? 10 :
               (state.sliderPopup.type == SliderPopupType::SelectionCornerRadius ||
                state.sliderPopup.type == SliderPopupType::CornerRadius ||
                state.sliderPopup.type == SliderPopupType::OutlineWidth) ? 0 : 1;
    int maxV = (state.sliderPopup.type == SliderPopupType::SpotlightDim) ? 85 :
               (state.sliderPopup.type == SliderPopupType::TextFontSize) ? 72 :
               (state.sliderPopup.type == SliderPopupType::SelectionCornerRadius) ? 80 :
               (state.sliderPopup.type == SliderPopupType::CornerRadius) ? 40 :
               (state.sliderPopup.type == SliderPopupType::OutlineWidth) ? 12 :
               (state.sliderPopup.type == SliderPopupType::MosaicBlockSize) ? 32 : 28;
    state.sliderPopup.minValue = minV;
    state.sliderPopup.maxValue = maxV;
    state.sliderPopup.presetButtons.clear();

    const std::wstring valStr = (state.sliderPopup.type == SliderPopupType::SpotlightDim)
        ? std::format(L"{}%", curVal)
        : std::format(L"{} px", curVal);
    const std::wstring wheelHint = state.toolbarLayoutChinese ? L"也可以用滚轮调整" : L"Scroll wheel also adjusts";
    const float titleW = measureText(title, m_infoTextFormat.Get(), 800.0f * scale, 64.0f * scale).width;
    const float valTextW = measureText(valStr, m_infoTextFormat.Get(), 400.0f * scale, 64.0f * scale).width;
    const float hintW = measureText(wheelHint, m_infoTextFormat.Get(), 800.0f * scale, 64.0f * scale).width;
    const float badgeW = (std::max)(44.0f * scale, valTextW + 14.0f * scale);
    const float popW = std::max({204.0f * scale, titleW + badgeW + 52.0f * scale, hintW + 28.0f * scale});
    const float popH = 72.0f * scale;

    auto sz = logicalCanvasSize();
    const float margin = 8.0f * scale;
    D2D1_RECT_F popRect{};
    if (state.sliderPopup.type == SliderPopupType::SelectionCornerRadius) {
        const D2D1_RECT_F vp = resolveCaptureViewportBounds(state, state.selectionSideRect, sz);
        const float minPopX = vp.left + margin;
        const float minPopY = vp.top + margin;
        const float maxPopX = (std::max)(minPopX, vp.right - popW - margin);
        const float maxPopY = (std::max)(minPopY, vp.bottom - popH - margin);
        float popX = 0.0f;
        float popY = 0.0f;
        if (state.selectionSideIsHorizontal) {
            popX = std::clamp(state.selectionSideRect.left, minPopX, maxPopX);
            if (state.selectionSideRect.top - margin - popH >= minPopY) {
                popY = state.selectionSideRect.top - margin - popH;
            } else {
                popY = std::clamp(state.selectionSideRect.bottom + margin, minPopY, maxPopY);
            }
        } else {
            if (state.selectionSideRect.left >= state.toolbarLayoutSelection.right &&
                state.selectionSideRect.right + margin + popW <= vp.right - margin) {
                popX = state.selectionSideRect.right + margin;
            } else {
                popX = state.selectionSideRect.left - popW - margin;
            }
            popX = std::clamp(popX, minPopX, maxPopX);
            popY = std::clamp(state.selectionSideRect.top - 10.0f * scale, minPopY, maxPopY);
        }
        popRect = D2D1::RectF(popX, popY, popX + popW, popY + popH);
    } else {
        const ToolbarCommand triggerCmd = (state.sliderPopup.type == SliderPopupType::CornerRadius)
            ? ToolbarCommand::CycleElementCornerRadius
            : (state.sliderPopup.type == SliderPopupType::SpotlightDim)
                ? ToolbarCommand::CycleSpotlightDim
                : (state.sliderPopup.type == SliderPopupType::OutlineWidth)
                    ? ToolbarCommand::ToggleTextOutline
                    : ToolbarCommand::CycleStrokeWidth;
        popRect = resolveSecondaryPopupRect(state, triggerCmd, popW, popH, sz, scale);
    }

    const float popX = popRect.left;
    const float popY = popRect.top;
    state.sliderPopup.popupRect = popRect;

    // 1. 动态主题微晶浮岛（12px 柔润圆角，对齐主工具栏家族视觉）
    const auto pal = FloatingGlassBar::resolveThemePalette();
    drawGlassPanel(popRect, 12.0f * scale, false);

    ComPtr<ID2D1SolidColorBrush> titleBrush, sliderIconBrush, badgeBg, badgeText, trackBg, trackFill, thumbBg, thumbBorder, thumbGlow, hintBrush;
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, titleBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.iconDefault, sliderIconBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, badgeBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, badgeText.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)
                   : D2D1::ColorF(226.0f / 255.0f, 232.0f / 255.0f, 240.0f / 255.0f, 0.98f),
        trackBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accent, trackFill.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), thumbBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accent, thumbBorder.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, thumbGlow.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.secondaryText, hintBrush.GetAddressOf());

    // 1. 顶部前置矢量微图标、标题与实时无级数值徽章（图标左边缘与下方滑轨严格垂直对齐）
    float topY = popY + 8.0f * scale;
    float badgeH = 19.0f * scale;
    auto valBadgeRect = D2D1::RectF(popX + popW - badgeW - 12.0f * scale, topY, popX + popW - 12.0f * scale, topY + badgeH);
    if (titleBrush) {
        const CaptureIconId popupIcon =
            (state.sliderPopup.type == SliderPopupType::SelectionCornerRadius ||
             state.sliderPopup.type == SliderPopupType::CornerRadius)
                ? CaptureIconId::PropCornerRadius
                : (state.sliderPopup.type == SliderPopupType::SpotlightDim)
                    ? CaptureIconId::ToolSpotlight
                    : (state.sliderPopup.type == SliderPopupType::TextFontSize)
                        ? CaptureIconId::PropFontSize
                        : CaptureIconId::PropStrokeWidth;
        const float iconBoxSz = 23.0f * scale;
        const float iconCx = popX + 16.8f * scale;
        const float iconCy = topY + badgeH * 0.5f;
        const D2D1_RECT_F popupIconBox = D2D1::RectF(
            iconCx - iconBoxSz * 0.5f, iconCy - iconBoxSz * 0.5f,
            iconCx + iconBoxSz * 0.5f, iconCy + iconBoxSz * 0.5f);
        CaptureVectorIcons::renderIcon(
            m_renderTarget.Get(), m_d2dFactory.Get(), popupIcon, popupIconBox,
            sliderIconBrush ? sliderIconBrush.Get() : titleBrush.Get(), scale);
    }
    if (m_infoTextFormat && titleBrush) {
        const float titleLeft = popX + 27.0f * scale;
        const D2D1_RECT_F titleRect = D2D1::RectF(
            titleLeft, topY, (std::max)(titleLeft, valBadgeRect.left - 8.0f * scale), topY + badgeH);
        TextFormatScope scope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawText(title.c_str(), static_cast<UINT32>(title.size()), m_infoTextFormat.Get(),
            titleRect, titleBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    if (badgeBg) m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(valBadgeRect, 4.0f * scale, 4.0f * scale), badgeBg.Get());
    if (m_infoTextFormat && badgeText) {
        TextFormatScope scopeBadge(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawText(valStr.c_str(), static_cast<UINT32>(valStr.size()), m_infoTextFormat.Get(),
            valBadgeRect,
            badgeText.Get());
    }

    // 2. 中部无级滑动轨道与发光游标
    float trackX = popX + 12.0f * scale;
    float trackY = topY + 25.0f * scale;
    float trackW = popW - 24.0f * scale;
    float trackH = 5.0f * scale;
    auto trackRect = D2D1::RectF(trackX, trackY, trackX + trackW, trackY + trackH);
    state.sliderPopup.trackRect = trackRect;

    if (trackBg) m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(trackRect, 2.5f * scale, 2.5f * scale), trackBg.Get());

    float pct = (maxV > minV) ? std::clamp(static_cast<float>(curVal - minV) / static_cast<float>(maxV - minV), 0.0f, 1.0f) : 0.0f;
    float thumbX = trackX + pct * trackW;
    float thumbY = trackY + trackH * 0.5f;

    auto fillRect = D2D1::RectF(trackX, trackY, thumbX, trackY + trackH);
    if (trackFill && thumbX > trackX) {
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(fillRect, 2.5f * scale, 2.5f * scale), trackFill.Get());
    }

    float thumbR = (state.sliderPopup.isDragging ? 7.2f : 6.0f) * scale;
    auto thumbEllipse = D2D1::Ellipse(D2D1::Point2F(thumbX, thumbY), thumbR, thumbR);
    state.sliderPopup.thumbRect = D2D1::RectF(thumbX - thumbR - 2.0f * scale, thumbY - thumbR - 2.0f * scale, thumbX + thumbR + 2.0f * scale, thumbY + thumbR + 2.0f * scale);

    if (thumbGlow) m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(thumbX, thumbY), thumbR + 3.0f * scale, thumbR + 3.0f * scale), thumbGlow.Get());
    if (thumbBg) m_renderTarget->FillEllipse(thumbEllipse, thumbBg.Get());
    if (thumbBorder) m_renderTarget->DrawEllipse(thumbEllipse, thumbBorder.Get(), 1.5f * scale);

    // 3. 底部温和滚轮微调引导（替代刻板固定档位按钮行）
    if (m_infoTextFormat && hintBrush) {
        const float hintTop = trackY + 11.0f * scale;
        const D2D1_RECT_F hintRect = D2D1::RectF(popX + 12.0f * scale, hintTop, popX + popW - 12.0f * scale, popY + popH - 5.0f * scale);
        TextFormatScope hScope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawText(wheelHint.c_str(), static_cast<UINT32>(wheelHint.size()), m_infoTextFormat.Get(),
            hintRect, hintBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
}

} // namespace tools3000::capture
