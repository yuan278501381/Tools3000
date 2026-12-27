#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinNoteCaptionWindow.h — 贴图正下方独立微晶备注字幕胶囊
//
// 职责:
//   - 将自定义备注从顶部工具栏解放出来，优雅停靠在贴图正下方（零遮挡图片内容、绝不撑胖顶部浮条）；
//   - 支持多张贴图各自拥有独立备注条，挂载 WDA_EXCLUDEFROMCAPTURE（截屏自动隐身）；
//   - UpdateLayeredWindow 提交后立即释放临时 DIB/DC（零常驻像素缓冲），贴图拖动/缩放时
//     144Hz 零重绘跟手；点击胶囊直接呼出 PinNotePopup 原地编辑；
//   - 自动避让屏幕工作区底边与下方停靠的外部工具栏，0 像素重叠。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINNOTECAPTIONWINDOW_H
#define TOOLS3000_CAPTURE_PINNOTECAPTIONWINDOW_H

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include "capture/core/FloatingGlassBar.h"
#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <functional>
#include <string>
#include <unordered_map>

namespace tools3000::capture {

struct PinNoteCaptionRequest {
    HWND ownerHwnd = nullptr;
    RECT pinScreenRect{};
    std::string noteUtf8;
    float dpiScale = 1.0f;
    bool isDarkTheme = true;
    bool hasFloatingBarAvoid = false;
    RECT floatingBarScreenRect{};
    std::function<void()> onClickEdit;
};

struct PinNoteCaptionPlacement {
    RECT panelScreenRect{};
    bool placedBelow = true;
};

class PinNoteCaptionWindow {
public:
    static PinNoteCaptionWindow& instance();

    /// 纯静态几何算法：计算贴图下方微晶备注胶囊的精确屏幕落位（供运行期与单元测试共用 SSOT）
    static PinNoteCaptionPlacement computeCaptionPlacement(
        const RECT& pinScreenRect,
        const RECT& workArea,
        const RECT* floatingBarAvoidRect,
        int panelW,
        int panelH,
        float dpiScale) noexcept;

    void showOrUpdate(const PinNoteCaptionRequest& req);
    void syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect);
    void hideIfOwnedBy(HWND ownerHwnd) noexcept;
    void removeOwner(HWND ownerHwnd) noexcept;
    void hideAll() noexcept;
    void shutdown() noexcept;

    bool isVisibleFor(HWND ownerHwnd) const noexcept;
    RECT panelScreenRectFor(HWND ownerHwnd) const noexcept;

private:
    struct Entry {
        HWND hwnd = nullptr;
        HWND ownerHwnd = nullptr;
        RECT pinScreenRect{};
        RECT panelScreenRect{};
        RECT windowScreenRect{};
        std::string noteUtf8;
        std::string surfaceMaterial;
        float dpiScale = 1.0f;
        bool isDark = true;
        bool visible = false;
        bool hovered = false;
        bool trackingMouse = false;
        int shadowPadPx = 0;
        FloatingGlassBar::BackdropCache backdropCache;
        std::function<void()> onClickEdit;
    };

    PinNoteCaptionWindow() = default;
    ~PinNoteCaptionWindow();
    PinNoteCaptionWindow(const PinNoteCaptionWindow&) = delete;
    PinNoteCaptionWindow& operator=(const PinNoteCaptionWindow&) = delete;

    bool ensureSharedD2D(float dpiScale);
    bool ensureEntryWindow(Entry& entry);
    void renderEntry(Entry& entry, const RECT* floatingBarAvoidRect);
    static void applyCaptureExclusion(HWND hwnd) noexcept;
    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    static bool s_classRegistered;
    std::unordered_map<HWND, Entry> m_entries;
    std::unordered_map<HWND, HWND> m_hwndToOwner;

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> m_dcTarget;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> m_textFmt;
    float m_cachedFontScale = 0.0f;
    int m_cachedLangId = -1;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINNOTECAPTIONWINDOW_H
