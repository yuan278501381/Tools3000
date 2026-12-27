#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinFoldThumbnailPolicy.h — 贴图折叠缩略图几何、模式与取景纯策略 (SSOT)
//
// 演进轨迹:
//   - Issue #368: 将纯文字胶囊升级为紧凑圆角截图方砖（56x56 DIP + 1.45x 局部一角）；
//   - Issue #471: 新增内容感知智能完整缩略（"smart" 默认）与完整原图（"full"）模式，
//     自适应非正方卡片尺寸（长边 80 DIP，短边 >= 46 DIP，宽高比平滑钳制在 [0.62, 1.65]），
//     保留 100% 兼容的 "corner"（56x56 DIP Snipaste 风格局部一角），并定义悬停轻预览常数。
//   - 本头保持零 OpenCV / 零 D2D 依赖，供运行期与纯几何单元测试共享单一事实源。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#include "capture/pin/PinZoomPolicy.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <string_view>

namespace tools3000::capture {

/// 折叠贴图缩略方式偏好（单一事实源：C++ / Rust settings_model / 16 语种词典对齐）
enum class PinFoldThumbnailMode : uint8_t {
    Smart = 0,   ///< 智能完整缩略（推荐）：常规图完整零裁切，大留白自动收紧，极端长/宽图显著性定位
    Full = 1,    ///< 完整原图（零裁切）
    Corner = 2,  ///< 局部一角（Snipaste 风格 56x56 DIP）
};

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
    bool containFit = false;
};

struct PinFoldThumbnailPolicy {
    // Corner 模式（Issue #368 兼容基准）
    static constexpr float kThumbLogicalSideDip = 56.0f;
    static constexpr float kCornerSampleFactor = 1.45f;

    // Smart / Full 自适应比例卡片基准（Issue #471）
    static constexpr float kSmartThumbLongSideDip = 80.0f;
    static constexpr float kSmartThumbMinShortSideDip = 46.0f;
    static constexpr float kSmartAspectMin = 0.62f;
    static constexpr float kSmartAspectMax = 1.65f;

    // Smart 显著性取景阈值与护栏
    static constexpr float kExtremeAspectRatioThreshold = 2.2f;
    static constexpr float kExtremeBandAspectFactor = 1.45f;
    static constexpr float kUniformMarginForegroundAreaRatio = 0.52f;
    static constexpr float kUniformMarginMinForegroundAreaRatio = 0.004f;
    static constexpr float kTightenBreathingMarginRatio = 0.15f;
    static constexpr int kSaliencyAnalysisMaxDimPx = 96;

    // 视觉圆角、轻量缩略缓存与悬停轻预览常数
    static constexpr float kThumbCornerRadiusDip = 10.0f;
    static constexpr int kPreviewCacheMaxPx = 160;
    static constexpr uint32_t kHoverPeekDelayMs = 350u;
    static constexpr float kHoverPeekMaxLongSideDip = 280.0f;
    static constexpr int kHoverPeekCacheMaxPx = 320;

    static constexpr PinFoldThumbnailMode parseMode(std::string_view value) noexcept {
        if (value == "full") return PinFoldThumbnailMode::Full;
        if (value == "corner") return PinFoldThumbnailMode::Corner;
        return PinFoldThumbnailMode::Smart;
    }

    static constexpr const char* modeToString(PinFoldThumbnailMode mode) noexcept {
        switch (mode) {
            case PinFoldThumbnailMode::Full: return "full";
            case PinFoldThumbnailMode::Corner: return "corner";
            case PinFoldThumbnailMode::Smart:
            default: return "smart";
        }
    }

    /// Corner 模式固定 56x56 DIP 方砖尺寸（保留 1 参重载，100% 向后兼容 #368 契约）
    static SIZE computeThumbWindowSize(float dpiScale) noexcept {
        const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
        const int side = (std::max)(36, static_cast<int>(std::lround(kThumbLogicalSideDip * safeScale)));
        return SIZE{side, side};
    }

