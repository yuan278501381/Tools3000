#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScreenAnnotatorTypes.h — 屏幕实时画图 / 标注子系统纯数据结构与几何策略库
//
// 设计原则:
//   1. Header-Only 纯逻辑与零 Win32 窗口副作用，供渲染引擎与离线单元测试共享单一事实源 (SSOT)；
//   2. 完整承载 7 大笔刷工具、6 款高对比演示色、Shift 角度/等比约束、Catmull-Rom 贝塞尔平滑、
//      数位板压感笔锋曲线、对象级橡皮擦解析命中测试、命令式撤销/重做栈与工具栏跨 DPI 布局；
//   3. 严格遵守 FocusAssistAvoidance (vw - 1, vh - 1) 避让规约，零硬编码魔术数，零 Emoji。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_SCREENANNOTATORTYPES_H
#define TOOLS3000_UI_SCREENANNOTATORTYPES_H

#include <nlohmann/json.hpp>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <limits>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::ui {

// ── 全局常量单一事实源 ────────────────────────────────────────────────────────
inline constexpr const char* kScreenAnnotatorHotkeyName = "Toggle Screen Annotator";
inline constexpr const char* kDefaultScreenAnnotatorHotkey = "Ctrl+Alt+D";
inline constexpr const char* kScreenAnnotatorConfigPrefix = "/screenAnnotator";

inline constexpr float kAnnotatorMinStrokeWidth = 2.0f;
inline constexpr float kAnnotatorMaxStrokeWidth = 24.0f;
inline constexpr float kAnnotatorDefaultStrokeWidth = 4.0f;
inline constexpr float kAnnotatorMinFontSize = 14.0f;
inline constexpr float kAnnotatorMaxFontSize = 72.0f;
inline constexpr float kAnnotatorDefaultFontSize = 26.0f;
inline constexpr float kAnnotatorDefaultHighlighterOpacity = 0.36f;
inline constexpr float kAnnotatorMinHighlighterOpacity = 0.15f;
inline constexpr float kAnnotatorMaxHighlighterOpacity = 0.75f;
inline constexpr float kAnnotatorHighlighterWidthFactor = 3.2f;

inline constexpr float kAnnotatorPressureMinFactor = 0.45f;
inline constexpr float kAnnotatorPressureMaxFactor = 1.65f;
inline constexpr float kAnnotatorMaxPenPressureRaw = 1024.0f;
inline constexpr float kAnnotatorPressureSmoothAlpha = 0.35f;

inline constexpr size_t kAnnotatorMaxHistoryDepth = 128;
inline constexpr size_t kAnnotatorMaxStrokePoints = 16384;
inline constexpr float kAnnotatorPi = 3.14159265358979323846f;

/// 画板 8 大工具枚举（顺序对应快捷键 1~8；非编辑态另支持 T 键秒切文本备注）
enum class AnnotatorTool : uint8_t {
    Pen = 0,          // 1: 自由手写画笔（支持平滑曲线与压感笔锋）
    Highlighter = 1,  // 2: 半透明荧光笔
    Line = 2,         // 3: 直线（Shift 吸附 45°）
    Arrow = 3,        // 4: 现代精工矢量箭头（Shift 吸附 45°）
    Rect = 4,         // 5: 矩形（Shift 锁定正方形）
    Ellipse = 5,      // 6: 椭圆（Shift 锁定正圆）
    Text = 6,         // 7 / T: 文本备注（高反差矢量描边字幕 + 中文 IME 跟随 + 拖拽/双击重编辑）
    Eraser = 7,       // 8: 对象级精准橡皮擦（支持撤销）
};

inline constexpr size_t kAnnotatorToolCount = 8;

/// 画板运行态枚举
enum class AnnotatorMode : uint8_t {
    Inactive = 0,     // 未激活（零显存占用、窗口隐藏/释放）
    Drawing = 1,      // 绘画态（画布拦截鼠标与数位板输入）
    Passthrough = 2,  // 穿透保留态（标注悬浮置顶，鼠标 100% 穿透底层应用，工具栏仍可点击）
};

/// 持久化配置契约（对应 /screenAnnotator/*）
struct ScreenAnnotatorSettings {
    bool enabled = true;
    std::string defaultTool = "pen";
    std::string defaultColor = "#EF4444";
    float defaultStrokeWidth = kAnnotatorDefaultStrokeWidth;
    float defaultFontSize = kAnnotatorDefaultFontSize;
    float highlighterOpacity = kAnnotatorDefaultHighlighterOpacity;
    std::string exitBehavior = "clear";  // "clear" | "keep"
    bool enablePenPressure = true;
    bool showToolbar = true;
};

/// 预置 6 款高对比演示色条目（对标 ZoomIt 字母快捷键 R/B/Y/G/O/W）
struct AnnotatorColorPreset {
    const char* hex;
    char shortcutKey;
    uint8_t r;
    uint8_t g;
    uint8_t b;
};

inline constexpr std::array<AnnotatorColorPreset, 6> kAnnotatorColorPalette = {{
    {"#EF4444", 'R', 0xEF, 0x44, 0x44},  // 醒目红
    {"#3B82F6", 'B', 0x3B, 0x82, 0xF6},  // 电光蓝
    {"#FACC15", 'Y', 0xFA, 0xCC, 0x15},  // 荧光黄
    {"#10B981", 'G', 0x10, 0xB9, 0x81},  // 翡翠绿
    {"#F97316", 'O', 0xF9, 0x73, 0x16},  // 亮橙
    {"#FFFFFF", 'W', 0xFF, 0xFF, 0xFF},  // 纯白
}};

/// 归一化 RGBA 浮点颜色（平台无关，与 D2D1_COLOR_F 同构）
struct AnnotatorColorF {
    float r = 0.937255f;
    float g = 0.266667f;
    float b = 0.266667f;
    float a = 1.0f;
};

/// 屏幕二维几何点与归一化压感
struct AnnotatorPoint {
    float x = 0.0f;
    float y = 0.0f;
    float pressure = 0.5f;  // 0.0 ~ 1.0，鼠标默认恒定 0.5
};

/// 平台无关二维矩形
struct AnnotatorRectF {
    float left = 0.0f;
    float top = 0.0f;
    float right = 0.0f;
    float bottom = 0.0f;

    constexpr float width() const noexcept { return right - left; }
    constexpr float height() const noexcept { return bottom - top; }
    constexpr float centerX() const noexcept { return (left + right) * 0.5f; }
    constexpr float centerY() const noexcept { return (top + bottom) * 0.5f; }
    constexpr bool contains(float x, float y, float pad = 0.0f) const noexcept {
        return x >= left - pad && x <= right + pad && y >= top - pad && y <= bottom + pad;
    }
};

/// 平台无关整型视口矩形
struct AnnotatorIntRect {
    int x = 0;
    int y = 0;
    int width = 0;
    int height = 0;

    constexpr bool operator==(const AnnotatorIntRect& o) const noexcept {
        return x == o.x && y == o.y && width == o.width && height == o.height;
    }
};

/// 单个矢量标注图元（含文本备注图元：points[0]=左上锚点, points[1]=布局测量右下角）
struct AnnotatorStroke {
    uint64_t id = 0;
    AnnotatorTool tool = AnnotatorTool::Pen;
    AnnotatorColorF color{};
    float strokeWidth = kAnnotatorDefaultStrokeWidth;
    float fontSize = kAnnotatorDefaultFontSize;
    bool variableWidth = false;  // 仅数位板压感开启且有效时置 true
    std::vector<AnnotatorPoint> points;
    std::string text;            // UTF-8 文本备注正文（仅 tool == AnnotatorTool::Text 有效）

    constexpr bool isText() const noexcept { return tool == AnnotatorTool::Text; }
};

/// 三次贝塞尔曲线段（用于 Catmull-Rom 平滑矢量渲染）
struct AnnotatorCubicSegment {
    AnnotatorPoint p0{};
    AnnotatorPoint c1{};
    AnnotatorPoint c2{};
    AnnotatorPoint p1{};
};

/// 现代精工锥形矢量箭头解析几何
struct AnnotatorArrowGeometry {
    bool valid = false;
    AnnotatorPoint shaftStart{};
    AnnotatorPoint shaftEnd{};   // 杆身终点止于箭头颈部，避免圆头穿出尖端
    AnnotatorPoint tip{};        // 箭头尖端
    AnnotatorPoint leftWing{};   // 左翼外角
    AnnotatorPoint notch{};      // 尾部微内凹燕尾颈点
    AnnotatorPoint rightWing{};  // 右翼外角
};

// ── 工具 / 颜色 / 配置辅助纯函数 ──────────────────────────────────────────────

inline constexpr const char* annotatorToolToString(AnnotatorTool tool) noexcept {
    switch (tool) {
        case AnnotatorTool::Pen:         return "pen";
        case AnnotatorTool::Highlighter: return "highlighter";
        case AnnotatorTool::Line:        return "line";
        case AnnotatorTool::Arrow:       return "arrow";
        case AnnotatorTool::Rect:        return "rect";
        case AnnotatorTool::Ellipse:     return "ellipse";
        case AnnotatorTool::Text:        return "text";
        case AnnotatorTool::Eraser:      return "eraser";
        default:                         return "pen";
    }
}

inline AnnotatorTool annotatorToolFromString(std::string_view name) noexcept {
    if (name == "pen") return AnnotatorTool::Pen;
    if (name == "highlighter") return AnnotatorTool::Highlighter;
    if (name == "line") return AnnotatorTool::Line;
    if (name == "arrow") return AnnotatorTool::Arrow;
    if (name == "rect" || name == "rectangle") return AnnotatorTool::Rect;
    if (name == "ellipse" || name == "circle") return AnnotatorTool::Ellipse;
    if (name == "text" || name == "text_note") return AnnotatorTool::Text;
    if (name == "eraser") return AnnotatorTool::Eraser;
    return AnnotatorTool::Pen;
}

inline bool parseAnnotatorHexColor(std::string_view hex, AnnotatorColorF& outColor, float alpha = 1.0f) noexcept {
    if (!hex.empty() && hex.front() == '#') {
        hex.remove_prefix(1);
    }
    if (hex.size() != 6) {
        return false;
    }
    auto nibble = [](char ch) noexcept -> int {
        if (ch >= '0' && ch <= '9') return ch - '0';
        if (ch >= 'a' && ch <= 'f') return ch - 'a' + 10;
        if (ch >= 'A' && ch <= 'F') return ch - 'A' + 10;
        return -1;
    };
    const int d0 = nibble(hex[0]);
    const int d1 = nibble(hex[1]);
    const int d2 = nibble(hex[2]);
    const int d3 = nibble(hex[3]);
    const int d4 = nibble(hex[4]);
    const int d5 = nibble(hex[5]);
    if (d0 < 0 || d1 < 0 || d2 < 0 || d3 < 0 || d4 < 0 || d5 < 0) {
        return false;
    }
    outColor.r = static_cast<float>((d0 << 4) | d1) / 255.0f;
    outColor.g = static_cast<float>((d2 << 4) | d3) / 255.0f;
    outColor.b = static_cast<float>((d4 << 4) | d5) / 255.0f;
    outColor.a = std::clamp(alpha, 0.0f, 1.0f);
    return true;
}

inline std::string normalizeAnnotatorHexColor(std::string_view raw, std::string_view fallback = "#EF4444") {
    AnnotatorColorF parsed{};
    if (!parseAnnotatorHexColor(raw, parsed, 1.0f)) {
        return std::string(fallback);
    }
    static constexpr char kHex[] = "0123456789ABCDEF";
    const auto toByte = [](float v) noexcept -> uint8_t {
        return static_cast<uint8_t>(std::clamp(static_cast<int>(std::lround(v * 255.0f)), 0, 255));
    };
    const uint8_t r = toByte(parsed.r);
    const uint8_t g = toByte(parsed.g);
    const uint8_t b = toByte(parsed.b);
    std::string out(7, '#');
    out[1] = kHex[(r >> 4) & 0x0F];
    out[2] = kHex[r & 0x0F];
    out[3] = kHex[(g >> 4) & 0x0F];
    out[4] = kHex[g & 0x0F];
    out[5] = kHex[(b >> 4) & 0x0F];
    out[6] = kHex[b & 0x0F];
    return out;
}

inline AnnotatorColorF resolveAnnotatorColor(std::string_view hex, float alpha = 1.0f) noexcept {
    AnnotatorColorF c{};
    if (!parseAnnotatorHexColor(hex, c, alpha)) {
        c = AnnotatorColorF{
            static_cast<float>(kAnnotatorColorPalette[0].r) / 255.0f,
            static_cast<float>(kAnnotatorColorPalette[0].g) / 255.0f,
            static_cast<float>(kAnnotatorColorPalette[0].b) / 255.0f,
            std::clamp(alpha, 0.0f, 1.0f),
        };
    }
    return c;
}

inline std::optional<AnnotatorTool> annotatorToolForShortcutVk(uint32_t vk) noexcept {
    switch (vk) {
        case '1': case 0x61: return AnnotatorTool::Pen;          // '1' / VK_NUMPAD1
        case '2': case 0x62: return AnnotatorTool::Highlighter;  // '2' / VK_NUMPAD2
        case '3': case 0x63: return AnnotatorTool::Line;         // '3' / VK_NUMPAD3
        case '4': case 0x64: return AnnotatorTool::Arrow;        // '4' / VK_NUMPAD4
        case '5': case 0x65: return AnnotatorTool::Rect;         // '5' / VK_NUMPAD5
        case '6': case 0x66: return AnnotatorTool::Ellipse;      // '6' / VK_NUMPAD6
        case '7': case 0x67: case 'T': return AnnotatorTool::Text;  // '7' / VK_NUMPAD7 / 'T'
        case '8': case 0x68: return AnnotatorTool::Eraser;       // '8' / VK_NUMPAD8
        default:             return std::nullopt;
    }
}

