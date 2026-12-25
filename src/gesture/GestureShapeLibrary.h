#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// GestureShapeLibrary — 32 点 $1 几何 / 自由形状轨迹库与预编译匹配引擎
//
// 职责：
//   1. 定义标准自由形状编码协议（前缀 "SHAPE:"，支持内置几何形状与自定义手绘形状）；
//   2. 内置 6 类规范化 32 点几何形状模板（圆形/方形/三角形/对勾/Z字形/阿尔法环），
//      其中闭合几何形状自动生成多起笔点与顺/逆时针预编译原型，兼顾各类手绘习惯；
//   3. 提供原始轨迹重采样归一化纯函数 normalizeRawPointsTo32(...) 供 UI 预览与 $1 引擎共用；
//   4. 提供自定义形状持久化结构 CustomGestureShape 与 JSON 往返编解码；
//   5. 提供热路径零堆分配预编译匹配器 matchBestNamedShapeTemplate(...)，与方向手势和平共存。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_GESTURESHAPELIBRARY_H
#define TOOLS3000_GESTURE_GESTURESHAPELIBRARY_H

#include "gesture/GestureInputPolicy.h"
#include "gesture/GestureProfile.h"
#include "gesture/GestureRecognizer.h"

#include <nlohmann/json.hpp>

#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <cstdint>
#include <numbers>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::gesture {

inline constexpr std::string_view kGestureShapeCodePrefix = "SHAPE:";
inline constexpr int kDefaultNamedShapeMatchThreshold = 72;
inline constexpr size_t kMaxCustomGestureShapes = 64;

/// 内置几何形状元数据（含规范 32 点 [0..1] 预览坐标）
struct BuiltinGestureShapeSpec {
    std::string id;            // 如 "circle"
    std::string code;          // 如 "SHAPE:circle"
    std::string nameZh;        // 如 "圆形"
    std::string nameEn;        // 如 "Circle"
    std::string descriptionZh;
    std::string descriptionEn;
    bool isClosedLoop = false;
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> previewPoints{};
};

/// 用户自定义手绘形状（持久化至 /gesture/customShapes）
struct CustomGestureShape {
    std::string id;            // 如 "custom_1734778800000"（不含 SHAPE: 前缀）
    std::string name;          // 用户自定义显示名称
    std::vector<ShapeSamplePoint> points; // 严格 32 点归一化 [0..1] 坐标
    int64_t createdAt = 0;     // Unix 毫秒时间戳
};

/// 预编译命名形状模板（Profile / 自定义形状变更时一次性构建，热路径零堆分配打分）
struct CompiledNamedShapeTemplate {
    std::string code;          // 完整映射编码（如 "SHAPE:circle" / "Middle+SHAPE:check"）
    std::string shapeId;       // 小写规范形状 ID（如 "circle" / "custom_1"）
    bool isClosedLoop = false;
    bool isCustom = false;
    double templateClosureRatio = 1.0;
    double templateAbsTurnDeg = 180.0;
    std::vector<std::array<ShapeSamplePoint, kGestureShapeSampleCount>> prototypes;
    std::vector<std::array<ShapeSamplePoint, kGestureShapeSampleCount>> unitBoxPrototypes; // 方形专用：单位框 [0,1]x[0,1] 尺度/纵横比不变原型（含 4 角与 4 边中点顺/逆时针）
};

namespace detail {

inline std::string toLowerAsciiShape(std::string_view text) {
    std::string out;
    out.reserve(text.size());
    for (unsigned char ch : text) {
        out.push_back(static_cast<char>(std::tolower(ch)));
    }
    return out;
}

inline std::string toUpperAsciiShape(std::string_view text) {
    std::string out;
    out.reserve(text.size());
    for (unsigned char ch : text) {
        out.push_back(static_cast<char>(std::toupper(ch)));
    }
    return out;
}

inline double sampleDist(const ShapeSamplePoint& a, const ShapeSamplePoint& b) noexcept {
    return std::hypot(b.x - a.x, b.y - a.y);
}

inline double samplePolylineLength(const std::vector<ShapeSamplePoint>& pts) noexcept {
    double total = 0.0;
    for (size_t i = 1; i < pts.size(); ++i) {
        total += sampleDist(pts[i - 1], pts[i]);
    }
    return total;
}

inline bool resampleShapePolyline32(const std::vector<ShapeSamplePoint>& raw,
                                    std::array<ShapeSamplePoint, kGestureShapeSampleCount>& out) noexcept {
    if (raw.size() < 2) return false;
    const double totalLen = samplePolylineLength(raw);
    if (!std::isfinite(totalLen) || totalLen < 1e-4) return false;

    const double step = totalLen / static_cast<double>(kGestureShapeSampleCount - 1);
    out[0] = raw.front();
    size_t outIdx = 1;
    double accum = 0.0;
    ShapeSamplePoint prev = raw.front();

    for (size_t i = 1; i < raw.size() && outIdx < kGestureShapeSampleCount; ++i) {
        ShapeSamplePoint curr = raw[i];
        double segLen = sampleDist(prev, curr);
        while (segLen > 1e-9 && accum + segLen >= step && outIdx < kGestureShapeSampleCount) {
            const double remain = step - accum;
            const double t = remain / segLen;
            ShapeSamplePoint interp{
                prev.x + (curr.x - prev.x) * t,
                prev.y + (curr.y - prev.y) * t
            };
            out[outIdx++] = interp;
            prev = interp;
            segLen = sampleDist(prev, curr);
            accum = 0.0;
        }
        accum += segLen;
        prev = curr;
    }
    while (outIdx < kGestureShapeSampleCount) {
        out[outIdx++] = raw.back();
    }
    return true;
}

inline bool normalize32ToUnitBox(std::array<ShapeSamplePoint, kGestureShapeSampleCount>& pts) noexcept {
    double minX = pts[0].x, maxX = pts[0].x;
    double minY = pts[0].y, maxY = pts[0].y;
    for (const auto& p : pts) {
        if (!std::isfinite(p.x) || !std::isfinite(p.y)) return false;
        minX = (std::min)(minX, p.x);
        maxX = (std::max)(maxX, p.x);
        minY = (std::min)(minY, p.y);
        maxY = (std::max)(maxY, p.y);
    }
    const double w = maxX - minX;
    const double h = maxY - minY;
    const double span = (std::max)(w, h);
    if (span < 1e-4) return false;

    // 保留真实纵横比并居中映射至 [0.08, 0.92]，避免细长或窄幅轨迹在预览画布中被拉伸变形
    constexpr double kMargin = 0.08;
    constexpr double kInnerSpan = 1.0 - 2.0 * kMargin;
    const double scale = kInnerSpan / span;
    const double offsetX = kMargin + (kInnerSpan - w * scale) * 0.5;
    const double offsetY = kMargin + (kInnerSpan - h * scale) * 0.5;

    for (auto& p : pts) {
        p.x = (p.x - minX) * scale + offsetX;
        p.y = (p.y - minY) * scale + offsetY;
    }
    return true;
}

inline bool normalize32ToZeroMeanUnitRms(
    const std::array<ShapeSamplePoint, kGestureShapeSampleCount>& in,
    std::array<ShapeSamplePoint, kGestureShapeSampleCount>& out) noexcept {
    double cx = 0.0;
    double cy = 0.0;
    for (const auto& p : in) {
        if (!std::isfinite(p.x) || !std::isfinite(p.y)) return false;
        cx += p.x;
        cy += p.y;
    }
    cx /= static_cast<double>(kGestureShapeSampleCount);
    cy /= static_cast<double>(kGestureShapeSampleCount);

    double sqSum = 0.0;
    for (size_t i = 0; i < kGestureShapeSampleCount; ++i) {
        out[i].x = in[i].x - cx;
        out[i].y = in[i].y - cy;
        sqSum += out[i].x * out[i].x + out[i].y * out[i].y;
    }
    const double rms = std::sqrt(sqSum / static_cast<double>(kGestureShapeSampleCount));
    if (!std::isfinite(rms) || rms < 1e-4) return false;

    for (auto& p : out) {
        p.x /= rms;
        p.y /= rms;
    }
    return true;
}

struct UserShapeFeatures {
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> norm{};
    double totalLen = 0.0;
    double straightness = 1.0;
    double closureRatio = 1.0;
    double totalAbsTurnDeg = 0.0;
    double radialCv = 0.0;
    int sharpCorners = 0;
};

inline double computeAbsTurnDeg32(
    const std::array<ShapeSamplePoint, kGestureShapeSampleCount>& pts) noexcept {
    double totalTurn = 0.0;
    bool hasPrev = false;
    double prevAngle = 0.0;
    for (size_t i = 0; i + 2 < kGestureShapeSampleCount; i += 2) {
        const double dx = pts[i + 2].x - pts[i].x;
        const double dy = pts[i + 2].y - pts[i].y;
        if (std::hypot(dx, dy) < 1e-4) continue;
        const double ang = std::atan2(dy, dx);
        if (hasPrev) {
            double diff = std::fabs(ang - prevAngle);
            if (diff > std::numbers::pi) diff = 2.0 * std::numbers::pi - diff;
            totalTurn += diff * (180.0 / std::numbers::pi);
        }
        prevAngle = ang;
        hasPrev = true;
    }
    return totalTurn;
}

inline int countSharpCorners32(
    const std::array<ShapeSamplePoint, kGestureShapeSampleCount>& pts) noexcept {
    // 使用跨度 3 点滑窗检测 58° 以上局部转角峰值，精准区分圆弧与方/三角形尖角
    constexpr size_t kStep = 3;
    std::array<double, kGestureShapeSampleCount> turnDegs{};
    for (size_t i = kStep; i + kStep < kGestureShapeSampleCount; ++i) {
        const double vx1 = pts[i].x - pts[i - kStep].x;
        const double vy1 = pts[i].y - pts[i - kStep].y;
        const double vx2 = pts[i + kStep].x - pts[i].x;
        const double vy2 = pts[i + kStep].y - pts[i].y;
        const double l1 = std::hypot(vx1, vy1);
        const double l2 = std::hypot(vx2, vy2);
        if (l1 < 1e-4 || l2 < 1e-4) continue;
        const double cosA = std::clamp((vx1 * vx2 + vy1 * vy2) / (l1 * l2), -1.0, 1.0);
        turnDegs[i] = std::acos(cosA) * (180.0 / std::numbers::pi);
    }
    int count = 0;
    size_t lastPeak = 0;
    for (size_t i = kStep + 1; i + kStep + 1 < kGestureShapeSampleCount; ++i) {
        if (turnDegs[i] >= 58.0 &&
            turnDegs[i] >= turnDegs[i - 1] &&
            turnDegs[i] >= turnDegs[i + 1]) {
            if (count == 0 || (i - lastPeak) >= 4) {
                ++count;
                lastPeak = i;
            }
        }
    }
    return count;
}

inline bool extractUserShapeFeatures(const std::vector<TrackPoint>& rawPoints,
                                     UserShapeFeatures& out) noexcept {
    out = UserShapeFeatures{};
    if (rawPoints.size() < 2) return false;

    double totalLen = 0.0;
    int minX = rawPoints[0].x, maxX = rawPoints[0].x;
    int minY = rawPoints[0].y, maxY = rawPoints[0].y;
    for (size_t i = 1; i < rawPoints.size(); ++i) {
        totalLen += std::hypot(
            static_cast<double>(rawPoints[i].x - rawPoints[i - 1].x),
            static_cast<double>(rawPoints[i].y - rawPoints[i - 1].y));
        minX = (std::min)(minX, rawPoints[i].x);
        maxX = (std::max)(maxX, rawPoints[i].x);
        minY = (std::min)(minY, rawPoints[i].y);
        maxY = (std::max)(maxY, rawPoints[i].y);
    }
    if (!std::isfinite(totalLen) || totalLen < 1e-4) return false;

    const double chord = std::hypot(
        static_cast<double>(rawPoints.back().x - rawPoints.front().x),
        static_cast<double>(rawPoints.back().y - rawPoints.front().y));
    const double bboxDiag = std::hypot(
        static_cast<double>(maxX - minX),
        static_cast<double>(maxY - minY));

    out.totalLen = totalLen;
    out.straightness = chord / totalLen;
    out.closureRatio = (bboxDiag > 1e-4) ? (chord / bboxDiag) : 1.0;

    // 定长栈上重采样（热路径 0 堆分配）
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> resampled{};
    const double step = totalLen / static_cast<double>(kGestureShapeSampleCount - 1);
    resampled[0] = {static_cast<double>(rawPoints.front().x), static_cast<double>(rawPoints.front().y)};
    size_t outIdx = 1;
    double accum = 0.0;
    ShapeSamplePoint prev = resampled[0];

    for (size_t i = 1; i < rawPoints.size() && outIdx < kGestureShapeSampleCount; ++i) {
        ShapeSamplePoint curr{static_cast<double>(rawPoints[i].x), static_cast<double>(rawPoints[i].y)};
        double segLen = sampleDist(prev, curr);
        while (segLen > 1e-9 && accum + segLen >= step && outIdx < kGestureShapeSampleCount) {
            const double remain = step - accum;
            const double t = remain / segLen;
            ShapeSamplePoint interp{
                prev.x + (curr.x - prev.x) * t,
                prev.y + (curr.y - prev.y) * t
            };
            resampled[outIdx++] = interp;
            prev = interp;
            segLen = sampleDist(prev, curr);
            accum = 0.0;
        }
        accum += segLen;
        prev = curr;
    }
    while (outIdx < kGestureShapeSampleCount) {
        resampled[outIdx++] = {static_cast<double>(rawPoints.back().x), static_cast<double>(rawPoints.back().y)};
    }

    if (!normalize32ToZeroMeanUnitRms(resampled, out.norm)) return false;

    double rSum = 0.0;
    for (const auto& p : out.norm) {
        rSum += std::hypot(p.x, p.y);
    }
    const double rMean = rSum / static_cast<double>(kGestureShapeSampleCount);
    double rVar = 0.0;
    for (const auto& p : out.norm) {
        const double dr = std::hypot(p.x, p.y) - rMean;
        rVar += dr * dr;
    }
    out.radialCv = (rMean > 1e-4)
        ? (std::sqrt(rVar / static_cast<double>(kGestureShapeSampleCount)) / rMean)
        : 0.0;
    out.totalAbsTurnDeg = computeAbsTurnDeg32(out.norm);
    out.sharpCorners = countSharpCorners32(out.norm);
    return true;
}

inline double scoreNormalizedNamedShape(
    const std::array<ShapeSamplePoint, kGestureShapeSampleCount>& u,
    const std::array<ShapeSamplePoint, kGestureShapeSampleCount>& t) noexcept {
    double distSum = 0.0;
    double maxDist = 0.0;
    for (size_t i = 0; i < kGestureShapeSampleCount; ++i) {
        const double d = sampleDist(u[i], t[i]);
        distSum += d;
        if (d > maxDist) maxDist = d;
    }
    const double meanDist = distSum / static_cast<double>(kGestureShapeSampleCount);
    const double posScore = std::clamp(1.0 - meanDist / 1.42, 0.0, 1.0);

    double cosSum = 0.0;
    int validTangents = 0;
    for (size_t i = 0; i + 1 < kGestureShapeSampleCount; ++i) {
        const double ux = u[i + 1].x - u[i].x;
        const double uy = u[i + 1].y - u[i].y;
        const double tx = t[i + 1].x - t[i].x;
        const double ty = t[i + 1].y - t[i].y;
        const double uLen = std::hypot(ux, uy);
        const double tLen = std::hypot(tx, ty);
        if (uLen > 1e-6 && tLen > 1e-6) {
            cosSum += (ux * tx + uy * ty) / (uLen * tLen);
            ++validTangents;
        }
    }
    const double avgCos = validTangents > 0 ? (cosSum / static_cast<double>(validTangents)) : 0.0;
    const double dirScore = std::clamp(avgCos, 0.0, 1.0);

    auto endpointCos = [&](size_t a, size_t b) noexcept -> double {
        const double ux = u[b].x - u[a].x;
        const double uy = u[b].y - u[a].y;
        const double tx = t[b].x - t[a].x;
        const double ty = t[b].y - t[a].y;
        const double uLen = std::hypot(ux, uy);
        const double tLen = std::hypot(tx, ty);
        if (uLen <= 1e-6 || tLen <= 1e-6) return 0.0;
        return std::clamp((ux * tx + uy * ty) / (uLen * tLen), 0.0, 1.0);
    };
    const double startCos = endpointCos(0, 3);
    const double endCos = endpointCos(kGestureShapeSampleCount - 4, kGestureShapeSampleCount - 1);
    const double endpointScore = 0.5 * (startCos + endCos);

    double score = (0.46 * posScore + 0.36 * dirScore + 0.18 * endpointScore) * 100.0;
    if (maxDist > 1.35) {
        const double penalty = std::clamp(1.0 - (maxDist - 1.35) * 0.25, 0.55, 1.0);
        score *= penalty;
    }
    return score;
}

inline std::vector<ShapeSamplePoint> buildCirclePoints(double startAngleRad, bool clockwise) {
    constexpr int kSteps = 64;
    std::vector<ShapeSamplePoint> pts;
    pts.reserve(kSteps + 1);
    for (int i = 0; i <= kSteps; ++i) {
        const double frac = static_cast<double>(i) / static_cast<double>(kSteps);
        const double ang = startAngleRad + (clockwise ? 1.0 : -1.0) * 2.0 * std::numbers::pi * frac;
        pts.push_back({0.5 + 0.42 * std::cos(ang), 0.5 + 0.42 * std::sin(ang)});
    }
    return pts;
}

inline std::vector<ShapeSamplePoint> buildPolygonCycle(
    const std::vector<ShapeSamplePoint>& vertices,
    size_t startIdx,
    bool reverseOrder) {
    const size_t n = vertices.size();
    std::vector<ShapeSamplePoint> pts;
    pts.reserve(n + 1);
    for (size_t k = 0; k <= n; ++k) {
        const size_t idx = reverseOrder
            ? ((startIdx + n - (k % n)) % n)
            : ((startIdx + k) % n);
        pts.push_back(vertices[idx]);
    }
    return pts;
}

inline std::vector<ShapeSamplePoint> buildAlphaPoints(bool reversed) {
    // 经典一笔 α 丝带环：右上起笔 -> 向左下入环 -> 绕左圆弧向上 -> 向右下收笔交叉
    std::vector<ShapeSamplePoint> pts = {
        {0.86, 0.20}, {0.72, 0.36}, {0.58, 0.56}, {0.42, 0.76},
        {0.28, 0.84}, {0.16, 0.78}, {0.10, 0.62}, {0.12, 0.42},
        {0.20, 0.24}, {0.34, 0.18}, {0.48, 0.26}, {0.60, 0.44},
        {0.72, 0.64}, {0.86, 0.82}
    };
    if (reversed) {
        std::reverse(pts.begin(), pts.end());
    }
    return pts;
}

inline void pushPrototypeFromPolyline(
    const std::vector<ShapeSamplePoint>& poly,
    std::vector<std::array<ShapeSamplePoint, kGestureShapeSampleCount>>& dest) {
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> resampled{};
    if (!resampleShapePolyline32(poly, resampled)) return;
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> norm{};
    if (!normalize32ToZeroMeanUnitRms(resampled, norm)) return;
    dest.push_back(norm);
}

inline std::array<ShapeSamplePoint, kGestureShapeSampleCount> buildNormalizedPreview32(
    const std::vector<ShapeSamplePoint>& raw) {
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> out{};
    if (resampleShapePolyline32(raw, out)) {
        (void)normalize32ToUnitBox(out);
    }
    return out;
}

}  // namespace detail

