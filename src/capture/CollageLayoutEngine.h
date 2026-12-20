#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CollageLayoutEngine.h — 原生拼图工作台纯布局与高清合成引擎 (SSOT)
//
// 职责：
//   1. 支持 6 种布局模式：纵向（含等宽缩放）、横向（含等高缩放）、2/3/4 列宫格、自定义自由画布；
//   2. 支持间距、外边距、单卡圆角、柔和阴影、6 套画布背景（纯白/深邃黑/真透明/三套渐变）及单卡 90° 旋转；
//   3. 零 HWND / D2D 副作用，全部算法支持 100% 确定性离线单元测试。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_COLLAGELAYOUTENGINE_H
#define TOOLS3000_CAPTURE_COLLAGELAYOUTENGINE_H

#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <vector>

namespace tools3000::capture {

enum class CollageLayoutMode : uint8_t {
    Vertical = 0,
    Horizontal = 1,
    Grid2 = 2,
    Grid3 = 3,
    Grid4 = 4,
    Freeform = 5,
};

enum class CollageBackgroundStyle : uint8_t {
    White = 0,
    Dark = 1,
    Transparent = 2,
    GradientSky = 3,
    GradientSunset = 4,
    GradientEmerald = 5,
};

struct CollageTileItem {
    cv::Mat image;            // BGRA (CV_8UC4) 原图
    int rotationQuarter = 0;  // 0, 1 (90° CW), 2 (180°), 3 (270° CW)
    float freeX = 0.0f;       // 自定义自由画布逻辑坐标 X
    float freeY = 0.0f;       // 自定义自由画布逻辑坐标 Y
    float freeScale = 1.0f;   // 自定义自由画布缩放比例 (0.15 ~ 3.0)
    bool freePosInitialized = false;
};

struct CollageStyleOptions {
    CollageLayoutMode mode = CollageLayoutMode::Vertical;
    bool uniformAlign = true;  // 纵拼等宽缩放 / 横拼等高缩放
    int gapPx = 12;            // 卡片间距 (0 ~ 48)
    int paddingPx = 20;        // 外边距 (0 ~ 64)
    int cornerRadiusPx = 10;   // 圆角半径 (0 ~ 32)
    bool dropShadow = true;    // 柔和投影
    CollageBackgroundStyle background = CollageBackgroundStyle::White;
};

struct CollageLayoutResult {
    cv::Size canvasSize{0, 0};
    std::vector<cv::Rect> tileRects;
    int freeShiftX = 0;
    int freeShiftY = 0;
    double downScale = 1.0;
};

struct FreeformSnapGuide {
    bool vertical = true;   // true = X 轴参考线, false = Y 轴参考线
    float canvasPos = 0.0f; // 画布坐标
    float spanStart = 0.0f; // 线起止画布坐标
    float spanEnd = 0.0f;
};

struct FreeformSnapOutcome {
    float x = 0.0f;
    float y = 0.0f;
    bool snappedX = false;
    bool snappedY = false;
    std::vector<FreeformSnapGuide> guides;
};

class CollageLayoutEngine {
public:
    static constexpr size_t kMaxTiles = 36;
    static constexpr int kMaxCanvasDim = 12000;
    static constexpr int64_t kMaxCanvasPixels = 36LL * 1024 * 1024;

    static cv::Mat ensureBgra(const cv::Mat& src) {
        if (src.empty()) return {};
        if (src.type() == CV_8UC4) return src.clone();
        cv::Mat out;
        if (src.type() == CV_8UC3) {
            cv::cvtColor(src, out, cv::COLOR_BGR2BGRA);
        } else if (src.type() == CV_8UC1) {
            cv::cvtColor(src, out, cv::COLOR_GRAY2BGRA);
        } else {
            src.convertTo(out, CV_8U);
            if (out.channels() == 3) cv::cvtColor(out, out, cv::COLOR_BGR2BGRA);
            else if (out.channels() == 1) cv::cvtColor(out, out, cv::COLOR_GRAY2BGRA);
        }
        return out;
    }

    static cv::Size rotatedSize(const CollageTileItem& item) noexcept {
        if (item.image.empty()) return {0, 0};
        const int q = ((item.rotationQuarter % 4) + 4) % 4;
        return (q % 2 == 1) ? cv::Size(item.image.rows, item.image.cols)
                            : cv::Size(item.image.cols, item.image.rows);
    }

    static cv::Mat rotateImageQuarter(const cv::Mat& src, int quarter) {
        if (src.empty()) return {};
        const int q = ((quarter % 4) + 4) % 4;
        if (q == 0) return src;
        cv::Mat out;
        if (q == 1) cv::rotate(src, out, cv::ROTATE_90_CLOCKWISE);
        else if (q == 2) cv::rotate(src, out, cv::ROTATE_180);
        else cv::rotate(src, out, cv::ROTATE_90_COUNTERCLOCKWISE);
        return out;
    }

    static CollageStyleOptions clampOptions(const CollageStyleOptions& raw) noexcept {
        CollageStyleOptions o = raw;
        o.gapPx = std::clamp(o.gapPx, 0, 48);
        o.paddingPx = std::clamp(o.paddingPx, 0, 64);
        o.cornerRadiusPx = std::clamp(o.cornerRadiusPx, 0, 32);
        return o;
    }

    static CollageLayoutResult computeLayout(
        const std::vector<CollageTileItem>& items,
        const CollageStyleOptions& rawOpts) {
        CollageLayoutResult res{};
        if (items.empty()) return res;

        const CollageStyleOptions opts = clampOptions(rawOpts);
        const int gap = opts.gapPx;
        const int pad = opts.paddingPx;
        const size_t n = (std::min)(items.size(), kMaxTiles);
        res.tileRects.resize(n);

        if (opts.mode == CollageLayoutMode::Vertical) {
            int maxW = 1;
            for (size_t i = 0; i < n; ++i) {
                maxW = (std::max)(maxW, (std::max)(1, rotatedSize(items[i]).width));
            }
            int y = pad;
            for (size_t i = 0; i < n; ++i) {
                const cv::Size sz = rotatedSize(items[i]);
                const int w = (std::max)(1, sz.width);
                const int h = (std::max)(1, sz.height);
                int drawW = w;
                int drawH = h;
                if (opts.uniformAlign && w != maxW) {
                    const double scale = static_cast<double>(maxW) / static_cast<double>(w);
                    drawW = maxW;
                    drawH = (std::max)(1, static_cast<int>(std::lround(h * scale)));
                }
                const int x = pad + (maxW - drawW) / 2;
                res.tileRects[i] = cv::Rect(x, y, drawW, drawH);
                y += drawH + (i + 1 < n ? gap : 0);
            }
            res.canvasSize = cv::Size(maxW + pad * 2, y + pad);
        } else if (opts.mode == CollageLayoutMode::Horizontal) {
            int maxH = 1;
            for (size_t i = 0; i < n; ++i) {
                maxH = (std::max)(maxH, (std::max)(1, rotatedSize(items[i]).height));
            }
            int x = pad;
            for (size_t i = 0; i < n; ++i) {
                const cv::Size sz = rotatedSize(items[i]);
                const int w = (std::max)(1, sz.width);
                const int h = (std::max)(1, sz.height);
                int drawW = w;
                int drawH = h;
                if (opts.uniformAlign && h != maxH) {
                    const double scale = static_cast<double>(maxH) / static_cast<double>(h);
                    drawH = maxH;
                    drawW = (std::max)(1, static_cast<int>(std::lround(w * scale)));
                }
                const int y = pad + (maxH - drawH) / 2;
                res.tileRects[i] = cv::Rect(x, y, drawW, drawH);
                x += drawW + (i + 1 < n ? gap : 0);
            }
            res.canvasSize = cv::Size(x + pad, maxH + pad * 2);
        } else if (opts.mode == CollageLayoutMode::Grid2 ||
                   opts.mode == CollageLayoutMode::Grid3 ||
                   opts.mode == CollageLayoutMode::Grid4) {
            const int cols = (opts.mode == CollageLayoutMode::Grid2) ? 2
                           : (opts.mode == CollageLayoutMode::Grid3) ? 3 : 4;
            const int effCols = (std::max)(1, (std::min)(cols, static_cast<int>(n)));
            const int rows = static_cast<int>((n + static_cast<size_t>(effCols) - 1) / static_cast<size_t>(effCols));

            // 统一格宽取所有卡片宽度的中位上限（不超过 960px），保证宫格视觉整齐
            int maxTileW = 1;
            for (size_t i = 0; i < n; ++i) {
                maxTileW = (std::max)(maxTileW, (std::max)(1, rotatedSize(items[i]).width));
            }
            const int cellW = std::clamp(maxTileW, 120, 1200);

            std::vector<int> rowHeights(static_cast<size_t>(rows), 1);
            std::vector<cv::Size> fitted(n);
            for (size_t i = 0; i < n; ++i) {
                const cv::Size sz = rotatedSize(items[i]);
                const int w = (std::max)(1, sz.width);
                const int h = (std::max)(1, sz.height);
                const double scale = static_cast<double>(cellW) / static_cast<double>(w);
                const int dh = (std::max)(1, static_cast<int>(std::lround(h * scale)));
                fitted[i] = cv::Size(cellW, dh);
                const int r = static_cast<int>(i) / effCols;
                rowHeights[static_cast<size_t>(r)] = (std::max)(rowHeights[static_cast<size_t>(r)], dh);
            }

            int y = pad;
            for (int r = 0; r < rows; ++r) {
                const int rh = rowHeights[static_cast<size_t>(r)];
                int x = pad;
                for (int c = 0; c < effCols; ++c) {
                    const size_t idx = static_cast<size_t>(r * effCols + c);
                    if (idx >= n) break;
                    const int dy = (rh - fitted[idx].height) / 2;
                    res.tileRects[idx] = cv::Rect(x, y + dy, fitted[idx].width, fitted[idx].height);
                    x += cellW + gap;
                }
                y += rh + (r + 1 < rows ? gap : 0);
            }
            const int totalW = pad * 2 + effCols * cellW + (effCols - 1) * gap;
            res.canvasSize = cv::Size(totalW, y + pad);
        } else {
            // Freeform 自定义自由画布：按所有卡片实际位置包络并加外边距
            int minX = INT_MAX, minY = INT_MAX, maxX = INT_MIN, maxY = INT_MIN;
            for (size_t i = 0; i < n; ++i) {
                const cv::Size sz = rotatedSize(items[i]);
                const float sc = std::clamp(items[i].freeScale, 0.15f, 3.0f);
                const int w = (std::max)(16, static_cast<int>(std::lround(static_cast<float>(sz.width) * sc)));
                const int h = (std::max)(16, static_cast<int>(std::lround(static_cast<float>(sz.height) * sc)));
                const int x = static_cast<int>(std::lround(items[i].freeX));
                const int y = static_cast<int>(std::lround(items[i].freeY));
                res.tileRects[i] = cv::Rect(x, y, w, h);
                minX = (std::min)(minX, x);
                minY = (std::min)(minY, y);
                maxX = (std::max)(maxX, x + w);
                maxY = (std::max)(maxY, y + h);
            }
            const int shiftX = pad - minX;
            const int shiftY = pad - minY;
            res.freeShiftX = shiftX;
            res.freeShiftY = shiftY;
            for (auto& rc : res.tileRects) {
                rc.x += shiftX;
                rc.y += shiftY;
            }
            res.canvasSize = cv::Size(
                (std::max)(64, (maxX - minX) + pad * 2),
                (std::max)(64, (maxY - minY) + pad * 2));
        }

        // 防 OOM 安全保护：超大拼接图等比限缩至安全像素预算内
        const int64_t cw = res.canvasSize.width;
        const int64_t ch = res.canvasSize.height;
        double downScale = 1.0;
        if (cw > kMaxCanvasDim) downScale = (std::min)(downScale, static_cast<double>(kMaxCanvasDim) / cw);
        if (ch > kMaxCanvasDim) downScale = (std::min)(downScale, static_cast<double>(kMaxCanvasDim) / ch);
        if (cw * ch > kMaxCanvasPixels) {
            downScale = (std::min)(downScale, std::sqrt(static_cast<double>(kMaxCanvasPixels) / static_cast<double>(cw * ch)));
        }
        res.downScale = downScale;
        if (downScale < 0.999) {
            res.canvasSize.width = (std::max)(1, static_cast<int>(std::lround(cw * downScale)));
            res.canvasSize.height = (std::max)(1, static_cast<int>(std::lround(ch * downScale)));
            for (auto& rc : res.tileRects) {
                rc.x = static_cast<int>(std::lround(rc.x * downScale));
                rc.y = static_cast<int>(std::lround(rc.y * downScale));
                rc.width = (std::max)(1, static_cast<int>(std::lround(rc.width * downScale)));
                rc.height = (std::max)(1, static_cast<int>(std::lround(rc.height * downScale)));
            }
        }
        return res;
    }