inline std::optional<size_t> annotatorColorIndexForShortcutVk(uint32_t vk) noexcept {
    for (size_t i = 0; i < kAnnotatorColorPalette.size(); ++i) {
        if (vk == static_cast<uint32_t>(kAnnotatorColorPalette[i].shortcutKey)) {
            return i;
        }
    }
    return std::nullopt;
}

inline float clampAnnotatorStrokeWidth(float width) noexcept {
    if (!std::isfinite(width)) {
        return kAnnotatorDefaultStrokeWidth;
    }
    return std::clamp(width, kAnnotatorMinStrokeWidth, kAnnotatorMaxStrokeWidth);
}

inline float stepAnnotatorStrokeWidth(float currentWidth, float delta) noexcept {
    return clampAnnotatorStrokeWidth(std::round((currentWidth + delta) * 2.0f) * 0.5f);
}

inline float stepAnnotatorStrokeWidthByWheel(float currentWidth, int wheelDelta) noexcept {
    if (wheelDelta == 0) return clampAnnotatorStrokeWidth(currentWidth);
    const float step = (currentWidth >= 12.0f) ? 2.0f : 1.0f;
    return stepAnnotatorStrokeWidth(currentWidth, wheelDelta > 0 ? step : -step);
}

inline float clampAnnotatorFontSize(float fontSize) noexcept {
    if (!std::isfinite(fontSize)) {
        return kAnnotatorDefaultFontSize;
    }
    return std::clamp(std::round(fontSize), kAnnotatorMinFontSize, kAnnotatorMaxFontSize);
}

inline float stepAnnotatorFontSize(float currentSize, float delta) noexcept {
    return clampAnnotatorFontSize(currentSize + delta);
}

inline float stepAnnotatorFontSizeByWheel(float currentSize, int wheelDelta) noexcept {
    if (wheelDelta == 0) return clampAnnotatorFontSize(currentSize);
    const float step = (currentSize >= 40.0f) ? 4.0f : 2.0f;
    return stepAnnotatorFontSize(currentSize, wheelDelta > 0 ? step : -step);
}

inline float cycleAnnotatorFontSizePreset(float currentSize) noexcept {
    static constexpr std::array<float, 5> kFontPresets = {18.0f, 24.0f, 32.0f, 42.0f, 56.0f};
    for (float v : kFontPresets) {
        if (v > currentSize + 1.0f) {
            return v;
        }
    }
    return kFontPresets.front();
}

inline ScreenAnnotatorSettings normalizeScreenAnnotatorSettings(const ScreenAnnotatorSettings& raw) {
    ScreenAnnotatorSettings s = raw;
    s.defaultTool = annotatorToolToString(annotatorToolFromString(s.defaultTool));
    if (s.defaultTool == "eraser") {
        // 默认启动画笔不落到橡皮擦，确保打开画板第一笔即可画图
        s.defaultTool = "pen";
    }
    s.defaultColor = normalizeAnnotatorHexColor(s.defaultColor, "#EF4444");
    s.defaultStrokeWidth = clampAnnotatorStrokeWidth(s.defaultStrokeWidth);
    s.defaultFontSize = clampAnnotatorFontSize(s.defaultFontSize);
    if (!std::isfinite(s.highlighterOpacity)) {
        s.highlighterOpacity = kAnnotatorDefaultHighlighterOpacity;
    }
    s.highlighterOpacity = std::clamp(
        s.highlighterOpacity, kAnnotatorMinHighlighterOpacity, kAnnotatorMaxHighlighterOpacity);
    if (s.exitBehavior != "keep") {
        s.exitBehavior = "clear";
    }
    return s;
}

inline nlohmann::json screenAnnotatorSettingsToJson(const ScreenAnnotatorSettings& raw) {
    const ScreenAnnotatorSettings s = normalizeScreenAnnotatorSettings(raw);
    return nlohmann::json{
        {"enabled", s.enabled},
        {"defaultTool", s.defaultTool},
        {"defaultColor", s.defaultColor},
        {"defaultStrokeWidth", s.defaultStrokeWidth},
        {"defaultFontSize", s.defaultFontSize},
        {"highlighterOpacity", s.highlighterOpacity},
        {"exitBehavior", s.exitBehavior},
        {"enablePenPressure", s.enablePenPressure},
        {"showToolbar", s.showToolbar},
    };
}

inline ScreenAnnotatorSettings applyScreenAnnotatorSettingsPatch(
    const ScreenAnnotatorSettings& base,
    const nlohmann::json& patch) {
    ScreenAnnotatorSettings s = base;
    if (patch.is_object()) {
        if (patch.contains("enabled") && patch["enabled"].is_boolean()) {
            s.enabled = patch["enabled"].get<bool>();
        }
        if (patch.contains("defaultTool") && patch["defaultTool"].is_string()) {
            s.defaultTool = patch["defaultTool"].get<std::string>();
        }
        if (patch.contains("defaultColor") && patch["defaultColor"].is_string()) {
            s.defaultColor = patch["defaultColor"].get<std::string>();
        }
        if (patch.contains("defaultStrokeWidth") && patch["defaultStrokeWidth"].is_number()) {
            s.defaultStrokeWidth = static_cast<float>(patch["defaultStrokeWidth"].get<double>());
        }
        if (patch.contains("defaultFontSize") && patch["defaultFontSize"].is_number()) {
            s.defaultFontSize = static_cast<float>(patch["defaultFontSize"].get<double>());
        }
        if (patch.contains("highlighterOpacity") && patch["highlighterOpacity"].is_number()) {
            s.highlighterOpacity = static_cast<float>(patch["highlighterOpacity"].get<double>());
        }
        if (patch.contains("exitBehavior") && patch["exitBehavior"].is_string()) {
            s.exitBehavior = patch["exitBehavior"].get<std::string>();
        }
        if (patch.contains("enablePenPressure") && patch["enablePenPressure"].is_boolean()) {
            s.enablePenPressure = patch["enablePenPressure"].get<bool>();
        }
        if (patch.contains("showToolbar") && patch["showToolbar"].is_boolean()) {
            s.showToolbar = patch["showToolbar"].get<bool>();
        }
    }
    return normalizeScreenAnnotatorSettings(s);
}

// ── 压感线宽映射与平滑滤波 ────────────────────────────────────────────────────

/// 将 Windows POINTER_PEN_INFO::pressure (0..1024) 归一化至 [0.0, 1.0]
inline float normalizePenPressureRaw(uint32_t rawPressure) noexcept {
    return std::clamp(static_cast<float>(rawPressure) / kAnnotatorMaxPenPressureRaw, 0.0f, 1.0f);
}

/// 压感指数移动平均 (EMA) 低通滤波，消除轻触抖动
inline float smoothPenPressure(float prevNormalized, float currNormalized,
                               float alpha = kAnnotatorPressureSmoothAlpha) noexcept {
    const float a = std::clamp(alpha, 0.05f, 1.0f);
    const float p0 = std::clamp(prevNormalized, 0.0f, 1.0f);
    const float p1 = std::clamp(currNormalized, 0.0f, 1.0f);
    return p0 + (p1 - p0) * a;
}

/// 根据基础线宽与归一化压感计算当前笔锋宽度（0.45x ~ 1.65x）
inline float computePressureStrokeWidth(float baseWidth,
                                        float normalizedPressure,
                                        bool pressureActive) noexcept {
    const float clampedBase = clampAnnotatorStrokeWidth(baseWidth);
    if (!pressureActive) {
        return clampedBase;
    }
    const float p = std::clamp(normalizedPressure, 0.0f, 1.0f);
    // 轻微 gamma 曲线 (p^0.85)，轻落出细锋、正常力度接近 1.0x、重压饱满放大至 1.65x
    const float curved = std::pow(p, 0.85f);
    const float factor = kAnnotatorPressureMinFactor +
                         (kAnnotatorPressureMaxFactor - kAnnotatorPressureMinFactor) * curved;
    return std::clamp(clampedBase * factor, 1.0f, kAnnotatorMaxStrokeWidth * kAnnotatorPressureMaxFactor);
}

// ── Shift 几何约束 (45° 吸附 / 正方形 / 正圆) ──────────────────────────────────

inline AnnotatorPoint constrainShapeEndpoint(AnnotatorTool tool,
                                             const AnnotatorPoint& start,
                                             const AnnotatorPoint& rawEnd,
                                             bool shiftHeld) noexcept {
    if (!shiftHeld) {
        return rawEnd;
    }
    const float dx = rawEnd.x - start.x;
    const float dy = rawEnd.y - start.y;

    if (tool == AnnotatorTool::Line || tool == AnnotatorTool::Arrow) {
        const float dist = std::hypot(dx, dy);
        if (dist < 1e-4f) {
            return rawEnd;
        }
        const float rawAngle = std::atan2(dy, dx);
        constexpr float kStepRad = kAnnotatorPi * 0.25f;  // 45°
        const float snappedAngle = std::round(rawAngle / kStepRad) * kStepRad;
        // 按原位移在吸附方向上的正交投影决定长度，拖拽手感最自然跟手
        const float dirX = std::cos(snappedAngle);
        const float dirY = std::sin(snappedAngle);
        const float proj = (std::max)(0.0f, dx * dirX + dy * dirY);
        return AnnotatorPoint{
            start.x + dirX * proj,
            start.y + dirY * proj,
            rawEnd.pressure,
        };
    }

    if (tool == AnnotatorTool::Rect || tool == AnnotatorTool::Ellipse) {
        const float side = (std::max)(std::fabs(dx), std::fabs(dy));
        const float sx = (dx < 0.0f) ? -1.0f : 1.0f;
        const float sy = (dy < 0.0f) ? -1.0f : 1.0f;
        return AnnotatorPoint{
            start.x + sx * side,
            start.y + sy * side,
            rawEnd.pressure,
        };
    }

    return rawEnd;
}

// ── 现代精工锥形矢量箭头几何计算 ──────────────────────────────────────────────

inline AnnotatorArrowGeometry computeArrowGeometry(const AnnotatorPoint& start,
                                                   const AnnotatorPoint& end,
                                                   float strokeWidth) noexcept {
    AnnotatorArrowGeometry geo{};
    const float dx = end.x - start.x;
    const float dy = end.y - start.y;
    const float len = std::hypot(dx, dy);
    if (!std::isfinite(len) || len < 2.0f) {
        return geo;
    }

    const float ux = dx / len;
    const float uy = dy / len;
    const float px = -uy;  // 左法向单位向量
    const float py = ux;

    const float sw = (std::max)(1.5f, strokeWidth);
    const float headLen = (std::min)(len * 0.65f, std::clamp(sw * 3.8f + 8.0f, 14.0f, 48.0f));
    const float headHalfWidth = headLen * 0.44f;
    const float notchOffset = headLen * 0.78f;

    geo.valid = true;
    geo.shaftStart = start;
    geo.tip = end;
    geo.notch = AnnotatorPoint{end.x - ux * notchOffset, end.y - uy * notchOffset, end.pressure};
    // 杆身终止于燕尾内凹处内侧 0.25*sw，彻底防止圆帽越过尖端形成突兀毛刺
    const float shaftTrim = (std::min)(len, notchOffset + sw * 0.15f);
    geo.shaftEnd = AnnotatorPoint{end.x - ux * shaftTrim, end.y - uy * shaftTrim, end.pressure};

    const float baseX = end.x - ux * headLen;
    const float baseY = end.y - uy * headLen;
    geo.leftWing = AnnotatorPoint{baseX + px * headHalfWidth, baseY + py * headHalfWidth, end.pressure};
    geo.rightWing = AnnotatorPoint{baseX - px * headHalfWidth, baseY - py * headHalfWidth, end.pressure};
    return geo;
}

// ── 自由手写平滑：去抖采样 + Catmull-Rom 转三次贝塞尔 ─────────────────────────

inline bool shouldAppendFreehandPoint(const std::vector<AnnotatorPoint>& points,
                                      const AnnotatorPoint& candidate,
                                      float minDistPx = 1.75f) noexcept {
    if (points.empty()) {
        return true;
    }
    if (points.size() >= kAnnotatorMaxStrokePoints) {
        return false;
    }
    const auto& last = points.back();
    const float dx = candidate.x - last.x;
    const float dy = candidate.y - last.y;
    return (dx * dx + dy * dy) >= (minDistPx * minDistPx);
}

/// 将有序采样点列转换为平滑 Catmull-Rom 三次贝塞尔段序列（张力系数 tension = 0.5）
inline std::vector<AnnotatorCubicSegment> buildCatmullRomCubicSegments(
    const std::vector<AnnotatorPoint>& points,
    float tension = 0.5f) {
    std::vector<AnnotatorCubicSegment> segs;
    if (points.size() < 2) {
        return segs;
    }
    const float t = std::clamp(tension, 0.0f, 1.0f);
    const float k = t / 3.0f;
    const size_t n = points.size();
    segs.reserve(n - 1);

    for (size_t i = 0; i + 1 < n; ++i) {
        const AnnotatorPoint& pm1 = (i == 0) ? points[0] : points[i - 1];
        const AnnotatorPoint& p0 = points[i];
        const AnnotatorPoint& p1 = points[i + 1];
        const AnnotatorPoint& p2 = (i + 2 < n) ? points[i + 2] : points[n - 1];

        AnnotatorCubicSegment seg{};
        seg.p0 = p0;
        seg.p1 = p1;
        seg.c1 = AnnotatorPoint{
            p0.x + (p1.x - pm1.x) * k,
            p0.y + (p1.y - pm1.y) * k,
            p0.pressure,
        };
        seg.c2 = AnnotatorPoint{
            p1.x - (p2.x - p0.x) * k,
            p1.y - (p2.y - p0.y) * k,
            p1.pressure,
        };
        segs.push_back(seg);
    }
    return segs;
}

// ── 对象级橡皮擦解析几何命中测试 ──────────────────────────────────────────────

inline float distancePointToSegment(float px, float py,
                                    float ax, float ay,
                                    float bx, float by) noexcept {
    const float abx = bx - ax;
    const float aby = by - ay;
    const float lenSq = abx * abx + aby * aby;
    if (lenSq <= 1e-6f) {
        return std::hypot(px - ax, py - ay);
    }
    const float t = std::clamp(((px - ax) * abx + (py - ay) * aby) / lenSq, 0.0f, 1.0f);
    const float projX = ax + t * abx;
    const float projY = ay + t * aby;
    return std::hypot(px - projX, py - projY);
}

inline AnnotatorRectF computeStrokeBounds(const AnnotatorStroke& stroke) noexcept {
    if (stroke.points.empty()) {
        return AnnotatorRectF{};
    }
    if (stroke.tool == AnnotatorTool::Text) {
        const float x0 = stroke.points[0].x;
        const float y0 = stroke.points[0].y;
        float x1 = x0 + (std::max)(24.0f, stroke.fontSize * 1.4f);
        float y1 = y0 + (std::max)(24.0f, stroke.fontSize * 1.35f);
        if (stroke.points.size() >= 2) {
            x1 = (std::max)(x0 + 16.0f, stroke.points[1].x);
            y1 = (std::max)(y0 + 16.0f, stroke.points[1].y);
        }
        const float pad = 4.0f;
        return AnnotatorRectF{x0 - pad, y0 - pad, x1 + pad, y1 + pad};
    }
    float minX = stroke.points[0].x;
    float minY = stroke.points[0].y;
    float maxX = minX;
    float maxY = minY;
    for (const auto& pt : stroke.points) {
        minX = (std::min)(minX, pt.x);
        minY = (std::min)(minY, pt.y);
        maxX = (std::max)(maxX, pt.x);
        maxY = (std::max)(maxY, pt.y);
    }
    const float extra = (stroke.tool == AnnotatorTool::Highlighter)
        ? (stroke.strokeWidth * kAnnotatorHighlighterWidthFactor * 0.6f)
        : (stroke.tool == AnnotatorTool::Arrow
            ? (std::max)(stroke.strokeWidth * 2.5f, 24.0f)
            : stroke.strokeWidth * kAnnotatorPressureMaxFactor);
    return AnnotatorRectF{minX - extra, minY - extra, maxX + extra, maxY + extra};
}

inline bool hitTestStrokePoint(const AnnotatorStroke& stroke,
                               float px, float py,
                               float eraserRadius = 10.0f) noexcept {
    if (stroke.points.empty()) {
        return false;
    }

    const float visualHalfWidth = (stroke.tool == AnnotatorTool::Highlighter)
        ? (stroke.strokeWidth * kAnnotatorHighlighterWidthFactor * 0.5f)
        : (stroke.strokeWidth * 0.5f);
    const float threshold = (std::max)(eraserRadius, visualHalfWidth + 5.0f);

    const AnnotatorRectF bounds = computeStrokeBounds(stroke);
    if (!bounds.contains(px, py, threshold)) {
        return false;
    }

    switch (stroke.tool) {
        case AnnotatorTool::Pen:
        case AnnotatorTool::Highlighter: {
            if (stroke.points.size() == 1) {
                return std::hypot(px - stroke.points[0].x, py - stroke.points[0].y) <= threshold;
            }
            for (size_t i = 1; i < stroke.points.size(); ++i) {
                if (distancePointToSegment(px, py,
                                           stroke.points[i - 1].x, stroke.points[i - 1].y,
                                           stroke.points[i].x, stroke.points[i].y) <= threshold) {
                    return true;
                }
            }
            return false;
        }
        case AnnotatorTool::Line: {
            if (stroke.points.size() < 2) return false;
            return distancePointToSegment(px, py,
                                          stroke.points.front().x, stroke.points.front().y,
                                          stroke.points.back().x, stroke.points.back().y) <= threshold;
        }
        case AnnotatorTool::Arrow: {
            if (stroke.points.size() < 2) return false;
            const auto& a = stroke.points.front();
            const auto& b = stroke.points.back();
            if (distancePointToSegment(px, py, a.x, a.y, b.x, b.y) <= threshold) {
                return true;
            }
            const auto geo = computeArrowGeometry(a, b, stroke.strokeWidth);
            if (!geo.valid) return false;
            return distancePointToSegment(px, py, geo.tip.x, geo.tip.y, geo.leftWing.x, geo.leftWing.y) <= threshold ||
                   distancePointToSegment(px, py, geo.tip.x, geo.tip.y, geo.rightWing.x, geo.rightWing.y) <= threshold;
        }
        case AnnotatorTool::Rect: {
            if (stroke.points.size() < 2) return false;
            const float x0 = (std::min)(stroke.points.front().x, stroke.points.back().x);
            const float x1 = (std::max)(stroke.points.front().x, stroke.points.back().x);
            const float y0 = (std::min)(stroke.points.front().y, stroke.points.back().y);
            const float y1 = (std::max)(stroke.points.front().y, stroke.points.back().y);
            return distancePointToSegment(px, py, x0, y0, x1, y0) <= threshold ||
                   distancePointToSegment(px, py, x1, y0, x1, y1) <= threshold ||
                   distancePointToSegment(px, py, x1, y1, x0, y1) <= threshold ||
                   distancePointToSegment(px, py, x0, y1, x0, y0) <= threshold;
        }
        case AnnotatorTool::Ellipse: {
            if (stroke.points.size() < 2) return false;
            const float x0 = stroke.points.front().x;
            const float y0 = stroke.points.front().y;
            const float x1 = stroke.points.back().x;
            const float y1 = stroke.points.back().y;
            const float cx = (x0 + x1) * 0.5f;
            const float cy = (y0 + y1) * 0.5f;
            const float rx = std::fabs(x1 - x0) * 0.5f;
            const float ry = std::fabs(y1 - y0) * 0.5f;
            if (rx < 1.0f || ry < 1.0f) {
                return distancePointToSegment(px, py, x0, y0, x1, y1) <= threshold;
            }
            // 使用内外膨缩椭圆包络带判定，精准擦除边框且绝不误擦椭圆中心空白区
            const float dx = px - cx;
            const float dy = py - cy;
            const float outerRx = rx + threshold;
            const float outerRy = ry + threshold;
            const float outerVal = (dx * dx) / (outerRx * outerRx) + (dy * dy) / (outerRy * outerRy);
            if (outerVal > 1.0f) {
                return false;
            }
            const float innerRx = rx - threshold;
            const float innerRy = ry - threshold;
            if (innerRx <= 0.0f || innerRy <= 0.0f) {
                return true;
            }
            const float innerVal = (dx * dx) / (innerRx * innerRx) + (dy * dy) / (innerRy * innerRy);
            return innerVal >= 1.0f;
        }
        case AnnotatorTool::Text: {
            // 文本备注属于实心阅读块：落在包围盒内（含温和容差）即精准命中，便于拖拽、双击重编辑与对象级擦除
            return bounds.contains(px, py, (std::min)(eraserRadius, 6.0f));
        }
        default:
            return false;
    }
}

