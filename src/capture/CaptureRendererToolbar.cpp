// ─────────────────────────────────────────────────────────────────────────────
// CaptureRendererToolbar.cpp — 截图主/副工具栏、滑块浮窗、套壳预览与下拉菜单渲染子模块
// ─────────────────────────────────────────────────────────────────────────────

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
#include "capture/HudAvoidanceEngine.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/ScrollCaptureEditorOverlay.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/NumberBadgeFormatter.h"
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

namespace {
inline float resolveToolbarUiRenderScale(const CaptureState& state) noexcept {
    if (state.toolbarLayoutScale > 0.1f) {
        return std::clamp(state.toolbarLayoutScale,
                          tools3000::core::dpi::MinUserUiScale,
                          tools3000::core::dpi::MaxEffectiveUiScale);
    }
    return std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f,
                      tools3000::core::dpi::MinUserUiScale,
                      tools3000::core::dpi::MaxEffectiveUiScale);
}
} // namespace

void CaptureRenderer::drawToolbar(const D2D1_RECT_F& selectionRect, CaptureState& state) {
    // 拖拽缩放或平移选区框期间（非长图模式），优雅暂隐主/副工具栏与侧边栏，
    // 避免选区在临界边沿滑动时工具栏高频翻跳晃眼；松手瞬间即在最终选区稳态呈现。
    if (state.isAdjustingSelection && !state.isLongImageMode()) {
        return;
    }

    rebuildCaptureToolbar(state, selectionRect, m_renderTarget->GetSize());
    if (state.toolbarButtons.empty()) return;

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

    // 1. 绘制主工具栏浮岛卡片 (12.5px 同心光学双环圆角，配内部 7.5px 按钮严守 Concentric Radius)
    drawGlassPanel(state.primaryToolbarRect, 12.5f * scale, false);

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
            const float dotR = 1.35f * scale;
            for (int rIdx = -1; rIdx <= 1; ++rIdx) {
                const float dy = gcy + static_cast<float>(rIdx) * rowStep;
                m_renderTarget->FillEllipse(
                    D2D1::Ellipse(D2D1::Point2F(gcx - colOffset, dy), dotR, dotR), gripDotBrush.Get());
                m_renderTarget->FillEllipse(
                    D2D1::Ellipse(D2D1::Point2F(gcx + colOffset, dy), dotR, dotR), gripDotBrush.Get());
            }
        }
    }

    // 2. 如果存在二级属性栏，绘制二级属性栏浮岛卡片 (11.5px 同心圆角)
    if (!state.secondaryToolbarButtons.empty()) {
        drawGlassPanel(state.secondaryToolbarRect, 11.5f * scale, false);
    }

    ComPtr<ID2D1SolidColorBrush> buttonBrush;
    ComPtr<ID2D1SolidColorBrush> activeBrush;
    ComPtr<ID2D1SolidColorBrush> activeBorderBrush;
    ComPtr<ID2D1SolidColorBrush> dangerHoverBrush;
    ComPtr<ID2D1SolidColorBrush> confirmBrush;
    ComPtr<ID2D1SolidColorBrush> confirmHoverBrush;
    ComPtr<ID2D1SolidColorBrush> confirmHighlightBrush;
    ComPtr<ID2D1SolidColorBrush> hoverBrush;
    ComPtr<ID2D1SolidColorBrush> iconBrush;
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
    m_renderTarget->CreateSolidColorBrush(pal.accentBorder, activeBorderBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, activeIconBrush.GetAddressOf());

    // 完成按钮：立体翡翠绿胶囊与内高光
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.06f, 0.72f, 0.45f, 0.96f), confirmBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.05f, 0.64f, 0.39f, 1.0f), confirmHoverBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f), confirmHighlightBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), confirmIconBrush.GetAddressOf());

    m_renderTarget->CreateSolidColorBrush(pal.dangerSoftBg, dangerHoverBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.dangerText, dangerIconBrush.GetAddressOf());

    m_renderTarget->CreateSolidColorBrush(pal.primaryText, iconBrush.GetAddressOf());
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
                    if (button.tool == MarkupTool::Rectangle || button.tool == MarkupTool::Ellipse ||
                        button.tool == MarkupTool::Line || button.tool == MarkupTool::Spotlight) {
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
            if (button.command == ToolbarCommand::ToggleFill) {
                if (button.tool == MarkupTool::Magnifier) {
                    isActiveTool = (state.activeElement && state.activeElement->tool == MarkupTool::Magnifier)
                        ? state.activeElement->fill
                        : state.magnifierShowBadge;
                } else if (button.tool == MarkupTool::Spotlight) {
                    isActiveTool = (state.activeElement && state.activeElement->tool == MarkupTool::Spotlight)
                        ? state.activeElement->spotlightShowBorder
                        : state.currentSpotlightBorder;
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
            if (button.command == ToolbarCommand::SideCycleAspectRatio) {
                isActiveTool = (state.aspectRatio != AspectRatioPreset::Free);
            }
            if (button.command == ToolbarCommand::RecordToggleKeycast ||
                button.command == ToolbarCommand::RecordToggleSystemAudio ||
                button.command == ToolbarCommand::RecordToggleMicrophone) {
                isActiveTool = button.boolParam;
            }
            if (button.command == ToolbarCommand::RecordCycleClickEffect) {
                isActiveTool = (state.recordSetup.showClickEffects || state.recordSetup.zoomEffectMode != 0);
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
            else if ((button.command == ToolbarCommand::RecordToggleSystemAudio ||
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
            bool isStepper = (isSplitMicHalf ||
                              button.command == ToolbarCommand::SelectTextColorTarget ||
                              (button.command == ToolbarCommand::SelectColorChannel &&
                               (button.tool == MarkupTool::Rectangle || button.tool == MarkupTool::Ellipse)) ||
                              button.command == ToolbarCommand::CycleStrokeWidth ||
                              button.command == ToolbarCommand::CycleMagnifierScale ||
                              button.command == ToolbarCommand::CycleElementCornerRadius ||
                              button.command == ToolbarCommand::ToggleCornerRadius ||
                              button.command == ToolbarCommand::CycleSpotlightDim ||
                              button.command == ToolbarCommand::ToggleNumberFormatDropdown ||
                              button.command == ToolbarCommand::ToggleMagnifierCalloutStyleDropdown ||
                              button.command == ToolbarCommand::ToggleTextFontDropdown ||
                              button.command == ToolbarCommand::CycleBeautyStyle ||
                              button.command == ToolbarCommand::CycleBeautyMacTheme ||
                              button.command == ToolbarCommand::CycleBeautyBg ||
                              button.command == ToolbarCommand::CycleBeautyPadding ||
                              button.command == ToolbarCommand::CycleBeautyRadius ||
                              button.command == ToolbarCommand::RecordToggleFormat ||
                              button.command == ToolbarCommand::RecordCycleFps ||
                              button.command == ToolbarCommand::RecordCycleQuality ||
                              button.command == ToolbarCommand::RecordCycleClickEffect ||
                              (button.command == ToolbarCommand::ToggleTextOutline && !button.label.empty()));
            bool isHovered = !isDisabled &&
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
                ComPtr<ID2D1SolidColorBrush> stepperBg, stepperRim;
                if (isStepper) {
                    m_renderTarget->CreateSolidColorBrush(
                        isDark
                            ? D2D1::ColorF(1.0f, 1.0f, 1.0f, isHovered ? 0.125f : 0.062f)
                            : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, isHovered ? 0.075f : 0.044f),
                        stepperBg.GetAddressOf());
                    m_renderTarget->CreateSolidColorBrush(
                        isDark
                            ? D2D1::ColorF(1.0f, 1.0f, 1.0f, isHovered ? 0.22f : 0.105f)
                            : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, isHovered ? 0.16f : 0.09f),
                        stepperRim.GetAddressOf());
                }

                if (isConfirm) {
                    const bool isRecordStart = (button.command == ToolbarCommand::RecordStartConfirm);
                    // 录制启动采用温润珊瑚绯红微晶胶囊，截图确认保持翡翠绿微晶胶囊
                    D2D1_GRADIENT_STOP cStops[2] = {
                        {0.0f, isRecordStart
                            ? (isHovered ? D2D1::ColorF(251.0f / 255.0f, 75.0f / 255.0f, 102.0f / 255.0f, 1.0f)
                                         : D2D1::ColorF(244.0f / 255.0f, 63.0f / 255.0f, 94.0f / 255.0f, 0.96f))
                            : (isHovered ? D2D1::ColorF(0.08f, 0.76f, 0.47f, 1.0f)
                                         : D2D1::ColorF(0.10f, 0.80f, 0.50f, 0.98f))},
                        {1.0f, isRecordStart
                            ? (isHovered ? D2D1::ColorF(216.0f / 255.0f, 24.0f / 255.0f, 66.0f / 255.0f, 1.0f)
                                         : D2D1::ColorF(225.0f / 255.0f, 29.0f / 255.0f, 72.0f / 255.0f, 0.96f))
                            : (isHovered ? D2D1::ColorF(0.03f, 0.58f, 0.35f, 1.0f)
                                         : D2D1::ColorF(0.04f, 0.64f, 0.39f, 0.98f))}
                    };
                    ComPtr<ID2D1GradientStopCollection> cStopCol;
                    ComPtr<ID2D1LinearGradientBrush> cGrad;
                    if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(cStops, 2, cStopCol.GetAddressOf())) &&
                        SUCCEEDED(m_renderTarget->CreateLinearGradientBrush(
                            D2D1::LinearGradientBrushProperties(
                                D2D1::Point2F(button.rect.left, button.rect.top),
                                D2D1::Point2F(button.rect.left, button.rect.bottom)),
                            cStopCol.Get(), cGrad.GetAddressOf())) && cGrad) {
                        m_renderTarget->FillRoundedRectangle(rounded, cGrad.Get());
                    } else if (confirmBrush) {
                        m_renderTarget->FillRoundedRectangle(rounded, isHovered ? confirmHoverBrush.Get() : confirmBrush.Get());
                    }
                    if (confirmHighlightBrush) {
                        const float innerRad = (std::max)(1.0f, btnRadius - 0.6f * scale);
                        auto innerR = D2D1::RoundedRect(
                            D2D1::RectF(button.rect.left + 0.6f * scale, button.rect.top + 0.6f * scale,
                                        button.rect.right - 0.6f * scale, button.rect.bottom - 0.6f * scale),
                            innerRad, innerRad);
                        m_renderTarget->DrawRoundedRectangle(innerR, confirmHighlightBrush.Get(), 0.9f * scale);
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
                        // 深浅双态高定立体微浮键帽（Elevated Studio Keycap）+ 品牌主题柔光边 + 底部光学微灯丝
                        const auto themeRgb = FloatingGlassBar::effectiveAccentRGB();
                        D2D1_GRADIENT_STOP keyStops[2] = {
                            {0.0f, isDark
                                ? D2D1::ColorF(
                                    (std::min)(1.0f, themeRgb.r * 0.36f + 0.13f),
                                    (std::min)(1.0f, themeRgb.g * 0.36f + 0.14f),
                                    (std::min)(1.0f, themeRgb.b * 0.36f + 0.18f), 0.48f)
                                : D2D1::ColorF(
                                    (std::min)(1.0f, themeRgb.r * 0.14f + 0.86f),
                                    (std::min)(1.0f, themeRgb.g * 0.14f + 0.86f),
                                    (std::min)(1.0f, themeRgb.b * 0.14f + 0.86f), 0.96f)},
                            {1.0f, isDark
                                ? D2D1::ColorF(
                                    (std::min)(1.0f, themeRgb.r * 0.28f + 0.05f),
                                    (std::min)(1.0f, themeRgb.g * 0.28f + 0.06f),
                                    (std::min)(1.0f, themeRgb.b * 0.28f + 0.09f), 0.34f)
                                : D2D1::ColorF(
                                    (std::min)(1.0f, themeRgb.r * 0.22f + 0.78f),
                                    (std::min)(1.0f, themeRgb.g * 0.22f + 0.78f),
                                    (std::min)(1.0f, themeRgb.b * 0.22f + 0.78f), 0.94f)}
                        };
                        ComPtr<ID2D1GradientStopCollection> kCol;
                        ComPtr<ID2D1LinearGradientBrush> kGrad;
                        ID2D1Brush* keyFill = button.isSecondary ? static_cast<ID2D1Brush*>(secondaryActiveBrush.Get())
                                                                 : static_cast<ID2D1Brush*>(activeBrush.Get());
                        if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(keyStops, 2, kCol.GetAddressOf())) &&
                            SUCCEEDED(m_renderTarget->CreateLinearGradientBrush(
                                D2D1::LinearGradientBrushProperties(
                                    D2D1::Point2F(button.rect.left, button.rect.top),
                                    D2D1::Point2F(button.rect.left, button.rect.bottom)),
                                kCol.Get(), kGrad.GetAddressOf())) && kGrad) {
                            keyFill = kGrad.Get();
                        }
                        if (keyFill) {
                            if (isSplitMicHalf) {
                                const D2D1_RECT_F unionRc = isSplitMicLeft
                                    ? D2D1::RectF(button.rect.left, button.rect.top, button.rect.right + btnRadius + 2.0f * scale, button.rect.bottom)
                                    : D2D1::RectF(button.rect.left - btnRadius - 2.0f * scale, button.rect.top, button.rect.right, button.rect.bottom);
                                m_renderTarget->PushAxisAlignedClip(button.rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(unionRc, btnRadius, btnRadius), keyFill);
                                if (activeBorderBrush) {
                                    m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(unionRc, btnRadius, btnRadius), activeBorderBrush.Get(), 0.9f * scale);
                                }
                                m_renderTarget->PopAxisAlignedClip();
                            } else {
                                m_renderTarget->FillRoundedRectangle(rounded, keyFill);
                                if (activeBorderBrush) {
                                    m_renderTarget->DrawRoundedRectangle(rounded, activeBorderBrush.Get(), 0.9f * scale);
                                }
                            }
                        }
                        if (!button.isSecondary && button.label.empty() && !isSplitMicRight && activeIconBrush) {
                            const float bcx = (button.rect.left + button.rect.right) * 0.5f;
                            const float pillHalfW = 5.2f * scale;
                            const float pillH = 2.0f * scale;
                            const float indY = button.rect.bottom - 3.0f * scale;
                            ComPtr<ID2D1SolidColorBrush> indGlow;
                            m_renderTarget->CreateSolidColorBrush(
                                D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.34f), indGlow.GetAddressOf());
                            if (indGlow) {
                                m_renderTarget->FillRoundedRectangle(
                                    D2D1::RoundedRect(
                                        D2D1::RectF(bcx - pillHalfW - 1.5f * scale, indY - 1.0f * scale,
                                                    bcx + pillHalfW + 1.5f * scale, indY + pillH + 1.0f * scale),
                                        2.0f * scale, 2.0f * scale),
                                    indGlow.Get());
                            }
                            auto indPill = D2D1::RoundedRect(
                                D2D1::RectF(bcx - pillHalfW, indY, bcx + pillHalfW, indY + pillH),
                                1.0f * scale, 1.0f * scale);
                            m_renderTarget->FillRoundedRectangle(indPill, activeIconBrush.Get());
                        }
                    }
                } else {
                    auto* fillBrush = isStepper ? stepperBg.Get()
                                    : (isDanger && isHovered) ? dangerHoverBrush.Get()
                                    : isHovered ? hoverBrush.Get()
                                    : buttonBrush.Get();
                    if (fillBrush) {
                        if (isSplitMicHalf) {
                            const D2D1_RECT_F unionRc = isSplitMicLeft
                                ? D2D1::RectF(button.rect.left, button.rect.top, button.rect.right + btnRadius + 2.0f * scale, button.rect.bottom)
                                : D2D1::RectF(button.rect.left - btnRadius - 2.0f * scale, button.rect.top, button.rect.right, button.rect.bottom);
                            m_renderTarget->PushAxisAlignedClip(button.rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(unionRc, btnRadius, btnRadius), fillBrush);
                            if (stepperRim) {
                                m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(unionRc, btnRadius, btnRadius), stepperRim.Get(), 0.85f * scale);
                            }
                            m_renderTarget->PopAxisAlignedClip();
                        } else {
                            m_renderTarget->FillRoundedRectangle(rounded, fillBrush);
                            if (isStepper && stepperRim) {
                                m_renderTarget->DrawRoundedRectangle(rounded, stepperRim.Get(), 0.85f * scale);
                            } else if (isHovered && !isDanger && separatorBrush) {
                                m_renderTarget->DrawRoundedRectangle(rounded, separatorBrush.Get(), 0.8f * scale);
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
                                       : iconBrush.Get();
                ToolbarButton renderBtn = button;
                if (renderBtn.command == ToolbarCommand::ChooseCustomColor) {
                    renderBtn.color = state.resolveActivePaletteColor(renderBtn.tool);
                }
                drawVectorButtonIcon(renderBtn, renderBtn.rect, currentIconBrush, scale);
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

    // 绘制主工具栏、二级属性栏与选区侧边独立悬浮正圆微晶圆钮 (PixPin 标杆：无笨重白底板，曜石黑圆底 + 天际蓝高亮激活态)
    drawButtonGroup(state.toolbarButtons);
    if (!state.secondaryToolbarButtons.empty()) {
        drawButtonGroup(state.secondaryToolbarButtons);
    }
    if (!state.selectionSideButtons.empty()) {
        ComPtr<ID2D1SolidColorBrush> sideShadowBrush, sideIdleBg, sideHoverBg, sideActiveBg, sideActiveHoverBg, sideRimBrush, sideIconBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.24f), sideShadowBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.72f), sideIdleBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.88f), sideHoverBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accent, sideActiveBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(pal.accent.r * 0.88f, pal.accent.g * 0.88f, pal.accent.b * 0.88f, 0.99f),
            sideActiveHoverBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.20f), sideRimBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f), sideIconBrush.GetAddressOf());

        for (const auto& sbtn : state.selectionSideButtons) {
            const float cxBtn = (sbtn.rect.left + sbtn.rect.right) * 0.5f;
            const float cyBtn = (sbtn.rect.top + sbtn.rect.bottom) * 0.5f;
            const float radBtn = (sbtn.rect.right - sbtn.rect.left) * 0.5f;
            const float dxCur = static_cast<float>(state.currentCursor.x) - cxBtn;
            const float dyCur = static_cast<float>(state.currentCursor.y) - cyBtn;
            const bool isHovered = (dxCur * dxCur + dyCur * dyCur <= (radBtn + 1.0f * scale) * (radBtn + 1.0f * scale));

            bool isActive = false;
            if (sbtn.command == ToolbarCommand::SideToggleCornerRadius) {
                isActive = (state.effectiveCornerRadius() > 0.5f ||
                            state.sliderPopup.type == SliderPopupType::SelectionCornerRadius);
            } else if (sbtn.command == ToolbarCommand::SideCycleAspectRatio) {
                isActive = (state.aspectRatio != AspectRatioPreset::Free);
            } else if (sbtn.command == ToolbarCommand::SideInvertSelection) {
                isActive = state.hasSavedSelectionBeforeInvert;
            }

            if (sideShadowBrush) {
                m_renderTarget->FillEllipse(
                    D2D1::Ellipse(D2D1::Point2F(cxBtn, cyBtn + 1.4f * scale), radBtn + 0.8f * scale, radBtn + 0.8f * scale),
                    sideShadowBrush.Get());
            }
            const auto disc = D2D1::Ellipse(D2D1::Point2F(cxBtn, cyBtn), radBtn, radBtn);
            ID2D1SolidColorBrush* fillBr = isActive
                ? (isHovered ? sideActiveHoverBg.Get() : sideActiveBg.Get())
                : (isHovered ? sideHoverBg.Get() : sideIdleBg.Get());
            if (fillBr) {
                m_renderTarget->FillEllipse(disc, fillBr);
            }
            if (sideRimBrush) {
                m_renderTarget->DrawEllipse(disc, sideRimBrush.Get(), 1.0f * scale);
            }
            if (sideIconBrush) {
                drawVectorButtonIcon(sbtn, sbtn.rect, sideIconBrush.Get(), scale);
            }
        }
    }

    // 绘制展开的二级下拉悬浮菜单
    drawSubmenu(state);

    // 绘制无级滑块与预设悬浮弹窗
    drawSliderPopup(state);

    // 绘制多态微晶下拉菜单
    drawDropdownMenu(state);

    // 绘制方案二独立属性色卡专属微面板
    drawStylePopover(state);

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
                                   const D2D1_RECT_F& avoidB) {
        if (tip.empty()) return;

        std::wstring labelPart = tip;
        std::wstring kbdPart = L"";
        auto openPos = tip.rfind(L'(');
        auto closePos = tip.rfind(L')');
        if (openPos != std::wstring::npos && closePos != std::wstring::npos && closePos > openPos &&
            closePos + 1 == tip.size()) {
            std::wstring cand = tip.substr(openPos + 1, closePos - openPos - 1);
            if (looksLikeShortcutKeycap(cand)) {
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

        auto sz = m_renderTarget->GetSize();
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

        // 悬停提示气泡（Tooltip HUD）恒定采用高级暗房深色 + 立体暗银微晶键帽，保持操作心流
        const auto tipPal = FloatingGlassBar::resolveHudPalette();
        FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), tipRect, 7.5f * scale, true);

        ComPtr<ID2D1SolidColorBrush> textBrush, kbdBgBrush, kbdBorderBrush, kbdTextBrush;
        m_renderTarget->CreateSolidColorBrush(tipPal.primaryText, textBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(44.0f / 255.0f, 48.0f / 255.0f, 60.0f / 255.0f, 0.96f), kbdBgBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.22f), kbdBorderBrush.GetAddressOf());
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
            ComPtr<ID2D1SolidColorBrush> kbdBevel;
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.42f), kbdBevel.GetAddressOf());
            if (kbdBevel) {
                auto bevelRc = D2D1::RectF(kbdRect.left, kbdRect.top + 1.0f * scale, kbdRect.right, kbdRect.bottom + 1.2f * scale);
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(bevelRc, 4.5f * scale, 4.5f * scale), kbdBevel.Get());
            }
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
                                state.secondaryToolbarRect, state.primaryToolbarRect);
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

        auto sz = m_renderTarget->GetSize();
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
    // 箭头样式下拉菜单 (标准箭头、细线箭头、燕尾箭头、双向箭头、渐隐弧箭、丝带曲线、空心锥形)
    else if (state.openSubmenu == SubmenuType::ArrowStyle) {
        float menuW = 152.0f * scale;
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
        };

        float menuH = items.size() * itemH + (items.size() - 1) * itemGap + 2.0f * padY;

        auto sz = m_renderTarget->GetSize();
        auto menuRect = resolveSecondaryPopupRect(
            state, ToolbarCommand::ToggleArrowStyleDropdown, menuW, menuH, sz, scale);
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
            sbtn.command = ToolbarCommand::SelectArrowStyle;
            sbtn.arrowStyleParam = items[i].style;
            sbtn.rect = itemRect;
            state.submenuButtons.push_back(sbtn);

            bool isSelected = (state.currentArrowStyle == items[i].style);
            bool isHovered = (state.currentCursor.x >= itemRect.left && state.currentCursor.x <= itemRect.right &&
                              state.currentCursor.y >= itemRect.top  && state.currentCursor.y <= itemRect.bottom);

            if (isSelected) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(itemRect, 5.5f * scale, 5.5f * scale), itemActiveBg.Get());
            } else if (isHovered) {
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(itemRect, 5.5f * scale, 5.5f * scale), itemHoverBg.Get());
            }

            auto arrowIconId = (items[i].style == ArrowStyle::DoubleEnded) ? CaptureIconId::ToolArrowDouble
                             : (items[i].style == ArrowStyle::Thin) ? CaptureIconId::ToolArrowThin
                             : (items[i].style == ArrowStyle::Tech) ? CaptureIconId::ToolArrowWing
                             : (items[i].style == ArrowStyle::SweepFade) ? CaptureIconId::ToolArrowSweepFade
                             : (items[i].style == ArrowStyle::CubicRibbon) ? CaptureIconId::ToolArrowCubicRibbon
                             : (items[i].style == ArrowStyle::HollowTapered) ? CaptureIconId::ToolArrowHollowTapered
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

        auto sz = m_renderTarget->GetSize();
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
        ? static_cast<int>(std::round(state.activeElement && state.activeElement->tool == MarkupTool::Text ? state.activeElement->fontSize : tools3000::core::ConfigManager::instance().get<double>("/capture/markup/text/fontSize", 18.0)))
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

    auto sz = m_renderTarget->GetSize();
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

    // 1. 动态主题微晶浮岛
    const auto pal = FloatingGlassBar::resolveThemePalette();
    drawGlassPanel(popRect, 10.0f * scale, false);

    ComPtr<ID2D1SolidColorBrush> titleBrush, badgeBg, badgeText, trackBg, trackFill, thumbBg, thumbBorder, thumbGlow, hintBrush;
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, titleBrush.GetAddressOf());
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
            m_renderTarget.Get(), m_d2dFactory.Get(), popupIcon, popupIconBox, titleBrush.Get(), scale);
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

namespace renderer_detail {
void getBeautyColors(BeautyBackgroundType type, D2D1_COLOR_F& c1, D2D1_COLOR_F& c2, D2D1_COLOR_F& c3) {
    const auto pal = resolveBeautyPaletteRgb(type);
    c1 = D2D1::ColorF(pal.c1.r / 255.0f, pal.c1.g / 255.0f, pal.c1.b / 255.0f, 1.0f);
    c2 = D2D1::ColorF(pal.c2.r / 255.0f, pal.c2.g / 255.0f, pal.c2.b / 255.0f, 1.0f);
    c3 = D2D1::ColorF(pal.c3.r / 255.0f, pal.c3.g / 255.0f, pal.c3.b / 255.0f, 1.0f);
}

bool samplePreviewTopEdgeDark(const CaptureState& state, const D2D1_RECT_F& rect, D2D1_COLOR_F& outEdgeRgb) {
    outEdgeRgb = D2D1::ColorF(242.0f / 255.0f, 244.0f / 255.0f, 246.0f / 255.0f, 1.0f);
    if (state.frozenScreen.empty() || state.frozenScreen.channels() < 3) {
        return false;
    }
    const int x0 = std::clamp(static_cast<int>(std::floor(rect.left)), 0, state.frozenScreen.cols - 1);
    const int x1 = std::clamp(static_cast<int>(std::ceil(rect.right)), x0 + 1, state.frozenScreen.cols);
    const int y0 = std::clamp(static_cast<int>(std::floor(rect.top)), 0, state.frozenScreen.rows - 1);
    const int y1 = std::clamp(y0 + 6, y0 + 1, state.frozenScreen.rows);
    const int stepX = (std::max)(1, (x1 - x0) / 48);
    double sumB = 0.0, sumG = 0.0, sumR = 0.0;
    size_t count = 0;
    const int ch = state.frozenScreen.channels();
    for (int y = y0; y < y1; ++y) {
        const uint8_t* row = state.frozenScreen.ptr<uint8_t>(y);
        for (int x = x0; x < x1; x += stepX) {
            sumB += row[x * ch + 0];
            sumG += row[x * ch + 1];
            sumR += row[x * ch + 2];
            ++count;
        }
    }
    if (count == 0) return false;
    const float inv = 1.0f / static_cast<float>(count);
    const float avgB = static_cast<float>(sumB) * inv;
    const float avgG = static_cast<float>(sumG) * inv;
    const float avgR = static_cast<float>(sumR) * inv;
    outEdgeRgb = D2D1::ColorF(avgR / 255.0f, avgG / 255.0f, avgB / 255.0f, 1.0f);
    const float luma = 0.114f * avgB + 0.587f * avgG + 0.299f * avgR;
    return luma < 132.0f;
}

} // namespace renderer_detail

