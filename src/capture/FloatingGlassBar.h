#pragma once
#ifndef TOOLS3000_CAPTURE_FLOATINGGLASSBAR_H
#define TOOLS3000_CAPTURE_FLOATINGGLASSBAR_H

// ─────────────────────────────────────────────────────────────────────────────
// FloatingGlassBar — 通用微晶玻璃拟态浮层渲染组件
// 
// 提供截图标注栏、录屏控制栏与贴图悬浮栏的多态复用渲染基座：
//   1. 多层环境光高斯微阴影 (Ambient Soft Drop Shadow)
//   2. 黑曜石磨砂 / 水晶白亚克力微晶主体 (Obsidian / Crystal Glass Body)
//   3. 顶部 1px 极细微晶反光线条 (Top Edge Specular Sheen)
//   4. 极细微晶边界描边与多态按键微晶胶囊 (Interactive Pills & Separators)
// ─────────────────────────────────────────────────────────────────────────────

#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>
#include <d2d1.h>
#include <wrl/client.h>
#include <opencv2/core.hpp>
#include "core/utils/WinUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/config/ConfigManager.h"

namespace tools3000::capture {

/// 高频浮层工具栏与右键菜单底板风格单一事实源枚举（默认 Solid 极净实底，可选 Frosted 光学毛玻璃）
enum class FloatingOverlayStyle : uint8_t {
    Solid = 0,
    Frosted = 1,
};

class FloatingGlassBar {
public:
    struct ThemePalette {
        bool isDark = false;
        bool isHighContrast = false;
        D2D1_COLOR_F accent{};
        D2D1_COLOR_F onAccent{};
        D2D1_COLOR_F accentSoftBg{};
        D2D1_COLOR_F accentSubtle{};
        D2D1_COLOR_F accentHoverBg{};
        D2D1_COLOR_F accentBorder{};
        D2D1_COLOR_F accentText{};
        D2D1_COLOR_F panelBg{};
        D2D1_COLOR_F panelHoverBg{};
        D2D1_COLOR_F panelBorder{};
        D2D1_COLOR_F panelOuterBorder{};
        D2D1_COLOR_F panelHoverBorder{};
        D2D1_COLOR_F panelInnerHighlight{};
        D2D1_COLOR_F primaryText{};
        D2D1_COLOR_F textPrimary{};
        D2D1_COLOR_F secondaryText{};
        D2D1_COLOR_F textSecondary{};
        D2D1_COLOR_F mutedText{};
        D2D1_COLOR_F textMuted{};
        D2D1_COLOR_F iconDefault{};
        D2D1_COLOR_F iconHover{};
        D2D1_COLOR_F divider{};
        D2D1_COLOR_F hoverBg{};
        D2D1_COLOR_F pressBg{};
        D2D1_COLOR_F dangerSoftBg{};
        D2D1_COLOR_F dangerText{};
        D2D1_COLOR_F chipBg{};
        D2D1_COLOR_F chipHoverBg{};
        D2D1_COLOR_F chipBorder{};
        D2D1_COLOR_F chipHoverBorder{};
        D2D1_COLOR_F chipText{};
        D2D1_COLOR_F gripDotIdle{};
        D2D1_COLOR_F gripDotHover{};
        D2D1_COLOR_F toggleOnBg{};
        D2D1_COLOR_F toggleOffBg{};
    };

    /// 统一解析当前生效的明暗主题 ("dark" / "light" / "system" -> WinUtils::isSystemDarkMode())
    static bool isEffectiveDarkMode() noexcept;

    /// 统一解析当前生效的强调色归一化 RGB (支持预设名与 #RRGGBB 自定义色)
    static tools3000::core::AccentColorRGB effectiveAccentRGB() noexcept;

    /// 返回带透明度的 D2D 强调色
    static D2D1_COLOR_F effectiveAccentColor(float alpha = 1.0f) noexcept;

