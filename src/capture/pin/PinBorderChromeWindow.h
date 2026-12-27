#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinBorderChromeWindow.h — 每张贴图独立外扩幽灵光环与 360° 悬浮投影框架
//
// 职责:
//   将贴图边界辨识层（360° 悬浮光学投影 + 静止态淡发丝微光 + 聚焦/悬停主题外发光 +
//   鼠标穿透青色科技边）从 PinWindow 主画布中物理剥离，绘制于每张贴图外缘之外且挂载
//   Windows 10 2004+ / Windows 11 内核级 WDA_EXCLUDEFROMCAPTURE：
//   - 日常多贴图静置查看：即使未聚焦且白底贴白底/黑底贴黑底，每张贴图也能一眼浮起识别；
//   - 任何截屏/录屏工具（微信/QQ/飞书/系统截图/OBS/Tools3000）：DWM 硬件层自动隐身，
//     截出 100% 无边框、无阴影污染的纯净原图；
//   - 严格 Win32 Z-Order 相对锚定：所有边条永远锚定于宿主贴图 ownerHwnd 紧下方（TOPMOST 帯内），
//     视觉 100% 完整且数学保证永远不可能盖住右键菜单、子菜单、外置工具栏或贴图本体；
//   - 极致轻量双模式 + 零常驻 CPU 像素缓冲：
//       * 常规直角贴图：4 条不重叠细边条，UpdateLayeredWindow 提交 DWM 后立刻释放 DIB/DC；
//       * 平移拖动：BeginDeferWindowPos(4) 零重绘 144Hz 原子跟手；
//       * 圆角字签卡片（cornerRadius > 0.5px）：自动切换单窗精确圆角 SDF 外部轮廓环。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINBORDERCHROMEWINDOW_H
#define TOOLS3000_CAPTURE_PINBORDERCHROMEWINDOW_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>
#include <d2d1.h>

#include <array>
#include <cstdint>
#include <string_view>
#include <unordered_map>

namespace tools3000::capture {

/// 贴图外扩幽灵光环视觉风格（单一事实源）
enum class PinBorderStyle : int {
    /// 方案 A（推荐默认）：静止态 360° 悬浮柔影 + 1px 淡主题微光细边，聚焦/悬停点亮主题外发光
    SoftGlow = 0,
    /// 高辨识度常驻外发光：静止态即呈现清晰的柔和主题/分组外发光环，聚焦时进一步提亮加宽
    VividGlow = 1,
    /// 纯立体阴影：全态零彩色边，仅呈现干净的 360° 悬浮光学柔影，极简耐看
    ShadowOnly = 2,
    /// 纯净无边框：0px 描边、0px 外发光，适合多贴图无缝拼接与纯像素对齐（Issue #417）
    None = 3,
};

[[nodiscard]] PinBorderStyle parsePinBorderStyle(std::string_view raw) noexcept;
[[nodiscard]] const char* pinBorderStyleToString(PinBorderStyle style) noexcept;

/// 单张贴图边框与阴影显示状态对（供纯净无边框一键切换与单元测试共用 SSOT）
struct PinBorderVisualFlags {
    bool showBorder = true;
    bool showShadow = true;

