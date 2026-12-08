#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinBorderChromeWindow.h — 贴图单例外扩幽灵聚焦边框窗口 (WDA_EXCLUDEFROMCAPTURE)
//
// 职责:
//   将贴图聚焦/高亮边框从 PinWindow 主画布中彻底剥离，绘制在贴图外缘之外的透明鼠标穿透
//   伴随层中，并挂载 Windows 10 2004+ / Windows 11 内核级 WDA_EXCLUDEFROMCAPTURE：
//   - 日常屏幕查看：清晰呈现主题色聚焦框、分组宝石色框或柔和发光轮廓，且 0 像素侵占图片边缘
//   - 任何截图/录屏（微信/QQ/飞书/系统截图/OBS/Tools3000）：DWM 硬件层自动隐身，截出 100%
//     无边框污染的纯净原图
//   - 极限轻量双模式：
//       * 常规直角贴图：采用 4 条不重叠 8px 细边条窗口（4K 贴图内存 < 250KB），纯平移拖动时
//         通过 BeginDeferWindowPos(4) 零重绘 144Hz 原子跟随
//       * 圆角字签卡片（cornerRadius > 0.5px）：自动切换单窗精确圆角 SDF 外部轮廓环
//   - 低于 Win10 2004 的极老系统提供 suspendForCapture() / resumeAfterCapture() 无感兜底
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

namespace tools3000::capture {

struct PinBorderChromeRequest {
    HWND ownerHwnd = nullptr;
    RECT pinScreenRect{};
    float dpiScale = 1.0f;
    float strokeWidthPx = 2.0f;
    float cornerRadiusPx = 0.0f;
    float opacityScale = 1.0f;
    D2D1_COLOR_F color{0.23f, 0.51f, 0.96f, 0.95f};
};

struct PinBorderStripGeometry {
    int bandPx = 5;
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
        float dpiScale) noexcept;

    void showOrUpdate(const PinBorderChromeRequest& req);
    void syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect);
    void hideIfOwnedBy(HWND ownerHwnd) noexcept;
    void hide() noexcept;
    void shutdown() noexcept;

    /// 兼容老版本 Windows (< Win10 2004) 的截屏前临时净空：
    /// 当系统支持 WDA_EXCLUDEFROMCAPTURE 时自动空操作（0ms 开销）
    void suspendForCapture() noexcept;
    void resumeAfterCapture() noexcept;

    bool isVisible() const noexcept { return m_visible && !m_suspendedForCapture; }
    HWND ownerHwnd() const noexcept { return m_ownerHwnd; }
    bool isCaptureExcluded() const noexcept { return m_captureExcluded; }
    bool isUsingRoundedRing() const noexcept { return m_usingRoundedRing; }
    HWND activeWindowForTest(int stripIndex = 0) const noexcept;
    RECT activeStripRectForTest(int stripIndex) const noexcept;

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

    bool ensureClassRegistered() noexcept;
    bool ensureLayerWindow(LayerSlot& slot) noexcept;
    bool ensureLayerSurface(LayerSlot& slot, int w, int h) noexcept;
    void releaseLayerSurface(LayerSlot& slot) noexcept;
    void hideSlot(LayerSlot& slot) noexcept;
    void destroySlot(LayerSlot& slot) noexcept;
    void applyCaptureExclusion(HWND hwnd) noexcept;
    void renderStripMode(const PinBorderChromeRequest& req);
    void renderRoundedRingMode(const PinBorderChromeRequest& req);
    void paintEdgePixelBand(LayerSlot& slot, const RECT& stripRect, const RECT& pinRect,
                            float strokeWidthPx, float glowPx, const D2D1_COLOR_F& col) noexcept;
    void paintRoundedRing(LayerSlot& slot, const RECT& ringRect, const RECT& pinRect,
                          float cornerRadiusPx, float strokeWidthPx, float glowPx,
                          const D2D1_COLOR_F& col) noexcept;
    void presentSlot(LayerSlot& slot, const RECT& screenRect) noexcept;

    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static bool s_classRegistered;

    std::array<LayerSlot, 4> m_strips{};
    LayerSlot m_roundedRing{};

    HWND m_ownerHwnd = nullptr;
    RECT m_pinScreenRect{};
    float m_dpiScale = 1.0f;
    float m_strokeWidthPx = 2.0f;
    float m_cornerRadiusPx = 0.0f;
    float m_opacityScale = 1.0f;
    D2D1_COLOR_F m_color{0.23f, 0.51f, 0.96f, 0.95f};
    int m_bandPx = 5;
    bool m_visible = false;
    bool m_usingRoundedRing = false;
    bool m_captureExcluded = false;
    bool m_suspendedForCapture = false;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINBORDERCHROMEWINDOW_H
