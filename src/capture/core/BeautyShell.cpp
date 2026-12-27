// ─────────────────────────────────────────────────────────────────────────────
// BeautyShell.cpp — 截图美化外壳导出引擎实现 (画布衬底 / macOS 窗口 / 极简边影 / 撕裂边缘)
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/BeautyShell.h"
#include "capture/core/MarkupEngine.h"

#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <cmath>
#include <vector>

namespace tools3000::capture {
namespace {

void drawFilledRoundedRect(cv::Mat& mask, const cv::Rect& rect, int radius, uint8_t val = 255) {
    if (rect.width <= 0 || rect.height <= 0) return;
    const int r = std::clamp(radius, 0, std::min(rect.width / 2, rect.height / 2));
    if (r <= 0) {
        cv::rectangle(mask, rect, cv::Scalar(val), cv::FILLED);
        return;
    }

    cv::rectangle(mask, cv::Rect(rect.x + r, rect.y, rect.width - 2 * r, rect.height),
                  cv::Scalar(val), cv::FILLED);
    cv::rectangle(mask, cv::Rect(rect.x, rect.y + r, r, rect.height - 2 * r),
                  cv::Scalar(val), cv::FILLED);
    cv::rectangle(mask, cv::Rect(rect.x + rect.width - r, rect.y + r, r, rect.height - 2 * r),
                  cv::Scalar(val), cv::FILLED);

    cv::circle(mask, cv::Point(rect.x + r, rect.y + r), r, cv::Scalar(val), cv::FILLED, cv::LINE_AA);
    cv::circle(mask, cv::Point(rect.x + rect.width - r - 1, rect.y + r), r, cv::Scalar(val), cv::FILLED, cv::LINE_AA);
    cv::circle(mask, cv::Point(rect.x + r, rect.y + rect.height - r - 1), r, cv::Scalar(val), cv::FILLED, cv::LINE_AA);
    cv::circle(mask, cv::Point(rect.x + rect.width - r - 1, rect.y + rect.height - r - 1), r, cv::Scalar(val), cv::FILLED, cv::LINE_AA);
}

inline cv::Vec3f toBgrVec(BeautyRgbColor c) noexcept {
    return cv::Vec3f(static_cast<float>(c.b), static_cast<float>(c.g), static_cast<float>(c.r));
}

float roundedRectSdf(float px, float py, float width, float height, float radius) noexcept {
    const float r = std::clamp(radius, 0.0f, std::min(width, height) * 0.5f);
    const float hx = width * 0.5f - r;
    const float hy = height * 0.5f - r;
    const float qx = std::abs(px - width * 0.5f) - hx;
    const float qy = std::abs(py - height * 0.5f) - hy;
    const float dx = std::max(qx, 0.0f);
    const float dy = std::max(qy, 0.0f);
    return std::hypot(dx, dy) + std::min(std::max(qx, qy), 0.0f) - r;
}

/// 采样截图顶边 6px 均值 BGR 与亮暗判定，驱动 macOS 自动顶栏自适应
bool sampleTopEdgeColorAndDark(const cv::Mat& bgr, cv::Vec3f& outEdgeBgr) noexcept {
    outEdgeBgr = cv::Vec3f(246.0f, 244.0f, 242.0f);
    if (bgr.empty() || bgr.cols <= 0 || bgr.rows <= 0) return false;
    const int sampleRows = std::min(6, bgr.rows);
    const int stepX = std::max(1, bgr.cols / 64);
    double sumB = 0.0, sumG = 0.0, sumR = 0.0;
    size_t count = 0;
    for (int y = 0; y < sampleRows; ++y) {
        const cv::Vec3b* row = bgr.ptr<cv::Vec3b>(y);
        for (int x = 0; x < bgr.cols; x += stepX) {
            sumB += row[x][0];
            sumG += row[x][1];
            sumR += row[x][2];
            ++count;
        }
    }
    if (count == 0) return false;
    const float inv = 1.0f / static_cast<float>(count);
    outEdgeBgr = cv::Vec3f(static_cast<float>(sumB) * inv,
                           static_cast<float>(sumG) * inv,
                           static_cast<float>(sumR) * inv);
    const float luma = 0.114f * outEdgeBgr[0] + 0.587f * outEdgeBgr[1] + 0.299f * outEdgeBgr[2];
    return luma < 132.0f;
}

/// 在原图上方合成 28px 原生质感 macOS 窗口标题栏（自动采样色温融合 + 抗锯齿红黄绿交通灯）
cv::Mat composeMacOsWindowContent(const cv::Mat& inputBgr, BeautyMacTheme theme, bool& outIsDarkBar) {
    const int w = inputBgr.cols;
    const int barH = kBeautyMacTitleBarHeight;
    cv::Vec3f edgeBgr{};
    const bool sampledDark = sampleTopEdgeColorAndDark(inputBgr, edgeBgr);
    outIsDarkBar = (theme == BeautyMacTheme::Dark) || (theme == BeautyMacTheme::Auto && sampledDark);

    cv::Vec3f topBgr = outIsDarkBar ? cv::Vec3f(55.0f, 50.0f, 47.0f) : cv::Vec3f(248.0f, 246.0f, 245.0f);
    cv::Vec3f botBgr = outIsDarkBar ? cv::Vec3f(43.0f, 39.0f, 36.0f) : cv::Vec3f(238.0f, 235.0f, 233.0f);
    if (theme == BeautyMacTheme::Auto) {
        constexpr float kEdgeTintWeight = 0.15f;
        topBgr = topBgr * (1.0f - kEdgeTintWeight) + edgeBgr * kEdgeTintWeight;
        botBgr = botBgr * (1.0f - kEdgeTintWeight) + edgeBgr * kEdgeTintWeight;
    }

    cv::Mat composed(inputBgr.rows + barH, w, CV_8UC3);
    const float denom = static_cast<float>(std::max(1, barH - 1));
    for (int y = 0; y < barH; ++y) {
        const float t = static_cast<float>(y) / denom;
        const cv::Vec3f col = topBgr * (1.0f - t) + botBgr * t;
        const cv::Vec3b px(
            static_cast<uint8_t>(std::clamp(col[0], 0.0f, 255.0f)),
            static_cast<uint8_t>(std::clamp(col[1], 0.0f, 255.0f)),
            static_cast<uint8_t>(std::clamp(col[2], 0.0f, 255.0f)));
        cv::Vec3b* row = composed.ptr<cv::Vec3b>(y);
        std::fill(row, row + w, px);
    }

    // 标题栏底部 1px 细腻分隔微线
    if (barH >= 2) {
        cv::Vec3b* divRow = composed.ptr<cv::Vec3b>(barH - 1);
        const cv::Vec3f divCol = outIsDarkBar ? cv::Vec3f(255.0f, 255.0f, 255.0f) : cv::Vec3f(0.0f, 0.0f, 0.0f);
        const float divAlpha = outIsDarkBar ? 0.08f : 0.09f;
        for (int x = 0; x < w; ++x) {
            divRow[x][0] = static_cast<uint8_t>(std::clamp(divRow[x][0] * (1.0f - divAlpha) + divCol[0] * divAlpha, 0.0f, 255.0f));
            divRow[x][1] = static_cast<uint8_t>(std::clamp(divRow[x][1] * (1.0f - divAlpha) + divCol[1] * divAlpha, 0.0f, 255.0f));
            divRow[x][2] = static_cast<uint8_t>(std::clamp(divRow[x][2] * (1.0f - divAlpha) + divCol[2] * divAlpha, 0.0f, 255.0f));
        }
    }

    // 红 / 黄 / 绿 macOS 亚像素抗锯齿交通灯
    if (w >= 44) {
        const float cy = static_cast<float>(barH) * 0.5f;
        const bool compactDots = (w < 76);
        const float dotR = compactDots ? 4.2f : 5.6f;
        const float startX = compactDots ? 11.0f : 16.0f;
        const float gapX = compactDots ? 13.0f : 19.0f;
        struct TrafficDot {
            cv::Vec3f fillBgr;
            cv::Vec3f strokeBgr;
        };
        const std::array<TrafficDot, 3> dots = {{
            {cv::Vec3f(86.0f, 95.0f, 255.0f), cv::Vec3f(62.0f, 68.0f, 224.0f)},   // #FF5F56
            {cv::Vec3f(46.0f, 189.0f, 255.0f), cv::Vec3f(35.0f, 161.0f, 222.0f)}, // #FFBD2E
            {cv::Vec3f(63.0f, 201.0f, 39.0f), cv::Vec3f(41.0f, 171.0f, 26.0f)},   // #27C93F
        }};

        for (size_t i = 0; i < dots.size(); ++i) {
            const float cx = startX + gapX * static_cast<float>(i);
            if (cx + dotR + 2.0f > static_cast<float>(w)) continue;
            const int x0 = std::max(0, static_cast<int>(std::floor(cx - dotR - 2.0f)));
            const int x1 = std::min(w - 1, static_cast<int>(std::ceil(cx + dotR + 2.0f)));
            const int y0 = std::max(0, static_cast<int>(std::floor(cy - dotR - 2.0f)));
            const int y1 = std::min(barH - 1, static_cast<int>(std::ceil(cy + dotR + 2.0f)));
            for (int y = y0; y <= y1; ++y) {
                cv::Vec3b* row = composed.ptr<cv::Vec3b>(y);
                for (int x = x0; x <= x1; ++x) {
                    const float dist = std::hypot((x + 0.5f) - cx, (y + 0.5f) - cy);
                    const float cov = std::clamp(dotR + 0.5f - dist, 0.0f, 1.0f);
                    if (cov <= 0.0f) continue;
                    const float borderMix = std::clamp((dist - (dotR - 1.15f)) / 1.15f, 0.0f, 1.0f);
                    const cv::Vec3f dotCol = dots[i].fillBgr * (1.0f - borderMix) + dots[i].strokeBgr * borderMix;
                    const float invCov = 1.0f - cov;
                    row[x][0] = static_cast<uint8_t>(std::clamp(dotCol[0] * cov + row[x][0] * invCov, 0.0f, 255.0f));
                    row[x][1] = static_cast<uint8_t>(std::clamp(dotCol[1] * cov + row[x][1] * invCov, 0.0f, 255.0f));
                    row[x][2] = static_cast<uint8_t>(std::clamp(dotCol[2] * cov + row[x][2] * invCov, 0.0f, 255.0f));
                }
            }
        }
    }

    inputBgr.copyTo(composed(cv::Rect(0, barH, w, inputBgr.rows)));
    return composed;
}

/// 模式 B：macOS 独立窗口渲染管线（零彩色大画布，透明悬浮柔和双层投影 + 统一圆角 + 1px 微晶边）
cv::Mat renderMacOsWindowShell(const cv::Mat& inputBgr, const BeautyShellOptions& options) {
    bool isDarkBar = false;
    cv::Mat windowContent = composeMacOsWindowContent(inputBgr, options.macTheme, isDarkBar);

    int marginX = 0, marginTop = 0, marginBottom = 0;
    resolveMacOsShadowMargins(windowContent.cols, windowContent.rows, marginX, marginTop, marginBottom);

    const int outW = windowContent.cols + marginX * 2;
    const int outH = windowContent.rows + marginTop + marginBottom;
    cv::Mat canvas(outH, outW, CV_8UC4, cv::Scalar(0, 0, 0, 0));

    const float wF = static_cast<float>(windowContent.cols);
    const float hF = static_cast<float>(windowContent.rows);
    const float rF = std::clamp(options.cornerRadius, 0.0f, std::min(wF, hF) * 0.5f);

    // 1. 透明通道双层柔和悬浮投影 (Ambient 弥散阴影 + Key 贴底接触阴影)
    if (options.shadowRadius > 0.0f && options.shadowOpacity > 0.0f) {
        int maxK = std::min(outW, outH);
        if (maxK % 2 == 0) --maxK;
        if (maxK >= 3) {
            const int shadowR = static_cast<int>(std::round(rF));
            auto addTransparentShadow = [&](float radiusPx, int offsetY, float alphaScale) {
                if (radiusPx <= 0.5f) return;
                cv::Rect sRect(marginX, marginTop + offsetY, windowContent.cols, windowContent.rows);
                sRect &= cv::Rect(0, 0, outW, outH);
                if (sRect.width <= 0 || sRect.height <= 0) return;

                cv::Mat mask(outH, outW, CV_8UC1, cv::Scalar(0));
                drawFilledRoundedRect(mask, sRect, shadowR, 255);
                int ksize = static_cast<int>(std::round(radiusPx * 2.2f)) | 1;
                ksize = std::max(3, std::min(ksize, std::min(95, maxK)));
                try {
                    cv::GaussianBlur(mask, mask, cv::Size(ksize, ksize), radiusPx * 0.56);
                } catch (...) {
                    return;
                }

                const float layerOpacity = std::clamp(options.shadowOpacity * alphaScale, 0.0f, 1.0f);
                for (int y = 0; y < outH; ++y) {
                    const uint8_t* mRow = mask.ptr<uint8_t>(y);
                    cv::Vec4b* cRow = canvas.ptr<cv::Vec4b>(y);
                    for (int x = 0; x < outW; ++x) {
                        if (mRow[x] == 0) continue;
                        const float srcA = (mRow[x] / 255.0f) * layerOpacity;
                        const float dstA = cRow[x][3] / 255.0f;
                        const float outA = srcA + dstA * (1.0f - srcA);
                        // 深海冷灰调阴影 (BGR: 18, 12, 8)
                        cRow[x][0] = 18;
                        cRow[x][1] = 12;
                        cRow[x][2] = 8;
                        cRow[x][3] = static_cast<uint8_t>(std::clamp(outA * 255.0f, 0.0f, 255.0f));
                    }
                }
            };

            addTransparentShadow(std::min(static_cast<float>(marginX) * 0.85f, 18.0f),
                                 std::min(marginBottom / 2, 10), 0.62f);
            addTransparentShadow(std::min(static_cast<float>(marginX) * 0.35f, 7.0f),
                                 std::min(marginBottom / 5, 3), 0.48f);
        }
    }

    // 2. 亚像素 SDF 窗口圆角合成 + 1px 外沿柔和暗环 + 1px 内沿微晶高光环
    const float specPeak = isDarkBar ? 0.22f : 0.42f;
    for (int y = 0; y < windowContent.rows; ++y) {
        const cv::Vec3b* sRow = windowContent.ptr<cv::Vec3b>(y);
        cv::Vec4b* dRow = canvas.ptr<cv::Vec4b>(marginTop + y);
        const float py = y + 0.5f;
        for (int x = 0; x < windowContent.cols; ++x) {
            const float px = x + 0.5f;
            const float dist = roundedRectSdf(px, py, wF, hF, rF);
            cv::Vec4b& dst = dRow[marginX + x];
            if (dist <= -1.6f) {
                dst = cv::Vec4b(sRow[x][0], sRow[x][1], sRow[x][2], 255);
            } else if (dist < 1.2f) {
                const float cov = std::clamp(0.5f - dist, 0.0f, 1.0f);
                cv::Vec3f fgCol(sRow[x][0], sRow[x][1], sRow[x][2]);

                // 内沿 1px 微晶玻璃高光倒角
                if (dist > -1.6f && dist < -0.1f) {
                    const float ringFactor = std::max(0.0f, 1.0f - std::abs(dist + 0.8f) * 1.35f);
                    const float topLight = std::clamp(1.0f - (py / std::max(1.0f, hF)) * 0.55f, 0.45f, 1.0f);
                    const float specAlpha = ringFactor * specPeak * topLight;
                    fgCol = fgCol * (1.0f - specAlpha) + cv::Vec3f(255.0f, 255.0f, 255.0f) * specAlpha;
                }
                // 外沿极细 1px 暗部接触环（提升在浅色页面上的清晰边界感）
                if (dist > -0.35f && dist < 0.85f) {
                    const float rimAlpha = std::max(0.0f, 1.0f - std::abs(dist - 0.25f) * 1.65f) * 0.22f;
                    const float dstA = dst[3] / 255.0f;
                    const float outA = rimAlpha + dstA * (1.0f - rimAlpha);
                    if (outA > 1e-4f) {
                        const cv::Vec3f rimCol(24.0f, 20.0f, 16.0f);
                        const cv::Vec3f prevCol(dst[0], dst[1], dst[2]);
                        const cv::Vec3f merged = (rimCol * rimAlpha + prevCol * dstA * (1.0f - rimAlpha)) / outA;
                        dst[0] = static_cast<uint8_t>(std::clamp(merged[0], 0.0f, 255.0f));
                        dst[1] = static_cast<uint8_t>(std::clamp(merged[1], 0.0f, 255.0f));
                        dst[2] = static_cast<uint8_t>(std::clamp(merged[2], 0.0f, 255.0f));
                        dst[3] = static_cast<uint8_t>(std::clamp(outA * 255.0f, 0.0f, 255.0f));
                    }
                }

                if (cov > 0.0f) {
                    const float dstA = dst[3] / 255.0f;
                    const float outA = cov + dstA * (1.0f - cov);
                    if (outA > 1e-4f) {
                        const cv::Vec3f bgCol(dst[0], dst[1], dst[2]);
                        const cv::Vec3f blended = (fgCol * cov + bgCol * dstA * (1.0f - cov)) / outA;
                        dst[0] = static_cast<uint8_t>(std::clamp(blended[0], 0.0f, 255.0f));
                        dst[1] = static_cast<uint8_t>(std::clamp(blended[1], 0.0f, 255.0f));
                        dst[2] = static_cast<uint8_t>(std::clamp(blended[2], 0.0f, 255.0f));
                        dst[3] = static_cast<uint8_t>(std::clamp(outA * 255.0f, 0.0f, 255.0f));
                    }
                }
            }
        }
    }

    return canvas;
}

/// 采样截图四边外圈亮度（驱动极简边影模式浅色/深色自适应防粘连描边）
float samplePerimeterLuma(const cv::Mat& bgr) noexcept {
    if (bgr.empty() || bgr.cols <= 0 || bgr.rows <= 0) return 240.0f;
    const int bandY = std::min(4, bgr.rows);
    const int bandX = std::min(4, bgr.cols);
    const int stepX = std::max(1, bgr.cols / 64);
    const int stepY = std::max(1, bgr.rows / 64);
    double sumLuma = 0.0;
    size_t count = 0;

    auto accumPixel = [&](const cv::Vec3b& px) noexcept {
        sumLuma += 0.114 * px[0] + 0.587 * px[1] + 0.299 * px[2];
        ++count;
    };

    for (int y = 0; y < bandY; ++y) {
        const cv::Vec3b* topRow = bgr.ptr<cv::Vec3b>(y);
        const cv::Vec3b* botRow = bgr.ptr<cv::Vec3b>(bgr.rows - 1 - y);
        for (int x = 0; x < bgr.cols; x += stepX) {
            accumPixel(topRow[x]);
            accumPixel(botRow[x]);
        }
    }
    for (int y = bandY; y < bgr.rows - bandY; y += stepY) {
        const cv::Vec3b* row = bgr.ptr<cv::Vec3b>(y);
        for (int dx = 0; dx < bandX; ++dx) {
            accumPixel(row[dx]);
            accumPixel(row[bgr.cols - 1 - dx]);
        }
    }
    if (count == 0) return 240.0f;
    return static_cast<float>(sumLuma / static_cast<double>(count));
}

/// 将单通道轮廓掩膜平移下坠并高斯模糊后，按源覆盖混合合成到透明 BGRA 画布
void blendMaskDropShadow(cv::Mat& canvasBgra,
                         const cv::Mat& shapeMask,
                         float radiusPx,
                         int offsetY,
                         float opacity,
                         cv::Vec3b shadowBgr) {
    if (canvasBgra.empty() || shapeMask.empty() || radiusPx <= 0.5f || opacity <= 0.001f) {
        return;
    }
    const int outW = canvasBgra.cols;
    const int outH = canvasBgra.rows;
    int maxK = std::min(outW, outH);
    if (maxK % 2 == 0) --maxK;
    if (maxK < 3) return;

    cv::Mat shifted(outH, outW, CV_8UC1, cv::Scalar(0));
    if (offsetY == 0) {
        shapeMask.copyTo(shifted);
    } else if (offsetY > 0 && offsetY < outH) {
        shapeMask(cv::Rect(0, 0, outW, outH - offsetY))
            .copyTo(shifted(cv::Rect(0, offsetY, outW, outH - offsetY)));
    } else if (offsetY < 0 && -offsetY < outH) {
        shapeMask(cv::Rect(0, -offsetY, outW, outH + offsetY))
            .copyTo(shifted(cv::Rect(0, 0, outW, outH + offsetY)));
    } else {
        return;
    }

    int ksize = static_cast<int>(std::round(radiusPx * 2.2f)) | 1;
    ksize = std::max(3, std::min(ksize, std::min(95, maxK)));
    try {
        cv::GaussianBlur(shifted, shifted, cv::Size(ksize, ksize), radiusPx * 0.56);
    } catch (...) {
        return;
    }

    const float clampedOpacity = std::clamp(opacity, 0.0f, 1.0f);
    for (int y = 0; y < outH; ++y) {
        const uint8_t* mRow = shifted.ptr<uint8_t>(y);
        cv::Vec4b* cRow = canvasBgra.ptr<cv::Vec4b>(y);
        for (int x = 0; x < outW; ++x) {
            if (mRow[x] == 0) continue;
            const float srcA = (mRow[x] / 255.0f) * clampedOpacity;
            const float dstA = cRow[x][3] / 255.0f;
            const float outA = srcA + dstA * (1.0f - srcA);
            if (outA <= 1e-4f) continue;
            const cv::Vec3f prevCol(cRow[x][0], cRow[x][1], cRow[x][2]);
            const cv::Vec3f sCol(shadowBgr[0], shadowBgr[1], shadowBgr[2]);
            const cv::Vec3f merged = (sCol * srcA + prevCol * dstA * (1.0f - srcA)) / outA;
            cRow[x][0] = static_cast<uint8_t>(std::clamp(merged[0], 0.0f, 255.0f));
            cRow[x][1] = static_cast<uint8_t>(std::clamp(merged[1], 0.0f, 255.0f));
            cRow[x][2] = static_cast<uint8_t>(std::clamp(merged[2], 0.0f, 255.0f));
            cRow[x][3] = static_cast<uint8_t>(std::clamp(outA * 255.0f, 0.0f, 255.0f));
        }
    }
}

/// 标准 Porter-Duff Source-Over 将带透明度的前景色叠合到非预乘 BGRA 目标像素上
inline void compositeOverBgra(cv::Vec4b& dst, const cv::Vec3f& srcBgr, float srcAlpha) noexcept {
    const float a = std::clamp(srcAlpha, 0.0f, 1.0f);
    if (a <= 1e-4f) return;
    if (a >= 0.9999f) {
        dst[0] = static_cast<uint8_t>(std::clamp(srcBgr[0], 0.0f, 255.0f));
        dst[1] = static_cast<uint8_t>(std::clamp(srcBgr[1], 0.0f, 255.0f));
        dst[2] = static_cast<uint8_t>(std::clamp(srcBgr[2], 0.0f, 255.0f));
        dst[3] = 255;
        return;
    }
    const float dstA = dst[3] / 255.0f;
    const float outA = a + dstA * (1.0f - a);
    if (outA <= 1e-4f) return;
    const cv::Vec3f bg(dst[0], dst[1], dst[2]);
    const cv::Vec3f blended = (srcBgr * a + bg * dstA * (1.0f - a)) / outA;
    dst[0] = static_cast<uint8_t>(std::clamp(blended[0], 0.0f, 255.0f));
    dst[1] = static_cast<uint8_t>(std::clamp(blended[1], 0.0f, 255.0f));
    dst[2] = static_cast<uint8_t>(std::clamp(blended[2], 0.0f, 255.0f));
    dst[3] = static_cast<uint8_t>(std::clamp(outA * 255.0f, 0.0f, 255.0f));
}

/// 模式 C：极简白底防粘连渲染管线（零大画布、零假标题栏，1px 中性冷灰发丝描边 + 克制双层透明悬浮投影）
cv::Mat renderMinimalFrameShell(const cv::Mat& inputBgr, const BeautyShellOptions& options) {
    const int w = inputBgr.cols;
    const int h = inputBgr.rows;
    int marginX = 0, marginTop = 0, marginBottom = 0;
    resolveMinimalFrameMargins(w, h, options.minimalFrameShowShadow, marginX, marginTop, marginBottom);

    const int outW = w + marginX * 2;
    const int outH = h + marginTop + marginBottom;
    cv::Mat canvas(outH, outW, CV_8UC4, cv::Scalar(0, 0, 0, 0));

    const float wF = static_cast<float>(w);
    const float hF = static_cast<float>(h);
    const float rF = std::clamp(options.cornerRadius, 0.0f, std::min(wF, hF) * 0.5f);

    // 1. 柔和克制双层透明悬浮投影 (Ambient 柔雾散射 + Key 贴底接触影)
    if (options.minimalFrameShowShadow && options.shadowRadius > 0.0f && options.shadowOpacity > 0.0f) {
        cv::Mat shapeMask(outH, outW, CV_8UC1, cv::Scalar(0));
        drawFilledRoundedRect(shapeMask, cv::Rect(marginX, marginTop, w, h),
                              static_cast<int>(std::round(rF)), 255);
        const cv::Vec3b shadowBgr(26, 17, 11); // 冷灰微蓝基底阴影，贴白纸通透不发黄
        const float baseOp = std::clamp(options.shadowOpacity, 0.0f, 1.0f);
        blendMaskDropShadow(
            canvas, shapeMask,
            std::min(static_cast<float>(marginX) * 0.78f, 13.0f),
            std::min(marginBottom / 2, 7),
            baseOp * 0.36f, shadowBgr);
        blendMaskDropShadow(
            canvas, shapeMask,
            std::min(static_cast<float>(marginX) * 0.30f, 4.5f),
            std::min(marginBottom / 6, 2),
            baseOp * 0.28f, shadowBgr);
    }

    // 2. 亚像素 SDF 圆角裁切 + 自动采样四边亮度的 1px 冷灰发丝防粘连描边
    const float edgeLuma = samplePerimeterLuma(inputBgr);
    const bool isLightContent = (edgeLuma >= 145.0f);
    // 浅色/纯白底内容：1px 中性冷灰 rgba(15, 23, 42, 0.17) 清晰防融白
    // 深色内容：外沿细暗环 rgba(15, 23, 42, 0.24) + 1px 微亮内倒角
    const cv::Vec3f outerRimBgr(42.0f, 23.0f, 15.0f);
    const float outerRimPeak = isLightContent ? 0.18f : 0.24f;
    const float innerSpecPeak = isLightContent ? 0.0f : 0.22f;

    const int scanMinY = std::max(-marginTop, -2);
    const int scanMaxY = std::min(h + marginBottom, h + 2);
    const int scanMinX = std::max(-marginX, -2);
    const int scanMaxX = std::min(w + marginX, w + 2);

    for (int y = scanMinY; y < scanMaxY; ++y) {
        cv::Vec4b* dRow = canvas.ptr<cv::Vec4b>(marginTop + y);
        const int srcY = std::clamp(y, 0, h - 1);
        const cv::Vec3b* sRow = inputBgr.ptr<cv::Vec3b>(srcY);
        const float py = static_cast<float>(y) + 0.5f;

        for (int x = scanMinX; x < scanMaxX; ++x) {
            const float px = static_cast<float>(x) + 0.5f;
            const float dist = roundedRectSdf(px, py, wF, hF, rF);
            cv::Vec4b& dst = dRow[marginX + x];

            if (dist <= -1.6f && x >= 0 && x < w && y >= 0 && y < h) {
                dst = cv::Vec4b(sRow[x][0], sRow[x][1], sRow[x][2], 255);
                continue;
            }
            if (dist >= 1.35f) {
                continue;
            }

            // 外沿 1px 亚像素抗锯齿发丝冷灰边框（中心在 dist = +0.45px，零侵入原图内容且四边连续）
            if (options.minimalFrameBorder && dist > -0.35f && dist < 1.25f) {
                const float rimFactor = std::max(0.0f, 1.0f - std::abs(dist - 0.45f) * 1.25f);
                const float rimAlpha = rimFactor * outerRimPeak;
                if (rimAlpha > 1e-4f) {
                    compositeOverBgra(dst, outerRimBgr, rimAlpha);
                }
            }

            const float cov = std::clamp(0.5f - dist, 0.0f, 1.0f);
            if (cov > 0.0f) {
                const int srcX = std::clamp(x, 0, w - 1);
                cv::Vec3f fgCol(sRow[srcX][0], sRow[srcX][1], sRow[srcX][2]);
                if (options.minimalFrameBorder && innerSpecPeak > 0.0f && dist > -1.55f && dist < -0.1f) {
                    const float ringFactor = std::max(0.0f, 1.0f - std::abs(dist + 0.8f) * 1.35f);
                    const float topLight = std::clamp(1.0f - (py / std::max(1.0f, hF)) * 0.50f, 0.50f, 1.0f);
                    const float specAlpha = ringFactor * innerSpecPeak * topLight;
                    fgCol = fgCol * (1.0f - specAlpha) + cv::Vec3f(255.0f, 255.0f, 255.0f) * specAlpha;
                }
                compositeOverBgra(dst, fgCol, cov);
            }
        }
    }

    return canvas;
}

/// 模式 D：FastStone 现代撕裂边缘渲染管线（确定性有机多频谐波纸张撕口 + 欧氏梯度亚像素抗锯齿 + 随齿投影 + 1px 切口描边）
cv::Mat renderTornEdgeShell(const cv::Mat& inputBgr, const BeautyShellOptions& options) {
    const int w = inputBgr.cols;
    const int h = inputBgr.rows;
    const BeautyTornGeometrySpec spec = resolveTornEdgeSpec(w, h, options.tornEdgesMask);

    const int outW = w + spec.marginLeft + spec.marginRight;
    const int outH = h + spec.marginTop + spec.marginBottom;
    cv::Mat canvas(outH, outW, CV_8UC4, cv::Scalar(0, 0, 0, 0));

    const float wF = static_cast<float>(w);
    const float hF = static_cast<float>(h);
    const bool tornT = (spec.mask & kBeautyTornTop) != 0;
    const bool tornB = (spec.mask & kBeautyTornBottom) != 0;
    const bool tornL = (spec.mask & kBeautyTornLeft) != 0;
    const bool tornR = (spec.mask & kBeautyTornRight) != 0;

    // 1. 预计算四条边的确定性撕裂深度与欧氏法向缩放因子（保证斜齿边抗锯齿等宽平滑）
    const int padSpanX = w + 4; // 映射 x ∈ [-2, w+1] -> idx = x + 2
    const int padSpanY = h + 4; // 映射 y ∈ [-2, h+1] -> idx = y + 2
    std::vector<float> topCut(padSpanX, 0.0f), botCut(padSpanX, 0.0f);
    std::vector<float> topInvNorm(padSpanX, 1.0f), botInvNorm(padSpanX, 1.0f);
    std::vector<float> leftCut(padSpanY, 0.0f), rightCut(padSpanY, 0.0f);
    std::vector<float> leftInvNorm(padSpanY, 1.0f), rightInvNorm(padSpanY, 1.0f);

    if (tornT) {
        for (int i = 0; i < padSpanX; ++i) {
            const float px = static_cast<float>(i - 2) + 0.5f;
            topCut[i] = evaluateBeautyTornDepth(px, wF, spec.amplitude, spec.pitch, 101u);
        }
        for (int i = 0; i < padSpanX; ++i) {
            const float dL = topCut[std::max(0, i - 1)];
            const float dR = topCut[std::min(padSpanX - 1, i + 1)];
            topInvNorm[i] = 1.0f / std::hypot(1.0f, (dR - dL) * 0.5f);
        }
    }
    if (tornB) {
        for (int i = 0; i < padSpanX; ++i) {
            const float px = static_cast<float>(i - 2) + 0.5f;
            botCut[i] = evaluateBeautyTornDepth(px, wF, spec.amplitude, spec.pitch, 202u);
        }
        for (int i = 0; i < padSpanX; ++i) {
            const float dL = botCut[std::max(0, i - 1)];
            const float dR = botCut[std::min(padSpanX - 1, i + 1)];
            botInvNorm[i] = 1.0f / std::hypot(1.0f, (dR - dL) * 0.5f);
        }
    }
    if (tornL) {
        for (int i = 0; i < padSpanY; ++i) {
            const float py = static_cast<float>(i - 2) + 0.5f;
            leftCut[i] = evaluateBeautyTornDepth(py, hF, spec.amplitude, spec.pitch, 303u);
        }
        for (int i = 0; i < padSpanY; ++i) {
            const float dU = leftCut[std::max(0, i - 1)];
            const float dD = leftCut[std::min(padSpanY - 1, i + 1)];
            leftInvNorm[i] = 1.0f / std::hypot(1.0f, (dD - dU) * 0.5f);
        }
    }
    if (tornR) {
        for (int i = 0; i < padSpanY; ++i) {
            const float py = static_cast<float>(i - 2) + 0.5f;
            rightCut[i] = evaluateBeautyTornDepth(py, hF, spec.amplitude, spec.pitch, 404u);
        }
        for (int i = 0; i < padSpanY; ++i) {
            const float dU = rightCut[std::max(0, i - 1)];
            const float dD = rightCut[std::min(padSpanY - 1, i + 1)];
            rightInvNorm[i] = 1.0f / std::hypot(1.0f, (dD - dU) * 0.5f);
        }
    }

    // 未开启撕裂的相邻直边角落保留柔和圆角（兼顾直边精致感与撕裂口自然断茬）
    const float straightCornerR = std::clamp(options.cornerRadius, 0.0f, std::min(wF, hF) * 0.35f);
    const bool roundLT = (!tornT && !tornL && straightCornerR > 0.5f);
    const bool roundRT = (!tornT && !tornR && straightCornerR > 0.5f);
    const bool roundLB = (!tornB && !tornL && straightCornerR > 0.5f);
    const bool roundRB = (!tornB && !tornR && straightCornerR > 0.5f);

    // 2. 一次性构建欧氏有符号距离图与真实撕裂齿廓掩膜
    const int scanMinY = std::max(-spec.marginTop, -2);
    const int scanMaxY = std::min(h + spec.marginBottom, h + 2);
    const int scanMinX = std::max(-spec.marginLeft, -2);
    const int scanMaxX = std::min(w + spec.marginRight, w + 2);
    const int gridW = std::max(1, scanMaxX - scanMinX);
    const int gridH = std::max(1, scanMaxY - scanMinY);

    std::vector<float> distGrid(static_cast<size_t>(gridW) * static_cast<size_t>(gridH), 10.0f);
    std::vector<uint8_t> tornEdgeFlag(static_cast<size_t>(gridW) * static_cast<size_t>(gridH), 0u);
    cv::Mat shapeMask(outH, outW, CV_8UC1, cv::Scalar(0));

    for (int y = scanMinY; y < scanMaxY; ++y) {
        const float py = static_cast<float>(y) + 0.5f;
        const int yIdx = std::clamp(y + 2, 0, padSpanY - 1);
        const float lCut = leftCut[yIdx];
        const float lInv = leftInvNorm[yIdx];
        const float rCut = rightCut[yIdx];
        const float rInv = rightInvNorm[yIdx];
        uint8_t* mRow = shapeMask.ptr<uint8_t>(spec.marginTop + y);
        const size_t rowBase = static_cast<size_t>(y - scanMinY) * static_cast<size_t>(gridW);

        for (int x = scanMinX; x < scanMaxX; ++x) {
            const float px = static_cast<float>(x) + 0.5f;
            const int xIdx = std::clamp(x + 2, 0, padSpanX - 1);

            const float dTop = (topCut[xIdx] - py) * topInvNorm[xIdx];
            const float dBot = (py - (hF - botCut[xIdx])) * botInvNorm[xIdx];
            const float dLeft = (lCut - px) * lInv;
            const float dRight = (px - (wF - rCut)) * rInv;

            float d = dTop;
            bool nearTorn = tornT;
            if (dBot > d) { d = dBot; nearTorn = tornB; }
            if (dLeft > d) { d = dLeft; nearTorn = tornL; }
            if (dRight > d) { d = dRight; nearTorn = tornR; }

            // 未撕裂直角的圆角裁切
            if (roundLT && px < straightCornerR && py < straightCornerR) {
                const float cd = std::hypot(straightCornerR - px, straightCornerR - py) - straightCornerR;
                if (cd > d) { d = cd; nearTorn = false; }
            }
            if (roundRT && px > wF - straightCornerR && py < straightCornerR) {
                const float cd = std::hypot(px - (wF - straightCornerR), straightCornerR - py) - straightCornerR;
                if (cd > d) { d = cd; nearTorn = false; }
            }
            if (roundLB && px < straightCornerR && py > hF - straightCornerR) {
                const float cd = std::hypot(straightCornerR - px, py - (hF - straightCornerR)) - straightCornerR;
                if (cd > d) { d = cd; nearTorn = false; }
            }
            if (roundRB && px > wF - straightCornerR && py > hF - straightCornerR) {
                const float cd = std::hypot(px - (wF - straightCornerR), py - (hF - straightCornerR)) - straightCornerR;
                if (cd > d) { d = cd; nearTorn = false; }
            }

            const size_t cell = rowBase + static_cast<size_t>(x - scanMinX);
            distGrid[cell] = d;
            tornEdgeFlag[cell] = nearTorn ? 1u : 0u;
            const float cov = std::clamp(0.5f - d, 0.0f, 1.0f);
            if (cov > 0.0f) {
                mRow[spec.marginLeft + x] = static_cast<uint8_t>(std::lround(cov * 255.0f));
            }
        }
    }

    // 3. 沿撕裂轮廓自身生成柔和双层真实纸张投影（每个齿尖下方都带有自然下坠影）
    if (options.shadowRadius > 0.0f && options.shadowOpacity > 0.0f) {
        const cv::Vec3b shadowBgr(24, 16, 11);
        const float baseOp = std::clamp(options.shadowOpacity, 0.0f, 1.0f);
        blendMaskDropShadow(
            canvas, shapeMask,
            std::min(static_cast<float>(spec.marginLeft) * 0.78f, 12.0f),
            std::min(spec.marginBottom / 2, 7),
            baseOp * 0.46f, shadowBgr);
        blendMaskDropShadow(
            canvas, shapeMask,
            std::min(static_cast<float>(spec.marginLeft) * 0.30f, 4.5f),
            std::min(spec.marginBottom / 5, 2),
            baseOp * 0.34f, shadowBgr);
    }

    // 4. 亚像素裁切合成 + 纸张撕裂切口 1px 外暗边与切口纤维微光
    const cv::Vec3f cutRimBgr(42.0f, 23.0f, 15.0f); // rgba(15, 23, 42, ...)
    for (int y = scanMinY; y < scanMaxY; ++y) {
        cv::Vec4b* dRow = canvas.ptr<cv::Vec4b>(spec.marginTop + y);
        const int srcY = std::clamp(y, 0, h - 1);
        const cv::Vec3b* sRow = inputBgr.ptr<cv::Vec3b>(srcY);
        const size_t rowBase = static_cast<size_t>(y - scanMinY) * static_cast<size_t>(gridW);

        for (int x = scanMinX; x < scanMaxX; ++x) {
            const size_t cell = rowBase + static_cast<size_t>(x - scanMinX);
            const float dist = distGrid[cell];
            cv::Vec4b& dst = dRow[spec.marginLeft + x];

            if (dist <= -1.6f && x >= 0 && x < w && y >= 0 && y < h) {
                dst = cv::Vec4b(sRow[x][0], sRow[x][1], sRow[x][2], 255);
                continue;
            }
            if (dist >= 1.35f) {
                continue;
            }

            const bool isTornSide = (tornEdgeFlag[cell] != 0u);
            // 1px 细腻外轮廓暗边（撕裂切口略深强化纸张轮廓，直边柔顺衔接）
            if (dist > -0.35f && dist < 1.25f) {
                const float rimPeak = isTornSide ? 0.20f : 0.16f;
                const float rimFactor = std::max(0.0f, 1.0f - std::abs(dist - 0.45f) * 1.25f);
                const float rimAlpha = rimFactor * rimPeak;
                if (rimAlpha > 1e-4f) {
                    compositeOverBgra(dst, cutRimBgr, rimAlpha);
                }
            }

            const float cov = std::clamp(0.5f - dist, 0.0f, 1.0f);
            if (cov > 0.0f) {
                const int srcX = std::clamp(x, 0, w - 1);
                cv::Vec3f fgCol(sRow[srcX][0], sRow[srcX][1], sRow[srcX][2]);
                // 撕裂切口内沿纸张纤维截面微光，提升在深/浅底上的精装纸张立体感
                if (isTornSide && dist > -1.45f && dist < -0.05f) {
                    const float fiberFactor = std::max(0.0f, 1.0f - std::abs(dist + 0.72f) * 1.45f);
                    const float fiberAlpha = fiberFactor * 0.34f;
                    fgCol = fgCol * (1.0f - fiberAlpha) + cv::Vec3f(250.0f, 252.0f, 255.0f) * fiberAlpha;
                }
                compositeOverBgra(dst, fgCol, cov);
            }
        }
    }

    return canvas;
}

/// 模式 A：画布衬底渲染管线（低饱和柔和渐变 + 智能/细线/手动留白 + 同心圆角 + 克制双层阴影，绝无假标题栏）
cv::Mat renderCanvasBeautyShell(const cv::Mat& inputBgr, const BeautyShellOptions& options) {
    const int pad = resolveEffectiveBeautyPadding(options.padding, inputBgr.cols, inputBgr.rows);
    const int outW = inputBgr.cols + pad * 2;
    const int outH = inputBgr.rows + pad * 2;
    if (outW <= 0 || outH <= 0) {
        cv::Mat outBgra;
        cv::cvtColor(inputBgr, outBgra, cv::COLOR_BGR2BGRA);
        return outBgra;
    }

    // 1. 渲染低饱和三色柔和渐变底板 + 轻盈左上角环境漫射光 (Mesh Bloom)
    cv::Mat canvas(outH, outW, CV_8UC3);
    const auto pal = resolveBeautyPaletteRgb(options.bgType);
    const cv::Vec3f c1 = toBgrVec(pal.c1);
    const cv::Vec3f c2 = toBgrVec(pal.c2);
    const cv::Vec3f c3 = toBgrVec(pal.c3);
    const float invOutW = 1.0f / static_cast<float>(std::max(1, outW));
    const float invOutH = 1.0f / static_cast<float>(std::max(1, outH));

    for (int y = 0; y < outH; ++y) {
        cv::Vec3b* row = canvas.ptr<cv::Vec3b>(y);
        const float fy = y * invOutH;
        for (int x = 0; x < outW; ++x) {
            const float fx = x * invOutW;
            const float t = std::clamp(fx * 0.58f + fy * 0.42f, 0.0f, 1.0f);
            cv::Vec3f baseColor;
            if (t < 0.5f) {
                const float localT = t * 2.0f;
                baseColor = c1 * (1.0f - localT) + c2 * localT;
            } else {
                const float localT = (t - 0.5f) * 2.0f;
                baseColor = c2 * (1.0f - localT) + c3 * localT;
            }
            const float distSq = (fx - 0.18f) * (fx - 0.18f) + (fy - 0.15f) * (fy - 0.15f);
            const float bloom = std::max(0.0f, 1.0f - distSq * 2.2f) * pal.bloomStrength;
            row[x] = cv::Vec3b(
                static_cast<uint8_t>(std::clamp(baseColor[0] + bloom, 0.0f, 255.0f)),
                static_cast<uint8_t>(std::clamp(baseColor[1] + bloom, 0.0f, 255.0f)),
                static_cast<uint8_t>(std::clamp(baseColor[2] + bloom, 0.0f, 255.0f)));
        }
    }

    const float wF = static_cast<float>(inputBgr.cols);
    const float hF = static_cast<float>(inputBgr.rows);
    const float rF = resolveEffectiveInnerCornerRadius(options.cornerRadius, pad, inputBgr.cols, inputBgr.rows);
    const bool isThinLineMode = (pad >= 1 && pad <= kBeautyThinLinePaddingMax);

    // 2. 双层高斯弥散投影：
    //    - 细线留白模式 (1 <= pad <= 8px)：禁用大扩散黑阴影避免糊脏 4px/6px 彩色细线，仅在 3 阶段贴边保留柔和微接触环
    //    - 常规留白模式 (pad > 8px)：按有效留白动态收敛双层高斯弥散投影
    if (!isThinLineMode && pad > 0 && options.shadowRadius > 0.0f && options.shadowOpacity > 0.0f) {
        int maxK = std::min(outW, outH);
        if (maxK % 2 == 0) --maxK;
        if (maxK >= 3) {
            const int shadowR = static_cast<int>(std::round(rF));
            const float padScale = std::clamp(static_cast<float>(pad) / 36.0f, 0.42f, 1.0f);

            auto renderShadowLayer = [&](float radiusMult, float offsetMult, float alphaMult) {
                const float effectiveRadius = options.shadowRadius * padScale * radiusMult;
                if (effectiveRadius <= 0.5f) return;
                const int sOffsetY = std::clamp(
                    static_cast<int>(std::round(options.shadowOffsetY * padScale * offsetMult)),
                    -pad, pad);
                cv::Rect shadowRect(pad, pad + sOffsetY, inputBgr.cols, inputBgr.rows);
                shadowRect &= cv::Rect(0, 0, outW, outH);
                if (shadowRect.width <= 0 || shadowRect.height <= 0) return;

                cv::Mat shadowMask(outH, outW, CV_8UC1, cv::Scalar(0));
                drawFilledRoundedRect(shadowMask, shadowRect, shadowR, 255);

                int ksize = static_cast<int>(std::round(effectiveRadius * 2.2f)) | 1;
                ksize = std::max(3, std::min(ksize, std::min(121, maxK)));
                try {
                    cv::GaussianBlur(shadowMask, shadowMask, cv::Size(ksize, ksize), effectiveRadius * 0.58);
                } catch (...) {
                    return;
                }

                const float shadowAlpha = std::clamp(options.shadowOpacity * alphaMult, 0.0f, 1.0f);
                for (int y = 0; y < outH; ++y) {
                    const uint8_t* sRow = shadowMask.ptr<uint8_t>(y);
                    cv::Vec3b* cRow = canvas.ptr<cv::Vec3b>(y);
                    for (int x = 0; x < outW; ++x) {
                        if (sRow[x] > 0) {
                            const float a = (sRow[x] / 255.0f) * shadowAlpha;
                            const float invA = 1.0f - a;
                            cRow[x][0] = static_cast<uint8_t>(cRow[x][0] * invA);
                            cRow[x][1] = static_cast<uint8_t>(cRow[x][1] * invA);
                            cRow[x][2] = static_cast<uint8_t>(cRow[x][2] * invA);
                        }
                    }
                }
            };

            // Layer 1: Ambient 空气感弥散阴影
            renderShadowLayer(1.38f, 1.10f, 0.56f);
            // Layer 2: Key 边缘紧致接触阴影
            renderShadowLayer(0.40f, 0.35f, 0.44f);
        }
    }

    // 3. 亚像素级 SDF 圆角裁切与 1px 克制微晶玻璃内描边（细线模式外沿贴边叠加极轻 1px 柔和接触微线）
    if (isThinLineMode) {
        const int scanMinY = std::max(-pad, -1);
        const int scanMaxY = std::min(inputBgr.rows + pad, inputBgr.rows + 1);
        const int scanMinX = std::max(-pad, -1);
        const int scanMaxX = std::min(inputBgr.cols + pad, inputBgr.cols + 1);
        for (int y = scanMinY; y < scanMaxY; ++y) {
            cv::Vec3b* dRow = canvas.ptr<cv::Vec3b>(pad + y);
            const int srcY = std::clamp(y, 0, inputBgr.rows - 1);
            const cv::Vec3b* sRow = inputBgr.ptr<cv::Vec3b>(srcY);
            const float py = static_cast<float>(y) + 0.5f;
            for (int x = scanMinX; x < scanMaxX; ++x) {
                const float px = static_cast<float>(x) + 0.5f;
                const float dist = roundedRectSdf(px, py, wF, hF, rF);
                cv::Vec3b& dst = dRow[pad + x];
                if (dist <= -1.6f && x >= 0 && x < inputBgr.cols && y >= 0 && y < inputBgr.rows) {
                    dst = sRow[x];
                } else if (dist < 1.2f) {
                    // 细线模式下仅在紧贴内图外侧 1px 处叠 0.11 极微接触暗边，绝不染黑 4px/6px 彩色细线主体
                    if (dist > 0.0f && dist < 1.15f) {
                        const float rimA = std::max(0.0f, 1.0f - std::abs(dist - 0.45f) * 1.4f) * 0.11f;
                        const float invRim = 1.0f - rimA;
                        dst[0] = static_cast<uint8_t>(dst[0] * invRim);
                        dst[1] = static_cast<uint8_t>(dst[1] * invRim);
                        dst[2] = static_cast<uint8_t>(dst[2] * invRim);
                    }
                    const float cov = std::clamp(0.5f - dist, 0.0f, 1.0f);
                    if (cov > 0.0f) {
                        const int srcX = std::clamp(x, 0, inputBgr.cols - 1);
                        cv::Vec3f srcCol(sRow[srcX][0], sRow[srcX][1], sRow[srcX][2]);
                        if (dist > -1.5f && dist < -0.1f) {
                            const float ringFactor = std::max(0.0f, 1.0f - std::abs(dist + 0.8f) * 1.4f);
                            const float topLight = std::clamp(1.0f - (py / std::max(1.0f, hF)) * 0.55f, 0.45f, 1.0f);
                            const float specAlpha = ringFactor * 0.24f * topLight;
                            srcCol = srcCol * (1.0f - specAlpha) + cv::Vec3f(255.0f, 255.0f, 255.0f) * specAlpha;
                        }
                        const float invCov = 1.0f - cov;
                        dst[0] = static_cast<uint8_t>(std::clamp(srcCol[0] * cov + dst[0] * invCov, 0.0f, 255.0f));
                        dst[1] = static_cast<uint8_t>(std::clamp(srcCol[1] * cov + dst[1] * invCov, 0.0f, 255.0f));
                        dst[2] = static_cast<uint8_t>(std::clamp(srcCol[2] * cov + dst[2] * invCov, 0.0f, 255.0f));
                    }
                }
            }
        }
    } else {
        cv::Rect targetRoi(pad, pad, inputBgr.cols, inputBgr.rows);
        cv::Mat canvasRoi = canvas(targetRoi);
        for (int y = 0; y < inputBgr.rows; ++y) {
            const cv::Vec3b* sRow = inputBgr.ptr<cv::Vec3b>(y);
            cv::Vec3b* dRow = canvasRoi.ptr<cv::Vec3b>(y);
            const float py = y + 0.5f;
            for (int x = 0; x < inputBgr.cols; ++x) {
                const float px = x + 0.5f;
                const float dist = roundedRectSdf(px, py, wF, hF, rF);
                if (dist <= -1.6f) {
                    dRow[x] = sRow[x];
                } else if (dist < 0.8f) {
                    const float cov = std::clamp(0.5f - dist, 0.0f, 1.0f);
                    cv::Vec3f srcCol(sRow[x][0], sRow[x][1], sRow[x][2]);

                    if (pad > 0 && dist > -1.5f && dist < -0.1f) {
                        const float ringFactor = std::max(0.0f, 1.0f - std::abs(dist + 0.8f) * 1.4f);
                        const float topLight = std::clamp(1.0f - (py / std::max(1.0f, hF)) * 0.60f, 0.40f, 1.0f);
                        const float specAlpha = ringFactor * 0.30f * topLight;
                        srcCol = srcCol * (1.0f - specAlpha) + cv::Vec3f(255.0f, 255.0f, 255.0f) * specAlpha;
                    }

                    const float invCov = 1.0f - cov;
                    dRow[x][0] = static_cast<uint8_t>(std::clamp(srcCol[0] * cov + dRow[x][0] * invCov, 0.0f, 255.0f));
                    dRow[x][1] = static_cast<uint8_t>(std::clamp(srcCol[1] * cov + dRow[x][1] * invCov, 0.0f, 255.0f));
                    dRow[x][2] = static_cast<uint8_t>(std::clamp(srcCol[2] * cov + dRow[x][2] * invCov, 0.0f, 255.0f));
                }
            }
        }
    }

    cv::Mat outBgra;
    cv::cvtColor(canvas, outBgra, cv::COLOR_BGR2BGRA);
    const float outerCornerR = resolveOuterShellCornerRadius(options.cornerRadius, pad);
    if (outerCornerR > 0.5f) {
        outBgra = applyRoundedCorners(outBgra, outerCornerR);
    }
    return outBgra;
}

} // namespace

cv::Mat applyBeautyShell(const cv::Mat& src, const BeautyShellOptions& options) {
    if (src.empty() || !options.enabled) {
        return src;
    }

    cv::Mat inputBgr;
    if (src.channels() == 4) {
        cv::cvtColor(src, inputBgr, cv::COLOR_BGRA2BGR);
    } else if (src.channels() == 3) {
        inputBgr = src;
    } else {
        return src;
    }

    switch (options.style) {
        case BeautyShellStyle::MacOsWindow:
            return renderMacOsWindowShell(inputBgr, options);
        case BeautyShellStyle::MinimalFrame:
            return renderMinimalFrameShell(inputBgr, options);
        case BeautyShellStyle::TornEdge:
            return renderTornEdgeShell(inputBgr, options);
        case BeautyShellStyle::Canvas:
        default:
            return renderCanvasBeautyShell(inputBgr, options);
    }
}

} // namespace tools3000::capture
