#pragma once

#include "core/utils/DpiUtils.h"
#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <string>
#include <string_view>

namespace tools3000::keycast {

/// 按键回显 3x3 九宫格屏幕锚点枚举（单一事实源）
enum class KeycastAnchor : int {
    TopLeft = 0,
    TopCenter = 1,
    TopRight = 2,
    MiddleLeft = 3,
    Center = 4,
    MiddleRight = 5,
    BottomLeft = 6,
    BottomCenter = 7,
    BottomRight = 8
};

enum class KeycastHorizontalAlign : int {
    Left = 0,
    Center = 1,
    Right = 2
};

enum class KeycastVerticalAlign : int {
    Top = 0,
    Middle = 1,
    Bottom = 2
};

/// 经工作区与 DPI 精确计算后的悬浮窗放置几何结果
struct KeycastPlacementRect {
    int x = 0;
    int y = 0;
    int width = 1;
    int height = 1;
    KeycastAnchor anchor = KeycastAnchor::TopLeft;
};

struct KeycastStyle {
    static constexpr int BaseWidth = 800;
    static constexpr int BaseHeight = 160;
    static constexpr int BaseBottomMargin = 64;
    static constexpr float BaseFontSize = 36.0f;

    // 逻辑像素（96 DPI 基准）默认安全边距与微调偏移界限
    static constexpr float BaseMarginX = 32.0f;
    static constexpr float BaseMarginY = 42.0f;
    static constexpr float DockedMarginX = 8.0f;
    static constexpr float DockedMarginY = 12.0f;
    static constexpr int MinOffsetPx = -300;
    static constexpr int MaxOffsetPx = 300;
    static constexpr int DefaultPreviewDurationMs = 1500;
    static constexpr int MinPreviewDurationMs = 500;
    static constexpr int MaxPreviewDurationMs = 5000;

    static constexpr std::array<const char*, 9> CanonicalPositions = {
        "top_left",     "top_center",    "top_right",
        "middle_left",  "center",        "middle_right",
        "bottom_left",  "bottom_center", "bottom_right"
    };

    static SIZE windowSizeForDpi(UINT dpi) noexcept {
        const float scale = tools3000::core::dpi::scaleForDpi(dpi);
        return SIZE{
            tools3000::core::dpi::scaleMetric(BaseWidth, scale),
            tools3000::core::dpi::scaleMetric(BaseHeight, scale)};
    }

    /// 零堆分配内部九宫格位置解析器（全面兼容旧版 6 方位、连字符写法、大小写与 middle_center 别名）
    static bool tryParseAnchor(std::string_view raw, KeycastAnchor& outAnchor) noexcept {
        size_t start = 0;
        size_t end = raw.size();
        while (start < end && std::isspace(static_cast<unsigned char>(raw[start]))) {
            ++start;
        }
        while (end > start && std::isspace(static_cast<unsigned char>(raw[end - 1]))) {
            --end;
        }
        const size_t len = end - start;
        if (len == 0 || len > 16) {
            return false;
        }
        char buf[20] = {};
        for (size_t i = 0; i < len; ++i) {
            const unsigned char ch = static_cast<unsigned char>(raw[start + i]);
            if (ch == '-' || ch == ' ') {
                buf[i] = '_';
            } else {
                buf[i] = static_cast<char>(std::tolower(ch));
            }
        }
        const std::string_view norm(buf, len);
        if (norm == "top_left") { outAnchor = KeycastAnchor::TopLeft; return true; }
        if (norm == "top_center") { outAnchor = KeycastAnchor::TopCenter; return true; }
        if (norm == "top_right") { outAnchor = KeycastAnchor::TopRight; return true; }
        if (norm == "middle_left") { outAnchor = KeycastAnchor::MiddleLeft; return true; }
        if (norm == "center" || norm == "middle_center") { outAnchor = KeycastAnchor::Center; return true; }
        if (norm == "middle_right") { outAnchor = KeycastAnchor::MiddleRight; return true; }
        if (norm == "bottom_left") { outAnchor = KeycastAnchor::BottomLeft; return true; }
        if (norm == "bottom_center") { outAnchor = KeycastAnchor::BottomCenter; return true; }
        if (norm == "bottom_right") { outAnchor = KeycastAnchor::BottomRight; return true; }
        return false;
    }

    /// 规范化九宫格位置字符串（全面兼容旧版 6 方位、连字符写法与 middle_center 别名）
    static std::string normalizePosition(std::string_view raw) {
        KeycastAnchor anchor = KeycastAnchor::TopLeft;
        if (tryParseAnchor(raw, anchor)) {
            return anchorToCanonicalString(anchor);
        }
        return "top_left";
    }

    static bool isValidPositionString(std::string_view raw) noexcept {
        KeycastAnchor anchor = KeycastAnchor::TopLeft;
        return tryParseAnchor(raw, anchor);
    }

    static KeycastAnchor parseAnchor(std::string_view raw) noexcept {
        KeycastAnchor anchor = KeycastAnchor::TopLeft;
        if (tryParseAnchor(raw, anchor)) {
            return anchor;
        }
        return KeycastAnchor::TopLeft;
    }

    static const char* anchorToCanonicalString(KeycastAnchor anchor) noexcept {
        const int idx = static_cast<int>(anchor);
        if (idx >= 0 && idx < static_cast<int>(CanonicalPositions.size())) {
            return CanonicalPositions[static_cast<size_t>(idx)];
        }
        return "top_left";
    }

    static KeycastHorizontalAlign horizontalAlign(KeycastAnchor anchor) noexcept {
        switch (anchor) {
        case KeycastAnchor::TopLeft:
        case KeycastAnchor::MiddleLeft:
        case KeycastAnchor::BottomLeft:
            return KeycastHorizontalAlign::Left;
        case KeycastAnchor::TopCenter:
        case KeycastAnchor::Center:
        case KeycastAnchor::BottomCenter:
            return KeycastHorizontalAlign::Center;
        case KeycastAnchor::TopRight:
        case KeycastAnchor::MiddleRight:
        case KeycastAnchor::BottomRight:
            return KeycastHorizontalAlign::Right;
        }
        return KeycastHorizontalAlign::Left;
    }

    static KeycastVerticalAlign verticalAlign(KeycastAnchor anchor) noexcept {
        switch (anchor) {
        case KeycastAnchor::TopLeft:
        case KeycastAnchor::TopCenter:
        case KeycastAnchor::TopRight:
            return KeycastVerticalAlign::Top;
        case KeycastAnchor::MiddleLeft:
        case KeycastAnchor::Center:
        case KeycastAnchor::MiddleRight:
            return KeycastVerticalAlign::Middle;
        case KeycastAnchor::BottomLeft:
        case KeycastAnchor::BottomCenter:
        case KeycastAnchor::BottomRight:
            return KeycastVerticalAlign::Bottom;
        }
        return KeycastVerticalAlign::Top;
    }

    /// Alt+拖拽或自由定位后按工作区归一化坐标 [0..1] x [0..1] 吸附至最近 3x3 九宫格锚点
    static KeycastAnchor anchorFromNormalizedPoint(float relX, float relY) noexcept {
        const int col = (relX < 0.34f) ? 0 : ((relX > 0.66f) ? 2 : 1);
        const int row = (relY < 0.34f) ? 0 : ((relY > 0.66f) ? 2 : 1);
        return static_cast<KeycastAnchor>(row * 3 + col);
    }

    /// 计算与 KeycastOverlay 渲染管线严格一致的单胶囊外框高度与多行步进
    static void computeCapsuleVerticalMetrics(
        int baseFontSize,
        float dpiScale,
        float& outCapsuleHeight,
        float& outRowStep,
        float& outScaledFontSize) noexcept {
        const float safeScale = (dpiScale > 0.1f) ? dpiScale : 1.0f;
        const float fontSize = (std::max)(12.0f, static_cast<float>(std::clamp(baseFontSize, 12, 120)) * 0.75f) * safeScale;
        const float capHeight = fontSize * 1.25f;
        const float outerInset = std::clamp(fontSize * 0.36f, 5.5f * safeScale, 14.0f * safeScale);
        outCapsuleHeight = capHeight + outerInset * 2.0f;
        outRowStep = outCapsuleHeight + 8.0f * safeScale;
        outScaledFontSize = fontSize;
    }

    /// 纯几何计算 3x3 九宫格悬浮窗外框坐标与尺寸（全自动 DPI 缩放、微调偏移与工作区边界夹紧）
    static KeycastPlacementRect computeOverlayPlacement(
        const RECT& bounds,
        float dpiScale,
        int baseFontSize,
        std::string_view positionStr,
        int offsetX,
        int offsetY,
        bool hasCustomPosition,
        int customX,
        int customY,
        bool docked) noexcept {
        KeycastPlacementRect result{};
        const float safeScale = (dpiScale > 0.1f) ? dpiScale : 1.0f;
        const int boundsW = static_cast<int>(bounds.right - bounds.left);
        const int boundsH = static_cast<int>(bounds.bottom - bounds.top);
        if (boundsW <= 0 || boundsH <= 0) {
            return result;
        }

        const float targetW = static_cast<float>(boundsW);
        const float targetH = static_cast<float>(boundsH);
        float capsuleHeight = 0.0f;
        float rowStep = 0.0f;
        float scaledFontSize = 0.0f;
        computeCapsuleVerticalMetrics(baseFontSize, safeScale, capsuleHeight, rowStep, scaledFontSize);

        int newWidth = 0;
        int newHeight = 0;
        if (docked) {
            newWidth = static_cast<int>((std::max)(88.0f, targetW - 16.0f * safeScale));
            newHeight = static_cast<int>((std::max)(
                capsuleHeight + 12.0f * safeScale,
                (std::min)(targetH * 0.48f, rowStep * 2.5f + 20.0f * safeScale)));
        } else {
            newWidth = static_cast<int>((std::min)(
                targetW * 0.70f,
                (std::max)(1200.0f * safeScale, targetW * 0.50f + 64.0f * safeScale)));
            newHeight = static_cast<int>((std::min)(
                targetH * 0.85f,
                rowStep * 3.6f + 32.0f * safeScale));
        }
        newWidth = std::clamp(newWidth, 1, boundsW);
        newHeight = std::clamp(newHeight, 1, boundsH);

        const int marginX = (std::max)(1, static_cast<int>(std::lround((docked ? DockedMarginX : BaseMarginX) * safeScale)));
        const int marginY = (std::max)(1, static_cast<int>(std::lround((docked ? DockedMarginY : BaseMarginY) * safeScale)));

        const KeycastAnchor anchor = parseAnchor(positionStr);
        const int maxX = (std::max)(static_cast<int>(bounds.left), static_cast<int>(bounds.right) - newWidth);
        const int maxY = (std::max)(static_cast<int>(bounds.top), static_cast<int>(bounds.bottom) - newHeight);

        int x = bounds.left + marginX;
        int y = bounds.top + marginY;

        if (!docked && hasCustomPosition) {
            x = std::clamp(customX, static_cast<int>(bounds.left), maxX);
            y = std::clamp(customY, static_cast<int>(bounds.top), maxY);
        } else {
            switch (horizontalAlign(anchor)) {
            case KeycastHorizontalAlign::Left:
                x = bounds.left + marginX;
                break;
            case KeycastHorizontalAlign::Center:
                x = bounds.left + (boundsW - newWidth) / 2;
                break;
            case KeycastHorizontalAlign::Right:
                x = bounds.right - newWidth - marginX;
                break;
            }

            switch (verticalAlign(anchor)) {
            case KeycastVerticalAlign::Top:
                y = bounds.top + marginY;
                break;
            case KeycastVerticalAlign::Middle:
                y = bounds.top + (boundsH - newHeight) / 2;
                break;
            case KeycastVerticalAlign::Bottom:
                y = bounds.bottom - newHeight - marginY;
                break;
            }

            if (!docked) {
                const int clampedOffX = std::clamp(offsetX, MinOffsetPx, MaxOffsetPx);
                const int clampedOffY = std::clamp(offsetY, MinOffsetPx, MaxOffsetPx);
                x += static_cast<int>(std::lround(static_cast<float>(clampedOffX) * safeScale));
                y += static_cast<int>(std::lround(static_cast<float>(clampedOffY) * safeScale));
            }

            x = std::clamp(x, static_cast<int>(bounds.left), maxX);
            y = std::clamp(y, static_cast<int>(bounds.top), maxY);
        }

        result.x = x;
        result.y = y;
        result.width = newWidth;
        result.height = newHeight;
        result.anchor = anchor;
        return result;
    }

    /// 计算单行按键胶囊在屏幕坐标系内的真实可见矩形（与 KeycastOverlay::render 排版 1:1 对齐）
    static RECT computeSingleCapsuleScreenRect(
        const KeycastPlacementRect& placement,
        float capsuleWidth,
        int baseFontSize,
        float dpiScale,
        bool docked) noexcept {
        const float safeScale = (dpiScale > 0.1f) ? dpiScale : 1.0f;
        float capsuleHeight = 0.0f;
        float rowStep = 0.0f;
        float scaledFontSize = 0.0f;
        computeCapsuleVerticalMetrics(baseFontSize, safeScale, capsuleHeight, rowStep, scaledFontSize);

        const float edgePad = (docked ? 6.0f : 12.0f) * safeScale;
        const float topSafePad = (docked ? 8.0f : 14.0f) * safeScale;
        const float maxAvailW = (std::max)(48.0f, static_cast<float>(placement.width) - edgePad * 2.0f);
        const float clampedW = std::clamp(capsuleWidth, 1.0f, maxAvailW);

        float localX = edgePad;
        switch (horizontalAlign(placement.anchor)) {
        case KeycastHorizontalAlign::Left:
            localX = edgePad;
            break;
        case KeycastHorizontalAlign::Center:
            localX = (static_cast<float>(placement.width) - clampedW) / 2.0f;
            break;
        case KeycastHorizontalAlign::Right:
            localX = static_cast<float>(placement.width) - edgePad - clampedW;
            break;
        }

        float localY = topSafePad;
        switch (verticalAlign(placement.anchor)) {
        case KeycastVerticalAlign::Top:
            localY = topSafePad;
            break;
        case KeycastVerticalAlign::Middle:
            localY = (std::max)(4.0f * safeScale, (static_cast<float>(placement.height) - capsuleHeight) / 2.0f);
            break;
        case KeycastVerticalAlign::Bottom:
            localY = (std::max)(4.0f * safeScale, static_cast<float>(placement.height) - capsuleHeight - scaledFontSize * 0.35f);
            break;
        }

        const int left = placement.x + static_cast<int>(std::lround(localX));
        const int top = placement.y + static_cast<int>(std::lround(localY));
        const int right = left + static_cast<int>(std::lround(clampedW));
        const int bottom = top + static_cast<int>(std::lround(capsuleHeight));
        return RECT{left, top, right, bottom};
    }
};

}  // namespace tools3000::keycast

