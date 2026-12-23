#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinFoldPeekWindow.h — 折叠贴图悬停轻预览独立无焦点浮窗 (Issue #471)
//
// 职责:
//   - 当鼠标停留在折叠态贴图缩略图约 350ms 后，在旁侧浮出完整原图高清轻预览卡片；
//   - 全进程单例：扫过 10 张折叠缩略图时无缝瞬切，最多仅存在 1 个预览窗口；
//   - WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW
//     100% 鼠标点透、零抢焦点、截屏硬件隐身 (WDA_EXCLUDEFROMCAPTURE)、不触发专注助手；
//   - 自动沿 右 -> 左 -> 下 -> 上 四方位寻位并严格钳制于显示器工作区内，与缩略图零重叠；
//   - 隐藏时立即释放全部 D2D GPU 资源（严禁在悬停/隐藏热路径调用 trimWorkingSet）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINFOLDPEEKWINDOW_H
#define TOOLS3000_CAPTURE_PINFOLDPEEKWINDOW_H

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <d2d1_1.h>
#include <wrl/client.h>
#include <opencv2/core.hpp>

#include <cstdint>

namespace tools3000::capture {

enum class PinFoldPeekSide : uint8_t {
    Right = 0,
    Left = 1,
    Bottom = 2,
    Top = 3,
};

struct PinFoldPeekPlacement {
    RECT cardScreenRect{};
    int imageDrawW = 0;
    int imageDrawH = 0;
    int framePadPx = 0;
    PinFoldPeekSide side = PinFoldPeekSide::Right;
};

struct PinFoldPeekRequest {
    HWND ownerHwnd = nullptr;
    RECT thumbScreenRect{};
    cv::Mat fullPreviewBgra;   ///< 预乘 BGRA 轻量完整原图缓冲（<= 320px）
    int origImageWidth = 0;    ///< 原图逻辑宽度（用于控制放大上限 <= 2x）
    int origImageHeight = 0;
    bool hasAlpha = false;
    bool isDarkTheme = true;
    float dpiScale = 1.0f;
};

class PinFoldPeekWindow {
public:
    static PinFoldPeekWindow& instance();

    /// 纯静态几何算法：计算悬停轻预览浮窗的精确落位与尺寸（右 -> 左 -> 下 -> 上，零重叠，严格钳制于工作区）
    static PinFoldPeekPlacement computePeekPlacement(
        const RECT& thumbScreenRect,
        const RECT& workArea,
        int imgW,
        int imgH,
        float dpiScale) noexcept;

    void showForPin(const PinFoldPeekRequest& req);
    void hideIfOwnedBy(HWND ownerHwnd) noexcept;
    void hide() noexcept;
    void shutdown() noexcept;

    bool isVisible() const noexcept;
    bool isVisibleFor(HWND ownerHwnd) const noexcept;
    HWND ownerHwnd() const noexcept { return m_ownerHwnd; }

private:
    PinFoldPeekWindow() = default;
    ~PinFoldPeekWindow();
    PinFoldPeekWindow(const PinFoldPeekWindow&) = delete;
    PinFoldPeekWindow& operator=(const PinFoldPeekWindow&) = delete;

    bool ensureWindow();
    bool ensureRenderTarget(UINT width, UINT height);
    void releaseGpuResources() noexcept;
    void render();
    static void applyCaptureExclusion(HWND hwnd) noexcept;
    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    static bool s_classRegistered;

    HWND m_hwnd = nullptr;
    HWND m_ownerHwnd = nullptr;
    bool m_visible = false;
    bool m_hasAlpha = false;
    bool m_isDark = true;
    float m_dpiScale = 1.0f;
    PinFoldPeekPlacement m_placement{};
    cv::Mat m_peekBgra;

    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> m_renderTarget;
    Microsoft::WRL::ComPtr<ID2D1Bitmap> m_bitmap;
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_PINFOLDPEEKWINDOW_H
