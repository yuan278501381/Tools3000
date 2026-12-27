#include "capture/CaptureStylePopover.h"

#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureMarkupPreferences.h"
#include "capture/CaptureToolbarLayout.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <format>

namespace tools3000::capture {

namespace {

const std::array<MarkupColor, 9> kPopoverPresetColors = {{
    MarkupColor{239, 68, 68, 255},    // 珊瑚绯红 #EF4444
    MarkupColor{249, 115, 22, 255},   // 暖日橙   #F97316
    MarkupColor{245, 158, 11, 255},   // 琥珀金   #F59E0B
    MarkupColor{16, 185, 129, 255},   // 翡翠绿   #10B981
    MarkupColor{14, 165, 233, 255},   // 冰川青   #0EA5E9
    MarkupColor{59, 130, 246, 255},   // 皇家蓝   #3B82F6
    MarkupColor{139, 92, 246, 255},   // 丁香紫   #8B5CF6
    MarkupColor{255, 255, 255, 255},  // 雪瓷白   #FFFFFF
    MarkupColor{24, 24, 27, 255},     // 曜石黑   #18181B
}};

const std::array<MarkupColor, 8> kOutlinePresetColors = {{
    MarkupColor{255, 255, 255, 255},  // 雪瓷白   #FFFFFF
    MarkupColor{24, 24, 27, 255},     // 曜石黑   #18181B
    MarkupColor{239, 68, 68, 255},    // 珊瑚绯红 #EF4444
    MarkupColor{249, 115, 22, 255},   // 暖日橙   #F97316
    MarkupColor{245, 158, 11, 255},   // 琥珀金   #F59E0B
    MarkupColor{16, 185, 129, 255},   // 翡翠绿   #10B981
    MarkupColor{59, 130, 246, 255},   // 皇家蓝   #3B82F6
    MarkupColor{139, 92, 246, 255},   // 丁香紫   #8B5CF6
}};

bool sameRgb(const MarkupColor& a, const MarkupColor& b) noexcept {
    return a.r == b.r && a.g == b.g && a.b == b.b;
}

bool isActiveShapeElem(const CaptureState& state) noexcept {
    return state.activeElement &&
           (state.activeElement->tool == MarkupTool::Rectangle ||
            state.activeElement->tool == MarkupTool::Ellipse);
}

bool isActiveTextElem(const CaptureState& state) noexcept {
    return state.activeElement && state.activeElement->tool == MarkupTool::Text;
}

bool isCurvedTextActive(const CaptureState& state) noexcept {
    return isActiveTextElem(state) ? state.activeElement->isCurvedText : state.currentCurvedTextMode;
}

void syncActiveShapeElement(CaptureState& state, bool& outMarkupDirty) {
    if (!isActiveShapeElem(state)) return;
    state.markup.pushUndoSnapshot();
    state.lastCoalescedUndoElemId = 0;
    state.lastCoalescedUndoTick = 0;
    auto& el = *state.activeElement;
    const bool fillOn = state.currentFillMode;
    const bool borderOn = state.currentShapeBorderEnabled || !fillOn;
    const int bw = std::clamp(state.currentStrokeWidth, 1, 30);
    el.fill = fillOn;
    el.lineStyle = state.currentLineStyle;
    if (fillOn) {
        el.color = state.currentShapeFillColor;
        el.textOutlineColor = state.currentColor;
        el.hasCustomOutline = true;
        el.outlineThickness = borderOn ? static_cast<float>(bw) : 0.0f;
        el.thickness = static_cast<float>(bw);
    } else {
        el.color = state.currentColor;
        el.hasCustomOutline = false;
        el.textOutlineColor = MarkupColor::Auto();
        el.thickness = static_cast<float>(bw);
    }
    outMarkupDirty = true;
}

void syncActiveTextElement(CaptureState& state, bool& outMarkupDirty, const std::function<void(MarkupElement&)>& mutator) {
    if (!isActiveTextElem(state)) return;
    state.markup.pushUndoSnapshot();
    state.lastCoalescedUndoElemId = 0;
    state.lastCoalescedUndoTick = 0;
    mutator(*state.activeElement);
    state.activeElement->textRenderSize = cv::Size(0, 0);
    outMarkupDirty = true;
}

void syncChannelContextForType(CaptureState& state, StylePopoverType type) noexcept {
    switch (type) {
        case StylePopoverType::ShapeBorder:
            state.currentShapeColorChannel = 0;
            state.isEditingOutlineColor = false;
            break;
        case StylePopoverType::ShapeFill:
            state.currentShapeColorChannel = 1;
            state.isEditingOutlineColor = false;
            break;
        case StylePopoverType::TextColor:
            state.currentTextColorTarget = TextColorTarget::Text;
            state.isEditingOutlineColor = false;
            break;
        case StylePopoverType::TextOutline:
            state.currentTextColorTarget = TextColorTarget::Outline;
            state.isEditingOutlineColor = true;
            break;
        case StylePopoverType::TextBoxBorder:
            state.currentTextColorTarget = TextColorTarget::BoxBorder;
            state.isEditingOutlineColor = false;
            break;
        case StylePopoverType::TextBoxFill:
            state.currentTextColorTarget = TextColorTarget::BoxFill;
            state.isEditingOutlineColor = false;
            break;
        default:
            break;
    }
}

D2D1_RECT_F resolvePopoverAnchorRect(const CaptureState& state,
                                     const D2D1_RECT_F& anchor,
                                     float popupW,
                                     float popupH,
                                     D2D1_SIZE_F surfaceSize,
                                     float scale) {
    const float margin = 6.0f * scale;
    const float gapY = 6.0f * scale;

    const D2D1_RECT_F refRect = (anchor.right > anchor.left && anchor.bottom > anchor.top)
        ? anchor
        : ((state.secondaryToolbarRect.right > state.secondaryToolbarRect.left)
               ? state.secondaryToolbarRect
               : state.primaryToolbarRect);
    const D2D1_RECT_F vp = resolveCaptureViewportBounds(state, refRect, surfaceSize);
    const float minX = vp.left + margin;
    const float minY = vp.top + margin;
    const float maxX = (std::max)(minX, vp.right - popupW - margin);
    const float maxY = (std::max)(minY, vp.bottom - popupH - margin);

    float px = anchor.left;
    if (anchor.right <= anchor.left) {
        px = (state.secondaryToolbarRect.right > state.secondaryToolbarRect.left)
            ? state.secondaryToolbarRect.left
            : state.primaryToolbarRect.left;
    }
    px = std::clamp(px, minX, maxX);

    float combinedTop = anchor.top;
    float combinedBottom = anchor.bottom;
    bool barAboveAnchor = false;
    bool barBelowAnchor = false;
    auto inspectBar = [&](const D2D1_RECT_F& bar) {
        if (bar.right <= bar.left || bar.bottom <= bar.top) return;
        combinedTop = (std::min)(combinedTop, bar.top);
        combinedBottom = (std::max)(combinedBottom, bar.bottom);
        const bool xOverlap = (px < bar.right + 4.0f * scale) && (px + popupW > bar.left - 4.0f * scale);
        if (!xOverlap) return;
        if (bar.bottom <= anchor.top + 4.0f * scale && anchor.top - bar.bottom <= 22.0f * scale) {
            barAboveAnchor = true;
        }
        if (bar.top >= anchor.bottom - 4.0f * scale && bar.top - anchor.bottom <= 22.0f * scale) {
            barBelowAnchor = true;
        }
    };
    inspectBar(state.primaryToolbarRect);
    inspectBar(state.secondaryToolbarRect);

    float py = 0.0f;
    if (barAboveAnchor && !barBelowAnchor) {
        // 二级栏在主栏下方 -> 优先向下弹出，绝不反扑压住主工具栏
        py = combinedBottom + gapY;
        if (py + popupH > vp.bottom - margin) {
            py = combinedTop - popupH - gapY;
        }
    } else if (barBelowAnchor && !barAboveAnchor) {
        // 二级栏在主栏上方 -> 优先向上弹出，绝不压住主工具栏
        py = combinedTop - popupH - gapY;
        if (py < minY) {
            py = combinedBottom + gapY;
        }
    } else {
        py = combinedBottom + gapY;
        if (py + popupH > vp.bottom - margin) {
            py = combinedTop - popupH - gapY;
        }
    }
    py = std::clamp(py, minY, maxY);
    return D2D1::RectF(px, py, px + popupW, py + popupH);
}

}  // namespace

const std::array<MarkupColor, 9>& stylePopoverPresetColors() noexcept {
    return kPopoverPresetColors;
}

StylePopoverType resolveStylePopoverForButton(const ToolbarButton& btn, const CaptureState& /*state*/) noexcept {
    if (btn.command == ToolbarCommand::SelectColorChannel &&
        (btn.tool == MarkupTool::Rectangle || btn.tool == MarkupTool::Ellipse)) {
        return (btn.intParam == 1) ? StylePopoverType::ShapeFill : StylePopoverType::ShapeBorder;
    }
    if (btn.command == ToolbarCommand::SelectTextColorTarget) {
        switch (static_cast<TextColorTarget>(btn.intParam)) {
            case TextColorTarget::Outline:   return StylePopoverType::TextOutline;
            case TextColorTarget::BoxBorder: return StylePopoverType::TextBoxBorder;
            case TextColorTarget::BoxFill:   return StylePopoverType::TextBoxFill;
            default:                         return StylePopoverType::TextColor;
        }
    }
    if (btn.command == ToolbarCommand::CycleStrokeWidth) {
        if (btn.tool == MarkupTool::Mosaic ||
            btn.tool == MarkupTool::Blur ||
            btn.tool == MarkupTool::Inpaint) {
            return StylePopoverType::EffectBrushStyle;
        }
        if (btn.tool == MarkupTool::Eraser) {
            return StylePopoverType::EraserStyle;
        }
    }
    return StylePopoverType::None;
}

void openStylePopover(CaptureState& state,
                      StylePopoverType type,
                      const D2D1_RECT_F& anchorRect,
                      bool openedByHover) {
    if (type == StylePopoverType::None) {
        closeStylePopover(state);
        return;
    }

    // 互斥收起其他已展开弹出层，同屏严格最多只有一个弹出层
    if (state.dropdownMenu.type != DropdownType::None) {
        closeDropdownMenu(state, true);
    }
    state.sliderPopup.type = SliderPopupType::None;
    state.sliderPopup.isDragging = false;
    state.openSubmenu = SubmenuType::None;
    state.isSizeMenuOpen = false;
    state.aspectRatioPopup.reset();

    state.stylePopover.type = type;
    state.stylePopover.anchorButtonRect = anchorRect;
    state.stylePopover.hoveredHitIndex = -1;
    state.stylePopover.openedByHover = openedByHover;
    state.stylePopover.openedTick = GetTickCount();
    state.stylePopover.hitItems.clear();
    syncChannelContextForType(state, type);
    state.toolbarLayoutValid = false;
}

void closeStylePopover(CaptureState& state) {
    state.stylePopover.type = StylePopoverType::None;
    state.stylePopover.popupRect = {};
    state.stylePopover.headerRect = {};
    state.stylePopover.titleRect = {};
    state.stylePopover.switchTrackRect = {};
    state.stylePopover.sliderTrackRect = {};
    state.stylePopover.isDraggingSlider = false;
    state.stylePopover.hitItems.clear();
    state.stylePopover.hoveredHitIndex = -1;
    state.stylePopover.openedByHover = false;
    state.stylePopover.openedTick = 0;
    state.toolbarLayoutValid = false;
}

bool isStylePopoverFeatureEnabled(const CaptureState& state, StylePopoverType type) noexcept {
    switch (type) {
        case StylePopoverType::ShapeBorder: {
            const MarkupTool tool = isActiveShapeElem(state) ? state.activeElement->tool : state.currentTool;
            return state.effectiveShapeBorderEnabled(tool);
        }
        case StylePopoverType::ShapeFill: {
            const MarkupTool tool = isActiveShapeElem(state) ? state.activeElement->tool : state.currentTool;
            return state.effectiveShapeFillEnabled(tool);
        }
        case StylePopoverType::TextColor:
            return true;
        case StylePopoverType::TextOutline:
            return isActiveTextElem(state) ? state.activeElement->textOutline : state.currentTextOutline;
        case StylePopoverType::TextBoxBorder:
            if (isCurvedTextActive(state)) {
                return isActiveTextElem(state) ? state.activeElement->curvedTextShowPath : state.currentCurvedTextShowPath;
            }
            return isActiveTextElem(state) ? state.activeElement->textBoxBorder : state.currentTextBoxBorder;
        case StylePopoverType::TextBoxFill:
            return isActiveTextElem(state)
                ? (state.activeElement->textBoxFill || state.activeElement->fill)
                : (state.currentTextBoxFill || state.currentFillMode);
        default:
            return false;
    }
}

MarkupColor resolveStylePopoverActiveColor(const CaptureState& state, StylePopoverType type) noexcept {
    switch (type) {
        case StylePopoverType::ShapeBorder: {
            const MarkupTool tool = isActiveShapeElem(state) ? state.activeElement->tool : state.currentTool;
            return state.effectiveShapeBorderColor(tool);
        }
        case StylePopoverType::ShapeFill: {
            const MarkupTool tool = isActiveShapeElem(state) ? state.activeElement->tool : state.currentTool;
            return state.effectiveShapeFillColor(tool);
        }
        case StylePopoverType::TextColor:
            return (isActiveTextElem(state) && !state.activeElement->color.isAuto())
                ? state.activeElement->color
                : state.currentColor;
        case StylePopoverType::TextOutline:
            return isActiveTextElem(state)
                ? state.activeElement->textOutlineColor
                : state.currentTextOutlineColor;
        case StylePopoverType::TextBoxBorder:
            return isActiveTextElem(state)
                ? state.activeElement->textBoxBorderColor
                : state.currentTextBoxBorderColor;
        case StylePopoverType::TextBoxFill:
            return isActiveTextElem(state)
                ? state.activeElement->textBoxFillColor
                : state.currentTextBoxFillColor;
        default:
            return state.currentColor;
    }
}

std::wstring stylePopoverTitle(const CaptureState& state, StylePopoverType type, bool zh) {
    switch (type) {
        case StylePopoverType::ShapeBorder:
            return tools3000::core::trWCstrFor(zh, L"边框", L"Border");
        case StylePopoverType::ShapeFill:
            return tools3000::core::trWCstrFor(zh, L"填充", L"Fill");
        case StylePopoverType::TextColor:
            return tools3000::core::trWCstrFor(zh, L"文字颜色", L"Text Color");
        case StylePopoverType::TextOutline:
            return tools3000::core::trWCstrFor(zh, L"文字描边", L"Text Outline");
        case StylePopoverType::TextBoxBorder:
            return isCurvedTextActive(state)
                ? tools3000::core::trWCstrFor(zh, L"曲线底线", L"Curve Path")
                : tools3000::core::trWCstrFor(zh, L"文字外框", L"Text Border");
        case StylePopoverType::TextBoxFill:
            return tools3000::core::trWCstrFor(zh, L"背景填充", L"Background Fill");
        case StylePopoverType::EffectBrushStyle:
            return tools3000::core::trWCstrFor(zh, L"形态与笔刷", L"Mode & Brush");
        case StylePopoverType::EraserStyle:
            return tools3000::core::trWCstrFor(zh, L"橡皮擦半径", L"Eraser Radius");
        default:
            return L"";
    }
}

void layoutStylePopover(CaptureState& state, D2D1_SIZE_F surfaceSize, float scale) {
    auto& pop = state.stylePopover;
    pop.hitItems.clear();
    pop.popupRect = {};
    pop.headerRect = {};
    pop.titleRect = {};
    pop.switchTrackRect = {};
    pop.colorDividerY = 0.0f;
    pop.section1LabelY = 0.0f;
    pop.section2LabelY = 0.0f;
    pop.section3LabelY = 0.0f;
    pop.sliderTrackRect = {};

    if (pop.type == StylePopoverType::None || surfaceSize.width <= 0.0f || surfaceSize.height <= 0.0f) {
        return;
    }

    const float s = std::clamp(scale > 0.0f ? scale : 1.0f, 1.0f, 5.0f);
    const bool zh = state.toolbarLayoutChinese;

    // 专属无色卡微面板：马赛克/模糊/消除形态与笔刷 + 画笔局部橡皮擦半径
    if (pop.type == StylePopoverType::EffectBrushStyle || pop.type == StylePopoverType::EraserStyle) {
        const float padX = 12.0f * s;
        const float padY = 10.0f * s;
        const float popupW = (pop.type == StylePopoverType::EffectBrushStyle ? 232.0f : 216.0f) * s;
        const float innerW = popupW - padX * 2.0f;
        const float headerH = 24.0f * s;
        const float secLabelH = 16.0f * s;
        const float modeRowH = 28.0f * s;
        const float sliderH = 24.0f * s;
        const float pillRowH = 26.0f * s;
        const float secGap = 8.0f * s;

        float popupH = padY + headerH + 6.0f * s;
        if (pop.type == StylePopoverType::EffectBrushStyle) {
            popupH += modeRowH + secGap;
        }
        popupH += secLabelH + 4.0f * s + sliderH + secGap + pillRowH + padY;

        pop.popupRect = resolvePopoverAnchorRect(state, pop.anchorButtonRect, popupW, popupH, surfaceSize, s);
        const float leftX = pop.popupRect.left + padX;
        float curY = pop.popupRect.top + padY;

        pop.headerRect = D2D1::RectF(leftX, curY, leftX + innerW, curY + headerH);
        pop.titleRect = pop.headerRect;
        curY += headerH + 6.0f * s;

        auto appendPillRowLocal = [&](StylePopoverHitKind kind,
                                      const std::vector<std::pair<int, std::wstring>>& entries,
                                      int selectedIndex,
                                      float rowHeight) {
            const size_t n = entries.size();
            if (n == 0) return;
            const float pGap = 5.0f * s;
            const float pW = (innerW - pGap * static_cast<float>(n - 1)) / static_cast<float>(n);
            for (size_t i = 0; i < n; ++i) {
                const float x0 = leftX + static_cast<float>(i) * (pW + pGap);
                StylePopoverHitItem item{};
                item.kind = kind;
                item.intParam = entries[i].first;
                item.label = entries[i].second;
                item.isSelected = (static_cast<int>(i) == selectedIndex);
                item.rect = D2D1::RectF(x0, curY, x0 + pW, curY + rowHeight);
                pop.hitItems.push_back(std::move(item));
            }
            curY += rowHeight;
        };

        if (pop.type == StylePopoverType::EffectBrushStyle) {
            const std::vector<std::pair<int, std::wstring>> modeEntries = {
                {0, tools3000::core::trWCstrFor(zh, L"矩形框", L"Rectangle")},
                {1, tools3000::core::trWCstrFor(zh, L"自由涂抹", L"Freehand")},
            };
            appendPillRowLocal(StylePopoverHitKind::EffectModeOption, modeEntries,
                               state.effectFreehandMode ? 1 : 0, modeRowH);
            curY += secGap;

            pop.section1LabelY = curY;
            curY += secLabelH + 4.0f * s;

            pop.sliderMin = state.effectFreehandMode ? 8 : 2;
            pop.sliderMax = state.effectFreehandMode ? 64 : 32;
            pop.sliderValue = state.effectFreehandMode
                ? std::clamp(state.effectBrushWidth, 8, 64)
                : std::clamp(state.currentStrokeWidth, 2, 32);
            pop.sliderTrackRect = D2D1::RectF(leftX, curY, leftX + innerW, curY + sliderH);
            StylePopoverHitItem sliderItem{};
            sliderItem.kind = StylePopoverHitKind::SliderTrack;
            sliderItem.intParam = pop.sliderValue;
            sliderItem.rect = pop.sliderTrackRect;
            pop.hitItems.push_back(std::move(sliderItem));
            curY += sliderH + secGap;

            static constexpr std::array<int, 5> kFreehandSizes = {8, 16, 24, 40, 64};
            static constexpr std::array<int, 5> kBoxStrengths = {4, 8, 14, 22, 32};
            const auto& presets = state.effectFreehandMode ? kFreehandSizes : kBoxStrengths;
            std::vector<std::pair<int, std::wstring>> wEntries;
            int selIdx = -1;
            int bestDist = 999;
            for (size_t i = 0; i < presets.size(); ++i) {
                wEntries.emplace_back(presets[i], std::format(L"{}", presets[i]));
                const int d = std::abs(pop.sliderValue - presets[i]);
                if (d < bestDist) {
                    bestDist = d;
                    selIdx = static_cast<int>(i);
                }
            }
            appendPillRowLocal(StylePopoverHitKind::WidthOption, wEntries, selIdx, pillRowH);
        } else {
            pop.section1LabelY = curY;
            curY += secLabelH + 4.0f * s;

            pop.sliderMin = 8;
            pop.sliderMax = 60;
            pop.sliderValue = std::clamp(state.eraserRadius, 8, 60);
            pop.sliderTrackRect = D2D1::RectF(leftX, curY, leftX + innerW, curY + sliderH);
            StylePopoverHitItem sliderItem{};
            sliderItem.kind = StylePopoverHitKind::SliderTrack;
            sliderItem.intParam = pop.sliderValue;
            sliderItem.rect = pop.sliderTrackRect;
            pop.hitItems.push_back(std::move(sliderItem));
            curY += sliderH + secGap;

            static constexpr std::array<int, 5> kEraserRadii = {10, 18, 28, 44, 60};
            std::vector<std::pair<int, std::wstring>> rEntries;
            int selIdx = -1;
            int bestDist = 999;
            for (size_t i = 0; i < kEraserRadii.size(); ++i) {
                rEntries.emplace_back(kEraserRadii[i], std::format(L"{}", kEraserRadii[i]));
                const int d = std::abs(pop.sliderValue - kEraserRadii[i]);
                if (d < bestDist) {
                    bestDist = d;
                    selIdx = static_cast<int>(i);
                }
            }
            appendPillRowLocal(StylePopoverHitKind::WidthOption, rEntries, selIdx, pillRowH);
        }
        return;
    }

    const bool curved = isCurvedTextActive(state);
    const bool hasSwitch = (pop.type != StylePopoverType::TextColor);
    const bool featureOn = isStylePopoverFeatureEnabled(state, pop.type);
    const MarkupColor activeColor = resolveStylePopoverActiveColor(state, pop.type);

    const float padX = 12.0f * s;
    const float padY = 10.0f * s;
    const float popupW = 246.0f * s;
    const float innerW = popupW - padX * 2.0f;

    const float headerH = 26.0f * s;
    const float swatchRowH = 30.0f * s;
    const float swatchGapY = 4.0f * s;
    const float colorGridH = swatchRowH * 2.0f + swatchGapY;
    const float divGap = 18.0f * s;
    const float secLabelH = 16.0f * s;
    const float pillRowH = 26.0f * s;
    const float secGap = 8.0f * s;

    int extraSectionCount = 1;
    if (pop.type == StylePopoverType::ShapeBorder) {
        extraSectionCount = 2; // 线型 + 粗细
    } else if (pop.type == StylePopoverType::TextBoxBorder) {
        extraSectionCount = curved ? 2 : 3; // 曲线: 线型 + 端点圆点; 普通: 线型 + 粗细 + 圆角
    }

    float extraH = divGap;
    for (int idx = 0; idx < extraSectionCount; ++idx) {
        if (pop.type == StylePopoverType::TextBoxBorder && curved && idx == 1) {
            extraH += pillRowH; // 曲线端点开关整行胶囊，不需要单独小标题
        } else {
            extraH += secLabelH + 3.0f * s + pillRowH;
        }
        if (idx + 1 < extraSectionCount) {
            extraH += secGap;
        }
    }

    const float popupH = padY + headerH + 8.0f * s + colorGridH + extraH + padY;
    pop.popupRect = resolvePopoverAnchorRect(state, pop.anchorButtonRect, popupW, popupH, surfaceSize, s);

    const float leftX = pop.popupRect.left + padX;
    float curY = pop.popupRect.top + padY;

    // 1. 顶栏：左侧属性标题 + 右侧精致瘦身 ON/OFF 拨动开关（32x18 与主工具栏轻盈体量协调一致）
    pop.headerRect = D2D1::RectF(leftX, curY, leftX + innerW, curY + headerH);
    const float swW = 32.0f * s;
    const float swH = 18.0f * s;
    if (hasSwitch) {
        pop.titleRect = D2D1::RectF(leftX, curY, leftX + innerW - swW - 8.0f * s, curY + headerH);
        const float swY = curY + (headerH - swH) * 0.5f;
        pop.switchTrackRect = D2D1::RectF(leftX + innerW - swW, swY, leftX + innerW, swY + swH);
        StylePopoverHitItem swItem{};
        swItem.kind = StylePopoverHitKind::EnableSwitch;
        swItem.isSelected = featureOn;
        // 将整个右上区域包含进开关热区，方便轻松一键点切
        swItem.rect = D2D1::RectF(pop.switchTrackRect.left - 8.0f * s, curY, leftX + innerW + 2.0f * s, curY + headerH);
        pop.hitItems.push_back(std::move(swItem));
    } else {
        pop.titleRect = pop.headerRect;
    }

    curY += headerH + 8.0f * s;

    // 2. 颜色区：2 行 x 5 列饱满大色卡（每格约 38x30，零空位严丝合缝）
    constexpr int kCols = 5;
    const float colGap = 5.0f * s;
    const float cellW = (innerW - colGap * (kCols - 1)) / static_cast<float>(kCols);

    auto pushColorCell = [&](int slotIdx, StylePopoverHitKind kind, const MarkupColor& col, bool selected) {
        const int row = slotIdx / kCols;
        const int colIdx = slotIdx % kCols;
        const float cx0 = leftX + static_cast<float>(colIdx) * (cellW + colGap);
        const float cy0 = curY + static_cast<float>(row) * (swatchRowH + swatchGapY);
        StylePopoverHitItem item{};
        item.kind = kind;
        item.intParam = slotIdx;
        item.color = col;
        item.isSelected = selected;
        item.rect = D2D1::RectF(cx0, cy0, cx0 + cellW, cy0 + swatchRowH);
        pop.hitItems.push_back(std::move(item));
    };

    if (pop.type == StylePopoverType::TextOutline) {
        bool matchedPreset = featureOn && activeColor.isAuto();
        pushColorCell(0, StylePopoverHitKind::AutoColor, MarkupColor::Auto(),
                      featureOn && activeColor.isAuto());
        for (size_t i = 0; i < kOutlinePresetColors.size(); ++i) {
            const auto& c = kOutlinePresetColors[i];
            const bool sel = featureOn && !activeColor.isAuto() && sameRgb(activeColor, c);
            if (sel) matchedPreset = true;
            pushColorCell(static_cast<int>(i + 1), StylePopoverHitKind::ColorSwatch, c, sel);
        }
        const bool customSelected = featureOn && !activeColor.isAuto() && !matchedPreset;
        pushColorCell(9, StylePopoverHitKind::CustomColor,
                      activeColor.isAuto() ? MarkupColor::White() : activeColor, customSelected);
    } else {
        bool matchedPreset = false;
        for (size_t i = 0; i < kPopoverPresetColors.size(); ++i) {
            const auto& c = kPopoverPresetColors[i];
            const bool sel = featureOn && !activeColor.isAuto() && sameRgb(activeColor, c);
            if (sel) matchedPreset = true;
            pushColorCell(static_cast<int>(i), StylePopoverHitKind::ColorSwatch, c, sel);
        }
        const bool customSelected = featureOn && !activeColor.isAuto() && !matchedPreset;
        pushColorCell(9, StylePopoverHitKind::CustomColor, activeColor, customSelected);
    }

    curY += colorGridH;
    pop.colorDividerY = curY + divGap * 0.5f;
    curY += divGap;

    auto appendPillRow = [&](StylePopoverHitKind kind,
                             const std::vector<std::pair<int, std::wstring>>& entries,
                             int selectedIndex) {
        const size_t n = entries.size();
        if (n == 0) return;
        const float pGap = 4.0f * s;
        const float pW = (innerW - pGap * static_cast<float>(n - 1)) / static_cast<float>(n);
        for (size_t i = 0; i < n; ++i) {
            const float x0 = leftX + static_cast<float>(i) * (pW + pGap);
            StylePopoverHitItem item{};
            item.kind = kind;
            item.intParam = entries[i].first;
            item.label = entries[i].second;
            item.isSelected = (static_cast<int>(i) == selectedIndex);
            item.rect = D2D1::RectF(x0, curY, x0 + pW, curY + pillRowH);
            pop.hitItems.push_back(std::move(item));
        }
        curY += pillRowH;
    };

    // 3. 专属精调区
    if (pop.type == StylePopoverType::ShapeBorder) {
        const LineStyle curLs = isActiveShapeElem(state) ? state.activeElement->lineStyle : state.currentLineStyle;
        const int curBw = state.effectiveShapeBorderWidth(isActiveShapeElem(state) ? state.activeElement->tool : state.currentTool);

        pop.section1LabelY = curY;
        curY += secLabelH + 3.0f * s;
        const std::vector<std::pair<int, std::wstring>> lineEntries = {
            {static_cast<int>(LineStyle::Solid), L""},
            {static_cast<int>(LineStyle::Dashed), L""},
            {static_cast<int>(LineStyle::Dotted), L""},
            {static_cast<int>(LineStyle::DashDot), L""},
            {static_cast<int>(LineStyle::Wavy), L""},
        };
        int selLs = -1;
        for (size_t i = 0; i < lineEntries.size(); ++i) {
            if (featureOn && lineEntries[i].first == static_cast<int>(curLs)) selLs = static_cast<int>(i);
        }
        appendPillRow(StylePopoverHitKind::LineStyleOption, lineEntries, selLs);

        curY += secGap;
        pop.section2LabelY = curY;
        curY += secLabelH + 3.0f * s;
        static constexpr std::array<int, 5> kShapeWidths = {1, 2, 4, 6, 10};
        std::vector<std::pair<int, std::wstring>> wEntries;
        int selW = -1;
        int bestDist = 999;
        for (size_t i = 0; i < kShapeWidths.size(); ++i) {
            wEntries.emplace_back(kShapeWidths[i], std::format(L"{}", kShapeWidths[i]));
            if (featureOn) {
                const int d = std::abs(curBw - kShapeWidths[i]);
                if (d < bestDist) {
                    bestDist = d;
                    selW = static_cast<int>(i);
                }
            }
        }
        appendPillRow(StylePopoverHitKind::WidthOption, wEntries, selW);
    } else if (pop.type == StylePopoverType::ShapeFill ||
               pop.type == StylePopoverType::TextColor ||
               pop.type == StylePopoverType::TextBoxFill) {
        const int curAlpha = (activeColor.a > 0) ? static_cast<int>(activeColor.a) : 255;
        const int curPct = static_cast<int>(std::lround(static_cast<float>(curAlpha) * 100.0f / 255.0f));
        pop.section1LabelY = curY;
        curY += secLabelH + 3.0f * s;
        static constexpr std::array<int, 5> kOpacities = {20, 40, 60, 80, 100};
        std::vector<std::pair<int, std::wstring>> opEntries;
        int selOp = -1;
        int bestDist = 999;
        for (size_t i = 0; i < kOpacities.size(); ++i) {
            opEntries.emplace_back(kOpacities[i], std::format(L"{}%", kOpacities[i]));
            if (featureOn) {
                const int d = std::abs(curPct - kOpacities[i]);
                if (d < bestDist) {
                    bestDist = d;
                    selOp = static_cast<int>(i);
                }
            }
        }
        appendPillRow(StylePopoverHitKind::OpacityOption, opEntries, selOp);
    } else if (pop.type == StylePopoverType::TextOutline) {
        const int curOw = (isActiveTextElem(state) && state.activeElement->hasCustomOutline)
            ? std::clamp(static_cast<int>(std::lround(state.activeElement->outlineThickness)), 1, 8)
            : std::clamp(state.currentOutlineWidth, 1, 8);
        pop.section1LabelY = curY;
        curY += secLabelH + 3.0f * s;
        static constexpr std::array<int, 4> kOutlineWidths = {1, 2, 3, 4};
        std::vector<std::pair<int, std::wstring>> owEntries;
        int selOw = -1;
        for (size_t i = 0; i < kOutlineWidths.size(); ++i) {
            owEntries.emplace_back(kOutlineWidths[i], std::format(L"{}px", kOutlineWidths[i]));
            if (featureOn) {
                if ((i == 0 && curOw <= 1) ||
                    (i == 1 && curOw == 2) ||
                    (i == 2 && curOw == 3) ||
                    (i == 3 && curOw >= 4)) {
                    selOw = static_cast<int>(i);
                }
            }
        }
        appendPillRow(StylePopoverHitKind::WidthOption, owEntries, selOw);
    } else if (pop.type == StylePopoverType::TextBoxBorder) {
        const LineStyle curLs = curved
            ? (isActiveTextElem(state) ? state.activeElement->curvedTextPathStyle : state.currentCurvedTextPathStyle)
            : (isActiveTextElem(state) ? state.activeElement->textBoxBorderStyle : state.currentTextBoxBorderStyle);

        pop.section1LabelY = curY;
        curY += secLabelH + 3.0f * s;
        const std::vector<std::pair<int, std::wstring>> lineEntries = {
            {static_cast<int>(LineStyle::Solid), L""},
            {static_cast<int>(LineStyle::Dashed), L""},
            {static_cast<int>(LineStyle::Dotted), L""},
            {static_cast<int>(LineStyle::DashDot), L""},
        };
        int selLs = -1;
        for (size_t i = 0; i < lineEntries.size(); ++i) {
            if (featureOn && lineEntries[i].first == static_cast<int>(curLs)) selLs = static_cast<int>(i);
        }
        appendPillRow(StylePopoverHitKind::LineStyleOption, lineEntries, selLs);

        curY += secGap;
        if (curved) {
            const bool dotsOn = isActiveTextElem(state)
                ? state.activeElement->curvedTextShowEndDots
                : state.currentCurvedTextShowEndDots;
            StylePopoverHitItem dotItem{};
            dotItem.kind = StylePopoverHitKind::CurvedDotsToggle;
            dotItem.isSelected = dotsOn;
            dotItem.label = tools3000::core::trWCstrFor(zh, L"两端实心圆点", L"Endpoint Dots");
            dotItem.rect = D2D1::RectF(leftX, curY, leftX + innerW, curY + pillRowH);
            pop.hitItems.push_back(std::move(dotItem));
            curY += pillRowH;
        } else {
            const int curBw = static_cast<int>(std::lround(
                isActiveTextElem(state) ? state.activeElement->textBoxBorderWidth : state.currentTextBoxBorderWidth));
            pop.section2LabelY = curY;
            curY += secLabelH + 3.0f * s;
            static constexpr std::array<int, 4> kBoxWidths = {1, 2, 3, 5};
            std::vector<std::pair<int, std::wstring>> bwEntries;
            int selBw = -1;
            int bestBwDist = 999;
            for (size_t i = 0; i < kBoxWidths.size(); ++i) {
                bwEntries.emplace_back(kBoxWidths[i], std::format(L"{}px", kBoxWidths[i]));
                if (featureOn) {
                    const int d = std::abs(curBw - kBoxWidths[i]);
                    if (d < bestBwDist) {
                        bestBwDist = d;
                        selBw = static_cast<int>(i);
                    }
                }
            }
            appendPillRow(StylePopoverHitKind::WidthOption, bwEntries, selBw);

            curY += secGap;
            const int curRad = static_cast<int>(std::lround(
                isActiveTextElem(state) ? state.activeElement->textBoxCornerRadius : state.currentTextBoxCornerRadius));
            pop.section3LabelY = curY;
            curY += secLabelH + 3.0f * s;
            static constexpr std::array<int, 4> kBoxRadii = {0, 4, 8, 12};
            std::vector<std::pair<int, std::wstring>> radEntries;
            int selRad = -1;
            int bestRadDist = 999;
            for (size_t i = 0; i < kBoxRadii.size(); ++i) {
                radEntries.emplace_back(kBoxRadii[i], std::format(L"{}", kBoxRadii[i]));
                if (featureOn) {
                    const int d = std::abs(curRad - kBoxRadii[i]);
                    if (d < bestRadDist) {
                        bestRadDist = d;
                        selRad = static_cast<int>(i);
                    }
                }
            }
            appendPillRow(StylePopoverHitKind::RadiusOption, radEntries, selRad);
        }
    }
}

int hitTestStylePopover(const CaptureState& state, float x, float y) noexcept {
    if (state.stylePopover.type == StylePopoverType::None) return -1;
    const auto& items = state.stylePopover.hitItems;
    for (int i = 0; i < static_cast<int>(items.size()); ++i) {
        const auto& r = items[i].rect;
        if (r.right > r.left && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) {
            return i;
        }
    }
    return -1;
}

StylePopoverCommitResult applyStylePopoverItem(CaptureState& state, int hitIndex, bool& outMarkupDirty) {
    outMarkupDirty = false;
    const auto type = state.stylePopover.type;
    if (type == StylePopoverType::None ||
        hitIndex < 0 ||
        hitIndex >= static_cast<int>(state.stylePopover.hitItems.size())) {
        return StylePopoverCommitResult::None;
    }

    const StylePopoverHitItem item = state.stylePopover.hitItems[hitIndex];
    const bool zh = tools3000::core::isUiLanguageChinese();
    const bool curved = isCurvedTextActive(state);
    syncChannelContextForType(state, type);

    if (item.kind == StylePopoverHitKind::CustomColor) {
        return StylePopoverCommitResult::RequestCustomColor;
    }

    switch (item.kind) {
        case StylePopoverHitKind::EnableSwitch: {
            const bool curOn = isStylePopoverFeatureEnabled(state, type);
            const bool nextOn = !curOn;
            const MarkupTool shapeTool = isActiveShapeElem(state) ? state.activeElement->tool : state.currentTool;
            if (type == StylePopoverType::ShapeBorder) {
                state.currentShapeBorderEnabled = nextOn;
                if (!nextOn && !state.currentFillMode) {
                    // 防双关隐形保护：关闭边框时自动保底开启填充
                    state.currentFillMode = true;
                    state.loupeToastUntil = GetTickCount() + 1800;
                    state.loupeToastMessage = tools3000::core::trWCstrFor(
                        zh, L"已关闭边框，自动开启填充以防图形隐形", L"Border OFF · Fill auto-enabled");
                } else {
                    state.loupeToastUntil = GetTickCount() + 1300;
                    state.loupeToastMessage = nextOn
                        ? tools3000::core::trWCstrFor(zh, L"图形边框已开启", L"Shape Border ON")
                        : tools3000::core::trWCstrFor(zh, L"图形边框已关闭", L"Shape Border OFF");
                }
                state.saveFillStyleForTool(shapeTool);
                syncActiveShapeElement(state, outMarkupDirty);
            } else if (type == StylePopoverType::ShapeFill) {
                state.currentFillMode = nextOn;
                if (!nextOn && !state.currentShapeBorderEnabled) {
                    // 防双关隐形保护：关闭填充时自动保底开启边框
                    state.currentShapeBorderEnabled = true;
                    state.loupeToastUntil = GetTickCount() + 1800;
                    state.loupeToastMessage = tools3000::core::trWCstrFor(
                        zh, L"已关闭填充，自动开启边框以防图形隐形", L"Fill OFF · Border auto-enabled");
                } else {
                    state.loupeToastUntil = GetTickCount() + 1300;
                    state.loupeToastMessage = nextOn
                        ? tools3000::core::trWCstrFor(zh, L"图形填充已开启", L"Shape Fill ON")
                        : tools3000::core::trWCstrFor(zh, L"图形填充已关闭", L"Shape Fill OFF");
                }
                state.saveFillStyleForTool(shapeTool);
                syncActiveShapeElement(state, outMarkupDirty);
            } else if (type == StylePopoverType::TextOutline) {
                state.currentTextOutline = nextOn;
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textOutline = nextOn;
                    el.textOutlineColor = state.currentTextOutlineColor;
                });
                state.loupeToastUntil = GetTickCount() + 1300;
                state.loupeToastMessage = nextOn
                    ? tools3000::core::trWCstrFor(zh, L"文字描边已开启", L"Text Outline ON")
                    : tools3000::core::trWCstrFor(zh, L"文字描边已关闭", L"Text Outline OFF");
            } else if (type == StylePopoverType::TextBoxBorder) {
                if (curved) {
                    state.currentCurvedTextShowPath = nextOn;
                    syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                        el.curvedTextShowPath = nextOn;
                        el.textBoxBorderColor = state.currentTextBoxBorderColor;
                    });
                    state.loupeToastUntil = GetTickCount() + 1300;
                    state.loupeToastMessage = nextOn
                        ? tools3000::core::trWCstrFor(zh, L"曲线底线已显示", L"Curve Path Shown")
                        : tools3000::core::trWCstrFor(zh, L"曲线底线已隐藏", L"Curve Path Hidden");
                } else {
                    state.currentTextBoxBorder = nextOn;
                    syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                        el.textBoxBorder = nextOn;
                        el.textBoxBorderColor = state.currentTextBoxBorderColor;
                    });
                    state.loupeToastUntil = GetTickCount() + 1300;
                    state.loupeToastMessage = nextOn
                        ? tools3000::core::trWCstrFor(zh, L"文字外框已开启", L"Text Border ON")
                        : tools3000::core::trWCstrFor(zh, L"文字外框已关闭", L"Text Border OFF");
                }
            } else if (type == StylePopoverType::TextBoxFill) {
                state.currentTextBoxFill = nextOn;
                if (nextOn) state.currentFillMode = false;
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textBoxFill = nextOn;
                    el.textBoxFillColor = state.currentTextBoxFillColor;
                    if (nextOn) el.fill = false;
                });
                state.loupeToastUntil = GetTickCount() + 1300;
                state.loupeToastMessage = nextOn
                    ? tools3000::core::trWCstrFor(zh, L"文字背景填充已开启", L"Text Fill ON")
                    : tools3000::core::trWCstrFor(zh, L"文字背景填充已关闭", L"Text Fill OFF");
            }
            break;
        }

        case StylePopoverHitKind::AutoColor: {
            if (type == StylePopoverType::TextOutline) {
                state.currentTextOutline = true;
                state.currentTextOutlineColor = MarkupColor::Auto();
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textOutline = true;
                    el.textOutlineColor = MarkupColor::Auto();
                });
            }
            break;
        }

        case StylePopoverHitKind::ColorSwatch: {
            // 保留当前已调不透明度（仅切换 RGB 时不意外重置用户刚设的半透明）
            const MarkupColor curCol = resolveStylePopoverActiveColor(state, type);
            const uint8_t keepA = (!curCol.isAuto() && curCol.a > 0) ? curCol.a : 255;
            const MarkupColor newCol{item.color.r, item.color.g, item.color.b, keepA};

            if (type == StylePopoverType::ShapeBorder) {
                state.currentColor = newCol;
                state.currentShapeBorderEnabled = true;
                state.saveCurrentToToolFamily(state.currentTool);
                syncActiveShapeElement(state, outMarkupDirty);
            } else if (type == StylePopoverType::ShapeFill) {
                const MarkupTool shapeTool = isActiveShapeElem(state) ? state.activeElement->tool : state.currentTool;
                state.currentShapeFillColor = newCol;
                state.currentFillMode = true;
                state.saveFillStyleForTool(shapeTool);
                syncActiveShapeElement(state, outMarkupDirty);
            } else if (type == StylePopoverType::TextColor) {
                state.currentColor = newCol;
                state.saveCurrentToToolFamily(MarkupTool::Text);
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.color = newCol;
                });
            } else if (type == StylePopoverType::TextOutline) {
                state.currentTextOutline = true;
                state.currentTextOutlineColor = MarkupColor{item.color.r, item.color.g, item.color.b, 255};
                if (state.currentOutlineWidth <= 0) state.currentOutlineWidth = 2;
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textOutline = true;
                    el.textOutlineColor = state.currentTextOutlineColor;
                    el.hasCustomOutline = true;
                    if (el.outlineThickness <= 0.05f) {
                        el.outlineThickness = static_cast<float>(state.currentOutlineWidth);
                    }
                });
            } else if (type == StylePopoverType::TextBoxBorder) {
                state.currentTextBoxBorderColor = MarkupColor{item.color.r, item.color.g, item.color.b, 255};
                if (curved) {
                    state.currentCurvedTextShowPath = true;
                } else {
                    state.currentTextBoxBorder = true;
                }
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textBoxBorderColor = state.currentTextBoxBorderColor;
                    if (el.isCurvedText) el.curvedTextShowPath = true;
                    else el.textBoxBorder = true;
                });
            } else if (type == StylePopoverType::TextBoxFill) {
                state.currentTextBoxFill = true;
                state.currentTextBoxFillColor = newCol;
                state.currentFillMode = false;
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textBoxFill = true;
                    el.textBoxFillColor = newCol;
                    el.fill = false;
                });
            }
            break;
        }

        case StylePopoverHitKind::LineStyleOption: {
            const auto ls = static_cast<LineStyle>(std::clamp(item.intParam, 0, 4));
            if (type == StylePopoverType::ShapeBorder) {
                const MarkupTool shapeTool = isActiveShapeElem(state) ? state.activeElement->tool : state.currentTool;
                state.currentLineStyle = ls;
                state.currentShapeBorderEnabled = true;
                state.saveFillStyleForTool(shapeTool);
                syncActiveShapeElement(state, outMarkupDirty);
            } else if (type == StylePopoverType::TextBoxBorder) {
                const auto boxLs = static_cast<LineStyle>(std::clamp(item.intParam, 0, 3));
                if (curved) {
                    state.currentCurvedTextShowPath = true;
                    state.currentCurvedTextPathStyle = boxLs;
                    syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                        el.curvedTextShowPath = true;
                        el.curvedTextPathStyle = boxLs;
                    });
                } else {
                    state.currentTextBoxBorder = true;
                    state.currentTextBoxBorderStyle = boxLs;
                    syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                        el.textBoxBorder = true;
                        el.textBoxBorderStyle = boxLs;
                    });
                }
            }
            break;
        }

        case StylePopoverHitKind::WidthOption: {
            if (type == StylePopoverType::ShapeBorder) {
                const int bw = std::clamp(item.intParam, 1, 30);
                state.currentStrokeWidth = bw;
                state.currentShapeBorderWidth = bw;
                state.currentShapeBorderEnabled = true;
                state.saveCurrentToToolFamily(state.currentTool);
                syncActiveShapeElement(state, outMarkupDirty);
            } else if (type == StylePopoverType::TextOutline) {
                const int ow = std::clamp(item.intParam, 1, 8);
                state.currentOutlineWidth = ow;
                state.currentTextOutline = true;
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textOutline = true;
                    el.hasCustomOutline = true;
                    el.outlineThickness = static_cast<float>(ow);
                });
            } else if (type == StylePopoverType::TextBoxBorder) {
                const float bw = static_cast<float>(std::clamp(item.intParam, 1, 8));
                state.currentTextBoxBorder = true;
                state.currentTextBoxBorderWidth = bw;
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textBoxBorder = true;
                    el.textBoxBorderWidth = bw;
                });
            } else if (type == StylePopoverType::EffectBrushStyle) {
                if (state.effectFreehandMode) {
                    const int bw = std::clamp(item.intParam, 8, 64);
                    state.effectBrushWidth = bw;
                    state.stylePopover.sliderValue = bw;
                    if (state.activeElement && state.activeElement->isFreehandMask &&
                        (state.activeElement->tool == MarkupTool::Mosaic ||
                         state.activeElement->tool == MarkupTool::Blur ||
                         state.activeElement->tool == MarkupTool::Inpaint)) {
                        state.markup.pushUndoSnapshot();
                        state.activeElement->thickness = static_cast<float>(bw);
                        state.markup.invalidateFilterAndUnderlayCache();
                        outMarkupDirty = true;
                    }
                } else {
                    const int strength = std::clamp(item.intParam, 2, 32);
                    state.currentStrokeWidth = strength;
                    state.stylePopover.sliderValue = strength;
                    state.saveCurrentToToolFamily(state.currentTool);
                    if (state.activeElement &&
                        (state.activeElement->tool == MarkupTool::Mosaic ||
                         state.activeElement->tool == MarkupTool::Blur ||
                         state.activeElement->tool == MarkupTool::Inpaint)) {
                        state.markup.pushUndoSnapshot();
                        if (state.activeElement->tool == MarkupTool::Mosaic) {
                            state.activeElement->mosaicBlockSize = (std::max)(4, strength * 2);
                        } else if (state.activeElement->tool == MarkupTool::Blur) {
                            state.activeElement->mosaicBlockSize = (std::max)(3, strength * 3 + 1);
                        } else {
                            state.activeElement->inpaintRadius = std::clamp(strength, 1, 32);
                        }
                        state.markup.invalidateFilterAndUnderlayCache();
                        outMarkupDirty = true;
                    }
                }
            } else if (type == StylePopoverType::EraserStyle) {
                const int rad = std::clamp(item.intParam, 8, 60);
                state.eraserRadius = rad;
                state.stylePopover.sliderValue = rad;
            }
            break;
        }

        case StylePopoverHitKind::EffectModeOption: {
            if (type == StylePopoverType::EffectBrushStyle) {
                const bool wantFreehand = (item.intParam != 0);
                state.applyEffectFreehandMode(wantFreehand);
                state.loupeToastUntil = GetTickCount() + 1300;
                state.loupeToastMessage = wantFreehand
                    ? tools3000::core::trWCstrFor(zh, L"已切换为自由画笔涂抹", L"Switched to Freehand Brush")
                    : tools3000::core::trWCstrFor(zh, L"已切换为矩形框选", L"Switched to Rectangle Box");
            }
            break;
        }

        case StylePopoverHitKind::SliderTrack: {
            break;
        }

        case StylePopoverHitKind::OpacityOption: {
            const int pct = std::clamp(item.intParam, 10, 100);
            const uint8_t alpha = static_cast<uint8_t>(std::clamp(static_cast<int>(std::lround(pct * 255.0f / 100.0f)), 26, 255));
            if (type == StylePopoverType::ShapeFill) {
                const MarkupTool shapeTool = isActiveShapeElem(state) ? state.activeElement->tool : state.currentTool;
                state.currentShapeFillColor.a = alpha;
                state.currentFillMode = true;
                state.saveFillStyleForTool(shapeTool);
                syncActiveShapeElement(state, outMarkupDirty);
            } else if (type == StylePopoverType::TextColor) {
                state.currentColor.a = alpha;
                state.saveCurrentToToolFamily(MarkupTool::Text);
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.color.a = alpha;
                });
            } else if (type == StylePopoverType::TextBoxFill) {
                state.currentTextBoxFill = true;
                state.currentTextBoxFillColor.a = alpha;
                state.currentFillMode = false;
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textBoxFill = true;
                    el.textBoxFillColor.a = alpha;
                    el.fill = false;
                });
            }
            break;
        }

        case StylePopoverHitKind::RadiusOption: {
            if (type == StylePopoverType::TextBoxBorder) {
                const float rad = static_cast<float>(std::clamp(item.intParam, 0, 24));
                state.currentTextBoxBorder = true;
                state.currentTextBoxCornerRadius = rad;
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.textBoxBorder = true;
                    el.textBoxCornerRadius = rad;
                });
            }
            break;
        }

        case StylePopoverHitKind::CurvedDotsToggle: {
            if (type == StylePopoverType::TextBoxBorder && curved) {
                state.currentCurvedTextShowEndDots = !state.currentCurvedTextShowEndDots;
                state.currentCurvedTextShowPath = true;
                syncActiveTextElement(state, outMarkupDirty, [&](MarkupElement& el) {
                    el.curvedTextShowPath = true;
                    el.curvedTextShowEndDots = state.currentCurvedTextShowEndDots;
                });
            }
            break;
        }

        default:
            return StylePopoverCommitResult::None;
    }

    saveUserMarkupPreferences(state);
    state.toolbarLayoutValid = false;
    return StylePopoverCommitResult::Applied;
}