    /// 自由画布智能磁吸对齐解算器：与其余卡片左/中/右、顶/中/底及等距 gap 对齐，输出吸附坐标与参考线
    static FreeformSnapOutcome snapFreeformPosition(
        float rawX,
        float rawY,
        float tileW,
        float tileH,
        int movingIndex,
        const std::vector<cv::Rect>& canvasRects,
        int freeShiftX,
        int freeShiftY,
        double downScale,
        int gapPx,
        float thresholdCanvasPx) {
        FreeformSnapOutcome out{};
        out.x = rawX;
        out.y = rawY;
        const float ds = static_cast<float>((std::max)(0.05, downScale));
        const float candLeft = (rawX + static_cast<float>(freeShiftX)) * ds;
        const float candTop = (rawY + static_cast<float>(freeShiftY)) * ds;
        const float candW = tileW * ds;
        const float candH = tileH * ds;
        const float candRight = candLeft + candW;
        const float candBottom = candTop + candH;
        const float candMidX = candLeft + candW * 0.5f;
        const float candMidY = candTop + candH * 0.5f;
        const float gapC = static_cast<float>((std::max)(0, gapPx)) * ds;

        float bestDx = thresholdCanvasPx + 1.0f;
        float bestAdjLeft = candLeft;
        FreeformSnapGuide guideX{};

        float bestDy = thresholdCanvasPx + 1.0f;
        float bestAdjTop = candTop;
        FreeformSnapGuide guideY{};

        for (int i = 0; i < static_cast<int>(canvasRects.size()); ++i) {
            if (i == movingIndex) continue;
            const auto& r = canvasRects[static_cast<size_t>(i)];
            const float ol = static_cast<float>(r.x);
            const float ot = static_cast<float>(r.y);
            const float orr = static_cast<float>(r.x + r.width);
            const float ob = static_cast<float>(r.y + r.height);
            const float omx = ol + static_cast<float>(r.width) * 0.5f;
            const float omy = ot + static_cast<float>(r.height) * 0.5f;

            auto tryX = [&](float curVal, float targetVal, float newLeft) {
                const float d = std::abs(curVal - targetVal);
                if (d <= thresholdCanvasPx && d < bestDx) {
                    bestDx = d;
                    bestAdjLeft = newLeft;
                    out.snappedX = true;
                    guideX.vertical = true;
                    guideX.canvasPos = targetVal;
                    guideX.spanStart = (std::min)(candTop, ot) - 18.0f;
                    guideX.spanEnd = (std::max)(candBottom, ob) + 18.0f;
                }
            };
            tryX(candLeft, ol, ol);
            tryX(candRight, orr, orr - candW);
            tryX(candMidX, omx, omx - candW * 0.5f);
            tryX(candLeft, orr + gapC, orr + gapC);
            tryX(candRight, ol - gapC, ol - gapC - candW);
            if (gapC > 0.5f) {
                tryX(candLeft, orr, orr);
                tryX(candRight, ol, ol - candW);
            }

            auto tryY = [&](float curVal, float targetVal, float newTop) {
                const float d = std::abs(curVal - targetVal);
                if (d <= thresholdCanvasPx && d < bestDy) {
                    bestDy = d;
                    bestAdjTop = newTop;
                    out.snappedY = true;
                    guideY.vertical = false;
                    guideY.canvasPos = targetVal;
                    guideY.spanStart = (std::min)(candLeft, ol) - 18.0f;
                    guideY.spanEnd = (std::max)(candRight, orr) + 18.0f;
                }
            };
            tryY(candTop, ot, ot);
            tryY(candBottom, ob, ob - candH);
            tryY(candMidY, omy, omy - candH * 0.5f);
            tryY(candTop, ob + gapC, ob + gapC);
            tryY(candBottom, ot - gapC, ot - gapC - candH);
            if (gapC > 0.5f) {
                tryY(candTop, ob, ob);
                tryY(candBottom, ot, ot - candH);
            }
        }

        if (out.snappedX) {
            out.x = bestAdjLeft / ds - static_cast<float>(freeShiftX);
            out.guides.push_back(guideX);
        }
        if (out.snappedY) {
            out.y = bestAdjTop / ds - static_cast<float>(freeShiftY);
            out.guides.push_back(guideY);
        }
        return out;
    }