    [[nodiscard]] constexpr bool isBorderlessPure(
        PinBorderStyle globalStyle = PinBorderStyle::SoftGlow) const noexcept {
        const bool effectiveBorder = showBorder && (globalStyle != PinBorderStyle::None);
        return !effectiveBorder && !showShadow;
    }
};

/// 计算按 B 键或点击「纯净无边框（无边无影）」后的目标状态：
/// - 若当前仍有边框或阴影 -> 一键同时关边+关影进入纯净无边框；
/// - 若已纯无边无影 -> 一键恢复全局默认边+影（若全局默认本身亦双关，则至少恢复柔影/边框确保双向可感知）。
[[nodiscard]] constexpr PinBorderVisualFlags togglePinBorderlessPureState(
    PinBorderVisualFlags current,
    PinBorderStyle globalStyle,
    bool defaultBorder,
    bool defaultShadow) noexcept {
    if (!current.isBorderlessPure(globalStyle)) {
        return PinBorderVisualFlags{false, false};
    }
    const bool effDefBorder = defaultBorder && (globalStyle != PinBorderStyle::None);
    if (effDefBorder || defaultShadow) {
        return PinBorderVisualFlags{effDefBorder, defaultShadow};
    }
    return PinBorderVisualFlags{globalStyle != PinBorderStyle::None, true};
}

struct PinBorderChromeRequest {
    HWND ownerHwnd = nullptr;
    RECT pinScreenRect{};
    float dpiScale = 1.0f;
    float strokeWidthPx = 2.0f;
    float cornerRadiusPx = 0.0f;
    float opacityScale = 1.0f;
    D2D1_COLOR_F color{0.23f, 0.51f, 0.96f, 0.95f};
    /// 外发光扩散像素半径（< 0 时按 dpiScale 自动计算）
    float glowPx = -1.0f;
    /// 外发光峰值强度 (0.0 ~ 1.0)
    float glowIntensity = 0.30f;
    /// 360° 悬浮光学投影扩散像素半径（< 0 时按 dpiScale 自动计算）
    float shadowRadiusPx = -1.0f;
    /// 360° 悬浮光学投影峰值透明度 (0.0 ~ 1.0，0 表示无投影)
    float shadowIntensity = 0.26f;
    /// 深色/浅色主题自适应标记（控制投影层次与中性发丝衬边对比度）
    bool isDarkTheme = true;
};

struct PinBorderStripGeometry {
    int bandPx = 6;
    /// 索引约定：0 = Top, 1 = Bottom, 2 = Left, 3 = Right（严格不重叠、完全位于 pinScreenRect 外部）
    std::array<RECT, 4> strips{};
};

class PinBorderChromeWindow {
public:
    static PinBorderChromeWindow& instance();

    /// 纯几何计算：生成完全位于 pinScreenRect 外部且四角零重叠的 4 条外扩边框带（供主流程与单测共用 SSOT）
    static PinBorderStripGeometry computeStripGeometry(
        const RECT& pinScreenRect,
        float strokeWidthPx,
        float dpiScale,
        float extraExtentPx = -1.0f) noexcept;

    /// 纯 Z-Order 双带紧锚策略：外扩光环/投影严格紧锚在宿主贴图 ownerHwnd 正下方且与宿主同带
    /// （置顶贴图锚定于 TOPMOST 帯、取消置顶的普通贴图锚定于普通桌面窗口帯），
    /// 同时数学保证永不高于活动右键菜单根窗，并让上层激活贴图与下层贴图重叠时的光边 100% 完整连贯。
    static HWND resolveInsertAfter(HWND ownerHwnd, HWND activeMenuRootHwnd) noexcept;

    /// 兼容入口：单图紧锚双带感知解析（确保每张贴图的光边/投影紧贴其本体正下方，杜绝重叠处光边被下层图吃掉）
    static HWND resolveInsertAfterInPinPool(
        HWND ownerHwnd,
        HWND lowestPinHwnd,
        HWND activeMenuRootHwnd) noexcept;

    void setLowestPinAnchor(HWND lowestPinHwnd) noexcept;
    void syncAllChromeZOrder(HWND lowestPinHwnd) noexcept;

    void showOrUpdate(const PinBorderChromeRequest& req);
    void syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect);
    void hideIfOwnedBy(HWND ownerHwnd) noexcept;
    void removeOwner(HWND ownerHwnd) noexcept;
    void hide() noexcept;
    void shutdown() noexcept;

    /// 兼容老版本 Windows (< Win10 2004) 的截屏前临时净空：
    /// 当系统支持 WDA_EXCLUDEFROMCAPTURE 时自动空操作（0ms 开销）
    void suspendForCapture() noexcept;
    void resumeAfterCapture() noexcept;

    bool isVisible() const noexcept;
    bool isVisibleFor(HWND ownerHwnd) const noexcept;
    HWND ownerHwnd() const noexcept { return m_lastOwnerHwnd; }
    bool isCaptureExcluded() const noexcept { return m_captureExcluded; }
    bool isUsingRoundedRing() const noexcept;
    bool isUsingRoundedRingFor(HWND ownerHwnd) const noexcept;
    bool isChromeWindow(HWND hwnd) const noexcept;