/// 支持高速划擦：对橡皮擦移动线段进行自适应步进采样，绝不漏过细线图元
inline bool hitTestStrokeSegment(const AnnotatorStroke& stroke,
                                 const AnnotatorPoint& segStart,
                                 const AnnotatorPoint& segEnd,
                                 float eraserRadius = 10.0f) noexcept {
    const float dist = std::hypot(segEnd.x - segStart.x, segEnd.y - segStart.y);
    const float step = (std::max)(4.0f, eraserRadius * 0.6f);
    const int samples = (std::max)(1, static_cast<int>(std::ceil(dist / step)));
    for (int i = 0; i <= samples; ++i) {
        const float t = static_cast<float>(i) / static_cast<float>(samples);
        const float sx = segStart.x + (segEnd.x - segStart.x) * t;
        const float sy = segStart.y + (segEnd.y - segStart.y) * t;
        if (hitTestStrokePoint(stroke, sx, sy, eraserRadius)) {
            return true;
        }
    }
    return false;
}

// ── 完整命令式撤销/重做文档栈 (Add / Erase / Clear 100% 可逆) ────────────────

class AnnotatorHistoryDocument {
public:
    enum class ActionKind : uint8_t {
        AddStroke = 0,
        EraseStroke = 1,
        ClearAll = 2,
        UpdateStroke = 3,
    };

    struct HistoryAction {
        ActionKind kind = ActionKind::AddStroke;
        size_t index = 0;
        AnnotatorStroke stroke{};
        AnnotatorStroke beforeStroke{};
        std::vector<AnnotatorStroke> clearedSnapshot;
    };

    uint64_t addStroke(AnnotatorStroke stroke) {
        stroke.id = ++m_nextStrokeId;
        HistoryAction act{};
        act.kind = ActionKind::AddStroke;
        act.index = m_strokes.size();
        act.stroke = stroke;
        m_strokes.push_back(std::move(stroke));
        pushAction(std::move(act));
        return m_strokes.back().id;
    }

    bool updateStrokeById(uint64_t id, AnnotatorStroke updated) {
        for (size_t i = 0; i < m_strokes.size(); ++i) {
            if (m_strokes[i].id == id) {
                updated.id = id;
                HistoryAction act{};
                act.kind = ActionKind::UpdateStroke;
                act.index = i;
                act.beforeStroke = m_strokes[i];
                act.stroke = updated;
                m_strokes[i] = std::move(updated);
                pushAction(std::move(act));
                return true;
            }
        }
        return false;
    }

    bool mutateStrokeInPlaceWithoutHistory(uint64_t id, const AnnotatorStroke& updated) {
        for (auto& s : m_strokes) {
            if (s.id == id) {
                s = updated;
                s.id = id;
                return true;
            }
        }
        return false;
    }

    std::optional<AnnotatorStroke> findStrokeById(uint64_t id) const {
        for (const auto& s : m_strokes) {
            if (s.id == id) {
                return s;
            }
        }
        return std::nullopt;
    }

    bool eraseStrokeById(uint64_t id) {
        for (size_t i = 0; i < m_strokes.size(); ++i) {
            if (m_strokes[i].id == id) {
                HistoryAction act{};
                act.kind = ActionKind::EraseStroke;
                act.index = i;
                act.stroke = std::move(m_strokes[i]);
                m_strokes.erase(m_strokes.begin() + static_cast<std::ptrdiff_t>(i));
                pushAction(std::move(act));
                return true;
            }
        }
        return false;
    }

    /// 查找屏幕点/划擦段命中的最顶层图元 ID（自顶向下搜索）
    std::optional<uint64_t> findTopmostHitStroke(const AnnotatorPoint& fromPt,
                                                 const AnnotatorPoint& toPt,
                                                 float eraserRadius = 10.0f) const noexcept {
        for (size_t rev = m_strokes.size(); rev > 0; --rev) {
            const auto& stroke = m_strokes[rev - 1];
            if (hitTestStrokeSegment(stroke, fromPt, toPt, eraserRadius)) {
                return stroke.id;
            }
        }
        return std::nullopt;
    }

    /// 查找屏幕点命中的最顶层文本备注图元 ID（自顶向下搜索）
    std::optional<uint64_t> findTopmostHitTextStroke(float x, float y, float pad = 4.0f) const noexcept {
        for (size_t rev = m_strokes.size(); rev > 0; --rev) {
            const auto& stroke = m_strokes[rev - 1];
            if (stroke.tool == AnnotatorTool::Text && hitTestStrokePoint(stroke, x, y, pad)) {
                return stroke.id;
            }
        }
        return std::nullopt;
    }

    /// 清屏（支持 Ctrl+Z 撤销恢复；画布已空时无操作并返回 false）
    bool clearAll() {
        if (m_strokes.empty()) {
            return false;
        }
        HistoryAction act{};
        act.kind = ActionKind::ClearAll;
        act.clearedSnapshot = std::move(m_strokes);
        m_strokes.clear();
        pushAction(std::move(act));
        return true;
    }

    /// 彻底重置文档与历史栈（退出并销毁会话时调用）
    void resetAll() {
        m_strokes.clear();
        m_undoStack.clear();
        m_redoStack.clear();
    }

    bool undo() {
        if (m_undoStack.empty()) {
            return false;
        }
        HistoryAction act = std::move(m_undoStack.back());
        m_undoStack.pop_back();

        switch (act.kind) {
            case ActionKind::AddStroke: {
                if (!m_strokes.empty() && m_strokes.back().id == act.stroke.id) {
                    m_strokes.pop_back();
                } else {
                    auto it = std::find_if(m_strokes.begin(), m_strokes.end(),
                                           [&](const AnnotatorStroke& s) { return s.id == act.stroke.id; });
                    if (it != m_strokes.end()) {
                        m_strokes.erase(it);
                    }
                }
                break;
            }
            case ActionKind::EraseStroke: {
                const size_t pos = (std::min)(act.index, m_strokes.size());
                m_strokes.insert(m_strokes.begin() + static_cast<std::ptrdiff_t>(pos), act.stroke);
                break;
            }
            case ActionKind::ClearAll: {
                m_strokes = act.clearedSnapshot;
                break;
            }
            case ActionKind::UpdateStroke: {
                auto it = std::find_if(m_strokes.begin(), m_strokes.end(),
                                       [&](const AnnotatorStroke& s) { return s.id == act.beforeStroke.id; });
                if (it != m_strokes.end()) {
                    *it = act.beforeStroke;
                }
                break;
            }
        }
        m_redoStack.push_back(std::move(act));
        return true;
    }

    bool redo() {
        if (m_redoStack.empty()) {
            return false;
        }
        HistoryAction act = std::move(m_redoStack.back());
        m_redoStack.pop_back();

        switch (act.kind) {
            case ActionKind::AddStroke: {
                const size_t pos = (std::min)(act.index, m_strokes.size());
                m_strokes.insert(m_strokes.begin() + static_cast<std::ptrdiff_t>(pos), act.stroke);
                break;
            }
            case ActionKind::EraseStroke: {
                auto it = std::find_if(m_strokes.begin(), m_strokes.end(),
                                       [&](const AnnotatorStroke& s) { return s.id == act.stroke.id; });
                if (it != m_strokes.end()) {
                    m_strokes.erase(it);
                }
                break;
            }
            case ActionKind::ClearAll: {
                m_strokes.clear();
                break;
            }
            case ActionKind::UpdateStroke: {
                auto it = std::find_if(m_strokes.begin(), m_strokes.end(),
                                       [&](const AnnotatorStroke& s) { return s.id == act.stroke.id; });
                if (it != m_strokes.end()) {
                    *it = act.stroke;
                }
                break;
            }
        }
        m_undoStack.push_back(std::move(act));
        return true;
    }