void CaptureRenderer::drawBeautyShellPreview(const D2D1_RECT_F& rect, CaptureState& state) {
    if (!state.beautyShell.enabled || !m_renderTarget) return;
    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    const float geomScale = state.isLongImageMode() ? 1.0f : scale;
    const bool isMacWindow = (state.beautyShell.style == BeautyShellStyle::MacOsWindow);

    auto drawCapturedBitmapContent = [&]() {
        if (m_screenBitmap) {
            const auto bmpSz = m_screenBitmap->GetSize();
            const auto rtSz = m_renderTarget->GetSize();
            const D2D1_RECT_F dstR = state.isLongImageMode()
                ? D2D1::RectF(0.0f, 0.0f, bmpSz.width, bmpSz.height)
                : D2D1::RectF(0.0f, 0.0f, rtSz.width, rtSz.height);
            m_renderTarget->DrawBitmap(m_screenBitmap.Get(), dstR);
        } else if (!m_screenTiles.empty() && m_screenTilesW > 0 && m_screenTilesH > 0) {
            const D2D1_RECT_F fullSrcRect = D2D1::RectF(
                0.0f, 0.0f, static_cast<float>(m_screenTilesW), static_cast<float>(m_screenTilesH));
            const D2D1_RECT_F fullDstRect = state.isLongImageMode()
                ? fullSrcRect
                : D2D1::RectF(0.0f, 0.0f, m_renderTarget->GetSize().width, m_renderTarget->GetSize().height);
            drawTiledRegion(m_screenTiles, m_screenTilesW, m_screenTilesH,
                            fullDstRect, fullSrcRect, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
        }
    };

    if (isMacWindow) {
        // 模式 B：macOS 独立窗口预览（零彩色大画布，仅透明悬浮投影 + 28px 顶栏 + 统一圆角 + 1px 微晶边）
        const float titleBarH = static_cast<float>(kBeautyMacTitleBarHeight) * geomScale;
        const D2D1_RECT_F windowRect = D2D1::RectF(rect.left, rect.top - titleBarH, rect.right, rect.bottom);
        const float r = std::clamp(
            state.beautyShell.cornerRadius * geomScale,
            0.0f,
            (std::min)(windowRect.right - windowRect.left, windowRect.bottom - windowRect.top) * 0.5f);

        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.03f, 0.05f, 0.09f, 1.0f), shadowBrush.GetAddressOf());
        if (shadowBrush) {
            const float maxSpread = 16.0f * geomScale;
            const float maxDropY = 9.0f * geomScale;
            constexpr int kShadowSteps = 10;
            for (int i = kShadowSteps; i >= 1; --i) {
                const float t = static_cast<float>(i) / static_cast<float>(kShadowSteps);
                const float spread = maxSpread * (t * t);
                const float dropY = maxDropY * std::pow(t, 1.35f);
                const float layerAlpha = (1.0f - t * 0.72f) * 0.046f;
                shadowBrush->SetOpacity(layerAlpha);
                auto sRect = D2D1::RoundedRect(
                    D2D1::RectF(windowRect.left - spread, windowRect.top + dropY - spread * 0.45f,
                                windowRect.right + spread, windowRect.bottom + dropY + spread),
                    r + spread, r + spread);
                m_renderTarget->FillRoundedRectangle(sRect, shadowBrush.Get());
            }
        }

        if (hasScreenContent() && m_d2dFactory) {
            D2D1_COLOR_F edgeRgb = D2D1::ColorF(242.0f / 255.0f, 244.0f / 255.0f, 246.0f / 255.0f, 1.0f);
            bool isDarkBar = false;
            if (state.beautyShell.macTheme == BeautyMacTheme::Auto) {
                isDarkBar = renderer_detail::samplePreviewTopEdgeDark(state, rect, edgeRgb);
            } else {
                isDarkBar = (state.beautyShell.macTheme == BeautyMacTheme::Dark);
            }

            auto roundedClip = D2D1::RoundedRect(windowRect, r, r);
            Microsoft::WRL::ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
            if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(roundedClip, clipGeo.GetAddressOf())) && clipGeo) {
                Microsoft::WRL::ComPtr<ID2D1Layer> layer;
                if (SUCCEEDED(m_renderTarget->CreateLayer(layer.GetAddressOf())) && layer) {
                    m_renderTarget->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), clipGeo.Get()), layer.Get());
                    drawCapturedBitmapContent();

                    // 28px macOS 原生风格顶栏
                    const D2D1_RECT_F barRect = D2D1::RectF(windowRect.left, windowRect.top, windowRect.right, rect.top);
                    D2D1_COLOR_F topCol = isDarkBar
                        ? D2D1::ColorF(47.0f / 255.0f, 50.0f / 255.0f, 55.0f / 255.0f, 1.0f)
                        : D2D1::ColorF(245.0f / 255.0f, 246.0f / 255.0f, 248.0f / 255.0f, 1.0f);
                    D2D1_COLOR_F botCol = isDarkBar
                        ? D2D1::ColorF(36.0f / 255.0f, 39.0f / 255.0f, 43.0f / 255.0f, 1.0f)
                        : D2D1::ColorF(233.0f / 255.0f, 235.0f / 255.0f, 238.0f / 255.0f, 1.0f);
                    if (state.beautyShell.macTheme == BeautyMacTheme::Auto) {
                        auto mix = [](D2D1_COLOR_F a, D2D1_COLOR_F b, float w) -> D2D1_COLOR_F {
                            return D2D1::ColorF(a.r * (1.0f - w) + b.r * w,
                                                a.g * (1.0f - w) + b.g * w,
                                                a.b * (1.0f - w) + b.b * w, 1.0f);
                        };
                        topCol = mix(topCol, edgeRgb, 0.15f);
                        botCol = mix(botCol, edgeRgb, 0.15f);
                    }
                    D2D1_GRADIENT_STOP barStops[2] = {{0.0f, topCol}, {1.0f, botCol}};
                    Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> barStopCol;
                    if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(barStops, 2, barStopCol.GetAddressOf())) && barStopCol) {
                        Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> barBrush;
                        auto barGradProps = D2D1::LinearGradientBrushProperties(
                            D2D1::Point2F(barRect.left, barRect.top),
                            D2D1::Point2F(barRect.left, barRect.bottom));
                        if (SUCCEEDED(m_renderTarget->CreateLinearGradientBrush(barGradProps, barStopCol.Get(), barBrush.GetAddressOf())) && barBrush) {
                            m_renderTarget->FillRectangle(barRect, barBrush.Get());
                        }
                    }

                    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> divBrush;
                    m_renderTarget->CreateSolidColorBrush(
                        isDarkBar ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f) : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.09f),
                        divBrush.GetAddressOf());
                    if (divBrush) {
                        m_renderTarget->DrawLine(
                            D2D1::Point2F(barRect.left, barRect.bottom - 0.5f * geomScale),
                            D2D1::Point2F(barRect.right, barRect.bottom - 0.5f * geomScale),
                            divBrush.Get(), 1.0f * geomScale);
                    }

                    const float winW = barRect.right - barRect.left;
                    if (winW >= 44.0f * geomScale) {
                        const float cy = (barRect.top + barRect.bottom) * 0.5f;
                        const bool compactDots = (winW < 76.0f * geomScale);
                        const float dotR = (compactDots ? 4.2f : 5.6f) * geomScale;
                        const float startX = barRect.left + (compactDots ? 11.0f : 16.0f) * geomScale;
                        const float gapX = (compactDots ? 13.0f : 19.0f) * geomScale;
                        const std::array<std::pair<D2D1_COLOR_F, D2D1_COLOR_F>, 3> dots = {{
                            {D2D1::ColorF(255.0f/255.0f, 95.0f/255.0f, 86.0f/255.0f, 1.0f),
                             D2D1::ColorF(224.0f/255.0f, 68.0f/255.0f, 62.0f/255.0f, 0.85f)},
                            {D2D1::ColorF(255.0f/255.0f, 189.0f/255.0f, 46.0f/255.0f, 1.0f),
                             D2D1::ColorF(222.0f/255.0f, 161.0f/255.0f, 35.0f/255.0f, 0.85f)},
                            {D2D1::ColorF(39.0f/255.0f, 201.0f/255.0f, 63.0f/255.0f, 1.0f),
                             D2D1::ColorF(26.0f/255.0f, 171.0f/255.0f, 41.0f/255.0f, 0.85f)},
                        }};
                        for (size_t di = 0; di < dots.size(); ++di) {
                            const float cx = startX + gapX * static_cast<float>(di);
                            if (cx + dotR + 2.0f * geomScale > barRect.right) continue;
                            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> fillB, strokeB;
                            m_renderTarget->CreateSolidColorBrush(dots[di].first, fillB.GetAddressOf());
                            m_renderTarget->CreateSolidColorBrush(dots[di].second, strokeB.GetAddressOf());
                            const auto ell = D2D1::Ellipse(D2D1::Point2F(cx, cy), dotR, dotR);
                            if (fillB) m_renderTarget->FillEllipse(ell, fillB.Get());
                            if (strokeB) m_renderTarget->DrawEllipse(ell, strokeB.Get(), 0.9f * geomScale);
                        }
                    }

                    m_renderTarget->PopLayer();
                }
            }

            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> outerRimBrush, innerSpecBrush;
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.20f), outerRimBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(1.0f, 1.0f, 1.0f, isDarkBar ? 0.22f : 0.42f),
                innerSpecBrush.GetAddressOf());
            if (outerRimBrush) {
                auto outerRing = D2D1::RoundedRect(
                    D2D1::RectF(windowRect.left - 0.5f * geomScale, windowRect.top - 0.5f * geomScale,
                                windowRect.right + 0.5f * geomScale, windowRect.bottom + 0.5f * geomScale),
                    r + 0.5f * geomScale, r + 0.5f * geomScale);
                m_renderTarget->DrawRoundedRectangle(outerRing, outerRimBrush.Get(), 1.0f * geomScale);
            }
            if (innerSpecBrush) {
                auto innerRing = D2D1::RoundedRect(
                    D2D1::RectF(windowRect.left + 0.6f * geomScale, windowRect.top + 0.6f * geomScale,
                                windowRect.right - 0.6f * geomScale, windowRect.bottom - 0.6f * geomScale),
                    (std::max)(0.0f, r - 0.6f * geomScale), (std::max)(0.0f, r - 0.6f * geomScale));
                m_renderTarget->DrawRoundedRectangle(innerRing, innerSpecBrush.Get(), 1.0f * geomScale);
            }
        }
        return;
    }

    // 模式 A：画布衬底预览（与导出 100% 同源：低饱和色盘 + 智能/预设留白 + 同心圆角，无假标题栏）
    const int selPxW = (std::max)(1, static_cast<int>(std::lround((rect.right - rect.left) / geomScale)));
    const int selPxH = (std::max)(1, static_cast<int>(std::lround((rect.bottom - rect.top) / geomScale)));
    const int effPadPx = resolveEffectiveBeautyPadding(state.beautyShell.padding, selPxW, selPxH);
    const float pad = static_cast<float>(effPadPx) * geomScale;
    if (pad <= 2.0f * geomScale) return;

    const D2D1_RECT_F shellRect = D2D1::RectF(rect.left - pad, rect.top - pad, rect.right + pad, rect.bottom + pad);
    const float shellCornerR = resolveOuterShellCornerRadius(state.beautyShell.cornerRadius, effPadPx) * geomScale;
    auto roundedShell = D2D1::RoundedRect(shellRect, shellCornerR, shellCornerR);

    D2D1_COLOR_F c1, c2, c3;
    renderer_detail::getBeautyColors(state.beautyShell.bgType, c1, c2, c3);

    D2D1_GRADIENT_STOP stops[3];
    stops[0].position = 0.0f; stops[0].color = c1;
    stops[1].position = 0.5f; stops[1].color = c2;
    stops[2].position = 1.0f; stops[2].color = c3;

    Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> stopCol;
    if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(stops, 3, stopCol.GetAddressOf())) && stopCol) {
        Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> gradBrush;
        auto gradProps = D2D1::LinearGradientBrushProperties(
            D2D1::Point2F(shellRect.left, shellRect.top),
            D2D1::Point2F(shellRect.right, shellRect.bottom));
        if (SUCCEEDED(m_renderTarget->CreateLinearGradientBrush(gradProps, stopCol.Get(), gradBrush.GetAddressOf())) && gradBrush) {
            m_renderTarget->FillRoundedRectangle(roundedShell, gradBrush.Get());
        }
    }

    D2D1_GRADIENT_STOP bloomStops[2];
    const float bloomAlpha = (state.beautyShell.bgType == BeautyBackgroundType::MidnightGraphite) ? 0.08f : 0.14f;
    bloomStops[0].position = 0.0f; bloomStops[0].color = D2D1::ColorF(1.0f, 1.0f, 1.0f, bloomAlpha);
    bloomStops[1].position = 1.0f; bloomStops[1].color = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.0f);
    Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> bloomStopCol;
    if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(bloomStops, 2, bloomStopCol.GetAddressOf())) && bloomStopCol) {
        const float shellW = shellRect.right - shellRect.left;
        const float shellH = shellRect.bottom - shellRect.top;
        Microsoft::WRL::ComPtr<ID2D1RadialGradientBrush> bloomBrush;
        auto radialProps = D2D1::RadialGradientBrushProperties(
            D2D1::Point2F(shellRect.left + shellW * 0.18f, shellRect.top + shellH * 0.15f),
            D2D1::Point2F(0.0f, 0.0f),
            shellW * 0.65f, shellH * 0.65f);
        if (SUCCEEDED(m_renderTarget->CreateRadialGradientBrush(radialProps, bloomStopCol.Get(), bloomBrush.GetAddressOf())) && bloomBrush) {
            m_renderTarget->FillRoundedRectangle(roundedShell, bloomBrush.Get());
        }
    }

    // 2. 双层指数衰减悬浮阴影（与有效留白联动，小留白轻盈、大留白深邃）
    const float r = std::clamp(
        state.beautyShell.cornerRadius * geomScale,
        0.0f,
        (std::min)(rect.right - rect.left, rect.bottom - rect.top) * 0.5f);
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush;
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.02f, 0.04f, 0.09f, 1.0f), shadowBrush.GetAddressOf());
    if (shadowBrush) {
        const float maxSpread = (std::min)(pad * 0.72f, 22.0f * geomScale);
        const float maxDropY = (std::min)(pad * 0.38f, 10.0f * geomScale);
        constexpr int kShadowSteps = 10;
        for (int i = kShadowSteps; i >= 1; --i) {
            const float t = static_cast<float>(i) / static_cast<float>(kShadowSteps);
            const float spread = maxSpread * (t * t);
            const float dropY = maxDropY * std::pow(t, 1.35f);
            const float layerAlpha = (1.0f - t * 0.72f) * 0.046f;
            shadowBrush->SetOpacity(layerAlpha);
            auto sRect = D2D1::RoundedRect(
                D2D1::RectF(rect.left - spread, rect.top + dropY - spread * 0.45f,
                            rect.right + spread, rect.bottom + dropY + spread),
                r + spread, r + spread);
            m_renderTarget->FillRoundedRectangle(sRect, shadowBrush.Get());
        }
    }

    // 3. 截图圆角裁切 + 克制 1px 双层玻璃内/外边
    if (hasScreenContent() && m_d2dFactory) {
        auto roundedClip = D2D1::RoundedRect(rect, r, r);
        Microsoft::WRL::ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
        if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(roundedClip, clipGeo.GetAddressOf())) && clipGeo) {
            Microsoft::WRL::ComPtr<ID2D1Layer> layer;
            if (SUCCEEDED(m_renderTarget->CreateLayer(layer.GetAddressOf())) && layer) {
                m_renderTarget->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), clipGeo.Get()), layer.Get());
                drawCapturedBitmapContent();
                m_renderTarget->PopLayer();
            }
        }

        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> outerRimBrush, innerSpecBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.16f), outerRimBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.36f), innerSpecBrush.GetAddressOf());
        if (outerRimBrush) {
            auto outerRing = D2D1::RoundedRect(
                D2D1::RectF(rect.left - 0.5f * geomScale, rect.top - 0.5f * geomScale,
                            rect.right + 0.5f * geomScale, rect.bottom + 0.5f * geomScale),
                r + 0.5f * geomScale, r + 0.5f * geomScale);
            m_renderTarget->DrawRoundedRectangle(outerRing, outerRimBrush.Get(), 1.0f * geomScale);
        }
        if (innerSpecBrush) {
            auto innerRing = D2D1::RoundedRect(
                D2D1::RectF(rect.left + 0.5f * geomScale, rect.top + 0.5f * geomScale,
                            rect.right - 0.5f * geomScale, rect.bottom - 0.5f * geomScale),
                (std::max)(0.0f, r - 0.5f * geomScale), (std::max)(0.0f, r - 0.5f * geomScale));
            m_renderTarget->DrawRoundedRectangle(innerRing, innerSpecBrush.Get(), 1.0f * geomScale);
        }
    }
}