    /// 截屏画布实时毛玻璃背景上下文（零侵入传递已缓存的高斯模糊背景图供所有浮岛共享折射）
    struct GlassBackdropContext {
        ID2D1Factory* factory = nullptr;
        ID2D1Bitmap* blurredBitmap = nullptr;
        D2D1_SIZE_F canvasSize{};
        /// blurredBitmap 所覆盖区域在当前渲染坐标系下的左上角原点（默认 (0, 0)）
        D2D1_POINT_2F canvasOrigin{0.0f, 0.0f};
    };

    /// 统一解析浮层工具栏与菜单风格配置值（未知/空串安全回退 FloatingOverlayStyle::Solid）
    static FloatingOverlayStyle parseFloatingOverlayStyle(std::string_view value) noexcept;

    /// 读取当前全局 `/capture/floatingOverlayStyle` 偏好（默认 `"solid"`）
    static FloatingOverlayStyle currentFloatingOverlayStyle() noexcept;

    /// 纯策略函数：裁决当前高频浮层是否应构建并折射实时毛玻璃背板。
    /// 仅当 `!highContrast && transparencyEnabled && overlayStyle == "frosted" && surfaceMaterial != "solid"` 时返回 true。
    static bool shouldUseFrostedBackdrop(
        std::string_view overlayStyle,
        std::string_view surfaceMaterial,
        bool highContrast,
        bool transparencyEnabled) noexcept;

    /// 独立浮窗局部模糊背板缓存（严格遵守 0 自拍、0 拖拽卡顿、0 句柄泄漏与冷路径显存归零）
    struct BackdropCache {
        Microsoft::WRL::ComPtr<ID2D1Bitmap> bitmap;
        ID2D1RenderTarget* ownerTarget = nullptr;
        RECT capturedScreenRect{};
        bool capturedIsDark = false;
        bool valid = false;

        void reset() noexcept;

        /// 仅在窗口不可见（!windowVisible）或目标屏幕矩形与当前可见窗口矩形无交集时安全抓屏；
        /// 同位重绘（hover/计时刷新）直接 O(1) 复用；拖拽期与可能自拍场景严禁抓屏；
        /// 主题明暗切换自动失效重算对应 Luminosity 亮度走廊背板；默认 solid 模式下 0 抓屏、0 模糊、0 显存占用。
        bool ensureForScreenRect(
            ID2D1RenderTarget* rt,
            const RECT& targetScreenRect,
            bool windowVisible,
            const RECT* currentVisibleWindowRect = nullptr,
            bool isDragging = false,
            int maxLongEdge = 1280);

        [[nodiscard]] GlassBackdropContext makeContext(
            ID2D1Factory* factory,
            D2D1_POINT_2F canvasOrigin,
            D2D1_SIZE_F canvasSize) const noexcept;
    };

    /// 精准捕获指定物理屏幕矩形为 32bpp Top-Down BGRA（严格释放全部 GDI 句柄）
    static cv::Mat captureScreenRectBgra(const RECT& screenRect);

    /// 纯光学函数：将模糊后的单像素 BGRA 按明暗主题重映射至 Fluent 2 / Vibrancy Luminosity 安全亮度走廊
    /// - 浅色 (!isDark)：亮度软抬升至 [216, 252]，色度按 0.55f 温柔保留；
    /// - 深色 (isDark)：亮度压缩映射至 [16, 58]，色度按 0.62f 温柔保留。
    static cv::Vec4b remapPixelToLuminosityCorridor(const cv::Vec4b& bgra, bool isDark) noexcept;

    /// 统一深度柔焦 Vibrancy + Luminosity 亮度走廊背板生成（显式指定明暗态，供全屏截图、非模态标注与所有浮窗共享）
    static cv::Mat buildBlurredVibrancyBackdrop(const cv::Mat& bgra, bool isDark, int maxLongEdge = 1280);

    /// 向后兼容 2 参重载：自动读取当前生效明暗态构建对应 Luminosity 走廊背板
    static cv::Mat buildBlurredVibrancyBackdrop(const cv::Mat& bgra, int maxLongEdge = 1280);

    /// 将模糊 BGRA 矩阵上传为 96-DPI Direct2D 位图（像素与 DIP 1:1，配合 canvasOrigin/canvasSize 实现 HiDPI 0 偏移）
    static bool createBackdropBitmap(ID2D1RenderTarget* rt, const cv::Mat& blurredBgra, ID2D1Bitmap** outBitmap);