/// 拆分完整手势编码的 `[Edge+][Mods+][Trigger+]` 大写前缀与裸编码
inline void splitGestureCodePrefixAndBare(
    std::string_view code,
    std::string& outPrefixUpper,
    std::string& outBare) {
    while (!code.empty() && std::isspace(static_cast<unsigned char>(code.front()))) {
        code.remove_prefix(1);
    }
    while (!code.empty() && std::isspace(static_cast<unsigned char>(code.back()))) {
        code.remove_suffix(1);
    }
    const size_t plusPos = code.rfind('+');
    if (plusPos == std::string_view::npos) {
        outPrefixUpper.clear();
        outBare.assign(code);
        return;
    }
    outPrefixUpper = detail::toUpperAsciiShape(code.substr(0, plusPos + 1));
    outBare.assign(code.substr(plusPos + 1));
}

/// 判定给定手势编码是否为自由形状编码（支持 `SHAPE:*` 与 `Middle+SHAPE:*` 等带前缀形态）
inline bool isShapeGestureCode(std::string_view code) noexcept {
    while (!code.empty() && std::isspace(static_cast<unsigned char>(code.front()))) {
        code.remove_prefix(1);
    }
    while (!code.empty() && std::isspace(static_cast<unsigned char>(code.back()))) {
        code.remove_suffix(1);
    }
    const size_t plusPos = code.rfind('+');
    const std::string_view bare =
        (plusPos == std::string_view::npos) ? code : code.substr(plusPos + 1);
    if (bare.size() <= kGestureShapeCodePrefix.size()) {
        return false;
    }
    for (size_t i = 0; i < kGestureShapeCodePrefix.size(); ++i) {
        if (std::toupper(static_cast<unsigned char>(bare[i])) !=
            static_cast<unsigned char>(kGestureShapeCodePrefix[i])) {
            return false;
        }
    }
    return true;
}

