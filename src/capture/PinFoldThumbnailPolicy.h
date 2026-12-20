#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinFoldThumbnailPolicy.h — 贴图双击缩略图（截图一角）几何与取景纯策略 (SSOT)
//
// 解决 Issue #368（对标 Snipaste / PixPin 贴图缩略图展示截图一角）：
//   1. 将原本千篇一律的纯文字胶囊「贴图 (双击展开)」升级为紧凑圆角截图方砖（56x56 DIP）；
//   2. 双击落点优先围绕点击位置取清晰局部一角（1.45x 温和取景窗），键盘 M / 右键 / 重启恢复
//      回退左上角有效内容区（文本卡片自动跳过外圈留白 padding）；
//   3. 透明 PNG 自动检测全透明空角并平移贴合至非透明包围盒，底层铺柔和微晶/棋盘衬底，
//      彻底杜绝透明缩略图“看不见且鼠标点穿”的边界缺陷；
//   4. 配合折叠态最大 128x128 BGRA 预裁微图（仅 <= 64 KB），100% 保持 4K 贴图冷压缩低内存红线。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#include <algorithm>
#include <cmath>
#include <cstdint>

namespace tools3000::capture {

struct PinFoldRectI {
    int x = 0;
    int y = 0;
    int width = 0;
    int height = 0;

    bool valid() const noexcept { return width > 0 && height > 0; }
};

struct PinFoldCropPlan {
    PinFoldRectI srcRect{};
    bool centeredFit = false;
};

struct PinFoldThumbnailPolicy {
    static constexpr float kThumbLogicalSideDip = 56.0f;
    static constexpr float kThumbCornerRadiusDip = 10.0f;
    static constexpr float kCornerSampleFactor = 1.45f;
    static constexpr int kPreviewCacheMaxPx = 128;

    static SIZE computeThumbWindowSize(float dpiScale) noexcept {
        const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
        const int side = (std::max)(36, static_cast<int>(std::lround(kThumbLogicalSideDip * safeScale)));
        return SIZE{side, side};
    }

    static int computeThumbCornerRadiusPx(float dpiScale) noexcept {
        const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
        return (std::max)(4, static_cast<int>(std::lround(kThumbCornerRadiusDip * safeScale)));
    }

    /// 计算缩略块收起时的屏幕左上角锚点：
    /// - 双击触发：以双击落点为中心原地收起，并钳制在原展开矩形与当前显示器工作区内；
    /// - 非双击触发（M / 右键 / 工具栏 / 会话恢复）：保持原图左上角锚点并钳制在工作区内。
    static POINT computeFoldWindowOrigin(
        const RECT& unfoldedRect,
        SIZE foldSize,
        const POINT* triggerClientPt,
        const RECT& workArea) noexcept {
        int posX = unfoldedRect.left;
        int posY = unfoldedRect.top;
        if (triggerClientPt != nullptr) {
            const int clickScreenX = unfoldedRect.left + triggerClientPt->x;
            const int clickScreenY = unfoldedRect.top + triggerClientPt->y;
            posX = clickScreenX - foldSize.cx / 2;
            posY = clickScreenY - foldSize.cy / 2;
            const int unfoldedW = unfoldedRect.right - unfoldedRect.left;
            const int unfoldedH = unfoldedRect.bottom - unfoldedRect.top;
            if (unfoldedW >= foldSize.cx) {
                posX = std::clamp(posX, static_cast<int>(unfoldedRect.left),
                                  static_cast<int>(unfoldedRect.right - foldSize.cx));
            } else {
                posX = unfoldedRect.left;
            }
            if (unfoldedH >= foldSize.cy) {
                posY = std::clamp(posY, static_cast<int>(unfoldedRect.top),
                                  static_cast<int>(unfoldedRect.bottom - foldSize.cy));
            } else {
                posY = unfoldedRect.top;
            }
        }
        const int workW = workArea.right - workArea.left;
        const int workH = workArea.bottom - workArea.top;
        if (workW >= foldSize.cx && workH >= foldSize.cy) {
            posX = std::clamp(posX, static_cast<int>(workArea.left),
                              static_cast<int>(workArea.right - foldSize.cx));
            posY = std::clamp(posY, static_cast<int>(workArea.top),
                              static_cast<int>(workArea.bottom - foldSize.cy));
        }
        return POINT{posX, posY};
    }