    /// RAII 作用域：在一次截屏渲染帧内复用已缓存的动态微晶调色板（0 每帧配置/注册表读取）
    class ScopedDisplayPalette {
    public:
        explicit ScopedDisplayPalette(const ThemePalette* palette) noexcept
            : m_previous(exchangeDisplayPalette(palette)) {}
        ~ScopedDisplayPalette() { exchangeDisplayPalette(m_previous); }
        ScopedDisplayPalette(const ScopedDisplayPalette&) = delete;
        ScopedDisplayPalette& operator=(const ScopedDisplayPalette&) = delete;

    private:
        const ThemePalette* m_previous = nullptr;
    };

    /// RAII 作用域：在一次截屏渲染帧内自动为所有 FloatingGlassBar 浮岛激活真毛玻璃折射
    class ScopedGlassBackdrop {
    public:
        explicit ScopedGlassBackdrop(const GlassBackdropContext* context) noexcept
            : m_previous(exchangeGlassBackdrop(context)) {}
        ~ScopedGlassBackdrop() { exchangeGlassBackdrop(m_previous); }
        ScopedGlassBackdrop(const ScopedGlassBackdrop&) = delete;
        ScopedGlassBackdrop& operator=(const ScopedGlassBackdrop&) = delete;

    private:
        const GlassBackdropContext* m_previous = nullptr;
    };

    /// RAII 作用域：在纯 CPU WARP 软渲染帧内收敛投影层数与渐变开销（全程保留 ID2D1BitmapBrush 零层真毛玻璃折射）
    class ScopedFastInteractiveMode {
    public:
        explicit ScopedFastInteractiveMode(bool enabled) noexcept
            : m_previous(exchangeFastInteractiveMode(enabled)) {}
        ~ScopedFastInteractiveMode() { exchangeFastInteractiveMode(m_previous); }
        ScopedFastInteractiveMode(const ScopedFastInteractiveMode&) = delete;
        ScopedFastInteractiveMode& operator=(const ScopedFastInteractiveMode&) = delete;

    private:
        bool m_previous = false;
    };

    /// 微晶玻璃面板绘制选项（支持显式开启纯 CPU WARP 软渲染轻量投影路径）
    struct StyleOptions {
        bool isDark = false;
        float shadowScale = 1.0f;
        bool fastInteractiveMode = false;
    };

    /// 微晶玻璃面板渲染管线决策结果（纯策略单一事实源，供 drawGlassPanel 与防回退单测共用）
    struct GlassPanelRenderPlan {
        size_t shadowLayerCount = 0;
        bool useLiveBackdropLayer = false;
        bool useBodyGradient = false;
        bool useRimGradient = false;
    };

    /// 解析当前微晶玻璃面板应采用的渲染管线规格：
    /// - 真毛玻璃折射已升级为 0 离屏 PushLayer 的 ID2D1BitmapBrush 单 Pass 圆角直绘，只要存在有效背板（hasLiveBackdrop == true），
    ///   无论常规模式还是 fastInteractiveMode，useLiveBackdropLayer 恒为 true，彻底根治拖动/软渲染毛玻璃灭灯闪白；
    /// - 硬件 GPU（fastInteractiveMode == false）：完整 7 层光学投影 + 垂直渐变主体与高光棱；
    /// - WARP 软渲染（fastInteractiveMode == true）：收敛为 2 层平滑外投影 + 单画刷透光微晶表面。
    static GlassPanelRenderPlan resolveGlassPanelRenderPlan(
        bool fullSurfaceWindowMode,
        bool hasLiveBackdrop,
        bool fastInteractiveMode) noexcept;

    /// 计算将模糊背板位图 DIP 空间精准映射到当前逻辑画布（支持任意 canvasOrigin 与多屏负坐标）的 BitmapBrush 仿射变换矩阵
    static D2D1_MATRIX_3X2_F computeBackdropBrushTransform(
        D2D1_POINT_2F canvasOrigin,
        D2D1_SIZE_F canvasSize,
        D2D1_SIZE_F bitmapSize) noexcept;

    /// 解析当前全套动态微晶调色板（雪瓷白 / 黑曜石玻璃 + 用户强调色，高对比度下自动切换不透明高对比实底）
    static ThemePalette resolveThemePalette() noexcept;
    // Only scoped UI draws may override the sRGB palette. Image pixels never use it.
    static const ThemePalette* exchangeDisplayPalette(const ThemePalette* palette) noexcept;
    static const GlassBackdropContext* exchangeGlassBackdrop(const GlassBackdropContext* context) noexcept;
    static bool exchangeFastInteractiveMode(bool enabled) noexcept;
    static bool isFastInteractiveModeActive() noexcept;
    static ThemePalette resolveThemePalette(bool isDark) noexcept;
    /// 纯可单测调色板解析入口：显式指定明暗态、高对比度模式、表面材质与强调色（留空回退当前配置）
    static ThemePalette resolveThemePaletteForState(
        bool isDark,
        bool highContrast,
        const std::string& surfaceMaterial = "",
        const std::string& accentColor = "") noexcept;

    // Direct2D overlays use a tinted surface; never blur the captured image itself.
    static D2D1_COLOR_F surfaceTint(bool dark, std::string_view material) noexcept;
    static D2D1_COLOR_F contrastingInk(D2D1_COLOR_F background) noexcept;
    /// 纯函数：保障任意品牌/自定义强调字在目标底板色上恒定达到 WCAG 目标对比度（默认 >= 5.5:1）
    static D2D1_COLOR_F ensureAccessibleAccentText(
        D2D1_COLOR_F accent,
        D2D1_COLOR_F surfaceBg,
        bool isDark,
        float minContrast = 5.5f) noexcept;
    /// Legacy dark HUD used by pinned images.
    static ThemePalette resolveHudPalette() noexcept;

    /// 绘制通用微晶玻璃浮岛底板（完整配置重载，支持 fastInteractiveMode）
    static void drawGlassPanel(
        ID2D1RenderTarget* rt,
        const D2D1_RECT_F& rect,
        float radius,
        const StyleOptions& options);

    /// 绘制通用微晶玻璃浮岛底板
    /// @param shadowScale 外阴影按 DPI 缩放倍率（默认 1.0f 保持历史画布内调用一致；独立高分屏分层浮窗传入 dpiScale 以避免 175%+ 圆角透明穿透）
    static void drawGlassPanel(
        ID2D1RenderTarget* rt,
        const D2D1_RECT_F& rect,
        float radius,
        bool isDark = isEffectiveDarkMode(),
        float shadowScale = 1.0f);

    /// 绘制独立不透明圆角窗口微晶表面（专为 SetLayeredWindowAttributes + SetWindowRgn 窗口提供与 drawGlassPanel 同源的垂直渐变、顶部 1px 玻璃高光与细腻内描边，零黑角）
    static void drawOpaqueGlassSurface(
        ID2D1RenderTarget* rt,
        const D2D1_RECT_F& rect,
        float radius,
        bool isDark = isEffectiveDarkMode());

    /// 绘制多态微晶按键胶囊 (Hover / Active / Danger / Confirm)
    static void drawButtonPill(
        ID2D1RenderTarget* rt,
        const D2D1_RECT_F& rect,
        float radius,
        bool isHovered,
        bool isActive,
        bool isDanger = false,
        bool isConfirm = false,
        float alpha = 1.0f,
        bool isDark = isEffectiveDarkMode());

    /// 绘制微晶细腻分隔线
    static void drawSeparator(
        ID2D1RenderTarget* rt,
        float x,
        float top,
        float bottom,
        float alpha = 1.0f,
        bool isDark = isEffectiveDarkMode());

    /// 绘制录屏停止主行动胶囊（温润珊瑚绯红垂直渐变 + 顶部内高光环，对齐截图工具栏主按钮质感）
    static void drawStopActionPill(
        ID2D1RenderTarget* rt,
        const D2D1_RECT_F& rect,
        float radius,
        bool isHovered,
        float alpha = 1.0f);
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_FLOATINGGLASSBAR_H
