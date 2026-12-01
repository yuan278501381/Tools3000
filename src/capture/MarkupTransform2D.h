#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MarkupTransform2D.h — 截图标注元素 2D 定向包围盒 (OBB) 变换与图面倾角磁吸引擎
//
// 单一事实源职责:
//   1. 统一角度归一化、局部/世界坐标双向投影与旋转外接 AABB 计算；
//   2. 实现 Figma 同款「对侧锚点绝对固定」旋转缩放解算（0px 中心漂移）；
//   3. 实现棒棒糖旋转柄坐标计算（含贴顶边自动下翻防裁切）与隐形外角旋转环带判定；
//   4. 实现三档磁吸（主轴 0/45/90/135/180、Shift 15°步进、Alt 0.1°自由）与
//      局部底图主导直线倾角自动对齐磁吸（< 2ms 轻量 Hough 角度直方图）；
//   5. 动态光标方向象限映射（随元素旋转角自动切换 ↖↘ / ↗↙ / ↔ / ↕）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_MARKUP_TRANSFORM_2D_H
#define TOOLS3000_CAPTURE_MARKUP_TRANSFORM_2D_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <opencv2/core.hpp>
#include <opencv2/imgproc.hpp>
#include "core/i18n/UiI18n.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <string>
#include <vector>