/// 从 `SHAPE:<id>`（或带触发前缀的编码）中提取小写规范 shapeId；非形状编码返回空串
inline std::string extractShapeIdFromCode(std::string_view code) {
    if (!isShapeGestureCode(code)) return {};
    std::string prefixUpper;
    std::string bare;
    splitGestureCodePrefixAndBare(code, prefixUpper, bare);
    if (bare.size() <= kGestureShapeCodePrefix.size()) return {};
    return detail::toLowerAsciiShape(std::string_view(bare).substr(kGestureShapeCodePrefix.size()));
}

/// 生成规范自由形状编码 `"SHAPE:<lower_id>"`
inline std::string formatShapeGestureCode(std::string_view shapeId) {
    return std::string(kGestureShapeCodePrefix) + detail::toLowerAsciiShape(shapeId);
}

/// 清洗并规范化自定义形状 ID（仅保留 `[a-z0-9_-]`，自动补齐 `custom_` 前缀）
inline std::string sanitizeCustomShapeId(std::string_view rawId) {
    std::string clean;
    clean.reserve(rawId.size() + 8);
    if (isShapeGestureCode(rawId)) {
        rawId = rawId.substr(rawId.rfind(':') + 1);
    }
    for (unsigned char ch : rawId) {
        if (std::isalnum(ch) || ch == '_' || ch == '-') {
            clean.push_back(static_cast<char>(std::tolower(ch)));
        }
        if (clean.size() >= 48) break;
    }
    if (clean.empty()) return {};
    if (clean.rfind("custom_", 0) != 0) {
        clean = "custom_" + clean;
    }
    return clean;
}

/// 纯函数：将手绘浮点轨迹点重采样并等比归一化为 32 点 `[0.08..0.92]` 坐标（供 UI 预览与 $1 引擎共用）
inline bool normalizeRawPointsTo32(
    const std::vector<ShapeSamplePoint>& rawPoints,
    std::array<ShapeSamplePoint, kGestureShapeSampleCount>& out) noexcept {
    if (rawPoints.size() < 2) return false;
    if (!detail::resampleShapePolyline32(rawPoints, out)) return false;
    return detail::normalize32ToUnitBox(out);
}

/// 纯函数重载：将屏幕像素整数轨迹点重采样并等比归一化为 32 点 `[0.08..0.92]` 坐标
inline bool normalizeRawPointsTo32(
    const std::vector<TrackPoint>& rawPoints,
    std::array<ShapeSamplePoint, kGestureShapeSampleCount>& out) noexcept {
    if (rawPoints.size() < 2) return false;
    std::vector<ShapeSamplePoint> fpts;
    fpts.reserve(rawPoints.size());
    for (const auto& p : rawPoints) {
        fpts.push_back({static_cast<double>(p.x), static_cast<double>(p.y)});
    }
    return normalizeRawPointsTo32(fpts, out);
}

/// 纯函数便捷入口：返回 `std::vector<ShapeSamplePoint>` 形式的 32 点归一化轨迹（失败返回空向量）
inline std::vector<ShapeSamplePoint> normalizeRawPointsTo32Vector(
    const std::vector<ShapeSamplePoint>& rawPoints) {
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> arr{};
    if (!normalizeRawPointsTo32(rawPoints, arr)) {
        return {};
    }
    return std::vector<ShapeSamplePoint>(arr.begin(), arr.end());
}