    /// 模式感知折叠窗口物理像素尺寸：
    /// - Corner 模式：严格保持 56x56 DIP 正方砖；
    /// - Smart / Full 模式：保留原图宽高比并平滑钳制于 [0.62, 1.65]，长边 80 DIP、短边不小于 46 DIP。
    static SIZE computeThumbWindowSize(
        float dpiScale,
        int imgW,
        int imgH,
        PinFoldThumbnailMode mode) noexcept {
        if (mode == PinFoldThumbnailMode::Corner || imgW <= 0 || imgH <= 0) {
            return computeThumbWindowSize(dpiScale);
        }
        const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
        const float rawAspect = static_cast<float>(imgW) / static_cast<float>(imgH);
        const float clampedAspect = std::clamp(rawAspect, kSmartAspectMin, kSmartAspectMax);
        float wDip = kSmartThumbLongSideDip;
        float hDip = kSmartThumbLongSideDip;
        if (clampedAspect >= 1.0f) {
            wDip = kSmartThumbLongSideDip;
            hDip = (std::max)(kSmartThumbMinShortSideDip, kSmartThumbLongSideDip / clampedAspect);
        } else {
            hDip = kSmartThumbLongSideDip;
            wDip = (std::max)(kSmartThumbMinShortSideDip, kSmartThumbLongSideDip * clampedAspect);
        }
        const int wPx = (std::max)(36, static_cast<int>(std::lround(wDip * safeScale)));
        const int hPx = (std::max)(36, static_cast<int>(std::lround(hDip * safeScale)));
        return SIZE{wPx, hPx};
    }

    static int computeThumbCornerRadiusPx(float dpiScale) noexcept {
        const float safeScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
        return (std::max)(4, static_cast<int>(std::lround(kThumbCornerRadiusDip * safeScale)));
    }

