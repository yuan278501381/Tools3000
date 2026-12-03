// ─────────────────────────────────────────────────────────────────────────────
// BeautyShell.cpp — 截图美化外壳导出引擎实现 (严格二选一: 画布衬底 vs macOS 窗口)
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/BeautyShell.h"
#include "capture/MarkupEngine.h"

#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <cmath>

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

/// 模式 A：画布衬底渲染管线（低饱和柔和渐变 + 智能/预设留白 + 同心圆角 + 克制双层阴影，绝无假标题栏）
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

    // 2. 双层高斯弥散投影（扩散半径随有效留白动态收敛，小边距轻盈不脏边、大边距立体深邃）
    if (pad > 0 && options.shadowRadius > 0.0f && options.shadowOpacity > 0.0f) {
        int maxK = std::min(outW, outH);
        if (maxK % 2 == 0) --maxK;
        if (maxK >= 3) {
            const int shadowR = static_cast<int>(std::round(options.cornerRadius));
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

    // 3. 亚像素级 SDF 圆角裁切与 1px 克制微晶玻璃内描边
    cv::Rect targetRoi(pad, pad, inputBgr.cols, inputBgr.rows);
    cv::Mat canvasRoi = canvas(targetRoi);
    const float wF = static_cast<float>(inputBgr.cols);
    const float hF = static_cast<float>(inputBgr.rows);
    const float rF = std::clamp(options.cornerRadius, 0.0f, std::min(wF, hF) * 0.5f);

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

    if (options.style == BeautyShellStyle::MacOsWindow) {
        return renderMacOsWindowShell(inputBgr, options);
    }
    return renderCanvasBeautyShell(inputBgr, options);
}

} // namespace tools3000::capture
