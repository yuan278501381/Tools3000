#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CinemaZoomInputPolicy.h — CinemaZoom (#494) 双轨输入对齐与虚拟光标几何纯逻辑策略
//
// 架构职责 (纯逻辑零 Win32 副作用，支持离线确定性单元测试):
//   1. Track 1 (OS 原生 MagSetInputTransform): 计算放大源/目标屏幕矩形，支持多屏负坐标；
//   2. Track 2 (零 UIAccess 同步虚拟光标):
//      - 双轨切换决策状态机 (NativeInputTransform vs VirtualCursorOverlay)；
//      - 虚拟光标 D2D 绘制矩形与热点 0.0px 精确对齐数学计算 (经 DWM ((x-ox)*Z) 还原 1:1 物理尺寸)；
//      - 电影放大伴随光环反向倍率缩放算法，防止 4x 放大下光环过度膨胀；
//      - 黑白双底 2-Pass 光标像素 alpha 与 XOR 反色 (如 I-Beam / Crosshair) 高对比提取算法。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_CINEMAZOOMINPUTPOLICY_H
#define TOOLS3000_UI_CINEMAZOOMINPUTPOLICY_H

#include <windows.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

namespace tools3000::ui {

enum class CinemaZoomInputTrack : uint8_t {
    None = 0,
    NativeInputTransform = 1,   // Track 1: OS 原生 MagSetInputTransform (需 UIAccess)
    VirtualCursorOverlay = 2,   // Track 2: 隐藏错位硬件光标 + DWM 同步虚拟光标
};

struct InputTrackDecision {
    CinemaZoomInputTrack track = CinemaZoomInputTrack::None;
    bool shouldTryNativeInputTransform = false;
    bool shouldHideSystemCursor = false;
};

struct InputTransformRects {
    RECT srcRect{};
    RECT destRect{};
    bool valid = false;
};

struct VirtualCursorDrawRect {
    float left = 0.0f;
    float top = 0.0f;
    float right = 0.0f;
    float bottom = 0.0f;
    float hotspotLocalX = 0.0f;
    float hotspotLocalY = 0.0f;

    float width() const noexcept { return right - left; }
    float height() const noexcept { return bottom - top; }
};

struct CursorPixelExtractionResult {
    bool hasVisiblePixels = false;
    size_t xorPixelCount = 0;
    size_t opaqueOrAlphaPixelCount = 0;
};

class CinemaZoomInputPolicy {
public:
    static constexpr float kActiveZoomThreshold = 1.01f;

    /// 双轨输入对齐决策：优先 Track 1 (MagSetInputTransform)，若不可用/拒绝则无缝切入 Track 2 (虚拟光标)
    static InputTrackDecision resolveInputTrackPolicy(
        bool zoomEngaged,
        bool hasNativeInputTransformApi,
        bool nativeInputTransformDenied,
        bool nativeInputTransformSucceeded,
        bool hasShowSystemCursorApi) noexcept {
        if (!zoomEngaged) {
            return InputTrackDecision{CinemaZoomInputTrack::None, false, false};
        }

        if (hasNativeInputTransformApi && !nativeInputTransformDenied) {
            if (nativeInputTransformSucceeded) {
                return InputTrackDecision{CinemaZoomInputTrack::NativeInputTransform, true, false};
            }
            return InputTrackDecision{
                hasShowSystemCursorApi ? CinemaZoomInputTrack::VirtualCursorOverlay : CinemaZoomInputTrack::None,
                true,
                hasShowSystemCursorApi
            };
        }

        if (hasShowSystemCursorApi) {
            return InputTrackDecision{CinemaZoomInputTrack::VirtualCursorOverlay, false, true};
        }
        return InputTrackDecision{CinemaZoomInputTrack::None, false, false};
    }

