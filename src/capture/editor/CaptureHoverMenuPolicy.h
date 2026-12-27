#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTURE_HOVER_MENU_POLICY_H
#define TOOLS3000_CAPTURE_CAPTURE_HOVER_MENU_POLICY_H

#include "capture/core/CaptureState.h"
#include "capture/editor/CaptureStylePopover.h"
#include "capture/core/HudAvoidanceEngine.h"

#include <algorithm>
#include <array>
#include <vector>

namespace tools3000::capture {

/// 多项二级菜单悬停自动展开与安全走廊定时常量（单一事实源）
struct HoverMenuTiming {
    static constexpr UINT kOpenDelayMs = 95;       // 无菜单展开时防误扫轻延迟
    static constexpr UINT kCloseDelayMs = 180;     // 移出安全走廊后的优雅收起缓冲
    static constexpr DWORD kClickGuardMs = 450;    // 悬停刚打开 450ms 内点击原按钮视为「确认锁定」而非反手闪关
};

/// 判定某工具栏按钮是否属于「多项二级菜单 / 专属属性微面板」（支持鼠标移过即显、移出即隐）
inline bool isHoverExpandableToolbarButton(const ToolbarButton& btn, const CaptureState& state) noexcept {
    switch (btn.command) {
        case ToolbarCommand::SelectColorChannel:
            return (btn.tool == MarkupTool::Rectangle || btn.tool == MarkupTool::Ellipse);
        case ToolbarCommand::SelectTextColorTarget:
            return true;
        case ToolbarCommand::ToggleLineStyleDropdown:
        case ToolbarCommand::ToggleArrowStyleDropdown:
        case ToolbarCommand::ToggleStartCapDropdown:
        case ToolbarCommand::ToggleEndCapDropdown:
        case ToolbarCommand::ToggleTextFontDropdown:
        case ToolbarCommand::ToggleTextStyleDropdown:
        case ToolbarCommand::ToggleArrowAppearanceDropdown:
        case ToolbarCommand::ToggleNumberFormatDropdown:
        case ToolbarCommand::ToggleMagnifierCalloutStyleDropdown:
        case ToolbarCommand::CycleBeautyStyle:
        case ToolbarCommand::CycleBeautyMacTheme:
        case ToolbarCommand::CycleBeautyBg:
        case ToolbarCommand::CycleBeautyPadding:
        case ToolbarCommand::CycleBeautyRadius:
        case ToolbarCommand::CycleBeautyTornEdges:
        case ToolbarCommand::CycleBeautyMinimalStyle:
        case ToolbarCommand::CycleStrokeWidth:
        case ToolbarCommand::CycleElementCornerRadius:
        case ToolbarCommand::SideToggleCornerRadius:
        case ToolbarCommand::CycleSpotlightDim:
        case ToolbarCommand::RecordToggleFormat:
        case ToolbarCommand::RecordCycleFps:
        case ToolbarCommand::RecordCycleQuality:
        case ToolbarCommand::RecordCycleClickEffect:
        case ToolbarCommand::RecordToggleSettingsMenu:
            return true;
        case ToolbarCommand::RecordSelectMicSource:
            return state.recordSetup.format != RecordFormat::GIF;
        default:
            return false;
    }
}

/// 判定两个按钮是否是同一个多项菜单触发器
inline bool isSameHoverMenuTrigger(const ToolbarButton& a,
                                   ToolbarCommand cmd,
                                   int intParam,
                                   MarkupTool tool) noexcept {
    if (a.command != cmd) return false;
    if (cmd == ToolbarCommand::SelectColorChannel || cmd == ToolbarCommand::SelectTextColorTarget) {
        return a.intParam == intParam && a.tool == tool;
    }
    return true;
}

/// 解析某个多项按钮对应的悬停弹出层当前矩形（若未展开或类型不匹配返回空矩形）
inline void resolveActiveHoverMenuBounds(const CaptureState& state,
                                         D2D1_RECT_F& outPopupRect,
                                         D2D1_RECT_F& outChildRect) noexcept {
    outPopupRect = {};
    outChildRect = {};
    std::visit([&](const auto& popup) noexcept {
        using T = std::decay_t<decltype(popup)>;
        if constexpr (std::is_same_v<T, StylePopoverState>) {
            outPopupRect = popup.popupRect;
        } else if constexpr (std::is_same_v<T, DropdownMenuState>) {
            outPopupRect = popup.menuRect;
            outChildRect = popup.childMenuRect;
        } else if constexpr (std::is_same_v<T, SubmenuPopupState>) {
            outPopupRect = popup.rect;
        } else if constexpr (std::is_same_v<T, SliderPopupState>) {
            outPopupRect = popup.popupRect;
        }
    }, state.activePopup);
}

/// 判定当前是否正打开某按钮对应的多项弹出菜单
inline bool isHoverMenuCurrentlyOpenForButton(const CaptureState& state, const ToolbarButton& btn) noexcept {
    const auto spType = resolveStylePopoverForButton(btn, state);
    if (spType != StylePopoverType::None) {
        const auto* sp = state.activePopupAs<StylePopoverState>();
        return sp && sp->type == spType;
    }
    const auto* sub = state.activePopupAs<SubmenuPopupState>();
    const auto* dm = state.activePopupAs<DropdownMenuState>();
    const auto* sl = state.activePopupAs<SliderPopupState>();
    switch (btn.command) {
        case ToolbarCommand::ToggleLineStyleDropdown:
            return sub && sub->type == SubmenuType::LineStyle;
        case ToolbarCommand::ToggleArrowStyleDropdown:
            return sub && sub->type == SubmenuType::ArrowStyle;
        case ToolbarCommand::ToggleStartCapDropdown:
            return sub && sub->type == SubmenuType::StartCapStyle;
        case ToolbarCommand::ToggleEndCapDropdown:
            return sub && sub->type == SubmenuType::EndCapStyle;
        case ToolbarCommand::ToggleTextFontDropdown:
            return dm && dm->type == DropdownType::TextFontFamily;
        case ToolbarCommand::ToggleTextStyleDropdown:
            return dm && dm->type == DropdownType::TextStylePanel;
        case ToolbarCommand::ToggleArrowAppearanceDropdown:
            return dm && dm->type == DropdownType::ArrowAppearancePanel;
        case ToolbarCommand::ToggleNumberFormatDropdown:
            return dm && dm->type == DropdownType::NumberFormat;
        case ToolbarCommand::ToggleMagnifierCalloutStyleDropdown:
            return dm && dm->type == DropdownType::MagnifierCalloutStyle;
        case ToolbarCommand::CycleBeautyStyle:
            return dm && dm->type == DropdownType::BeautyShellStyle;
        case ToolbarCommand::CycleBeautyMacTheme:
            return dm && dm->type == DropdownType::BeautyShellMacTheme;
        case ToolbarCommand::CycleBeautyBg:
            return dm && dm->type == DropdownType::BeautyShellBg;
        case ToolbarCommand::CycleBeautyPadding:
            return dm && dm->type == DropdownType::BeautyShellPadding;
        case ToolbarCommand::CycleBeautyRadius:
            return dm && dm->type == DropdownType::BeautyShellRadius;
        case ToolbarCommand::CycleBeautyTornEdges:
            return dm && dm->type == DropdownType::BeautyShellTornEdges;
        case ToolbarCommand::CycleBeautyMinimalStyle:
            return dm && dm->type == DropdownType::BeautyShellMinimalStyle;
        case ToolbarCommand::CycleStrokeWidth:
            return sl && (sl->type == SliderPopupType::StrokeWidth ||
                          sl->type == SliderPopupType::TextFontSize ||
                          sl->type == SliderPopupType::MosaicBlockSize);
        case ToolbarCommand::CycleElementCornerRadius:
            return sl && sl->type == SliderPopupType::CornerRadius;
        case ToolbarCommand::SideToggleCornerRadius:
            return sl && sl->type == SliderPopupType::SelectionCornerRadius;
        case ToolbarCommand::CycleSpotlightDim:
            return sl && sl->type == SliderPopupType::SpotlightDim;
        case ToolbarCommand::RecordToggleFormat:
            return dm && dm->type == DropdownType::RecordFormat;
        case ToolbarCommand::RecordCycleFps:
            return dm && dm->type == DropdownType::RecordFps;
        case ToolbarCommand::RecordCycleQuality:
            return dm && dm->type == DropdownType::RecordQuality;
        case ToolbarCommand::RecordCycleClickEffect:
            return dm && dm->type == DropdownType::RecordClickEffect;
        case ToolbarCommand::RecordSelectMicSource:
            return dm && dm->type == DropdownType::RecordMicSource;
        case ToolbarCommand::RecordToggleSettingsMenu:
            return dm && dm->type == DropdownType::RecordMoreSettings;
        default:
            return false;
    }
}

/// 判定鼠标点是否位于「触发按钮 + 弹出面板 + 级联子面板 + 双向桥接走廊」安全区内
/// 确保光标从按钮移向面板（垂直上下或侧边左右弹出）或子面板途中永不误触发收起，移出安全区后干净收起。
inline bool isPointInHoverMenuSafeZone(POINT cursor,
                                       const D2D1_RECT_F& triggerRect,
                                       const D2D1_RECT_F& popupRect,
                                       const D2D1_RECT_F& childRect,
                                       float scale) noexcept {
    const float s = std::clamp(scale > 0.0f ? scale : 1.0f, 1.0f, 5.0f);
    const float pad = 8.0f * s;
    const float px = static_cast<float>(cursor.x);
    const float py = static_cast<float>(cursor.y);

    auto validRect = [](const D2D1_RECT_F& r) noexcept {
        return r.right > r.left && r.bottom > r.top;
    };
    auto inExpanded = [&](const D2D1_RECT_F& r, float p) noexcept {
        return validRect(r) &&
               px >= r.left - p && px <= r.right + p &&
               py >= r.top - p && py <= r.bottom + p;
    };

    if (inExpanded(triggerRect, pad)) return true;
    if (inExpanded(popupRect, pad)) return true;
    if (inExpanded(childRect, pad)) return true;

    // 触发按钮 <-> 主弹出面板 双向智能桥接走廊（同时覆盖上下弹出与侧边栏左右弹出，防止跨间隙时闪断）
    if (validRect(triggerRect) && validRect(popupRect)) {
        // (1) 垂直桥接走廊（主/副水平工具栏向上或向下弹出）
        const float gapTop = (std::min)(triggerRect.bottom, popupRect.bottom) - 2.0f * s;
        const float gapBottom = (std::max)(triggerRect.top, popupRect.top) + 2.0f * s;
        const bool verticallySeparated = (popupRect.top >= triggerRect.bottom - 4.0f * s) ||
                                         (triggerRect.top >= popupRect.bottom - 4.0f * s);
        if (verticallySeparated && gapBottom >= gapTop && py >= gapTop - pad && py <= gapBottom + pad) {
            const float corridorL = (std::min)(triggerRect.left, popupRect.left) - pad;
            const float corridorR = (std::max)(triggerRect.right, popupRect.right) + pad;
            if (px >= corridorL && px <= corridorR) {
                return true;
            }
        }
        // (2) 横向桥接走廊（选区侧边垂直工具栏向左或向右弹出滑块/菜单）
        const float gapLeft = (std::min)(triggerRect.right, popupRect.right) - 2.0f * s;
        const float gapRight = (std::max)(triggerRect.left, popupRect.left) + 2.0f * s;
        const bool horizontallySeparated = (popupRect.left >= triggerRect.right - 4.0f * s) ||
                                           (triggerRect.left >= popupRect.right - 4.0f * s);
        if (horizontallySeparated && gapRight >= gapLeft && px >= gapLeft - pad && px <= gapRight + pad) {
            const float corridorT = (std::min)(triggerRect.top, popupRect.top) - pad;
            const float corridorB = (std::max)(triggerRect.bottom, popupRect.bottom) + pad;
            if (py >= corridorT && py <= corridorB) {
                return true;
            }
        }
    }

    // 主弹出面板 <-> 级联子菜单 横向桥接走廊
    if (validRect(popupRect) && validRect(childRect)) {
        const float bridgeL = (std::min)(popupRect.left, childRect.left) - pad;
        const float bridgeR = (std::max)(popupRect.right, childRect.right) + pad;
        const float bridgeT = (std::min)(popupRect.top, childRect.top) - pad;
        const float bridgeB = (std::max)(popupRect.bottom, childRect.bottom) + pad;
        if (px >= bridgeL && px <= bridgeR && py >= bridgeT && py <= bridgeB) {
            return true;
        }
    }

    return false;
}

/// 严格零重叠 Tooltip 矩形解算器：
/// 为子菜单项侧向指引寻找与所有障碍矩形（展开菜单、主/副工具栏）严格零相交的摆放位；
/// 若极端屏幕边缘无法找到零重叠位置，返回空矩形（宁可隐藏，绝不重叠）。
inline D2D1_RECT_F resolveNonOverlappingTooltipRect(const D2D1_RECT_F& anchorRect,
                                                    float tw,
                                                    float th,
                                                    float scale,
                                                    D2D1_SIZE_F surfaceSize,
                                                    const std::vector<D2D1_RECT_F>& avoidRects,
                                                    const D2D1_RECT_F* viewportBounds = nullptr) noexcept {
    if (tw <= 0.0f || th <= 0.0f || surfaceSize.width <= 0.0f || surfaceSize.height <= 0.0f) {
        return {};
    }
    const float s = std::clamp(scale > 0.0f ? scale : 1.0f, 1.0f, 5.0f);
    const float margin = 4.0f * s;
    const float sideGap = 8.0f * s;
    const float clearPad = 3.0f * s;

    const bool useVp = (viewportBounds != nullptr &&
                        viewportBounds->right > viewportBounds->left + 32.0f &&
                        viewportBounds->bottom > viewportBounds->top + 32.0f);
    const float vpLeft = useVp ? viewportBounds->left : 0.0f;
    const float vpTop = useVp ? viewportBounds->top : 0.0f;
    const float vpRight = useVp ? viewportBounds->right : surfaceSize.width;
    const float vpBottom = useVp ? viewportBounds->bottom : surfaceSize.height;

    const float acx = (anchorRect.left + anchorRect.right) * 0.5f;
    const float acy = (anchorRect.top + anchorRect.bottom) * 0.5f;
    const float minX = vpLeft + margin;
    const float minY = vpTop + margin;
    const float maxX = (std::max)(minX, vpRight - tw - margin);
    const float maxY = (std::max)(minY, vpBottom - th - margin);

    const std::array<D2D1_RECT_F, 4> candidates = {{
        // 1. 优先右侧弹出
        D2D1::RectF(anchorRect.right + sideGap,
                    std::clamp(acy - th * 0.5f, minY, maxY),
                    anchorRect.right + sideGap + tw,
                    std::clamp(acy - th * 0.5f, minY, maxY) + th),
        // 2. 次选左侧弹出
        D2D1::RectF(anchorRect.left - sideGap - tw,
                    std::clamp(acy - th * 0.5f, minY, maxY),
                    anchorRect.left - sideGap,
                    std::clamp(acy - th * 0.5f, minY, maxY) + th),
        // 3. 备选上方弹出
        D2D1::RectF(std::clamp(acx - tw * 0.5f, minX, maxX),
                    anchorRect.top - sideGap - th,
                    std::clamp(acx - tw * 0.5f, minX, maxX) + tw,
                    anchorRect.top - sideGap),
        // 4. 备选下方弹出
        D2D1::RectF(std::clamp(acx - tw * 0.5f, minX, maxX),
                    anchorRect.bottom + sideGap,
                    std::clamp(acx - tw * 0.5f, minX, maxX) + tw,
                    anchorRect.bottom + sideGap + th),
    }};

    auto fitsCanvas = [&](const D2D1_RECT_F& r) noexcept {
        return r.left >= minX - 0.5f && r.top >= minY - 0.5f &&
               r.right <= vpRight - margin + 0.5f &&
               r.bottom <= vpBottom - margin + 0.5f;
    };

    auto overlapsAnyObstacle = [&](const D2D1_RECT_F& r) noexcept {
        for (const auto& obs : avoidRects) {
            if (obs.right <= obs.left || obs.bottom <= obs.top) continue;
            const D2D1_RECT_F padded = D2D1::RectF(
                obs.left - clearPad, obs.top - clearPad,
                obs.right + clearPad, obs.bottom + clearPad);
            if (HudAvoidanceEngine::rectsIntersect(r, padded)) {
                return true;
            }
        }
        return false;
    };

    for (const auto& cand : candidates) {
        if (fitsCanvas(cand) && !overlapsAnyObstacle(cand)) {
            return cand;
        }
    }
    return {};
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTURE_HOVER_MENU_POLICY_H