    size_t visibleOwnerCountForTest() const noexcept;
    HWND activeWindowForTest(int stripIndex = 0) const noexcept;
    HWND activeWindowForOwnerForTest(HWND ownerHwnd, int stripIndex = 0) const noexcept;
    RECT activeStripRectForTest(int stripIndex) const noexcept;
    RECT activeStripRectForOwnerForTest(HWND ownerHwnd, int stripIndex) const noexcept;

private:
    PinBorderChromeWindow() = default;
    ~PinBorderChromeWindow();
    PinBorderChromeWindow(const PinBorderChromeWindow&) = delete;
    PinBorderChromeWindow& operator=(const PinBorderChromeWindow&) = delete;

    struct LayerSlot {
        HWND hwnd = nullptr;
        HDC memDc = nullptr;
        HBITMAP dib = nullptr;
        HGDIOBJ oldBmp = nullptr;
        void* bits = nullptr;
        int w = 0;
        int h = 0;
        RECT screenRect{};
    };

    struct PinChromeEntry {
        std::array<LayerSlot, 4> strips{};
        LayerSlot roundedRing{};
        HWND ownerHwnd = nullptr;
        RECT pinScreenRect{};
        float dpiScale = 1.0f;
        float strokeWidthPx = 2.0f;
        float cornerRadiusPx = 0.0f;
        float opacityScale = 1.0f;
        float glowPx = -1.0f;
        float glowIntensity = 0.30f;
        float shadowRadiusPx = -1.0f;
        float shadowIntensity = 0.26f;
        bool isDarkTheme = true;
        D2D1_COLOR_F color{0.23f, 0.51f, 0.96f, 0.95f};
        int bandPx = 6;
        bool usingRoundedRing = false;
        bool visible = false;
    };

    bool ensureClassRegistered() noexcept;
    bool ensureLayerWindow(LayerSlot& slot) noexcept;
    bool ensureLayerSurface(LayerSlot& slot, int w, int h) noexcept;
    void releaseLayerSurface(LayerSlot& slot) noexcept;
    void hideSlot(LayerSlot& slot) noexcept;
    void destroySlot(LayerSlot& slot) noexcept;
    void hideEntry(PinChromeEntry& entry) noexcept;
    void destroyEntry(PinChromeEntry& entry) noexcept;
    void applyCaptureExclusion(HWND hwnd) noexcept;
    void renderStripMode(PinChromeEntry& entry, const PinBorderChromeRequest& req);
    void renderRoundedRingMode(PinChromeEntry& entry, const PinBorderChromeRequest& req);
    void paintEdgePixelBand(LayerSlot& slot, const RECT& stripRect, const RECT& pinRect,
                            float strokeWidthPx, float glowPx, float glowIntensity,
                            float shadowRadiusPx, float shadowIntensity,
                            float dpiScale, bool isDarkTheme,
                            const D2D1_COLOR_F& col) noexcept;
    void paintRoundedRing(LayerSlot& slot, const RECT& ringRect, const RECT& pinRect,
                          float cornerRadiusPx, float strokeWidthPx, float glowPx,
                          float glowIntensity, float shadowRadiusPx, float shadowIntensity,
                          float dpiScale, bool isDarkTheme,
                          const D2D1_COLOR_F& col) noexcept;
    void presentSlot(LayerSlot& slot, HWND ownerHwnd, const RECT& screenRect) noexcept;
    HWND resolveEffectivePoolAnchor(HWND ownerHwnd) const noexcept;
    void pruneDeadOwners() noexcept;

    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static bool s_classRegistered;

    std::unordered_map<HWND, PinChromeEntry> m_entries;
    HWND m_lastOwnerHwnd = nullptr;
    HWND m_lowestPinAnchorHwnd = nullptr;
    bool m_captureExcluded = false;
    bool m_suspendedForCapture = false;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINBORDERCHROMEWINDOW_H
