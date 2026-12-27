#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureMarkupPreferences.h — 截图标注设置全量跨次持久化中心 (SSOT)
//
// 职责:
//   1. 统一序列化/反序列化截图标注的全部用户偏好（颜色含 Alpha、线宽/圆角/填充/线型、
//      箭头与端点样式、文字四通道与字体/装饰/对齐/外框/投影/曲线文字、马赛克/高亮/
//      序号/放大镜/聚光灯），彻底杜绝「部分设置跨次遗忘」或各文件零散硬编码键名。
//   2. 写入统一经 ConfigManager::mergePatch 单次原子提交，避免高频切换/滚轮微调引发
//      多次磁盘落盘风暴，同时严格保留未声明键（如 /capture/markup/text/fontSize）。
//   3. 100% 向下兼容旧版 #RRGGBB / "auto" / "black" / "white" 配置，并对全部数值
//      与枚举范围执行防御性夹紧（防配置文件手工改坏导致越界）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURE_MARKUP_PREFERENCES_H
#define TOOLS3000_CAPTURE_CAPTURE_MARKUP_PREFERENCES_H

#include "capture/CaptureState.h"
#include "core/config/ConfigManager.h"
#include "core/utils/ThemeUtils.h"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <string>
#include <string_view>

namespace tools3000::capture {

namespace markup_prefs_detail {

inline int hexNibble(char ch) noexcept {
    if (ch >= '0' && ch <= '9') return ch - '0';
    if (ch >= 'a' && ch <= 'f') return 10 + (ch - 'a');
    if (ch >= 'A' && ch <= 'F') return 10 + (ch - 'A');
    return -1;
}

inline bool parseHexByte(std::string_view sv, size_t offset, uint8_t& out) noexcept {
    if (offset + 2 > sv.size()) return false;
    const int hi = hexNibble(sv[offset]);
    const int lo = hexNibble(sv[offset + 1]);
    if (hi < 0 || lo < 0) return false;
    out = static_cast<uint8_t>((hi << 4) | lo);
    return true;
}

}  // namespace markup_prefs_detail

/// 将 MarkupColor 序列化为标准字符串：
/// - Auto (a == 0) -> "auto"
/// - 不透明色 (a == 255) -> "#rrggbb"
/// - 半透明色 (1 <= a <= 254) -> "#rrggbbaa"（无损保留滚轮调出的 Alpha 透明度）
inline std::string formatMarkupColorRgbaHex(const MarkupColor& c) {
    if (c.isAuto()) {
        return "auto";
    }
    char buf[16]{};
    if (c.a == 255) {
        std::snprintf(buf, sizeof(buf), "#%02x%02x%02x", c.r, c.g, c.b);
    } else {
        std::snprintf(buf, sizeof(buf), "#%02x%02x%02x%02x", c.r, c.g, c.b, c.a);
    }
    return std::string(buf);
}

/// 解析持久化颜色字符串，兼容 "auto" / "black" / "white" / "#rrggbb" / "#rrggbbaa"
inline MarkupColor parseMarkupColorRgbaHex(std::string_view raw,
                                           MarkupColor fallback,
                                           bool allowAuto = false) noexcept {
    if (raw.empty()) {
        return fallback;
    }
    if (raw == "auto") {
        return allowAuto ? MarkupColor::Auto() : fallback;
    }
    if (raw == "black") {
        return MarkupColor::Black();
    }
    if (raw == "white") {
        return MarkupColor::White();
    }
    if (raw.front() == '#' && (raw.size() == 7 || raw.size() == 9)) {
        uint8_t r = 0, g = 0, b = 0, a = 255;
        if (markup_prefs_detail::parseHexByte(raw, 1, r) &&
            markup_prefs_detail::parseHexByte(raw, 3, g) &&
            markup_prefs_detail::parseHexByte(raw, 5, b)) {
            if (raw.size() == 9) {
                if (!markup_prefs_detail::parseHexByte(raw, 7, a)) {
                    return fallback;
                }
                if (a == 0 && !allowAuto) {
                    a = 255;
                }
            }
            return MarkupColor{r, g, b, a};
        }
    }
    return fallback;
}

/// 将画笔/荧光笔复合槽记忆子工具序列化为规范键名 ("pen" | "highlight")
inline const char* penSlotToolToString(MarkupTool tool) noexcept {
    return (tool == MarkupTool::Highlight) ? "highlight" : "pen";
}

/// 解析画笔/荧光笔复合槽记忆子工具（未知值回落普通画笔）
inline MarkupTool parsePenSlotTool(std::string_view raw) noexcept {
    return (raw == "highlight") ? MarkupTool::Highlight : MarkupTool::Pen;
}

/// 将 CaptureState 中全部用户截图标注偏好原子合并持久化到 ConfigManager（单次 mergePatch）
inline void saveUserMarkupPreferences(const CaptureState& state) {
    // 拷贝 5 大工具族快照并同步当前活动工具的最新颜色/粗细，确保任一时刻落盘皆为 100% 真实 SSOT
    CaptureState::ToolFamilyProfile famShape = state.familyShapeLine;
    CaptureState::ToolFamilyProfile famHighlight = state.familyHighlight;
    CaptureState::ToolFamilyProfile famPrivacy = state.familyPrivacyBrush;
    CaptureState::ToolFamilyProfile famText = state.familyText;
    CaptureState::ToolFamilyProfile famMag = state.familyMagnifier;
    switch (resolveMarkupToolFamily(state.currentTool)) {
        case MarkupToolFamily::Highlight:
            famHighlight.color = state.currentColor;
            famHighlight.strokeWidth = std::clamp(state.currentStrokeWidth, 1, 32);
            break;
        case MarkupToolFamily::PrivacyBrush:
            if (state.currentTool != MarkupTool::Eraser && !state.effectFreehandMode) {
                famPrivacy.strokeWidth = std::clamp(state.currentStrokeWidth, 2, 40);
            }
            break;
        case MarkupToolFamily::Text:
            famText.color = state.currentColor;
            if (state.currentStrokeWidth >= 10 && state.currentStrokeWidth <= 144) {
                famText.strokeWidth = state.currentStrokeWidth;
            }
            break;
        case MarkupToolFamily::Magnifier:
            famMag.color = state.currentMagnifierColor;
            famMag.strokeWidth = std::clamp(state.currentStrokeWidth, 1, 12);
            break;
        default:
            famShape.color = state.currentColor;
            famShape.strokeWidth = std::clamp(state.currentStrokeWidth, 1, 32);
            break;
    }

    nlohmann::json familiesObj = {
        {"shapeLine", {
            {"color", formatMarkupColorRgbaHex(famShape.color)},
            {"strokeWidth", std::clamp(famShape.strokeWidth, 1, 32)}
        }},
        {"highlight", {
            {"color", formatMarkupColorRgbaHex(famHighlight.color)},
            {"strokeWidth", std::clamp(famHighlight.strokeWidth, 1, 32)}
        }},
        {"privacyBrush", {
            {"strokeWidth", std::clamp(famPrivacy.strokeWidth, 2, 40)}
        }},
        {"text", {
            {"color", formatMarkupColorRgbaHex(famText.color)},
            {"fontSize", std::clamp(famText.strokeWidth, 10, 144)}
        }},
        {"magnifier", {
            {"color", formatMarkupColorRgbaHex(famMag.color)},
            {"strokeWidth", std::clamp(famMag.strokeWidth, 1, 12)}
        }}
    };

    nlohmann::json textObj = {
        {"fontFamily", state.currentTextFontFamily},
        {"bold", state.currentTextBold},
        {"italic", state.currentTextItalic},
        {"underline", state.currentTextUnderline},
        {"align", std::clamp(static_cast<int>(state.currentTextAlign), 0, 2)},
        {"outline", state.currentTextOutline},
        {"outlineColor", formatMarkupColorRgbaHex(state.currentTextOutlineColor)},
        {"boxBorder", state.currentTextBoxBorder},
        {"boxBorderColor", formatMarkupColorRgbaHex(state.currentTextBoxBorderColor)},
        {"boxBorderWidth", static_cast<double>(std::clamp(state.currentTextBoxBorderWidth, 1.0f, 8.0f))},
        {"boxBorderStyle", std::clamp(static_cast<int>(state.currentTextBoxBorderStyle), 0, 3)},
        {"boxCornerRadius", static_cast<double>(std::clamp(state.currentTextBoxCornerRadius, 0.0f, 24.0f))},
        {"boxFill", state.currentTextBoxFill},
        {"boxFillColor", formatMarkupColorRgbaHex(state.currentTextBoxFillColor)},
        {"shadow", state.currentTextShadow},
        {"curvedMode", state.currentCurvedTextMode},
        {"curvedShowPath", state.currentCurvedTextShowPath},
        {"curvedShowEndDots", state.currentCurvedTextShowEndDots},
        {"curvedPathStyle", std::clamp(static_cast<int>(state.currentCurvedTextPathStyle), 0, 3)},
    };

    nlohmann::json magnifierObj = {
        {"calloutMode", state.magnifierCalloutMode},
        {"calloutStyle", std::clamp(static_cast<int>(state.currentMagnifierCalloutStyle), 0,
                                    static_cast<int>(MagnifierCalloutStyle::COUNT) - 1)},
        {"shape", std::clamp(static_cast<int>(state.currentMagnifierShape), 0, 1)},
        {"showBadge", state.magnifierShowBadge},
        {"scale", static_cast<double>(std::clamp(state.dynamicMagnifierScale, 1.5f, 6.0f))},
        {"radius", std::clamp(state.dynamicMagnifierRadius, 28, 240)},
        {"color", formatMarkupColorRgbaHex(state.currentMagnifierColor)},
    };

    // 同步图形工具独立填充风格快照（确保活动工具的最新修改原子落盘，且不污染其他图形工具）
    CaptureState::ToolFillStyleProfile rectFill = state.rectangleFillStyle;
    CaptureState::ToolFillStyleProfile ellipseFill = state.ellipseFillStyle;
    CaptureState::ToolFillStyleProfile numberFill = state.numberFillStyle;
    if (state.currentTool == MarkupTool::Rectangle) {
        rectFill.fillMode = state.currentFillMode;
        rectFill.shapeBorderEnabled = state.currentShapeBorderEnabled;
        rectFill.shapeFillColor = state.currentShapeFillColor;
    } else if (state.currentTool == MarkupTool::Ellipse) {
        ellipseFill.fillMode = state.currentFillMode;
        ellipseFill.shapeBorderEnabled = state.currentShapeBorderEnabled;
        ellipseFill.shapeFillColor = state.currentShapeFillColor;
    } else if (state.currentTool == MarkupTool::Number) {
        numberFill.fillMode = state.currentFillMode;
    }
    CaptureState::sanitizeFillStyleSlot(MarkupTool::Rectangle, rectFill);
    CaptureState::sanitizeFillStyleSlot(MarkupTool::Ellipse, ellipseFill);

    nlohmann::json toolStylesObj = {
        {"rectangle", {
            {"fillMode", rectFill.fillMode},
            {"shapeBorderEnabled", rectFill.shapeBorderEnabled},
            {"shapeFillColor", formatMarkupColorRgbaHex(rectFill.shapeFillColor)}
        }},
        {"ellipse", {
            {"fillMode", ellipseFill.fillMode},
            {"shapeBorderEnabled", ellipseFill.shapeBorderEnabled},
            {"shapeFillColor", formatMarkupColorRgbaHex(ellipseFill.shapeFillColor)}
        }},
        {"number", {
            {"fillMode", numberFill.fillMode}
        }}
    };

    nlohmann::json markupObj = {
        {"color", formatMarkupColorRgbaHex(state.currentColor)},
        {"strokeWidth", std::clamp(state.currentStrokeWidth, 1, 32)},
        {"lineStyle", std::clamp(static_cast<int>(state.currentLineStyle), 0, 4)},
        {"fillMode", state.currentFillMode},
        {"cornerRadius", static_cast<double>(std::clamp(state.currentElementCornerRadius, 0.0f, 60.0f))},
        {"smoothCurve", state.currentSmoothCurve},
        {"outlineWidth", std::clamp(state.currentOutlineWidth, 0, 12)},
        {"shapeBorderEnabled", state.currentShapeBorderEnabled},
        {"shapeFillColor", formatMarkupColorRgbaHex(state.currentShapeFillColor)},
        {"shapeBorderWidth", std::clamp(state.currentShapeBorderWidth, 0, 12)},
        {"shapeBorderColor", formatMarkupColorRgbaHex(state.currentShapeBorderColor)},
        {"arrowShadow", state.currentArrowShadow},
        {"arrowOutlineWidth", std::clamp(state.currentArrowOutlineWidth, 0, 12)},
        {"arrowOutlineColor", formatMarkupColorRgbaHex(state.currentArrowOutlineColor)},
        {"families", std::move(familiesObj)},
        {"toolStyles", std::move(toolStylesObj)},
        {"arrowStyle", std::clamp(static_cast<int>(state.currentArrowStyle), 0, 7)},
        {"startCap", std::clamp(static_cast<int>(state.currentStartCap), 0, 9)},
        {"endCap", std::clamp(static_cast<int>(state.currentEndCap), 0, 9)},
        {"lineArrowEnabled", state.currentLineArrowEnabled},
        {"lastPenSlotTool", penSlotToolToString(state.resolvePenSlotTool())},
        {"mosaicType", std::clamp(state.currentMosaicType, 0, 1)},
        {"effectFreehandMode", state.effectFreehandMode},
        {"effectBrushWidth", std::clamp(state.effectBrushWidth, 8, 64)},
        {"eraserRadius", std::clamp(state.eraserRadius, 8, 60)},
        {"textMarkupMode", std::clamp(static_cast<int>(state.currentTextMarkupMode), 0, 3)},
        {"numberShape", std::clamp(static_cast<int>(state.currentNumberShape), 0, 1)},
        {"numberFormat", std::clamp(static_cast<int>(state.currentNumberFormat), 0,
                                    static_cast<int>(NumberFormat::COUNT) - 1)},
        {"numberHideLabel", state.currentNumberHideLabel},
        {"numberSizeScale", state.currentNumberSizeScale > 0.0f
            ? std::clamp(static_cast<double>(state.currentNumberSizeScale), 0.20, 3.00)
            : 0.0},
        {"spotlightDim", std::clamp(static_cast<int>(std::lround(state.currentSpotlightDimAlpha * 100.0f)), 15, 85)},
        {"spotlightEllipse", state.currentSpotlightEllipse},
        {"spotlightBorder", state.currentSpotlightBorder},
        {"magnifier", std::move(magnifierObj)},
        {"text", std::move(textObj)},
    };

    nlohmann::json captureObj = {
        {"markup", std::move(markupObj)},
    };
    if (state.hasCustomColor) {
        captureObj["customColor"] = formatMarkupColorRgbaHex(state.customColor);
    }

    nlohmann::json patch = {
        {"capture", std::move(captureObj)},
    };
    tools3000::core::ConfigManager::instance().mergePatch(patch, "/capture/markup");
}

inline void loadSelectionHudPreferencesFromConfig(CaptureState& state, bool startingSelection) {
    auto& config = tools3000::core::ConfigManager::instance();
    state.sizeUnit = config.get<std::string>("/capture/sizeUnit", "px") == "dp"
        ? CaptureState::SizeUnit::DeviceIndependentPixel
        : CaptureState::SizeUnit::Pixel;
    state.showPositionInHud = config.get<bool>("/capture/showSizePosition", true);
    state.showUnitInHud = config.get<bool>("/capture/showSizeUnit", true);
    state.selectionBorderColor = MarkupColor::White();
    if (startingSelection && state.mode == OverlayMode::Screenshot) {
        const auto color = config.get<std::string>("/capture/selectionBorderColor", "#FFFFFF");
        if (tools3000::core::isValidHexColor(color)) {
            state.selectionBorderColor = parseMarkupColorRgbaHex(color, MarkupColor::White());
        }
    }
}

/// 从 ConfigManager 无损恢复全部截图标注用户偏好至 CaptureState
inline void loadUserMarkupPreferencesFromConfig(CaptureState& state) {
    auto& config = tools3000::core::ConfigManager::instance();

    // 1. 通用标注颜色 / 线宽 / 线型 / 填充 / 圆角 / 曲线 / 描边粗细
    state.currentColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/color", ""), MarkupColor::Red(), false);
    state.currentStrokeWidth = std::clamp(config.get<int>("/capture/markup/strokeWidth", 4), 1, 32);
    state.currentLineStyle = static_cast<LineStyle>(
        std::clamp(config.get<int>("/capture/markup/lineStyle", static_cast<int>(LineStyle::Solid)), 0, 4));
    const bool legacyFillMode = config.get<bool>("/capture/markup/fillMode", false);
    const bool legacyShapeBorderEnabled = config.get<bool>("/capture/markup/shapeBorderEnabled", true);
    const MarkupColor legacyShapeFillColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/shapeFillColor", ""), MarkupColor{254, 243, 199, 255}, false);

    // 图形工具独立填充风格槽：兼容旧版单一 /capture/markup/fillMode 回退，序号默认实心填充 (true) (#551)
    state.rectangleFillStyle.fillMode = config.get<bool>("/capture/markup/toolStyles/rectangle/fillMode", legacyFillMode);
    state.rectangleFillStyle.shapeBorderEnabled = config.get<bool>(
        "/capture/markup/toolStyles/rectangle/shapeBorderEnabled", legacyShapeBorderEnabled);
    state.rectangleFillStyle.shapeFillColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/toolStyles/rectangle/shapeFillColor", ""), legacyShapeFillColor, false);
    CaptureState::sanitizeFillStyleSlot(MarkupTool::Rectangle, state.rectangleFillStyle);

    state.ellipseFillStyle.fillMode = config.get<bool>("/capture/markup/toolStyles/ellipse/fillMode", legacyFillMode);
    state.ellipseFillStyle.shapeBorderEnabled = config.get<bool>(
        "/capture/markup/toolStyles/ellipse/shapeBorderEnabled", legacyShapeBorderEnabled);
    state.ellipseFillStyle.shapeFillColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/toolStyles/ellipse/shapeFillColor", ""), legacyShapeFillColor, false);
    CaptureState::sanitizeFillStyleSlot(MarkupTool::Ellipse, state.ellipseFillStyle);

    state.numberFillStyle.fillMode = config.get<bool>("/capture/markup/toolStyles/number/fillMode", true);
    state.numberFillStyle.shapeBorderEnabled = true;
    state.numberFillStyle.shapeFillColor = legacyShapeFillColor;

    state.currentFillMode = legacyFillMode;
    state.currentElementCornerRadius = std::clamp(
        static_cast<float>(config.get<double>("/capture/markup/cornerRadius", 0.0)), 0.0f, 60.0f);
    state.currentSmoothCurve = config.get<bool>("/capture/markup/smoothCurve", false);
    state.currentOutlineWidth = std::clamp(config.get<int>("/capture/markup/outlineWidth", 2), 0, 12);
    state.currentShapeBorderEnabled = legacyShapeBorderEnabled;
    state.currentShapeFillColor = legacyShapeFillColor;
    if (!state.currentShapeBorderEnabled && !state.currentFillMode) {
        state.currentShapeBorderEnabled = true;
    }
    state.currentShapeBorderWidth = std::clamp(config.get<int>("/capture/markup/shapeBorderWidth", state.currentStrokeWidth), 0, 12);
    state.currentShapeBorderColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/shapeBorderColor", "auto"), MarkupColor::Auto(), true);
    state.currentArrowShadow = config.get<bool>("/capture/markup/arrowShadow", false);
    state.currentArrowOutlineWidth = std::clamp(config.get<int>("/capture/markup/arrowOutlineWidth", 0), 0, 12);
    state.currentArrowOutlineColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/arrowOutlineColor", ""), MarkupColor::White(), false);

    // 1.5 加载 5 大工具族隔离槽（向下兼容旧版单色/单线宽配置）
    state.familyShapeLine.color = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/families/shapeLine/color", ""), state.currentColor, false);
    state.familyShapeLine.strokeWidth = std::clamp(
        config.get<int>("/capture/markup/families/shapeLine/strokeWidth", state.currentStrokeWidth), 1, 32);
    state.familyHighlight.color = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/families/highlight/color", ""), MarkupColor{250, 204, 21, 255}, false);
    state.familyHighlight.strokeWidth = std::clamp(
        config.get<int>("/capture/markup/families/highlight/strokeWidth", 3), 1, 32);
    state.familyPrivacyBrush.strokeWidth = std::clamp(
        config.get<int>("/capture/markup/families/privacyBrush/strokeWidth", 16), 2, 40);
    const int legacyFontSize = std::clamp(
        static_cast<int>(std::lround(config.get<double>("/capture/markup/text/fontSize", static_cast<double>(kDefaultTextLogicalFontSize)))), 10, 144);
    state.familyText.color = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/families/text/color", ""), MarkupColor::White(), false);
    state.familyText.strokeWidth = std::clamp(
        config.get<int>("/capture/markup/families/text/fontSize", legacyFontSize), 10, 144);
    state.familyMagnifier.strokeWidth = std::clamp(
        config.get<int>("/capture/markup/families/magnifier/strokeWidth", 3), 1, 12);

    // 2. 箭头与端点系统
    state.currentArrowStyle = static_cast<ArrowStyle>(
        std::clamp(config.get<int>("/capture/markup/arrowStyle", static_cast<int>(ArrowStyle::Tech)), 0, 7));
    state.currentStartCap = static_cast<LineCapStyle>(
        std::clamp(config.get<int>("/capture/markup/startCap", static_cast<int>(LineCapStyle::None)), 0, 9));
    state.currentEndCap = static_cast<LineCapStyle>(
        std::clamp(config.get<int>("/capture/markup/endCap", static_cast<int>(LineCapStyle::StealthArrow)), 0, 9));
    state.currentLineArrowEnabled = config.get<bool>("/capture/markup/lineArrowEnabled", false);

    // 3. 复合工具槽 / 马赛克与隐私笔刷 / 荧光批注 / 序号 / 聚光灯 / 放大镜
    state.lastPenSlotTool = parsePenSlotTool(
        config.get<std::string>("/capture/markup/lastPenSlotTool", "pen"));
    state.currentMosaicType = std::clamp(config.get<int>("/capture/markup/mosaicType", 0), 0, 1);
    state.effectFreehandMode = config.get<bool>("/capture/markup/effectFreehandMode", false);
    state.effectBrushWidth = std::clamp(config.get<int>("/capture/markup/effectBrushWidth", 24), 8, 64);
    state.eraserRadius = std::clamp(config.get<int>("/capture/markup/eraserRadius", 18), 8, 60);
    state.currentTextMarkupMode = static_cast<TextMarkupMode>(
        std::clamp(config.get<int>("/capture/markup/textMarkupMode", static_cast<int>(TextMarkupMode::Highlight)), 0, 3));
    state.currentNumberShape = static_cast<NumberBadgeShape>(
        std::clamp(config.get<int>("/capture/markup/numberShape", static_cast<int>(NumberBadgeShape::Circle)), 0, 1));
    state.currentNumberFormat = static_cast<NumberFormat>(
        std::clamp(config.get<int>("/capture/markup/numberFormat", 0), 0, static_cast<int>(NumberFormat::COUNT) - 1));
    state.currentNumberHideLabel = config.get<bool>("/capture/markup/numberHideLabel", false);
    const double savedNumScale = config.get<double>("/capture/markup/numberSizeScale", 0.0);
    state.currentNumberSizeScale = savedNumScale > 0.0
        ? std::clamp(static_cast<float>(savedNumScale), 0.20f, 3.00f)
        : 0.0f;

    const int savedSpotDim = std::clamp(config.get<int>("/capture/markup/spotlightDim", 55), 15, 85);
    state.currentSpotlightDimAlpha = static_cast<float>(savedSpotDim) / 100.0f;
    state.currentSpotlightEllipse = config.get<bool>("/capture/markup/spotlightEllipse", false);
    state.currentSpotlightBorder = config.get<bool>("/capture/markup/spotlightBorder", false);

    state.magnifierCalloutMode = config.get<bool>("/capture/markup/magnifier/calloutMode", true);
    state.currentMagnifierCalloutStyle = static_cast<MagnifierCalloutStyle>(std::clamp(
        config.get<int>("/capture/markup/magnifier/calloutStyle",
                        static_cast<int>(MagnifierCalloutStyle::DashedDirect)),
        0, static_cast<int>(MagnifierCalloutStyle::COUNT) - 1));
    state.currentMagnifierShape = static_cast<NumberBadgeShape>(
        std::clamp(config.get<int>("/capture/markup/magnifier/shape", static_cast<int>(NumberBadgeShape::Circle)), 0, 1));
    state.magnifierShowBadge = config.get<bool>("/capture/markup/magnifier/showBadge", true);
    state.dynamicMagnifierScale = std::clamp(
        static_cast<float>(config.get<double>("/capture/markup/magnifier/scale", 2.0)), 1.5f, 6.0f);
    state.dynamicMagnifierRadius = std::clamp(config.get<int>("/capture/markup/magnifier/radius", 64), 28, 240);
    state.currentMagnifierColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/magnifier/color", ""), MarkupColor::White(), false);
    state.familyMagnifier.color = state.currentMagnifierColor;

    // 4. 文字四通道 / 字体 / 装饰 / 对齐 / 外框 / 投影 / 曲线文字
    state.currentTextFontFamily = config.get<std::string>("/capture/markup/text/fontFamily", "");
    state.currentTextBold = config.get<bool>("/capture/markup/text/bold", true);
    state.currentTextItalic = config.get<bool>("/capture/markup/text/italic", false);
    state.currentTextUnderline = config.get<bool>("/capture/markup/text/underline", false);
    state.currentTextAlign = static_cast<TextAlign>(
        std::clamp(config.get<int>("/capture/markup/text/align", 0), 0, 2));
    state.currentTextOutline = config.get<bool>("/capture/markup/text/outline", true);
    state.currentTextOutlineColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/text/outlineColor", ""), MarkupColor{15, 23, 42, 255}, true);
    state.currentTextBoxBorder = config.get<bool>("/capture/markup/text/boxBorder", false);
    state.currentTextBoxBorderColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/text/boxBorderColor", ""), MarkupColor::Red(), false);
    state.currentTextBoxBorderWidth = std::clamp(
        static_cast<float>(config.get<double>("/capture/markup/text/boxBorderWidth", 2.0)), 1.0f, 8.0f);
    state.currentTextBoxBorderStyle = static_cast<LineStyle>(
        std::clamp(config.get<int>("/capture/markup/text/boxBorderStyle", 0), 0, 3));
    state.currentTextBoxCornerRadius = std::clamp(
        static_cast<float>(config.get<double>("/capture/markup/text/boxCornerRadius", 6.0)), 0.0f, 24.0f);
    state.currentTextBoxFill = config.get<bool>("/capture/markup/text/boxFill", false);
    state.currentTextBoxFillColor = parseMarkupColorRgbaHex(
        config.get<std::string>("/capture/markup/text/boxFillColor", ""), MarkupColor::White(), false);
    state.currentTextShadow = config.get<bool>("/capture/markup/text/shadow", true);
    state.currentCurvedTextMode = config.get<bool>("/capture/markup/text/curvedMode", false);
    state.currentCurvedTextShowPath = config.get<bool>("/capture/markup/text/curvedShowPath", true);
    state.currentCurvedTextShowEndDots = config.get<bool>("/capture/markup/text/curvedShowEndDots", true);
    state.currentCurvedTextPathStyle = static_cast<LineStyle>(std::clamp(
        config.get<int>("/capture/markup/text/curvedPathStyle", static_cast<int>(LineStyle::DashDot)), 0, 3));
    // 每次进入新会话默认指向主色通道（文字字色 / 几何边框色），避免上次停在背景/填充通道导致误涂，同时保留各通道真实状态与颜色
    state.currentTextColorTarget = TextColorTarget::Text;
    state.currentShapeColorChannel = 0;
    state.isEditingOutlineColor = false;
    state.loadFromToolFamily(state.currentTool);

    // 5. 自定义取色槽
    const std::string savedCustomColor = config.get<std::string>("/capture/customColor", "");
    if (!savedCustomColor.empty()) {
        const MarkupColor fallbackSentinel = MarkupColor::Auto();
        const MarkupColor parsed = parseMarkupColorRgbaHex(savedCustomColor, fallbackSentinel, false);
        if (!parsed.isAuto()) {
            state.customColor = parsed;
            state.hasCustomColor = true;
        }
    }
}

/// 将画布渐变预设枚举转换为持久化配置键名（严格保留原有 8 套预设契约）
inline const char* beautyBackgroundThemeKey(BeautyBackgroundType bgType) noexcept {
    switch (bgType) {
        case BeautyBackgroundType::StudioSlate:      return "aurora_purple";
        case BeautyBackgroundType::PaperChalk:       return "sunrise_coral";
        case BeautyBackgroundType::SilkMist:         return "emerald_sea";
        case BeautyBackgroundType::MidnightGraphite: return "obsidian_dark";
        case BeautyBackgroundType::PureMinimal:      return "minimal_light";
        case BeautyBackgroundType::AiryGlacier:      return "airy_glacier";
        case BeautyBackgroundType::DuskMountains:    return "dusk_mountains";
        case BeautyBackgroundType::MistyLakeDawn:    return "misty_lake_dawn";
        default:                                     return "sunrise_coral";
    }
}

/// 解析持久化画布渐变配置键名（向下兼容新旧命名）
inline BeautyBackgroundType parseBeautyBackgroundThemeKey(std::string_view raw) noexcept {
    if (raw == "studio_slate" || raw == "aurora_purple") return BeautyBackgroundType::StudioSlate;
    if (raw == "paper_chalk" || raw == "sunrise_coral") return BeautyBackgroundType::PaperChalk;
    if (raw == "silk_mist" || raw == "emerald_sea") return BeautyBackgroundType::SilkMist;
    if (raw == "midnight_graphite" || raw == "obsidian_dark") return BeautyBackgroundType::MidnightGraphite;
    if (raw == "pure_minimal" || raw == "minimal_light") return BeautyBackgroundType::PureMinimal;
    if (raw == "airy_glacier") return BeautyBackgroundType::AiryGlacier;
    if (raw == "dusk_mountains") return BeautyBackgroundType::DuskMountains;
    if (raw == "misty_lake_dawn") return BeautyBackgroundType::MistyLakeDawn;
    return BeautyBackgroundType::SunriseCoral;
}

/// 原子持久化全部美化外壳参数至 ConfigManager（单次 mergePatch，不覆盖其他 /capture/* 键）
inline void saveBeautyShellPreferences(const BeautyShellOptions& shell) {
    const int clampedPad = (shell.padding == kBeautyPaddingAuto)
        ? kBeautyPaddingAuto
        : std::clamp(shell.padding, 0, 128);
    const int clampedRadius = std::clamp(static_cast<int>(std::lround(shell.cornerRadius)), 0, 64);
    const int clampedTornMask = static_cast<int>(normalizeBeautyTornEdgesMask(shell.tornEdgesMask));
    nlohmann::json patch = {
        {"capture", {
            {"beautyShellEnabled", shell.enabled},
            {"beautyShellStyle", beautyShellStyleToString(shell.style)},
            {"beautyShellMacTheme", beautyMacThemeToString(shell.macTheme)},
            {"beautyShellTheme", beautyBackgroundThemeKey(shell.bgType)},
            {"beautyShellPadding", clampedPad},
            {"beautyShellRadius", clampedRadius},
            {"beautyShellTornEdges", clampedTornMask},
            {"beautyShellMinimalShadow", shell.minimalFrameShowShadow},
            {"beautyShellMinimalBorder", shell.minimalFrameBorder},
        }}
    };
    tools3000::core::ConfigManager::instance().mergePatch(patch, "/capture");
}

/// 从 ConfigManager 无损恢复全部美化外壳参数（兼容旧版已有配置，默认不破坏 enabled = false 契约）
inline void loadBeautyShellPreferencesFromConfig(BeautyShellOptions& shell, bool restoreEnabled) {
    auto& config = tools3000::core::ConfigManager::instance();
    if (config.get<int>("/capture/beautyShellDefaultsVersion", 0) < 2) {
        const std::string curShellTheme = config.get<std::string>("/capture/beautyShellTheme", "");
        if (curShellTheme.empty() || curShellTheme == "aurora_purple" || curShellTheme == "studio_slate") {
            config.set<std::string>("/capture/beautyShellTheme", "sunrise_coral");
        }
        config.set<int>("/capture/beautyShellDefaultsVersion", 2);
    }

    shell.bgType = parseBeautyBackgroundThemeKey(
        config.get<std::string>("/capture/beautyShellTheme", "sunrise_coral"));
    shell.style = parseBeautyShellStyle(
        config.get<std::string>("/capture/beautyShellStyle", "canvas"));
    shell.macTheme = parseBeautyMacTheme(
        config.get<std::string>("/capture/beautyShellMacTheme", "auto"));

    const int rawPad = config.get<int>("/capture/beautyShellPadding", kBeautyPaddingAuto);
    shell.padding = (rawPad <= kBeautyPaddingAuto)
        ? kBeautyPaddingAuto
        : std::clamp(rawPad, 0, 128);

    shell.cornerRadius = static_cast<float>(
        std::clamp(config.get<int>("/capture/beautyShellRadius", 12), 0, 64));

    const int rawTorn = config.get<int>("/capture/beautyShellTornEdges", static_cast<int>(kBeautyTornBottom));
    shell.tornEdgesMask = normalizeBeautyTornEdgesMask(static_cast<uint8_t>(rawTorn & 0xFF));
    shell.minimalFrameShowShadow = config.get<bool>("/capture/beautyShellMinimalShadow", true);
    shell.minimalFrameBorder = config.get<bool>("/capture/beautyShellMinimalBorder", true);
    if (!shell.minimalFrameShowShadow && !shell.minimalFrameBorder) {
        shell.minimalFrameBorder = true;
    }

    shell.enabled = restoreEnabled
        ? config.get<bool>("/capture/beautyShellEnabled", false)
        : false;
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTURE_MARKUP_PREFERENCES_H