bool applyStylePopoverSliderAtX(CaptureState& state, float x, bool& outMarkupDirty) {
    outMarkupDirty = false;
    auto& pop = state.stylePopover;
    if (pop.type != StylePopoverType::EffectBrushStyle &&
        pop.type != StylePopoverType::EraserStyle) {
        return false;
    }
    const float trackW = pop.sliderTrackRect.right - pop.sliderTrackRect.left;
    if (trackW <= 4.0f || pop.sliderMax <= pop.sliderMin) {
        return false;
    }

    const float pad = 7.0f * (state.dpiScale > 0.0f ? state.dpiScale : 1.0f);
    const float usableL = pop.sliderTrackRect.left + pad;
    const float usableR = (std::max)(usableL + 1.0f, pop.sliderTrackRect.right - pad);
    const float ratio = std::clamp((x - usableL) / (usableR - usableL), 0.0f, 1.0f);
    const int newVal = std::clamp(
        pop.sliderMin + static_cast<int>(std::lround(ratio * static_cast<float>(pop.sliderMax - pop.sliderMin))),
        pop.sliderMin, pop.sliderMax);

    if (newVal == pop.sliderValue) {
        return false;
    }
    pop.sliderValue = newVal;

    if (pop.type == StylePopoverType::EraserStyle) {
        state.eraserRadius = newVal;
    } else if (state.effectFreehandMode) {
        state.effectBrushWidth = newVal;
        if (state.activeElement && state.activeElement->isFreehandMask &&
            (state.activeElement->tool == MarkupTool::Mosaic ||
             state.activeElement->tool == MarkupTool::Blur ||
             state.activeElement->tool == MarkupTool::Inpaint)) {
            state.activeElement->thickness = static_cast<float>(newVal);
            state.markup.invalidateFilterAndUnderlayCache();
            outMarkupDirty = true;
        }
    } else {
        state.currentStrokeWidth = newVal;
        state.saveCurrentToToolFamily(state.currentTool);
        if (state.activeElement &&
            (state.activeElement->tool == MarkupTool::Mosaic ||
             state.activeElement->tool == MarkupTool::Blur ||
             state.activeElement->tool == MarkupTool::Inpaint)) {
            if (state.activeElement->tool == MarkupTool::Mosaic) {
                state.activeElement->mosaicBlockSize = (std::max)(4, newVal * 2);
            } else if (state.activeElement->tool == MarkupTool::Blur) {
                state.activeElement->mosaicBlockSize = (std::max)(3, newVal * 3 + 1);
            } else {
                state.activeElement->inpaintRadius = std::clamp(newVal, 1, 32);
            }
            state.markup.invalidateFilterAndUnderlayCache();
            outMarkupDirty = true;
        }
    }
    state.toolbarLayoutValid = false;
    return true;
}

}  // namespace tools3000::capture