void CaptureRenderer::drawDropdownMenu(CaptureState& state) {
    if (state.dropdownMenu.type == DropdownType::None || state.dropdownMenu.items.empty() || !m_renderTarget) return;

    const float scale = resolveToolbarUiRenderScale(state);
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;
    const bool isCascadingCheckMenu = (state.dropdownMenu.type == DropdownType::RecordMoreSettings ||
                                       state.dropdownMenu.type == DropdownType::TextStylePanel);

    // 滚动视口治理：超过 12 项（如展开 100+ 系统字体）启用平滑滚轮窗口 + 右侧精致微晶滚动条
    constexpr size_t kMaxVisibleDropdownRows = 12;
    const size_t totalCount = state.dropdownMenu.items.size();
    const bool isScrollable = (totalCount > kMaxVisibleDropdownRows);
    const size_t visibleCount = isScrollable ? kMaxVisibleDropdownRows : totalCount;
    const int maxScrollOffset = isScrollable ? static_cast<int>(totalCount - visibleCount) : 0;
    state.dropdownMenu.scrollOffset = std::clamp(state.dropdownMenu.scrollOffset, 0, maxScrollOffset);
    state.dropdownMenu.visibleItemCount = static_cast<int>(visibleCount);
    const size_t startIdx = static_cast<size_t>(state.dropdownMenu.scrollOffset);
    const size_t endIdx = (std::min)(totalCount, startIdx + visibleCount);

    // 按需缓存字体预览 IDWriteTextFormat（上限 32 项，零内存泄漏，实时所见即所得）
    auto resolvePreviewFormat = [&](const std::wstring& familyName) -> IDWriteTextFormat* {
        if (familyName.empty() || !m_dwriteFactory) return m_infoTextFormat.Get();
        auto it = m_fontPreviewFormatCache.find(familyName);
        if (it != m_fontPreviewFormatCache.end() && it->second) {
            return it->second.Get();
        }
        if (m_fontPreviewFormatCache.size() >= 32) {
            m_fontPreviewFormatCache.clear();
        }
        Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt;
        const float fontSize = 12.6f * scale;
        if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
                familyName.c_str(), nullptr,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                fontSize, L"", fmt.GetAddressOf())) && fmt) {
            fmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            IDWriteTextFormat* raw = fmt.Get();
            m_fontPreviewFormatCache.emplace(familyName, std::move(fmt));
            return raw;
        }
        return m_infoTextFormat.Get();
    };

    // 1. 响应式微晶双列排版框架：严格测量可见项主标题与辅助描述的最大宽度
    float maxLabelW = 0.0f;
    float maxHintW = 0.0f;
    bool hasAnySwatch = false;
    bool hasAnyChild = false;

    for (size_t i = startIdx; i < endIdx; ++i) {
        const auto& it = state.dropdownMenu.items[i];
        if (it.isSeparator) continue;
        if (!it.label.empty()) {
            IDWriteTextFormat* f = resolvePreviewFormat(it.previewFontFamily);
            D2D1_SIZE_F lsz = measureText(it.label, f);
            const float cappedW = (std::min)(lsz.width, 210.0f * scale);
            if (cappedW > maxLabelW) maxLabelW = cappedW;
        }
        if (!it.hint.empty()) {
            D2D1_SIZE_F hsz = measureText(it.hint, m_infoTextFormat.Get());
            if (hsz.width > maxHintW) maxHintW = hsz.width;
        }
        if (it.hasSwatch) hasAnySwatch = true;
        if (it.hasChildMenu) hasAnyChild = true;
    }

    // 几何规格与自适应留白 (MECE 双列对齐，杜绝重叠与横向跑动)
    const float itemH = 32.0f * scale;
    const float sepH = 10.0f * scale;
    const float padY = 7.0f * scale;
    const float padX = 10.0f * scale;
    const float swatchSpace = hasAnySwatch ? (12.0f * scale + 10.0f * scale) : 0.0f;
    const float leadCheckSpace = isCascadingCheckMenu ? (22.0f * scale) : 0.0f;
    const float columnGap = (maxHintW > 0.0f) ? 20.0f * scale : 0.0f; // 保证主副文本之间有绝对安全的呼吸间距
    const float scrollBarSpace = isScrollable ? (10.0f * scale) : 0.0f;
    const float checkSpace = (isCascadingCheckMenu
        ? (hasAnyChild ? 22.0f * scale : 8.0f * scale)
        : 24.0f * scale) + scrollBarSpace;

    float contentW = swatchSpace + leadCheckSpace + maxLabelW + columnGap + maxHintW + checkSpace;
    float menuW = contentW + padX * 2.0f + 16.0f * scale;
    const float minMenuW = (isCascadingCheckMenu ? 156.0f : (maxHintW > 0.0f ? 144.0f : 112.0f)) * scale;
    if (menuW < minMenuW) menuW = minMenuW;

    float totalItemsH = 0.0f;
    for (size_t i = startIdx; i < endIdx; ++i) {
        totalItemsH += state.dropdownMenu.items[i].isSeparator ? sepH : itemH;
    }
    float menuH = padY * 2.0f + totalItemsH;

    const auto& anchor = state.dropdownMenu.anchorButtonRect;
    auto rtSize = m_renderTarget->GetSize();
    const D2D1_RECT_F vp = resolveCaptureViewportBounds(state, anchor, rtSize);
    const float edgePad = 4.0f * scale;
    const float minMenuX = vp.left + edgePad;
    const float minMenuY = vp.top + edgePad;
    const float maxMenuX = (std::max)(minMenuX, vp.right - menuW - edgePad);
    const float maxMenuY = (std::max)(minMenuY, vp.bottom - menuH - edgePad);

    float menuX = std::clamp(anchor.left, minMenuX, maxMenuX);

    // 双向跨工具栏避让：若触发按钮正上方紧贴另一条工具栏（如二级栏在主工具栏下方），优先向下弹出；
    // 若优先向上但顶部空间不足向下翻转时，自动跨过紧贴的下层二级属性栏，绝不遮挡相邻工具栏！
    const float gapY = 6.0f * scale;
    float combinedTop = anchor.top;
    float combinedBottom = anchor.bottom;
    bool barAboveAnchor = false;
    bool barBelowAnchor = false;
    auto inspectBarForDropdown = [&](const D2D1_RECT_F& bar) {
        if (bar.right <= bar.left || bar.bottom <= bar.top) return;
        combinedTop = (std::min)(combinedTop, bar.top);
        combinedBottom = (std::max)(combinedBottom, bar.bottom);
        const bool xOverlap = (menuX < bar.right + 4.0f * scale) && (menuX + menuW > bar.left - 4.0f * scale);
        if (!xOverlap) return;
        if (bar.bottom <= anchor.top + 4.0f * scale && anchor.top - bar.bottom <= 22.0f * scale) {
            barAboveAnchor = true;
        }
        if (bar.top >= anchor.bottom - 4.0f * scale && bar.top - anchor.bottom <= 22.0f * scale) {
            barBelowAnchor = true;
        }
    };
    inspectBarForDropdown(state.primaryToolbarRect);
    inspectBarForDropdown(state.secondaryToolbarRect);

    float menuY = 0.0f;
    if (barAboveAnchor && !barBelowAnchor) {
        // 触发按钮所在栏位于另一条栏下方 -> 优先向下弹出，绝不反扑压住上方主工具栏
        menuY = anchor.bottom + gapY;
        if (menuY + menuH > vp.bottom - edgePad) {
            menuY = combinedTop - menuH - gapY;
        }
    } else if (barBelowAnchor && !barAboveAnchor) {
        // 触发按钮所在栏位于另一条栏上方（向上生长二级栏）-> 优先向上弹出，绝不压住下方主工具栏
        menuY = anchor.top - menuH - gapY;
        if (menuY < minMenuY) {
            menuY = combinedBottom + gapY;
        }
    } else {
        menuY = (barAboveAnchor ? combinedTop : anchor.top) - menuH - gapY;
        if (menuY < minMenuY) {
            menuY = (barBelowAnchor ? combinedBottom : anchor.bottom) + gapY;
        }
    }
    menuY = std::clamp(menuY, minMenuY, maxMenuY);

    state.dropdownMenu.menuRect = D2D1::RectF(menuX, menuY, menuX + menuW, menuY + menuH);

    // 2. 绘制微晶玻璃浮岛底板
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), state.dropdownMenu.menuRect, 8.0f * scale, isDark);

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> textBrush, hintBrush, checkBrush;
    m_renderTarget->CreateSolidColorBrush(
        pal.primaryText,
        textBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.secondaryText,
        hintBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.accentText,
        checkBrush.GetAddressOf());

    // 确保文本格式作用域隔离为左对齐、垂直居中、不自动换行
    TextFormatScope menuTextScope(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);

    // 3. 绘制可见选项 (双列严格对齐 + 所见即所得字体预览 + 级联子菜单)
    for (auto& it : state.dropdownMenu.items) {
        it.rect = {};
        it.isHovered = false;
    }

    float curY = menuY + padY;
    const float labelStartX = menuX + padX + 8.0f * scale + swatchSpace + leadCheckSpace;
    const float hintStartX = labelStartX + maxLabelW + columnGap;
    const float itemRightEdge = menuX + menuW - padX - scrollBarSpace;

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> sepBrush;
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.11f) : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.09f),
        sepBrush.GetAddressOf());

    for (size_t i = startIdx; i < endIdx; ++i) {
        auto& item = state.dropdownMenu.items[i];
        if (item.isSeparator) {
            item.rect = D2D1::RectF(menuX + padX, curY, itemRightEdge, curY + sepH);
            item.isHovered = false;
            if (sepBrush) {
                const float lineY = std::floor(curY + sepH * 0.5f) + 0.5f;
                m_renderTarget->DrawLine(
                    D2D1::Point2F(menuX + padX + 4.0f * scale, lineY),
                    D2D1::Point2F(itemRightEdge - 4.0f * scale, lineY),
                    sepBrush.Get(), 1.0f * scale);
            }
            curY += sepH;
            continue;
        }

        item.rect = D2D1::RectF(menuX + padX, curY, itemRightEdge, curY + itemH);

        const bool isActiveParent = (static_cast<int>(i) == state.dropdownMenu.activeParentIndex && item.hasChildMenu);
        bool isHover = (static_cast<int>(i) == state.dropdownMenu.hoveredIndex) || isActiveParent;
        item.isHovered = isHover;

        const bool highlightPill = isHover || (!isCascadingCheckMenu && item.isSelected);
        if (highlightPill) {
            FloatingGlassBar::drawButtonPill(
                m_renderTarget.Get(), item.rect, 6.0f * scale,
                isHover, (!isCascadingCheckMenu && item.isSelected), false, false, 1.0f, isDark);
        }

        // 微型渐变色板圆球
        if (item.hasSwatch) {
            float swatchRadius = 6.0f * scale;
            float swatchCx = item.rect.left + 8.0f * scale + swatchRadius;
            float swatchCy = curY + itemH * 0.5f;

            D2D1_GRADIENT_STOP swatchStops[2];
            swatchStops[0].position = 0.0f; swatchStops[0].color = item.swatchColor1;
            swatchStops[1].position = 1.0f; swatchStops[1].color = item.swatchColor2;

            Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> scCol;
            if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(swatchStops, 2, scCol.GetAddressOf())) && scCol) {
                Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> scBrush;
                auto scProps = D2D1::LinearGradientBrushProperties(
                    D2D1::Point2F(swatchCx - swatchRadius, swatchCy - swatchRadius),
                    D2D1::Point2F(swatchCx + swatchRadius, swatchCy + swatchRadius));
                if (SUCCEEDED(m_renderTarget->CreateLinearGradientBrush(scProps, scCol.Get(), scBrush.GetAddressOf())) && scBrush) {
                    auto ellipse = D2D1::Ellipse(D2D1::Point2F(swatchCx, swatchCy), swatchRadius, swatchRadius);
                    m_renderTarget->FillEllipse(ellipse, scBrush.Get());
                    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> scBorder;
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.15f), scBorder.GetAddressOf());
                    if (scBorder) m_renderTarget->DrawEllipse(ellipse, scBorder.Get(), 1.0f);
                }
            }
        }

        // 级联设置主菜单：左侧选中对勾 (与 FocuSee 原生视觉 1:1 对齐)
        if (isCascadingCheckMenu && item.isSelected && textBrush) {
            const float ckX = item.rect.left + 13.0f * scale;
            const float ckY = curY + itemH * 0.5f;
            D2D1_POINT_2F p1{ckX - 4.2f * scale, ckY + 0.2f * scale};
            D2D1_POINT_2F p2{ckX - 1.2f * scale, ckY + 3.2f * scale};
            D2D1_POINT_2F p3{ckX + 4.8f * scale, ckY - 3.0f * scale};
            m_renderTarget->DrawLine(p1, p2, textBrush.Get(), 1.85f * scale);
            m_renderTarget->DrawLine(p2, p3, textBrush.Get(), 1.85f * scale);
        }

        // 绘制标题 Label (首列，若带 previewFontFamily 则用真实字体实时渲染预览)
        IDWriteTextFormat* labelFmt = resolvePreviewFormat(item.previewFontFamily);
        if (labelFmt && textBrush && !item.label.empty()) {
            D2D1_RECT_F textRect = D2D1::RectF(labelStartX, curY, labelStartX + maxLabelW + 4.0f * scale, curY + itemH);
            m_renderTarget->DrawText(item.label.c_str(), static_cast<UINT32>(item.label.size()),
                                     labelFmt, textRect, textBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        // 绘制副标题 Hint (次列：全列表横向绝对统一对齐，杜绝跑动与重叠)
        if (m_infoTextFormat && hintBrush && !item.hint.empty()) {
            D2D1_RECT_F hintRect = D2D1::RectF(hintStartX, curY, item.rect.right - (checkSpace - scrollBarSpace), curY + itemH);
            m_renderTarget->DrawText(item.hint.c_str(), static_cast<UINT32>(item.hint.size()),
                                     m_infoTextFormat.Get(), hintRect, hintBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        // 右侧子菜单箭头 `>` 或常规选中对勾
        if (item.hasChildMenu && hintBrush) {
            const float chevBox = 14.0f * scale;
            const float chevCx = item.rect.right - 12.0f * scale;
            const float chevCy = curY + itemH * 0.5f;
            D2D1_RECT_F chevRect = D2D1::RectF(
                chevCx - chevBox * 0.5f, chevCy - chevBox * 0.5f,
                chevCx + chevBox * 0.5f, chevCy + chevBox * 0.5f);
            CaptureVectorIcons::renderIcon(
                m_renderTarget.Get(), m_d2dFactory.Get(),
                CaptureIconId::UiChevronRight, chevRect,
                isHover ? textBrush.Get() : hintBrush.Get(), scale);
        } else if (!isCascadingCheckMenu && item.isSelected && checkBrush) {
            float ckX = item.rect.right - 14.0f * scale;
            float ckY = curY + itemH * 0.5f;
            D2D1_POINT_2F p1{ckX - 4.0f * scale, ckY};
            D2D1_POINT_2F p2{ckX - 1.0f * scale, ckY + 3.0f * scale};
            D2D1_POINT_2F p3{ckX + 5.0f * scale, ckY - 3.0f * scale};
            m_renderTarget->DrawLine(p1, p2, checkBrush.Get(), 1.8f * scale);
            m_renderTarget->DrawLine(p2, p3, checkBrush.Get(), 1.8f * scale);
        }

        curY += itemH;
    }

    // 3.5 长列表可视化微晶滚动滑块（直观提示可滚轮上下浏览全部系统字体）
    if (isScrollable && maxScrollOffset > 0) {
        const float trackX = menuX + menuW - 7.5f * scale;
        const float trackTop = menuY + padY + 4.0f * scale;
        const float trackBottom = menuY + menuH - padY - 4.0f * scale;
        const float trackH = (std::max)(24.0f * scale, trackBottom - trackTop);
        const float ratio = static_cast<float>(visibleCount) / static_cast<float>(totalCount);
        const float thumbH = (std::max)(24.0f * scale, trackH * ratio);
        const float progress = static_cast<float>(state.dropdownMenu.scrollOffset) / static_cast<float>(maxScrollOffset);
        const float thumbY = trackTop + (trackH - thumbH) * progress;

        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> trackBrush, thumbBrush;
        m_renderTarget->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f) : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.07f),
            trackBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.34f) : D2D1::ColorF(0.15f, 0.22f, 0.32f, 0.32f),
            thumbBrush.GetAddressOf());
        if (trackBrush) {
            auto tRect = D2D1::RoundedRect(D2D1::RectF(trackX, trackTop, trackX + 3.5f * scale, trackBottom), 1.75f * scale, 1.75f * scale);
            m_renderTarget->FillRoundedRectangle(tRect, trackBrush.Get());
        }
        if (thumbBrush) {
            auto thRect = D2D1::RoundedRect(D2D1::RectF(trackX, thumbY, trackX + 3.5f * scale, thumbY + thumbH), 1.75f * scale, 1.75f * scale);
            m_renderTarget->FillRoundedRectangle(thRect, thumbBrush.Get());
        }
    }

    // 4. 若当前激活了二级级联子菜单（优先向左弹出，空间不足自动向右翻转）
    state.dropdownMenu.childMenuRect = {};
    if (state.dropdownMenu.activeParentIndex >= 0 &&
        state.dropdownMenu.activeParentIndex < static_cast<int>(state.dropdownMenu.items.size())) {
        auto& parent = state.dropdownMenu.items[state.dropdownMenu.activeParentIndex];
        if (parent.hasChildMenu && !parent.childItems.empty()) {
            float maxChildW = 0.0f;
            for (const auto& ci : parent.childItems) {
                if (!ci.label.empty()) {
                    D2D1_SIZE_F csz = measureText(ci.label, m_infoTextFormat.Get());
                    if (csz.width > maxChildW) maxChildW = csz.width;
                }
            }
            float childW = (std::max)(118.0f * scale, maxChildW + 26.0f * scale + padX * 2.0f + 14.0f * scale);
            float childH = padY * 2.0f + static_cast<float>(parent.childItems.size()) * itemH;
            const float sideGap = 6.0f * scale;
            float childX = menuX - childW - sideGap;
            if (childX < minMenuX) {
                childX = menuX + menuW + sideGap;
                if (childX + childW > vp.right - edgePad) {
                    childX = (std::max)(minMenuX, vp.right - childW - edgePad);
                }
            }
            float childY = std::clamp(
                parent.rect.top - padY,
                minMenuY,
                (std::max)(minMenuY, vp.bottom - childH - edgePad));
            state.dropdownMenu.childMenuRect = D2D1::RectF(childX, childY, childX + childW, childY + childH);

            FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), state.dropdownMenu.childMenuRect, 9.0f * scale, isDark);

            float cyChild = childY + padY;
            for (size_t c = 0; c < parent.childItems.size(); ++c) {
                auto& cItem = parent.childItems[c];
                cItem.rect = D2D1::RectF(childX + padX, cyChild, childX + childW - padX, cyChild + itemH);
                const bool cHover = (static_cast<int>(c) == state.dropdownMenu.hoveredChildIndex);
                cItem.isHovered = cHover;
                if (cHover || cItem.isSelected) {
                    FloatingGlassBar::drawButtonPill(
                        m_renderTarget.Get(), cItem.rect, 6.0f * scale,
                        cHover, cItem.isSelected, false, false, 1.0f, isDark);
                }
                if (m_infoTextFormat && textBrush && !cItem.label.empty()) {
                    D2D1_RECT_F cTextRect = D2D1::RectF(
                        cItem.rect.left + 10.0f * scale, cyChild,
                        cItem.rect.right - 24.0f * scale, cyChild + itemH);
                    m_renderTarget->DrawText(
                        cItem.label.c_str(), static_cast<UINT32>(cItem.label.size()),
                        m_infoTextFormat.Get(), cTextRect,
                        (cHover || cItem.isSelected) ? textBrush.Get() : hintBrush.Get());
                }
                if (cItem.isSelected && (textBrush || checkBrush)) {
                    ID2D1Brush* ckB = textBrush ? static_cast<ID2D1Brush*>(textBrush.Get()) : static_cast<ID2D1Brush*>(checkBrush.Get());
                    const float ckX = cItem.rect.right - 13.0f * scale;
                    const float ckY = cyChild + itemH * 0.5f;
                    D2D1_POINT_2F p1{ckX - 4.2f * scale, ckY + 0.2f * scale};
                    D2D1_POINT_2F p2{ckX - 1.2f * scale, ckY + 3.2f * scale};
                    D2D1_POINT_2F p3{ckX + 4.8f * scale, ckY - 3.0f * scale};
                    m_renderTarget->DrawLine(p1, p2, ckB, 1.85f * scale);
                    m_renderTarget->DrawLine(p2, p3, ckB, 1.85f * scale);
                }
                cyChild += itemH;
            }
        }
    }
}

