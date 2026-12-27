#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// BeautyShell.h — 截图美化外壳导出引擎 (4 种互斥形态: 画布衬底 / macOS 窗口 / 极简边影 / 撕裂边缘)
//
// 职责:
//   1. 形态严格互斥 (BeautyShellStyle):
//      - Canvas (画布衬底，适合大图/整窗与细线装裱): 低饱和柔和渐变背景 + 智能/细线(4/6px)/手动(0~96px)留白 +
//        同心圆角 + 自适应双层投影（细线模式自动收敛防脏边）+ 1px 微晶玻璃内描边
//      - MacOsWindow (macOS 窗口，适合小图/局部卡片): 零彩色大画布，仅保留 28px 轻薄
//        macOS 标题栏（红黄绿三点 + 自动采样顶边适配亮暗）+ 统一圆角 + 透明悬浮投影
//      - MinimalFrame (极简边影 / 白底防粘连): 零彩色画布与假标题栏，输出透明通道 PNG，
//        自动采样四边亮度叠加 1px 亚像素抗锯齿冷灰发丝描边 + 柔和克制双层悬浮投影
//      - TornEdge (撕裂边缘，FastStone 现代重塑): 确定性有机多频谐波纸张撕裂轮廓 + 欧氏梯度修正
//        亚像素抗锯齿裁切 + 随齿轮廓真实透明投影 + 1px 切口描边与纤维微光
//   2. 提供导出 (BeautyShell.cpp)、实时 D2D 预览与下拉菜单 100% 同源的单一事实源 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_BEAUTYSHELL_H
#define TOOLS3000_CAPTURE_BEAUTYSHELL_H

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <string>
#include <string_view>

#include <opencv2/core.hpp>