/// 返回全部 6 类内置几何形状规范目录（单一事实源，含 32 点预览坐标与中英文元数据）
inline const std::vector<BuiltinGestureShapeSpec>& getBuiltinGestureShapes() {
    static const std::vector<BuiltinGestureShapeSpec> kSpecs = []() {
        std::vector<BuiltinGestureShapeSpec> list;
        list.reserve(6);

        // 1. 圆形 (SHAPE:circle) — 顶部起笔顺时针完整闭合圆
        list.push_back(BuiltinGestureShapeSpec{
            "circle",
            "SHAPE:circle",
            "圆形",
            "Circle",
            "一笔画圆（支持顺/逆时针及任意方位起笔）",
            "Draw a circle in one stroke (CW/CCW from any starting point)",
            true,
            detail::buildNormalizedPreview32(
                detail::buildCirclePoints(-std::numbers::pi * 0.5, true))
        });

        // 2. 方形 (SHAPE:square) — 四边直角闭合框
        const std::vector<ShapeSamplePoint> sqVerts = {
            {0.10, 0.10}, {0.90, 0.10}, {0.90, 0.90}, {0.10, 0.90}
        };
        list.push_back(BuiltinGestureShapeSpec{
            "square",
            "SHAPE:square",
            "方形",
            "Square",
            "一笔画方框（支持顺/逆时针及任意角起笔）",
            "Draw a square in one stroke (CW/CCW from any corner)",
            true,
            detail::buildNormalizedPreview32(detail::buildPolygonCycle(sqVerts, 0, false))
        });

        // 3. 三角形 (SHAPE:triangle) — 三边闭合三角
        const std::vector<ShapeSamplePoint> triVerts = {
            {0.50, 0.10}, {0.90, 0.86}, {0.10, 0.86}
        };
        list.push_back(BuiltinGestureShapeSpec{
            "triangle",
            "SHAPE:triangle",
            "三角形",
            "Triangle",
            "一笔画三角形（支持顺/逆时针及任意顶点起笔）",
            "Draw a triangle in one stroke (CW/CCW from any vertex)",
            true,
            detail::buildNormalizedPreview32(detail::buildPolygonCycle(triVerts, 0, false))
        });

        // 4. 对勾 (SHAPE:check) — 左上短折右下再长挑右上
        const std::vector<ShapeSamplePoint> checkPoly = {
            {0.12, 0.54}, {0.38, 0.84}, {0.88, 0.18}
        };
        list.push_back(BuiltinGestureShapeSpec{
            "check",
            "SHAPE:check",
            "对勾",
            "Checkmark",
            "向右下短顿再向右上长挑画出对勾",
            "Short stroke down-right followed by a long stroke up-right",
            false,
            detail::buildNormalizedPreview32(checkPoly)
        });

        // 5. Z字形 (SHAPE:z_shape) — 横折左下再右横
        const std::vector<ShapeSamplePoint> zPoly = {
            {0.12, 0.16}, {0.88, 0.16}, {0.14, 0.84}, {0.88, 0.84}
        };
        list.push_back(BuiltinGestureShapeSpec{
            "z_shape",
            "SHAPE:z_shape",
            "Z字形",
            "Z-Shape",
            "从左上向右、斜向左下再向右画出 Z 字形",
            "Right, diagonal down-left, then right to draw a Z",
            false,
            detail::buildNormalizedPreview32(zPoly)
        });

        // 6. 阿尔法环 (SHAPE:alpha) — 一笔 α 丝带环
        list.push_back(BuiltinGestureShapeSpec{
            "alpha",
            "SHAPE:alpha",
            "阿尔法环",
            "Alpha Loop",
            "一笔画出 α 丝带环（支持正反绕向）",
            "Draw an alpha ribbon loop in one stroke (either winding direction)",
            false,
            detail::buildNormalizedPreview32(detail::buildAlphaPoints(false))
        });

        return list;
    }();
    return kSpecs;
}

/// 根据小写 shapeId 查找内置几何形状定义
inline const BuiltinGestureShapeSpec* findBuiltinGestureShape(std::string_view shapeId) noexcept {
    const std::string lower = detail::toLowerAsciiShape(shapeId);
    for (const auto& spec : getBuiltinGestureShapes()) {
        if (spec.id == lower) {
            return &spec;
        }
    }
    return nullptr;
}

/// 自定义形状 JSON 序列化
inline nlohmann::json customGestureShapeToJson(const CustomGestureShape& shape) {
    nlohmann::json pts = nlohmann::json::array();
    for (const auto& p : shape.points) {
        pts.push_back(nlohmann::json::array({p.x, p.y}));
    }
    return {
        {"id", shape.id},
        {"code", formatShapeGestureCode(shape.id)},
        {"name", shape.name},
        {"builtin", false},
        {"createdAt", shape.createdAt},
        {"points", std::move(pts)}
    };
}

/// 从 JSON 数组解析原始轨迹点（同时兼容 `[[x, y], ...]` 与 `[{"x": ..., "y": ...}, ...]`）
inline std::vector<ShapeSamplePoint> parseRawShapePointsJson(const nlohmann::json& arr) {
    std::vector<ShapeSamplePoint> out;
    if (!arr.is_array()) return out;
    out.reserve((std::min<size_t>)(arr.size(), 1024));
    for (const auto& item : arr) {
        if (out.size() >= 1024) break;
        double x = 0.0;
        double y = 0.0;
        if (item.is_array() && item.size() >= 2 && item[0].is_number() && item[1].is_number()) {
            x = item[0].get<double>();
            y = item[1].get<double>();
        } else if (item.is_object() && item.contains("x") && item.contains("y") &&
                   item["x"].is_number() && item["y"].is_number()) {
            x = item["x"].get<double>();
            y = item["y"].get<double>();
        } else {
            continue;
        }
        if (std::isfinite(x) && std::isfinite(y)) {
            out.push_back({x, y});
        }
    }
    return out;
}

/// 自定义形状 JSON 反序列化（自动校验并归一化为 32 点）
inline std::optional<CustomGestureShape> customGestureShapeFromJson(const nlohmann::json& j) {
    if (!j.is_object()) return std::nullopt;
    if (!j.contains("id") || !j["id"].is_string()) return std::nullopt;
    const std::string id = sanitizeCustomShapeId(j["id"].get<std::string>());
    if (id.empty()) return std::nullopt;

    std::string name = (j.contains("name") && j["name"].is_string())
        ? j["name"].get<std::string>()
        : id;
    if (name.size() > 64) {
        name.resize(64);
    }
    if (name.empty()) {
        name = id;
    }

    if (!j.contains("points") || !j["points"].is_array()) return std::nullopt;
    const auto rawPts = parseRawShapePointsJson(j["points"]);
    auto norm32 = normalizeRawPointsTo32Vector(rawPts);
    if (norm32.size() != kGestureShapeSampleCount) return std::nullopt;

    CustomGestureShape shape{};
    shape.id = id;
    shape.name = std::move(name);
    shape.points = std::move(norm32);
    if (j.contains("createdAt") && j["createdAt"].is_number_integer()) {
        shape.createdAt = j["createdAt"].get<int64_t>();
    }
    return shape;
}

/// 内置几何形状转完整 JSON 描述（供 `gesture.listShapes` IPC 返回）
inline nlohmann::json builtinGestureShapeToJson(const BuiltinGestureShapeSpec& spec) {
    nlohmann::json pts = nlohmann::json::array();
    for (const auto& p : spec.previewPoints) {
        pts.push_back(nlohmann::json::array({p.x, p.y}));
    }
    return {
        {"id", spec.id},
        {"code", spec.code},
        {"name", spec.nameZh},
        {"nameZh", spec.nameZh},
        {"nameEn", spec.nameEn},
        {"descriptionZh", spec.descriptionZh},
        {"descriptionEn", spec.descriptionEn},
        {"builtin", true},
        {"isClosedLoop", spec.isClosedLoop},
        {"createdAt", 0},
        {"points", std::move(pts)}
    };
}