    /// 首次切入自定义自由画布时，继承当前规整布局坐标作为各卡片自由起点，零重叠丝滑过渡
    static void seedFreeformFromCurrentLayout(
        std::vector<CollageTileItem>& items,
        const CollageStyleOptions& prevOpts) {
        if (items.empty()) return;
        CollageStyleOptions seedOpts = prevOpts;
        if (seedOpts.mode == CollageLayoutMode::Freeform) {
            seedOpts.mode = (items.size() >= 3) ? CollageLayoutMode::Grid2 : CollageLayoutMode::Horizontal;
        }
        const auto layout = computeLayout(items, seedOpts);
        for (size_t i = 0; i < items.size() && i < layout.tileRects.size(); ++i) {
            if (!items[i].freePosInitialized) {
                const cv::Size sz = rotatedSize(items[i]);
                items[i].freeX = static_cast<float>(layout.tileRects[i].x);
                items[i].freeY = static_cast<float>(layout.tileRects[i].y);
                items[i].freeScale = (sz.width > 0)
                    ? std::clamp(static_cast<float>(layout.tileRects[i].width) / static_cast<float>(sz.width), 0.15f, 3.0f)
                    : 1.0f;
                items[i].freePosInitialized = true;
            }
        }
    }

    static cv::Mat composeCollage(
        const std::vector<CollageTileItem>& items,
        const CollageStyleOptions& rawOpts) {
        const CollageStyleOptions opts = clampOptions(rawOpts);
        const auto layout = computeLayout(items, opts);
        if (layout.canvasSize.width <= 0 || layout.canvasSize.height <= 0) {
            return {};
        }

        cv::Mat canvas(layout.canvasSize, CV_8UC4, cv::Scalar(0, 0, 0, 0));
        fillBackground(canvas, opts.background);

        const size_t n = (std::min)(items.size(), layout.tileRects.size());
        for (size_t i = 0; i < n; ++i) {
            const cv::Rect dstRect = layout.tileRects[i] & cv::Rect(0, 0, canvas.cols, canvas.rows);
            if (dstRect.width <= 0 || dstRect.height <= 0 || items[i].image.empty()) continue;

            cv::Mat tile = rotateImageQuarter(ensureBgra(items[i].image), items[i].rotationQuarter);
            if (tile.empty()) continue;

            cv::Mat resized;
            if (tile.cols != dstRect.width || tile.rows != dstRect.height) {
                const int interp = (dstRect.width < tile.cols) ? cv::INTER_AREA : cv::INTER_CUBIC;
                cv::resize(tile, resized, dstRect.size(), 0.0, 0.0, interp);
            } else {
                resized = tile;
            }

            const int rad = std::clamp(opts.cornerRadiusPx, 0, (std::min)(dstRect.width, dstRect.height) / 2);
            if (opts.dropShadow && opts.background != CollageBackgroundStyle::Transparent) {
                drawSoftDropShadow(canvas, dstRect, rad, opts.background == CollageBackgroundStyle::Dark);
            }
            blitRoundedTile(canvas, resized, dstRect, rad);
        }
        return canvas;
    }

private:
    static void fillBackground(cv::Mat& canvas, CollageBackgroundStyle bg) {
        switch (bg) {
            case CollageBackgroundStyle::White:
                canvas.setTo(cv::Scalar(255, 255, 255, 255));
                return;
            case CollageBackgroundStyle::Dark:
                canvas.setTo(cv::Scalar(32, 26, 23, 255));  // 深炭蓝灰 BGR
                return;
            case CollageBackgroundStyle::Transparent:
                canvas.setTo(cv::Scalar(0, 0, 0, 0));
                return;
            case CollageBackgroundStyle::GradientSky:
            case CollageBackgroundStyle::GradientSunset:
            case CollageBackgroundStyle::GradientEmerald: {
                cv::Vec3f c0, c1;  // BGR
                if (bg == CollageBackgroundStyle::GradientSky) {
                    c0 = {252.0f, 238.0f, 224.0f};  // 柔和雾蓝
                    c1 = {246.0f, 214.0f, 228.0f};  // 浅熏衣草
                } else if (bg == CollageBackgroundStyle::GradientSunset) {
                    c0 = {216.0f, 232.0f, 254.0f};  // 暖杏米
                    c1 = {224.0f, 206.0f, 252.0f};  // 霞光粉
                } else {
                    c0 = {234.0f, 248.0f, 226.0f};  // 薄荷浅绿
                    c1 = {242.0f, 238.0f, 208.0f};  // 青瓷蓝
                }
                const float invW = (canvas.cols > 1) ? (1.0f / static_cast<float>(canvas.cols - 1)) : 0.0f;
                const float invH = (canvas.rows > 1) ? (1.0f / static_cast<float>(canvas.rows - 1)) : 0.0f;
                for (int y = 0; y < canvas.rows; ++y) {
                    cv::Vec4b* row = canvas.ptr<cv::Vec4b>(y);
                    const float ty = static_cast<float>(y) * invH;
                    for (int x = 0; x < canvas.cols; ++x) {
                        const float t = std::clamp(0.55f * (static_cast<float>(x) * invW) + 0.45f * ty, 0.0f, 1.0f);
                        row[x] = cv::Vec4b(
                            static_cast<uchar>(std::lround(c0[0] + (c1[0] - c0[0]) * t)),
                            static_cast<uchar>(std::lround(c0[1] + (c1[1] - c0[1]) * t)),
                            static_cast<uchar>(std::lround(c0[2] + (c1[2] - c0[2]) * t)),
                            255);
                    }
                }
                return;
            }
        }
    }

    static cv::Mat buildRoundedRectMask(int w, int h, int radius) {
        cv::Mat mask(h, w, CV_8UC1, cv::Scalar(255));
        if (radius <= 0) return mask;
        mask.setTo(cv::Scalar(0));
        const int r = (std::min)(radius, (std::min)(w, h) / 2);
        cv::rectangle(mask, cv::Rect(r, 0, w - 2 * r, h), cv::Scalar(255), cv::FILLED);
        cv::rectangle(mask, cv::Rect(0, r, w, h - 2 * r), cv::Scalar(255), cv::FILLED);
        cv::circle(mask, cv::Point(r, r), r, cv::Scalar(255), cv::FILLED, cv::LINE_AA);
        cv::circle(mask, cv::Point(w - 1 - r, r), r, cv::Scalar(255), cv::FILLED, cv::LINE_AA);
        cv::circle(mask, cv::Point(r, h - 1 - r), r, cv::Scalar(255), cv::FILLED, cv::LINE_AA);
        cv::circle(mask, cv::Point(w - 1 - r, h - 1 - r), r, cv::Scalar(255), cv::FILLED, cv::LINE_AA);
        return mask;
    }

    static void drawSoftDropShadow(cv::Mat& canvas, const cv::Rect& rc, int radius, bool darkBg) {
        const int spread = 14;
        const int offsetY = 4;
        const cv::Rect expanded(rc.x - spread, rc.y - spread + offsetY, rc.width + spread * 2, rc.height + spread * 2);
        const cv::Rect clipped = expanded & cv::Rect(0, 0, canvas.cols, canvas.rows);
        if (clipped.width <= 0 || clipped.height <= 0) return;

        cv::Mat shMask = cv::Mat::zeros(expanded.size(), CV_8UC1);
        cv::Mat inner = buildRoundedRectMask(rc.width, rc.height, radius);
        inner.copyTo(shMask(cv::Rect(spread, spread, rc.width, rc.height)));
        cv::GaussianBlur(shMask, shMask, cv::Size(21, 21), 6.0);

        const float maxAlpha = darkBg ? 0.42f : 0.16f;
        const int ox = clipped.x - expanded.x;
        const int oy = clipped.y - expanded.y;
        for (int y = 0; y < clipped.height; ++y) {
            const uchar* mRow = shMask.ptr<uchar>(oy + y) + ox;
            cv::Vec4b* dstRow = canvas.ptr<cv::Vec4b>(clipped.y + y) + clipped.x;
            for (int x = 0; x < clipped.width; ++x) {
                const float a = (mRow[x] / 255.0f) * maxAlpha;
                if (a <= 0.002f) continue;
                const float inv = 1.0f - a;
                dstRow[x][0] = static_cast<uchar>(std::lround(dstRow[x][0] * inv));
                dstRow[x][1] = static_cast<uchar>(std::lround(dstRow[x][1] * inv));
                dstRow[x][2] = static_cast<uchar>(std::lround(dstRow[x][2] * inv));
                dstRow[x][3] = static_cast<uchar>((std::min)(255.0f, dstRow[x][3] + (255.0f - dstRow[x][3]) * a));
            }
        }
    }