namespace tools3000::capture {

enum class MarkupTool;
enum class HitArea;

namespace transform2d {

inline constexpr float kPiF = 3.14159265358979323846f;
inline constexpr double kPiD = 3.14159265358979323846;
inline constexpr float kRotationEpsilonDeg = 0.05f;

/// 归一化角度至 (-180, 180]
inline float normalizeAngleDeg(float deg) noexcept {
    if (!std::isfinite(deg)) return 0.0f;
    float a = std::fmod(deg, 360.0f);
    if (a <= -180.0f) a += 360.0f;
    if (a > 180.0f) a -= 360.0f;
    if (std::abs(a) < 1e-4f) a = 0.0f;
    return a;
}

inline bool isRotated(float deg) noexcept {
    return std::abs(normalizeAngleDeg(deg)) > kRotationEpsilonDeg;
}

inline float degToRad(float deg) noexcept {
    return deg * (kPiF / 180.0f);
}

inline float radToDeg(float rad) noexcept {
    return rad * (180.0f / kPiF);
}

inline cv::Point2f rectCenter(const cv::Rect& box) noexcept {
    return cv::Point2f(
        static_cast<float>(box.x) + static_cast<float>(box.width) * 0.5f,
        static_cast<float>(box.y) + static_cast<float>(box.height) * 0.5f);
}

inline cv::Point2f rotateVector(cv::Point2f v, float deg) noexcept {
    if (!isRotated(deg)) return v;
    const float rad = degToRad(deg);
    const float c = std::cos(rad);
    const float s = std::sin(rad);
    return cv::Point2f(v.x * c - v.y * s, v.x * s + v.y * c);
}

inline cv::Point2f localToWorld(cv::Point2f localPt, cv::Point2f center, float deg) noexcept {
    if (!isRotated(deg)) return localPt;
    const cv::Point2f rel(localPt.x - center.x, localPt.y - center.y);
    const cv::Point2f rot = rotateVector(rel, deg);
    return cv::Point2f(center.x + rot.x, center.y + rot.y);
}

inline cv::Point2f worldToLocal(cv::Point2f worldPt, cv::Point2f center, float deg) noexcept {
    if (!isRotated(deg)) return worldPt;
    const cv::Point2f rel(worldPt.x - center.x, worldPt.y - center.y);
    const cv::Point2f rot = rotateVector(rel, -deg);
    return cv::Point2f(center.x + rot.x, center.y + rot.y);
}

inline cv::Point localToWorldInt(cv::Point localPt, cv::Point2f center, float deg) noexcept {
    const cv::Point2f wp = localToWorld(
        cv::Point2f(static_cast<float>(localPt.x), static_cast<float>(localPt.y)), center, deg);
    return cv::Point(static_cast<int>(std::lround(wp.x)), static_cast<int>(std::lround(wp.y)));
}

inline cv::Point worldToLocalInt(cv::Point worldPt, cv::Point2f center, float deg) noexcept {
    const cv::Point2f lp = worldToLocal(
        cv::Point2f(static_cast<float>(worldPt.x), static_cast<float>(worldPt.y)), center, deg);
    return cv::Point(static_cast<int>(std::lround(lp.x)), static_cast<int>(std::lround(lp.y)));
}

/// 获取旋转后矩形的 4 个世界坐标角点 (LT, RT, RB, LB)
inline std::array<cv::Point2f, 4> getRotatedCornersF(const cv::Rect& localBox, float deg) noexcept {
    const cv::Point2f c = rectCenter(localBox);
    const float x1 = static_cast<float>(localBox.x);
    const float y1 = static_cast<float>(localBox.y);
    const float x2 = static_cast<float>(localBox.x + localBox.width);
    const float y2 = static_cast<float>(localBox.y + localBox.height);
    return {{
        localToWorld(cv::Point2f(x1, y1), c, deg),
        localToWorld(cv::Point2f(x2, y1), c, deg),
        localToWorld(cv::Point2f(x2, y2), c, deg),
        localToWorld(cv::Point2f(x1, y2), c, deg),
    }};
}

/// 计算旋转后在世界坐标系下的外接轴对齐包围盒 (AABB)
inline cv::Rect computeWorldAabb(const cv::Rect& localBox, float deg, int pad = 0) noexcept {
    if (!isRotated(deg)) {
        return cv::Rect(localBox.x - pad, localBox.y - pad, localBox.width + pad * 2, localBox.height + pad * 2);
    }
    const auto corners = getRotatedCornersF(localBox, deg);
    float minX = corners[0].x, maxX = corners[0].x;
    float minY = corners[0].y, maxY = corners[0].y;
    for (size_t i = 1; i < 4; ++i) {
        minX = (std::min)(minX, corners[i].x);
        maxX = (std::max)(maxX, corners[i].x);
        minY = (std::min)(minY, corners[i].y);
        maxY = (std::max)(maxY, corners[i].y);
    }
    const int ix1 = static_cast<int>(std::floor(minX)) - pad;
    const int iy1 = static_cast<int>(std::floor(minY)) - pad;
    const int ix2 = static_cast<int>(std::ceil(maxX)) + pad;
    const int iy2 = static_cast<int>(std::ceil(maxY)) + pad;
    return cv::Rect(ix1, iy1, (std::max)(1, ix2 - ix1), (std::max)(1, iy2 - iy1));
}

/// 计算棒棒糖旋转柄在局部与世界坐标系中的精准锚点（若顶部超出画布上缘，自动优雅翻转至底部外侧）
struct RotateHandleGeometry {
    cv::Point2f stemStartWorld;
    cv::Point2f knobCenterWorld;
    bool flippedToBottom = false;
};

inline RotateHandleGeometry computeRotateHandleGeometry(
    const cv::Rect& localBox,
    float deg,
    float dpiScale,
    int canvasHeight = 0) noexcept {
    const float dpi = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const float stemLen = 26.0f * std::sqrt(dpi);
    const cv::Point2f center = rectCenter(localBox);
    const float midX = center.x;

    const cv::Point2f topStartLocal(midX, static_cast<float>(localBox.y));
    const cv::Point2f topKnobLocal(midX, static_cast<float>(localBox.y) - stemLen);
    const cv::Point2f topStartW = localToWorld(topStartLocal, center, deg);
    const cv::Point2f topKnobW = localToWorld(topKnobLocal, center, deg);

    const float minTopMargin = 14.0f * std::sqrt(dpi);
    if (topKnobW.y < minTopMargin) {
        const cv::Point2f botStartLocal(midX, static_cast<float>(localBox.y + localBox.height));
        const cv::Point2f botKnobLocal(midX, static_cast<float>(localBox.y + localBox.height) + stemLen);
        const cv::Point2f botKnobW = localToWorld(botKnobLocal, center, deg);
        if (canvasHeight <= 0 || botKnobW.y <= static_cast<float>(canvasHeight) - minTopMargin || botKnobW.y > topKnobW.y) {
            return {localToWorld(botStartLocal, center, deg), botKnobW, true};
        }
    }
    return {topStartW, topKnobW, false};
}

/// 求解给定句柄对应的「对侧固定锚点」在局部坐标中的位置
inline cv::Point2f resolveOppositeAnchorLocal(const cv::Rect& box, int handleCode) noexcept {
    const float l = static_cast<float>(box.x);
    const float t = static_cast<float>(box.y);
    const float r = static_cast<float>(box.x + box.width);
    const float b = static_cast<float>(box.y + box.height);
    const float cx = (l + r) * 0.5f;
    const float cy = (t + b) * 0.5f;
    // HitArea enum values: LT=1, T=2, RT=3, R=4, RB=5, B=6, LB=7, L=8
    switch (handleCode) {
        case 1: return cv::Point2f(r, b);   // LT -> anchor RB
        case 2: return cv::Point2f(cx, b);  // T  -> anchor B
        case 3: return cv::Point2f(l, b);   // RT -> anchor LB
        case 4: return cv::Point2f(l, cy);  // R  -> anchor L
        case 5: return cv::Point2f(l, t);   // RB -> anchor LT
        case 6: return cv::Point2f(cx, t);  // B  -> anchor T
        case 7: return cv::Point2f(r, t);   // LB -> anchor RT
        case 8: return cv::Point2f(r, cy);  // L  -> anchor R
        default: return cv::Point2f(cx, cy);
    }
}

/// 锚点绝对锁定的旋转矩形缩放算法：
/// 将世界位移旋入局部坐标系计算新宽高，再反解新的世界中心使对侧锚点在屏幕中 0px 漂移。
inline cv::Rect computeAnchoredRotatedResize(
    const cv::Rect& origLocalBox,
    float deg,
    int worldDx,
    int worldDy,
    int handleCode,
    int minW,
    int minH) noexcept {
    const cv::Point2f origCenter = rectCenter(origLocalBox);
    const cv::Point2f anchorLocalOrig = resolveOppositeAnchorLocal(origLocalBox, handleCode);
    const cv::Point2f anchorWorld = localToWorld(anchorLocalOrig, origCenter, deg);

    const cv::Point2f localDelta = rotateVector(
        cv::Point2f(static_cast<float>(worldDx), static_cast<float>(worldDy)), -deg);

    float w = static_cast<float>(origLocalBox.width);
    float h = static_cast<float>(origLocalBox.height);
    switch (handleCode) {
        case 1: w -= localDelta.x; h -= localDelta.y; break; // LT
        case 2: h -= localDelta.y; break;                    // T
        case 3: w += localDelta.x; h -= localDelta.y; break; // RT
        case 4: w += localDelta.x; break;                    // R
        case 5: w += localDelta.x; h += localDelta.y; break; // RB
        case 6: h += localDelta.y; break;                    // B
        case 7: w -= localDelta.x; h += localDelta.y; break; // LB
        case 8: w -= localDelta.x; break;                    // L
        default: break;
    }

    const int newW = (std::max)(minW, static_cast<int>(std::lround(w)));
    const int newH = (std::max)(minH, static_cast<int>(std::lround(h)));

    // 新矩形内对侧锚点相对新中心的局部偏移
    const cv::Rect originBox(0, 0, newW, newH);
    const cv::Point2f originCenter = rectCenter(originBox);
    const cv::Point2f anchorOffsetLocal = resolveOppositeAnchorLocal(originBox, handleCode) - originCenter;
    const cv::Point2f newCenter = anchorWorld - rotateVector(anchorOffsetLocal, deg);

    const int nx = static_cast<int>(std::lround(newCenter.x - static_cast<float>(newW) * 0.5f));
    const int ny = static_cast<int>(std::lround(newCenter.y - static_cast<float>(newH) * 0.5f));
    return cv::Rect(nx, ny, newW, newH);
}

/// 给定新局部尺寸 (newW, newH) 与旋转角，保持对侧锚点在世界空间 0px 漂移的新局部矩形（用于文本/等比旋转缩放）
inline cv::Rect reanchorLocalBoxForRotation(
    const cv::Rect& origLocalBox,
    float deg,
    int newW,
    int newH,
    int handleCode) noexcept {
    const cv::Point2f origCenter = rectCenter(origLocalBox);
    const cv::Point2f anchorWorld = localToWorld(resolveOppositeAnchorLocal(origLocalBox, handleCode), origCenter, deg);
    const cv::Rect originBox(0, 0, newW, newH);
    const cv::Point2f originCenter = rectCenter(originBox);
    const cv::Point2f anchorOffsetLocal = resolveOppositeAnchorLocal(originBox, handleCode) - originCenter;
    const cv::Point2f newCenter = anchorWorld - rotateVector(anchorOffsetLocal, deg);
    return cv::Rect(
        static_cast<int>(std::lround(newCenter.x - static_cast<float>(newW) * 0.5f)),
        static_cast<int>(std::lround(newCenter.y - static_cast<float>(newH) * 0.5f)),
        newW,
        newH);
}

/// 按旋转角动态映射 8 方向缩放手柄对应的屏幕光标轴向：
/// 0=NWSE(↖↘), 1=NESW(↗↙), 2=WE(↔), 3=NS(↕)
inline int rotatedResizeCursorAxis(int handleCode, float deg) noexcept {
    float baseAngle = 0.0f;
    switch (handleCode) {
        case 4: case 8: baseAngle = 0.0f;   break; // L/R: horizontal (0 deg)
        case 1: case 5: baseAngle = 45.0f;  break; // LT/RB: NWSE (45 deg)
        case 2: case 6: baseAngle = 90.0f;  break; // T/B: vertical (90 deg)
        case 3: case 7: baseAngle = 135.0f; break; // RT/LB: NESW (135 deg)
        default: return 0;
    }
    float total = std::fmod(baseAngle + deg, 180.0f);
    if (total < 0.0f) total += 180.0f;
    if (total < 22.5f || total >= 157.5f) return 2; // WE
    if (total < 67.5f) return 0;                    // NWSE
    if (total < 112.5f) return 3;                   // NS
    return 1;                                       // NESW
}

/// 轻量提取标注下方局部底图的主导倾斜角（< 2ms，零常驻内存，供「对齐图面内容」磁吸使用）
/// 返回值位于 (-90, 90]，且已过滤距 0°/±45°/±90° 过近的主轴角度。
inline std::vector<float> detectLocalImageDominantAngles(
    const cv::Mat& baseImage,
    const cv::Rect& localBox,
    size_t maxCandidates = 3) {
    std::vector<float> result;
    if (baseImage.empty() || localBox.width < 8 || localBox.height < 8) {
        return result;
    }
    try {
        const int pad = 36;
        const cv::Rect expanded(localBox.x - pad, localBox.y - pad,
                                localBox.width + pad * 2, localBox.height + pad * 2);
        const cv::Rect roi = expanded & cv::Rect(0, 0, baseImage.cols, baseImage.rows);
        if (roi.width < 16 || roi.height < 16) return result;

        cv::Mat patch = baseImage(roi);
        cv::Mat gray;
        if (patch.channels() == 4) {
            cv::cvtColor(patch, gray, cv::COLOR_BGRA2GRAY);
        } else if (patch.channels() == 3) {
            cv::cvtColor(patch, gray, cv::COLOR_BGR2GRAY);
        } else if (patch.channels() == 1) {
            gray = patch;
        } else {
            return result;
        }

        // 将超大区域等比缩放到 <= 320px 边长，确保 4K 全屏大框也恒定 < 2ms
        const int maxDim = (std::max)(gray.cols, gray.rows);
        if (maxDim > 320) {
            const double scale = 320.0 / static_cast<double>(maxDim);
            cv::Mat resized;
            cv::resize(gray, resized, cv::Size(), scale, scale, cv::INTER_AREA);
            gray = std::move(resized);
        }

        cv::Mat edges;
        cv::Canny(gray, edges, 50.0, 150.0, 3);

        std::vector<cv::Vec4i> lines;
        const double minLineLen = (std::max)(18.0, static_cast<double>((std::min)(gray.cols, gray.rows)) * 0.14);
        cv::HoughLinesP(edges, lines, 1.0, kPiD / 360.0, 28, minLineLen, 8.0);
        if (lines.empty()) return result;

        // 0.5° 精度角度直方图（范围 [-90, 90) -> 360 个桶）
        constexpr int kBins = 360;
        std::array<double, kBins> hist{};
        std::array<double, kBins> weightedAngleSum{};
        double totalWeight = 0.0;

        for (const auto& ln : lines) {
            const double dx = static_cast<double>(ln[2] - ln[0]);
            const double dy = static_cast<double>(ln[3] - ln[1]);
            const double len = std::hypot(dx, dy);
            if (len < minLineLen) continue;
            double deg = std::atan2(dy, dx) * (180.0 / kPiD);
            while (deg <= -90.0) deg += 180.0;
            while (deg > 90.0) deg -= 180.0;
            const int bin = std::clamp(static_cast<int>(std::floor((deg + 90.0) * 2.0)), 0, kBins - 1);
            const double w = len * len;
            hist[static_cast<size_t>(bin)] += w;
            weightedAngleSum[static_cast<size_t>(bin)] += w * deg;
            totalWeight += w;
        }
        if (totalWeight <= 1e-3) return result;

        // 3-bin 高斯风格平滑寻找显著峰值
        std::vector<std::pair<double, float>> peaks;
        for (int b = 0; b < kBins; ++b) {
            const int prev = (b + kBins - 1) % kBins;
            const int next = (b + 1) % kBins;
            const double score = hist[static_cast<size_t>(prev)] * 0.5 +
                                 hist[static_cast<size_t>(b)] +
                                 hist[static_cast<size_t>(next)] * 0.5;
            if (score < totalWeight * 0.12) continue;
            const double prevScore = hist[static_cast<size_t>((prev + kBins - 1) % kBins)] * 0.5 +
                                     hist[static_cast<size_t>(prev)] +
                                     hist[static_cast<size_t>(b)] * 0.5;
            const double nextScore = hist[static_cast<size_t>(b)] * 0.5 +
                                     hist[static_cast<size_t>(next)] +
                                     hist[static_cast<size_t>((next + 1) % kBins)] * 0.5;
            if (score >= prevScore && score >= nextScore && hist[static_cast<size_t>(b)] > 0.0) {
                const double denom = hist[static_cast<size_t>(prev)] + hist[static_cast<size_t>(b)] + hist[static_cast<size_t>(next)];
                const double refinedDeg = (weightedAngleSum[static_cast<size_t>(prev)] +
                                           weightedAngleSum[static_cast<size_t>(b)] +
                                           weightedAngleSum[static_cast<size_t>(next)]) / denom;
                // 过滤接近正交/45°主轴的角度（已由默认主轴磁吸覆盖）
                const double mod45 = std::abs(std::fmod(refinedDeg + 180.0, 45.0));
                const double distToCardinal = (std::min)(mod45, 45.0 - mod45);
                if (distToCardinal >= 3.2) {
                    peaks.emplace_back(score, static_cast<float>(std::round(refinedDeg * 10.0) / 10.0));
                }
            }
        }

        std::sort(peaks.begin(), peaks.end(),
                  [](const auto& a, const auto& b) noexcept { return a.first > b.first; });

        for (const auto& [score, angle] : peaks) {
            (void)score;
            bool duplicate = false;
            for (float existing : result) {
                float diff = std::abs(angle - existing);
                if (diff > 90.0f) diff = 180.0f - diff;
                if (diff < 4.0f) {
                    duplicate = true;
                    break;
                }
            }
            if (!duplicate) {
                result.push_back(angle);
                if (result.size() >= maxCandidates) break;
            }
        }
    } catch (...) {
        result.clear();
    }
    return result;
}

struct RotationSnapResult {
    float angleDeg = 0.0f;
    bool snappedToCardinal = false;
    bool snappedToImageEdge = false;
};

/// 三档专业磁吸解析：
/// - Alt 按住：0.1° 无磁吸丝滑微调；
/// - Shift 按住：15° 精密刻度锁定；
/// - 默认：主轴 (0/±45/±90/±135/180, ±3.0°) 轻磁吸 + 图面主导斜线 (±2.8° 含正交方向) 智能对齐磁吸。
inline RotationSnapResult resolveSnappedRotationAngle(
    float rawDeg,
    bool shiftDown,
    bool altDown,
    const std::vector<float>& imageSnapAngles) noexcept {
    RotationSnapResult out{};
    const float norm = normalizeAngleDeg(rawDeg);

    if (altDown) {
        out.angleDeg = normalizeAngleDeg(std::round(norm * 10.0f) / 10.0f);
        return out;
    }

    if (shiftDown) {
        out.angleDeg = normalizeAngleDeg(std::round(norm / 15.0f) * 15.0f);
        out.snappedToCardinal = true;
        return out;
    }

    // 1. 主轴 45° 倍数轻磁吸 (±3.0°)
    const float nearestCardinal = normalizeAngleDeg(std::round(norm / 45.0f) * 45.0f);
    float cardinalDiff = std::abs(normalizeAngleDeg(norm - nearestCardinal));
    if (cardinalDiff <= 3.0f) {
        out.angleDeg = nearestCardinal;
        out.snappedToCardinal = true;
        return out;
    }

    // 2. 图面斜线自动对齐磁吸 (±2.8°，含平行与垂直方向共 4 个象限贴合角)
    float bestImageAngle = norm;
    float bestImageDiff = 2.81f;
    for (float imgDeg : imageSnapAngles) {
        const std::array<float, 4> candidates = {
            normalizeAngleDeg(imgDeg),
            normalizeAngleDeg(imgDeg + 90.0f),
            normalizeAngleDeg(imgDeg - 90.0f),
            normalizeAngleDeg(imgDeg + 180.0f),
        };
        for (float cand : candidates) {
            const float diff = std::abs(normalizeAngleDeg(norm - cand));
            if (diff < bestImageDiff) {
                bestImageDiff = diff;
                bestImageAngle = cand;
            }
        }
    }
    if (bestImageDiff <= 2.8f) {
        out.angleDeg = normalizeAngleDeg(std::round(bestImageAngle * 10.0f) / 10.0f);
        out.snappedToImageEdge = true;
        return out;
    }

    out.angleDeg = normalizeAngleDeg(std::round(norm * 10.0f) / 10.0f);
    return out;
}

/// 格式化微晶角度气泡提示文本（原生全量 8 语种支持）
inline std::wstring formatRotationToast(const RotationSnapResult& snap, bool isZh) {
    const float a = normalizeAngleDeg(snap.angleDeg);
    wchar_t numBuf[32]{};
    const float roundedInt = std::round(a);
    if (std::abs(a - roundedInt) < 0.05f) {
        int iv = static_cast<int>(roundedInt);
        if (iv == -180) iv = 180;
        if (iv == 0) iv = 0;
        swprintf_s(numBuf, L"%d\u00B0", iv);
    } else {
        swprintf_s(numBuf, L"%.1f\u00B0", a);
    }
    const std::wstring degStr(numBuf);
    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
    const bool useDirect = (lang == tools3000::core::UiLanguage::ZhCN || lang == tools3000::core::UiLanguage::EnUS);
    if (snap.snappedToImageEdge) {
        return useDirect
            ? (isZh ? (L"\u65CB\u8F6C " + degStr + L" \u00B7 \u5DF2\u5BF9\u9F50\u56FE\u9762")
                    : (L"Rotate " + degStr + L" \u00B7 Aligned to image"))
            : tools3000::core::trFmtW(L"\u65CB\u8F6C {0} \u00B7 \u5DF2\u5BF9\u9F50\u56FE\u9762",
                                      L"Rotate {0} \u00B7 Aligned to image", {degStr});
    }
    return useDirect
        ? (isZh ? (L"\u65CB\u8F6C " + degStr) : (L"Rotate " + degStr))
        : tools3000::core::trFmtW(L"\u65CB\u8F6C {0}", L"Rotate {0}", {degStr});
}

}  // namespace transform2d
}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_MARKUP_TRANSFORM_2D_H