/// 编译单个命名形状（内置 6 类或用户自定义形状）为多原型热路径模板
inline std::optional<CompiledNamedShapeTemplate> compileNamedShapeTemplate(
    const std::string& fullCode,
    std::string_view shapeIdRaw,
    const std::vector<CustomGestureShape>& customShapes = {}) {
    const std::string shapeId = detail::toLowerAsciiShape(shapeIdRaw);
    if (shapeId.empty()) return std::nullopt;

    CompiledNamedShapeTemplate tpl{};
    tpl.code = fullCode;
    tpl.shapeId = shapeId;

    if (shapeId == "circle") {
        tpl.isClosedLoop = true;
        tpl.templateClosureRatio = 0.05;
        tpl.templateAbsTurnDeg = 360.0;
        constexpr std::array<double, 4> kStartAngles = {
            -std::numbers::pi * 0.5, 0.0, std::numbers::pi * 0.5, std::numbers::pi
        };
        for (double ang : kStartAngles) {
            detail::pushPrototypeFromPolyline(detail::buildCirclePoints(ang, true), tpl.prototypes);
            detail::pushPrototypeFromPolyline(detail::buildCirclePoints(ang, false), tpl.prototypes);
        }
        return tpl;
    }

    if (shapeId == "square") {
        tpl.isClosedLoop = true;
        tpl.templateClosureRatio = 0.05;
        tpl.templateAbsTurnDeg = 270.0;
        const std::vector<ShapeSamplePoint> verts = {
            {0.10, 0.10}, {0.90, 0.10}, {0.90, 0.90}, {0.10, 0.90}
        };
        for (size_t s = 0; s < verts.size(); ++s) {
            detail::pushPrototypeFromPolyline(detail::buildPolygonCycle(verts, s, false), tpl.prototypes);
            detail::pushPrototypeFromPolyline(detail::buildPolygonCycle(verts, s, true), tpl.prototypes);
        }

        // 预编译单位方框 [0,1]x[0,1] 16 组全起笔原型（4 角 + 4 边中点 x 顺/逆时针），
        // 彻底解决任意宽高比（如 1600x400 / 400x1400）、任意尺寸 (>500x500) 与边中点起笔画框识别难题
        const std::vector<ShapeSamplePoint> unitVerts = {
            {0.0, 0.0}, {1.0, 0.0}, {1.0, 1.0}, {0.0, 1.0}
        };
        for (size_t s = 0; s < unitVerts.size(); ++s) {
            detail::pushPrototypeFromPolyline(detail::buildPolygonCycle(unitVerts, s, false), tpl.unitBoxPrototypes);
            detail::pushPrototypeFromPolyline(detail::buildPolygonCycle(unitVerts, s, true), tpl.unitBoxPrototypes);
        }
        detail::pushPrototypeFromPolyline({{0.5, 0.0}, {1.0, 0.0}, {1.0, 1.0}, {0.0, 1.0}, {0.0, 0.0}, {0.5, 0.0}}, tpl.unitBoxPrototypes);
        detail::pushPrototypeFromPolyline({{0.5, 0.0}, {0.0, 0.0}, {0.0, 1.0}, {1.0, 1.0}, {1.0, 0.0}, {0.5, 0.0}}, tpl.unitBoxPrototypes);
        detail::pushPrototypeFromPolyline({{1.0, 0.5}, {1.0, 1.0}, {0.0, 1.0}, {0.0, 0.0}, {1.0, 0.0}, {1.0, 0.5}}, tpl.unitBoxPrototypes);
        detail::pushPrototypeFromPolyline({{1.0, 0.5}, {1.0, 0.0}, {0.0, 0.0}, {0.0, 1.0}, {1.0, 1.0}, {1.0, 0.5}}, tpl.unitBoxPrototypes);
        detail::pushPrototypeFromPolyline({{0.5, 1.0}, {0.0, 1.0}, {0.0, 0.0}, {1.0, 0.0}, {1.0, 1.0}, {0.5, 1.0}}, tpl.unitBoxPrototypes);
        detail::pushPrototypeFromPolyline({{0.5, 1.0}, {1.0, 1.0}, {1.0, 0.0}, {0.0, 0.0}, {0.0, 1.0}, {0.5, 1.0}}, tpl.unitBoxPrototypes);
        detail::pushPrototypeFromPolyline({{0.0, 0.5}, {0.0, 0.0}, {1.0, 0.0}, {1.0, 1.0}, {0.0, 1.0}, {0.0, 0.5}}, tpl.unitBoxPrototypes);
        detail::pushPrototypeFromPolyline({{0.0, 0.5}, {0.0, 1.0}, {1.0, 1.0}, {1.0, 0.0}, {0.0, 0.0}, {0.0, 0.5}}, tpl.unitBoxPrototypes);
        return tpl;
    }

    if (shapeId == "triangle") {
        tpl.isClosedLoop = true;
        tpl.templateClosureRatio = 0.05;
        tpl.templateAbsTurnDeg = 240.0;
        const std::vector<ShapeSamplePoint> verts = {
            {0.50, 0.10}, {0.90, 0.86}, {0.10, 0.86}
        };
        for (size_t s = 0; s < verts.size(); ++s) {
            detail::pushPrototypeFromPolyline(detail::buildPolygonCycle(verts, s, false), tpl.prototypes);
            detail::pushPrototypeFromPolyline(detail::buildPolygonCycle(verts, s, true), tpl.prototypes);
        }
        return tpl;
    }

    if (shapeId == "check") {
        tpl.isClosedLoop = false;
        tpl.templateClosureRatio = 0.86;
        tpl.templateAbsTurnDeg = 100.0;
        detail::pushPrototypeFromPolyline({{0.12, 0.54}, {0.38, 0.84}, {0.88, 0.18}}, tpl.prototypes);
        detail::pushPrototypeFromPolyline({{0.10, 0.46}, {0.36, 0.84}, {0.90, 0.24}}, tpl.prototypes);
        detail::pushPrototypeFromPolyline({{0.16, 0.60}, {0.42, 0.84}, {0.84, 0.14}}, tpl.prototypes);
        return tpl;
    }

    if (shapeId == "z_shape") {
        tpl.isClosedLoop = false;
        tpl.templateClosureRatio = 0.95;
        tpl.templateAbsTurnDeg = 265.0;
        detail::pushPrototypeFromPolyline({{0.12, 0.16}, {0.88, 0.16}, {0.14, 0.84}, {0.88, 0.84}}, tpl.prototypes);
        detail::pushPrototypeFromPolyline({{0.16, 0.14}, {0.84, 0.14}, {0.16, 0.86}, {0.84, 0.86}}, tpl.prototypes);
        return tpl;
    }

    if (shapeId == "alpha") {
        tpl.isClosedLoop = false;
        tpl.templateClosureRatio = 0.60;
        tpl.templateAbsTurnDeg = 320.0;
        detail::pushPrototypeFromPolyline(detail::buildAlphaPoints(false), tpl.prototypes);
        detail::pushPrototypeFromPolyline(detail::buildAlphaPoints(true), tpl.prototypes);
        return tpl;
    }

    // 查找用户自定义形状
    for (const auto& custom : customShapes) {
        if (detail::toLowerAsciiShape(custom.id) == shapeId && custom.points.size() >= 2) {
            std::array<ShapeSamplePoint, kGestureShapeSampleCount> resampled{};
            if (!detail::resampleShapePolyline32(custom.points, resampled)) {
                return std::nullopt;
            }
            std::array<ShapeSamplePoint, kGestureShapeSampleCount> norm{};
            if (!detail::normalize32ToZeroMeanUnitRms(resampled, norm)) {
                return std::nullopt;
            }
            tpl.isCustom = true;
            double minX = resampled[0].x, maxX = resampled[0].x;
            double minY = resampled[0].y, maxY = resampled[0].y;
            for (const auto& p : resampled) {
                minX = (std::min)(minX, p.x);
                maxX = (std::max)(maxX, p.x);
                minY = (std::min)(minY, p.y);
                maxY = (std::max)(maxY, p.y);
            }
            const double diag = std::hypot(maxX - minX, maxY - minY);
            const double chord = detail::sampleDist(resampled.front(), resampled.back());
            tpl.templateClosureRatio = (diag > 1e-4) ? (chord / diag) : 1.0;
            tpl.isClosedLoop = (tpl.templateClosureRatio < 0.32);
            tpl.templateAbsTurnDeg = (std::max)(detail::computeAbsTurnDeg32(norm), 90.0);
            tpl.prototypes.push_back(norm);
            return tpl;
        }
    }

    return std::nullopt;
}

/// 从活跃应用 Profile + 全局 Profile 收集并预编译所有有效 `SHAPE:*` 模板
/// 严格遵循 Aitiy 分层覆盖语义：
///   - 应用 Profile 中显式定义的 `SHAPE:*` 若 `enabled == false`，占位阻断且绝不回退全局同名形状；
///   - 应用 Profile 未定义的 `SHAPE:*` 自动无缝继承全局 Profile 启用条目。
inline std::vector<CompiledNamedShapeTemplate> collectAndCompileNamedShapeTemplates(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& globalProfile,
    const std::string& requiredPrefix,
    const std::vector<CustomGestureShape>& customShapes = {}) {
    std::vector<CompiledNamedShapeTemplate> out;
    std::unordered_set<std::string> seenCodes;
    const std::string reqPrefixUpper = detail::toUpperAsciiShape(requiredPrefix);

    auto scanProfile = [&](const GestureProfile& prof) {
        for (const auto& mapping : prof.getMappings()) {
            const std::string codeUpper = detail::toUpperAsciiShape(mapping.gestureCode);
            // 先占位：即使应用 Profile 中该条目 enabled == false，也彻底阻断全局 Profile 同名形状回退
            if (!seenCodes.insert(codeUpper).second) {
                continue;
            }
            if (!mapping.enabled) {
                continue;
            }
            if (!isShapeGestureCode(mapping.gestureCode)) {
                continue;
            }
            std::string prefixUpper;
            std::string bare;
            splitGestureCodePrefixAndBare(mapping.gestureCode, prefixUpper, bare);
            if (prefixUpper != reqPrefixUpper) {
                continue;
            }
            const std::string shapeId = extractShapeIdFromCode(mapping.gestureCode);
            if (auto compiled = compileNamedShapeTemplate(mapping.gestureCode, shapeId, customShapes)) {
                if (!compiled->prototypes.empty()) {
                    out.push_back(std::move(*compiled));
                }
            }
        }
    };

    if (profile) {
        scanProfile(*profile);
    }
    if (globalProfile && (!profile || profile->name() != "default")) {
        scanProfile(*globalProfile);
    }
    return out;
}

/// 热路径零堆分配：在预编译的命名形状模板集中匹配与用户轨迹最相似的几何/自由形状
inline std::optional<ShapeMatchResult> matchBestNamedShapeTemplate(
    const std::vector<TrackPoint>& rawPoints,
    const std::vector<CompiledNamedShapeTemplate>& compiledTemplates,
    int thresholdPercent = kDefaultNamedShapeMatchThreshold,
    int minSegmentDistance = 24,
    ShapeMatchDiagnostics* outDiagnostics = nullptr,
    double dpiScale = 1.0) noexcept {
    if (outDiagnostics) {
        *outDiagnostics = ShapeMatchDiagnostics{};
    }
    const int threshold = std::clamp(thresholdPercent, 55, 98);
    if (rawPoints.size() < 4 || compiledTemplates.empty()) {
        return std::nullopt;
    }

    const double s = std::clamp(std::isfinite(dpiScale) ? dpiScale : 1.0, 1.0, 4.0);
    detail::UserShapeFeatures feat{};
    if (!detail::extractUserShapeFeatures(rawPoints, feat)) {
        return std::nullopt;
    }

    const double minRequiredLen = (std::max)(static_cast<double>(minSegmentDistance) * 1.4 * s, 36.0 * s);
    if (feat.totalLen < minRequiredLen) {
        return std::nullopt;
    }

    // 强力误触护栏：单段笔直直线绝不匹配任何自由几何形状
    if (feat.straightness > 0.93) {
        return std::nullopt;
    }

    // 仅当候选集包含方形或圆形时执行一次零堆分配单位框 [0,1]x[0,1] 矩形几何分析
    bool needUnitBoxAnalysis = false;
    for (const auto& tpl : compiledTemplates) {
        if (tpl.shapeId == "square" || tpl.shapeId == "circle") {
            needUnitBoxAnalysis = true;
            break;
        }
    }
    const ScaleInvariantBoxMetrics unitBox = needUnitBoxAnalysis
        ? analyzeScaleInvariantBox(rawPoints, minSegmentDistance, s)
        : ScaleInvariantBoxMetrics{};

    int bestScore = -1;
    int secondBestScore = -1;
    const CompiledNamedShapeTemplate* bestTpl = nullptr;
    const CompiledNamedShapeTemplate* secondBestTpl = nullptr;

    for (const auto& tpl : compiledTemplates) {
        if (tpl.prototypes.empty()) continue;

        // 防止多圈涂抹乱画误触简单几何图形
        if (feat.totalAbsTurnDeg > tpl.templateAbsTurnDeg + 260.0) {
            continue;
        }

        double tplBest = 0.0;
        for (const auto& proto : tpl.prototypes) {
            const double sc = detail::scoreNormalizedNamedShape(feat.norm, proto);
            if (sc > tplBest) tplBest = sc;
        }

        // 方形专用尺度/纵横比不变单位框打分（兼容大框、宽扁/窄高矩形、边中点起笔与比例缺口）
        const bool matchedUnitBox =
            (tpl.shapeId == "square") && unitBox.isValidBox && !tpl.unitBoxPrototypes.empty();
        if (matchedUnitBox) {
            for (const auto& proto : tpl.unitBoxPrototypes) {
                const double sc = detail::scoreNormalizedNamedShape(unitBox.unitNorm, proto);
                if (sc > tplBest) tplBest = sc;
            }
        }

        // 闭合度几何一致性护栏（含三边开口 U 形防误触：开口占比 > 50% 且总转角 < 220° 绝非闭合圆/方/三角）
        if (tpl.isClosedLoop) {
            if (!matchedUnitBox &&
                (feat.closureRatio > 0.72 || (feat.closureRatio > 0.50 && feat.totalAbsTurnDeg < 220.0))) {
                tplBest *= 0.68;
            }
            // 圆形 vs 方形精确几何特征区分（圆度变异系数 + 局部急转角数 + 单位框矩形判定）
            if (tpl.shapeId == "circle" &&
                (unitBox.isValidBox || (feat.sharpCorners >= 3 && feat.radialCv >= 0.105))) {
                tplBest *= 0.87;
            } else if (tpl.shapeId == "square" && !matchedUnitBox &&
                       feat.sharpCorners == 0 && feat.radialCv <= 0.075) {
                tplBest *= 0.87;
            }
        } else if (tpl.templateClosureRatio > 0.65 && feat.closureRatio < 0.25) {
            tplBest *= 0.76;
        }

        const int scoreInt = static_cast<int>(std::clamp(std::lround(tplBest), 0L, 100L));
        if (scoreInt > bestScore) {
            if (bestTpl && tpl.shapeId != bestTpl->shapeId) {
                secondBestScore = bestScore;
                secondBestTpl = bestTpl;
            }
            bestScore = scoreInt;
            bestTpl = &tpl;
        } else if ((!bestTpl || tpl.shapeId != bestTpl->shapeId) && scoreInt > secondBestScore) {
            secondBestScore = scoreInt;
            secondBestTpl = &tpl;
        }
    }

    if (outDiagnostics) {
        outDiagnostics->top1Code = bestTpl ? bestTpl->code : std::string{};
        outDiagnostics->top1Percent = (std::max)(bestScore, 0);
        outDiagnostics->top2Code = secondBestTpl ? secondBestTpl->code : std::string{};
        outDiagnostics->top2Percent = (std::max)(secondBestScore, 0);
    }

    if (!bestTpl || bestScore < threshold) {
        return std::nullopt;
    }

    // 紧贴阈值时的防歧义护栏
    if (secondBestScore >= threshold &&
        (bestScore - secondBestScore) < 2 &&
        bestScore < threshold + 4) {
        if (outDiagnostics) {
            outDiagnostics->rejectedByAmbiguity = true;
        }
        return std::nullopt;
    }

    return ShapeMatchResult{
        bestTpl->code,
        bestScore,
        secondBestTpl ? secondBestTpl->code : std::string{},
        (std::max)(secondBestScore, 0)
    };
}

/// 统一收集方向手势形状兜底候选集（遵循 Aitiy 分层覆盖：应用 Profile 中 enabled == false 阻断全局同名规则）
inline std::vector<ShapeMatchCandidate> collectDirectionShapeMatchCandidates(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    const std::string& requiredPrefix) {
    std::vector<ShapeMatchCandidate> out;
    std::unordered_set<std::string> seenCodes;
    const std::string reqPrefixUpper = detail::toUpperAsciiShape(requiredPrefix);

    auto scanProfile = [&](const GestureProfile& prof) {
        for (const auto& mapping : prof.getMappings()) {
            const std::string codeUpper = detail::toUpperAsciiShape(mapping.gestureCode);
            if (!seenCodes.insert(codeUpper).second || !mapping.enabled) continue;
            if (isShapeGestureCode(mapping.gestureCode)) continue;
            std::string_view withoutSuffix;
            if (!extractStrokeSuffixFromCode(codeUpper, withoutSuffix).empty()) continue;
            const size_t plusPos = codeUpper.rfind('+');
            const std::string prefixUpper =
                (plusPos == std::string::npos) ? std::string{} : codeUpper.substr(0, plusPos + 1);
            const std::string bareUpper =
                (plusPos == std::string::npos) ? codeUpper : codeUpper.substr(plusPos + 1);
            if (bareUpper.empty() || bareUpper == "WHEELUP" || bareUpper == "WHEELDOWN" || bareUpper == "CLICK") {
                continue;
            }
            if (prefixUpper != reqPrefixUpper || codeToDirections(bareUpper).empty()) continue;
            out.push_back(ShapeMatchCandidate{mapping.gestureCode, bareUpper});
        }
    };

    if (profile) scanProfile(*profile);
    if (fallback && (!profile || profile->name() != "default")) scanProfile(*fallback);
    return out;
}

/// 统一计算活跃 Profile 斜向感知提示（遵循 Aitiy 分层覆盖：应用 Profile 中 enabled == false 阻断全局同名规则）
inline ProfileRecognitionHints computeEffectiveProfileRecognitionHints(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    const std::string& requiredPrefix,
    bool allowBareFallback = false) {
    ProfileRecognitionHints hints{};
    std::unordered_set<std::string> seenCodes;
    const std::string reqPrefixUpper = detail::toUpperAsciiShape(requiredPrefix);

    auto scanProfile = [&](const GestureProfile& prof) {
        for (const auto& mapping : prof.getMappings()) {
            const std::string codeUpper = detail::toUpperAsciiShape(mapping.gestureCode);
            if (!seenCodes.insert(codeUpper).second || !mapping.enabled) continue;
            if (isShapeGestureCode(mapping.gestureCode)) continue;
            std::string_view withoutSuffix;
            (void)extractStrokeSuffixFromCode(codeUpper, withoutSuffix);
            const std::string baseUpper(withoutSuffix);
            const size_t plusPos = baseUpper.rfind('+');
            const std::string prefixUpper =
                (plusPos == std::string::npos) ? std::string{} : baseUpper.substr(0, plusPos + 1);
            const std::string bareUpper =
                (plusPos == std::string::npos) ? baseUpper : baseUpper.substr(plusPos + 1);
            if (bareUpper.empty() || bareUpper == "WHEELUP" || bareUpper == "WHEELDOWN" || bareUpper == "CLICK") {
                continue;
            }
            if (prefixUpper != reqPrefixUpper && !(allowBareFallback && prefixUpper.empty())) continue;
            for (Direction d : codeToDirections(bareUpper)) {
                hints.activeDiagonalMask |= ProfileRecognitionHints::bitForDiagonal(d);
            }
        }
    };

    if (profile) scanProfile(*profile);
    if (fallback && (!profile || profile->name() != "default")) scanProfile(*fallback);
    return hints;
}

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_GESTURESHAPELIBRARY_H