    static void blitRoundedTile(cv::Mat& canvas, const cv::Mat& tile, const cv::Rect& rc, int radius) {
        cv::Mat mask = buildRoundedRectMask(rc.width, rc.height, radius);
        for (int y = 0; y < rc.height; ++y) {
            const uchar* mRow = mask.ptr<uchar>(y);
            const cv::Vec4b* srcRow = tile.ptr<cv::Vec4b>(y);
            cv::Vec4b* dstRow = canvas.ptr<cv::Vec4b>(rc.y + y) + rc.x;
            for (int x = 0; x < rc.width; ++x) {
                const float ma = mRow[x] / 255.0f;
                if (ma <= 0.002f) continue;
                const float sa = (srcRow[x][3] / 255.0f) * ma;
                if (sa >= 0.998f) {
                    dstRow[x] = cv::Vec4b(srcRow[x][0], srcRow[x][1], srcRow[x][2], 255);
                } else {
                    const float da = dstRow[x][3] / 255.0f;
                    const float outA = sa + da * (1.0f - sa);
                    if (outA > 1e-4f) {
                        const float invOutA = 1.0f / outA;
                        dstRow[x][0] = static_cast<uchar>(std::lround((srcRow[x][0] * sa + dstRow[x][0] * da * (1.0f - sa)) * invOutA));
                        dstRow[x][1] = static_cast<uchar>(std::lround((srcRow[x][1] * sa + dstRow[x][1] * da * (1.0f - sa)) * invOutA));
                        dstRow[x][2] = static_cast<uchar>(std::lround((srcRow[x][2] * sa + dstRow[x][2] * da * (1.0f - sa)) * invOutA));
                        dstRow[x][3] = static_cast<uchar>(std::lround(outA * 255.0f));
                    }
                }
            }
        }
    }
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_COLLAGELAYOUTENGINE_H