void CaptureRenderer::drawStylePopover(CaptureState& state) {
    if (state.stylePopover.type == StylePopoverType::None || !m_renderTarget) return;

    const float scale = resolveToolbarUiRenderScale(state);
    layoutStylePopover(state, m_renderTarget->GetSize(), scale);
    const auto& pop = state.stylePopover;
    if (pop.popupRect.right <= pop.popupRect.left || pop.popupRect.bottom <= pop.popupRect.top) return;

    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;
    const bool zh = state.toolbarLayoutChinese;
    const bool featureOn = isStylePopoverFeatureEnabled(state, pop.type);
    const bool curved = (state.activeElement && state.activeElement->tool == MarkupTool::Text)
        ? state.activeElement->isCurvedText
        : state.currentCurvedTextMode;

    // 1. 微晶玻璃浮岛面板底板
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), pop.popupRect, 11.0f * scale, isDark);

    ComPtr<ID2D1SolidColorBrush> titleBrush, mutedBrush, sepBrush, pillBgBrush, pillRimBrush;
    ComPtr<ID2D1SolidColorBrush> activeBgBrush, activeRimBrush, activeTextBrush, hoverBgBrush;
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, titleBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.secondaryText, mutedBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.divider, sepBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.065f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.045f),
        pillBgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.12f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.09f),
        pillRimBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, activeBgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentBorder, activeRimBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, activeTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.hoverBg, hoverBgBrush.GetAddressOf());

    // 2. 顶栏标题 + Apple Studio 风格拨动开关
    const std::wstring title = stylePopoverTitle(state, pop.type, zh);
    if (m_hudPrimaryFormat && titleBrush && !title.empty()) {
        TextFormatScope titleScope(m_hudPrimaryFormat.Get(),
                                   DWRITE_TEXT_ALIGNMENT_LEADING,
                                   DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                                   DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawText(title.c_str(), static_cast<UINT32>(title.size()),
                                 m_hudPrimaryFormat.Get(), pop.titleRect, titleBrush.Get(),
                                 D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    if (pop.switchTrackRect.right > pop.switchTrackRect.left) {
        const float swH = pop.switchTrackRect.bottom - pop.switchTrackRect.top;
        const float swR = swH * 0.5f;
        const auto swRR = D2D1::RoundedRect(pop.switchTrackRect, swR, swR);
        ComPtr<ID2D1SolidColorBrush> trackBr, knobBr, knobShadowBr;
        const D2D1_COLOR_F trackCol = featureOn
            ? pal.accent
            : (isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.18f)
                      : D2D1::ColorF(100.0f / 255.0f, 116.0f / 255.0f, 139.0f / 255.0f, 0.30f));
        m_renderTarget->CreateSolidColorBrush(trackCol, trackBr.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f), knobBr.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.22f), knobShadowBr.GetAddressOf());
        if (trackBr) m_renderTarget->FillRoundedRectangle(swRR, trackBr.Get());

        const float knobPad = 2.0f * scale;
        const float knobR = (std::max)(3.0f * scale, swR - knobPad);
        const float knobCx = featureOn
            ? (pop.switchTrackRect.right - knobPad - knobR)
            : (pop.switchTrackRect.left + knobPad + knobR);
        const float knobCy = (pop.switchTrackRect.top + pop.switchTrackRect.bottom) * 0.5f;
        if (knobShadowBr) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobCx, knobCy + 0.8f * scale), knobR, knobR), knobShadowBr.Get());
        }
        if (knobBr) {
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobCx, knobCy), knobR, knobR), knobBr.Get());
        }
    }

    // 3. 分隔线与子区标题
    if (pop.colorDividerY > 0.0f && sepBrush) {
        const float lineY = std::floor(pop.colorDividerY) + 0.5f;
        m_renderTarget->DrawLine(
            D2D1::Point2F(pop.popupRect.left + 12.0f * scale, lineY),
            D2D1::Point2F(pop.popupRect.right - 12.0f * scale, lineY),
            sepBrush.Get(), 1.0f * scale);
    }

    auto drawSectionCaption = [&](float yPos, const std::wstring& caption) {
        if (yPos <= 0.0f || caption.empty() || !m_infoTextFormat || !mutedBrush) return;
        const D2D1_RECT_F capRc = D2D1::RectF(
            pop.popupRect.left + 12.0f * scale, yPos,
            pop.popupRect.right - 12.0f * scale, yPos + 16.0f * scale);
        TextFormatScope capScope(m_infoTextFormat.Get(),
                                 DWRITE_TEXT_ALIGNMENT_LEADING,
                                 DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                                 DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawText(caption.c_str(), static_cast<UINT32>(caption.size()),
                                 m_infoTextFormat.Get(), capRc, mutedBrush.Get(),
                                 D2D1_DRAW_TEXT_OPTIONS_CLIP);
    };

    if (pop.type == StylePopoverType::ShapeBorder) {
        drawSectionCaption(pop.section1LabelY, tools3000::core::trWCstrFor(zh, L"线型", L"Line Style"));
        drawSectionCaption(pop.section2LabelY, tools3000::core::trWCstrFor(zh, L"粗细", L"Width"));
    } else if (pop.type == StylePopoverType::ShapeFill ||
               pop.type == StylePopoverType::TextColor ||
               pop.type == StylePopoverType::TextBoxFill) {
        drawSectionCaption(pop.section1LabelY, tools3000::core::trWCstrFor(zh, L"不透明度", L"Opacity"));
    } else if (pop.type == StylePopoverType::TextOutline) {
        drawSectionCaption(pop.section1LabelY, tools3000::core::trWCstrFor(zh, L"描边粗细", L"Outline Width"));
    } else if (pop.type == StylePopoverType::TextBoxBorder) {
        drawSectionCaption(pop.section1LabelY, tools3000::core::trWCstrFor(zh, L"线型", L"Line Style"));
        if (!curved) {
            drawSectionCaption(pop.section2LabelY, tools3000::core::trWCstrFor(zh, L"粗细", L"Width"));
            drawSectionCaption(pop.section3LabelY, tools3000::core::trWCstrFor(zh, L"圆角", L"Corner Radius"));
        }
    } else if (pop.type == StylePopoverType::EffectBrushStyle) {
        const std::wstring cap = state.effectFreehandMode
            ? std::format(L"{} · {}px",
                          tools3000::core::trWCstrFor(zh, L"笔刷粗细", L"Brush Width"),
                          pop.sliderValue)
            : std::format(L"{} · {}",
                          tools3000::core::trWCstrFor(zh, L"效果强度", L"Strength"),
                          pop.sliderValue);
        drawSectionCaption(pop.section1LabelY, cap);
    } else if (pop.type == StylePopoverType::EraserStyle) {
        const std::wstring cap = std::format(L"{} · {}px",
                                             tools3000::core::trWCstrFor(zh, L"橡皮擦半径", L"Eraser Radius"),
                                             pop.sliderValue);
        drawSectionCaption(pop.section1LabelY, cap);
    }

    // 4. 遍历绘制全部交互控件（2x5 大色块 + Auto + 彩虹自定义 + 线型/粗细/不透明度/圆角胶囊）
    for (int i = 0; i < static_cast<int>(pop.hitItems.size()); ++i) {
        const auto& it = pop.hitItems[i];
        if (it.kind == StylePopoverHitKind::EnableSwitch) continue;

        const bool isHovered = (i == pop.hoveredHitIndex) ||
            (state.currentCursor.x >= it.rect.left && state.currentCursor.x <= it.rect.right &&
             state.currentCursor.y >= it.rect.top && state.currentCursor.y <= it.rect.bottom);

        if (it.kind == StylePopoverHitKind::ColorSwatch || it.kind == StylePopoverHitKind::AutoColor) {
            const float cx = (it.rect.left + it.rect.right) * 0.5f;
            const float cy = (it.rect.top + it.rect.bottom) * 0.5f;
            const float half = (isHovered ? 12.6f : 11.4f) * scale;
            const D2D1_RECT_F sq = D2D1::RectF(cx - half, cy - half, cx + half, cy + half);
            const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(sq, 6.0f * scale, 6.0f * scale);

            if (it.kind == StylePopoverHitKind::AutoColor) {
                ComPtr<ID2D1SolidColorBrush> darkH, lightH;
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.10f, 0.13f, 0.18f, 1.0f), darkH.GetAddressOf());
                m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.98f, 0.98f, 1.0f, 1.0f), lightH.GetAddressOf());
                if (darkH && lightH) {
                    m_renderTarget->PushAxisAlignedClip(D2D1::RectF(sq.left, sq.top, cx, sq.bottom), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    m_renderTarget->FillRoundedRectangle(rr, darkH.Get());
                    m_renderTarget->PopAxisAlignedClip();
                    m_renderTarget->PushAxisAlignedClip(D2D1::RectF(cx, sq.top, sq.right, sq.bottom), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    m_renderTarget->FillRoundedRectangle(rr, lightH.Get());
                    m_renderTarget->PopAxisAlignedClip();
                }
                if (sepBrush) m_renderTarget->DrawRoundedRectangle(rr, sepBrush.Get(), 1.0f * scale);
                if (m_hudBadgeFormat && activeTextBrush) {
                    ComPtr<ID2D1SolidColorBrush> autoBadgeBr;
                    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.23f, 0.51f, 0.96f, 1.0f), autoBadgeBr.GetAddressOf());
                    TextFormatScope sc(m_hudBadgeFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                    m_renderTarget->DrawText(L"A", 1, m_hudBadgeFormat.Get(), sq,
                                             autoBadgeBr ? autoBadgeBr.Get() : activeTextBrush.Get());
                }
            } else {
                ComPtr<ID2D1SolidColorBrush> swBr;
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(it.color.r / 255.0f, it.color.g / 255.0f, it.color.b / 255.0f, 1.0f),
                    swBr.GetAddressOf());
                if (swBr) m_renderTarget->FillRoundedRectangle(rr, swBr.Get());

                const float lum = (0.299f * it.color.r + 0.587f * it.color.g + 0.114f * it.color.b) / 255.0f;
                if (lum > 0.80f || lum < 0.18f) {
                    ComPtr<ID2D1SolidColorBrush> rimBr;
                    m_renderTarget->CreateSolidColorBrush(
                        lum > 0.80f ? D2D1::ColorF(0.12f, 0.16f, 0.24f, 0.30f) : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f),
                        rimBr.GetAddressOf());
                    if (rimBr) m_renderTarget->DrawRoundedRectangle(rr, rimBr.Get(), 0.9f * scale);
                }

                if (it.isSelected) {
                    ComPtr<ID2D1SolidColorBrush> ckBr;
                    m_renderTarget->CreateSolidColorBrush(
                        lum > 0.62f ? D2D1::ColorF(0.08f, 0.10f, 0.16f, 0.96f) : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f),
                        ckBr.GetAddressOf());
                    if (ckBr) {
                        m_renderTarget->DrawLine(D2D1::Point2F(cx - 4.0f * scale, cy + 0.2f * scale),
                                                 D2D1::Point2F(cx - 1.1f * scale, cy + 3.1f * scale), ckBr.Get(), 1.9f * scale);
                        m_renderTarget->DrawLine(D2D1::Point2F(cx - 1.1f * scale, cy + 3.1f * scale),
                                                 D2D1::Point2F(cx + 4.3f * scale, cy - 2.9f * scale), ckBr.Get(), 1.9f * scale);
                    }
                }
            }

            if (it.isSelected && activeRimBrush) {
                const D2D1_RECT_F ringRc = D2D1::RectF(sq.left - 2.2f * scale, sq.top - 2.2f * scale,
                                                       sq.right + 2.2f * scale, sq.bottom + 2.2f * scale);
                m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(ringRc, 7.6f * scale, 7.6f * scale),
                                                     activeRimBrush.Get(), 1.7f * scale);
            } else if (isHovered && hoverBgBrush) {
                const D2D1_RECT_F ringRc = D2D1::RectF(sq.left - 1.8f * scale, sq.top - 1.8f * scale,
                                                       sq.right + 1.8f * scale, sq.bottom + 1.8f * scale);
                m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(ringRc, 7.2f * scale, 7.2f * scale),
                                                     pillRimBrush.Get(), 1.1f * scale);
            }
            continue;
        }

        if (it.kind == StylePopoverHitKind::CustomColor) {
            // 与前 9 枚预设色块保持 100% 统一圆角方形规格，内嵌极简贝塞尔画家调色盘（彻底去除圆方混排与丑十字）
            const float cx = (it.rect.left + it.rect.right) * 0.5f;
            const float cy = (it.rect.top + it.rect.bottom) * 0.5f;
            const float half = (isHovered ? 12.6f : 11.4f) * scale;
            const D2D1_RECT_F sq = D2D1::RectF(cx - half, cy - half, cx + half, cy + half);
            const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(sq, 6.0f * scale, 6.0f * scale);

            if (it.isSelected) {
                if (activeBgBrush) m_renderTarget->FillRoundedRectangle(rr, activeBgBrush.Get());
            } else if (isHovered) {
                if (hoverBgBrush) m_renderTarget->FillRoundedRectangle(rr, hoverBgBrush.Get());
                if (pillRimBrush) m_renderTarget->DrawRoundedRectangle(rr, pillRimBrush.Get(), 0.9f * scale);
            } else {
                if (pillBgBrush) m_renderTarget->FillRoundedRectangle(rr, pillBgBrush.Get());
                if (pillRimBrush) m_renderTarget->DrawRoundedRectangle(rr, pillRimBrush.Get(), 0.9f * scale);
            }

            drawCustomColorIndicator(m_renderTarget.Get(), sq, it.color, scale * 0.94f, isDark, it.isSelected);

            if (it.isSelected && activeRimBrush) {
                const D2D1_RECT_F ringRc = D2D1::RectF(sq.left - 2.2f * scale, sq.top - 2.2f * scale,
                                                       sq.right + 2.2f * scale, sq.bottom + 2.2f * scale);
                m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(ringRc, 7.6f * scale, 7.6f * scale),
                                                     activeRimBrush.Get(), 1.7f * scale);
            } else if (isHovered && pillRimBrush) {
                const D2D1_RECT_F ringRc = D2D1::RectF(sq.left - 1.8f * scale, sq.top - 1.8f * scale,
                                                       sq.right + 1.8f * scale, sq.bottom + 1.8f * scale);
                m_renderTarget->DrawRoundedRectangle(D2D1::RoundedRect(ringRc, 7.2f * scale, 7.2f * scale),
                                                     pillRimBrush.Get(), 1.1f * scale);
            }
            continue;
        }

        if (it.kind == StylePopoverHitKind::SliderTrack) {
            const float pad = 7.0f * scale;
            const float trackL = it.rect.left + pad;
            const float trackR = (std::max)(trackL + 1.0f, it.rect.right - pad);
            const float trackCy = (it.rect.top + it.rect.bottom) * 0.5f;
            const float trackH = 4.0f * scale;
            const float ratio = (pop.sliderMax > pop.sliderMin)
                ? std::clamp(static_cast<float>(pop.sliderValue - pop.sliderMin) /
                             static_cast<float>(pop.sliderMax - pop.sliderMin), 0.0f, 1.0f)
                : 0.0f;
            const float knobX = trackL + (trackR - trackL) * ratio;

            ComPtr<ID2D1SolidColorBrush> trkBg, trkFill, knobBr, knobRim;
            m_renderTarget->CreateSolidColorBrush(
                isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)
                       : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.14f),
                trkBg.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(pal.accent, trkFill.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), knobBr.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(pal.accentBorder, knobRim.GetAddressOf());

            if (trkBg) {
                m_renderTarget->FillRoundedRectangle(
                    D2D1::RoundedRect(D2D1::RectF(trackL, trackCy - trackH * 0.5f, trackR, trackCy + trackH * 0.5f),
                                      trackH * 0.5f, trackH * 0.5f),
                    trkBg.Get());
            }
            if (trkFill && knobX > trackL + 0.5f) {
                m_renderTarget->FillRoundedRectangle(
                    D2D1::RoundedRect(D2D1::RectF(trackL, trackCy - trackH * 0.5f, knobX, trackCy + trackH * 0.5f),
                                      trackH * 0.5f, trackH * 0.5f),
                    trkFill.Get());
            }
            const float knobR = ((isHovered || pop.isDraggingSlider) ? 7.2f : 6.2f) * scale;
            if (knobBr) {
                m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobX, trackCy), knobR, knobR), knobBr.Get());
            }
            if (knobRim) {
                m_renderTarget->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(knobX, trackCy), knobR, knobR), knobRim.Get(), 1.4f * scale);
            }
            continue;
        }

        // 胶囊选项按钮（线型 / 粗细 / 不透明度 / 圆角 / 曲线两端圆点 / 效果形态）
        const auto pillRR = D2D1::RoundedRect(it.rect, 6.0f * scale, 6.0f * scale);
        if (it.isSelected) {
            if (activeBgBrush) m_renderTarget->FillRoundedRectangle(pillRR, activeBgBrush.Get());
            if (activeRimBrush) m_renderTarget->DrawRoundedRectangle(pillRR, activeRimBrush.Get(), 1.0f * scale);
        } else {
            if (isHovered && hoverBgBrush) {
                m_renderTarget->FillRoundedRectangle(pillRR, hoverBgBrush.Get());
            } else if (pillBgBrush) {
                m_renderTarget->FillRoundedRectangle(pillRR, pillBgBrush.Get());
            }
            if (pillRimBrush) m_renderTarget->DrawRoundedRectangle(pillRR, pillRimBrush.Get(), 0.85f * scale);
        }

        ID2D1Brush* fgBrush = it.isSelected ? static_cast<ID2D1Brush*>(activeTextBrush.Get())
                                            : static_cast<ID2D1Brush*>(titleBrush.Get());
        if (it.kind == StylePopoverHitKind::LineStyleOption && fgBrush) {
            const auto ls = static_cast<LineStyle>(it.intParam);
            const auto iconId = (ls == LineStyle::Dashed) ? CaptureIconId::PropDashedLine
                              : (ls == LineStyle::Dotted) ? CaptureIconId::PropDottedLine
                              : (ls == LineStyle::DashDot) ? CaptureIconId::PropDashDotLine
                              : (ls == LineStyle::Wavy) ? CaptureIconId::PropWavyLine
                              : CaptureIconId::PropSolidLine;
            const D2D1_RECT_F iconRc = D2D1::RectF(
                it.rect.left + 2.0f * scale, it.rect.top + 1.0f * scale,
                it.rect.right - 2.0f * scale, it.rect.bottom - 1.0f * scale);
            CaptureVectorIcons::renderIcon(m_renderTarget.Get(), m_d2dFactory.Get(), iconId, iconRc, fgBrush, scale);
        } else if (it.kind == StylePopoverHitKind::CurvedDotsToggle && m_infoTextFormat && fgBrush) {
            TextFormatScope sc(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            const D2D1_RECT_F lblRc = D2D1::RectF(it.rect.left + 8.0f * scale, it.rect.top, it.rect.right - 24.0f * scale, it.rect.bottom);
            m_renderTarget->DrawText(it.label.c_str(), static_cast<UINT32>(it.label.size()),
                                     m_infoTextFormat.Get(), lblRc, fgBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            if (it.isSelected && activeTextBrush) {
                const float ckX = it.rect.right - 13.0f * scale;
                const float ckY = (it.rect.top + it.rect.bottom) * 0.5f;
                m_renderTarget->DrawLine(D2D1::Point2F(ckX - 3.8f * scale, ckY + 0.2f * scale),
                                         D2D1::Point2F(ckX - 1.0f * scale, ckY + 3.0f * scale), activeTextBrush.Get(), 1.8f * scale);
                m_renderTarget->DrawLine(D2D1::Point2F(ckX - 1.0f * scale, ckY + 3.0f * scale),
                                         D2D1::Point2F(ckX + 4.4f * scale, ckY - 2.8f * scale), activeTextBrush.Get(), 1.8f * scale);
            }
        } else if (!it.label.empty() && m_infoTextFormat && fgBrush) {
            TextFormatScope sc(m_infoTextFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawText(it.label.c_str(), static_cast<UINT32>(it.label.size()),
                                     m_infoTextFormat.Get(), it.rect, fgBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
}

} // namespace tools3000::capture