    /// 计算从源图像中裁切“截图一角”的矩形区域（纯数学策略，零 OpenCV/D2D 依赖）。
    static PinFoldCropPlan computeSourceCropPlan(
        int imgW,
        int imgH,
        float displayScale,
        int thumbPx,
        const POINT* triggerClientPt,
        bool isTextCard,
        const PinFoldRectI* nonTransparentBounds = nullptr) noexcept {
        PinFoldCropPlan plan{};
        if (imgW <= 0 || imgH <= 0) {
            return plan;
        }
        const int safeThumbPx = (std::max)(36, thumbPx);
        if (imgW <= safeThumbPx && imgH <= safeThumbPx) {
            plan.srcRect = PinFoldRectI{0, 0, imgW, imgH};
            plan.centeredFit = true;
            return plan;
        }

        const int idealSpan = std::clamp(
            static_cast<int>(std::lround(static_cast<float>(safeThumbPx) * kCornerSampleFactor)),
            safeThumbPx,
            256);
        const int cropW = (std::min)(imgW, idealSpan);
        const int cropH = (std::min)(imgH, idealSpan);
        const int maxX = (std::max)(0, imgW - cropW);
        const int maxY = (std::max)(0, imgH - cropH);

        int srcX = 0;
        int srcY = 0;
        if (triggerClientPt != nullptr) {
            const float safeScale = (displayScale > 0.05f) ? displayScale : 1.0f;
            const int imgCenterX = static_cast<int>(std::lround(static_cast<float>(triggerClientPt->x) / safeScale));
            const int imgCenterY = static_cast<int>(std::lround(static_cast<float>(triggerClientPt->y) / safeScale));
            srcX = std::clamp(imgCenterX - cropW / 2, 0, maxX);
            srcY = std::clamp(imgCenterY - cropH / 2, 0, maxY);
        } else if (isTextCard) {
            // 文本微晶卡片四周留有内边距，跳过外圈空白直接对准正文开头字符
            srcX = std::clamp((std::min)(14, imgW / 10), 0, maxX);
            srcY = std::clamp((std::min)(10, imgH / 10), 0, maxY);
        }

        // 透明 PNG 空角兜底：若选定一角与非透明包围盒重叠面积过低（< 15%），自动贴合至非透明内容区
        if (nonTransparentBounds != nullptr && nonTransparentBounds->valid()) {
            const int interL = (std::max)(srcX, nonTransparentBounds->x);
            const int interT = (std::max)(srcY, nonTransparentBounds->y);
            const int interR = (std::min)(srcX + cropW, nonTransparentBounds->x + nonTransparentBounds->width);
            const int interB = (std::min)(srcY + cropH, nonTransparentBounds->y + nonTransparentBounds->height);
            const int64_t interArea = (interR > interL && interB > interT)
                ? static_cast<int64_t>(interR - interL) * static_cast<int64_t>(interB - interT)
                : 0;
            const int64_t cropArea = static_cast<int64_t>(cropW) * static_cast<int64_t>(cropH);
            if (cropArea > 0 && interArea * 100 < cropArea * 15) {
                if (nonTransparentBounds->width <= cropW && nonTransparentBounds->height <= cropH) {
                    const int bbCx = nonTransparentBounds->x + nonTransparentBounds->width / 2;
                    const int bbCy = nonTransparentBounds->y + nonTransparentBounds->height / 2;
                    srcX = std::clamp(bbCx - cropW / 2, 0, maxX);
                    srcY = std::clamp(bbCy - cropH / 2, 0, maxY);
                } else {
                    srcX = std::clamp(nonTransparentBounds->x, 0, maxX);
                    srcY = std::clamp(nonTransparentBounds->y, 0, maxY);
                }
            }
        }

        plan.srcRect = PinFoldRectI{srcX, srcY, cropW, cropH};
        plan.centeredFit = false;
        return plan;
    }
};

}  // namespace tools3000::capture