    /// 计算缩略块收起时的屏幕左上角锚点（与缩放共享同一 PinZoomAnchorMode 偏好 SSOT）：
    /// - Cursor（默认）：优先使用触发点/实时屏幕光标相对客户区坐标；若落在展开贴图矩形内则以光标为中心原地收起，
    ///   并钳制在原展开矩形与当前显示器工作区内（保证缩成缩略图后鼠标仍停在缩略图上，无需移鼠即可拖动或双击展开）；
    ///   若未提供光标或光标落在贴图矩形外，则优雅退化为以贴图几何中心收起；
    /// - Center：始终以展开贴图几何中心收起并钳制在工作区内；
    /// - TopLeft：始终保持展开贴图左上角 (unfoldedRect.left, unfoldedRect.top) 收起并钳制在工作区内。
    static POINT computeFoldWindowOrigin(
        const RECT& unfoldedRect,
        SIZE foldSize,
        const POINT* triggerClientPt,
        const RECT& workArea,
        PinZoomAnchorMode mode = PinZoomAnchorMode::Cursor) noexcept {
        const int unfoldedW = (std::max)(0, static_cast<int>(unfoldedRect.right - unfoldedRect.left));
        const int unfoldedH = (std::max)(0, static_cast<int>(unfoldedRect.bottom - unfoldedRect.top));
        int posX = unfoldedRect.left;
        int posY = unfoldedRect.top;

        auto centerInUnfolded = [&]() noexcept {
            const int centerX = static_cast<int>(unfoldedRect.left) + unfoldedW / 2;
            const int centerY = static_cast<int>(unfoldedRect.top) + unfoldedH / 2;
            posX = centerX - foldSize.cx / 2;
            posY = centerY - foldSize.cy / 2;
            if (unfoldedW >= foldSize.cx) {
                posX = std::clamp(posX, static_cast<int>(unfoldedRect.left),
                                  static_cast<int>(unfoldedRect.right - foldSize.cx));
            }
            if (unfoldedH >= foldSize.cy) {
                posY = std::clamp(posY, static_cast<int>(unfoldedRect.top),
                                  static_cast<int>(unfoldedRect.bottom - foldSize.cy));
            }
        };

        switch (mode) {
            case PinZoomAnchorMode::TopLeft:
                posX = unfoldedRect.left;
                posY = unfoldedRect.top;
                break;
            case PinZoomAnchorMode::Center:
                centerInUnfolded();
                break;
            case PinZoomAnchorMode::Cursor:
            default: {
                const bool cursorInside =
                    (triggerClientPt != nullptr) &&
                    (triggerClientPt->x >= 0) && (triggerClientPt->x <= unfoldedW) &&
                    (triggerClientPt->y >= 0) && (triggerClientPt->y <= unfoldedH);
                if (cursorInside) {
                    const int clickScreenX = unfoldedRect.left + triggerClientPt->x;
                    const int clickScreenY = unfoldedRect.top + triggerClientPt->y;
                    posX = clickScreenX - foldSize.cx / 2;
                    posY = clickScreenY - foldSize.cy / 2;
                    if (unfoldedW >= foldSize.cx) {
                        posX = std::clamp(posX, static_cast<int>(unfoldedRect.left),
                                          static_cast<int>(unfoldedRect.right - foldSize.cx));
                    } else {
                        posX = static_cast<int>(unfoldedRect.left) + unfoldedW / 2 - foldSize.cx / 2;
                    }
                    if (unfoldedH >= foldSize.cy) {
                        posY = std::clamp(posY, static_cast<int>(unfoldedRect.top),
                                          static_cast<int>(unfoldedRect.bottom - foldSize.cy));
                    } else {
                        posY = static_cast<int>(unfoldedRect.top) + unfoldedH / 2 - foldSize.cy / 2;
                    }
                } else {
                    centerInUnfolded();
                }
                break;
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

    /// 计算折叠态展开为完整贴图时的目标屏幕矩形（纯几何策略 SSOT）：
    /// - 若 !foldedMoved 且 savedUnfoldedRect 有效（宽高 > 0）：100% 恢复到 savedUnfoldedRect.left / top（零漂移），
    ///   并按 targetWorkArea 全四边（left/top/right/bottom）安全夹紧；
    /// - 若 foldedMoved（用户拖拽或方向键微调过折叠缩略图）或原展开矩形无效：
    ///   以当前缩略图几何中心为锚点就地展开，并对 targetWorkArea 全四边安全夹紧（完美兼容多屏负坐标与超屏大图）。
    static RECT computeUnfoldWindowRect(
        const RECT& currentFoldRect,
        const RECT& savedUnfoldedRect,
        bool foldedMoved,
        SIZE targetSize,
        const RECT& targetWorkArea) noexcept {
        const int targetW = (std::max)(1, static_cast<int>(targetSize.cx));
        const int targetH = (std::max)(1, static_cast<int>(targetSize.cy));

        const bool hasSavedUnfolded =
            (savedUnfoldedRect.right > savedUnfoldedRect.left) &&
            (savedUnfoldedRect.bottom > savedUnfoldedRect.top);

        int posX = 0;
        int posY = 0;
        if (!foldedMoved && hasSavedUnfolded) {
            posX = static_cast<int>(savedUnfoldedRect.left);
            posY = static_cast<int>(savedUnfoldedRect.top);
        } else {
            const int foldW = (std::max)(0, static_cast<int>(currentFoldRect.right - currentFoldRect.left));
            const int foldH = (std::max)(0, static_cast<int>(currentFoldRect.bottom - currentFoldRect.top));
            const int centerX = static_cast<int>(currentFoldRect.left) + foldW / 2;
            const int centerY = static_cast<int>(currentFoldRect.top) + foldH / 2;
            posX = centerX - targetW / 2;
            posY = centerY - targetH / 2;
        }

        const int workW = static_cast<int>(targetWorkArea.right - targetWorkArea.left);
        const int workH = static_cast<int>(targetWorkArea.bottom - targetWorkArea.top);
        if (workW > 0 && workH > 0) {
            if (workW >= targetW) {
                posX = std::clamp(posX,
                                  static_cast<int>(targetWorkArea.left),
                                  static_cast<int>(targetWorkArea.right) - targetW);
            } else {
                posX = static_cast<int>(targetWorkArea.left);
            }
            if (workH >= targetH) {
                posY = std::clamp(posY,
                                  static_cast<int>(targetWorkArea.top),
                                  static_cast<int>(targetWorkArea.bottom) - targetH);
            } else {
                posY = static_cast<int>(targetWorkArea.top);
            }
        }
        return RECT{posX, posY, posX + targetW, posY + targetH};
    }

    /// Corner 模式纯几何策略：从源图像中裁切“截图一角”矩形（零 OpenCV/D2D 依赖，100% 兼容 #368）。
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
