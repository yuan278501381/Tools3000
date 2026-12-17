#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ClipboardHoverPreviewWindow.h — 剪贴板卡片窗外无焦点悬停放大预览浮窗 (#160)
//
// 职责与世界级设计基准 (SRP / Zero-Focus / Zero-Idle-RAM):
//   1. 纯原生 Win32 分层穿透浮窗 (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW |
//      WS_EX_NOACTIVATE | WS_EX_TOPMOST)，绝不抢占剪贴板或目标应用焦点，鼠标事件 100% 穿透；
//   2. 智能停靠剪贴板窗外宽裕一侧（右优先、不够翻左），对齐悬停卡片纵向中心并钳制在工作区内；
//   3. 三分型高清图片渲染：小图 1:1 居中不拉糊 / 常规大图 contain 降采样 + 缩放角标 /
//      超长竖图 (H/W > 2.2) Fit-Width Top-Crop 首屏清晰裁切 + 底部渐隐长图提示；
//   4. 同步支持截断长文本（前 ~25 行清晰排版）与多文件清单展开；短文本/纯色不喧宾夺主；
//   5. 隐藏即释放全部解码位图与临时 DIB，0 常驻内存、0 后台轮询。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_CLIPBOARDHOVERPREVIEWWINDOW_H
#define TOOLS3000_UI_CLIPBOARDHOVERPREVIEWWINDOW_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <functional>
#include <string>
#include <string_view>
#include <vector>

struct ID2D1Factory;
struct IDWriteFactory;

namespace tools3000::ui {

enum class HoverImageLayoutKind : uint8_t {
    SmallNative = 0,         ///< 小图原尺寸 1:1 居中，绝不暴力拉伸糊掉
    StandardContain = 1,     ///< 常规大图高清等比 contain 缩放
    LongVerticalTopCrop = 2  ///< 超长竖图 (aspect > 2.2) Fit-Width Top-Crop 首屏裁切
};

struct HoverImageLayout {
    HoverImageLayoutKind kind = HoverImageLayoutKind::SmallNative;
    int dstW = 0;       ///< 目标绘制物理宽 (px)
    int dstH = 0;       ///< 目标绘制物理高 (px)
    int srcCropW = 0;   ///< 源图裁切宽 (px)
    int srcCropH = 0;   ///< 源图裁切高 (px)
    int zoomPercent = 100;
};

/// 剪贴板悬停预览浮窗纯数学策略与布局求解器（0 HWND 依赖，100% 离线可测）
struct ClipboardHoverPreviewPolicy {
    static constexpr double LONG_VERTICAL_ASPECT_THRESHOLD = 2.2;
    static constexpr size_t LONG_TEXT_MIN_UTF8_BYTES = 120;
    static constexpr int LONG_TEXT_MIN_LINE_BREAKS = 2;
    static constexpr int MAX_IMAGE_BOX_W_DIP = 700;
    static constexpr int MAX_IMAGE_BOX_H_DIP = 540;
    static constexpr int MIN_PREVIEW_W_DIP = 220;
    static constexpr int TEXT_PREVIEW_W_DIP = 460;
    static constexpr int TEXT_PREVIEW_MAX_H_DIP = 480;
    static constexpr int FILES_PREVIEW_W_DIP = 440;
    static constexpr int FILES_PREVIEW_MAX_H_DIP = 420;

    /// 三分型图片布局求解器：
    /// - imgW <= maxBoxW && imgH <= maxBoxH -> SmallNative (1:1 不拉糊)
    /// - (imgH / imgW > 2.2) && imgH > maxBoxH -> LongVerticalTopCrop (宽适配 + 顶部首屏裁切)
    /// - 其余 -> StandardContain (高清等比适应框内)
    static inline HoverImageLayout solveImageLayout(
        int imgW,
        int imgH,
        int maxBoxW,
        int maxBoxH) noexcept {
        HoverImageLayout out{};
        if (imgW <= 0 || imgH <= 0 || maxBoxW <= 0 || maxBoxH <= 0) {
            return out;
        }
        out.srcCropW = imgW;
        out.srcCropH = imgH;

        if (imgW <= maxBoxW && imgH <= maxBoxH) {
            out.kind = HoverImageLayoutKind::SmallNative;
            out.dstW = imgW;
            out.dstH = imgH;
            out.zoomPercent = 100;
            return out;
        }

        const double aspect = static_cast<double>(imgH) / static_cast<double>(imgW);
        if (aspect > LONG_VERTICAL_ASPECT_THRESHOLD && imgH > maxBoxH) {
            out.kind = HoverImageLayoutKind::LongVerticalTopCrop;
            // 尽量保证宽图可读性：宽度贴齐 maxBoxW（但不放大窄长图超过 1:1）
            const int targetW = (std::min)(imgW, maxBoxW);
            const double scale = static_cast<double>(targetW) / static_cast<double>(imgW);
            const int targetH = maxBoxH;
            const int cropH = std::clamp(
                static_cast<int>(std::ceil(static_cast<double>(targetH) / (std::max)(scale, 0.01))),
                1,
                imgH);
            out.dstW = (std::max)(1, targetW);
            out.dstH = (std::max)(1, targetH);
            out.srcCropW = imgW;
            out.srcCropH = cropH;
            out.zoomPercent = std::clamp(static_cast<int>(std::lround(scale * 100.0)), 1, 100);
            return out;
        }

        out.kind = HoverImageLayoutKind::StandardContain;
        const double scaleW = static_cast<double>(maxBoxW) / static_cast<double>(imgW);
        const double scaleH = static_cast<double>(maxBoxH) / static_cast<double>(imgH);
        const double scale = (std::min)(1.0, (std::min)(scaleW, scaleH));
        out.dstW = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(imgW) * scale)));
        out.dstH = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(imgH) * scale)));
        out.zoomPercent = std::clamp(static_cast<int>(std::lround(scale * 100.0)), 1, 100);
        return out;
    }

    /// 窗外智能停靠矩形求解器：
    /// - 优先停靠在剪贴板窗口右侧（anchorPopupRect.right + gapPx）；
    /// - 右侧空间放不下且左侧可用空间更宽裕时自动翻转停靠左侧；
    /// - 纵向尽量居中对齐悬停卡片 Y 坐标并严密钳制在当前显示器工作区 [workArea.top+margin, workArea.bottom-margin]。
    static inline RECT computeDockRect(
        const RECT& anchorPopupRect,
        const RECT& monitorWorkArea,
        int anchorCardCenterY,
        int previewW,
        int previewH,
        int gapPx,
        int marginPx) noexcept {
        const int workW = (std::max)(1, static_cast<int>(monitorWorkArea.right - monitorWorkArea.left));
        const int workH = (std::max)(1, static_cast<int>(monitorWorkArea.bottom - monitorWorkArea.top));
        const int clampedW = (std::min)((std::max)(1, previewW), (std::max)(1, workW - marginPx * 2));
        const int clampedH = (std::min)((std::max)(1, previewH), (std::max)(1, workH - marginPx * 2));

        const int rightAvail = (monitorWorkArea.right - marginPx) - (anchorPopupRect.right + gapPx);
        const int leftAvail = (anchorPopupRect.left - gapPx) - (monitorWorkArea.left + marginPx);

        int x = 0;
        if (rightAvail >= clampedW || rightAvail >= leftAvail) {
            x = anchorPopupRect.right + gapPx;
            if (x + clampedW > monitorWorkArea.right - marginPx) {
                x = monitorWorkArea.right - marginPx - clampedW;
            }
        } else {
            x = anchorPopupRect.left - gapPx - clampedW;
            if (x < monitorWorkArea.left + marginPx) {
                x = monitorWorkArea.left + marginPx;
            }
        }
        x = std::clamp(x, static_cast<int>(monitorWorkArea.left + marginPx),
                       (std::max)(static_cast<int>(monitorWorkArea.left + marginPx),
                                  static_cast<int>(monitorWorkArea.right - marginPx - clampedW)));

        int y = anchorCardCenterY - clampedH / 2;
        const int minY = monitorWorkArea.top + marginPx;
        const int maxY = (std::max)(minY, static_cast<int>(monitorWorkArea.bottom - marginPx - clampedH));
        y = std::clamp(y, minY, maxY);

        return RECT{x, y, x + clampedW, y + clampedH};
    }

    /// 判断某条剪贴板内容是否值得弹出窗外悬停放大预览（短词/纯色不打扰）
    static inline bool shouldTriggerHoverPreviewForItem(
        std::string_view kind,
        std::string_view textUtf8,
        int fileCount,
        int imageWidth,
        int imageHeight) noexcept {
        if (kind == "image") {
            return imageWidth > 0 || imageHeight > 0 || !textUtf8.empty();
        }
        if (kind == "files") {
            return fileCount >= 1;
        }
        if (kind == "text") {
            if (textUtf8.size() > LONG_TEXT_MIN_UTF8_BYTES) {
                return true;
            }
            int lineBreaks = 0;
            for (char c : textUtf8) {
                if (c == '\n') {
                    ++lineBreaks;
                    if (lineBreaks >= LONG_TEXT_MIN_LINE_BREAKS) {
                        return true;
                    }
                }
            }
            return false;
        }
        return false;
    }
};

class ClipboardHoverPreviewWindow final {
public:
    static ClipboardHoverPreviewWindow& instance();

    /// 为指定剪贴板条目异步准备并呈现窗外无焦点悬停预览浮窗（严格校验序号防过期覆盖）
    void showForItem(HWND anchorPopupHwnd, uint64_t itemId, int anchorCardCenterYScreenPx);

    /// 0ms 瞬隐并取消一切在途异步解码（0 位图常驻）
    void hide();

    /// 销毁浮窗与 D2D/DWrite 工厂
    void destroy();

    bool isVisible() const noexcept { return m_visible.load(std::memory_order_acquire); }

    /// 供宿主在切换单/双栏时计算自适应伸缩矩形（失败返回 false）
    static bool computeAdaptiveModeResizeRectForHwnd(
        HWND popupHwnd,
        int targetWidthDip,
        RECT& outRect) noexcept;

    /// 供宿主按逻辑卡片 Y 偏移换算屏幕坐标并展示悬停预览
    void showForItemAtPopupDipY(HWND anchorPopupHwnd, uint64_t itemId, double anchorYDip);

    /// 按用户内置 Picasa 看图器启用开关路由打开剪贴板图片 (#160)
    static void openImageBlobWithViewerPreference(uint64_t itemId);

    /// 进程外保存对话框另存为剪贴板图片（不阻塞主线程，完成后在主线程回调 onFinished）
    static bool saveImageBlobAsAsync(HWND ownerHwnd, uint64_t itemId, std::function<void()> onFinished);

private:
    ClipboardHoverPreviewWindow() = default;
    ~ClipboardHoverPreviewWindow();
    ClipboardHoverPreviewWindow(const ClipboardHoverPreviewWindow&) = delete;
    ClipboardHoverPreviewWindow& operator=(const ClipboardHoverPreviewWindow&) = delete;

    bool ensureWindowAndFactories();
    void renderImagePayloadOnMainThread(
        uint64_t reqSeq,
        HWND anchorPopupHwnd,
        int anchorCardCenterY,
        const HoverImageLayout& layout,
        int origW,
        int origH,
        const std::vector<uint8_t>& pbgraPixels,
        const std::wstring& footerText);
    void renderTextPayloadOnMainThread(
        uint64_t reqSeq,
        HWND anchorPopupHwnd,
        int anchorCardCenterY,
        const std::wstring& bodyText,
        const std::wstring& footerText,
        bool isFileList);

    HWND m_hwnd = nullptr;
    ID2D1Factory* m_d2dFactory = nullptr;
    IDWriteFactory* m_dwriteFactory = nullptr;
    std::atomic<bool> m_visible{false};
    std::atomic<uint64_t> m_requestSeq{0};
    uint64_t m_activeItemId = 0;
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_CLIPBOARDHOVERPREVIEWWINDOW_H