    const std::vector<AnnotatorStroke>& strokes() const noexcept { return m_strokes; }
    bool empty() const noexcept { return m_strokes.empty(); }
    size_t strokeCount() const noexcept { return m_strokes.size(); }
    bool canUndo() const noexcept { return !m_undoStack.empty(); }
    bool canRedo() const noexcept { return !m_redoStack.empty(); }
    size_t undoDepth() const noexcept { return m_undoStack.size(); }
    size_t redoDepth() const noexcept { return m_redoStack.size(); }

private:
    void pushAction(HistoryAction act) {
        m_redoStack.clear();
        if (m_undoStack.size() >= kAnnotatorMaxHistoryDepth) {
            m_undoStack.erase(m_undoStack.begin());
        }
        m_undoStack.push_back(std::move(act));
    }

    uint64_t m_nextStrokeId = 0;
    std::vector<AnnotatorStroke> m_strokes;
    std::vector<HistoryAction> m_undoStack;
    std::vector<HistoryAction> m_redoStack;
};

// ── 状态机策略 & FocusAssistAvoidance 视口几何 ────────────────────────────────

struct ToggleTransitionDecision {
    AnnotatorMode nextMode = AnnotatorMode::Inactive;
    bool shouldClearDocument = false;
    bool shouldReleaseResources = false;
};

/// 决策 toggle() 状态迁移：
///   - Inactive -> Drawing
///   - Drawing -> 若 exitBehavior == "keep" 且存在笔迹 -> Passthrough；否则清空并释放资源退出 -> Inactive
///   - Passthrough -> 重新切回 Drawing 继续画图
inline ToggleTransitionDecision resolveAnnotatorToggleTransition(
    AnnotatorMode currentMode,
    std::string_view exitBehavior,
    bool hasStrokes) noexcept {
    switch (currentMode) {
        case AnnotatorMode::Inactive:
            return ToggleTransitionDecision{AnnotatorMode::Drawing, false, false};
        case AnnotatorMode::Drawing:
            if (exitBehavior == "keep" && hasStrokes) {
                return ToggleTransitionDecision{AnnotatorMode::Passthrough, false, false};
            }
            return ToggleTransitionDecision{AnnotatorMode::Inactive, true, true};
        case AnnotatorMode::Passthrough:
            return ToggleTransitionDecision{AnnotatorMode::Drawing, false, false};
    }
    return ToggleTransitionDecision{AnnotatorMode::Inactive, true, true};
}

/// FocusAssistAvoidance 全屏画布几何计算：
/// 物理宽高各缩减 1 像素 (vw - 1, vh - 1)，打破 Windows SHQueryUserNotificationState 全屏独占匹配，
/// 同时按 GPU 最大纹理边长上限（FL 10_0 为 8192，FL 11_0+ 为 16384）安全钳制。
inline AnnotatorIntRect computeFocusAssistSafeCanvasRect(
    int virtualX,
    int virtualY,
    int virtualWidth,
    int virtualHeight,
    int maxTextureDim = 16384) noexcept {
    const int safeMax = (std::max)(256, maxTextureDim);
    const int w = (std::min)(safeMax, (std::max)(1, virtualWidth - 1));
    const int h = (std::min)(safeMax, (std::max)(1, virtualHeight - 1));
    return AnnotatorIntRect{virtualX, virtualY, w, h};
}

// ── 磨砂黑浮动工具栏纯数学布局 (跨 DPI 单一事实源) ────────────────────────────

enum class ToolbarItemKind : int {
    None = -1,
    Grip = 0,
    ToolPen = 1,
    ToolHighlighter = 2,
    ToolLine = 3,
    ToolArrow = 4,
    ToolRect = 5,
    ToolEllipse = 6,
    ToolText = 7,
    ToolEraser = 8,
    Color0 = 9,
    Color1 = 10,
    Color2 = 11,
    Color3 = 12,
    Color4 = 13,
    Color5 = 14,
    StrokeWidthBadge = 15,
    TogglePassthrough = 16,
    Undo = 17,
    Redo = 18,
    Clear = 19,
    Close = 20,
};

struct AnnotatorToolbarLayout {
    int windowWidth = 0;
    int windowHeight = 0;
    float cornerRadius = 14.0f;
    AnnotatorRectF capsuleRect{};
    AnnotatorRectF gripRect{};
    std::array<AnnotatorRectF, kAnnotatorToolCount> toolRects{};
    std::array<AnnotatorRectF, 6> colorRects{};
    AnnotatorRectF widthBadgeRect{};
    AnnotatorRectF passthroughRect{};
    AnnotatorRectF undoRect{};
    AnnotatorRectF redoRect{};
    AnnotatorRectF clearRect{};
    AnnotatorRectF closeRect{};
    std::array<float, 3> dividerXs{};
};

inline AnnotatorToolbarLayout computeAnnotatorToolbarLayout(float dpiScale) noexcept {
    const float s = std::clamp(dpiScale, 0.75f, 4.0f);
    const float outerMargin = 10.0f * s;
    const float padX = 10.0f * s;
    const float capH = 44.0f * s;
    const float btnSize = 30.0f * s;
    const float btnGap = 3.0f * s;
    const float colorSize = 22.0f * s;
    const float colorGap = 4.0f * s;
    const float gripW = 14.0f * s;
    const float widthBadgeW = 40.0f * s;
    const float divGap = 11.0f * s;

    AnnotatorToolbarLayout m{};
    m.cornerRadius = 14.0f * s;

    float x = outerMargin + padX;
    const float topY = outerMargin;
    const float btnY = topY + (capH - btnSize) * 0.5f;
    const float colorY = topY + (capH - colorSize) * 0.5f;

    // 1. 左侧微点拖拽手柄
    m.gripRect = AnnotatorRectF{x, btnY, x + gripW, btnY + btnSize};
    x += gripW + 5.0f * s;

    // 2. 7 大笔刷工具按钮
    for (size_t i = 0; i < m.toolRects.size(); ++i) {
        m.toolRects[i] = AnnotatorRectF{x, btnY, x + btnSize, btnY + btnSize};
        x += btnSize + (i + 1 < m.toolRects.size() ? btnGap : 0.0f);
    }

    // 分割线 0
    m.dividerXs[0] = x + divGap * 0.5f;
    x += divGap;

    // 3. 6 款高对比演示色圆点
    for (size_t i = 0; i < m.colorRects.size(); ++i) {
        m.colorRects[i] = AnnotatorRectF{x, colorY, x + colorSize, colorY + colorSize};
        x += colorSize + (i + 1 < m.colorRects.size() ? colorGap : 0.0f);
    }

    // 分割线 1
    m.dividerXs[1] = x + divGap * 0.5f;
    x += divGap;

    // 4. 线宽实时微晶胶囊（点击/滚轮可调粗细）
    m.widthBadgeRect = AnnotatorRectF{x, btnY, x + widthBadgeW, btnY + btnSize};
    x += widthBadgeW;

    // 分割线 2
    m.dividerXs[2] = x + divGap * 0.5f;
    x += divGap;

    // 5. 穿透切换 + 撤销 + 重做 + 清空 + 退出关闭
    m.passthroughRect = AnnotatorRectF{x, btnY, x + btnSize, btnY + btnSize};
    x += btnSize + btnGap;
    m.undoRect = AnnotatorRectF{x, btnY, x + btnSize, btnY + btnSize};
    x += btnSize + btnGap;
    m.redoRect = AnnotatorRectF{x, btnY, x + btnSize, btnY + btnSize};
    x += btnSize + btnGap;
    m.clearRect = AnnotatorRectF{x, btnY, x + btnSize, btnY + btnSize};
    x += btnSize + btnGap;
    m.closeRect = AnnotatorRectF{x, btnY, x + btnSize, btnY + btnSize};
    x += btnSize + padX;

    m.capsuleRect = AnnotatorRectF{outerMargin, topY, x, topY + capH};
    m.windowWidth = static_cast<int>(std::ceil(m.capsuleRect.right + outerMargin));
    m.windowHeight = static_cast<int>(std::ceil(m.capsuleRect.bottom + outerMargin));
    return m;
}

inline ToolbarItemKind hitTestAnnotatorToolbar(const AnnotatorToolbarLayout& layout,
                                               float x, float y) noexcept {
    if (layout.gripRect.contains(x, y, 2.0f)) return ToolbarItemKind::Grip;
    for (size_t i = 0; i < layout.toolRects.size(); ++i) {
        if (layout.toolRects[i].contains(x, y)) {
            return static_cast<ToolbarItemKind>(static_cast<int>(ToolbarItemKind::ToolPen) + static_cast<int>(i));
        }
    }
    for (size_t i = 0; i < layout.colorRects.size(); ++i) {
        if (layout.colorRects[i].contains(x, y, 1.5f)) {
            return static_cast<ToolbarItemKind>(static_cast<int>(ToolbarItemKind::Color0) + static_cast<int>(i));
        }
    }
    if (layout.widthBadgeRect.contains(x, y)) return ToolbarItemKind::StrokeWidthBadge;
    if (layout.passthroughRect.contains(x, y)) return ToolbarItemKind::TogglePassthrough;
    if (layout.undoRect.contains(x, y)) return ToolbarItemKind::Undo;
    if (layout.redoRect.contains(x, y)) return ToolbarItemKind::Redo;
    if (layout.clearRect.contains(x, y)) return ToolbarItemKind::Clear;
    if (layout.closeRect.contains(x, y)) return ToolbarItemKind::Close;
    return ToolbarItemKind::None;
}

/// 计算浮动工具栏默认停靠位置（主显示器顶部水平居中、避开顶边安全留白）
inline AnnotatorIntRect computeDefaultToolbarPosition(int workLeft,
                                                      int workTop,
                                                      int workRight,
                                                      int workBottom,
                                                      int toolbarWidth,
                                                      int toolbarHeight,
                                                      float dpiScale) noexcept {
    const float s = std::clamp(dpiScale, 0.75f, 4.0f);
    const int topOffset = static_cast<int>(std::lround(14.0f * s));
    const int workW = (std::max)(toolbarWidth, workRight - workLeft);
    const int workH = (std::max)(toolbarHeight, workBottom - workTop);
    const int x = workLeft + (workW - toolbarWidth) / 2;
    const int maxY = workTop + workH - toolbarHeight;
    const int y = std::clamp(workTop + topOffset, workTop, (std::max)(workTop, maxY));
    return AnnotatorIntRect{x, y, toolbarWidth, toolbarHeight};
}

// ── 窗口穿透样式位、工具栏镂空命中测试与穿透态逃生策略（纯算法 SSOT） ──────────

inline constexpr uint64_t kAnnotatorExLayeredBit = 0x00080000ULL;      // WS_EX_LAYERED
inline constexpr uint64_t kAnnotatorExTransparentBit = 0x00000020ULL;  // WS_EX_TRANSPARENT
inline constexpr uint64_t kAnnotatorExNoActivateBit = 0x08000000ULL;   // WS_EX_NOACTIVATE

/// 计算画布切换绘画态 / 鼠标穿透态时的精确 Win32 GWL_EXSTYLE 位图：
/// - 穿透态必须同时置位 WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE（Windows 内核跨进程穿透铁律）；
/// - 绘画态清除 WS_EX_TRANSPARENT | WS_EX_NOACTIVATE；硬件合成管线同时清除 WS_EX_LAYERED，
///   Layered DIB 回退管线则必须永久保留 WS_EX_LAYERED 以维持 UpdateLayeredWindow 正常绘制。
inline constexpr uint64_t computeCanvasExStyleForPassthrough(uint64_t currentExStyle,
                                                             bool passthrough,
                                                             bool usingHardwareCanvas) noexcept {
    if (passthrough) {
        return currentExStyle | kAnnotatorExLayeredBit | kAnnotatorExTransparentBit | kAnnotatorExNoActivateBit;
    }
    uint64_t clearMask = kAnnotatorExTransparentBit | kAnnotatorExNoActivateBit;
    if (usingHardwareCanvas) {
        clearMask |= kAnnotatorExLayeredBit;
    }
    uint64_t next = currentExStyle & ~clearMask;
    if (!usingHardwareCanvas) {
        next |= kAnnotatorExLayeredBit;
    }
    return next;
}

/// 判定画布屏幕坐标是否落在可见浮动工具栏矩形内（WM_NCHITTEST 返回 HTTRANSPARENT 物理镂空，防任何遮挡吞点击）
inline constexpr bool shouldTreatCanvasPointAsToolbarHole(bool toolbarVisible,
                                                          int toolbarLeft,
                                                          int toolbarTop,
                                                          int toolbarRight,
                                                          int toolbarBottom,
                                                          int screenX,
                                                          int screenY) noexcept {
    if (!toolbarVisible || toolbarRight <= toolbarLeft || toolbarBottom <= toolbarTop) {
        return false;
    }
    return screenX >= toolbarLeft && screenX < toolbarRight &&
           screenY >= toolbarTop && screenY < toolbarBottom;
}

/// 穿透态快速双击 Esc 强制退出时间窗判定（单按 Esc 100% 透传底层应用，450ms 内连按 2 下直接清屏退出）
inline constexpr uint64_t kAnnotatorDoubleEscapeWindowMs = 450;

inline constexpr bool shouldExitPassthroughOnDoubleEscape(uint64_t prevEscTickMs,
                                                          uint64_t nowTickMs,
                                                          uint64_t windowMs = kAnnotatorDoubleEscapeWindowMs) noexcept {
    return prevEscTickMs != 0 && nowTickMs >= prevEscTickMs && (nowTickMs - prevEscTickMs) <= windowMs;
}

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_SCREENANNOTATORTYPES_H