    /// Track 1: 计算 MagSetInputTransform 所需的放大源矩形 (srcRect) 与主屏目标矩形 (destRect)
    static InputTransformRects computeInputTransformRects(
        int originX, int originY, float zoom, int primaryW, int primaryH) noexcept {
        InputTransformRects out{};
        if (!std::isfinite(zoom) || zoom <= kActiveZoomThreshold || primaryW <= 0 || primaryH <= 0) {
            return out;
        }

        const double safeZoom = static_cast<double>(zoom);
        const int viewW = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(primaryW) / safeZoom)));
        const int viewH = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(primaryH) / safeZoom)));

        out.srcRect = RECT{originX, originY, originX + viewW, originY + viewH};
        out.destRect = RECT{0, 0, primaryW, primaryH};
        out.valid = (out.srcRect.right > out.srcRect.left) &&
                    (out.srcRect.bottom > out.srcRect.top) &&
                    (out.destRect.right > out.destRect.left) &&
                    (out.destRect.bottom > out.destRect.top);
        return out;
    }

    /// Track 2: 计算虚拟光标在 SpotlightOverlay 局部视口中的精确绘制矩形
    /// 数学不变式：
    ///   - 热点落在桌面绝对坐标 (cursorPos.x, cursorPos.y)，经 DWM 变换 ((x - ox) * Z) 后与真实点击位置 0.0px 对齐；
    ///   - 局部绘制尺寸为 iconW / Z，经 DWM 放大 Z 倍后在物理屏幕还原为 1:1 原生系统光标尺寸。
    static VirtualCursorDrawRect computeVirtualCursorDrawRect(
        POINT cursorPos,
        POINT boundsOrigin,
        float hotspotX,
        float hotspotY,
        float iconW,
        float iconH,
        float zoom) noexcept {
        const float safeZoom = (std::isfinite(zoom) && zoom > 1.0f) ? zoom : 1.0f;
        const float safeW = (std::isfinite(iconW) && iconW > 1.0f) ? iconW : 1.0f;
        const float safeH = (std::isfinite(iconH) && iconH > 1.0f) ? iconH : 1.0f;
        const float clampedHotX = std::clamp(std::isfinite(hotspotX) ? hotspotX : 0.0f, 0.0f, safeW);
        const float clampedHotY = std::clamp(std::isfinite(hotspotY) ? hotspotY : 0.0f, 0.0f, safeH);

        const float localHotX = static_cast<float>(cursorPos.x - boundsOrigin.x);
        const float localHotY = static_cast<float>(cursorPos.y - boundsOrigin.y);
        const float scaledHotX = clampedHotX / safeZoom;
        const float scaledHotY = clampedHotY / safeZoom;
        const float scaledW = safeW / safeZoom;
        const float scaledH = safeH / safeZoom;

        VirtualCursorDrawRect rect{};
        rect.hotspotLocalX = localHotX;
        rect.hotspotLocalY = localHotY;
        rect.left = localHotX - scaledHotX;
        rect.top = localHotY - scaledHotY;
        rect.right = rect.left + scaledW;
        rect.bottom = rect.top + scaledH;
        return rect;
    }

    /// 电影放大伴随光环的倍率反向缩放系数：避免 2x~4x 下光环膨胀为粗重巨环
    static float computeZoomCompensatedRingScale(float zoom) noexcept {
        if (!std::isfinite(zoom) || zoom <= 1.0f) {
            return 1.0f;
        }
        return std::clamp(1.0f / std::pow(zoom, 0.80f), 0.25f, 1.0f);
    }

    /// 黑白双底 2-Pass 光标像素提取纯算法：
    ///   - onBlack: 在纯黑底 (0,0,0) 上通过 DrawIconEx 渲染得到的 BGRA 字节序列 (width * height * 4)
    ///   - onWhite: 在纯白底 (255,255,255) 上通过 DrawIconEx 渲染得到的 BGRA 字节序列 (width * height * 4)
    ///   - outPremultipliedBgra: 输出供 Direct2D (DXGI_FORMAT_B8G8R8A8_UNORM + PREMULTIPLIED) 使用的像素
    ///
    /// 数学覆盖全类型 Windows 光标：
    ///   1. 透明像素: onBlack=(0,0,0), onWhite=(255,255,255) -> alpha=0
    ///   2. 32-bit 带半透明抗锯齿/阴影光标: W - B = 255*(1-a) -> alpha=255-(W-B), premul RGB=B
    ///   3. 经典单色不透明黑/白像素: W == B -> alpha=255, premul RGB=B
    ///   4. 经典 XOR 反色光标 (如 IDC_IBEAM / IDC_CROSS): onBlack 变亮、onWhite 变暗 (B > W)
    ///      -> 转为高对比深邃炭黑主体 (A=255) + 8 邻域柔和纯白高对比描边 (A=235)，深浅背景全清晰！
    static CursorPixelExtractionResult extractPremultipliedCursorPixelsFromBlackWhite(
        const uint8_t* onBlack,
        const uint8_t* onWhite,
        int width,
        int height,
        std::vector<uint8_t>& outPremultipliedBgra) {
        CursorPixelExtractionResult result{};
        if (!onBlack || !onWhite || width <= 0 || height <= 0) {
            outPremultipliedBgra.clear();
            return result;
        }

        const size_t pixelCount = static_cast<size_t>(width) * static_cast<size_t>(height);
        outPremultipliedBgra.assign(pixelCount * 4u, 0u);
        std::vector<uint8_t> xorMask(pixelCount, 0u);

        for (size_t i = 0; i < pixelCount; ++i) {
            const size_t off = i * 4u;
            const int bB = static_cast<int>(onBlack[off + 0]);
            const int bG = static_cast<int>(onBlack[off + 1]);
            const int bR = static_cast<int>(onBlack[off + 2]);

            const int wB = static_cast<int>(onWhite[off + 0]);
            const int wG = static_cast<int>(onWhite[off + 1]);
            const int wR = static_cast<int>(onWhite[off + 2]);

            // XOR 反色检测指纹：黑底比白底更亮（正常 alpha 混合绝不可能发生 B > W）
            const int invDeltaB = bB - wB;
            const int invDeltaG = bG - wG;
            const int invDeltaR = bR - wR;
            const int maxInvDelta = (std::max)({invDeltaB, invDeltaG, invDeltaR});
            if (maxInvDelta > 16) {
                xorMask[i] = 1u;
                // 高对比深邃炭黑色笔芯（浅色文档/网页白底锐利如刀）
                outPremultipliedBgra[off + 0] = 22u;   // B
                outPremultipliedBgra[off + 1] = 18u;   // G
                outPremultipliedBgra[off + 2] = 18u;   // R
                outPremultipliedBgra[off + 3] = 255u;  // A
                ++result.xorPixelCount;
                result.hasVisiblePixels = true;
                continue;
            }

            const int diffB = std::clamp(wB - bB, 0, 255);
            const int diffG = std::clamp(wG - bG, 0, 255);
            const int diffR = std::clamp(wR - bR, 0, 255);

            const int aB = 255 - diffB;
            const int aG = 255 - diffG;
            const int aR = 255 - diffR;
            int alpha = (aB + aG + aR + 1) / 3;

            // 预乘不变量约束：alpha >= max(premulB, premulG, premulR)，防止 D2D 溢出杂色
            const int maxColor = (std::max)({bB, bG, bR});
            if (alpha < maxColor) {
                alpha = maxColor;
            }
            alpha = std::clamp(alpha, 0, 255);

            if (alpha == 0) {
                continue;
            }

            outPremultipliedBgra[off + 0] = static_cast<uint8_t>((std::min)(bB, alpha));
            outPremultipliedBgra[off + 1] = static_cast<uint8_t>((std::min)(bG, alpha));
            outPremultipliedBgra[off + 2] = static_cast<uint8_t>((std::min)(bR, alpha));
            outPremultipliedBgra[off + 3] = static_cast<uint8_t>(alpha);
            ++result.opaqueOrAlphaPixelCount;
            result.hasVisiblePixels = true;
        }

        // 第二遍轮廓加晕：为 XOR 反色像素的 8 邻域透明背景注入高对比纯白描边，保障纯黑终端/IDE 下同样清晰
        if (result.xorPixelCount > 0) {
            constexpr uint8_t kHaloAlpha = 235u;
            for (int y = 0; y < height; ++y) {
                for (int x = 0; x < width; ++x) {
                    const size_t idx = static_cast<size_t>(y) * static_cast<size_t>(width) + static_cast<size_t>(x);
                    if (xorMask[idx] != 0u || outPremultipliedBgra[idx * 4u + 3u] > 16u) {
                        continue;
                    }
                    bool nearXor = false;
                    for (int dy = -1; dy <= 1 && !nearXor; ++dy) {
                        const int ny = y + dy;
                        if (ny < 0 || ny >= height) continue;
                        for (int dx = -1; dx <= 1; ++dx) {
                            const int nx = x + dx;
                            if (nx < 0 || nx >= width) continue;
                            if (xorMask[static_cast<size_t>(ny) * static_cast<size_t>(width) + static_cast<size_t>(nx)] != 0u) {
                                nearXor = true;
                                break;
                            }
                        }
                    }
                    if (nearXor) {
                        const size_t off = idx * 4u;
                        outPremultipliedBgra[off + 0] = kHaloAlpha;
                        outPremultipliedBgra[off + 1] = kHaloAlpha;
                        outPremultipliedBgra[off + 2] = kHaloAlpha;
                        outPremultipliedBgra[off + 3] = kHaloAlpha;
                    }
                }
            }
        }

        return result;
    }
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_CINEMAZOOMINPUTPOLICY_H