namespace tools3000::capture {

/// 美化外壳与演播室背景预设类型（涵盖 沉稳 / 轻盈 / 风景 系列）
enum class BeautyBackgroundType {
    StudioSlate      = 0, // [沉稳] 暮夜靛蓝 (Dusk Indigo: 低饱和靛紫丝绒柔光)
    PaperChalk       = 1, // [轻盈] 暖杏羊绒 (Warm Cashmere: 北欧米杏与蜜桃柔光)
    SilkMist         = 2, // [轻盈] 晴空薄雾 (Mist Teal: 清透低饱和冰青薄荷)
    MidnightGraphite = 3, // [沉稳] 深海曜石 (Nordic Obsidian: 深海蓝炭黑钛微光)
    PureMinimal      = 4, // [轻盈] 极简浅灰 (Minimal Gallery: 干净苹果画廊铝银灰白)
    AiryGlacier      = 5, // [轻盈] 晴空薄荷 (Glacier Mint: 通透冰川青白弥散柔光)
    DuskMountains    = 6, // [风景] 暮色苍山 (Dusk Peaks: 落日晚霞与柔和远山色调)
    MistyLakeDawn    = 7, // [风景] 拂晓湖山 (Misty Lake: 破晓天青与静谧湖面微光)
    COUNT,
    // 兼容历史命名别名
    AuroraPurple = StudioSlate,
    SunriseCoral = PaperChalk,
    EmeraldSea   = SilkMist,
    ObsidianDark = MidnightGraphite,
    MinimalLight = PureMinimal
};

/// 美化外壳一级形态（严格互斥：画布衬底 / macOS 窗口 / 极简边影 / 撕裂边缘）
enum class BeautyShellStyle {
    Canvas       = 0, // 画布衬底（大图/整窗/细线装裱：渐变衬底 + 留白 + 同心圆角，无假标题栏）
    MacOsWindow  = 1, // macOS 窗口（小图/卡片：零彩色画框 + 28px 原生感顶栏 + 透明悬浮阴影）
    MinimalFrame = 2, // 极简边影（白底防粘连：零画布零顶栏 + 1px 冷灰发丝边框 + 透明柔影）
    TornEdge     = 3, // 撕裂边缘（FastStone 风格现代抗锯齿纸张撕裂边 + 随齿透明投影）
    COUNT
};

/// 撕裂边缘方向位掩码常量（仅 style == BeautyShellStyle::TornEdge 时生效，支持四边任意组合）
inline constexpr uint8_t kBeautyTornNone      = 0u;
inline constexpr uint8_t kBeautyTornTop       = 1u << 0;
inline constexpr uint8_t kBeautyTornBottom    = 1u << 1;
inline constexpr uint8_t kBeautyTornLeft      = 1u << 2;
inline constexpr uint8_t kBeautyTornRight     = 1u << 3;
inline constexpr uint8_t kBeautyTornTopBottom = kBeautyTornTop | kBeautyTornBottom;
inline constexpr uint8_t kBeautyTornLeftRight = kBeautyTornLeft | kBeautyTornRight;
inline constexpr uint8_t kBeautyTornAll       = kBeautyTornTop | kBeautyTornBottom | kBeautyTornLeft | kBeautyTornRight;

inline constexpr uint8_t normalizeBeautyTornEdgesMask(uint8_t mask) noexcept {
    const uint8_t valid = static_cast<uint8_t>(mask & kBeautyTornAll);
    return (valid != kBeautyTornNone) ? valid : kBeautyTornBottom;
}

/// macOS 窗口标题栏外观（仅 style == BeautyShellStyle::MacOsWindow 时生效）
enum class BeautyMacTheme {
    Auto  = 0, // 自动采样截图顶边亮度自适应亮暗 + 15% 温和色温融合
    Light = 1, // macOS 浅色顶栏
    Dark  = 2, // macOS 深色顶栏
    COUNT
};

/// 画布衬底「智能（按画幅自动呼吸）」留白哨兵值（-1，与 0px 零边距测试完全解耦）
inline constexpr int kBeautyPaddingAuto = -1;
/// 画布细线留白美学优化上限阈值（1~8px 自动收敛阴影扩散与同心圆角，保持衬边通透不糊黑）
inline constexpr int kBeautyThinLinePaddingMax = 8;
/// 留白像素手动微调连续滑块上下界 (px)
inline constexpr int kBeautyPaddingSliderMin = 0;
inline constexpr int kBeautyPaddingSliderMax = 96;
/// 画布衬底黄金 7 档留白预设（智能 + 4px/6px 高频细线 + 12/24/48/64 阶梯像素）
inline constexpr std::array<int, 7> kBeautyPaddingPresets = {
    kBeautyPaddingAuto, 4, 6, 12, 24, 48, 64
};
/// macOS 窗口标题栏标准高度 (px)
inline constexpr int kBeautyMacTitleBarHeight = 28;
/// macOS 窗口纯透明柔和投影的外延安全区 (px)
inline constexpr int kBeautyMacShadowMarginX = 24;
inline constexpr int kBeautyMacShadowMarginTop = 14;
inline constexpr int kBeautyMacShadowMarginBottom = 30;

struct BeautyRgbColor {
    uint8_t r = 0;
    uint8_t g = 0;
    uint8_t b = 0;
};

struct BeautyPaletteSpec {
    BeautyRgbColor c1{};
    BeautyRgbColor c2{};
    BeautyRgbColor c3{};
    float bloomStrength = 18.0f;
};

/// 解析三色渐变调色盘（导出、D2D 实时预览与下拉菜单色块唯一事实源）
inline BeautyPaletteSpec resolveBeautyPaletteRgb(BeautyBackgroundType type) noexcept {
    switch (type) {
        case BeautyBackgroundType::StudioSlate:
            // 极光星云: Indigo (#6366F1) -> Violet (#8B5CF6) -> Rose (#EC4899)
            return {{99, 102, 241}, {139, 92, 246}, {236, 72, 153}, 22.0f};
        case BeautyBackgroundType::PaperChalk:
            // 珊瑚落日: Coral (#FB7185) -> Amber (#F97316) -> Gold (#FACC15)
            return {{251, 113, 133}, {249, 115, 22}, {250, 204, 21}, 22.0f};
        case BeautyBackgroundType::SilkMist:
            // 翡翠海: Sky (#0EA5E9) -> Teal (#14B8A6) -> Emerald (#10B981)
            return {{14, 165, 233}, {20, 184, 166}, {16, 185, 129}, 20.0f};
        case BeautyBackgroundType::MidnightGraphite:
            // 曜石黑晶: Slate (#334155) -> Obsidian (#1E293B) -> Carbon (#090D16)
            return {{51, 65, 85}, {30, 41, 59}, {9, 13, 22}, 16.0f};
        case BeautyBackgroundType::AiryGlacier:
            // 晴空薄荷: 冰川青白柔光
            return {{236, 249, 254}, {224, 243, 250}, {236, 250, 245}, 14.0f};
        case BeautyBackgroundType::DuskMountains:
            // 暮色苍山: 沉静暮蓝与晚霞落日
            return {{49, 52, 115}, {128, 68, 98}, {212, 118, 72}, 18.0f};
        case BeautyBackgroundType::MistyLakeDawn:
            // 拂晓湖山: 破晓青岚与湖面微光
            return {{125, 188, 228}, {186, 210, 212}, {76, 98, 118}, 16.0f};
        case BeautyBackgroundType::PureMinimal:
        default:
            // 极简浅灰: Alabaster (#F8FAFC) -> Silver (#E2E8F0) -> Titanium (#CBD5E1)
            return {{248, 250, 252}, {226, 232, 240}, {203, 213, 225}, 12.0f};
    }
}

/// 计算画布衬底的有效留白像素：
/// - configuredPadding == kBeautyPaddingAuto (-1): 按画幅短边 6.5% 自动呼吸，夹紧至 [14, 52] 并偶数取齐
/// - 其余非负值: 严格遵循用户显式指定的固定像素 (0~128)
inline int resolveEffectiveBeautyPadding(int configuredPadding, int srcWidth, int srcHeight) noexcept {
    if (configuredPadding == kBeautyPaddingAuto) {
        const int shortSide = std::max(1, std::min(srcWidth, srcHeight));
        const int raw = static_cast<int>(std::lround(static_cast<float>(shortSide) * 0.065f));
        const int clamped = std::clamp(raw, 14, 52);
        return (clamped + 1) & ~1;
    }
    return std::clamp(configuredPadding, 0, 128);
}

/// 计算画布衬底内截图的有效圆角：
/// - 细线留白模式 (1 <= pad <= 8px) 时柔和收束内圆角至 <= pad + 6px，确保外框同心圆角干净利落不露白牙
/// - 其余留白档位保持用户设定的原始圆角半径
inline float resolveEffectiveInnerCornerRadius(
    float configuredRadius, int effectivePad, int srcWidth, int srcHeight) noexcept {
    const float maxBySize = static_cast<float>(std::max(1, std::min(srcWidth, srcHeight))) * 0.5f;
    float r = std::clamp(configuredRadius, 0.0f, maxBySize);
    if (effectivePad >= 1 && effectivePad <= kBeautyThinLinePaddingMax && r > 0.5f) {
        r = std::min(r, static_cast<float>(effectivePad) + 6.0f);
    }
    return r;
}

/// 计算画布衬底外框同心圆角（Concentric Radii）：使外弧与内截图弧线自然平行
inline float resolveOuterShellCornerRadius(float innerRadius, int effectivePad) noexcept {
    if (innerRadius <= 0.5f || effectivePad <= 0) {
        return 0.0f;
    }
    if (effectivePad <= kBeautyThinLinePaddingMax) {
        // 细线留白模式严格采用几何同心圆角 r_out = r_in_clamped + pad，四周细线在圆角拐弯处 100% 等宽无白牙
        const float effInner = std::min(innerRadius, static_cast<float>(effectivePad) + 6.0f);
        return effInner + static_cast<float>(effectivePad);
    }
    const float padBonus = std::min(16.0f, static_cast<float>(effectivePad) * 0.35f);
    return std::max(10.0f, innerRadius + padBonus);
}

/// 计算 macOS 窗口透明投影安全区（对极小尺寸图做温和收束，避免空白阴影区过大）
inline void resolveMacOsShadowMargins(int srcWidth, int srcHeight,
                                      int& outMarginX, int& outMarginTop, int& outMarginBottom) noexcept {
    const int shortSide = std::max(1, std::min(srcWidth, srcHeight));
    const float ratio = std::clamp(static_cast<float>(shortSide) / 220.0f, 0.55f, 1.0f);
    outMarginX = std::max(12, static_cast<int>(std::lround(kBeautyMacShadowMarginX * ratio)));
    outMarginTop = std::max(8, static_cast<int>(std::lround(kBeautyMacShadowMarginTop * ratio)));
    outMarginBottom = std::max(16, static_cast<int>(std::lround(kBeautyMacShadowMarginBottom * ratio)));
}

/// 计算极简白底防粘连模式 (MinimalFrame) 透明投影安全区（左右 10~16px / 顶 8~10px / 底 14~22px 随画幅收敛）
inline void resolveMinimalFrameMargins(int srcWidth, int srcHeight, bool showShadow,
                                       int& outMarginX, int& outMarginTop, int& outMarginBottom) noexcept {
    if (!showShadow) {
        outMarginX = 2;
        outMarginTop = 2;
        outMarginBottom = 2;
        return;
    }
    const int shortSide = std::max(1, std::min(srcWidth, srcHeight));
    const float ratio = std::clamp(static_cast<float>(shortSide) / 260.0f, 0.58f, 1.0f);
    outMarginX = std::max(10, static_cast<int>(std::lround(16.0f * ratio)));
    outMarginTop = std::max(8, static_cast<int>(std::lround(10.0f * ratio)));
    outMarginBottom = std::max(14, static_cast<int>(std::lround(22.0f * ratio)));
}

/// 撕裂边缘几何规格（导出与 D2D 实时预览 100% 同源单一事实源）
struct BeautyTornGeometrySpec {
    uint8_t mask = kBeautyTornBottom;
    float amplitude = 6.0f;    // 纸张撕裂齿幅峰值 (px)
    float pitch = 12.0f;       // 主齿距 (px)
    int marginLeft = 14;
    int marginRight = 14;
    int marginTop = 10;
    int marginBottom = 20;
};

/// 计算撕裂边缘的波形幅值、齿距与透明阴影外延安全区（对极小尺寸图温和收缩）
inline BeautyTornGeometrySpec resolveTornEdgeSpec(int srcWidth, int srcHeight, uint8_t rawMask) noexcept {
    BeautyTornGeometrySpec spec{};
    spec.mask = normalizeBeautyTornEdgesMask(rawMask);
    const int shortSide = std::max(1, std::min(srcWidth, srcHeight));
    const float rawAmp = static_cast<float>(shortSide) * 0.048f;
    spec.amplitude = (shortSide < 32)
        ? std::clamp(static_cast<float>(shortSide) * 0.14f, 1.5f, 3.5f)
        : std::clamp(rawAmp, 4.5f, 6.6f);
    spec.pitch = std::clamp(spec.amplitude * 2.0f, 9.0f, 13.0f);

    const float ratio = std::clamp(static_cast<float>(shortSide) / 240.0f, 0.55f, 1.0f);
    spec.marginLeft = std::max(10, static_cast<int>(std::lround(14.0f * ratio)));
    spec.marginRight = std::max(10, static_cast<int>(std::lround(14.0f * ratio)));
    spec.marginTop = std::max(8, static_cast<int>(std::lround(10.0f * ratio)));
    spec.marginBottom = std::max(14, static_cast<int>(std::lround(20.0f * ratio)));
    return spec;
}

namespace beauty_torn_detail {

inline float hashSegment01(int segIndex, uint32_t seed) noexcept {
    uint32_t h = static_cast<uint32_t>(segIndex) * 0x27d4eb2du ^ (seed * 0x165667b1u);
    h ^= h >> 15;
    h *= 0x85ebca6bu;
    h ^= h >> 13;
    h *= 0xc2b2ae35u;
    h ^= h >> 16;
    return static_cast<float>(h & 0x00FFFFFFu) / static_cast<float>(0x01000000u);
}

}  // namespace beauty_torn_detail

/// 确定性有机纸张撕裂波形：返回沿该边向原图内部咬入的深度 (px，∈ [0, amplitude])
/// - 严格 C0 连续（相邻齿段共享谷底），绝无垂直阶跃毛刺
/// - 多频非对称谐波微扰：打破 90 年代僵硬对称三角锯齿感，呈现现代纸纤维撕口质感
/// - 100% 确定性无状态：同一坐标与种子连调任意次返回严格一致的浮点值
inline float evaluateBeautyTornDepth(
    float posPx, float edgeLenPx, float amplitude, float pitch, uint32_t edgeSeed) noexcept {
    if (amplitude <= 0.25f || pitch <= 1.0f || edgeLenPx <= 2.0f) {
        return 0.0f;
    }
    const float clampedPos = std::clamp(posPx, 0.0f, edgeLenPx);
    const float scaled = clampedPos / pitch;
    const int segIdx = static_cast<int>(std::floor(scaled));
    const float u = scaled - static_cast<float>(segIdx);

    const float valleyL = (0.05f + 0.22f * beauty_torn_detail::hashSegment01(segIdx, edgeSeed ^ 0x9E3779B9u)) * amplitude;
    const float valleyR = (0.05f + 0.22f * beauty_torn_detail::hashSegment01(segIdx + 1, edgeSeed ^ 0x9E3779B9u)) * amplitude;
    const float peakU = 0.36f + 0.28f * beauty_torn_detail::hashSegment01(segIdx, edgeSeed ^ 0x517CC1B7u);
    const float peakDepth = (0.74f + 0.24f * beauty_torn_detail::hashSegment01(segIdx, edgeSeed ^ 0xA5A5A5A5u)) * amplitude;

    float baseDepth = 0.0f;
    float sideProgress = 0.0f;
    if (u <= peakU) {
        sideProgress = (peakU > 1e-4f) ? (u / peakU) : 1.0f;
        baseDepth = valleyL + (peakDepth - valleyL) * sideProgress;
    } else {
        sideProgress = (1.0f - peakU > 1e-4f) ? ((u - peakU) / (1.0f - peakU)) : 1.0f;
        baseDepth = peakDepth + (valleyR - peakDepth) * sideProgress;
    }

    // 柔和二/三次谐波纸纤维微颤（在两端谷底与齿尖均为 0，严格保持 C0 连续）
    const float fiberWave =
        0.065f * amplitude * std::sin(sideProgress * 3.14159265f) *
        std::sin(scaled * 6.2831853f * 0.5f + static_cast<float>(edgeSeed & 0xFu));
    return std::clamp(baseDepth + fiberWave, 0.0f, amplitude);
}

inline BeautyShellStyle parseBeautyShellStyle(std::string_view raw) noexcept {
    if (raw == "macos_window" || raw == "macos" || raw == "window") {
        return BeautyShellStyle::MacOsWindow;
    }
    if (raw == "minimal_frame" || raw == "minimal" || raw == "frame") {
        return BeautyShellStyle::MinimalFrame;
    }
    if (raw == "torn_edge" || raw == "torn" || raw == "faststone") {
        return BeautyShellStyle::TornEdge;
    }
    return BeautyShellStyle::Canvas;
}

inline const char* beautyShellStyleToString(BeautyShellStyle style) noexcept {
    switch (style) {
        case BeautyShellStyle::MacOsWindow:  return "macos_window";
        case BeautyShellStyle::MinimalFrame: return "minimal_frame";
        case BeautyShellStyle::TornEdge:     return "torn_edge";
        case BeautyShellStyle::Canvas:
        default:                             return "canvas";
    }
}

inline BeautyMacTheme parseBeautyMacTheme(std::string_view raw) noexcept {
    if (raw == "light" || raw == "macos_light") return BeautyMacTheme::Light;
    if (raw == "dark"  || raw == "macos_dark")  return BeautyMacTheme::Dark;
    return BeautyMacTheme::Auto;
}

inline const char* beautyMacThemeToString(BeautyMacTheme theme) noexcept {
    switch (theme) {
        case BeautyMacTheme::Light: return "light";
        case BeautyMacTheme::Dark:  return "dark";
        case BeautyMacTheme::Auto:
        default:                    return "auto";
    }
}

/// 美化外壳配置参数（默认保持 Canvas + 48px 以 100% 向后兼容既有单测契约）
struct BeautyShellOptions {
    bool enabled = false;
    BeautyShellStyle style = BeautyShellStyle::Canvas;
    BeautyMacTheme macTheme = BeautyMacTheme::Auto;
    int padding = 48;                         // 画布衬底留白: -1=智能(按画幅), 0~128=固定像素（UI 滑块 0~96）
    float cornerRadius = 16.0f;               // 截图/窗口圆角半径 (px)
    float shadowRadius = 26.0f;               // 柔和外阴影扩散半径 (px)
    float shadowOpacity = 0.42f;              // 阴影不透明度 (0.0~1.0)
    int shadowOffsetY = 10;                   // 阴影垂直自然下坠偏移 (px)
    BeautyBackgroundType bgType = BeautyBackgroundType::SunriseCoral;
    uint8_t tornEdgesMask = kBeautyTornBottom;// 撕裂边缘方向位掩码 (Top/Bottom/Left/Right 组合)
    bool minimalFrameShowShadow = true;       // 极简边影模式：是否叠加双层透明悬浮投影
    bool minimalFrameBorder = true;           // 极简边影模式：是否叠加 1px 白底防粘连冷灰发丝描边
};

/// 对输入截图应用美化外壳合成（按 options.style 渲染：画布衬底 / macOS 窗口 / 极简边影 / 撕裂边缘）
cv::Mat applyBeautyShell(const cv::Mat& src, const BeautyShellOptions& options);

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_BEAUTYSHELL_H
